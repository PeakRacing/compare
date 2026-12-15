use std::{
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Instant,
};

use ccmp_config::native::{RecentComparison, RecentKind};
use ccmp_service::raster::{self, RasterSource};
use ccmp_service::{FolderStore, InputAccess};
use gpui_kit::{
    component::{ActiveTheme, StyledExt, button::ButtonVariants, tooltip::Tooltip},
    prelude::FluentBuilder,
    *,
};
use image::{Frame, RgbaImage};

use crate::{
    ui::{Palette, action},
    workbench::{OpenRequest, path_name},
};

mod playback;
mod stream;
use playback::Playback;
use stream::StreamPlayback;

const ANIMATION_CACHE_PIXELS: u64 = 8 * 1024 * 1024;
const CHECKERBOARD_TILE: u32 = 256;
const CHECKERBOARD_SQUARE: u32 = 8;

#[derive(Clone)]
struct Picture {
    dimensions: (u32, u32),
    bytes: u64,
    format: &'static str,
    stream: Option<Arc<RasterSource>>,
    plays: Option<NonZeroU32>,
    image: Arc<RenderImage>,
    has_transparency: bool,
    animation_warning: Option<Arc<str>>,
}

impl Picture {
    fn open(path: &Path) -> Result<Self, String> {
        let source = RasterSource::open(path)?;
        let (frames, animation_warning) = match source.decode_frames_up_to(ANIMATION_CACHE_PIXELS) {
            Ok(frames) => (frames, None),
            Err(error) => {
                // The pixel comparison needs only the first composited frame.
                let first = source
                    .decode_first_frame()
                    .map_err(|_| format!("{}: {error}", path.display()))?;
                (
                    raster::RasterFrames {
                        frames: vec![Frame::new(first)],
                        limited: false,
                        plays: None,
                    },
                    Some(Arc::from(error)),
                )
            }
        };
        let first = frames
            .frames
            .first()
            .ok_or_else(|| format!("{}: no image frame", path.display()))?;
        let dimensions = first.buffer().dimensions();
        let (image, has_transparency) = render_image(frames.frames);
        Ok(Self {
            dimensions,
            bytes: source.size(),
            format: source.format.extensions_str()[0],
            stream: frames.limited.then(|| Arc::new(source)),
            plays: frames.plays,
            image,
            // Frames beyond the cache may contain transparency too.
            has_transparency: has_transparency || frames.limited,
            animation_warning,
        })
    }

    fn first_frame(&self) -> ((u32, u32), &[u8]) {
        (
            self.dimensions,
            self.image.as_bytes(0).expect("loaded image has a frame"),
        )
    }

    fn is_animated(&self) -> bool {
        self.stream.is_some() || self.image.frame_count() > 1 || self.animation_warning.is_some()
    }
}

pub(crate) struct PreparedImages {
    pictures: [Picture; 2],
    mask: Option<Arc<RenderImage>>,
    stats: ImageStats,
}

enum ImageStats {
    Pending,
    Failed(String),
    SizeMismatch {
        left: (u32, u32),
        right: (u32, u32),
    },
    Difference {
        different: u64,
        total: u64,
        percent: f64,
        first_frame: bool,
    },
}

impl ImageStats {
    fn message(&self) -> String {
        match *self {
            Self::Pending => tr!("正在比较像素…", "Comparing pixels…").into(),
            Self::Failed(ref reason) => trf!(
                "像素比较失败：{reason}",
                "Pixel comparison failed: {reason}"
            ),
            Self::SizeMismatch {
                left: (lw, lh),
                right: (rw, rh),
            } => trf!(
                "图像尺寸不同：左 {lw} × {lh}，右 {rw} × {rh}，可并排查看",
                "Image sizes differ: left {lw} × {lh}, right {rw} × {rh}. Side-by-side viewing is available."
            ),
            Self::Difference {
                different,
                total,
                percent,
                first_frame,
            } => {
                let first = if first_frame {
                    tr!("首帧 · ", "First frame · ")
                } else {
                    ""
                };
                // Match toFixed(2): resolve exact decimal ties upward. A
                // separate multiply then round can turn a near-tie into a tie.
                let lower = (percent * 100.).floor();
                let hundredths = lower as u32 + u32::from(percent.mul_add(100., -lower) >= 0.5);
                let percent = format!("{}.{:02}", hundredths / 100, hundredths % 100);
                trf!(
                    "{first}{different} / {total} 像素不同（{percent}%）",
                    "{first}{different} / {total} different pixels ({percent}%)"
                )
            }
        }
    }
}

impl PreparedImages {
    pub(crate) fn open(paths: &[PathBuf; 2]) -> Result<Self, String> {
        Ok(Self::new([
            Picture::open(&paths[0])?,
            Picture::open(&paths[1])?,
        ]))
    }

    fn new(pictures: [Picture; 2]) -> Self {
        let stats = if pictures[0].dimensions != pictures[1].dimensions {
            ImageStats::SizeMismatch {
                left: pictures[0].dimensions,
                right: pictures[1].dimensions,
            }
        } else {
            ImageStats::Pending
        };
        Self {
            pictures,
            mask: None,
            stats,
        }
    }
}

fn bgra(image: &mut RgbaImage) -> bool {
    let mut has_transparency = false;
    for pixel in image.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        has_transparency |= pixel[3] != 255;
    }
    has_transparency
}

fn render_image(mut frames: Vec<Frame>) -> (Arc<RenderImage>, bool) {
    let mut has_transparency = false;
    for frame in &mut frames {
        has_transparency |= bgra(frame.buffer_mut());
    }
    (
        Arc::new(RenderImage::new(smallvec::SmallVec::from_vec(frames))),
        has_transparency,
    )
}

fn render_mask(mut mask: RgbaImage) -> Arc<RenderImage> {
    bgra(&mut mask);
    Arc::new(RenderImage::new([Frame::new(mask)]))
}

fn checkerboard_tile(dark: bool) -> Arc<RenderImage> {
    static TILES: OnceLock<[Arc<RenderImage>; 2]> = OnceLock::new();
    TILES.get_or_init(|| {
        [false, true].map(|dark| {
            let palette = Palette::new(dark);
            let colors = [palette.paper, palette.line].map(|color| {
                image::Rgba(
                    [color.b, color.g, color.r, color.a]
                        .map(|channel| (channel * 255.).round() as u8),
                )
            });
            let tile = RgbaImage::from_fn(CHECKERBOARD_TILE, CHECKERBOARD_TILE, |x, y| {
                colors[((x / CHECKERBOARD_SQUARE + y / CHECKERBOARD_SQUARE) % 2) as usize]
            });
            Arc::new(RenderImage::new([Frame::new(tile)]))
        })
    })[usize::from(dark)]
    .clone()
}

fn visible_checkerboard_tiles(
    image: Bounds<Pixels>,
    clip: Bounds<Pixels>,
) -> impl Iterator<Item = (Bounds<Pixels>, Bounds<Pixels>)> {
    let visible = image.intersect(&clip);
    let extent = px(CHECKERBOARD_TILE as f32);
    let axis = |start: Pixels, end: Pixels, origin: Pixels| {
        if visible.is_empty() {
            return 0..0;
        }
        (((start - origin) / extent).floor() as u32)..(((end - origin) / extent).ceil() as u32)
    };
    let columns = axis(visible.left(), visible.right(), image.left());
    let rows = axis(visible.top(), visible.bottom(), image.top());
    // Tile from the raster origin so the pattern pans with the image. Only
    // tiles touching the viewport enter the scene, even at maximum zoom.
    rows.flat_map(move |row| {
        columns.clone().map(move |column| {
            let offset = point(extent * column as f32, extent * row as f32);
            let tile = Bounds::new(image.origin + offset, size(extent, extent));
            (tile.intersect(&visible), tile)
        })
    })
}

fn raster_fit(fit_to_viewport: bool) -> ObjectFit {
    if fit_to_viewport {
        ObjectFit::ScaleDown
    } else {
        ObjectFit::Contain
    }
}

#[derive(Clone, Copy)]
struct Pan {
    side: usize,
    origin: Point<Pixels>,
    offset: Point<Pixels>,
}

#[derive(Clone, Copy)]
enum ImageLoad {
    Picker,
    Reading(Option<usize>),
}

enum ImageRead {
    Replace {
        side: usize,
        path: PathBuf,
        retained: Picture,
    },
    Reload([PathBuf; 2]),
}

pub(crate) enum ImageChanged {
    Busy,
    Inputs,
}

pub(crate) struct ImageView {
    data: PreparedImages,
    request: OpenRequest,
    folders: Arc<FolderStore>,
    playback: [Option<Playback>; 2],
    streams: [Option<StreamPlayback>; 2],
    animation_timer: Option<(Instant, Task<()>)>,
    visible: bool,
    scroll: [ScrollHandle; 2],
    zoom: [f32; 2],
    active: usize,
    synced: bool,
    fit: bool,
    difference: bool,
    pan: Option<Pan>,
    _activation: Subscription,
    load: Option<ImageLoad>,
    error: Option<String>,
    pair_revision: u64,
    comparing: bool,
}

impl EventEmitter<ImageChanged> for ImageView {}

impl ImageView {
    pub(crate) fn new(
        data: PreparedImages,
        request: OpenRequest,
        folders: Arc<FolderStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let playback = data
            .pictures
            .each_ref()
            .map(|picture| Playback::new(&picture.image, picture.plays));
        let streams = data.pictures.each_ref().map(StreamPlayback::new);
        let mut view = Self {
            data,
            request,
            folders,
            playback,
            streams,
            animation_timer: None,
            visible: true,
            scroll: [ScrollHandle::new(), ScrollHandle::new()],
            zoom: [1.; 2],
            active: 0,
            synced: true,
            fit: true,
            difference: false,
            pan: None,
            _activation: cx.observe_window_activation(window, |view, window, cx| {
                if !window.is_window_active() {
                    view.pause_playback(cx);
                    view.cancel_pan(cx);
                }
                cx.notify();
            }),
            load: None,
            error: None,
            pair_revision: 0,
            comparing: false,
        };
        view.compare_pixels(window, cx);
        view
    }

    fn compare_pixels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.comparing || !matches!(self.data.stats, ImageStats::Pending) {
            return;
        }
        self.comparing = true;
        let revision = self.pair_revision;
        let [left, right] = self.data.pictures.clone();
        let work = cx.background_spawn(async move {
            let diff = raster::compare_bgra(left.first_frame(), right.first_frame())?;
            let mask = render_mask(diff.mask.ok_or("missing pixel mask")?);
            let stats = ImageStats::Difference {
                different: diff.different,
                total: diff.total,
                percent: diff.ratio * 100.,
                first_frame: left.is_animated() || right.is_animated(),
            };
            Ok::<_, String>((mask, stats))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.comparing = false;
                if this.pair_revision != revision {
                    cx.background_spawn(async move { drop(result) }).detach();
                    this.compare_pixels(window, cx);
                    return;
                }
                match result {
                    Ok((mask, stats)) => {
                        this.data.mask = Some(mask);
                        this.data.stats = stats;
                    }
                    Err(error) => {
                        this.data.stats = ImageStats::Failed(error);
                        this.difference = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn busy(&self) -> bool {
        self.load.is_some()
    }

    #[cfg(feature = "windows-visual-qa")]
    pub(crate) fn visible_mask_revision(&self) -> Option<u64> {
        (self.difference && self.data.mask.is_some()).then_some(self.pair_revision)
    }

    pub(crate) fn title(&self) -> String {
        format!(
            "{} ↔ {}",
            path_name(&self.request.paths[0]),
            path_name(&self.request.paths[1])
        )
    }

    pub(crate) fn can_export(&self) -> bool {
        !self.busy() && !self.request.requires_protection()
    }

    pub(crate) fn recent(&self) -> Option<RecentComparison> {
        self.can_export().then(|| RecentComparison {
            kind: RecentKind::Image,
            auto_detect: false,
            encodings: Vec::new(),
            paths: self.request.paths.clone(),
            labels: self.request.labels.clone(),
        })
    }

    pub(crate) fn export_paths(&self) -> Option<Vec<String>> {
        self.can_export().then(|| {
            self.request
                .paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect()
        })
    }

    pub(crate) fn pick(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.load = Some(ImageLoad::Picker);
        cx.emit(ImageChanged::Busy);
        cx.notify();
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("选择要比较的图片", "Choose an image to compare").into()),
        };
        let paths = crate::path_picker::pick_paths(
            options, Some((tr!("图片", "Images"), ccmp_service::raster::IMAGE_EXTENSIONS)), window, cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            let result = paths.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(Some(mut paths)) if paths.len() == 1 => {
                        // Cloning the retained BGRA image handle neither
                        // rereads the file nor copies any decoded pixels.
                        let read = ImageRead::Replace {
                            side,
                            path: paths.pop().unwrap(),
                            retained: this.data.pictures[1 - side].clone(),
                        };
                        this.read(read, window, cx);
                        return;
                    }
                    Err(error) => this.error = Some(error),
                    _ => {}
                }
                this.load = None;
                cx.emit(ImageChanged::Busy);
                cx.notify();
            });
        })
        .detach();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy() {
            let paths = std::array::from_fn(|side| self.request.paths[side].clone());
            self.read(ImageRead::Reload(paths), window, cx);
        }
    }

    fn read(&mut self, read: ImageRead, window: &mut Window, cx: &mut Context<Self>) {
        let was_busy = self.busy();
        self.load = Some(ImageLoad::Reading(match &read {
            ImageRead::Replace { side, .. } => Some(*side),
            ImageRead::Reload(_) => None,
        }));
        if !was_busy {
            cx.emit(ImageChanged::Busy);
        }
        self.error = None;
        let folders = self.folders.clone();
        let existing = match &read {
            ImageRead::Replace { side, path, .. } => [*side, 1 - *side]
                .into_iter()
                .find(|&i| self.request.paths[i] == *path)
                .map(|i| self.request.access[i].clone()),
            ImageRead::Reload(_) => None,
        };
        let work = cx.background_spawn(async move {
            match read {
                ImageRead::Replace {
                    side,
                    path,
                    retained,
                } => {
                    let access = match existing {
                        Some(access) => access,
                        None => InputAccess {
                            lease: folders.lease_for_file(&path)?,
                            ..Default::default()
                        },
                    };
                    let picture = Picture::open(&path)?;
                    let pictures = if side == 0 {
                        [picture, retained]
                    } else {
                        [retained, picture]
                    };
                    Ok::<_, String>((Some((side, path, access)), PreparedImages::new(pictures)))
                }
                ImageRead::Reload(paths) => Ok((None, PreparedImages::open(&paths)?)),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.load = None;
                match result {
                    Ok((replacement, next)) => {
                        this.install_pair(next, window, cx);
                        if let Some((side, path, access)) = replacement {
                            this.request.paths[side] = path;
                            let previous =
                                std::mem::replace(&mut this.request.access[side], access);
                            cx.background_spawn(async move { drop(previous) }).detach();
                            this.scroll[side].set_offset(point(px(0.), px(0.)));
                            this.active = side;
                            this.difference = false;
                            cx.emit(ImageChanged::Inputs);
                        } else {
                            this.difference &= matches!(this.data.stats, ImageStats::Pending);
                            cx.emit(ImageChanged::Busy);
                        }
                    }
                    Err(error) => {
                        this.error = Some(error);
                        cx.emit(ImageChanged::Busy);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_pair(&mut self, next: PreparedImages, window: &mut Window, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.data, next);
        self.pair_revision += 1;
        self.pan = None;
        self.animation_timer = None;
        for (side, (old, current)) in old.pictures.iter().zip(&self.data.pictures).enumerate() {
            if !Arc::ptr_eq(&old.image, &current.image) {
                self.playback[side] = Playback::new(&current.image, current.plays);
                if let Some(mut stream) = self.streams[side].take() {
                    stream.stop_decoder();
                    if let Some(image) = stream.image.take() {
                        cx.drop_image(image, Some(window));
                    }
                }
                self.streams[side] = StreamPlayback::new(current);
                cx.drop_image(old.image.clone(), Some(window));
            }
        }
        if let Some(mask) = &old.mask {
            cx.drop_image(mask.clone(), Some(window));
        }
        cx.background_spawn(async move { drop(old) }).detach();
        self.compare_pixels(window, cx);
    }

    pub(crate) fn release(&mut self, window: &mut Window, cx: &mut App) {
        self.visible = false;
        self.pause_playback(cx);
        for stream in self.streams.iter_mut().flatten() {
            stream.stop_decoder();
            if let Some(image) = stream.image.take() {
                cx.drop_image(image, Some(window));
            }
        }
        for picture in &self.data.pictures {
            cx.drop_image(picture.image.clone(), Some(window));
        }
        if let Some(mask) = &self.data.mask {
            cx.drop_image(mask.clone(), Some(window));
        }
        let access = std::mem::take(&mut self.request.access);
        cx.background_spawn(async move { drop(access) }).detach();
    }

    fn set_fit(&mut self, cx: &mut Context<Self>) {
        self.fit = true;
        self.pan = None;
        for scroll in &self.scroll {
            scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }

    fn set_zoom(&mut self, side: usize, value: f32, cx: &mut Context<Self>) {
        self.active = side;
        self.fit = false;
        let value = value.clamp(0.10, 8.0);
        if self.synced {
            self.zoom = [value; 2];
        } else {
            self.zoom[side] = value;
        }
        cx.notify();
    }

    fn zoom_by(&mut self, side: usize, factor: f32, cx: &mut Context<Self>) {
        self.set_zoom(side, self.zoom[side] * factor, cx);
    }

    fn toggle_sync(&mut self, cx: &mut Context<Self>) {
        self.synced = !self.synced;
        if self.synced {
            self.zoom = [self.zoom[self.active]; 2];
        }
        cx.notify();
    }

    fn toggle_diff(&mut self, cx: &mut Context<Self>) {
        if self.data.mask.is_some() {
            self.difference = !self.difference;
            if self.difference {
                self.pause_playback(cx);
            }
            self.pan = None;
            cx.notify();
        }
    }

    pub(crate) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if !visible {
                self.pause_playback(cx);
                for stream in self.streams.iter_mut().flatten() {
                    stream.stop_decoder();
                }
                self.cancel_pan(cx);
            }
            cx.notify();
        }
    }

    fn pause_playback(&mut self, cx: &App) {
        self.animation_timer = None;
        let now = cx.background_executor().now();
        for playback in self.playback.iter_mut().flatten() {
            playback.pause(now);
        }
        for stream in self.streams.iter_mut().flatten() {
            stream.pause(now);
        }
    }

    fn update_playback(&mut self, showing_mask: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.playback.iter().all(Option::is_none) && self.streams.iter().all(Option::is_none) {
            return;
        }
        if !self.visible || showing_mask || !window.is_window_active() || cx.reduce_motion() {
            self.pause_playback(cx);
            return;
        }

        let now = cx.background_executor().now();
        let cached_next = self
            .playback
            .iter_mut()
            .flatten()
            .filter_map(|p| p.advance(now))
            .min();
        let next = cached_next
            .into_iter()
            .chain(
                (0..self.streams.len())
                    .filter_map(|side| self.advance_stream(side, now, window, cx)),
            )
            .min();
        if next == self.animation_timer.as_ref().map(|(deadline, _)| *deadline) {
            return;
        }
        self.animation_timer = next.map(|deadline| {
            let timer = cx
                .background_executor()
                .timer(deadline.saturating_duration_since(now));
            let task = cx.spawn_in(window, async move |this, cx| {
                timer.await;
                let _ = this.update_in(cx, |this, _, cx| {
                    if this
                        .animation_timer
                        .as_ref()
                        .is_some_and(|(current, _)| *current == deadline)
                    {
                        this.animation_timer = None;
                        cx.notify();
                    }
                });
            });
            (deadline, task)
        });
    }

    fn pan_to(&self, pan: Pan, position: Point<Pixels>, cx: &mut Context<Self>) {
        let scroll = &self.scroll[pan.side];
        let delta = position - pan.origin;
        let max = scroll.max_offset();
        let next = point(
            (pan.offset.x + delta.x).clamp(-max.x, px(0.)),
            (pan.offset.y + delta.y).clamp(-max.y, px(0.)),
        );
        if next != scroll.offset() {
            scroll.set_offset(next);
            cx.notify();
        }
    }

    pub(crate) fn cancel_pan(&mut self, cx: &mut Context<Self>) {
        if self.pan.take().is_some() {
            cx.notify();
        }
    }

    fn capture_pan(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let moving = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let Some(view) = moving.upgrade() else { return };
                    let Some(pan) = view.read(cx).pan else { return };
                    view.update(cx, |view, cx| {
                        if event.dragging() {
                            view.pan_to(pan, event.position, cx);
                        } else {
                            view.cancel_pan(cx);
                        }
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let Some(view) = owner.upgrade() else { return };
                    let Some(pan) = view.read(cx).pan else { return };
                    view.update(cx, |view, cx| {
                        view.pan_to(pan, event.position, cx);
                        view.cancel_pan(cx);
                    });
                });
            },
        )
        .absolute()
    }

    fn image_pane(&self, side: usize, p: Palette, cx: &mut Context<Self>) -> Div {
        let picture = &self.data.pictures[side];
        let (width, height) = picture.dimensions;
        let zoom = self.zoom[side];
        let name = path_name(&self.request.paths[side]);
        let path = self.request.paths[side].clone();
        let label = self
            .request
            .labels
            .get(side)
            .filter(|label| !label.is_empty())
            .map(String::as_str)
            .unwrap_or([tr!("左侧", "Left"), tr!("右侧", "Right")][side])
            .to_owned();
        let dimensions = format!(
            "{width} × {height} · {} · {}",
            picture.format.to_uppercase(),
            file_size(picture.bytes),
        );
        let dimension = |pixels: u32| -> Length {
            if self.fit {
                relative(1.).into()
            } else {
                px(pixels as f32 * zoom).into()
            }
        };
        let (display_width, display_height) = (dimension(width), dimension(height));
        let object_fit = raster_fit(self.fit);
        let animated = self.playback[side]
            .as_ref()
            .map(|playback| (picture.image.clone(), playback.frame))
            .or_else(|| {
                self.streams[side]
                    .as_ref()?
                    .image
                    .clone()
                    .map(|image| (image, 0))
            });
        let backdrop = picture
            .has_transparency
            .then(|| checkerboard_tile(cx.theme().mode.is_dark()));
        let custom_paint =
            animated.or_else(|| backdrop.as_ref().map(|_| (picture.image.clone(), 0)));
        let pixels = if let Some((image, frame)) = custom_paint {
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let image_bounds = object_fit.get_bounds(bounds, image.size(frame));
                    if let Some(backdrop) = &backdrop {
                        let clip = window.content_mask().bounds.intersect(&bounds);
                        for (visible, tile) in visible_checkerboard_tiles(image_bounds, clip) {
                            let _ = window.paint_image(
                                visible,
                                tile,
                                Corners::default(),
                                backdrop.clone(),
                                0,
                                false,
                            );
                        }
                    }
                    let _ = window.paint_image(
                        bounds,
                        image_bounds,
                        Corners::default(),
                        image,
                        frame,
                        false,
                    );
                },
            )
            .w(display_width)
            .h(display_height)
            .into_any_element()
        } else {
            img(picture.image.clone())
                .id(("picture", picture.image.id.0))
                .object_fit(object_fit)
                .w(display_width)
                .h(display_height)
                .into_any_element()
        };
        let active = self.active == side;
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(p.paper)
            .when(side == 0, |pane| pane.border_r_1().border_color(p.line))
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_2()
                    .border_color(if active { p.teal } else { p.line })
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(div().text_xs().text_color(p.teal).child(label))
                            .child(
                                div()
                                    .id(("image-file-path", side))
                                    .min_w_0()
                                    .truncate()
                                    .font_semibold()
                                    .child(name.clone())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(path.to_string_lossy().into_owned())
                                            .build(window, cx)
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .truncate()
                            .child(dimensions),
                    )
                    .when_some(picture.animation_warning.clone(), |header, error| {
                        header.child(
                            div()
                                .id(("image-animation-warning", side))
                                .text_xs()
                                .text_color(p.conflict)
                                .truncate()
                                .child(tr!(
                                    "后续动画帧解码失败，显示首帧",
                                    "Animation decode failed · Showing first frame"
                                ))
                                .tooltip(move |window, cx| {
                                    Tooltip::new(error.to_string()).build(window, cx)
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(p.inset)
                    .child(
                        div()
                            .id(("image-canvas", side))
                            .role(Role::Image)
                            .aria_label(name)
                            .size_full()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.active = side;
                                    if !this.fit {
                                        this.pan = Some(Pan {
                                            side,
                                            origin: event.position,
                                            offset: this.scroll[side].offset(),
                                        });
                                    }
                                    cx.notify();
                                }),
                            )
                            .when(!self.fit, |pane| {
                                pane.overflow_scroll()
                                    .track_scroll(&self.scroll[side])
                                    .cursor(if self.pan.is_some_and(|pan| pan.side == side) {
                                        CursorStyle::ClosedHand
                                    } else {
                                        CursorStyle::OpenHand
                                    })
                            })
                            .child(pixels),
                    )
                    // Paint this over the scroll viewport so modified wheel
                    // events reach it before the default scroll handler.
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .id(("image-zoom-gesture", side))
                            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                                if event.modifiers.control || event.modifiers.platform {
                                    let delta = event.delta.pixel_delta(px(20.)).y;
                                    if delta != px(0.) {
                                        this.zoom_by(
                                            side,
                                            if delta > px(0.) { 1.1 } else { 0.9 },
                                            cx,
                                        );
                                    }
                                    cx.stop_propagation();
                                }
                            })),
                    ),
            )
    }
}

fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024. * 1024.))
    }
}

fn zoom_percentage(scale: f32) -> u16 {
    (scale * 100.).round() as u16
}

impl Render for ImageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let showing_mask = self.difference && self.data.mask.is_some();
        self.update_playback(showing_mask, window, cx);
        let zoom = if self.fit {
            tr!("适应窗口", "Fit").into()
        } else if self.synced {
            format!("{}%", zoom_percentage(self.zoom[self.active]))
        } else {
            trf!(
                "左 {}% / 右 {}%",
                "Left {}% / Right {}%",
                zoom_percentage(self.zoom[0]),
                zoom_percentage(self.zoom[1])
            )
        };
        let status = match self.load {
            Some(ImageLoad::Reading(Some(0))) => {
                tr!("正在读取左图…", "Loading the left image…").into()
            }
            Some(ImageLoad::Reading(Some(_))) => {
                tr!("正在读取右图…", "Loading the right image…").into()
            }
            Some(ImageLoad::Reading(None)) => tr!("正在刷新图片…", "Reloading images…").into(),
            _ => self.data.stats.message(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(p.bg)
            .text_color(p.text)
            .text_sm()
            .child(self.capture_pan(cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(p.line)
                    .child(
                        div()
                            .font_semibold()
                            .mr_2()
                            .child(tr!("图片比较", "Image comparison")),
                    )
                    .children(
                        [
                            (0, tr!("打开左图…", "Open left image…")),
                            (1, tr!("打开右图…", "Open right image…")),
                        ]
                        .into_iter()
                        .map(|(side, label)| {
                            action(("image-open", side), label, !self.busy())
                                .ghost()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.pick(side, window, cx)
                                }))
                        }),
                    )
                    .child(
                        action(
                            "image-reload",
                            tr!("刷新图片", "Reload images"),
                            !self.busy(),
                        )
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx))),
                    )
                    .child(
                        action("image-fit", tr!("适应窗口", "Fit"), true)
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.set_fit(cx))),
                    )
                    .child(
                        action("image-actual", "100%", true).ghost().on_click(
                            cx.listener(|this, _, _, cx| this.set_zoom(this.active, 1., cx)),
                        ),
                    )
                    .child(
                        action("image-zoom-out", "−", true)
                            .accessibility_label(tr!("缩小图片", "Zoom out"))
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zoom_by(this.active, 1. / 1.25, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("image-zoom-status")
                            .role(Role::Status)
                            .aria_label(trf!("图片缩放：{zoom}", "Image zoom: {zoom}"))
                            .text_xs()
                            .text_color(p.muted)
                            .child(zoom),
                    )
                    .child(
                        action("image-zoom-in", "+", true)
                            .accessibility_label(tr!("放大图片", "Zoom in"))
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.zoom_by(this.active, 1.25, cx);
                            })),
                    )
                    .child(
                        action(
                            "image-sync",
                            if self.synced {
                                tr!("同步缩放 ✓", "Sync zoom ✓")
                            } else {
                                tr!("同步缩放", "Sync zoom")
                            },
                            true,
                        )
                        .ghost()
                        .toggled(self.synced)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_sync(cx))),
                    )
                    .child(
                        action(
                            "image-difference",
                            if showing_mask {
                                tr!("返回并排", "Back to side by side")
                            } else {
                                tr!("像素差异", "Pixel differences")
                            },
                            self.data.mask.is_some(),
                        )
                        .primary()
                        .toggled(showing_mask)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_diff(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("image-comparison-status")
                            .role(Role::Status)
                            .aria_label(status.clone())
                            .text_xs()
                            .text_color(p.muted)
                            .child(status),
                    ),
            )
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(p.line)
                        .child(div().flex_1().min_w_0().text_color(p.removed).child(trf!(
                            "无法打开图片：{error}",
                            "Could not open the image: {error}"
                        )))
                        .child(
                            action("image-close-error", tr!("关闭", "Close"), true)
                                .ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.error = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                if let Some(mask) = self.data.mask.as_ref().filter(|_| self.difference) {
                    div()
                        .id("image-difference-canvas")
                        .role(Role::Image)
                        .aria_label(tr!("像素差异图", "Pixel difference"))
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .bg(p.inset)
                        .p_2()
                        .child(img(mask.clone()).object_fit(raster_fit(true)).size_full())
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(self.image_pane(0, p, cx))
                        .child(self.image_pane(1, p, cx))
                        .into_any_element()
                },
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(p.muted)
                    .child(if showing_mask {
                        tr!(
                            "红色标出超出 RGB 容差的像素",
                            "Red marks pixels outside the RGB tolerance."
                        )
                    } else {
                        tr!(
                            "Ctrl + 滚轮缩放 · 非适应模式可拖动平移",
                            "Ctrl + wheel to zoom · Drag to pan when not fitted"
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, sync::Arc};

    use gpui_kit::{AppContext, TestAppContext, WindowOptions, px, size};
    use image::{Rgba, RgbaImage};

    use super::{ImageView, PreparedImages};
    use crate::workbench::{OpenMode, OpenRequest};

    #[test]
    fn pixel_difference_percent_matches_desktop_fixed_decimals() {
        for (percent, expected) in [
            (0., "0.00%"), (0.125, "0.13%"), (0.375, "0.38%"),
            (1.005, "1.00%"), (2.675, "2.67%"), (99.995, "100.00%"),
            (100., "100.00%"),
        ] {
            let stats = super::ImageStats::Difference {
                different: 0,
                total: 1,
                percent,
                first_frame: false,
            };
            assert!(stats.message().contains(expected), "{}", stats.message());
        }
    }

    #[test]
    fn fitted_rasters_keep_native_size_and_explicit_zoom_can_enlarge_them() {
        use gpui_kit::{Bounds, point};

        let draw_bounds = |width, height, fit, viewport| {
            let frame = image::Frame::new(RgbaImage::new(width, height));
            let (image, _) = super::render_image(vec![frame]);
            super::raster_fit(fit).get_bounds(viewport, image.size(0))
        };
        let origin = point(px(10.), px(20.));
        let viewport = Bounds::new(origin, size(px(300.), px(270.)));
        assert_eq!(
            draw_bounds(16, 24, true, viewport),
            Bounds::new(point(px(152.), px(143.)), size(px(16.), px(24.))),
        );
        assert_eq!(
            draw_bounds(600, 200, true, viewport),
            Bounds::new(point(px(10.), px(105.)), size(px(300.), px(100.))),
        );
        let double_size = Bounds::new(origin, size(px(32.), px(48.)));
        assert_eq!(draw_bounds(16, 24, false, double_size), double_size);
    }

    #[test]
    fn unequal_images_report_both_dimensions_in_pane_order() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.png", "right.png"].map(|name| temp.path().join(name));
        for (path, (w, h)) in paths.iter().zip([(13, 9), (9, 13)]) {
            RgbaImage::new(w, h).save(path).unwrap();
        }
        let images = PreparedImages::open(&paths).unwrap();
        let message = images.stats.message();
        let (_, right) = message.split_once("13 × 9").unwrap();
        assert!(right.contains("9 × 13"));
    }

    #[test]
    fn transparency_backdrop_keeps_opaque_preview_and_rgb_mask_semantics() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.png", "right.png"].map(|name| temp.path().join(name));
        for (path, alpha) in paths.iter().zip([255, 96]) {
            RgbaImage::from_pixel(13, 9, Rgba([52, 35, 24, alpha]))
                .save(path)
                .unwrap();
        }

        let images = PreparedImages::open(&paths).unwrap();
        let [left, right] = images.pictures.each_ref();
        assert!(!left.has_transparency && right.has_transparency);
        assert_eq!(&left.first_frame().1[..4], &[24, 35, 52, 255]);
        assert_eq!(&right.first_frame().1[..4], &[24, 35, 52, 96]);
        let difference =
            ccmp_service::raster::compare_bgra(left.first_frame(), right.first_frame());
        assert_eq!(difference.unwrap().different, 0);

        let light = super::checkerboard_tile(false);
        let dark = super::checkerboard_tile(true);
        assert!(Arc::ptr_eq(&light, &super::checkerboard_tile(false)));
        assert!(Arc::ptr_eq(&dark, &super::checkerboard_tile(true)));
        assert_ne!(light.as_bytes(0).unwrap(), dark.as_bytes(0).unwrap());
        for tile in [light, dark] {
            let pixels = tile.as_bytes(0).unwrap();
            let checker_offset = super::CHECKERBOARD_SQUARE as usize * 4;
            assert_ne!(&pixels[..4], &pixels[checker_offset..checker_offset + 4]);
            assert_eq!(pixels[3], 255);
            assert_eq!(pixels[checker_offset + 3], 255);
        }
    }

    #[test]
    fn transparency_backdrop_tiles_only_cover_the_visible_raster() {
        use gpui_kit::{Bounds, point};

        let rect =
            |x, y, width, height| Bounds::new(point(px(x), px(y)), size(px(width), px(height)));
        let viewport = rect(10., 20., 480., 501.);
        let small_image = rect(200., 255., 13., 9.);
        let small: Vec<_> = super::visible_checkerboard_tiles(small_image, viewport).collect();
        assert_eq!(small.len(), 1);
        assert_eq!(small[0].0, small_image);
        assert_eq!(small[0].1.origin, small_image.origin);

        let panned = rect(-60_739.5, -32_153.25, 300_000., 300_000.);
        let tiles: Vec<_> = super::visible_checkerboard_tiles(panned, viewport).collect();
        assert!(tiles.len() <= 9);
        let covered: f32 = tiles
            .iter()
            .map(|(visible, tile)| {
                assert!(!visible.is_empty());
                assert_eq!(*visible, tile.intersect(&viewport));
                assert_eq!(*visible, visible.intersect(&panned));
                let tile_size = px(super::CHECKERBOARD_TILE as f32);
                assert_eq!(((tile.left() - panned.left()) / tile_size).fract(), 0.);
                assert_eq!(((tile.top() - panned.top()) / tile_size).fract(), 0.);
                visible.size.width.as_f32() * visible.size.height.as_f32()
            })
            .sum();
        assert_eq!(covered, 480. * 501.);
        assert_eq!(
            super::visible_checkerboard_tiles(small_image, rect(0., 0., 10., 10.)).count(),
            0
        );
    }

    #[gpui_test_core::test]
    fn compares_the_valid_first_frame_of_a_truncated_animation(cx: &mut TestAppContext) {
        use ccmp_service::raster::RasterSource;
        use image::{Frame, codecs::gif::GifEncoder};

        let temp = tempfile::tempdir().unwrap();
        let paths = ["残缺.gif", "首帧.png"].map(|name| temp.path().join(name));
        let red = RgbaImage::from_pixel(16, 16, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(16, 16, Rgba([0, 0, 255, 255]));
        let mut bytes = Vec::new();
        GifEncoder::new(&mut bytes)
            .encode_frames([Frame::new(red.clone()), Frame::new(blue)])
            .unwrap();
        bytes.truncate(bytes.len() - 8);
        fs::write(&paths[0], bytes).unwrap();
        red.save(&paths[1]).unwrap();
        let source = RasterSource::open(&paths[0]).unwrap();
        assert_eq!(source.decode_first_frame().unwrap(), red);
        assert!(
            source
                .decode_frames_up_to(super::ANIMATION_CACHE_PIXELS)
                .is_err()
        );

        let prepared = PreparedImages::open(&paths).unwrap();
        assert!(prepared.pictures[0].animation_warning.is_some());
        assert!(prepared.pictures[1].animation_warning.is_none());
        assert!(prepared.pictures[0].stream.is_none());
        assert_eq!(prepared.pictures[0].image.frame_count(), 1);
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                window.resize(size(px(960.), px(600.)));
                cx.new(|cx| ImageView::new(prepared, request, Arc::default(), window, cx))
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.run_until_parked();
        cx.simulate_window_scale_factor_change(window.into(), 1.5);
        cx.update_window(window, |_, window, cx| {
            assert_eq!(window.scale_factor(), 1.5);
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                assert!(matches!(
                    view.data.stats,
                    super::ImageStats::Difference {
                        different: 0,
                        total: 256,
                        first_frame: true,
                        ..
                    }
                ));
                view.toggle_diff(cx);
                assert!(view.difference);
            });
            window.draw(cx).clear(cx);
        })
        .unwrap();
    }

    #[gpui_test_core::test]
    fn image_zoom_resumes_from_fit_and_modified_wheel_does_not_pan(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, ScrollDelta, ScrollEvent, VisualTestContext, point};

        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.png", "right.png"].map(|name| temp.path().join(name));
        for path in &paths {
            RgbaImage::new(256, 256).save(path).unwrap();
        }
        let images = PreparedImages::open(&paths).unwrap();
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut view = ImageView::new(images, request, Arc::default(), window, cx);
                    view.set_zoom(0, 2., cx);
                    view.toggle_sync(cx);
                    view.set_zoom(1, 3., cx);
                    view.set_fit(cx);
                    view
                })
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        let expected_size = size(px(960.), px(600.));
        cx.simulate_window_resize(window, expected_size);
        cx.run_until_parked();
        let draw = |cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.viewport_size()
            })
            .unwrap()
        };
        let viewport = draw(cx);
        assert_eq!(viewport, expected_size);
        let position = point(viewport.width * 0.75, viewport.height * 0.5);
        let wheel = |cx: &mut TestAppContext, x, y, control| {
            VisualTestContext::from_window(window, cx).simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(x), px(y))),
                modifiers: Modifiers {
                    control,
                    ..Default::default()
                },
                ..Default::default()
            });
        };
        wheel(cx, 0., 25., true);
        cx.update(|cx| {
            let view = view.read(cx);
            assert!(!view.fit);
            assert_eq!(view.active, 1);
            assert_eq!(view.zoom[0], 2.);
            assert!((view.zoom[1] - 3.3).abs() < 1e-5);
        });

        draw(cx);
        let scroll = cx.update(|cx| view.read(cx).scroll[1].clone());
        assert!(scroll.bounds().contains(&position));
        let offset = point(px(-35.), px(-100.));
        scroll.set_offset(offset);
        draw(cx);
        wheel(cx, 0., -25., true);
        assert_eq!(scroll.offset(), offset);
        cx.update(|cx| assert!((view.read(cx).zoom[1] - 2.97).abs() < 1e-5));

        draw(cx);
        wheel(cx, -15., 0., true);
        assert_eq!(scroll.offset(), offset);
        wheel(cx, 0., -25., false);
        assert_eq!(scroll.offset(), offset - point(px(0.), px(25.)));

        // From 125%, one downward Ctrl-wheel step reaches 112.5%.
        // Math.round in the desktop toolbar displays this as 113%.
        cx.update(|cx| view.update(cx, |view, cx| view.set_zoom(1, 1.25, cx)));
        draw(cx);
        wheel(cx, 0., -25., true);
        cx.update(|cx| assert_eq!(super::zoom_percentage(view.read(cx).zoom[1]), 113));

        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.set_fit(cx);
                view.zoom_by(0, 1.25, cx);
                assert_eq!(view.zoom[0], 2.5);
                assert_eq!(view.zoom[1], 1.125);
            });
        });
    }

    #[gpui_test_core::test]
    fn looping_animation_pauses_on_the_mask_and_in_a_background_tab(cx: &mut TestAppContext) {
        use image::{
            Delay, Frame,
            codecs::gif::{GifEncoder, Repeat},
        };
        use std::time::Duration;

        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.gif", "right.png"].map(|name| temp.path().join(name));
        let first = RgbaImage::from_pixel(16, 16, Rgba([255, 0, 0, 255]));
        let second = RgbaImage::from_pixel(16, 16, Rgba([0, 0, 255, 255]));
        {
            let mut encoder = GifEncoder::new(fs::File::create(&paths[0]).unwrap());
            encoder.set_repeat(Repeat::Infinite).unwrap();
            encoder
                .encode_frames([(first.clone(), 10), (second, 20)].map(|(pixels, delay)| {
                    Frame::from_parts(pixels, 0, 0, Delay::from_numer_denom_ms(delay, 1))
                }))
                .unwrap();
        }
        first.save(&paths[1]).unwrap();
        let images = PreparedImages::open(&paths).unwrap();
        assert_eq!(images.pictures[0].image.frame_count(), 2);
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| ImageView::new(images, request, Arc::default(), window, cx))
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.update_window(window, |_, window, _| window.activate_window())
            .unwrap();
        let millis = Duration::from_millis;
        let advance = |cx: &mut TestAppContext, time| {
            cx.executor().advance_clock(millis(time));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                assert!(window.is_window_active());
                window.draw(cx).clear(cx);
                let view = view.read(cx);
                let now = cx.background_executor().now();
                let pending = view
                    .animation_timer
                    .as_ref()
                    .map(|(deadline, _)| deadline.saturating_duration_since(now));
                (view.playback[0].as_ref().unwrap().frame, pending)
            })
            .unwrap()
        };
        assert_eq!(advance(cx, 0), (0, Some(millis(100))));
        assert_eq!(advance(cx, 7), (0, Some(millis(93))));
        cx.update(|cx| view.update(cx, ImageView::toggle_diff));
        assert_eq!(advance(cx, 500), (0, None));
        cx.update(|cx| view.update(cx, ImageView::toggle_diff));
        assert_eq!(advance(cx, 0), (0, Some(millis(93))));
        assert_eq!(advance(cx, 92), (0, Some(millis(1))));
        assert_eq!(advance(cx, 1), (1, Some(millis(20))));

        cx.update(|cx| view.update(cx, |view, cx| view.set_visible(false, cx)));
        assert_eq!(advance(cx, 500), (1, None));
        cx.update(|cx| view.update(cx, |view, cx| view.set_visible(true, cx)));
        assert_eq!(advance(cx, 0), (1, Some(millis(20))));
        assert_eq!(advance(cx, 20), (0, Some(millis(100))));
    }

    #[gpui_test_core::test]
    fn finite_animations_share_one_timer_and_hold_their_last_frames(cx: &mut TestAppContext) {
        use image::{Delay, Frame, codecs::gif::GifEncoder};
        use std::time::Duration;

        let temp = tempfile::tempdir().unwrap();
        let paths = ["animation.webp", "one-play.gif"].map(|name| temp.path().join(name));
        fs::write(
            &paths[0],
            include_bytes!("../../../tests/fixtures/animation-finite.webp"),
        )
        .unwrap();
        {
            let mut encoder = GifEncoder::new(fs::File::create(&paths[1]).unwrap());
            encoder
                .encode_frames([[255, 0, 0, 255], [0, 0, 255, 255]].map(|rgba| {
                    Frame::from_parts(
                        RgbaImage::from_pixel(2, 1, Rgba(rgba)),
                        0,
                        0,
                        Delay::from_numer_denom_ms(20, 1),
                    )
                }))
                .unwrap();
        }
        let images = PreparedImages::open(&paths).unwrap();
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| ImageView::new(images, request, Arc::default(), window, cx))
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.update_window(window, |_, window, _| window.activate_window())
            .unwrap();
        let millis = Duration::from_millis;
        let advance = |cx: &mut TestAppContext, time| {
            cx.executor().advance_clock(millis(time));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                let view = view.read(cx);
                let now = cx.background_executor().now();
                let pending = view
                    .animation_timer
                    .as_ref()
                    .map(|(deadline, _)| deadline.saturating_duration_since(now));
                (
                    view.playback.each_ref().map(|p| p.as_ref().unwrap().frame),
                    pending,
                )
            })
            .unwrap()
        };
        assert_eq!(advance(cx, 0), ([0, 0], Some(millis(20))));
        assert_eq!(advance(cx, 20), ([0, 1], Some(millis(10))));
        assert_eq!(advance(cx, 10), ([1, 1], Some(millis(70))));
        assert_eq!(advance(cx, 70), ([0, 1], Some(millis(30))));
        assert_eq!(advance(cx, 30), ([1, 1], None));
        assert_eq!(advance(cx, 5_000), ([1, 1], None));

        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.reload(window, cx));
        })
        .unwrap();
        assert_eq!(advance(cx, 0), ([0, 0], Some(millis(20))));
    }

    #[gpui_test_core::test]
    fn dragging_beyond_the_image_pane_keeps_panning_the_original(cx: &mut TestAppContext) {
        use gpui_kit::{Modifiers, MouseButton, VisualTestContext, point};

        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.png", "right.png"].map(|name| temp.path().join(name));
        for path in &paths {
            RgbaImage::new(256, 256).save(path).unwrap();
        }
        let images = PreparedImages::open(&paths).unwrap();
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                window.resize(size(px(960.), px(600.)));
                cx.new(|cx| {
                    let mut view = ImageView::new(images, request, Arc::default(), window, cx);
                    view.set_zoom(1, 8., cx);
                    view
                })
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.run_until_parked();
        let [left, right] = cx
            .update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                view.read(cx)
                    .scroll
                    .each_ref()
                    .map(|scroller| scroller.bounds().center())
            })
            .unwrap();
        let mut visual = VisualTestContext::from_window(window, cx);
        let mods = Modifiers::default();
        let button = MouseButton::Left;
        visual.simulate_mouse_down(right, button, mods);
        visual.simulate_mouse_move(left, button, mods);
        cx.update(|cx| {
            let view = view.read(cx);
            assert_eq!(view.scroll[1].offset().x, left.x - right.x);
            assert_eq!(view.scroll[0].offset().x, px(0.));
            assert!(view.pan.is_some());
        });
        let end = left - point(px(10.), px(15.));
        visual.simulate_mouse_up(end, button, mods);
        visual.simulate_mouse_move(right, button, mods);
        cx.update(|cx| {
            let view = view.read(cx);
            assert!(view.pan.is_none());
            assert_eq!(view.scroll[1].offset(), end - right);
            assert_eq!(view.scroll[0].offset(), point(px(0.), px(0.)));
        });
        cx.update_window(window, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        // Seed an in-flight gesture to exercise platform deactivation independently
        // of the test window's hover state after switching the active window.
        cx.update(|cx| {
            view.update(cx, |view, _| {
                view.pan = Some(super::Pan {
                    side: 1,
                    origin: right,
                    offset: view.scroll[1].offset(),
                });
            })
        });
        visual.deactivate_window();
        cx.update(|cx| assert!(view.read(cx).pan.is_none()));
    }

    #[gpui_test_core::test]
    fn replacing_inputs_before_pixel_comparison_finishes_publishes_only_the_latest_pair(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.png", "right.png"].map(|name| temp.path().join(name));
        let original = RgbaImage::from_pixel(2, 1, Rgba([20, 0, 0, 255]));
        for path in &paths {
            original.save(path).unwrap();
        }
        let first = PreparedImages::open(&paths).unwrap();
        RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 255]))
            .save(&paths[1])
            .unwrap();
        let middle = PreparedImages::open(&paths).unwrap();
        RgbaImage::from_pixel(2, 1, Rgba([50, 0, 0, 255]))
            .save(&paths[1])
            .unwrap();
        let last = PreparedImages::open(&paths).unwrap();
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| {
                    let mut view = ImageView::new(first, request, Arc::default(), window, cx);
                    view.install_pair(middle, window, cx);
                    view.install_pair(last, window, cx);
                    assert!(view.comparing && view.data.mask.is_none());
                    view
                })
            })
        });
        cx.run_until_parked();
        let (_, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let view = view.read(cx);
            assert!(!view.comparing && view.data.stats.message().contains("2 / 2"));
            assert_eq!(
                view.data.mask.as_ref().unwrap().as_bytes(0).unwrap(),
                [68, 68, 239, 255].repeat(2)
            );
        });
    }

    #[gpui_test_core::test]
    fn oriented_preview_and_difference_use_the_same_frame_coordinates(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["带方向的动画.png", "竖版首帧.png"].map(|name| temp.path().join(name));
        fs::write(
            &paths[0],
            include_bytes!("../../../tests/fixtures/apng-exif-rotation.png"),
        )
        .unwrap();
        RgbaImage::from_pixel(1, 2, Rgba([0, 0, 255, 255]))
            .save(&paths[1])
            .unwrap();
        let images = PreparedImages::open(&paths).unwrap();
        assert_eq!(images.pictures[0].first_frame().0, (1, 2));
        assert_eq!(
            images.pictures[0].first_frame().1,
            &[255, 0, 0, 255].repeat(2)
        );
        assert_eq!(
            images.pictures[1].first_frame(),
            images.pictures[0].first_frame()
        );
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| ImageView::new(images, request, Arc::default(), window, cx))
            })
        });
        cx.run_until_parked();
        let (_, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let view = view.read(cx);
            assert!(matches!(
                view.data.stats,
                super::ImageStats::Difference {
                    different: 0,
                    total: 2,
                    first_frame: true,
                    ..
                }
            ));
            let mask = view.data.mask.as_ref().unwrap().size(0);
            assert_eq!((mask.width.0, mask.height.0), (1, 2));
        });
    }

    #[gpui_test_core::test]
    fn loaded_images_have_an_exact_mask_and_keep_independent_zoom(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let paths = [temp.path().join("甲.png"), temp.path().join("乙.png")];
        let a = RgbaImage::from_pixel(40, 20, Rgba([0, 10, 40, 255]));
        let mut b = a.clone();
        b.put_pixel(0, 0, Rgba([50, 10, 40, 255]));
        a.save(&paths[0]).unwrap();
        b.save(&paths[1]).unwrap();
        let images = PreparedImages::open(&paths).unwrap();
        assert_eq!(
            images.pictures[0].image.as_bytes(0).unwrap()[..4],
            [40, 10, 0, 255]
        );
        assert!(images.mask.is_none());
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                window.resize(size(px(960.), px(600.)));
                cx.new(|cx| {
                    let mut view = ImageView::new(images, request, Arc::default(), window, cx);
                    assert!(view.comparing && !view.busy());
                    view.set_zoom(0, 2., cx);
                    view.toggle_diff(cx);
                    assert!(!view.difference);
                    view
                })
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                assert_eq!(
                    view.data.mask.as_ref().unwrap().as_bytes(0).unwrap()[..4],
                    [68, 68, 239, 255]
                );
                assert!(view.data.stats.message().contains("1 / 800"));
                assert_eq!(view.zoom, [2., 2.]);
                view.toggle_sync(cx);
                view.set_zoom(1, 1., cx);
                assert_eq!(view.zoom, [2., 1.]);
                view.toggle_diff(cx);
                assert!(view.difference);
            });
            window.draw(cx).clear(cx);
            view.update(cx, |view, cx| {
                view.toggle_diff(cx);
                view.set_fit(cx);
                assert!(view.fit && !view.difference);
                view.release(window, cx);
            });
        })
        .unwrap();
    }

    #[gpui_test_core::test]
    fn reload_updates_the_shown_mask_and_keeps_the_previous_pair_on_failure(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["left.png", "right.png"].map(|name| temp.path().join(name));
        let source = RgbaImage::from_pixel(2, 1, Rgba([120, 0, 0, 255]));
        for path in &paths {
            source.save(path).unwrap();
        }
        let prepared = PreparedImages::open(&paths).unwrap();
        let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                cx.new(|cx| ImageView::new(prepared, request, Arc::default(), window, cx))
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.toggle_diff(cx);
                assert!(view.difference);
                assert!(view.data.stats.message().contains("0 / 2"));
            });
        });
        let reload = |cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, cx| {
                view.update(cx, |view, cx| view.reload(window, cx))
            })
            .unwrap();
            cx.run_until_parked();
        };

        let mut changed = source;
        changed.put_pixel(1, 0, Rgba([120, 9, 0, 255]));
        changed.save(&paths[1]).unwrap();
        reload(cx);
        let last_mask = cx.update(|cx| {
            let view = view.read(cx);
            assert!(view.difference && !view.busy());
            assert!(view.data.stats.message().contains("1 / 2"));
            let mask = view.data.mask.clone().unwrap();
            assert_eq!(
                mask.as_bytes(0).unwrap(),
                [30, 30, 30, 255, 68, 68, 239, 255]
            );
            mask
        });

        fs::remove_file(&paths[1]).unwrap();
        reload(cx);
        cx.update(|cx| {
            let view = view.read(cx);
            assert!(view.error.is_some());
            assert!(view.difference && !view.busy());
            assert!(Arc::ptr_eq(view.data.mask.as_ref().unwrap(), &last_mask));
        });

        RgbaImage::from_pixel(1, 1, Rgba([0, 0, 0, 255]))
            .save(&paths[1])
            .unwrap();
        reload(cx);
        cx.update(|cx| {
            let view = view.read(cx);
            assert!(view.error.is_none());
            assert!(view.data.mask.is_none() && !view.difference);
            assert_eq!(view.data.pictures[1].dimensions, (1, 1));
        });
    }
}
