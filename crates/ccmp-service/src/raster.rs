//! Bounded raster input and the pixel comparison shared by both desktops.

use std::{
    fs::File,
    io::{Cursor, Read},
    num::NonZeroU32,
    path::Path,
};

use image::{
    AnimationDecoder, DynamicImage, Frame, Frames, ImageDecoder, ImageFormat, ImageReader, Limits,
    RgbaImage,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::{LoopCount, Orientation},
};

const MAX_ENCODED_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PIXELS: u64 = 80_000_000;
const MAX_ANIMATION_FRAMES: usize = 256;

pub const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "ico",
];

pub fn is_image_path(path: &Path) -> bool {
    ccmp_io::format_suffix(path).is_some_and(|ext| {
        IMAGE_EXTENSIONS
            .iter()
            .any(|known| ext.eq_ignore_ascii_case(known))
    })
}

pub struct RasterSource {
    bytes: Vec<u8>,
    pub format: ImageFormat,
    /// Display size after applying the image orientation.
    pub dimensions: (u32, u32),
    orientation: Orientation,
}

impl RasterSource {
    pub fn open(path: &Path) -> Result<Self, String> {
        let fail = |reason: &dyn std::fmt::Display| format!("{}: {reason}", path.display());
        let metadata = path.metadata().map_err(|error| fail(&error))?;
        if !metadata.is_file() {
            return Err(fail(&"not a regular image file"));
        }
        if metadata.len() > MAX_ENCODED_BYTES {
            return Err(fail(&"image exceeds 64 MiB"));
        }
        let file = File::open(path).map_err(|error| fail(&error))?;
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(MAX_ENCODED_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| fail(&error))?;
        if bytes.len() as u64 > MAX_ENCODED_BYTES {
            return Err(fail(&"image exceeds 64 MiB"));
        }
        let reader = ImageReader::new(Cursor::new(bytes.as_slice()))
            .with_guessed_format()
            .map_err(|error| fail(&error))?;
        let format = reader
            .format()
            .filter(|format| {
                matches!(
                    format,
                    ImageFormat::Png
                        | ImageFormat::Jpeg
                        | ImageFormat::Gif
                        | ImageFormat::WebP
                        | ImageFormat::Bmp
                        | ImageFormat::Tiff
                        | ImageFormat::Ico
                )
            })
            .ok_or_else(|| fail(&"unsupported or unrecognized image"))?;
        let (dimensions, orientation) = {
            let mut decoder = reader.into_decoder().map_err(|error| fail(&error))?;
            let (width, height) = decoder.dimensions();
            check_dimensions((width, height)).map_err(|error| fail(&error))?;
            // These formats are displayed with their orientation in WebView2.
            let orientation = if matches!(format, ImageFormat::Jpeg | ImageFormat::Png) {
                decoder.orientation().unwrap_or(Orientation::NoTransforms)
            } else {
                Orientation::NoTransforms
            };
            let dimensions = match orientation {
                Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH => (height, width),
                _ => (width, height),
            };
            (dimensions, orientation)
        };
        Ok(Self {
            bytes,
            format,
            dimensions,
            orientation,
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn size(&self) -> u64 {
        self.bytes.len() as u64
    }

    pub fn decode(&self) -> Result<DynamicImage, String> {
        let image = ImageReader::with_format(Cursor::new(&self.bytes), self.format)
            .decode()
            .map_err(|error| error.to_string())?;
        self.orient_still(image)
    }

    fn orient_still(&self, mut image: DynamicImage) -> Result<DynamicImage, String> {
        check_dimensions((image.width(), image.height()))?;
        image.apply_orientation(self.orientation);
        Ok(image)
    }

    fn frame_source(&self) -> Result<FrameSource<'_>, String> {
        let bytes = Cursor::new(self.bytes.as_slice());
        let error_message = |error: image::ImageError| error.to_string();
        let still = match self.format {
            ImageFormat::Gif => {
                let decoder = GifDecoder::new(bytes).map_err(error_message)?;
                // GIF repetitions need the application extension. Read it
                // only for an actual multi-frame preview.
                return Ok(FrameSource::Animated(decoder.into_frames(), None));
            }
            ImageFormat::WebP => {
                let decoder = WebPDecoder::new(bytes).map_err(error_message)?;
                if decoder.has_animation() {
                    return Ok(animated_frames(decoder));
                }
                decode_still(decoder).map_err(error_message)?
            }
            ImageFormat::Png => {
                let mut decoder =
                    PngDecoder::with_limits(bytes, Limits::default()).map_err(error_message)?;
                if decoder.is_apng().map_err(error_message)? {
                    // The checked canvas and cached-frame pixel limit govern
                    // playback. The decoder needs separate compositing buffers.
                    decoder
                        .set_limits(Limits::no_limits())
                        .map_err(error_message)?;
                    let apng = decoder.apng().map_err(error_message)?;
                    return Ok(animated_frames(apng));
                }
                decode_still(decoder).map_err(error_message)?
            }
            _ => return Ok(FrameSource::Still(self.decode()?.into_rgba8())),
        };
        Ok(FrameSource::Still(self.orient_still(still)?.into_rgba8()))
    }

    fn orient_frame(&self, mut frame: Frame) -> Frame {
        if self.orientation != Orientation::NoTransforms {
            // APNG decoding has already composited the frame onto its canvas.
            let mut image = DynamicImage::ImageRgba8(std::mem::take(frame.buffer_mut()));
            image.apply_orientation(self.orientation);
            *frame.buffer_mut() = image.into_rgba8();
        }
        frame
    }

    /// Decode the first displayed frame for pixel comparison.
    pub fn decode_first_frame(&self) -> Result<RgbaImage, String> {
        let image = match self.frame_source()? {
            FrameSource::Still(image) => image,
            FrameSource::Animated(mut frames, _) => {
                let first = frames
                    .next()
                    .ok_or("image contains no frames")?
                    .map_err(|error| error.to_string())?;
                check_dimensions(first.buffer().dimensions())?;
                return Ok(self.orient_frame(first).into_buffer());
            }
        };
        check_dimensions(image.dimensions())?;
        Ok(image)
    }

    pub fn decode_frames(&self) -> Result<RasterFrames, String> {
        self.decode_frames_up_to(MAX_PIXELS)
    }

    /// Retain a complete small animation, or the first displayed frame of a
    /// larger animation that the caller can continue with `stream_animation`.
    pub fn decode_frames_up_to(&self, cached_pixels: u64) -> Result<RasterFrames, String> {
        let (animation, plays) = match self.frame_source()? {
            FrameSource::Still(image) => {
                return Ok(RasterFrames {
                    frames: vec![Frame::new(image)],
                    limited: false,
                    plays: None,
                });
            }
            FrameSource::Animated(frames, plays) => (frames, plays),
        };
        let mut frames = vec![];
        let mut pixels = 0u64;
        let limit = cached_pixels.min(MAX_PIXELS);
        for frame in animation {
            let frame = frame.map_err(|error| error.to_string())?;
            let (w, h) = frame.buffer().dimensions();
            pixels += u64::from(w) * u64::from(h);
            if !frames.is_empty() && (frames.len() == MAX_ANIMATION_FRAMES || pixels > limit) {
                frames.truncate(1);
                return Ok(RasterFrames {
                    frames,
                    limited: true,
                    plays: None,
                });
            }
            check_dimensions((w, h))?;
            frames.push(self.orient_frame(frame));
        }
        if frames.is_empty() {
            return Err("image contains no frames".into());
        }
        let plays = if frames.len() > 1 {
            self.play_count(plays)
        } else {
            plays
        };
        Ok(RasterFrames {
            frames,
            limited: false,
            plays,
        })
    }

    fn play_count(&self, decoder_plays: Option<NonZeroU32>) -> Option<NonZeroU32> {
        if self.format == ImageFormat::Gif {
            match gif_repetitions(&self.bytes) {
                Some(0) => None,
                Some(repeats) => NonZeroU32::new(u32::from(repeats) + 1),
                None => Some(NonZeroU32::MIN),
            }
        } else {
            decoder_plays
        }
    }

    /// Decode composited frames following an already presented frame. The
    /// caller can block delivery until ready and cancel between decoded frames.
    pub fn stream_animation(
        &self,
        after: AnimationPosition,
        cancelled: impl Fn() -> bool,
        mut present: impl FnMut(AnimationPosition, Frame) -> bool,
    ) -> Result<(), String> {
        let FrameSource::Animated(mut frames, plays) = self.frame_source()? else {
            return Err("image is not animated".into());
        };
        let plays = self.play_count(plays).map(|count| u64::from(count.get()));
        let mut play = after.play;
        let mut skip = after.frame.saturating_add(1);
        while plays.is_none_or(|count| play < count) {
            let mut index = 0;
            while !cancelled() {
                let Some(frame) = frames.next() else {
                    break;
                };
                let frame = frame.map_err(|error| error.to_string())?;
                if index >= skip {
                    check_dimensions(frame.buffer().dimensions())?;
                    let position = AnimationPosition { play, frame: index };
                    if !present(position, self.orient_frame(frame)) {
                        return Ok(());
                    }
                }
                index += 1;
            }
            if cancelled() {
                break;
            }
            if index == 0 || index < skip {
                return Err("animation frame is unavailable".into());
            }
            play = play.saturating_add(1);
            if plays.is_some_and(|count| play >= count) {
                break;
            }
            let FrameSource::Animated(next, _) = self.frame_source()? else {
                return Err("image is not animated".into());
            };
            frames = next;
            skip = 0;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnimationPosition {
    /// Zero-based playback iteration.
    pub play: u64,
    /// Zero-based frame within the iteration.
    pub frame: usize,
}

enum FrameSource<'a> {
    Still(RgbaImage),
    Animated(Frames<'a>, Option<NonZeroU32>),
}

fn animated_frames<'a>(decoder: impl AnimationDecoder<'a>) -> FrameSource<'a> {
    let plays = match decoder.loop_count() {
        LoopCount::Infinite => None,
        LoopCount::Finite(plays) => Some(plays),
    };
    FrameSource::Animated(decoder.into_frames(), plays)
}

/// Read GIF loop metadata from application blocks without decoding pixels.
fn gif_repetitions(bytes: &[u8]) -> Option<u16> {
    let (header, bytes) = bytes.split_at_checked(13)?;
    let mut blocks = bytes.get(gif_color_table_bytes(header[10])..)?;
    let mut repetitions = None;
    while let Some((&kind, bytes)) = blocks.split_first() {
        let data = match kind {
            0x21 => {
                let (&label, data) = bytes.split_first()?;
                if label == 0xff
                    && let Some([11, name @ .., 3, 1, lo, hi]) = data.get(..16)
                    && matches!(name, b"NETSCAPE2.0" | b"ANIMEXTS1.0")
                {
                    repetitions = Some(u16::from_le_bytes([*lo, *hi]));
                }
                data
            }
            0x2c => {
                let (descriptor, data) = bytes.split_at_checked(9)?;
                // One LZW code size byte follows the optional local palette.
                data.get(gif_color_table_bytes(descriptor[8]) + 1..)?
            }
            _ => break,
        };
        blocks = gif_after_sub_blocks(data)?;
    }
    repetitions
}

fn gif_color_table_bytes(packed: u8) -> usize {
    if packed & 0x80 == 0 {
        0
    } else {
        6 << usize::from(packed & 7)
    }
}

fn gif_after_sub_blocks(mut bytes: &[u8]) -> Option<&[u8]> {
    loop {
        let (&len, rest) = bytes.split_first()?;
        if len == 0 {
            return Some(rest);
        }
        bytes = rest.get(usize::from(len)..)?;
    }
}

fn decode_still(mut decoder: impl ImageDecoder) -> image::ImageResult<DynamicImage> {
    // Keep ImageReader's allocation limit when reusing the decoder that
    // checked whether this PNG or WebP is animated.
    let mut limits = Limits::default();
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    DynamicImage::from_decoder(decoder)
}

fn check_dimensions((width, height): (u32, u32)) -> Result<(), &'static str> {
    if width == 0 || height == 0 {
        return Err("image dimensions must be nonzero");
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("image exceeds 80 megapixels");
    }
    Ok(())
}

pub struct RasterFrames {
    pub frames: Vec<Frame>,
    pub limited: bool,
    /// Total plays including the first, or no limit for an animated preview.
    pub plays: Option<NonZeroU32>,
}

pub struct PixelDiff {
    pub width: u32,
    pub height: u32,
    pub different: u64,
    pub total: u64,
    pub ratio: f64,
    pub mask: Option<RgbaImage>,
    pub message: Option<String>,
}

pub fn compare(left: &RgbaImage, right: &RgbaImage) -> Result<PixelDiff, String> {
    compare_channels::<0>(
        left.dimensions(),
        left.as_raw(),
        right.dimensions(),
        right.as_raw(),
    )
}

/// Compare tightly packed BGRA frames without making RGBA copies of renderer
/// buffers. The result mask is RGBA, the same as for decoded image inputs.
pub fn compare_bgra(
    left: ((u32, u32), &[u8]),
    right: ((u32, u32), &[u8]),
) -> Result<PixelDiff, String> {
    compare_channels::<2>(left.0, left.1, right.0, right.1)
}

fn compare_channels<const RED: usize>(
    left_size: (u32, u32),
    left: &[u8],
    right_size: (u32, u32),
    right: &[u8],
) -> Result<PixelDiff, String> {
    let (width, height) = left_size;
    let (w, h) = right_size;
    check_dimensions(left_size)?;
    check_dimensions(right_size)?;
    let total = u64::from(width) * u64::from(height);
    let bytes = total as usize * 4;
    let left = left.get(..bytes).ok_or("incomplete left pixel buffer")?;
    let right = right
        .get(..(u64::from(w) * u64::from(h)) as usize * 4)
        .ok_or("incomplete right pixel buffer")?;
    if left_size != right_size {
        return Ok(PixelDiff {
            width,
            height,
            different: 0,
            total,
            ratio: 0.,
            mask: None,
            message: Some(format!(
                "dimensions differ: {width} × {height} vs {w} × {h}"
            )),
        });
    }
    let mut different = 0u64;
    let mut mask = Vec::with_capacity(bytes);
    let (left_pixels, _) = left.as_chunks::<4>();
    let (right_pixels, _) = right.as_chunks::<4>();
    for (a, b) in left_pixels.iter().zip(right_pixels) {
        if a[0].abs_diff(b[0]) > 8 || a[1].abs_diff(b[1]) > 8 || a[2].abs_diff(b[2]) > 8 {
            different += 1;
            mask.extend_from_slice(&[239, 68, 68, 255]);
        } else {
            let grey = (a[RED] / 4).max(12);
            mask.extend_from_slice(&[grey, grey, grey, 255]);
        }
    }
    Ok(PixelDiff {
        width,
        height,
        different,
        total,
        ratio: different as f64 / total as f64,
        mask: RgbaImage::from_vec(width, height, mask),
        message: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exif_orientation(value: u8) -> Vec<u8> {
        // Little-endian TIFF header followed by IFD0 with one SHORT entry.
        vec![
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 1, 3, 0, 1, 0, 0, 0, value, 0, 0, 0, 0, 0,
            0, 0,
        ]
    }

    #[test]
    fn jpeg_orientation_matches_the_pixel_dimensions_and_preview() {
        use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};

        let temp = tempfile::tempdir().unwrap();
        let photo = temp.path().join("照片.jpg");
        let reference = temp.path().join("旋正.png");
        let pixels = image::RgbImage::from_fn(32, 16, |x, y| {
            image::Rgb([(x * 7) as u8, (y * 13) as u8, 64])
        });
        let mut tagged = JpegEncoder::new_with_quality(File::create(&photo).unwrap(), 95);
        tagged.set_exif_metadata(exif_orientation(6)).unwrap();
        tagged
            .write_image(pixels.as_raw(), 32, 16, ExtendedColorType::Rgb8)
            .unwrap();
        // Decode the same compressed pixels so the comparison isolates rotation.
        let raw = image::open(&photo).unwrap().into_rgba8();
        let upright = RgbaImage::from_fn(16, 32, |x, y| *raw.get_pixel(y, 15 - x));
        upright.save(&reference).unwrap();

        let source = RasterSource::open(&photo).unwrap();
        assert_eq!(source.dimensions, (16, 32));
        assert_eq!(source.decode().unwrap().into_rgba8(), upright);
        let first = source.decode_first_frame().unwrap();
        let preview = source.decode_frames().unwrap();
        assert_eq!(first, upright);
        assert_eq!(preview.frames[0].buffer(), &upright);
        let reference = RasterSource::open(&reference)
            .unwrap()
            .decode_first_frame()
            .unwrap();
        let difference = compare(&first, &reference).unwrap();
        assert_eq!((difference.different, difference.total), (0, 512));
        assert!(difference.mask.is_some());
    }

    #[test]
    fn png_orientation_applies_each_exif_transform_once() {
        use image::{ExtendedColorType, ImageEncoder, Rgba, codecs::png::PngEncoder};

        let temp = tempfile::tempdir().unwrap();
        let pixels = RgbaImage::from_fn(3, 2, |x, y| Rgba([(1 + x + 3 * y) as u8, 0, 0, 255]));
        for (value, size, order) in [
            (1, (3, 2), [1, 2, 3, 4, 5, 6]),
            (2, (3, 2), [3, 2, 1, 6, 5, 4]),
            (3, (3, 2), [6, 5, 4, 3, 2, 1]),
            (4, (3, 2), [4, 5, 6, 1, 2, 3]),
            (5, (2, 3), [1, 4, 2, 5, 3, 6]),
            (6, (2, 3), [4, 1, 5, 2, 6, 3]),
            (7, (2, 3), [6, 3, 5, 2, 4, 1]),
            (8, (2, 3), [3, 6, 2, 5, 1, 4]),
            (9, (3, 2), [1, 2, 3, 4, 5, 6]),
        ] {
            let path = temp.path().join(format!("orientation-{value}.png"));
            let mut encoder = PngEncoder::new(File::create(&path).unwrap());
            encoder.set_exif_metadata(exif_orientation(value)).unwrap();
            encoder
                .write_image(pixels.as_raw(), 3, 2, ExtendedColorType::Rgba8)
                .unwrap();
            let source = RasterSource::open(&path).unwrap();
            let expected = RgbaImage::from_fn(size.0, size.1, |x, y| {
                Rgba([order[(y * size.0 + x) as usize], 0, 0, 255])
            });
            assert_eq!(source.dimensions, size, "EXIF orientation {value}");
            assert_eq!(source.decode().unwrap().into_rgba8(), expected);
            assert_eq!(source.decode_first_frame().unwrap(), expected);
            assert_eq!(
                source.decode_frames().unwrap().frames[0].buffer(),
                &expected
            );
        }
    }

    #[test]
    fn apng_orientation_preserves_the_first_displayed_frame_and_playback_timing() {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["original.png", "vertical.png"].map(|name| temp.path().join(name));
        for (path, bytes) in paths.iter().zip([
            include_bytes!("../../../tests/fixtures/apng-default-image.png").as_slice(),
            include_bytes!("../../../tests/fixtures/apng-exif-rotation.png").as_slice(),
        ]) {
            std::fs::write(path, bytes).unwrap();
        }
        let [original, oriented] = paths.map(|path| RasterSource::open(&path).unwrap());
        assert_eq!(oriented.dimensions, (1, 2));
        let unrotated = original.decode_frames().unwrap();
        let rotated = oriented.decode_frames().unwrap();
        assert_eq!(rotated.plays, unrotated.plays);
        assert!(!rotated.limited);
        assert_eq!(rotated.frames.len(), 2);
        assert_eq!(
            &oriented.decode_first_frame().unwrap(),
            rotated.frames[0].buffer()
        );
        for (expected, actual) in unrotated.frames.iter().zip(&rotated.frames) {
            assert_eq!(actual.delay(), expected.delay());
            assert_eq!((actual.left(), actual.top()), (0, 0));
            let expected = image::imageops::rotate90(expected.buffer());
            assert_eq!(actual.buffer(), &expected);
        }
    }

    #[test]
    fn long_gif_streams_beyond_the_cache_cap_and_resumes_the_current_play() {
        use image::{
            Delay, Rgba,
            codecs::gif::{GifEncoder, Repeat},
        };

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("长动画.gif");
        const COUNT: usize = MAX_ANIMATION_FRAMES + 3;
        {
            let mut encoder = GifEncoder::new(File::create(&path).unwrap());
            encoder.set_repeat(Repeat::Finite(1)).unwrap();
            encoder
                .encode_frames((0..COUNT).map(|index| {
                    let color = if index % 2 == 0 {
                        [255, 0, 0, 255]
                    } else {
                        [0, 0, 255, 255]
                    };
                    Frame::from_parts(
                        RgbaImage::from_pixel(2, 1, Rgba(color)),
                        0,
                        0,
                        Delay::from_numer_denom_ms(20, 1),
                    )
                }))
                .unwrap();
        }
        let source = RasterSource::open(&path).unwrap();
        let cached = source.decode_frames().unwrap();
        assert_eq!(cached.frames.len(), 1);
        assert!(cached.limited);
        let cached_with_pixel_budget = source.decode_frames_up_to(2).unwrap();
        assert_eq!(
            cached_with_pixel_budget.frames[0].buffer(),
            cached.frames[0].buffer()
        );
        assert!(cached_with_pixel_budget.limited);
        let mut positions = Vec::new();
        source
            .stream_animation(
                AnimationPosition::default(),
                || false,
                |position, frame| {
                    let expected = if position.frame % 2 == 0 {
                        [255, 0, 0, 255]
                    } else {
                        [0, 0, 255, 255]
                    };
                    assert_eq!(frame.buffer().get_pixel(0, 0).0, expected);
                    assert_eq!(
                        std::time::Duration::from(frame.delay()),
                        std::time::Duration::from_millis(20)
                    );
                    positions.push(position);
                    true
                },
            )
            .unwrap();
        assert_eq!(positions.len(), COUNT * 2 - 1);
        assert_eq!(
            positions[COUNT - 2],
            AnimationPosition {
                play: 0,
                frame: COUNT - 1
            }
        );
        assert_eq!(
            positions[COUNT - 1],
            AnimationPosition { play: 1, frame: 0 }
        );
        assert_eq!(
            positions.last().copied(),
            Some(AnimationPosition {
                play: 1,
                frame: COUNT - 1
            })
        );

        let mut resumed = Vec::new();
        source
            .stream_animation(
                AnimationPosition {
                    play: 1,
                    frame: COUNT - 3,
                },
                || false,
                |position, _| {
                    resumed.push(position);
                    true
                },
            )
            .unwrap();
        assert_eq!(&resumed, &positions[positions.len() - 2..]);
        let calls = std::cell::Cell::new(0);
        source
            .stream_animation(
                AnimationPosition {
                    play: 0,
                    frame: 128,
                },
                || {
                    calls.set(calls.get() + 1);
                    calls.get() > 3
                },
                |_, _| panic!("cancelled while catching up to an earlier frame"),
            )
            .unwrap();
        assert!(calls.get() < 10);
    }

    #[test]
    fn streaming_apng_and_webp_match_cached_composited_frames() {
        let temp = tempfile::tempdir().unwrap();
        for (name, bytes) in [
            (
                "finite.png",
                include_bytes!("../../../tests/fixtures/animation-finite.png").as_slice(),
            ),
            (
                "finite.webp",
                include_bytes!("../../../tests/fixtures/animation-finite.webp").as_slice(),
            ),
        ] {
            let path = temp.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let source = RasterSource::open(&path).unwrap();
            let sample = source.decode_frames().unwrap();
            assert!(sample.frames.len() > 1);
            let plays = sample.plays.unwrap().get() as usize;
            let mut count = 1;
            source
                .stream_animation(
                    AnimationPosition::default(),
                    || false,
                    |position, frame| {
                        let expected = &sample.frames[count % sample.frames.len()];
                        assert_eq!(frame.buffer(), expected.buffer(), "{name}");
                        assert_eq!(frame.delay(), expected.delay());
                        assert_eq!(position.play as usize, count / sample.frames.len());
                        assert_eq!(position.frame, count % sample.frames.len());
                        count += 1;
                        true
                    },
                )
                .unwrap();
            assert_eq!(count, plays * sample.frames.len());
        }
    }

    #[test]
    fn gif_play_count_includes_the_first_pass_and_handles_late_extensions() {
        use image::codecs::gif::{GifEncoder, Repeat};

        let temp = tempfile::tempdir().unwrap();
        let gif = temp.path().join("动画.gif");
        let cases = [
            (None, false, Some(1)),
            (Some(Repeat::Finite(u16::MAX)), false, Some(65_536)),
            (Some(Repeat::Finite(2)), true, Some(3)),
            (Some(Repeat::Infinite), false, None),
        ];
        for (repeat, move_extension, expected_plays) in cases {
            let mut bytes = Vec::new();
            {
                let mut encoder = GifEncoder::new(&mut bytes);
                if let Some(repeat) = repeat {
                    encoder.set_repeat(repeat).unwrap();
                }
                let frames = [[255, 0, 0, 255], [0, 0, 255, 255]]
                    .map(|rgba| Frame::new(RgbaImage::from_pixel(2, 1, image::Rgba(rgba))));
                encoder.encode_frames(frames).unwrap();
            }
            if move_extension {
                let name = bytes
                    .windows(11)
                    .position(|id| id == b"NETSCAPE2.0")
                    .unwrap();
                let mut extension: Vec<u8> = bytes.drain(name - 3..name + 16).collect();
                extension[3..14].copy_from_slice(b"ANIMEXTS1.0");
                assert_eq!(bytes.pop(), Some(0x3b));
                bytes.extend(extension);
                bytes.push(0x3b);
            }
            std::fs::write(&gif, bytes).unwrap();
            let frames = RasterSource::open(&gif).unwrap().decode_frames().unwrap();
            assert_eq!(frames.plays.map(NonZeroU32::get), expected_plays);
            assert_eq!(frames.frames.len(), 2);
        }
    }

    #[test]
    fn apng_and_webp_play_counts_include_the_first_pass() {
        let temp = tempfile::tempdir().unwrap();
        let samples = [
            (
                "animation.png",
                &include_bytes!("../../../tests/fixtures/animation-finite.png")[..],
                0,
            ),
            (
                "animation.webp",
                &include_bytes!("../../../tests/fixtures/animation-finite.webp")[..],
                1,
            ),
        ];
        for (name, data, channel_tolerance) in samples {
            let path = temp.path().join(name);
            std::fs::write(&path, data).unwrap();
            let frames = RasterSource::open(&path).unwrap().decode_frames().unwrap();
            assert_eq!(frames.plays.map(NonZeroU32::get), Some(2), "{name}");
            assert_eq!(frames.frames.len(), 2);
            // The WebP compositor can round a blended channel by one level.
            for (frame, expected) in frames.frames.iter().zip([[255, 0, 0], [0, 0, 255]]) {
                let [r, g, b, alpha] = frame.buffer().get_pixel(0, 0).0;
                assert_eq!(alpha, 255, "{name}");
                assert!(
                    [r, g, b]
                        .into_iter()
                        .zip(expected)
                        .all(|(actual, channel)| { actual.abs_diff(channel) <= channel_tolerance }),
                    "{name}: expected {expected:?}, got {:?}",
                    [r, g, b]
                );
            }
        }
    }

    #[test]
    fn apng_first_frame_skips_the_default_image() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("动画.png");
        std::fs::write(
            &path,
            include_bytes!("../../../tests/fixtures/apng-default-image.png"),
        )
        .unwrap();
        let source = RasterSource::open(&path).unwrap();
        let cover = source.decode().unwrap().into_rgba8();
        let first = source.decode_first_frame().unwrap();
        let frames = source.decode_frames().unwrap();
        assert_eq!(cover.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(first.get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(frames.frames.len(), 2);
        assert!(!frames.limited);
        assert_eq!(&first, frames.frames[0].buffer());
        assert_eq!(
            frames.frames[1].buffer().get_pixel(0, 0).0,
            [0, 255, 0, 255]
        );
        assert_eq!(compare(&cover, &first).unwrap().different, 2);
    }

    #[test]
    fn static_png_and_webp_have_identical_preview_and_comparison_pixels() {
        let temp = tempfile::tempdir().unwrap();
        let original = RgbaImage::from_raw(2, 1, vec![90, 30, 160, 255, 78, 8, 45, 128]).unwrap();
        for format in ["png", "webp"] {
            let path = temp.path().join(format!("static.{format}"));
            original.save(&path).unwrap();
            let source = RasterSource::open(&path).unwrap();
            let decoded = source.decode().unwrap().into_rgba8();
            let frames = source.decode_frames().unwrap();
            assert_eq!(decoded, original);
            assert_eq!(source.decode_first_frame().unwrap(), decoded);
            assert_eq!(frames.frames.len(), 1);
            assert!(!frames.limited);
            assert_eq!(frames.frames[0].buffer(), &decoded);
        }
    }

    #[test]
    fn decoded_pixel_map_preserves_the_comparison_tolerance_and_dimensions() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("甲.PNG");
        let b = temp.path().join("乙.png");
        RgbaImage::from_raw(2, 1, vec![24, 8, 0, 255, 80, 0, 0, 200])
            .unwrap()
            .save(&a)
            .unwrap();
        RgbaImage::from_raw(2, 1, vec![32, 0, 0, 5, 89, 0, 0, 200])
            .unwrap()
            .save(&b)
            .unwrap();
        let left = RasterSource::open(&a).unwrap().decode_frames().unwrap();
        let right = RasterSource::open(&b).unwrap().decode_frames().unwrap();
        let left = left.frames[0].buffer();
        let right = right.frames[0].buffer();
        let diff = compare(left, right).unwrap();
        assert_eq!((diff.different, diff.total, diff.ratio), (1, 2, 0.5));
        assert_eq!(
            diff.mask.unwrap().as_raw(),
            &[12, 12, 12, 255, 239, 68, 68, 255]
        );
        assert!(compare(left, &RgbaImage::new(2, 2)).unwrap().mask.is_none());
    }

    #[test]
    fn cached_bgra_and_decoded_rgba_produce_the_same_pixel_map() {
        let left = RgbaImage::from_raw(2, 1, vec![120, 54, 8, 255, 40, 12, 3, 255]).unwrap();
        let right = RgbaImage::from_raw(2, 1, vec![128, 54, 8, 0, 40, 12, 12, 255]).unwrap();
        let expected = compare(&left, &right).unwrap();
        let left_cache = [8, 54, 120, 255, 3, 12, 40, 255];
        let right_cache = [8, 54, 128, 0, 12, 12, 40, 255];
        let actual = compare_bgra(((2, 1), &left_cache), ((2, 1), &right_cache)).unwrap();
        assert_eq!((actual.different, actual.total, actual.ratio), (1, 2, 0.5));
        assert_eq!(actual.mask, expected.mask);
        assert_eq!(
            actual.mask.unwrap().into_raw(),
            [30, 30, 30, 255, 239, 68, 68, 255]
        );
        assert!(compare_bgra(((2, 1), &left_cache), ((2, 1), &right_cache[..7])).is_err());
        assert!(
            compare_bgra(((2, 1), &left_cache), ((1, 2), &right_cache))
                .unwrap()
                .mask
                .is_none()
        );
    }

    #[test]
    fn oversized_and_invalid_inputs_are_rejected_before_decoding() {
        let tmp = tempfile::tempdir().unwrap();
        let big = tmp.path().join("big.png");
        File::create(&big)
            .unwrap()
            .set_len(MAX_ENCODED_BYTES + 1)
            .unwrap();
        assert!(RasterSource::open(&big).err().unwrap().contains("64 MiB"));
        let invalid = tmp.path().join("invalid.png");
        std::fs::write(&invalid, b"not an image").unwrap();
        assert!(RasterSource::open(&invalid).is_err());
    }
}
