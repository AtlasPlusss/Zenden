use crate::capture::{Capture, CaptureUpdate};
use crate::live::Worker;
use crate::preview::{HEIGHT, Image, WIDTH};
use crate::receiver::Receiver;
use crate::virtual_display::VirtualDisplay;
use crate::{android_adb, android_usb};
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{self, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Graphics::Capture::{
    GraphicsCaptureItem, GraphicsCapturePicker, GraphicsCaptureSession,
};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, LRESULT, RECT, S_OK, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BeginPaint, COLOR_WINDOW, DIB_RGB_COLORS,
    EndPaint, FillRect, GetStockObject, HBRUSH, InvalidateRect, PAINTSTRUCT, SRCCOPY,
    StretchDIBits,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::{IInitializeWithWindow, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HRESULT, HSTRING, Interface, PCWSTR, Result, w};
use windows_future::{AsyncStatus, IAsyncOperation};

const START: usize = 101;
const STOP: usize = 102;
const STATUS: usize = 103;
const SEND: usize = 104;
const COMMAND: u32 = WM_APP + 1;
const TIMER: usize = 1;

#[cfg(test)]
mod capture_test;
mod usb_theme;

thread_local! {
    // There is one preview control on the UI thread. Only owned, reduced images reach it.
    static PREVIEW: RefCell<Option<(Image, Option<Instant>)>> = const { RefCell::new(None) };
    static PAINT_AGE_MS: Cell<Option<u128>> = const { Cell::new(None) };
}

enum State {
    Idle,
    Selecting {
        operation: IAsyncOperation<GraphicsCaptureItem>,
        send: bool,
    },
    Active {
        capture: Capture,
        codec: Worker,
        send: bool,
    },
}

struct AndroidDisplay {
    target: android_usb::Target,
    device: Option<VirtualDisplay>,
    pending_since: Option<Instant>,
    extended: bool,
}

struct UsbSetup {
    controls: [HWND; 4],
    heading: [HWND; 3],
    extended: bool,
    pending: Option<mpsc::Receiver<Result<(android_adb::Forward, android_usb::Target)>>>,
    forward: Option<android_adb::Forward>,
    discovery: Option<mpsc::Receiver<(String, bool, String)>>,
    next_scan: Instant,
    ready_for: Option<String>,
    discovery_status: String,
}

impl UsbSetup {
    fn create(owner: HWND, extended: bool) -> Result<Self> {
        let instance = unsafe { GetModuleHandleW(None)? }.into();
        let field = |class, text, styles: WINDOW_STYLE, x, y, width, height| {
            // All child controls belong to the active UI thread's window.
            unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    class,
                    text,
                    WS_CHILD | WS_VISIBLE | styles,
                    x,
                    y,
                    width,
                    height,
                    Some(owner),
                    None,
                    Some(instance),
                    None,
                )
            }
        };
        let label = WINDOW_STYLE::default();
        let edit = WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32);
        Ok(Self {
            controls: [
                field(
                    w!("STATIC"),
                    w!("Serie USB (opcional)"),
                    label,
                    760,
                    390,
                    190,
                    23,
                )?,
                field(w!("EDIT"), w!(""), edit, 760, 416, 190, 28)?,
                field(
                    w!("STATIC"),
                    w!("Número de pantalla"),
                    label,
                    760,
                    461,
                    188,
                    23,
                )?,
                field(w!("EDIT"), w!("1"), edit, 760, 487, 62, 28)?,
            ],
            heading: [
                field(w!("STATIC"), w!("Zenden"), label, 22, 24, 133, 40)?,
                field(w!("STATIC"), w!("Pantallas"), label, 188, 23, 452, 45)?,
                field(w!("STATIC"), w!("Android"), label, 760, 108, 190, 30)?,
            ],
            extended,
            pending: None,
            forward: None,
            discovery: None,
            next_scan: Instant::now(),
            ready_for: None,
            discovery_status: String::new(),
        })
    }

    fn scan(&mut self) -> Result<Option<String>> {
        let current = window_text(self.controls[1]).trim().to_owned();
        if let Some(discovery) = self.discovery.as_ref() {
            match discovery.try_recv() {
                Ok((serial, ready, status)) => {
                    self.discovery = None;
                    if serial == current {
                        self.ready_for = ready.then_some(serial);
                        if self.discovery_status != status {
                            self.discovery_status.clone_from(&status);
                            return Ok(Some(status));
                        }
                        return Ok(None);
                    }
                    self.next_scan = Instant::now();
                }
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => self.discovery = None,
            }
        }
        if Instant::now() < self.next_scan {
            return Ok(None);
        }
        self.next_scan = Instant::now() + Duration::from_secs(2);
        let (send, receive) = mpsc::channel();
        std::thread::Builder::new()
            .name("zenden-usb-discovery".into())
            .spawn(move || {
                let (ready, message) = match android_adb::Phone::find(&current) {
                    Ok(phone) if phone.receiver_ready() => (
                        true,
                        format!("{} listo. Elige cómo usar la pantalla.", phone.model()),
                    ),
                    Ok(_) => (
                        false,
                        "Teléfono detectado. Abre Zenden en Android.".to_owned(),
                    ),
                    Err(error) => (false, error.to_string()),
                };
                let _ = send.send((current, ready, message));
            })?;
        self.discovery = Some(receive);
        Ok(None)
    }
}

fn window_text(window: HWND) -> String {
    let mut text = [0; 256];
    // Windows writes no more than the supplied space, including the terminator.
    let len = unsafe { GetWindowTextW(window, &mut text) };
    String::from_utf16_lossy(&text[..len as usize])
}

struct Window {
    hwnd: HWND,
    start: HWND,
    send: HWND,
    stop: HWND,
    status: HWND,
    metrics: HWND,
    preview: HWND,
    state: State,
    retiring: Option<JoinHandle<()>>,
    last_paint_ms: Option<u128>,
    android: Option<AndroidDisplay>,
    usb_setup: Option<UsbSetup>,
}

impl Window {
    fn command(&mut self, command: usize) -> Result<()> {
        if command == STOP {
            self.stop(if self.usb_setup.is_some() {
                "Sesión detenida."
            } else {
                "Capture stopped."
            });
            return Ok(());
        }
        if let Some(setup) = self.usb_setup.as_mut()
            && setup.forward.is_none()
        {
            if setup.pending.is_some() || self.retiring.is_some() {
                return Ok(());
            }
            if command == SEND && !setup.extended {
                let path = HSTRING::from(std::env::current_exe()?.as_os_str());
                // Launch only our own executable and let Windows handle elevation.
                let launched = unsafe {
                    ShellExecuteW(
                        Some(self.hwnd),
                        w!("runas"),
                        &path,
                        w!("--android-extend"),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    )
                };
                if launched.0 as isize > 32 {
                    unsafe { DestroyWindow(self.hwnd)? };
                } else {
                    self.status("Para extender el escritorio, acepta la solicitud de Windows.");
                }
                return Ok(());
            }
            let serial = window_text(setup.controls[1]);
            let slot = match window_text(setup.controls[3]).trim() {
                "1" => 1,
                "2" => 2,
                _ => return Err(Error::new(E_FAIL, "Selecciona la pantalla 1 o 2.")),
            };
            let extended = setup.extended;
            let (sender, pending) = mpsc::channel();
            std::thread::Builder::new()
                .name("zenden-usb-setup".into())
                .spawn(move || {
                    let result = (|| -> Result<_> {
                        let phone = android_adb::Phone::find(serial.trim())?;
                        if !phone.receiver_ready() {
                            return Err(Error::new(
                                E_FAIL,
                                "Abre Zenden y deja activo el receptor USB en Android.",
                            ));
                        }
                        if extended {
                            crate::virtual_display::stage_embedded_package()?;
                        }
                        let forward = android_adb::Forward::open(phone)?;
                        let target =
                            android_usb::Target::automatic(forward.port, slot, forward.pairing()?);
                        Ok((forward, target))
                    })();
                    let _ = sender.send(result);
                })?;
            setup.pending = Some(pending);
            self.controls("Buscando el teléfono por USB...");
            return Ok(());
        }
        self.start_selection(command == SEND)
    }

    fn start_selection(&mut self, send: bool) -> Result<()> {
        if !matches!(self.state, State::Idle) || self.retiring.is_some() {
            return Ok(());
        }
        if !GraphicsCaptureSession::IsSupported()? {
            self.controls("Screen capture is unavailable on this system.");
            return Ok(());
        }
        if let Some(android) = self.android.as_mut() {
            if !send || android.pending_since.is_some() {
                return Ok(());
            }
            if android.extended && android.device.is_none() {
                android.device = Some(VirtualDisplay::create(android.target.slot)?);
                android.pending_since = Some(Instant::now());
                self.controls("Añadiendo la pantalla virtual...");
                return Ok(());
            }
        }
        let picker = GraphicsCapturePicker::new()?;
        let initializer = picker.cast::<IInitializeWithWindow>()?;
        // The top-level HWND belongs to this STA and stays alive while the picker runs.
        unsafe { initializer.Initialize(self.hwnd)? };
        self.state = State::Selecting {
            operation: picker.PickSingleItemAsync()?,
            send,
        };
        self.controls(if let Some(android) = self.android.as_ref() {
            if android.extended {
                "Selecciona la pantalla extendida en el selector de Windows."
            } else {
                "Selecciona la ventana o pantalla que quieres mostrar en Android."
            }
        } else if send {
            "Choose a source to send to the local receiver window."
        } else {
            "Choose a window or display in the Windows picker."
        });
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        if let Some(setup) = self.usb_setup.as_mut()
            && let Some(pending) = setup.pending.as_ref()
        {
            match pending.try_recv() {
                Ok(result) => {
                    setup.pending = None;
                    let (forward, target) = result?;
                    setup.forward = Some(forward);
                    self.android = Some(AndroidDisplay {
                        target,
                        device: None,
                        pending_since: None,
                        extended: setup.extended,
                    });
                    self.start_selection(true)?;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    return Err(Error::new(E_FAIL, "Se interrumpió la conexión USB."));
                }
            }
        }
        if let Some(setup) = self.usb_setup.as_mut()
            && setup.pending.is_none()
            && setup.forward.is_none()
            && self.retiring.is_none()
            && let Some(status) = setup.scan()?
        {
            self.controls(&status);
        }
        if let Some(android) = self.android.as_mut()
            && let Some(since) = android.pending_since
        {
            if let Some(device) = android.device.as_ref()
                && device.ready()?
            {
                android.pending_since = None;
                // The button belongs to this UI thread.
                unsafe { SetWindowTextW(self.send, w!("Elegir pantalla"))? };
                self.controls(
                    "En Configuración de pantalla de Windows, selecciona Extender. Después pulsa Elegir pantalla.",
                );
            } else if since.elapsed() >= Duration::from_secs(10) {
                return Err(Error::new(E_FAIL, "Windows did not enumerate the display"));
            }
        }
        if self.retiring.as_ref().is_some_and(JoinHandle::is_finished) {
            if let Some(worker) = self.retiring.take() {
                let _ = worker.join();
            }
            self.update_controls();
        }
        match &self.state {
            State::Idle => {}
            State::Selecting { operation, send } => match operation.Status()? {
                AsyncStatus::Started => {}
                AsyncStatus::Canceled => self.stop("Selection canceled."),
                _ => {
                    let item = match operation.GetResults() {
                        Ok(item) => item,
                        // A completed picker returns a null capture item on dismissal.
                        Err(error) if error.code() == S_OK => {
                            self.stop("Selection canceled.");
                            return Ok(());
                        }
                        Err(error) => return Err(error),
                    };
                    self.status("Starting capture...");
                    let send = *send;
                    let profile = if self
                        .android
                        .as_ref()
                        .is_some_and(|android| android.target.hd)
                    {
                        android_usb::HD_CAPTURE
                    } else {
                        crate::preview::DEFAULT_PROFILE
                    };
                    let capture = Capture::start_with_profile(item, profile)?;
                    self.state = State::Active {
                        capture,
                        codec: if let Some(android) = self.android.as_ref() {
                            Worker::start_android(android.target)?
                        } else if send {
                            Worker::start_child()?
                        } else {
                            Worker::start()?
                        },
                        send,
                    };
                    self.controls(if self.android.is_some() {
                        "Conectando con Android por USB..."
                    } else if send {
                        "Sending capture to the private receiver window."
                    } else {
                        "Capturing. Waiting for the first decoded frame..."
                    });
                }
            },
            State::Active {
                capture,
                codec,
                send,
            } => {
                if *send && codec.child_closed()? {
                    self.stop("The receiver closed. Capture stopped.");
                    return Ok(());
                }
                match capture.update()? {
                    CaptureUpdate::Busy => return Ok(()),
                    CaptureUpdate::SourceClosed => {
                        self.stop("The selected source closed.");
                        return Ok(());
                    }
                    CaptureUpdate::Active {
                        sample,
                        replacements,
                        preview,
                        clear_preview,
                    } => {
                        if clear_preview {
                            codec.invalidate()?;
                            self.show_preview(None);
                            self.last_paint_ms = None;
                        }
                        if let Some(frame) = preview {
                            codec.offer(frame)?;
                        }
                        if let Some(sample) = sample {
                            let seconds = sample.elapsed_ticks as f64 / 10_000_000.0;
                            let fps = if seconds > 0.0 {
                                (sample.sequence - 1) as f64 / seconds
                            } else {
                                0.0
                            };
                            if self.usb_setup.is_some() {
                                let transmitting = "Transmitiendo por USB";
                                if window_text(self.status) != transmitting {
                                    self.status(transmitting);
                                }
                            } else {
                                self.status(&format!(
                                "{} · {} × {} px\r\n{} frames · {:.1} average FPS · {} metadata samples replaced\r\nLatest sample age: {} ms",
                                if self.android.is_some() { "Transmitiendo por USB" } else if *send { "Sending to local receiver" } else { "Capturing" },
                                sample.size.Width, sample.size.Height, sample.sequence, fps, replacements, sample.arrived.elapsed().as_millis(),
                                ));
                            }
                        }
                    }
                }
                let (decoded, replaced) = codec.take()?;
                if *send {
                    let transport = if self.android.is_some() {
                        "Android USB"
                    } else {
                        "Private H.264 pipe"
                    };
                    if self.usb_setup.is_none() {
                        self.set_metrics(&format!("{transport} · {replaced} queue replacements"));
                    }
                    return Ok(());
                }
                if let Some(frame) = decoded {
                    self.show_preview(Some(frame));
                }
                if let Some(age) = PAINT_AGE_MS.with(Cell::take) {
                    self.last_paint_ms = Some(age);
                }
                let age = self
                    .last_paint_ms
                    .map_or_else(|| "waiting".to_owned(), |ms| format!("{ms} ms"));
                self.set_metrics(&format!(
                    "H.264 · capture to paint: {age} · {replaced} queue replacements"
                ));
            }
        }
        Ok(())
    }

    fn stop(&mut self, status: &str) {
        self.show_preview(None);
        self.last_paint_ms = None;
        self.set_metrics("");
        if let Some(worker) = release(std::mem::replace(&mut self.state, State::Idle)) {
            self.retiring = Some(worker);
        }
        if let Some(android) = self.android.as_mut() {
            android.device = None;
            android.pending_since = None;
            // The button belongs to this UI thread.
            let _ = unsafe { SetWindowTextW(self.send, w!("Add Android display")) };
        }
        if let Some(setup) = self.usb_setup.as_mut() {
            setup.pending = None;
            setup.forward = None;
            self.android = None;
            unsafe {
                let _ = SetWindowTextW(self.send, w!("Extender escritorio"));
            }
        }
        self.controls(status);
    }

    fn show_preview(&self, image: Option<(Image, Instant)>) {
        if image.is_none() {
            PAINT_AGE_MS.with(|age| age.set(None));
        }
        PREVIEW.with(|current| current.replace(image.map(|(image, time)| (image, Some(time)))));
        // This child HWND belongs to the UI thread. The next paint draws its owned image.
        let _ = unsafe { InvalidateRect(Some(self.preview), None, false) };
    }

    fn status(&self, text: &str) {
        // The child window handle belongs to this UI thread.
        let _ = unsafe { SetWindowTextW(self.status, &HSTRING::from(text)) };
    }

    fn set_metrics(&self, text: &str) {
        // This child control belongs to the UI thread.
        let _ = unsafe { SetWindowTextW(self.metrics, &HSTRING::from(text)) };
    }

    fn controls(&self, status: &str) {
        self.status(status);
        self.update_controls();
    }

    fn update_controls(&self) {
        let idle = matches!(self.state, State::Idle);
        let adding_display = self
            .android
            .as_ref()
            .is_some_and(|android| android.pending_since.is_some());
        let has_display = self
            .android
            .as_ref()
            .is_some_and(|android| android.device.is_some());
        if let Some(setup) = self.usb_setup.as_ref() {
            let connecting = setup.pending.is_some();
            let connected = setup.forward.is_some();
            let show_send = if setup.extended {
                connected
            } else {
                !connected
            };
            let ready = setup.ready_for.as_deref() == Some(window_text(setup.controls[1]).trim());
            let streaming = matches!(self.state, State::Active { .. });
            usb_theme::set_link(self.hwnd, ready || connected, streaming);
            let quality = match self.android.as_ref() {
                Some(android) if android.target.hd => "Calidad USB · 720p",
                Some(_) => "Calidad USB · 448 × 256",
                None => "",
            };
            self.set_metrics(quality);
            unsafe {
                for control in setup.controls {
                    let _ = ShowWindow(control, if connected { SW_HIDE } else { SW_SHOW });
                    let _ = EnableWindow(control, !connecting);
                }
                let _ = ShowWindow(self.send, if show_send { SW_SHOW } else { SW_HIDE });
                let _ = ShowWindow(self.start, if connected { SW_HIDE } else { SW_SHOW });
                let _ = EnableWindow(
                    self.start,
                    !connected && !connecting && ready && self.retiring.is_none(),
                );
                let _ = EnableWindow(self.send, idle && !connecting && !adding_display);
                let _ = ShowWindow(
                    self.stop,
                    if connected || connecting {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                );
            }
            return;
        }
        // Both controls are owned by this parent window and UI thread.
        unsafe {
            let _ = EnableWindow(
                self.start,
                idle && self.retiring.is_none() && self.android.is_none(),
            );
            let _ = EnableWindow(
                self.send,
                idle && self.retiring.is_none() && !adding_display,
            );
            let _ = EnableWindow(self.stop, !idle || has_display);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        PREVIEW.with(|current| current.replace(None));
        release(std::mem::replace(&mut self.state, State::Idle));
        usb_theme::remove();
    }
}

fn release(state: State) -> Option<JoinHandle<()>> {
    match state {
        State::Idle => None,
        State::Selecting { operation, .. } => {
            let _ = operation.Cancel();
            None
        }
        State::Active { capture, codec, .. } => {
            let worker = codec.stop();
            drop(capture);
            worker
        }
    }
}

pub(crate) enum Mode {
    Capture,
    AndroidSetup { extended: bool },
    AndroidUsb(android_usb::Target),
    SyntheticReceiver(u16),
    PrivateReceiver,
}

pub(crate) fn run(mode: Mode) -> Result<()> {
    let _apartment = Apartment::initialize()?;
    let receiver = match mode {
        Mode::Capture | Mode::AndroidUsb(_) | Mode::AndroidSetup { .. } => None,
        Mode::SyntheticReceiver(port) => Some(Receiver::start(port).map_err(Error::from)?),
        Mode::PrivateReceiver => Some(Receiver::from_pipe().map_err(Error::from)?),
    };
    let mut window = create_window(matches!(mode, Mode::AndroidSetup { .. }))?;
    if let Some(receiver) = &receiver {
        // Receiver mode has no capture controls and uses the same paint surface.
        unsafe {
            let _ = ShowWindow(window.start, SW_HIDE);
            let _ = ShowWindow(window.stop, SW_HIDE);
            let _ = ShowWindow(window.send, SW_HIDE);
            let title = if matches!(mode, Mode::PrivateReceiver) {
                w!("Zenden Private Receiver")
            } else {
                w!("Zenden Synthetic Receiver")
            };
            SetWindowTextW(window.hwnd, title)?;
        }
        window.status(&receiver.waiting);
    } else if let Mode::AndroidUsb(target) = mode {
        window.android = Some(AndroidDisplay {
            target,
            device: None,
            pending_since: None,
            extended: true,
        });
        // The controls and window are owned by this UI thread.
        unsafe {
            let _ = ShowWindow(window.start, SW_HIDE);
            SetWindowTextW(
                window.hwnd,
                &HSTRING::from(format!("Zenden Android USB · Display {}", target.slot)),
            )?;
            SetWindowTextW(window.send, w!("Add Android display"))?;
        }
        window.controls("Start the USB receiver on Android, then add a display.");
    } else if let Mode::AndroidSetup { extended } = mode {
        let setup = UsbSetup::create(window.hwnd, extended)?;
        usb_theme::install(
            [
                (window.start, if extended { 252 } else { 299 }),
                (window.send, 252),
                (window.stop, 346),
            ],
            &setup.heading,
            &setup.controls,
            window.status,
            window.metrics,
            if extended { START } else { SEND },
        );
        usb_theme::style_caption(window.hwnd);
        window.usb_setup = Some(setup);
        unsafe {
            let _ = ShowWindow(window.preview, SW_HIDE);
            SetWindowTextW(window.hwnd, w!("Zenden · Android por USB"))?;
            SetWindowTextW(
                window.start,
                if extended {
                    w!("Añadir pantalla")
                } else {
                    w!("Compartir pantalla")
                },
            )?;
            SetWindowTextW(window.stop, w!("Detener"))?;
            SetWindowTextW(window.send, w!("Extender escritorio"))?;
        }
        window.controls(if extended {
            "Buscando el teléfono. El modo extendido usa el controlador de prueba."
        } else {
            "Buscando el teléfono. Abre Zenden en Android."
        });
    } else {
        window.controls("Ready. Choose a window or display to begin.");
    }
    // The message buffer is initialized, and the HWND is owned by this thread.
    unsafe {
        if SetTimer(Some(window.hwnd), TIMER, 33, None) == 0 {
            return Err(Error::from_thread());
        }
        let _ = ShowWindow(window.hwnd, SW_SHOW);
        let mut message = MSG::default();
        loop {
            match GetMessageW(&mut message, None, 0, 0).0 {
                -1 => return Err(Error::from_thread()),
                0 => return Ok(()),
                _ => {}
            }
            if window.usb_setup.is_some()
                && message.message == WM_KEYDOWN
                && IsDialogMessageW(window.hwnd, &message).as_bool()
            {
                continue;
            }
            if message.hwnd == window.hwnd {
                let result = match message.message {
                    COMMAND if receiver.is_none() => window.command(message.wParam.0),
                    WM_TIMER if message.wParam.0 == TIMER => {
                        if let Some(receiver) = &receiver {
                            let update = receiver.poll();
                            if let Some(status) = update.status {
                                window.status(&status);
                            }
                            if update.clear || update.frame.is_some() {
                                PREVIEW.with(|current| {
                                    current.replace(update.frame.map(|image| (image, None)))
                                });
                                let _ = InvalidateRect(Some(window.preview), None, false);
                            }
                            if update.finished {
                                DestroyWindow(window.hwnd)
                            } else {
                                Ok(())
                            }
                        } else {
                            window.tick()
                        }
                    }
                    _ => {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                        Ok(())
                    }
                };
                if let Err(error) = result {
                    if window.usb_setup.is_some() {
                        window.stop(&error.message());
                        continue;
                    }
                    let reason = if window.android.is_some() {
                        "Android USB session ended. Check the driver, USB forward and pairing code."
                    } else if error.code() == windows::Win32::Foundation::E_INVALIDARG {
                        "Unsupported source size or capture configuration."
                    } else {
                        "Could not start or continue capture. Try selecting the source again."
                    };
                    window.stop(&format!(
                        "{reason}\r\nWindows code {:#010x}",
                        error.code().0 as u32
                    ));
                }
            } else {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

struct Apartment;

impl Apartment {
    fn initialize() -> Result<Self> {
        // This guard is created and dropped on the UI thread.
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED)? };
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // Matches the successful RoInitialize on this thread.
        unsafe { RoUninitialize() };
    }
}

fn create_window(usb_layout: bool) -> Result<Window> {
    // The class name is static and the module and child handles live on this UI thread.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class_name = w!("ZendenCaptureDiagnostic");
        let class = WNDCLASSW {
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 as usize + 1) as *mut _),
            lpszClassName: class_name,
            lpfnWndProc: Some(window_proc),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_thread());
        }
        let preview_class = w!("ZendenLocalPreview");
        let preview_window = WNDCLASSW {
            hInstance: instance,
            lpszClassName: preview_class,
            lpfnWndProc: Some(preview_proc),
            ..Default::default()
        };
        if RegisterClassW(&preview_window) == 0 {
            return Err(Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("Zenden Capture Diagnostic"),
            WS_OVERLAPPED
                | WS_CAPTION
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | if usb_layout {
                    WS_CLIPCHILDREN
                } else {
                    WINDOW_STYLE::default()
                },
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            if usb_layout { 1000 } else { 490 },
            if usb_layout { 614 } else { 474 },
            None,
            None,
            Some(instance),
            None,
        )?;
        let start = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("Select and start"),
            WS_VISIBLE | WS_CHILD | WS_TABSTOP,
            18,
            16,
            140,
            32,
            Some(hwnd),
            Some(HMENU(START as *mut _)),
            Some(instance),
            None,
        )?;
        let stop = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("Stop"),
            WS_VISIBLE | WS_CHILD | WS_TABSTOP,
            168,
            16,
            90,
            32,
            Some(hwnd),
            Some(HMENU(STOP as *mut _)),
            Some(instance),
            None,
        )?;
        let send = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("Send to local window"),
            WS_VISIBLE | WS_CHILD | WS_TABSTOP,
            270,
            16,
            196,
            32,
            Some(hwnd),
            Some(HMENU(SEND as *mut _)),
            Some(instance),
            None,
        )?;
        let status = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WS_VISIBLE | WS_CHILD,
            18,
            66,
            435,
            76,
            Some(hwnd),
            Some(HMENU(STATUS as *mut _)),
            Some(instance),
            None,
        )?;
        let preview = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            preview_class,
            w!("Local capture preview"),
            WS_VISIBLE | WS_CHILD,
            18,
            144,
            WIDTH as i32,
            HEIGHT as i32,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )?;
        let metrics = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WS_VISIBLE | WS_CHILD,
            18,
            409,
            448,
            22,
            Some(hwnd),
            None,
            Some(instance),
            None,
        )?;
        Ok(Window {
            hwnd,
            start,
            send,
            stop,
            status,
            metrics,
            preview,
            state: State::Idle,
            retiring: None,
            last_paint_ms: None,
            android: None,
            usb_setup: None,
        })
    }
}

extern "system" fn preview_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Windows supplies this control's HWND and owns the paint DC until EndPaint.
    unsafe {
        if message != WM_PAINT {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut paint);
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client).is_ok() {
            FillRect(dc, &client, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            PREVIEW.with(|current| {
                let mut current = current.borrow_mut();
                let Some((image, captured)) = current.as_mut() else {
                    return;
                };
                let width = image.width as i32;
                let height = image.height as i32;
                let bitmap = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: width,
                        biHeight: -height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let rows = StretchDIBits(
                    dc,
                    (client.right - width) / 2,
                    (client.bottom - height) / 2,
                    width,
                    height,
                    0,
                    0,
                    width,
                    height,
                    Some(image.pixels.as_ptr().cast()),
                    &bitmap,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                );
                if rows > 0
                    && let Some(start) = captured.take()
                {
                    PAINT_AGE_MS.with(|age| age.set(Some(start.elapsed().as_millis())));
                }
            });
        }
        let _ = EndPaint(hwnd, &paint);
        LRESULT(0)
    }
}

extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(result) = usb_theme::handle(hwnd, message, wparam, lparam) {
        return result;
    }
    // Windows supplies a valid handle and arguments for this registered window proc.
    unsafe {
        match message {
            WM_COMMAND if wparam.0 >> 16 == 0 && matches!(wparam.0, START | SEND | STOP) => {
                // Queue the action so opening the picker cannot reenter application state.
                let _ = PostMessageW(Some(hwnd), COMMAND, wparam, LPARAM(0));
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

pub(crate) fn show_startup_error(code: HRESULT) {
    let message = HSTRING::from(format!(
        "Unable to open the capture diagnostic.\r\nWindows code {:#010x}",
        code.0 as u32
    ));
    // The string buffers remain valid until the modal error dialog returns.
    unsafe {
        MessageBoxW(None, &message, w!("Zenden"), MB_OK | MB_ICONERROR);
    }
}
