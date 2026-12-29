use super::*;
use crate::virtual_display::DisplayProcess;

pub(super) const PAGE: usize = 5;
pub(super) const DISCOVERY_INTERVAL: Duration = Duration::from_secs(10);
pub(super) const NODE: usize = 200;
pub(super) const PREV: usize = NODE + PAGE;
pub(super) const NEXT: usize = PREV + 1;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Device {
    pub serial: String,
    pub model: String,
    pub slot: u32,
    pub authorized: bool,
    pub ready: bool,
}

impl Device {
    fn discover() -> std::io::Result<Vec<Self>> {
        Ok(android_adb::Phone::list()?
            .into_iter()
            .map(|p| Self {
                serial: p.serial().to_owned(),
                model: p.model().to_owned(),
                slot: 0,
                authorized: p.authorized(),
                ready: p.receiver_ready(),
            })
            .collect())
    }
}

/// Rows a USB scan must keep: Wi-Fi rows, and unplugged phones whose extension is
/// live or waiting, so a reconnect lands on the same slot and monitor.
fn carried_over(old: &[Device], scanned: &[Device], held: impl Fn(u32) -> bool) -> Vec<Device> {
    old.iter()
        .filter(|d| {
            d.serial.starts_with("wifi:")
                || (held(d.slot) && !scanned.iter().any(|s| s.serial == d.serial))
        })
        .cloned()
        .collect()
}

fn reconcile(old: &[Device], mut incoming: Vec<Device>) -> Vec<Device> {
    // Keep a slot for each surviving serial, even when ADB changes enumeration order.
    for device in &mut incoming {
        if let Some(previous) = old.iter().find(|p| p.serial == device.serial) {
            device.slot = previous.slot;
        }
    }
    let mut used = old
        .iter()
        .map(|d| d.slot)
        .collect::<std::collections::HashSet<_>>();
    let mut next = 1;
    for d in &mut incoming {
        if d.slot == 0 {
            while used.contains(&next) {
                next += 1;
            }
            d.slot = next;
            used.insert(next);
        }
    }
    incoming.sort_by_key(|d| d.slot);
    incoming
}

pub(super) struct Adapter {
    pub process: DisplayProcess,
    pub baseline: Vec<[u16; 32]>,
    pub capacity: u8,
}
// Keep each authenticated transport alive while Windows rebuilds the shared adapter.
pub(super) struct Paused {
    target: android_usb::Target,
    codec: Worker,
    forward: crate::lan::Link,
    height: usize,
    cursor: bool,
    output: [u16; 32],
}

impl Paused {
    pub fn resume(
        self,
        item: GraphicsCaptureItem,
        output: [u16; 32],
        display: std::rc::Rc<Adapter>,
    ) -> Result<Stream> {
        let mut profile = self.target.capture_profile();
        if self.height != 0 {
            profile.height = self.height;
            profile.width = self.height * 16 / 9;
        }
        let capture = Capture::start_with_profile(item, profile, self.cursor, self.codec.device())?;
        if profile.interval < Duration::from_millis(20) {
            capture.set_frame_sink(self.codec.frame_sink())?;
        }
        if self.codec.device().is_some() {
            capture.set_texture_sink(self.codec.texture_sink())?;
        }
        let _ = self.codec.control();
        Ok(Stream {
            target: self.target,
            capture,
            codec: self.codec,
            _forward: self.forward,
            display: Some(display),
            output: Some(output),
            cursor: self.cursor,
            height: self.height,
            live: false,
            touch: super::touch::Input::default(),
            last_tap: None,
            sample: None,
            metrics: String::new(),
        })
    }
}
pub(super) struct Stream {
    pub cursor: bool,
    pub target: android_usb::Target,
    pub codec: Worker,
    pub capture: Capture,
    pub display: Option<std::rc::Rc<Adapter>>,
    pub output: Option<[u16; 32]>,
    pub _forward: crate::lan::Link,
    pub sample: Option<(Instant, u64)>,
    pub metrics: String,
    pub live: bool,
    pub height: usize,
    pub touch: super::touch::Input,
    pub last_tap: Option<Instant>,
}

/// How long a dropped extension keeps its virtual monitor while Zenden reconnects.
// shortcut: fixed until the settings screen (phase 4) makes it configurable.
pub(super) const GRACE: Duration = Duration::from_secs(120);
const RETRY: Duration = Duration::from_secs(2);

type Attempt = mpsc::Receiver<Result<(crate::lan::Link, android_usb::Target)>>;

/// An extension whose transport dropped. It holds the virtual monitor so Windows
/// does not remove the display, move windows or close full-screen games.
pub(super) struct Waiting {
    serial: String,
    display: std::rc::Rc<Adapter>,
    output: [u16; 32],
    cursor: bool,
    since: Instant,
    attempt: Option<Attempt>,
    next_try: Instant,
}

impl Stream {
    pub fn resize(&mut self, height: usize) -> Result<()> {
        if !self.target.interactive() || self.height == height {
            return Ok(());
        }
        let width = match height {
            540 => 960,
            720 => 1280,
            // Only the GPU path encodes 1080p; CPU readback keeps its bounds.
            1080 if self.codec.device().is_some() => 0,
            _ => return Ok(()),
        };
        if width != 0 {
            self.capture.set_bounds(width, height)?;
        }
        self.codec.resize(height)?;
        self.height = height;
        Ok(())
    }
    fn controls(&mut self) -> Result<()> {
        use super::touch::Mode;
        use crate::live::Control;
        self.touch.tick();
        let gestures = self.codec.touches();
        if self.live
            && self.touch.mode == Mode::Independent
            && let Some(output) = self.output
        {
            for event in gestures {
                if !self.touch.apply(output, event) {
                    self.touch.release();
                    self.touch.mode = Mode::Off;
                    break;
                }
            }
        } else if !gestures.is_empty() {
            // Events that cannot be applied may include a lift: release held input.
            self.touch.release();
        }
        match self.codec.control() {
            Some(Control::Resize(h)) => self.resize(h)?,
            Some(Control::Tap(x, y))
                if self.live
                    && self.touch.mode == Mode::LegacyTap
                    && !self.target.gestures()
                    && self
                        .last_tap
                        .is_none_or(|t| t.elapsed() >= Duration::from_millis(120)) =>
            {
                if let Some(name) = self.output {
                    self.last_tap = Some(Instant::now());
                    if !sources::tap(name, x, y) {
                        self.touch.mode = Mode::Off;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn poll(&mut self) -> Result<bool> {
        if let Some(display) = &self.display
            && !display.process.ready()?
        {
            return Ok(false);
        }
        match self.capture.update()? {
            CaptureUpdate::Busy => {}
            CaptureUpdate::SourceClosed => return Ok(false),
            CaptureUpdate::Active {
                preview,
                clear_preview,
                ..
            } => {
                if clear_preview {
                    self.codec.invalidate()?;
                }
                if let Some(frame) = preview {
                    self.codec.offer(frame)?;
                }
            }
        }
        let (_, replaced) = self.codec.take()?;
        let total = self.codec.sent_frames()?;
        self.live = total > 0;
        let now = Instant::now();
        let (last, previous) = *self.sample.get_or_insert((now, total));
        let elapsed = now.duration_since(last).as_secs_f64();
        if elapsed >= 1.0 {
            self.sample = Some((now, total));
            // Most useful first: the panel cuts the end of long lines.
            let path = if self.codec.encoder().is_some() {
                "GPU"
            } else {
                "CPU"
            };
            self.metrics = format!("{:.0} FPS · {path}", (total - previous) as f64 / elapsed);
            if let Some(latency) = self.codec.latency() {
                self.metrics += &format!(" · {} ms", latency.as_millis());
            }
            self.metrics += &format!(" · {replaced} desc.");
        }
        Ok(true)
    }
}

#[derive(Default)]
pub(super) struct Graph {
    pub devices: Vec<Device>,
    pub selected: Option<u32>,
    pub page: usize,
    pub wifi_mode: bool,
    wifi: Vec<crate::lan::Pairing>,
    pub streams: std::collections::BTreeMap<u32, Stream>,
    pub waiting: std::collections::BTreeMap<u32, Waiting>,
    /// The startup driver check, then its problem, if any.
    driver_check: Option<mpsc::Receiver<Result<()>>>,
    pub driver_problem: Option<String>,
    discovery: Option<mpsc::Receiver<std::io::Result<Vec<Device>>>>,
    next_scan: Option<Instant>,
    error: Option<String>,
}
impl Graph {
    pub fn toggle_transport(&mut self) {
        self.wifi_mode = !self.wifi_mode;
        self.selected = None;
        self.page = 0;
        self.error = None;
        self.next_scan = None;
    }

    pub fn update_wifi(&mut self, discovered: Vec<crate::lan::WifiDevice>) -> bool {
        let mut rows = self
            .devices
            .iter()
            .filter(|d| !d.serial.starts_with("wifi:") || d.authorized)
            .cloned()
            .collect::<Vec<_>>();
        for device in discovered {
            let serial = format!("wifi:{}", device.address);
            if rows.iter().any(|d| d.serial == serial) {
                continue;
            }
            let model = if device.label.trim().is_empty() {
                format!("Android · {}", device.address)
            } else {
                format!("{} · {}", device.label, device.address)
            };
            rows.push(Device {
                serial,
                model,
                slot: 0,
                authorized: false,
                ready: false,
            });
        }
        let updated = reconcile(&self.devices, rows);
        let changed = updated != self.devices;
        self.devices = updated;
        self.align_selection();
        changed
    }

    fn filtered(&self) -> impl Iterator<Item = &Device> {
        self.devices
            .iter()
            .filter(|d| d.serial.starts_with("wifi:") == self.wifi_mode)
    }

    fn align_selection(&mut self) {
        let index = self.filtered().position(|d| Some(d.slot) == self.selected);
        if let Some(index) = index {
            self.page = index / PAGE;
        } else {
            self.selected = None;
            self.page = self.page.min(self.pages() - 1);
        }
    }

    pub fn forget_wifi(&mut self, slot: u32) {
        if let Some(device) = self.devices.iter_mut().find(|d| d.slot == slot)
            && let Some(address) = device
                .serial
                .strip_prefix("wifi:")
                .and_then(|ip| ip.parse::<std::net::Ipv4Addr>().ok())
        {
            self.wifi.retain(|p| p.address != address);
            device.authorized = false;
            device.ready = false;
        }
    }

    pub fn pairing(&self, serial: &str) -> Option<crate::lan::Pairing> {
        let address = serial
            .strip_prefix("wifi:")?
            .parse::<std::net::Ipv4Addr>()
            .ok()?;
        self.wifi.iter().copied().find(|p| p.address == address)
    }
    pub fn add_wifi(&mut self, pairing: crate::lan::Pairing) -> Result<()> {
        let serial = format!("wifi:{}", pairing.address);
        if let Some(d) = self.devices.iter().find(|d| d.serial == serial)
            && self.streams.contains_key(&d.slot)
        {
            return Err(Error::new(
                E_FAIL,
                "Detén la sesión antes de cambiar el código.",
            ));
        }
        self.wifi.retain(|p| p.address != pairing.address);
        if self.wifi.len() >= 32 {
            return Err(Error::new(E_FAIL, "Máximo de 32 enlaces Wi-Fi por sesión."));
        }
        self.wifi.push(pairing);
        let d = Device {
            serial: serial.clone(),
            model: self
                .devices
                .iter()
                .find(|d| d.serial == serial)
                .map(|d| d.model.clone())
                .unwrap_or_else(|| format!("Android · {}", pairing.address)),
            slot: 0,
            authorized: true,
            ready: true,
        };
        let mut incoming = self.devices.clone();
        incoming.retain(|d| d.serial != serial);
        incoming.push(d);
        self.devices = reconcile(&self.devices, incoming);
        let index = self
            .devices
            .iter()
            .position(|d| d.serial == serial)
            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
        self.selected = Some(self.devices[index].slot);
        self.align_selection();
        self.error = None;
        Ok(())
    }

    /// Reconnects dropped extensions on their existing monitors and removes the
    /// monitors whose grace period ended. Returns a status line when one changed.
    pub fn reconnect(
        &mut self,
        owner: HWND,
        rate: android_usb::VideoRate,
    ) -> Result<Option<String>> {
        let mut status = None;
        let slots: Vec<u32> = self.waiting.keys().copied().collect();
        for slot in slots {
            if self.streams.contains_key(&slot) {
                // The user started a new session for this device.
                self.waiting.remove(&slot);
                continue;
            }
            let Some(waiting) = self.waiting.get_mut(&slot) else {
                continue;
            };
            if waiting.since.elapsed() >= GRACE {
                log_disconnect(slot, "Se quitó la pantalla virtual al vencer la espera.");
                self.waiting.remove(&slot);
                status = Some("Se quitó la pantalla virtual tras esperar la reconexión.".into());
                continue;
            }
            let finished = match waiting.attempt.as_ref().map(mpsc::Receiver::try_recv) {
                None => None,
                Some(Err(TryRecvError::Empty)) => continue,
                Some(Err(TryRecvError::Disconnected)) => Some(Err(Error::from_hresult(E_FAIL))),
                Some(Ok(result)) => Some(result),
            };
            match finished {
                None if Instant::now() >= waiting.next_try => {
                    let (sender, attempt) = mpsc::channel();
                    let serial = waiting.serial.clone();
                    let wifi = self.pairing(&serial);
                    std::thread::Builder::new()
                        .name("zenden-reconnect".into())
                        .spawn(move || {
                            let _ = sender.send(super::connect_phone(&serial, slot, wifi));
                        })?;
                    if let Some(waiting) = self.waiting.get_mut(&slot) {
                        waiting.attempt = Some(attempt);
                    }
                }
                None => {}
                Some(Err(_)) => {
                    waiting.attempt = None;
                    waiting.next_try = Instant::now() + RETRY;
                }
                Some(Ok((forward, target))) => {
                    let Some(waiting) = self.waiting.remove(&slot) else {
                        continue;
                    };
                    let target = target.with_rate(rate);
                    let started = sources::item_for(owner, &waiting.output).and_then(|item| {
                        item.map(|item| super::start_android_stream(item, target, waiting.cursor))
                            .transpose()
                    });
                    let (capture, codec) = match started {
                        Ok(Some(started)) => started,
                        Ok(None) => {
                            // Windows no longer lists the monitor; nothing is left to resume.
                            log_disconnect(slot, "La pantalla virtual desapareció.");
                            continue;
                        }
                        Err(error) => {
                            log_disconnect(slot, &error.message());
                            let mut waiting = waiting;
                            waiting.attempt = None;
                            waiting.next_try = Instant::now() + RETRY;
                            self.waiting.insert(slot, waiting);
                            continue;
                        }
                    };
                    log_disconnect(slot, "Reconectado.");
                    self.streams.insert(
                        slot,
                        Stream {
                            target,
                            codec,
                            capture,
                            display: Some(waiting.display),
                            output: Some(waiting.output),
                            _forward: forward,
                            cursor: waiting.cursor,
                            sample: None,
                            metrics: String::new(),
                            live: false,
                            height: target.video_settings().map_or(0, |s| s.height),
                            touch: super::touch::Input::default(),
                            last_tap: None,
                        },
                    );
                    status = Some("Conexión recuperada.".into());
                }
            }
        }
        Ok(status)
    }

    /// Checks the virtual display driver in the background so a missing or
    /// unexpected driver shows before the user tries to extend.
    pub fn check_driver(&mut self) {
        let (sender, receiver) = mpsc::channel();
        if std::thread::Builder::new()
            .name("zenden-driver-check".into())
            .spawn(move || {
                let _ = sender.send(crate::virtual_display::verify_driver());
            })
            .is_ok()
        {
            self.driver_check = Some(receiver);
        }
    }

    /// Outputs owned by live and waiting extensions.
    pub fn outputs(&self) -> Vec<[u16; 32]> {
        self.streams
            .values()
            .filter_map(|s| s.output)
            .chain(self.waiting.values().map(|w| w.output))
            .collect()
    }

    /// The shared virtual display adapter, if any extension holds it.
    pub fn adapter(&self) -> Option<std::rc::Rc<Adapter>> {
        self.streams
            .values()
            .find_map(|s| s.display.clone())
            .or_else(|| self.waiting.values().next().map(|w| w.display.clone()))
    }

    pub fn pause_extensions(&mut self) -> Result<std::collections::VecDeque<Paused>> {
        // Recreating the adapter needs every reference released; waiting monitors go too.
        self.waiting.clear();
        let mut pending = Vec::new();
        for s in self.streams.values().filter(|s| s.output.is_some()) {
            s.codec.invalidate()?;
        }
        for (slot, s) in std::mem::take(&mut self.streams) {
            if let Some(output) = s.output {
                drop(s.capture);
                pending.push(Paused {
                    target: s.target,
                    codec: s.codec,
                    forward: s._forward,
                    height: s.height,
                    cursor: s.cursor,
                    output,
                });
            } else {
                self.streams.insert(slot, s);
            }
        }
        pending.sort_by_key(|p| p.output);
        Ok(pending.into())
    }

    pub fn full(&self) -> bool {
        self.adapter()
            .is_some_and(|adapter| self.outputs().len() >= usize::from(adapter.capacity))
    }
    pub fn selected_device(&self) -> Option<&Device> {
        self.devices.iter().find(|d| Some(d.slot) == self.selected)
    }
    pub fn current(&self) -> Option<&Stream> {
        self.streams.get(&self.selected?)
    }
    pub fn visible(&self) -> Vec<&Device> {
        self.filtered().skip(self.page * PAGE).take(PAGE).collect()
    }
    pub fn pages(&self) -> usize {
        self.filtered().count().div_ceil(PAGE).max(1)
    }
    pub fn status(&self) -> String {
        if self.selected_device().is_some_and(|d| d.ready)
            && self.current().is_none()
            && self.full()
        {
            return "Ampliar recreará las pantallas y Windows puede mover las ventanas.".into();
        }
        if let Some(waiting) = self.selected.and_then(|slot| self.waiting.get(&slot)) {
            let left = GRACE.saturating_sub(waiting.since.elapsed()).as_secs();
            return format!("Conexión perdida. Reconectando… La pantalla se mantiene {left} s.");
        }
        if let Some(stream) = self.current() {
            return if !stream.live {
                "Conectando…"
            } else if stream.display.is_some() || stream.output.is_some() {
                "Escritorio extendido"
            } else {
                "Transmitiendo"
            }
            .into();
        }
        if let Some(problem) = &self.driver_problem {
            return format!("Pantalla virtual no disponible: {problem}");
        }
        if !self.wifi_mode
            && let Some(error) = &self.error
        {
            return error.clone();
        }
        if let Some(d) = self.selected_device() {
            return if d.serial.starts_with("wifi:") {
                if d.ready {
                    "Vinculado por Wi-Fi. Elige qué pantalla compartir."
                } else {
                    "Envía la solicitud para vincular este dispositivo."
                }
            } else if !d.authorized {
                "Acepta el permiso de depuración USB."
            } else if !d.ready {
                "Abre Zenden en Android."
            } else {
                "Listo para conectar por USB."
            }
            .into();
        }
        if self.filtered().next().is_none() {
            if self.wifi_mode {
                "Abre Wi-Fi local en Zenden para Android.".into()
            } else {
                "Conecta tu Android por USB.".into()
            }
        } else {
            "Selecciona un dispositivo en el mapa.".into()
        }
    }
    pub fn select(&mut self, id: usize) {
        if id == PREV {
            self.page = self.page.saturating_sub(1);
        } else if id == NEXT {
            self.page = (self.page + 1).min(self.pages() - 1);
        }
        self.selected = if id == PREV || id == NEXT {
            None
        } else {
            self.visible().get(id - NODE).map(|d| d.slot)
        };
    }
    pub fn poll(&mut self, scan: bool) -> Option<String> {
        let mut changed = false;
        if let Some(Ok(result)) = self.driver_check.as_ref().map(mpsc::Receiver::try_recv) {
            self.driver_check = None;
            self.driver_problem = result.err().map(|e| e.message());
            changed = self.driver_problem.is_some();
        }
        let mut failure = None;
        let mut lost_pairings = Vec::new();
        let mut ended = Vec::new();
        for (&slot, stream) in &mut self.streams {
            let prior = (stream.live, stream.height, stream.touch.mode);
            let result = stream.poll().and_then(|active| {
                if active {
                    stream.controls()?;
                }
                Ok(active)
            });
            changed |= prior != (stream.live, stream.height, stream.touch.mode);
            if !matches!(result, Ok(true)) {
                ended.push((slot, result.err()));
            }
        }
        for (slot, error) in ended {
            let Some(stream) = self.streams.remove(&slot) else {
                continue;
            };
            changed = true;
            if error
                .as_ref()
                .is_some_and(|e| e.code() == android_usb::WIFI_PAIRING_LOST)
            {
                lost_pairings.push(slot);
            }
            let reason = error.map_or_else(|| "La transmisión terminó.".into(), |e| e.message());
            log_disconnect(slot, &reason);
            let serial = self
                .devices
                .iter()
                .find(|d| d.slot == slot)
                .map(|d| d.serial.clone());
            if let (Some(display), Some(output), Some(serial)) =
                (stream.display.clone(), stream.output, serial)
            {
                self.waiting.insert(
                    slot,
                    Waiting {
                        serial,
                        display,
                        output,
                        cursor: stream.cursor,
                        since: Instant::now(),
                        attempt: None,
                        next_try: Instant::now() + RETRY,
                    },
                );
            }
            if self.selected == Some(slot) {
                failure = Some(if self.waiting.contains_key(&slot) {
                    format!("Conexión perdida: {reason} Reconectando…")
                } else {
                    reason
                });
            }
        }
        for slot in lost_pairings {
            self.forget_wifi(slot);
        }
        if scan {
            if let Some(rx) = &self.discovery {
                let result = match rx.try_recv() {
                    Ok(r) => Some(r),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => Some(Err(std::io::Error::other(
                        "Se interrumpió la detección USB.",
                    ))),
                };
                if let Some(result) = result {
                    self.discovery = None;
                    let result = if self.wifi.is_empty() {
                        result
                    } else {
                        Ok(result.unwrap_or_default())
                    };
                    match result {
                        Ok(mut rows) => {
                            let held = |slot: u32| {
                                self.streams.contains_key(&slot) || self.waiting.contains_key(&slot)
                            };
                            let missing = carried_over(&self.devices, &rows, held);
                            rows.extend(missing);
                            let updated = reconcile(&self.devices, rows);
                            changed |= self.error.take().is_some() || updated != self.devices;
                            self.devices = updated;
                            self.streams.retain(|slot, _| {
                                self.devices.iter().any(|d| d.slot == *slot && d.authorized)
                            });
                            self.align_selection();
                        }
                        Err(error) => {
                            let msg = error.to_string();
                            changed |= self.error.as_ref() != Some(&msg);
                            self.error = Some(msg);
                        }
                    }
                }
            }
            if !self.wifi_mode
                && self.discovery.is_none()
                && self.next_scan.is_none_or(|t| Instant::now() >= t)
            {
                self.next_scan = Some(Instant::now() + DISCOVERY_INTERVAL);
                let (tx, rx) = mpsc::channel();
                match std::thread::Builder::new()
                    .name("zenden-usb-discovery".into())
                    .spawn(move || {
                        let _ = tx.send(Device::discover());
                    }) {
                    Ok(_) => self.discovery = Some(rx),
                    Err(e) => failure = Some(e.to_string()),
                }
            }
        }
        failure.or_else(|| changed.then(|| self.status()))
    }
}

/// Appends why an extension ended or recovered to `%LOCALAPPDATA%\Zenden\disconnects.log`.
/// Logging is best effort and never interrupts the session.
fn log_disconnect(slot: u32, reason: &str) {
    use std::io::Write;
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let directory = std::path::Path::new(&base).join("Zenden");
    let path = directory.join("disconnects.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::rename(&path, directory.join("disconnects.old.log"));
    }
    // The system writes the current local time into an owned struct.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} pantalla {slot}: {}\n",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        reason.replace(['\r', '\n'], " "),
    );
    let _ = std::fs::create_dir_all(&directory).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?
            .write_all(line.as_bytes())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn device(n: u32) -> Device {
        Device {
            serial: n.to_string(),
            model: "Tablet".into(),
            authorized: true,
            ready: true,
            slot: 0,
        }
    }
    #[test]
    fn survivors_keep_slots_and_new_phones_do_not_inherit_just_removed_sessions() {
        let old = reconcile(&[], vec![device(1), device(2), device(3)]);
        let new = reconcile(&old, vec![device(4), device(3), device(1)]);
        assert_eq!(new.iter().map(|d| d.slot).collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!(new[1].serial, "3");
    }
    #[test]
    fn selecting_paging_and_recovering_in_one_window() -> Result<()> {
        let _apartment = Apartment::initialize()?;
        let mut window = create_window(true)?;
        let mut setup = UsbSetup::create(window.hwnd)?;
        setup.graph.devices = reconcile(&[], (1..=8).map(device).collect());
        usb_theme::install(
            [(window.start, 305), (window.send, 358), (window.stop, 411)],
            &setup,
            window.status,
            window.metrics,
            window.phone_menu,
        );
        window.usb_setup = Some(setup);
        window.update_controls();
        window.command(NODE + 2)?;
        window.command(START)?;
        let setup = window.usb_setup.as_ref().unwrap();
        assert_eq!(setup.graph.selected, Some(3));
        assert!(setup.share_menu);
        window.command(NEXT)?;
        window.command(NODE + 1)?;
        let setup = window.usb_setup.as_ref().unwrap();
        assert_eq!(setup.graph.selected, Some(7));
        assert!(!setup.share_menu);
        assert_eq!(window_text(setup.nodes[1]), "7 · Tablet");
        window.command(PREV)?;
        assert!(window.usb_setup.as_ref().unwrap().graph.selected.is_none());
        exercise_wifi_preview_stop(&mut window)?;
        let mut before = RECT::default();
        let mut restored = RECT::default();
        unsafe { GetWindowRect(window.hwnd, &mut before)? };
        unsafe {
            let _ = ShowWindow(window.status, SW_SHOW);
        }
        window.set_phone_compact(true);
        assert!(window.phone_expanded);
        window.update_controls();
        assert_eq!(
            unsafe { GetWindowLongPtrW(window.status, GWL_STYLE) } & WS_VISIBLE.0 as isize,
            0
        );
        assert_eq!(
            unsafe { GetWindowLongPtrW(window.hwnd, GWL_STYLE) } & WS_CAPTION.0 as isize,
            0
        );
        unsafe {
            SetWindowPos(
                window.hwnd,
                None,
                0,
                0,
                640,
                360,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            )?
        };
        let mut video = RECT::default();
        unsafe { GetClientRect(window.preview, &mut video)? };
        assert_eq!((video.right, video.bottom), (640, 360));
        window.set_phone_compact(false);
        assert_ne!(
            unsafe { GetWindowLongPtrW(window.status, GWL_STYLE) } & WS_VISIBLE.0 as isize,
            0
        );
        unsafe { GetWindowRect(window.hwnd, &mut restored)? };
        assert_eq!(before, restored);
        // The hidden fixture owns its window and has no active capture or USB session.
        unsafe { DestroyWindow(window.hwnd)? };
        Ok(())
    }
    #[test]
    fn unplugged_phone_with_a_waiting_extension_keeps_its_slot() {
        let old = reconcile(&[], vec![device(1), device(2)]);
        let held = old[1].slot;
        // Only phone 1 is still plugged in; phone 2 waits for a reconnect.
        let scanned = vec![old[0].clone()];
        let kept = carried_over(&old, &scanned, |slot| slot == held);
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].serial.as_str(), kept[0].slot), ("2", held));
        assert!(carried_over(&old, &scanned, |_| false).is_empty());
    }

    #[test]
    fn transport_filters_nodes_and_preserves_wifi_selection_on_refresh() {
        let mut graph = Graph {
            devices: reconcile(&[], vec![device(1)]),
            ..Default::default()
        };
        let result = || {
            vec![crate::lan::WifiDevice {
                address: "192.168.1.5".parse().unwrap(),
                label: "Tablet".into(),
            }]
        };
        assert!(graph.update_wifi(result()));
        assert_eq!(graph.visible()[0].serial, "1");
        graph.toggle_transport();
        assert_eq!(graph.visible()[0].model, "Tablet · 192.168.1.5");
        assert!(!graph.visible()[0].ready);
        graph.select(NODE);
        let slot = graph.selected.unwrap();
        assert!(!graph.update_wifi(result()));
        assert_eq!(graph.selected, Some(slot));
        graph
            .add_wifi(crate::lan::Pairing {
                address: "192.168.1.5".parse().unwrap(),
                pin: [1; 32],
                key: [2; 16],
            })
            .unwrap();
        assert!(!graph.update_wifi(Vec::new()));
        assert!(graph.visible()[0].ready);
        graph.toggle_transport();
        assert_eq!(graph.visible()[0].serial, "1");
        assert_eq!(graph.selected, None);
        assert_eq!(DISCOVERY_INTERVAL, Duration::from_secs(10));
    }

    fn exercise_wifi_preview_stop(window: &mut Window) -> Result<()> {
        let setup = window.usb_setup.as_mut().unwrap();
        setup.graph.devices = reconcile(&[], vec![device(1)]);
        setup.graph.toggle_transport();
        setup.graph.add_wifi(crate::lan::Pairing {
            address: "192.168.1.5".parse().unwrap(),
            pin: [1; 32],
            key: [2; 16],
        })?;
        setup.viewing_phone = true;
        setup.forward = Some(crate::lan::Link::Wifi);
        let (_sender, receiver) = mpsc::channel();
        setup.wifi_discovery = Some(receiver);
        window.command(STOP)?;
        let stopped = window.usb_setup.as_ref().unwrap();
        assert!(stopped.forward.is_none());
        let selected = stopped.graph.selected_device().unwrap();
        assert!(!selected.ready);
        assert!(stopped.graph.pairing(&selected.serial).is_none());
        assert!(
            unsafe {
                windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(stopped.transport)
            }
            .as_bool()
        );
        window.command(WIFI)?;
        let usb = window.usb_setup.as_ref().unwrap();
        assert!(!usb.graph.wifi_mode);
        assert!(usb.wifi_discovery.is_none());
        assert_eq!(usb.graph.visible()[0].serial, "1");
        Ok(())
    }

    #[test]
    fn navigate_all_devices_and_clear_stale_selection() {
        let mut graph = Graph {
            devices: reconcile(&[], (1..=13).map(device).collect()),
            ..Default::default()
        };
        for slot in 1..=13 {
            graph.select(NODE + (slot - 1) % PAGE);
            assert_eq!(graph.selected, Some(slot as u32));
            if slot % PAGE == 0 {
                graph.select(NEXT);
                assert!(graph.selected.is_none());
            }
        }
        assert_eq!(graph.visible().len(), 3);
        graph.select(PREV);
        assert_eq!(graph.page, 1);
    }
}
