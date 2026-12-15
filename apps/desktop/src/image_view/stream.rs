use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_channel::{Receiver, Sender, TryRecvError};
use ccmp_service::raster::{AnimationPosition, RasterSource};
use gpui_kit::{Context, RenderImage, Task, Window};

use super::{ImageView, Picture, bgra, playback::frame_delay};

struct StreamFrame {
    position: AnimationPosition,
    image: Arc<RenderImage>,
    delay: Duration,
}

enum Event {
    Frame(StreamFrame),
    Finished,
    Failed(String),
}

struct Decoder {
    next: Sender<()>,
    frames: Receiver<Event>,
}

impl Decoder {
    fn start(source: Arc<RasterSource>, after: AnimationPosition) -> Result<Self, String> {
        let (next, demand) = async_channel::bounded(1);
        let (output, frames) = async_channel::bounded(1);
        // The image decoder's iterator stays on its owning thread. It waits
        // for the UI to consume each frame before decoding another one.
        std::thread::Builder::new()
            .name("ccmp-animation".into())
            .spawn(move || {
                let result = source.stream_animation(
                    after,
                    || output.is_closed(),
                    |position, mut frame| {
                        let delay = frame_delay(frame.delay());
                        bgra(frame.buffer_mut());
                        let image = Arc::new(RenderImage::new([frame]));
                        let ready = Event::Frame(StreamFrame {
                            position,
                            image,
                            delay,
                        });
                        output.send_blocking(ready).is_ok() && demand.recv_blocking().is_ok()
                    },
                );
                let event = result.err().map_or(Event::Finished, Event::Failed);
                let _ = output.send_blocking(event);
            })
            .map_err(|error| error.to_string())?;
        Ok(Self { next, frames })
    }
}

pub(super) struct StreamPlayback {
    position: AnimationPosition,
    pub(super) image: Option<Arc<RenderImage>>,
    decoder: Option<Decoder>,
    waiter: Option<Task<()>>,
    ready: Option<Event>,
    remaining: Duration,
    deadline: Option<Instant>,
    finished: bool,
}

impl StreamPlayback {
    pub(super) fn new(picture: &Picture) -> Option<Self> {
        picture.stream.as_ref()?;
        Some(Self {
            position: AnimationPosition::default(),
            image: None,
            decoder: None,
            waiter: None,
            ready: None,
            remaining: frame_delay(picture.image.delay(0)),
            deadline: None,
            finished: false,
        })
    }

    pub(super) fn pause(&mut self, now: Instant) {
        if let Some(deadline) = self.deadline.take() {
            self.remaining = deadline.saturating_duration_since(now);
        }
    }

    pub(super) fn stop_decoder(&mut self) {
        self.waiter = None;
        if let Some(decoder) = self.decoder.take() {
            decoder.frames.close();
        }
        self.ready = None;
    }

    fn finish(&mut self) {
        self.finished = true;
        self.deadline = None;
        self.stop_decoder();
    }
}

impl ImageView {
    pub(super) fn advance_stream(
        &mut self,
        side: usize,
        now: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Instant> {
        let stream = self.streams[side].as_mut()?;
        if stream.finished {
            return None;
        }
        if stream.decoder.is_none() {
            let source = self.data.pictures[side].stream.as_ref()?.clone();
            match Decoder::start(source, stream.position) {
                Ok(decoder) => stream.decoder = Some(decoder),
                Err(error) => {
                    stream.finish();
                    self.error = Some(error);
                    return None;
                }
            }
        }
        let deadline = *stream.deadline.get_or_insert(now + stream.remaining);
        if deadline > now {
            return Some(deadline);
        }
        let decoder = stream.decoder.as_ref().unwrap();
        let event = stream
            .ready
            .take()
            .or_else(|| match decoder.frames.try_recv() {
                Ok(event) => Some(event),
                Err(TryRecvError::Closed) => Some(Event::Finished),
                Err(TryRecvError::Empty) => None,
            });
        match event {
            Some(Event::Frame(frame)) => {
                if let Some(previous) = stream.image.replace(frame.image) {
                    cx.drop_image(previous, Some(window));
                }
                stream.position = frame.position;
                let deadline = now + frame.delay;
                stream.deadline = Some(deadline);
                let _ = decoder.next.try_send(());
                Some(deadline)
            }
            Some(Event::Finished) => {
                stream.finish();
                None
            }
            Some(Event::Failed(error)) => {
                stream.finish();
                self.error = Some(error);
                None
            }
            None => {
                if stream.waiter.is_none() {
                    let frames = decoder.frames.clone();
                    stream.waiter = Some(cx.spawn_in(window, async move |view, cx| {
                        let event = frames.recv().await.unwrap_or(Event::Finished);
                        let _ = view.update_in(cx, |view, _, cx| {
                            let Some(stream) = &mut view.streams[side] else {
                                return;
                            };
                            if stream
                                .decoder
                                .as_ref()
                                .is_some_and(|decoder| decoder.frames.same_channel(&frames))
                            {
                                stream.ready = Some(event);
                                if let Some(waiter) = stream.waiter.take() {
                                    waiter.detach();
                                }
                                cx.notify();
                            }
                        });
                    }));
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };

    use gpui_kit::{AppContext, TestAppContext, WindowOptions};
    use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};

    use super::{AnimationPosition, ImageView, Receiver};
    use crate::{
        image_view::{ImageStats, PreparedImages},
        workbench::{OpenMode, OpenRequest},
    };

    #[gpui_test_core::test]
    fn streamed_animation_resumes_its_frame_and_stops_the_worker_when_closed(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let paths = ["long.gif", "first.png"].map(|name| temp.path().join(name));
        let red = RgbaImage::from_pixel(2, 1, Rgba([255, 0, 0, 255]));
        let blue = RgbaImage::from_pixel(2, 1, Rgba([0, 0, 255, 255]));
        {
            let mut encoder = GifEncoder::new(fs::File::create(&paths[0]).unwrap());
            encoder
                .encode_frames((0..260).map(|index| {
                    let pixels = if index % 2 == 0 { &red } else { &blue };
                    Frame::from_parts(pixels.clone(), 0, 0, Delay::from_numer_denom_ms(20, 1))
                }))
                .unwrap();
        }
        red.save(&paths[1]).unwrap();
        let images = PreparedImages::open(&paths).unwrap();
        assert!(images.pictures[0].stream.is_some());
        assert_eq!(images.pictures[0].image.frame_count(), 1);
        let pending_window = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let request = OpenRequest::new(paths.to_vec(), OpenMode::Image);
                cx.new(|cx| ImageView::new(images, request, Default::default(), window, cx))
            })
        });
        cx.run_until_parked();
        let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
        cx.update_window(window, |_, window, _| window.activate_window())
            .unwrap();

        let draw = |cx: &mut TestAppContext, ms| {
            cx.executor().advance_clock(Duration::from_millis(ms));
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx);
                let view = view.read(cx);
                assert!(view.error.is_none());
                let stream = view.streams[0].as_ref().unwrap();
                stream.position
            })
            .unwrap()
        };
        let decoder_frames = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                view.read(cx).streams[0]
                    .as_ref()
                    .unwrap()
                    .decoder
                    .as_ref()
                    .unwrap()
                    .frames
                    .clone()
            })
        };
        let wait_for_frame = |frames: &Receiver<_>| {
            let started = Instant::now();
            while frames.is_empty() {
                assert!(!frames.is_closed() && started.elapsed() < Duration::from_secs(5));
                thread::sleep(Duration::from_millis(1));
            }
        };
        let set_visible = |cx: &mut TestAppContext, visible| {
            cx.update(|cx| view.update(cx, |view, cx| view.set_visible(visible, cx)));
        };

        assert_eq!(draw(cx, 0).frame, 0);
        let first_decoder = decoder_frames(cx);
        wait_for_frame(&first_decoder);
        assert_eq!(draw(cx, 20).frame, 1);
        assert_eq!(draw(cx, 7).frame, 1);
        set_visible(cx, false);
        assert!(first_decoder.is_closed());
        assert_eq!(draw(cx, 500), AnimationPosition { play: 0, frame: 1 });
        set_visible(cx, true);
        assert_eq!(draw(cx, 0).frame, 1);
        let resumed_decoder = decoder_frames(cx);
        assert!(!resumed_decoder.same_channel(&first_decoder));
        wait_for_frame(&resumed_decoder);
        assert_eq!(draw(cx, 12).frame, 1);
        assert_eq!(draw(cx, 1).frame, 2);
        cx.update(|cx| {
            let view = view.read(cx);
            let image = view.streams[0].as_ref().unwrap().image.as_ref().unwrap();
            assert_eq!(&image.as_bytes(0).unwrap()[..4], &[0, 0, 255, 255]);
            assert!(matches!(
                view.data.stats,
                ImageStats::Difference {
                    different: 0,
                    first_frame: true,
                    ..
                }
            ));
        });

        cx.update_window(window, |_, window, cx| {
            view.update(cx, |view, cx| view.release(window, cx));
        })
        .unwrap();
        assert!(resumed_decoder.is_closed());
    }
}
