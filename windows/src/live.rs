use crate::android_usb::{
    self, HD_HEIGHT, HD_MAX_FRAME, HD_WIDTH, LIGHT_HEIGHT, LIGHT_WIDTH, SMOOTH_SETTINGS,
};
use crate::codec::{Codec, Settings, StreamEncoder, convert_bgra, failure};
use crate::preview::{HEIGHT, Image, WIDTH};
use crate::private_pipe::{self, MAX_FRAME, SETTINGS};
use std::collections::VecDeque;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{Error, Result};

const MAX_TIMESTAMPS: usize = 16;

type Frame = (Image, Instant);

#[derive(Default)]
struct Queue {
    input: Option<Frame>,
    output: Option<Frame>,
    replaced: u64,
    sent: u64,
    generation: u64,
    stopped: bool,
    error: Option<Error>,
}

type Mailbox = (Mutex<Queue>, Condvar);

enum Input {
    Frame(Frame, u64),
    Idle,
    Stopped,
}

pub(crate) struct Worker {
    mailbox: Arc<Mailbox>,
    thread: Option<JoinHandle<()>>,
    child: Option<Mutex<Child>>,
}

impl Worker {
    pub(crate) fn start() -> Result<Self> {
        Self::spawn(encode_loop, None)
    }

    pub(crate) fn start_android(target: android_usb::Target) -> Result<Self> {
        Self::spawn(
            move |mailbox| {
                let stream = BufWriter::with_capacity(128 * 1024, target.connect()?);
                let heartbeat = Some(Duration::from_millis(750));
                match target.video_settings() {
                    Some(settings) if settings.width == LIGHT_WIDTH => {
                        encode_pipe::<LIGHT_WIDTH, LIGHT_HEIGHT>(
                            mailbox,
                            stream,
                            settings,
                            HD_MAX_FRAME,
                            heartbeat,
                        )
                    }
                    Some(settings) => encode_pipe::<HD_WIDTH, HD_HEIGHT>(
                        mailbox,
                        stream,
                        settings,
                        HD_MAX_FRAME,
                        heartbeat,
                    ),
                    None => encode_pipe::<WIDTH, HEIGHT>(
                        mailbox, stream, SETTINGS, MAX_FRAME, heartbeat,
                    ),
                }
            },
            None,
        )
    }

    pub(crate) fn start_phone(target: android_usb::Target) -> Result<Self> {
        Self::spawn(
            move |mailbox| {
                let mut stream = target.connect()?;
                let mut header = [0; 8];
                stream.read_exact(&mut header)?;
                decode_phone(mailbox, stream, header, target.phone_resizes())
            },
            None,
        )
    }

    pub(crate) fn start_child() -> Result<Self> {
        // The explicitly requested receiver is our own executable and gets the
        // private read endpoint as stdin. The parent retains the sole write end.
        Self::start_child_from(&std::env::current_exe()?)
    }

    pub(crate) fn start_child_from(executable: &Path) -> Result<Self> {
        let mut child = Command::new(executable)
            .arg("--receive-local-pipe")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let Some(writer) = child.stdin.take() else {
            let _ = child.kill();
            return Err(failure("Could not open the private receiver pipe"));
        };
        Self::spawn(
            move |mailbox| encode_pipe::<WIDTH, HEIGHT>(mailbox, writer, SETTINGS, MAX_FRAME, None),
            Some(child),
        )
    }

    #[cfg(test)]
    pub(crate) fn child_id(&self) -> Option<u32> {
        Some(self.child.as_ref()?.lock().ok()?.id())
    }

    fn spawn(
        encode: impl FnOnce(&Mailbox) -> Result<()> + Send + 'static,
        mut child: Option<Child>,
    ) -> Result<Self> {
        let mailbox = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let worker = Arc::clone(&mailbox);
        let thread = match thread::Builder::new()
            .name("zenden-codec".into())
            .spawn(move || {
                if let Err(error) = encode(&worker)
                    && let Ok(mut queue) = worker.0.lock()
                {
                    queue.input = None;
                    queue.output = None;
                    queue.error = Some(error);
                }
            }) {
            Ok(thread) => thread,
            Err(error) => {
                if let Some(child) = child.as_mut() {
                    let _ = child.kill();
                }
                return Err(error.into());
            }
        };
        Ok(Self {
            mailbox,
            thread: Some(thread),
            child: child.map(Mutex::new),
        })
    }

    pub(crate) fn offer(&self, frame: Frame) -> Result<()> {
        offer_frame(&self.mailbox, frame)
    }

    pub(crate) fn frame_sink(&self) -> crate::capture::FrameSink {
        let mailbox = Arc::clone(&self.mailbox);
        Box::new(move |frame| offer_frame(&mailbox, frame))
    }

    pub(crate) fn sent_frames(&self) -> Result<u64> {
        Ok(self
            .mailbox
            .0
            .lock()
            .map_err(|_| failure("Codec queue failed"))?
            .sent)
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

    pub(crate) fn child_closed(&self) -> Result<bool> {
        match &self.child {
            Some(child) => Ok(child
                .lock()
                .map_err(|_| failure("Receiver process state failed"))?
                .try_wait()?
                .is_some()),
            None => Ok(false),
        }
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

    fn cancel(&mut self) {
        if let Ok(mut queue) = self.mailbox.0.lock() {
            queue.stopped = true;
            queue.input = None;
            queue.output = None;
        }
        self.mailbox.1.notify_one();
        if let Some(child) = self.child.take() {
            let mut child = child
                .into_inner()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !matches!(child.try_wait(), Ok(Some(_))) {
                // Cancel only the owned preview child. Closing its read end also
                // releases a worker blocked writing to a full pipe.
                let _ = child.kill();
            }
        }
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
    while let Input::Frame((image, captured), generation) = next_input(mailbox, None)? {
        letterbox::<WIDTH, HEIGHT>(&image, &mut canvas);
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
    Ok(())
}

fn encode_pipe<const W: usize, const H: usize>(
    mailbox: &Mailbox,
    mut writer: impl Write,
    settings: Settings,
    max_frame: usize,
    heartbeat: Option<Duration>,
) -> Result<()> {
    let mut encoder = StreamEncoder::new(settings)?;
    let mut canvas = vec![0; W * H * 4];
    let mut nv12 = vec![0; W * H * 3 / 2];
    let mut sequence = 0;
    loop {
        let image = match next_input(mailbox, heartbeat)? {
            Input::Frame((image, _), _) => image,
            Input::Idle => {
                private_pipe::write_heartbeat(&mut writer, sequence)?;
                writer.flush()?;
                continue;
            }
            Input::Stopped => return Ok(()),
        };
        letterbox::<W, H>(&image, &mut canvas);
        convert_bgra::<W, H>(&canvas, &mut nv12);
        let unit = encoder.push(
            &nv12,
            private_pipe::timestamp(sequence, settings)?,
            max_frame,
        )?;
        private_pipe::write_frame(&mut writer, sequence, &unit, max_frame)?;
        writer.flush()?;
        sequence += 1;
        mailbox
            .0
            .lock()
            .map_err(|_| failure("Codec queue failed"))?
            .sent = sequence;
    }
}

fn phone_settings(header: [u8; 8]) -> Result<Settings> {
    let width = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    let height = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if ![width, height]
        .into_iter()
        .all(|side| (160..=HD_WIDTH).contains(&side) && side.is_multiple_of(16))
        || width.min(height) > HD_HEIGHT
    {
        return Err(failure("El teléfono envió un formato de vídeo inválido."));
    }
    Ok(Settings {
        width,
        height,
        ..SMOOTH_SETTINGS
    })
}

fn decode_phone(
    mailbox: &Mailbox,
    mut reader: impl Read,
    header: [u8; 8],
    resizes: bool,
) -> Result<()> {
    use crate::codec::{StreamDecoder, convert_nv12_sized};
    use private_pipe::Record;
    let mut settings = phone_settings(header)?;
    let mut decoder = StreamDecoder::new(settings)?;
    let mut sequence = 0;
    let mut bytes = Vec::new();
    loop {
        if mailbox
            .0
            .lock()
            .map_err(|_| failure("Codec queue failed"))?
            .stopped
        {
            return Ok(());
        }
        let record =
            private_pipe::read_record(&mut reader, sequence, &mut bytes, HD_MAX_FRAME, resizes)?;
        match record {
            None => return Err(failure("El teléfono dejó de compartir.")),
            Some(Record::Format(dimensions)) => {
                settings = phone_settings(dimensions)?;
                decoder = StreamDecoder::new(settings)?;
            }
            Some(Record::Video(0)) => {}
            Some(Record::Video(_)) => {
                let time = private_pipe::timestamp(sequence, settings)?;
                sequence += 1;
                if let Some(frame) = decoder.push_latest(&bytes, time)? {
                    let image = Image {
                        width: settings.width,
                        height: settings.height,
                        pixels: convert_nv12_sized(frame, settings.width, settings.height),
                    };
                    let mut queue = mailbox
                        .0
                        .lock()
                        .map_err(|_| failure("Codec queue failed"))?;
                    if queue.output.replace((image, Instant::now())).is_some() {
                        queue.replaced += 1;
                    }
                }
            }
        }
    }
}

fn offer_frame(mailbox: &Mailbox, frame: Frame) -> Result<()> {
    let mut queue = mailbox
        .0
        .lock()
        .map_err(|_| failure("Codec queue failed"))?;
    if let Some(error) = queue.error.take() {
        return Err(error);
    }
    if queue.stopped {
        return Ok(());
    }
    if queue.input.replace(frame).is_some() {
        queue.replaced += 1;
    }
    mailbox.1.notify_one();
    Ok(())
}

fn next_input(mailbox: &Mailbox, timeout: Option<Duration>) -> Result<Input> {
    let queue = mailbox
        .0
        .lock()
        .map_err(|_| failure("Codec queue failed"))?;
    let waiting = |queue: &mut Queue| !queue.stopped && queue.input.is_none();
    let mut queue = if let Some(timeout) = timeout {
        mailbox
            .1
            .wait_timeout_while(queue, timeout, waiting)
            .map(|(queue, _)| queue)
            .map_err(|_| failure("Codec queue failed"))?
    } else {
        mailbox
            .1
            .wait_while(queue, waiting)
            .map_err(|_| failure("Codec queue failed"))?
    };
    if queue.stopped {
        return Ok(Input::Stopped);
    }
    let generation = queue.generation;
    Ok(queue
        .input
        .take()
        .map_or(Input::Idle, |frame| Input::Frame(frame, generation)))
}

fn letterbox<const W: usize, const H: usize>(image: &Image, canvas: &mut [u8]) {
    if image.width == W && image.height == H {
        canvas.copy_from_slice(&image.pixels);
        return;
    }
    canvas.fill(0);
    let x = (W - image.width) / 2;
    let y = (H - image.height) / 2;
    for (index, row) in image.pixels.chunks_exact(image.width * 4).enumerate() {
        let offset = ((y + index) * W + x) * 4;
        canvas[offset..offset + row.len()].copy_from_slice(row);
    }
}

fn to_bgra(nv12: &[u8]) -> Image {
    Image {
        width: WIDTH,
        height: HEIGHT,
        pixels: crate::codec::convert_nv12::<WIDTH, HEIGHT>(nv12),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn usb_hd_profile_round_trips_a_720p_frame() -> Result<()> {
        use crate::codec::{StreamDecoder, convert_nv12};
        let mut encoder = StreamEncoder::new(SMOOTH_SETTINGS)?;
        let mut decoder = StreamDecoder::new(SMOOTH_SETTINGS)?;
        let mut pixels = vec![0; HD_WIDTH * HD_HEIGHT * 4];
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.copy_from_slice(&[45, 105, 160, 255]);
        }
        let mut nv12 = vec![0; HD_WIDTH * HD_HEIGHT * 3 / 2];
        convert_bgra::<HD_WIDTH, HD_HEIGHT>(&pixels, &mut nv12);
        let unit = encoder.push(&nv12, 0, HD_MAX_FRAME)?;
        let decoded = convert_nv12::<HD_WIDTH, HD_HEIGHT>(decoder.push(&unit, 0)?);
        assert_eq!(decoded.len(), pixels.len());
        assert!(
            decoded[..3]
                .iter()
                .zip([45, 105, 160])
                .all(|(&a, b)| a.abs_diff(b) < 12)
        );
        Ok(())
    }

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
