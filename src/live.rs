use crate::codec::{Codec, Settings, convert_bgra, failure};
use crate::preview::{HEIGHT, Image, WIDTH};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;
use windows::core::{Error, Result};

const SETTINGS: Settings = Settings {
    width: WIDTH,
    height: HEIGHT,
    fps: 8,
    bitrate: 900_000,
    low_latency: true,
};
const MAX_TIMESTAMPS: usize = 16;

type Frame = (Image, Instant);

#[derive(Default)]
struct Queue {
    input: Option<Frame>,
    output: Option<Frame>,
    replaced: u64,
    generation: u64,
    stopped: bool,
    error: Option<Error>,
}

type Mailbox = (Mutex<Queue>, Condvar);

pub(crate) struct Worker {
    mailbox: Arc<Mailbox>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(crate) fn start() -> Result<Self> {
        let mailbox = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let worker = Arc::clone(&mailbox);
        let thread = thread::Builder::new()
            .name("zenden-codec".into())
            .spawn(move || {
                if let Err(error) = encode_loop(&worker)
                    && let Ok(mut queue) = worker.0.lock()
                {
                    queue.input = None;
                    queue.output = None;
                    queue.error = Some(error);
                }
            })
            .map_err(Error::from)?;
        Ok(Self {
            mailbox,
            thread: Some(thread),
        })
    }

    pub(crate) fn offer(&self, frame: Frame) -> Result<()> {
        let mut queue = self
            .mailbox
            .0
            .lock()
            .map_err(|_| failure("Codec queue failed"))?;
        if let Some(error) = queue.error.take() {
            return Err(error);
        }
        if queue.input.replace(frame).is_some() {
            queue.replaced += 1;
        }
        self.mailbox.1.notify_one();
        Ok(())
    }

    pub(crate) fn take(&self) -> Result<(Option<Frame>, u64)> {
        let mut queue = self
            .mailbox
            .0
            .lock()
            .map_err(|_| failure("Codec queue failed"))?;
        if let Some(error) = queue.error.take() {
            return Err(error);
        }
        Ok((queue.output.take(), queue.replaced))
    }

    pub(crate) fn invalidate(&self) -> Result<()> {
        let mut queue = self
            .mailbox
            .0
            .lock()
            .map_err(|_| failure("Codec queue failed"))?;
        queue.generation = queue.generation.wrapping_add(1);
        queue.input = None;
        queue.output = None;
        Ok(())
    }

    pub(crate) fn stop(mut self) -> Option<JoinHandle<()>> {
        self.cancel();
        self.thread.take()
    }

    fn cancel(&self) {
        if let Ok(mut queue) = self.mailbox.0.lock() {
            queue.stopped = true;
            queue.input = None;
            queue.output = None;
        }
        self.mailbox.1.notify_one();
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn encode_loop(mailbox: &Mailbox) -> Result<()> {
    let mut codec = Codec::new(SETTINGS)?;
    let mut canvas = vec![0; WIDTH * HEIGHT * 4];
    let mut nv12 = vec![0; WIDTH * HEIGHT * 3 / 2];
    let mut pending = VecDeque::with_capacity(MAX_TIMESTAMPS);
    let mut timestamp = 0i64;
    loop {
        let ((image, captured), generation) = {
            let queue = mailbox
                .0
                .lock()
                .map_err(|_| failure("Codec queue failed"))?;
            let mut queue = mailbox
                .1
                .wait_while(queue, |queue| !queue.stopped && queue.input.is_none())
                .map_err(|_| failure("Codec queue failed"))?;
            if queue.stopped {
                return Ok(());
            }
            let frame = queue
                .input
                .take()
                .ok_or_else(|| failure("Codec queue has no input"))?;
            (frame, queue.generation)
        };
        letterbox(&image, &mut canvas);
        convert_bgra::<WIDTH, HEIGHT>(&canvas, &mut nv12);
        if pending.len() == MAX_TIMESTAMPS {
            return Err(failure("The live codec buffered too many frames"));
        }
        pending.push_back((timestamp, captured, generation));
        codec.push(&nv12, timestamp, |pts, pixels| {
            let entry = pending
                .iter()
                .position(|entry| entry.0 == pts)
                .and_then(|index| pending.remove(index))
                .ok_or_else(|| failure("The live decoder returned an unknown timestamp"))?;
            let decoded = to_bgra(pixels);
            let mut queue = mailbox
                .0
                .lock()
                .map_err(|_| failure("Codec queue failed"))?;
            if !queue.stopped
                && queue.generation == entry.2
                && queue.output.replace((decoded, entry.1)).is_some()
            {
                queue.replaced += 1;
            }
            Ok(())
        })?;
        timestamp += SETTINGS.ticks();
    }
}

fn letterbox(image: &Image, canvas: &mut [u8]) {
    canvas.fill(0);
    let x = (WIDTH - image.width) / 2;
    let y = (HEIGHT - image.height) / 2;
    for (index, row) in image.pixels.chunks_exact(image.width * 4).enumerate() {
        let offset = ((y + index) * WIDTH + x) * 4;
        canvas[offset..offset + row.len()].copy_from_slice(row);
    }
}

fn to_bgra(nv12: &[u8]) -> Image {
    let (luma, chroma) = nv12.split_at(WIDTH * HEIGHT);
    let mut pixels = vec![0; WIDTH * HEIGHT * 4];
    for (index, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let uv = (index / WIDTH / 2) * WIDTH + ((index % WIDTH) & !1);
        let u = i32::from(chroma[uv]) - 128;
        let v = i32::from(chroma[uv + 1]) - 128;
        let y = 298 * (i32::from(luma[index]) - 16).max(0);
        let component = |sum: i32| ((sum + 128) >> 8).clamp(0, 255) as u8;
        pixel.copy_from_slice(&[
            component(y + 541 * u),
            component(y - 55 * u - 136 * v),
            component(y + 459 * v),
            255,
        ]);
    }
    Image {
        width: WIDTH,
        height: HEIGHT,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn worker_decodes_one_frame_without_waiting_for_another_capture() -> Result<()> {
        let worker = Worker::start()?;
        let captured = Instant::now();
        let mut pixels = vec![0; WIDTH * HEIGHT * 4];
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[20, 75, 180, 255]);
        }
        worker.offer((
            Image {
                width: WIDTH,
                height: HEIGHT,
                pixels,
            },
            captured,
        ))?;
        let deadline = captured + Duration::from_secs(5);
        loop {
            if let (Some((image, start)), replaced) = worker.take()? {
                assert_eq!(start, captured);
                assert_eq!(replaced, 0);
                assert!(
                    image.pixels[..3]
                        .iter()
                        .zip([20, 75, 180])
                        .all(|(&a, b)| a.abs_diff(b) < 12)
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "A single captured image must reach the preview"
            );
            thread::sleep(Duration::from_millis(10));
        }
        worker.stop().unwrap().join().unwrap();
        Ok(())
    }
}
