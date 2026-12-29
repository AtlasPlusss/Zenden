use crate::android_usb::{
    self, FULL_HEIGHT, FULL_MAX_FRAME, FULL_WIDTH, HD_HEIGHT, HD_MAX_FRAME, HD_WIDTH, LIGHT_HEIGHT,
    LIGHT_WIDTH, SMOOTH_SETTINGS,
};
use crate::codec::{Codec, Settings, StreamEncoder, convert_bgra, failure};
use crate::gpu_video::{Pipeline, VideoCodec};
use crate::preview::{HEIGHT, Image, WIDTH};
use crate::private_pipe::{self, MAX_FRAME, SETTINGS};
use std::collections::VecDeque;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::core::{Error, Result};

const MAX_TIMESTAMPS: usize = 16;

type Frame = (Image, Instant);

#[derive(Default)]
struct Queue {
    control: Option<(Control, Instant)>,
    touches: VecDeque<(Touch, Instant)>,
    height: Option<usize>,
    phone_quality: Option<bool>,
    phone_controls: bool,
    gesture_actions: bool,
    input: Option<Frame>,
    texture: Option<(ID3D11Texture2D, Instant)>,
    /// The GPU encoder failed; capture must fall back to CPU frames.
    gpu_refused: bool,
    /// Capture-to-send time of frames sent since the last metrics read.
    latency: (Duration, u32),
    /// The hardware encoder in use, when frames are encoded on the GPU.
    encoder: Option<String>,
    output: Option<Frame>,
    replaced: u64,
    sent: u64,
    generation: u64,
    stopped: bool,
    wifi_cancel: Option<crate::lan::SocketCancellation>,
    error: Option<Error>,
}

type Mailbox = (Mutex<Queue>, Condvar);

pub(crate) enum Control {
    Resize(usize),
    Tap(u16, u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Touch {
    Contact {
        slot: usize,
        phase: Phase,
        x: u16,
        y: u16,
    },
    /// One logical secondary mouse click, available after gesture actions are negotiated.
    Secondary {
        x: u16,
        y: u16,
    },
    /// The logical primary mouse button held by a stationary Android hold.
    Primary {
        phase: Phase,
        x: u16,
        y: u16,
    },
    Cancel,
}

/// The opening control record of a gesture session that offers mouse actions.
/// Hosts without actions parse it as a no-op release of the inactive contact 1.
const ACTIONS_OFFER: [u8; 5] = [21, b'Z', b'D', b'G', b'1'];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Down,
    Move,
    Up,
}
enum Input {
    Frame(Frame, u64),
    Texture(ID3D11Texture2D, Instant, u64),
    Idle,
    Stopped,
}

pub(crate) struct Worker {
    mailbox: Arc<Mailbox>,
    thread: Option<JoinHandle<()>>,
    child: Option<Mutex<Child>>,
    /// The capture device whose textures this worker encodes, if any.
    device: Option<ID3D11Device>,
}

impl Worker {
    pub(crate) fn start() -> Result<Self> {
        Self::spawn(encode_loop, None)
    }

    /// `device` is the capture device when the capture sends GPU textures.
    pub(crate) fn start_android(
        target: android_usb::Target,
        device: Option<ID3D11Device>,
    ) -> Result<Self> {
        let shared = device.clone();
        let mut worker = Self::spawn(
            move |mailbox| {
                if target.is_wifi() {
                    let settings = target
                        .video_settings()
                        .ok_or_else(|| failure("Missing Wi-Fi profile"))?;
                    let stream = target.connect_wifi()?;
                    if !register_wifi_cancellation(mailbox, &stream)? {
                        return Ok(());
                    }
                    return encode_pipe::<HD_WIDTH, HD_HEIGHT>(
                        mailbox,
                        BufWriter::with_capacity(128 * 1024, stream),
                        settings,
                        HD_MAX_FRAME,
                        Some(Duration::from_millis(750)),
                    )
                    .map_err(|error| {
                        wifi_stream_error(
                            error,
                            "Se interrumpió el vídeo por Wi-Fi. Puedes iniciar otra transmisión.",
                        )
                    });
                }
                let stream = target.connect()?;
                if target.interactive()
                    && let Some(settings) = target.video_settings()
                {
                    return interactive_session(
                        mailbox,
                        stream,
                        settings,
                        target.gestures(),
                        device,
                    );
                }
                let stream = BufWriter::with_capacity(128 * 1024, stream);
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
        )?;
        worker.device = shared;
        Ok(worker)
    }

    pub(crate) fn control(&self) -> Option<Control> {
        self.mailbox
            .0
            .lock()
            .ok()?
            .control
            .take()
            .filter(|(_, when)| when.elapsed() < Duration::from_millis(350))
            .map(|(command, _)| command)
    }

    pub(crate) fn touches(&self) -> VecDeque<Touch> {
        self.mailbox
            .0
            .lock()
            .map(|mut queue| {
                let touches = std::mem::take(&mut queue.touches);
                if touches
                    .front()
                    .is_some_and(|(_, when)| when.elapsed() > Duration::from_millis(350))
                {
                    return VecDeque::from([Touch::Cancel]);
                }
                touches.into_iter().map(|(touch, _)| touch).collect()
            })
            .unwrap_or_default()
    }
    pub(crate) fn resize(&self, height: usize) -> Result<()> {
        self.mailbox
            .0
            .lock()
            .map_err(|_| failure("USB queue failed"))?
            .height = Some(height);
        Ok(())
    }
    pub(crate) fn start_phone(target: android_usb::Target) -> Result<Self> {
        Self::spawn(
            move |mailbox| {
                fn receive(
                    mailbox: &Mailbox,
                    mut stream: impl Read + Write,
                    target: android_usb::Target,
                ) -> Result<()> {
                    let mut header = [0; 8];
                    stream.read_exact(&mut header)?;
                    mailbox
                        .0
                        .lock()
                        .map_err(|_| failure("Codec queue failed"))?
                        .phone_controls = target.phone_controls();
                    decode_phone(
                        mailbox,
                        stream,
                        header,
                        target.phone_resizes(),
                        target.phone_controls(),
                    )
                }
                if target.is_wifi() {
                    let (stream, target) = match target.connect_wifi() {
                        Ok(stream) => (stream, target),
                        Err(_) if target.phone_controls() => {
                            let legacy = target.legacy_phone();
                            (legacy.connect_wifi()?, legacy)
                        }
                        Err(error) => return Err(error),
                    };
                    if !register_wifi_cancellation(mailbox, &stream)? {
                        return Ok(());
                    }
                    receive(mailbox, stream, target).map_err(|error| {
                        wifi_stream_error(error, "El teléfono dejó de compartir por Wi-Fi.")
                    })
                } else {
                    receive(mailbox, target.connect()?, target)
                }
            },
            None,
        )
    }

    pub(crate) fn phone_quality(&self, lower: Option<bool>) -> bool {
        let Ok(mut queue) = self.mailbox.0.lock() else {
            return false;
        };
        if queue.phone_controls && lower.is_some() {
            queue.phone_quality = lower;
        }
        queue.phone_controls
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
                let result = encode(&worker);
                if let Ok(mut queue) = worker.0.lock() {
                    queue.wifi_cancel = None;
                    if let Err(error) = result
                        && !queue.stopped
                    {
                        queue.input = None;
                        queue.output = None;
                        queue.error = Some(error);
                    }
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
            device: None,
        })
    }

    pub(crate) fn offer(&self, frame: Frame) -> Result<()> {
        offer_frame(&self.mailbox, frame)
    }

    pub(crate) fn device(&self) -> Option<ID3D11Device> {
        self.device.clone()
    }

    /// Accepts GPU textures until the hardware encoder fails.
    pub(crate) fn texture_sink(&self) -> crate::capture::TextureSink {
        let mailbox = Arc::clone(&self.mailbox);
        Box::new(move |texture, at| {
            let mut queue = mailbox
                .0
                .lock()
                .map_err(|_| failure("Codec queue failed"))?;
            if queue.gpu_refused {
                return Ok(false);
            }
            if !queue.stopped && queue.texture.replace((texture, at)).is_some() {
                queue.replaced += 1;
            }
            mailbox.1.notify_one();
            Ok(true)
        })
    }

    /// The hardware encoder in use, if the stream is encoded on the GPU.
    pub(crate) fn encoder(&self) -> Option<String> {
        self.mailbox.0.lock().ok()?.encoder.clone()
    }

    /// Mean capture-to-send time since the previous call.
    pub(crate) fn latency(&self) -> Option<Duration> {
        let mut queue = self.mailbox.0.lock().ok()?;
        let (total, count) = std::mem::take(&mut queue.latency);
        (count > 0).then(|| total / count)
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
        queue.texture = None;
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
            if let Some(cancellation) = queue.wifi_cancel.take() {
                cancellation.cancel();
            }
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

fn register_wifi_cancellation(mailbox: &Mailbox, stream: &crate::lan::Stream) -> Result<bool> {
    let mut queue = mailbox
        .0
        .lock()
        .map_err(|_| failure("Codec queue failed"))?;
    if queue.stopped {
        return Ok(false);
    }
    queue.wifi_cancel = Some(stream.cancellation());
    Ok(true)
}

fn wifi_stream_error(error: Error, hint: &'static str) -> Error {
    if error.code().0 as u32 == 0x8000ffff || (error.code().0 as u32 >> 16) == 0x8007 {
        failure(hint)
    } else {
        error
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

fn control_record(packet: [u8; 5]) -> Option<Control> {
    match packet {
        [1, 0, 0, 0, 0] => Some(Control::Resize(LIGHT_HEIGHT)),
        [2, 0, 0, 0, 0] => Some(Control::Resize(HD_HEIGHT)),
        [4, 0, 0, 0, 0] => Some(Control::Resize(FULL_HEIGHT)),
        [3, a, b, c, d] => Some(Control::Tap(
            u16::from_be_bytes([a, b]),
            u16::from_be_bytes([c, d]),
        )),
        _ => None,
    }
}

fn touch_record([opcode, a, b, c, d]: [u8; 5], actions: bool) -> Option<Touch> {
    let x = u16::from_be_bytes([a, b]);
    let y = u16::from_be_bytes([c, d]);
    let phase = match opcode {
        16..=17 => Phase::Down,
        18..=19 => Phase::Move,
        20..=21 => Phase::Up,
        22 if [a, b, c, d] == [0; 4] => return Some(Touch::Cancel),
        25 if actions => return Some(Touch::Secondary { x, y }),
        26..=28 if actions => {
            let phase = [Phase::Down, Phase::Move, Phase::Up][usize::from(opcode - 26)];
            return Some(Touch::Primary { phase, x, y });
        }
        _ => return None,
    };
    Some(Touch::Contact {
        slot: usize::from(opcode & 1),
        phase,
        x,
        y,
    })
}

fn interactive_session(
    mailbox: &Mailbox,
    stream: std::net::TcpStream,
    settings: Settings,
    gestures: bool,
    device: Option<ID3D11Device>,
) -> Result<()> {
    let mut incoming = stream.try_clone()?;
    incoming.set_read_timeout(Some(Duration::from_millis(200)))?;
    use std::sync::atomic::{AtomicBool, Ordering};
    let finished = AtomicBool::new(false);
    thread::scope(|scope| {
        let reader = thread::Builder::new()
            .name("zenden-controls".into())
            .spawn_scoped(scope, || {
                let mut packet = [0; 5];
                let mut offset = 0;
                let mut opening = true;
                let mut actions = false;
                while !finished.load(Ordering::Acquire) {
                    match incoming.read(&mut packet[offset..]) {
                        Ok(0) => break,
                        Ok(n) => offset += n,
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::TimedOut
                                    | std::io::ErrorKind::WouldBlock
                                    | std::io::ErrorKind::Interrupted
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    }
                    if offset < packet.len() {
                        continue;
                    }
                    offset = 0;
                    let Ok(mut queue) = mailbox.0.lock() else {
                        break;
                    };
                    if queue.stopped {
                        break;
                    }
                    if gestures && std::mem::take(&mut opening) && packet == ACTIONS_OFFER {
                        actions = true;
                        queue.gesture_actions = true;
                        continue;
                    }
                    if let Some(command) = control_record(packet) {
                        queue.control = Some((command, Instant::now()));
                    } else if gestures && let Some(event) = touch_record(packet, actions) {
                        if queue.touches.len() >= 64 {
                            queue.touches.clear();
                            queue.touches.push_back((Touch::Cancel, Instant::now()));
                        }
                        queue.touches.push_back((event, Instant::now()));
                    } else {
                        break;
                    }
                }
            })?;
        let result = encode_live(mailbox, &stream, settings, gestures, device);
        finished.store(true, Ordering::Release);
        let _ = stream.shutdown(std::net::Shutdown::Both);
        reader
            .join()
            .map_err(|_| failure("USB control reader stopped"))?;
        result
    })
}

fn format_header(sequence: u64, settings: Settings) -> [u8; 24] {
    let mut header = [0u8; 24];
    header[..4].copy_from_slice(b"ZDR1");
    header[4..12].copy_from_slice(&sequence.to_be_bytes());
    header[12..16].copy_from_slice(&8u32.to_be_bytes());
    header[16..20].copy_from_slice(&(settings.width as u32).to_be_bytes());
    header[20..].copy_from_slice(&(settings.height as u32).to_be_bytes());
    header
}

/// Accepts a receiver's gesture action offer. Only a receiver that sent the
/// offer gets this record. It uses the next video sequence without consuming it.
fn actions_header(sequence: u64) -> [u8; 16] {
    let mut header = [0u8; 16];
    header[..4].copy_from_slice(b"ZDG1");
    header[4..12].copy_from_slice(&sequence.to_be_bytes());
    header
}

fn encode_live(
    mailbox: &Mailbox,
    stream: impl Write,
    mut settings: Settings,
    gestures: bool,
    device: Option<ID3D11Device>,
) -> Result<()> {
    let mut writer = BufWriter::with_capacity(128 * 1024, stream);
    let mut encoder = StreamEncoder::new(settings)?;
    let mut pipeline: Option<Pipeline> = None;
    let mut canvas = vec![0; HD_WIDTH * HD_HEIGHT * 4];
    let mut nv12 = vec![0; HD_WIDTH * HD_HEIGHT * 3 / 2];
    let mut sequence = 0;
    let mut frames = 0;
    let mut previous: Option<(Source, Instant, u64)> = None;
    let mut announce = true;
    let mut last_change = None;
    let mut actions_accepted = false;
    loop {
        // A pipelining encoder may still hold the last frame; poll it while the screen is static.
        let idle = if pipeline.as_ref().is_some_and(Pipeline::pending) {
            Duration::from_millis(2)
        } else {
            Duration::from_millis(500)
        };
        let input = next_input(mailbox, Some(idle))?;
        if matches!(input, Input::Stopped) {
            return Ok(());
        }
        let (height, generation, actions) = {
            let mut q = mailbox.0.lock().map_err(|_| failure("USB queue failed"))?;
            let allowed = last_change
                .is_none_or(|last: Instant| last.elapsed() >= Duration::from_millis(500));
            let height = if allowed { q.height.take() } else { None };
            (height, q.generation, q.gesture_actions)
        };
        if gestures && actions && !actions_accepted {
            writer.write_all(&actions_header(sequence))?;
            writer.flush()?;
            actions_accepted = true;
        }
        // The CPU path only scales to 720p and 540p, so 1080p needs the GPU path.
        let gpu = device.is_some()
            && !mailbox
                .0
                .lock()
                .map_err(|_| failure("USB queue failed"))?
                .gpu_refused;
        if let Some(h) = height
            && h != settings.height
            && (h != FULL_HEIGHT || gpu)
        {
            settings.height = h;
            settings.width = match h {
                FULL_HEIGHT => FULL_WIDTH,
                HD_HEIGHT => HD_WIDTH,
                _ => LIGHT_WIDTH,
            };
            settings.bitrate = match (h, settings.fps) {
                (FULL_HEIGHT, 60..) => 20_000_000,
                (FULL_HEIGHT, _) => 12_000_000,
                (HD_HEIGHT, 60..) => 10_000_000,
                _ => 6_000_000,
            };
            encoder = StreamEncoder::new(settings)?;
            pipeline = None;
            last_change = Some(Instant::now());
            announce = true;
        }
        match input {
            Input::Frame((image, at), g) if g == generation => {
                previous = Some((Source::Image(image), at, g));
            }
            Input::Texture(texture, at, g) if g == generation => {
                previous = Some((Source::Texture(texture), at, g));
            }
            _ if !announce || !matches!(&previous, Some((_, _, g)) if *g == generation) => {
                if let Some(pipeline) = pipeline.as_mut().filter(|p| p.pending())
                    && !announce
                {
                    let units = pipeline.drain()?;
                    let max_frame = max_frame(settings);
                    for unit in &units {
                        private_pipe::write_frame(&mut writer, sequence, unit, max_frame)?;
                        sequence += 1;
                    }
                    if !units.is_empty() {
                        writer.flush()?;
                        mailbox
                            .0
                            .lock()
                            .map_err(|_| failure("USB queue failed"))?
                            .sent = sequence;
                    }
                    continue;
                }
                private_pipe::write_heartbeat(&mut writer, sequence)?;
                writer.flush()?;
                continue;
            }
            _ => {}
        }
        let Some((source, captured, _)) = &previous else {
            continue;
        };
        let timestamp = private_pipe::timestamp(frames, settings)?;
        frames += 1;
        let units = match source {
            Source::Image(image) => {
                let len = settings.width * settings.height;
                let pixels = &mut canvas[..len * 4];
                let bytes = &mut nv12[..len * 3 / 2];
                if settings.height == HD_HEIGHT {
                    convert_live_frame::<HD_WIDTH, HD_HEIGHT>(image, pixels, bytes);
                } else {
                    convert_live_frame::<LIGHT_WIDTH, LIGHT_HEIGHT>(image, pixels, bytes);
                }
                vec![encoder.push(bytes, timestamp, HD_MAX_FRAME)?]
            }
            Source::Texture(texture) => {
                let Some(device) = device.as_ref() else {
                    return Err(failure("GPU frames without a capture device"));
                };
                let mut desc = Default::default();
                // The capture device writes the descriptor of its own texture.
                unsafe { texture.GetDesc(&mut desc) };
                let input = (desc.Width, desc.Height);
                if pipeline.as_ref().is_none_or(|p| p.input_size() != input) {
                    pipeline = None;
                    match Pipeline::new(device, VideoCodec::H264, input, settings) {
                        Ok(created) => {
                            mailbox
                                .0
                                .lock()
                                .map_err(|_| failure("USB queue failed"))?
                                .encoder = Some(created.encoder_name().to_owned());
                            pipeline = Some(created);
                            // A new encoder starts with new parameter sets.
                            announce = true;
                        }
                        Err(_) => {
                            // Hand capture back to CPU frames; the next one arrives shortly.
                            let mut q =
                                mailbox.0.lock().map_err(|_| failure("USB queue failed"))?;
                            q.gpu_refused = true;
                            q.texture = None;
                            previous = None;
                            drop(q);
                            if settings.height == FULL_HEIGHT {
                                // The CPU path cannot produce 1080p.
                                settings.width = HD_WIDTH;
                                settings.height = HD_HEIGHT;
                                settings.bitrate = 10_000_000;
                                encoder = StreamEncoder::new(settings)?;
                                announce = true;
                            }
                            continue;
                        }
                    }
                }
                let Some(pipeline) = pipeline.as_mut() else {
                    continue;
                };
                let wait = Duration::from_nanos(1_000_000_000 / u64::from(settings.fps.max(1)));
                pipeline.encode(texture, timestamp, wait)?
            }
        };
        if units.is_empty() {
            continue;
        }
        let max_frame = max_frame(settings);
        if announce {
            let mut header = format_header(sequence, settings);
            if gestures {
                header[16] |= 0x80;
            }
            writer.write_all(&header)?;
            announce = false;
        }
        for unit in &units {
            private_pipe::write_frame(&mut writer, sequence, unit, max_frame)?;
            sequence += 1;
        }
        writer.flush()?;
        let mut q = mailbox.0.lock().map_err(|_| failure("USB queue failed"))?;
        q.sent = sequence;
        q.latency.0 += captured.elapsed();
        q.latency.1 += 1;
    }
}

fn max_frame(settings: Settings) -> usize {
    if settings.height == FULL_HEIGHT {
        FULL_MAX_FRAME
    } else {
        HD_MAX_FRAME
    }
}

/// A captured frame in the form capture delivered it.
enum Source {
    Image(Image),
    Texture(ID3D11Texture2D),
}

fn convert_live_frame<const W: usize, const H: usize>(
    image: &Image,
    canvas: &mut [u8],
    nv12: &mut [u8],
) {
    let pixels: &[u8] = if image.width == W && image.height == H {
        &image.pixels
    } else {
        fit::<W, H>(image, canvas);
        canvas
    };
    convert_bgra::<W, H>(pixels, nv12);
}

// Frames already in the readback queue can have the previous profile's bounds.
fn fit<const W: usize, const H: usize>(image: &Image, canvas: &mut [u8]) {
    if image.width <= W && image.height <= H {
        letterbox::<W, H>(image, canvas);
        return;
    }
    let width = W.min(image.width * H / image.height).max(1);
    let height = H.min(image.height * W / image.width).max(1);
    canvas.fill(0);
    for y in 0..height {
        for x in 0..width {
            let src = ((y * image.height / height) * image.width + x * image.width / width) * 4;
            let dst = ((y + (H - height) / 2) * W + x + (W - width) / 2) * 4;
            canvas[dst..dst + 4].copy_from_slice(&image.pixels[src..src + 4]);
        }
    }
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
            // Only interactive sessions register a texture sink.
            Input::Texture(..) => continue,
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
    mut reader: impl Read + Write,
    header: [u8; 8],
    resizes: bool,
    controls: bool,
) -> Result<()> {
    use crate::codec::{StreamDecoder, convert_nv12_sized};
    use private_pipe::Record;
    let mut settings = phone_settings(header)?;
    let mut decoder = StreamDecoder::new(settings)?;
    let mut sequence = 0;
    let mut bytes = Vec::new();
    loop {
        {
            let mut queue = mailbox
                .0
                .lock()
                .map_err(|_| failure("Codec queue failed"))?;
            if queue.stopped {
                return Ok(());
            }
            let quality = queue.phone_quality.take();
            drop(queue);
            if controls && let Some(lower) = quality {
                reader.write_all(&[if lower { 2 } else { 1 }])?;
                reader.flush()?;
            }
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
    let waiting =
        |queue: &mut Queue| !queue.stopped && queue.input.is_none() && queue.texture.is_none();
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
    if let Some((texture, at)) = queue.texture.take() {
        return Ok(Input::Texture(texture, at, generation));
    }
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
    fn accepts_only_two_contacts_and_valid_touch_transitions() {
        assert_eq!(
            touch_record([16, 0, 5, 255, 255], false),
            Some(Touch::Contact {
                slot: 0,
                phase: Phase::Down,
                x: 5,
                y: 65535
            })
        );
        assert_eq!(
            touch_record([19, 0, 0, 0, 0], false),
            Some(Touch::Contact {
                slot: 1,
                phase: Phase::Move,
                x: 0,
                y: 0
            })
        );
        assert_eq!(
            touch_record([21, 0, 0, 0, 0], false),
            Some(Touch::Contact {
                slot: 1,
                phase: Phase::Up,
                x: 0,
                y: 0
            })
        );
        assert_eq!(touch_record([22, 0, 0, 0, 0], false), Some(Touch::Cancel));
        assert_eq!(touch_record([22, 0, 1, 0, 0], false), None);
        assert_eq!(touch_record([23, 0, 0, 0, 0], false), None);
    }

    #[test]
    fn resolution_records_map_to_each_supported_height() {
        for (opcode, height) in [(1, LIGHT_HEIGHT), (2, HD_HEIGHT), (4, FULL_HEIGHT)] {
            assert!(matches!(
                control_record([opcode, 0, 0, 0, 0]),
                Some(Control::Resize(h)) if h == height
            ));
        }
        assert!(control_record([5, 0, 0, 0, 0]).is_none());
    }

    #[test]
    fn mouse_actions_require_the_negotiated_offer() {
        for opcode in 23..=29 {
            assert_eq!(touch_record([opcode, 0, 1, 0, 2], false), None);
        }
        for opcode in [23, 24, 29] {
            assert_eq!(touch_record([opcode, 0, 1, 0, 2], true), None);
        }
        assert_eq!(
            touch_record([25, 128, 0, 0, 2], true),
            Some(Touch::Secondary { x: 32768, y: 2 })
        );
        for (opcode, phase) in [(26, Phase::Down), (27, Phase::Move), (28, Phase::Up)] {
            assert_eq!(
                touch_record([opcode, 0, 1, 255, 255], true),
                Some(Touch::Primary {
                    phase,
                    x: 1,
                    y: 65535
                })
            );
        }
        // Hosts without actions parse the offer as a release of the idle contact 1.
        assert!(matches!(
            touch_record(ACTIONS_OFFER, false),
            Some(Touch::Contact {
                slot: 1,
                phase: Phase::Up,
                ..
            })
        ));
        let header = actions_header(7);
        assert_eq!(&header[..4], b"ZDG1");
        assert_eq!(header[4..12], 7u64.to_be_bytes());
        assert_eq!(header[12..], [0; 4]);
    }

    /// Runs a gesture-capable live session against a fake receiver that sends
    /// `records` after the first format announcement. Returns whether the host
    /// accepted actions and the touch events it queued.
    fn gesture_session(records: &[[u8; 5]]) -> Result<(bool, Vec<Touch>)> {
        use std::net::{TcpListener, TcpStream};
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        client.set_read_timeout(Some(Duration::from_secs(6)))?;
        let (server, _) = listener.accept()?;
        let worker = Worker::spawn(
            move |m| interactive_session(m, server, SMOOTH_SETTINGS, true, None),
            None,
        )?;
        worker.offer((
            Image {
                width: HD_WIDTH,
                height: HD_HEIGHT,
                pixels: vec![90; HD_WIDTH * HD_HEIGHT * 4],
            },
            Instant::now(),
        ))?;
        let mut header = [0; 16];
        client.read_exact(&mut header)?;
        assert_eq!(&header[..4], b"ZDR1");
        let mut size = [0; 8];
        client.read_exact(&mut size)?;
        assert_eq!(size[0] & 0x80, 0x80, "gesture bit");
        for record in records {
            client.write_all(record)?;
        }
        // Drain promptly: the host collapses touches older than 350 ms to Cancel.
        let mut touches = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < deadline {
            touches.extend(worker.touches());
            thread::sleep(Duration::from_millis(5));
        }
        let mut accepted = false;
        let mut next = 0u64;
        let mut body = Vec::new();
        // The first frame and two later records: heartbeats or the acknowledgement.
        for _ in 0..3 {
            client.read_exact(&mut header)?;
            let len = u32::from_be_bytes(header[12..].try_into().unwrap()) as usize;
            assert_eq!(header[4..12], next.to_be_bytes());
            match &header[..4] {
                b"ZDG1" => {
                    assert_eq!(len, 0);
                    assert!(!accepted, "single acknowledgement");
                    accepted = true;
                }
                b"ZDP1" => {
                    body.resize(len, 0);
                    client.read_exact(&mut body)?;
                    next += u64::from(len > 0);
                }
                other => panic!("unexpected record {other:?}"),
            }
        }
        let thread = worker.stop().unwrap();
        drop(client);
        thread.join().unwrap();
        Ok((accepted, touches))
    }

    #[test]
    fn gesture_actions_are_acknowledged_only_after_an_opening_offer() -> Result<()> {
        let click = [25, 0, 10, 0, 20];
        let hold = [[26, 0, 1, 0, 1], [27, 0, 2, 0, 2], [28, 0, 3, 0, 3]];
        let (accepted, touches) =
            gesture_session(&[ACTIONS_OFFER, click, hold[0], hold[1], hold[2]])?;
        assert!(accepted);
        assert_eq!(
            touches,
            [
                Touch::Secondary { x: 10, y: 20 },
                Touch::Primary {
                    phase: Phase::Down,
                    x: 1,
                    y: 1
                },
                Touch::Primary {
                    phase: Phase::Move,
                    x: 2,
                    y: 2
                },
                Touch::Primary {
                    phase: Phase::Up,
                    x: 3,
                    y: 3
                },
            ]
        );

        // A current receiver never offers: no new record, contacts unchanged.
        let down = [16, 0, 1, 0, 1];
        let (accepted, touches) = gesture_session(&[down])?;
        assert!(!accepted);
        let contact = Touch::Contact {
            slot: 0,
            phase: Phase::Down,
            x: 1,
            y: 1,
        };
        assert_eq!(touches, [contact]);

        // A late offer is an ordinary contact record and grants nothing, so
        // an action opcode still ends the control lane.
        let (accepted, touches) = gesture_session(&[down, ACTIONS_OFFER, click, down])?;
        assert!(!accepted);
        assert_eq!(touches.len(), 2);
        assert_eq!(touches[0], contact);
        Ok(())
    }

    #[test]
    fn phone_quality_command_uses_the_same_video_connection() -> Result<()> {
        use std::net::{Ipv4Addr, TcpListener, TcpStream};
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let mut phone = TcpStream::connect(listener.local_addr()?)?;
        phone.set_read_timeout(Some(Duration::from_secs(3)))?;
        let (desktop, _) = listener.accept()?;
        let header = [0, 0, 2, 208, 0, 0, 5, 0];
        let worker = Worker::spawn(
            move |mailbox| {
                mailbox.0.lock().unwrap().phone_controls = true;
                decode_phone(mailbox, desktop, header, true, true)
            },
            None,
        )?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while !worker.phone_quality(Some(true)) {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        private_pipe::write_heartbeat(&mut phone, 0)?;
        let mut command = [0];
        phone.read_exact(&mut command)?;
        assert_eq!(command, [2]);
        drop(phone);
        Ok(())
    }

    #[test]
    fn directly_converts_full_size_frames_with_separate_chroma_blocks() {
        let red = [0, 0, 255, 255];
        let blue = [255, 0, 0, 255];
        let black = [0, 0, 0, 255];
        let white = [255, 255, 255, 255];
        let image = Image {
            width: 4,
            height: 2,
            pixels: [red, red, blue, blue, red, black, blue, white].concat(),
        };
        let mut canvas = [33; 32];
        let mut nv12 = [0; 12];
        convert_live_frame::<4, 2>(&image, &mut canvas, &mut nv12);
        assert_eq!(canvas, [33; 32]);
        assert_eq!(nv12, [63, 63, 32, 32, 63, 16, 32, 235, 109, 212, 212, 121]);
    }

    #[test]
    fn stopping_wifi_worker_unblocks_a_pending_read() -> Result<()> {
        use std::net::{Ipv4Addr, TcpListener, TcpStream};
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let _peer = TcpStream::connect(listener.local_addr()?)?;
        let (socket, _) = listener.accept()?;
        let mut socket = crate::lan::CancellableSocket::new(socket, Duration::from_secs(5))?;
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let worker = Worker::spawn(
            move |mailbox| {
                mailbox.0.lock().unwrap().wifi_cancel = Some(socket.cancellation());
                ready_tx.send(()).unwrap();
                let mut byte = [0];
                assert_eq!(
                    socket.read(&mut byte).unwrap_err().kind(),
                    std::io::ErrorKind::ConnectionAborted
                );
                Ok(())
            },
            None,
        )?;
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let thread = worker.stop().unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !thread.is_finished() {
            assert!(
                Instant::now() < deadline,
                "blocked Wi-Fi read survived stop"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        thread.join().unwrap();
        Ok(())
    }

    #[test]
    fn live_resize_and_control_use_one_connection() -> Result<()> {
        use std::net::{TcpListener, TcpStream};
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        client.set_read_timeout(Some(Duration::from_secs(6)))?;
        let (server, _) = listener.accept()?;
        let worker = Worker::spawn(
            move |m| interactive_session(m, server, SMOOTH_SETTINGS, false, None),
            None,
        )?;
        worker.offer((
            Image {
                width: HD_WIDTH,
                height: HD_HEIGHT,
                pixels: vec![120; HD_WIDTH * HD_HEIGHT * 4],
            },
            Instant::now(),
        ))?;
        let mut frame = Vec::new();
        for (seq, h) in [(0, 720u32), (1, 540), (2, 720)] {
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut seen = false;
            loop {
                assert!(Instant::now() < deadline, "no frame {seq}");
                match private_pipe::read_record(&mut client, seq, &mut frame, HD_MAX_FRAME, true)? {
                    Some(private_pipe::Record::Format(d)) => {
                        assert_eq!(d[4..], h.to_be_bytes());
                        seen = true;
                    }
                    Some(private_pipe::Record::Video(0)) => continue,
                    Some(private_pipe::Record::Video(_)) => {
                        assert!(seen);
                        assert!(
                            frame
                                .windows(5)
                                .any(|b| b[..4] == [0, 0, 0, 1] && b[4] & 31 == 7)
                        );
                        break;
                    }
                    None => panic!("connection closed"),
                }
            }
            if seq == 0 {
                client.write_all(&[1, 0, 0, 0, 0])?;
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    if let Some(Control::Resize(540)) = worker.control() {
                        break;
                    }
                    assert!(Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(10));
                }
                worker.resize(540)?;
            } else if seq == 1 {
                worker.resize(720)?;
            }
        }
        assert!(matches!(
            control_record([3, 0, 1, 255, 255]),
            Some(Control::Tap(1, 65535))
        ));
        assert!(control_record([2, 0, 0, 0, 1]).is_none());
        assert!(control_record([9, 0, 0, 0, 0]).is_none());
        let thread = worker.stop().unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while !thread.is_finished() {
            assert!(Instant::now() < deadline, "worker did not stop");
            thread::sleep(Duration::from_millis(20));
        }
        thread.join().unwrap();
        Ok(())
    }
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
