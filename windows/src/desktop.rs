use crate::capture::{Capture, CaptureUpdate};
use crate::live::Worker;
use crate::preview::{HEIGHT, Image, WIDTH};
use crate::receiver::Receiver;
use crate::virtual_display::{DisplayBroker, VirtualDisplay, verify_driver};
use crate::{android_adb, android_usb};
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{self, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Graphics::Capture::{
    GraphicsCaptureItem, GraphicsCapturePicker, GraphicsCaptureSession,
};
use windows::Win32::Foundation::{
    E_FAIL, ERROR_CANCELLED, HWND, LPARAM, LRESULT, RECT, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BeginPaint, COLOR_WINDOW, DIB_RGB_COLORS,
    EndPaint, FillRect, GetStockObject, HALFTONE, HBRUSH, InvalidateRect, PAINTSTRUCT, SRCCOPY,
    SetBrushOrgEx, SetStretchBltMode, StretchDIBits,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HRESULT, HSTRING, Interface, PCWSTR, Result, w};
use windows_future::{AsyncStatus, IAsyncOperation};

const START: usize = 101;
const STOP: usize = 102;
const STATUS: usize = 103;
const SEND: usize = 104;
const NAV_SCREENS: usize = 105;
const NAV_SETTINGS: usize = 106;
const WIFI: usize = 119;
const PAIR: usize = 120;
const REFRESH_SOURCES: usize = 107;
use graph::{NEXT, NODE, PAGE, PREV};
mod graph;
const VIEW_PHONE: usize = 109;
const SHARE_WINDOW: usize = 110;
const SHARE_DISPLAY: usize = 111;
const VIDEO_PROFILE: usize = 112;
const VIDEO_STATS: usize = 113;
const RESOLUTION: usize = 117;
const TOUCH: usize = 118;
const VIDEO_CURSOR: usize = 114;
const SOURCE_LIST: usize = 115;
const METRICS: usize = 116;
const PHONE_MENU: usize = 121;
const COMMAND: u32 = WM_APP + 1;
const DISPLAY_CHANGED: u32 = WM_APP + 2;
const PHONE_PREVIEW: i32 = 122;
const TIMER: usize = 1;

#[cfg(test)]
mod capture_test;
mod sources;
mod touch;
mod usb_theme;

thread_local! {
    static COMPACT_PHONE: Cell<bool> = const { Cell::new(false) };
    // There is one preview control on the UI thread. Only owned, reduced images reach it.
    static PREVIEW: RefCell<Option<(Image, Option<Instant>)>> = const { RefCell::new(None) };
    static PAINT_AGE_MS: Cell<Option<u128>> = const { Cell::new(None) };
}

enum State {
    Idle,
    Receiving(Worker),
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
    nav: [HWND; 2],
    transport: HWND,
    pairing: [HWND; 2],
    next_wifi_scan: Option<Instant>,
    wifi_task: Option<mpsc::Receiver<crate::lan::WifiEvent>>,
    wifi_discovery: Option<mpsc::Receiver<std::io::Result<Vec<crate::lan::WifiDevice>>>>,
    wifi_confirmation: Option<crate::lan::Pairing>,
    picker: [HWND; 3],
    nodes: [HWND; PAGE],
    pages: [HWND; 2],
    graph: graph::Graph,
    resuming: std::collections::VecDeque<graph::Paused>,
    broker: Option<std::rc::Rc<DisplayBroker>>,
    view: HWND,
    share_window: HWND,
    share_display: HWND,
    profile: HWND,
    stats: HWND,
    cursor_button: HWND,
    resolution: HWND,
    touch: HWND,
    show_cursor: bool,

    share_menu: bool,
    viewing_phone: bool,
    source_kind: sources::Kind,
    video_rate: android_usb::VideoRate,
    show_stats: bool,

    settings: bool,
    sources: Option<Vec<sources::Source>>,
    baseline: Option<Vec<[u16; 32]>>,
    display: Option<std::rc::Rc<graph::Adapter>>,
    output: Option<[u16; 32]>,
    display_since: Option<Instant>,
    next_display_check: Instant,
    configure_display: bool,
    requested_extend: bool,
    pending: Option<mpsc::Receiver<Result<(crate::lan::Link, android_usb::Target)>>>,
    forward: Option<crate::lan::Link>,
}

impl UsbSetup {
    fn scan_wifi(&mut self) -> Result<()> {
        self.next_wifi_scan = Some(Instant::now() + graph::DISCOVERY_INTERVAL);
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("zenden-wifi-discovery".into())
            .spawn(move || {
                let _ = tx.send(crate::lan::discover());
            })?;
        self.wifi_discovery = Some(rx);
        Ok(())
    }

    fn create(owner: HWND) -> Result<Self> {
        let instance = unsafe { GetModuleHandleW(None)? }.into();
        let child = |class, text, styles, id: usize, bounds: (i32, i32, i32, i32)| {
            let (x, y, width, height) = bounds;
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
                    (id != 0).then_some(HMENU(id as *mut _)),
                    Some(instance),
                    None,
                )
            }
        };
        let field = |class, text, styles, x, y, width, height| {
            child(class, text, styles, 0, (x, y, width, height))
        };
        let label = WINDOW_STYLE::default();
        let mut nodes = [HWND::default(); PAGE];
        for (i, node) in nodes.iter_mut().enumerate() {
            *node = child(
                w!("BUTTON"),
                w!("Android"),
                WS_TABSTOP,
                NODE + i,
                (470, 100, 225, 70),
            )?;
        }
        Ok(Self {
            controls: [
                field(
                    w!("STATIC"),
                    w!("Conexión de dispositivos"),
                    label,
                    217,
                    120,
                    440,
                    28,
                )?,
                field(
                    w!("STATIC"),
                    w!(
                        "Selecciona cada teléfono o tablet en el mapa. Windows asigna las pantallas automáticamente."
                    ),
                    label,
                    217,
                    159,
                    430,
                    65,
                )?,
                field(w!("STATIC"), w!("Vídeo"), label, 217, 246, 440, 26)?,
                field(
                    w!("STATIC"),
                    w!("Los cambios se aplican a las nuevas transmisiones."),
                    label,
                    217,
                    281,
                    430,
                    51,
                )?,
            ],
            heading: [
                field(w!("STATIC"), w!("Zenden"), label, 53, 23, 95, 35)?,
                field(w!("STATIC"), w!("Pantallas"), label, 188, 23, 452, 45)?,
                field(w!("STATIC"), w!("Android"), label, 760, 108, 174, 30)?,
            ],
            nav: [
                child(
                    w!("BUTTON"),
                    w!("Pantallas"),
                    WS_TABSTOP,
                    NAV_SCREENS,
                    (12, 84, 137, 42),
                )?,
                child(
                    w!("BUTTON"),
                    w!("Ajustes"),
                    WS_TABSTOP,
                    NAV_SETTINGS,
                    (12, 133, 137, 42),
                )?,
            ],
            transport: child(
                w!("BUTTON"),
                w!("USB"),
                WS_TABSTOP,
                WIFI,
                (585, 29, 122, 39),
            )?,
            next_wifi_scan: None,
            wifi_task: None,
            wifi_discovery: None,
            wifi_confirmation: None,
            pairing: [
                child(
                    w!("BUTTON"),
                    w!("Enviar solicitud"),
                    WS_TABSTOP,
                    PAIR,
                    (750, 305, 208, 43),
                )?,
                field(w!("STATIC"), w!(""), label, 760, 258, 190, 28)?,
            ],
            picker: [
                field(
                    w!("STATIC"),
                    w!("Elige qué mostrar en Android"),
                    label,
                    217,
                    113,
                    430,
                    31,
                )?,
                child(
                    w!("LISTBOX"),
                    w!(""),
                    WS_TABSTOP
                        | WS_VSCROLL
                        | WINDOW_STYLE(
                            (LBS_NOINTEGRALHEIGHT
                                | LBS_OWNERDRAWFIXED
                                | LBS_HASSTRINGS
                                | LBS_NOTIFY) as u32,
                        ),
                    SOURCE_LIST,
                    (217, 158, 462, 304),
                )?,
                child(
                    w!("BUTTON"),
                    w!("Actualizar lista"),
                    WS_TABSTOP,
                    REFRESH_SOURCES,
                    (217, 478, 168, 39),
                )?,
            ],
            nodes,
            pages: [
                child(w!("BUTTON"), w!("‹"), WS_TABSTOP, PREV, (467, 498, 46, 32))?,
                child(w!("BUTTON"), w!("›"), WS_TABSTOP, NEXT, (646, 498, 46, 32))?,
            ],
            graph: graph::Graph::default(),
            broker: None,
            resuming: Default::default(),
            view: child(
                w!("BUTTON"),
                w!("Ver pantalla del móvil"),
                WS_TABSTOP,
                VIEW_PHONE,
                (750, 252, 208, 43),
            )?,
            share_window: child(
                w!("BUTTON"),
                w!("Compartir ventana"),
                WS_TABSTOP,
                SHARE_WINDOW,
                (750, 252, 208, 43),
            )?,
            share_display: child(
                w!("BUTTON"),
                w!("Compartir pantalla completa"),
                WS_TABSTOP,
                SHARE_DISPLAY,
                (750, 305, 208, 43),
            )?,
            profile: child(
                w!("BUTTON"),
                w!("Fluidez: hasta 30 FPS"),
                WS_TABSTOP,
                VIDEO_PROFILE,
                (217, 355, 280, 43),
            )?,
            stats: child(
                w!("BUTTON"),
                w!("Estadísticas: no"),
                WS_TABSTOP,
                VIDEO_STATS,
                (217, 413, 280, 43),
            )?,
            resolution: child(
                w!("BUTTON"),
                w!("Resolución"),
                WS_TABSTOP,
                RESOLUTION,
                (750, 259, 208, 43),
            )?,
            touch: child(
                w!("BUTTON"),
                w!("Activar toque"),
                WS_TABSTOP,
                TOUCH,
                (750, 312, 208, 43),
            )?,
            cursor_button: child(
                w!("BUTTON"),
                w!("Mostrar cursor: sí"),
                WS_TABSTOP,
                VIDEO_CURSOR,
                (217, 471, 280, 43),
            )?,
            show_cursor: true,

            share_menu: false,
            viewing_phone: false,
            source_kind: sources::Kind::Display,
            video_rate: android_usb::VideoRate::Smooth,
            show_stats: false,

            settings: false,
            sources: None,
            baseline: None,
            display: None,
            output: None,
            display_since: None,
            next_display_check: Instant::now(),
            configure_display: false,
            requested_extend: false,
            pending: None,
            forward: None,
        })
    }
}

fn selected_source(list: HWND) -> bool {
    // This child HWND belongs to the active UI thread.
    unsafe { SendMessageW(list, LB_GETCURSEL, None, None).0 >= 0 }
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
    phone_menu: HWND,
    phone_expanded: bool,
    phone_restore: Option<(isize, RECT)>,
    phone_hidden_controls: Vec<HWND>,
    phone_lower: bool,
    state: State,
    retiring: Option<JoinHandle<()>>,
    last_paint_ms: Option<u128>,
    android: Option<AndroidDisplay>,
    usb_setup: Option<UsbSetup>,
}

impl Window {
    fn command(&mut self, command: usize) -> Result<()> {
        if command == PHONE_MENU && matches!(self.state, State::Receiving(..)) {
            if !self.phone_expanded {
                self.set_phone_compact(true);
                return Ok(());
            }
            return self.phone_options();
        }
        if command == STOP {
            if let Some(setup) = self.usb_setup.as_mut()
                && let Some(slot) = setup.graph.selected
                && (setup.graph.streams.remove(&slot).is_some()
                    || setup.graph.waiting.remove(&slot).is_some())
            {
                self.controls("Sesión detenida.");
                return Ok(());
            }
            if let Some(setup) = self.usb_setup.as_mut()
                && setup.share_menu
                && setup.pending.is_none()
                && setup.forward.is_none()
            {
                setup.share_menu = false;
                let status = setup.graph.status();
                self.controls(&status);
                return Ok(());
            }
            self.stop(if self.usb_setup.is_some() {
                "Sesión detenida."
            } else {
                "Capture stopped."
            });
            return Ok(());
        }
        if let Some(setup) = self.usb_setup.as_mut() {
            if matches!(command, RESOLUTION | TOUCH) {
                if let Some(slot) = setup.graph.selected
                    && let Some(stream) = setup.graph.streams.get_mut(&slot)
                    && stream.target.interactive()
                    && !setup.settings
                {
                    if command == RESOLUTION {
                        stream.resize(if stream.height == 720 { 540 } else { 720 })?;
                    } else if stream.output.is_some() {
                        let _ = stream.codec.control();
                        let _ = stream.codec.touches();
                        stream.touch.toggle(stream.target.gestures());
                        if stream.touch.mode == touch::Mode::LegacyTap {
                            for (other_slot, other) in &mut setup.graph.streams {
                                if *other_slot != slot && other.touch.mode == touch::Mode::LegacyTap
                                {
                                    other.touch.release();
                                    other.touch.mode = touch::Mode::Off;
                                }
                            }
                        }
                    }
                    self.update_controls();
                }
                return Ok(());
            }
            if (NODE..=NEXT).contains(&command) {
                if !setup.settings
                    && setup.pending.is_none()
                    && setup.forward.is_none()
                    && setup.wifi_task.is_none()
                    && setup.wifi_confirmation.is_none()
                {
                    setup.graph.select(command);
                    setup.share_menu = false;
                    let status = setup.graph.status();
                    self.controls(&status);
                }
                return Ok(());
            }
            if matches!(command, VIDEO_PROFILE | VIDEO_STATS | VIDEO_CURSOR) {
                if setup.settings {
                    if command == VIDEO_PROFILE {
                        setup.video_rate = setup.video_rate.next();
                    } else if command == VIDEO_STATS {
                        setup.show_stats = !setup.show_stats;
                    } else {
                        setup.show_cursor = !setup.show_cursor;
                    }
                    self.update_controls();
                }
                return Ok(());
            }
            if command == PAIR && setup.graph.wifi_mode && !setup.settings {
                if setup.wifi_task.is_some() || setup.forward.is_some() {
                    return Ok(());
                }
                if let Some(pairing) = setup.wifi_confirmation.take() {
                    setup.graph.add_wifi(pairing)?;
                    unsafe {
                        SetWindowTextW(setup.pairing[1], w!(""))?;
                    }
                    self.controls("Dispositivo vinculado. Elige qué pantalla compartir.");
                    return Ok(());
                }
                let Some(address) = setup
                    .graph
                    .selected_device()
                    .filter(|device| !device.authorized)
                    .and_then(|device| device.serial.strip_prefix("wifi:"))
                    .and_then(|address| address.parse().ok())
                else {
                    return Ok(());
                };
                let (send, receive) = mpsc::channel();
                std::thread::Builder::new()
                    .name("zenden-wifi-approval".into())
                    .spawn(move || {
                        let result = crate::lan::request(address, |code| {
                            let _ = send.send(crate::lan::WifiEvent::Compare(code));
                        });
                        let _ = send.send(crate::lan::WifiEvent::Paired(result));
                    })?;
                setup.wifi_task = Some(receive);
                self.controls("Enviando la solicitud al teléfono…");
                return Ok(());
            }
            if command == WIFI {
                if setup.sources.is_none()
                    && setup.pending.is_none()
                    && setup.forward.is_none()
                    && setup.wifi_task.is_none()
                {
                    setup.graph.toggle_transport();
                    setup.wifi_discovery = None;
                    setup.share_menu = false;
                    setup.wifi_confirmation = None;
                    setup.next_wifi_scan = None;
                    unsafe {
                        SetWindowTextW(setup.pairing[1], w!(""))?;
                    }
                    let status = setup.graph.status();
                    self.controls(&status);
                }
                return Ok(());
            }
            if matches!(command, NAV_SCREENS | NAV_SETTINGS) {
                if setup.sources.is_none()
                    && setup.pending.is_none()
                    && setup.forward.is_none()
                    && setup.wifi_task.is_none()
                {
                    setup.settings = command == NAV_SETTINGS;
                    setup.wifi_confirmation = None;
                    unsafe {
                        SetWindowTextW(setup.pairing[1], w!(""))?;
                        SetWindowTextW(
                            setup.heading[1],
                            if setup.settings {
                                w!("Ajustes")
                            } else {
                                w!("Pantallas")
                            },
                        )?;
                    }
                    let status = setup.graph.status();
                    self.controls(&status);
                }
                return Ok(());
            }
            if command == SOURCE_LIST {
                if setup.sources.is_some() && selected_source(setup.picker[1]) {
                    self.controls("Origen seleccionado. Pulsa Transmitir selección.");
                } else {
                    self.update_controls();
                }
                return Ok(());
            }
            if command == REFRESH_SOURCES {
                if setup.sources.is_some() {
                    self.refresh_sources()?;
                }
                return Ok(());
            }
            if command == START
                && let Some(sources) = setup.sources.as_ref()
            {
                let item = sources::selected(
                    self.hwnd,
                    setup.picker[1],
                    sources,
                    setup.baseline.as_deref(),
                    setup.source_kind,
                )?;
                if let Some(item) = item {
                    setup.sources = None;
                    return self.begin_capture(item, true);
                }
                self.status("Selecciona un origen disponible.");
                return Ok(());
            }
            if setup.pending.is_some()
                || setup.forward.is_some()
                || self.retiring.is_some()
                || setup.settings
                || setup.graph.current().is_some()
                || !setup.graph.selected_device().is_some_and(|d| d.ready)
            {
                return Ok(());
            }
            if command == START {
                setup.share_menu = true;
                self.update_controls();
                return Ok(());
            }
            if !matches!(command, SEND | SHARE_WINDOW | SHARE_DISPLAY | VIEW_PHONE) {
                return Ok(());
            }
            setup.viewing_phone = command == VIEW_PHONE;
            setup.source_kind = if command == SHARE_WINDOW {
                sources::Kind::Window
            } else {
                sources::Kind::Display
            };
            let video_rate = setup.video_rate;
            let viewing_phone = setup.viewing_phone;
            let Some(device) = setup.graph.selected_device() else {
                return Ok(());
            };
            let serial = device.serial.clone();
            let wifi = setup.graph.pairing(&serial);
            let slot = device.slot;
            setup.baseline = if command == SEND {
                Some(sources::monitor_names()?)
            } else {
                None
            };
            let extend = setup.baseline.is_some();
            let (sender, pending) = mpsc::channel();
            std::thread::Builder::new()
                .name("zenden-usb-setup".into())
                .spawn(move || {
                    let result = (|| -> Result<_> {
                        if extend {
                            verify_driver()?;
                        }
                        let (forward, target) = connect_phone(&serial, slot, wifi)?;
                        let target = if viewing_phone {
                            target.phone()?
                        } else {
                            target.with_rate(video_rate)
                        };
                        Ok((forward, target))
                    })();
                    let _ = sender.send(result);
                })?;
            setup.pending = Some(pending);
            self.controls(if extend {
                "Comprobando el controlador de pantalla…"
            } else if wifi.is_some() {
                "Conectando con Android por Wi-Fi…"
            } else {
                "Buscando el teléfono por USB..."
            });
            return Ok(());
        }
        self.start_selection(command == SEND)
    }

    fn refresh_sources(&mut self) -> Result<()> {
        let setup = self.usb_setup.as_mut().expect("USB workspace");
        if let Some(before) = setup.baseline.as_deref()
            && let Some((item, output)) =
                sources::known_extension(self.hwnd, before, 1, &mut setup.configure_display)?
        {
            if let Some(previous) = setup.resuming.pop_front() {
                let adapter = setup
                    .display
                    .clone()
                    .ok_or_else(|| Error::from_hresult(E_FAIL))?;
                let stream = previous.resume(item, output, adapter)?;
                setup.graph.streams.insert(stream.target.slot, stream);
                if let Some(before) = setup.baseline.as_mut() {
                    before.push(output);
                }
                setup.configure_display = true;
                setup.display_since = Some(Instant::now());
                self.update_controls();
                return Ok(());
            }
            setup.output = Some(output);
            setup.sources = None;
            setup.display_since = None;
            return self.begin_capture(item, true);
        }
        if setup.baseline.is_some() {
            return Ok(());
        }
        let items = sources::refresh(
            self.hwnd,
            setup.picker[1],
            setup.baseline.as_deref(),
            setup.source_kind,
        )?;
        let status = if setup.source_kind == sources::Kind::Window {
            "Selecciona la ventana que quieres compartir."
        } else {
            "Selecciona la pantalla completa que quieres compartir."
        };
        setup.sources = Some(items);
        self.controls(status);
        Ok(())
    }

    fn begin_capture(&mut self, item: GraphicsCaptureItem, send: bool) -> Result<()> {
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(Error::new(
                E_FAIL,
                "Windows no admite la captura en esta sesión.",
            ));
        }
        let profile = self
            .android
            .as_ref()
            .map_or(crate::preview::DEFAULT_PROFILE, |android| {
                android.target.capture_profile()
            });
        let cursor = self
            .usb_setup
            .as_ref()
            .is_none_or(|setup| setup.show_cursor);
        let (capture, codec) = if let Some(android) = self.android.as_ref() {
            start_android_stream(item, android.target, cursor)?
        } else {
            let capture = Capture::start_with_profile(item, profile, cursor, None)?;
            let codec = if send {
                Worker::start_child()?
            } else {
                Worker::start()?
            };
            if profile.interval < Duration::from_millis(20) {
                capture.set_frame_sink(codec.frame_sink())?;
            }
            (capture, codec)
        };
        if let Some(setup) = self.usb_setup.as_mut()
            && let Some(android) = self.android.take()
        {
            let target = android.target;
            let forward = setup
                .forward
                .take()
                .ok_or_else(|| Error::new(E_FAIL, "Se perdió el enlace USB."))?;
            setup.graph.streams.insert(
                target.slot,
                graph::Stream {
                    target,
                    codec,
                    capture,
                    display: setup.display.take(),
                    output: setup.output.take(),
                    _forward: forward,
                    cursor,
                    sample: None,
                    metrics: String::new(),
                    live: false,
                    height: target.video_settings().map_or(0, |s| s.height),
                    touch: touch::Input::default(),
                    last_tap: None,
                },
            );
            setup.baseline = None;
            setup.share_menu = false;
            setup.display_since = None;
            self.controls(if target.is_wifi() {
                "Conectando por Wi-Fi…"
            } else {
                "Conectando por USB…"
            });
            return Ok(());
        }
        self.state = State::Active {
            capture,
            codec,
            send,
        };
        self.controls(if self.android.is_some() {
            "Conectando con Android por USB..."
        } else if send {
            "Sending capture to the private receiver window."
        } else {
            "Capturing. Waiting for the first decoded frame..."
        });
        Ok(())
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
            && setup.graph.wifi_mode
            && !setup.settings
            && setup.wifi_task.is_none()
            && setup.wifi_confirmation.is_none()
            && setup.pending.is_none()
            && setup.forward.is_none()
            && setup.wifi_discovery.is_none()
            && setup.next_wifi_scan.is_none_or(|due| Instant::now() >= due)
        {
            setup.scan_wifi()?;
        }
        if let Some(setup) = self.usb_setup.as_mut()
            && let Some(discovery) = setup.wifi_discovery.as_ref()
        {
            match discovery.try_recv() {
                Ok(result) => {
                    setup.wifi_discovery = None;
                    if let Ok(devices) = result
                        && setup.graph.wifi_mode
                        && setup.wifi_task.is_none()
                        && setup.wifi_confirmation.is_none()
                        && setup.graph.update_wifi(devices)
                    {
                        let status = setup.graph.status();
                        self.controls(&status);
                    }
                }
                Err(TryRecvError::Disconnected) => setup.wifi_discovery = None,
                Err(TryRecvError::Empty) => (),
            }
        }
        if let Some(setup) = self.usb_setup.as_mut()
            && let Some(task) = setup.wifi_task.as_ref()
        {
            let status = match task.try_recv() {
                Ok(crate::lan::WifiEvent::Compare(code)) => {
                    unsafe {
                        SetWindowTextW(setup.pairing[1], &HSTRING::from(code))?;
                    }
                    "Compara el código con Android y acepta allí.".into()
                }
                Ok(crate::lan::WifiEvent::Paired(result)) => {
                    setup.wifi_task = None;
                    match result {
                        Ok(pairing) => {
                            setup.wifi_confirmation = Some(pairing);
                            "Confirma en el PC solo si viste el mismo código en Android.".into()
                        }
                        Err(error) => {
                            unsafe {
                                SetWindowTextW(setup.pairing[1], w!(""))?;
                            }
                            error.to_string()
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    setup.wifi_task = None;
                    unsafe {
                        SetWindowTextW(setup.pairing[1], w!(""))?;
                    }
                    "La búsqueda o solicitud se interrumpió.".into()
                }
                Err(TryRecvError::Empty) => String::new(),
            };
            if !status.is_empty() {
                self.controls(&status);
            }
        }

        if let Some(setup) = self.usb_setup.as_mut()
            && let Some(pending) = setup.pending.as_ref()
        {
            match pending.try_recv() {
                Ok(result) => {
                    setup.pending = None;
                    let (forward, target) = result?;
                    setup.forward = Some(forward);
                    if setup.viewing_phone {
                        self.state = State::Receiving(Worker::start_phone(target)?);
                        self.controls("Esperando el vídeo del teléfono…");
                        return Ok(());
                    }
                    self.android = Some(AndroidDisplay {
                        target,
                        device: None,
                        pending_since: None,
                        extended: false,
                    });
                    if setup.baseline.is_some() {
                        if let Some(adapter) = setup.graph.adapter() {
                            let mut excluded = adapter.baseline.clone();
                            // Waiting monitors stay reserved for their own phones.
                            let outputs = setup.graph.outputs();
                            if outputs.len() < usize::from(adapter.capacity) {
                                excluded.extend(outputs);
                                setup.baseline = Some(excluded);
                                setup.display = Some(adapter);
                                setup.display_since = Some(Instant::now());
                                setup.next_display_check = Instant::now();
                                setup.configure_display = true;
                                setup.requested_extend = false;
                                self.controls("Asignando pantalla virtual…");
                                return Ok(());
                            }
                            // The user chose Ampliar y extender. Keep sockets, release only
                            // virtual captures and start a larger pool on the same helper.
                            setup.baseline = Some(excluded);
                            setup.resuming = setup.graph.pause_extensions()?;
                        }
                        let capacity = u8::try_from(
                            setup
                                .graph
                                .devices
                                .iter()
                                .filter(|d| d.authorized)
                                .count()
                                .max(1 + setup.resuming.len()),
                        )
                        .map_err(|_| Error::new(E_FAIL, "Demasiadas pantallas virtuales."))?;
                        if setup.broker.is_none() {
                            setup.broker =
                                Some(std::rc::Rc::new(DisplayBroker::launch(self.hwnd)?));
                        }
                        let broker = setup
                            .broker
                            .as_ref()
                            .ok_or_else(|| Error::from_hresult(E_FAIL))?;
                        let display = broker.start(capacity)?;
                        setup.display = Some(std::rc::Rc::new(graph::Adapter {
                            process: display,
                            baseline: setup.baseline.clone().unwrap_or_default(),
                            capacity,
                        }));
                        setup.display_since = Some(Instant::now());
                        setup.next_display_check = Instant::now() + Duration::from_millis(600);
                        setup.configure_display = true;
                        setup.requested_extend = false;
                        self.controls("Windows está preparando la pantalla extendida…");
                    } else {
                        self.refresh_sources()?;
                        if let Some(setup) = self.usb_setup.as_ref() {
                            let _ = unsafe { SetFocus(Some(setup.picker[1])) };
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    return Err(Error::new(E_FAIL, "Se interrumpió la conexión USB."));
                }
            }
        }
        if let Some(setup) = self.usb_setup.as_mut() {
            let scan = setup.forward.is_none() && setup.pending.is_none();
            let selected = setup.graph.selected;
            let status = setup.graph.poll(scan);
            let status = match setup.graph.reconnect(self.hwnd, setup.video_rate)? {
                Some(recovered) => Some(recovered),
                None => status,
            };
            if selected != setup.graph.selected {
                setup.share_menu = false;
            }
            if let Some(status) = status {
                if scan {
                    self.controls(&status);
                } else {
                    self.update_controls();
                }
            } else if setup.show_stats
                && let Some(stream) = setup.graph.current()
                && !stream.metrics.is_empty()
                && window_text(self.metrics) != stream.metrics
            {
                let metrics = stream.metrics.clone();
                self.set_metrics(&metrics);
            }
        }
        if let Some(setup) = self.usb_setup.as_mut()
            && let Some(display) = setup.display.as_ref()
        {
            let ready = display.process.ready()?;
            if let Some(since) = setup.display_since {
                if ready && Instant::now() >= setup.next_display_check {
                    setup.next_display_check = Instant::now() + Duration::from_millis(300);
                    // Do not grab the first output while the rest are still cloned.
                    if !setup.requested_extend
                        && display.baseline.len() == 1
                        && sources::monitor_names()?.len()
                            < display.baseline.len() + usize::from(display.capacity)
                    {
                        if since.elapsed() < Duration::from_secs(2) {
                            return Ok(());
                        }
                        setup.requested_extend = true;
                        if sources::request_extension().is_err() {
                            self.status("Selecciona Extender en Windows con Win + P.");
                        }
                        return Ok(());
                    }
                    if since.elapsed() >= Duration::from_secs(12) {
                        return Err(Error::new(
                            E_FAIL,
                            "No hay otra salida virtual activa. Revisa Extender en Windows.",
                        ));
                    }
                    self.refresh_sources()?;
                } else if since.elapsed() >= Duration::from_secs(30) {
                    return Err(Error::new(
                        E_FAIL,
                        "Windows no activó la pantalla extendida.",
                    ));
                }
            }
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
            State::Receiving(codec) => {
                if let (Some(frame), _) = codec.take()? {
                    if window_text(self.status) != "Viendo la pantalla del teléfono" {
                        self.controls("Viendo la pantalla del teléfono");
                    }
                    let size = (frame.0.width, frame.0.height);
                    if PREVIEW.with(|preview| {
                        preview
                            .borrow()
                            .as_ref()
                            .is_none_or(|(image, _)| (image.width, image.height) != size)
                    }) {
                        let transport = if self
                            .usb_setup
                            .as_ref()
                            .and_then(|setup| setup.forward.as_ref())
                            .is_some_and(crate::lan::Link::is_wifi)
                        {
                            "Wi-Fi"
                        } else {
                            "USB"
                        };
                        self.set_metrics(&format!("{transport} · {} × {}", size.0, size.1));
                    }
                    self.show_preview(Some(frame));
                }
            }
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
                    self.begin_capture(item, *send)?;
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
                        if self.usb_setup.is_none()
                            && let Some(sample) = sample
                        {
                            let seconds = sample.elapsed_ticks as f64 / 10_000_000.0;
                            let fps = if seconds > 0.0 {
                                (sample.sequence - 1) as f64 / seconds
                            } else {
                                0.0
                            };
                            self.status(&format!(
                            "{} · {} × {} px\r\n{} frames · {:.1} average FPS · {} metadata samples replaced\r\nLatest sample age: {} ms",
                            if self.android.is_some() { "Transmitiendo por USB" } else if *send { "Sending to local receiver" } else { "Capturing" },
                            sample.size.Width, sample.size.Height, sample.sequence, fps, replacements, sample.arrived.elapsed().as_millis(),
                            ));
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
                    self.set_metrics(&format!("{transport} · {replaced} queue replacements"));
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
        if self.phone_expanded {
            self.set_phone_compact(false);
        }
        self.phone_lower = false;
        self.show_preview(None);
        self.last_paint_ms = None;
        self.set_metrics("");
        if let Some(worker) = release(std::mem::replace(&mut self.state, State::Idle)) {
            self.retiring = Some(worker);
        }
        if self.usb_setup.is_none()
            && let Some(android) = self.android.as_mut()
        {
            android.device = None;
            android.pending_since = None;
            // The button belongs to this UI thread.
            let _ = unsafe { SetWindowTextW(self.send, w!("Add Android display")) };
        }
        if let Some(setup) = self.usb_setup.as_mut() {
            if setup.viewing_phone
                && setup
                    .forward
                    .as_ref()
                    .is_some_and(crate::lan::Link::is_wifi)
                && let Some(slot) = setup.graph.selected
            {
                setup.graph.forget_wifi(slot);
            }
            setup.pending = None;
            setup.forward = None;
            setup.next_wifi_scan = None;
            setup.sources = None;
            setup.share_menu = false;
            setup.viewing_phone = false;

            setup.baseline = None;
            setup.display_since = None;
            setup.display = None;
            setup.output = None;
            setup.resuming.clear();
            self.android = None;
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

    fn phone_options(&mut self) -> Result<()> {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::ClientToScreen;
        let State::Receiving(codec) = &self.state else {
            return Ok(());
        };
        let mut anchor = POINT::default();
        // The menu and both windows belong to this UI thread.
        let choice = unsafe {
            let menu = CreatePopupMenu()?;
            let result = (|| -> Result<i32> {
                AppendMenuW(menu, MF_STRING, 1, w!("Mostrar barras laterales"))?;
                if codec.phone_quality(None) {
                    AppendMenuW(
                        menu,
                        MF_STRING,
                        2,
                        if self.phone_lower {
                            w!("Resolución: alta")
                        } else {
                            w!("Resolución: ligera")
                        },
                    )?;
                }
                AppendMenuW(menu, MF_STRING, 3, w!("Terminar transmisión"))?;
                let _ = ClientToScreen(self.phone_menu, &mut anchor);
                Ok(TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_BOTTOMALIGN,
                    anchor.x,
                    anchor.y,
                    None,
                    self.hwnd,
                    None,
                )
                .0)
            })();
            let _ = DestroyMenu(menu);
            result?
        };
        match choice {
            1 => {
                self.set_phone_compact(false);
            }
            2 => {
                let lower = !self.phone_lower;
                if codec.phone_quality(Some(lower)) {
                    self.phone_lower = lower;
                }
            }
            3 => self.stop("Transmisión terminada."),
            _ => (),
        }
        Ok(())
    }

    fn set_phone_compact(&mut self, compact: bool) {
        // Preserve the workspace frame and its exact desktop rectangle.
        unsafe {
            let (style, area) = if compact {
                let mut area = RECT::default();
                if GetWindowRect(self.hwnd, &mut area).is_err() {
                    return;
                }
                let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE);
                self.phone_restore = Some((style, area));
                let (w, h) = PREVIEW.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .map_or((1280, 720), |(i, _)| (i.width as i32, i.height as i32))
                });
                let (dx, dy, width, height) =
                    fit_preview(area.right - area.left, area.bottom - area.top, w, h);
                area.left += dx;
                area.top += dy;
                area.right = area.left + width;
                area.bottom = area.top + height;
                (
                    (style & !(WS_CAPTION.0 as isize)) | WS_THICKFRAME.0 as isize,
                    area,
                )
            } else if let Some(frame) = self.phone_restore.take() {
                frame
            } else {
                return;
            };
            self.phone_expanded = compact;
            COMPACT_PHONE.set(compact);
            if compact {
                let mut sibling = GetWindow(self.hwnd, GW_CHILD);
                while let Ok(child) = sibling {
                    sibling = GetWindow(child, GW_HWNDNEXT);
                    if child != self.preview
                        && child != self.phone_menu
                        && GetWindowLongPtrW(child, GWL_STYLE) & WS_VISIBLE.0 as isize != 0
                    {
                        self.phone_hidden_controls.push(child);
                        let _ = ShowWindow(child, SW_HIDE);
                    }
                }
            } else {
                for child in self.phone_hidden_controls.drain(..) {
                    let _ = ShowWindow(child, SW_SHOWNOACTIVATE);
                }
            }
            SetWindowLongPtrW(self.hwnd, GWL_STYLE, style);
            let _ = SetWindowPos(
                self.hwnd,
                None,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
            use windows::Win32::Graphics::Gdi::{CreateEllipticRgn, DeleteObject, SetWindowRgn};
            let region = compact.then(|| CreateEllipticRgn(0, 0, 62, 58));
            if SetWindowRgn(self.phone_menu, region, true) == 0
                && let Some(region) = region
            {
                let _ = DeleteObject(region.into());
            }
            let _ = SetWindowTextW(
                self.phone_menu,
                if compact {
                    w!("⋯")
                } else {
                    w!("Solo vídeo")
                },
            );
        }
        self.layout_phone_preview();
    }

    fn layout_phone_preview(&self) {
        if self.phone_expanded {
            layout_compact(self.hwnd);
            return;
        }
        unsafe {
            let _ = SetWindowPos(
                self.preview,
                Some(HWND_TOP),
                184,
                86,
                528,
                456,
                SWP_NOACTIVATE,
            );
            let _ = SetWindowPos(
                self.phone_menu,
                Some(HWND_TOP),
                750,
                358,
                208,
                43,
                SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(self.preview), None, false);
        }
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
        if self.phone_expanded {
            return;
        }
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
            let current = setup.graph.current();
            let connected = setup.forward.is_some() || current.is_some();
            let choosing = setup.sources.is_some();
            let panel = setup.graph.selected.is_some() && !setup.settings;
            let ready = setup.graph.selected_device().is_some_and(|d| d.ready);
            let panel_idle = panel && !connected && !connecting;
            let offer_actions = panel_idle && ready;
            let sharing = offer_actions && setup.share_menu;
            let viewing = matches!(self.state, State::Receiving(..));
            let streaming = current.is_some() || viewing;
            usb_theme::set_state(self.hwnd, ready || connected, setup);
            let quality = if viewing {
                "Android → PC"
            } else if let Some(target) = current
                .map(|s| s.target)
                .or_else(|| self.android.as_ref().map(|a| a.target))
            {
                if let Some(settings) = target.video_settings() {
                    match (current.map_or(settings.height, |s| s.height), settings.fps) {
                        (540, 30) => "540p · hasta 30 FPS",
                        (540, 15) => "540p · hasta 15 FPS",
                        (540, 60) => "540p · hasta 60 FPS",
                        (_, 60) => "720p · hasta 60 FPS",
                        (_, 30) => "720p · hasta 30 FPS",
                        _ => "720p · hasta 15 FPS",
                    }
                } else {
                    "USB · 448 × 256"
                }
            } else {
                ""
            };
            self.set_metrics(quality);
            unsafe {
                let waiting = setup.wifi_task.is_some() || setup.wifi_confirmation.is_some();
                let can_pair = panel_idle
                    && setup.graph.wifi_mode
                    && setup
                        .graph
                        .selected_device()
                        .is_some_and(|device| !device.authorized);
                let _ = SetWindowTextW(
                    setup.transport,
                    if setup.graph.wifi_mode {
                        w!("Wi-Fi")
                    } else {
                        w!("USB")
                    },
                );
                let _ = EnableWindow(
                    setup.transport,
                    !connecting
                        && setup.forward.is_none()
                        && setup.wifi_task.is_none()
                        && !choosing,
                );
                let _ = ShowWindow(
                    setup.transport,
                    if !setup.settings { SW_SHOW } else { SW_HIDE },
                );
                let _ = InvalidateRect(Some(setup.transport), None, false);
                let _ = SetWindowTextW(
                    setup.pairing[0],
                    if setup.wifi_confirmation.is_some() {
                        w!("Confirmar coincidencia")
                    } else {
                        w!("Enviar solicitud")
                    },
                );
                let _ = EnableWindow(setup.pairing[0], setup.wifi_task.is_none());
                let _ = ShowWindow(setup.pairing[0], if can_pair { SW_SHOW } else { SW_HIDE });
                let _ = ShowWindow(
                    setup.pairing[1],
                    if can_pair && waiting {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                );
                for control in setup.controls.into_iter().chain([
                    setup.profile,
                    setup.stats,
                    setup.cursor_button,
                ]) {
                    let _ = ShowWindow(control, if setup.settings { SW_SHOW } else { SW_HIDE });
                }
                let interactive = panel && current.is_some_and(|s| s.target.interactive());
                if let Some(stream) = current {
                    let _ = SetWindowTextW(
                        setup.resolution,
                        if stream.height == 720 {
                            w!("Cambiar a 540p")
                        } else {
                            w!("Cambiar a 720p")
                        },
                    );
                    let _ = SetWindowTextW(
                        setup.touch,
                        match stream.touch.mode {
                            touch::Mode::Off if stream.target.gestures() => {
                                w!("Activar gestos táctiles")
                            }
                            touch::Mode::Off => w!("Activar toque básico"),
                            touch::Mode::LegacyTap => w!("Toque básico · activo"),
                            touch::Mode::Independent => w!("Gestos táctiles · activos"),
                        },
                    );
                }
                for (control, visible) in [
                    (setup.resolution, interactive),
                    (
                        setup.touch,
                        interactive && current.is_some_and(|s| s.output.is_some()),
                    ),
                    (setup.view, offer_actions && !sharing),
                    (setup.share_window, sharing),
                    (setup.share_display, sharing),
                    (self.preview, viewing),
                    (self.phone_menu, viewing),
                ] {
                    let _ = ShowWindow(control, if visible { SW_SHOW } else { SW_HIDE });
                }
                if viewing {
                    self.layout_phone_preview();
                }
                let show_map = !setup.settings && !choosing && !viewing;
                let unlocked = !connecting && setup.forward.is_none() && !waiting;
                let devices = setup.graph.visible();
                for (i, button) in setup.nodes.iter().copied().enumerate() {
                    if let Some(device) = devices.get(i) {
                        let _ = SetWindowTextW(
                            button,
                            &HSTRING::from(format!("{} · {}", device.slot, device.model)),
                        );
                        let _ = SetWindowPos(
                            button,
                            None,
                            466,
                            usb_theme::row_y(i, devices.len()),
                            226,
                            68,
                            SWP_NOACTIVATE | SWP_NOZORDER,
                        );
                    }
                    let _ = ShowWindow(
                        button,
                        if show_map && i < devices.len() {
                            SW_SHOW
                        } else {
                            SW_HIDE
                        },
                    );
                    let _ = EnableWindow(button, unlocked);
                    let _ = InvalidateRect(Some(button), None, false);
                }
                for (i, button) in setup.pages.into_iter().enumerate() {
                    let _ = ShowWindow(
                        button,
                        if show_map && setup.graph.pages() > 1 {
                            SW_SHOW
                        } else {
                            SW_HIDE
                        },
                    );
                    let _ = EnableWindow(
                        button,
                        unlocked
                            && if i == 0 {
                                setup.graph.page > 0
                            } else {
                                setup.graph.page + 1 < setup.graph.pages()
                            },
                    );
                }
                for action in [setup.view, setup.share_window, setup.share_display] {
                    let _ = EnableWindow(action, ready && self.retiring.is_none());
                }
                let title = if panel {
                    format!("Android {}", setup.graph.selected.unwrap_or_default())
                } else {
                    "Dispositivos".into()
                };
                let _ = SetWindowTextW(setup.heading[2], &HSTRING::from(title));
                let _ = SetWindowTextW(
                    setup.profile,
                    match setup.video_rate {
                        android_usb::VideoRate::Fast => w!("720p · hasta 60 FPS"),
                        android_usb::VideoRate::FastLight => w!("540p · hasta 60 FPS"),
                        android_usb::VideoRate::Smooth => w!("Fluidez: hasta 30 FPS"),
                        android_usb::VideoRate::Stable => w!("Estabilidad: hasta 15 FPS"),
                    },
                );
                let _ = SetWindowTextW(
                    setup.cursor_button,
                    if setup.show_cursor {
                        w!("Mostrar cursor: sí")
                    } else {
                        w!("Mostrar cursor: no")
                    },
                );
                let _ = SetWindowTextW(
                    setup.stats,
                    if setup.show_stats {
                        w!("Estadísticas: sí")
                    } else {
                        w!("Estadísticas: no")
                    },
                );
                for control in setup.picker {
                    let _ = ShowWindow(control, if choosing { SW_SHOW } else { SW_HIDE });
                }
                for control in setup.nav {
                    let _ = EnableWindow(control, !connecting && setup.forward.is_none());
                    let _ = InvalidateRect(Some(control), None, false);
                }
                let _ = SetWindowTextW(
                    self.send,
                    if setup.graph.full() {
                        w!("Ampliar y extender")
                    } else {
                        w!("Extender escritorio")
                    },
                );
                let _ = ShowWindow(self.send, if offer_actions { SW_SHOW } else { SW_HIDE });
                let _ = ShowWindow(
                    self.start,
                    if (offer_actions && !sharing) || choosing {
                        SW_SHOW
                    } else {
                        SW_HIDE
                    },
                );
                let _ = SetWindowTextW(
                    self.start,
                    if choosing {
                        w!("Transmitir selección")
                    } else {
                        w!("Compartir pantalla")
                    },
                );
                let _ = EnableWindow(
                    self.start,
                    if choosing {
                        selected_source(setup.picker[1])
                    } else {
                        offer_actions && ready && self.retiring.is_none()
                    },
                );
                let _ = EnableWindow(self.send, offer_actions && ready && self.retiring.is_none());
                let _ = SetWindowTextW(
                    self.stop,
                    if streaming {
                        w!("Detener")
                    } else {
                        w!("Cancelar")
                    },
                );
                let _ = ShowWindow(
                    self.stop,
                    if connected || connecting || sharing {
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
        State::Receiving(codec) => codec.stop(),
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
    AndroidSetup,
    AndroidUsb(android_usb::Target),
    SyntheticReceiver(u16),
    PrivateReceiver,
}

pub(crate) fn run(mode: Mode) -> Result<()> {
    let _apartment = Apartment::initialize()?;
    let receiver = match mode {
        Mode::Capture | Mode::AndroidUsb(_) | Mode::AndroidSetup => None,
        Mode::SyntheticReceiver(port) => Some(Receiver::start(port).map_err(Error::from)?),
        Mode::PrivateReceiver => Some(Receiver::from_pipe().map_err(Error::from)?),
    };
    let mut window = create_window(matches!(mode, Mode::AndroidSetup))?;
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
    } else if let Mode::AndroidSetup = mode {
        let mut setup = UsbSetup::create(window.hwnd)?;
        let approval = match DisplayBroker::launch(window.hwnd) {
            Ok(broker) => {
                setup.broker = Some(std::rc::Rc::new(broker));
                "Buscando dispositivos USB…"
            }
            Err(e) if e.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => {
                "Puedes compartir sin extender. Autoriza al extender."
            }
            Err(_) => "Se solicitará permiso al extender.",
        };
        usb_theme::install(
            [(window.start, 305), (window.send, 358), (window.stop, 411)],
            &setup,
            window.status,
            window.metrics,
            window.phone_menu,
        );
        usb_theme::style_caption(window.hwnd);
        setup.graph.check_driver();
        window.usb_setup = Some(setup);
        unsafe {
            let _ = ShowWindow(window.preview, SW_HIDE);
            SetWindowPos(
                window.preview,
                None,
                184,
                86,
                528,
                456,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )?;
            SetWindowTextW(window.hwnd, w!("Zenden · USB y Wi-Fi"))?;
            SetWindowTextW(window.start, w!("Compartir pantalla"))?;
            SetWindowTextW(window.stop, w!("Detener"))?;
            SetWindowTextW(window.send, w!("Extender escritorio"))?;
        }
        window.controls(approval);
    } else {
        window.controls("Ready. Choose a window or display to begin.");
    }
    // The message buffer is initialized, and the HWND is owned by this thread.
    unsafe {
        if SetTimer(
            Some(window.hwnd),
            TIMER,
            if window.usb_setup.is_some() { 10 } else { 33 },
            None,
        ) == 0
        {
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
            if matches!(window.state, State::Receiving(..))
                && window.phone_expanded
                && message.message == WM_KEYDOWN
                && message.wParam.0 == 27
            {
                window.set_phone_compact(false);
                continue;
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
                    DISPLAY_CHANGED
                        if window.usb_setup.as_ref().is_some_and(|setup| {
                            setup.baseline.is_some() && setup.sources.is_some()
                        }) =>
                    {
                        window.refresh_sources()
                    }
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
            Some(HMENU(PHONE_PREVIEW as isize as *mut _)),
            Some(instance),
            None,
        )?;
        let phone_menu = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("BUTTON"),
            w!("Solo vídeo"),
            WS_CHILD | WS_TABSTOP,
            0,
            0,
            62,
            29,
            Some(hwnd),
            Some(HMENU(PHONE_MENU as *mut _)),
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
            Some(HMENU(METRICS as *mut _)),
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
            phone_menu,
            phone_expanded: false,
            phone_restore: None,
            phone_hidden_controls: Vec::new(),
            phone_lower: false,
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
        if message == WM_LBUTTONDOWN
            && COMPACT_PHONE.get()
            && let Ok(parent) = GetParent(hwnd)
        {
            let mut point = windows::Win32::Foundation::POINT::default();
            if GetCursorPos(&mut point).is_ok() {
                let location =
                    LPARAM(((point.x as u16 as u32) | ((point.y as u16 as u32) << 16)) as isize);
                let hit = SendMessageW(parent, WM_NCHITTEST, None, Some(location));
                let _ = PostMessageW(
                    Some(parent),
                    WM_NCLBUTTONDOWN,
                    WPARAM(hit.0 as usize),
                    location,
                );
            }
            return LRESULT(0);
        }
        if message != WM_PAINT {
            return DefWindowProcW(hwnd, message, wparam, lparam);
        }
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut paint);
        let mut client = RECT::default();
        if GetClientRect(hwnd, &mut client).is_ok() {
            let background = HBRUSH(GetStockObject(BLACK_BRUSH).0);
            PREVIEW.with(|current| {
                let mut current = current.borrow_mut();
                let Some((image, captured)) = current.as_mut() else {
                    FillRect(dc, &client, background);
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
                let (x, y, draw_width, draw_height) =
                    fit_preview(client.right, client.bottom, width, height);
                for bar in [
                    RECT {
                        bottom: y,
                        ..client
                    },
                    RECT {
                        top: y + draw_height,
                        ..client
                    },
                    RECT {
                        top: y,
                        right: x,
                        bottom: y + draw_height,
                        ..client
                    },
                    RECT {
                        top: y,
                        left: x + draw_width,
                        bottom: y + draw_height,
                        ..client
                    },
                ] {
                    FillRect(dc, &bar, background);
                }
                if (draw_width, draw_height) != (width, height) {
                    SetStretchBltMode(dc, HALFTONE);
                    let _ = SetBrushOrgEx(dc, 0, 0, None);
                }
                let rows = StretchDIBits(
                    dc,
                    x,
                    y,
                    draw_width,
                    draw_height,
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

fn fit_preview(
    width: i32,
    height: i32,
    video_width: i32,
    video_height: i32,
) -> (i32, i32, i32, i32) {
    let scale = (f64::from(width) / f64::from(video_width))
        .min(f64::from(height) / f64::from(video_height));
    let draw_width = (f64::from(video_width) * scale) as i32;
    let draw_height = (f64::from(video_height) * scale) as i32;
    (
        (width - draw_width) / 2,
        (height - draw_height) / 2,
        draw_width,
        draw_height,
    )
}

fn phone_dimensions() -> (i32, i32) {
    PREVIEW.with(|slot| {
        slot.borrow().as_ref().map_or((1280, 720), |(image, _)| {
            (image.width as i32, image.height as i32)
        })
    })
}

fn layout_compact(hwnd: HWND) {
    let mut client = RECT::default();
    // The video and its menu are children of this window on the same UI thread.
    unsafe {
        if GetClientRect(hwnd, &mut client).is_err() || client.right <= 0 || client.bottom <= 0 {
            return;
        }
        if let Ok(preview) = GetDlgItem(Some(hwnd), PHONE_PREVIEW) {
            let _ = SetWindowPos(
                preview,
                Some(HWND_TOP),
                0,
                0,
                client.right,
                client.bottom,
                SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(preview), None, false);
        }
        if let Ok(menu) = GetDlgItem(Some(hwnd), PHONE_MENU as i32) {
            let _ = SetWindowPos(
                menu,
                Some(HWND_TOP),
                (client.right - 62) / 2,
                client.bottom - 34,
                62,
                29,
                SWP_NOACTIVATE,
            );
        }
    }
}

fn size_compact(rect: &mut RECT, edge: u32, width: i32, height: i32) {
    let (w, h) = if matches!(edge, WMSZ_TOP | WMSZ_BOTTOM) {
        let h = (rect.bottom - rect.top).max(120);
        (
            (i64::from(h) * i64::from(width) / i64::from(height)) as i32,
            h,
        )
    } else {
        let w = (rect.right - rect.left).max(160);
        (
            w,
            (i64::from(w) * i64::from(height) / i64::from(width)) as i32,
        )
    };
    if matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
        rect.left = rect.right - w;
    } else {
        rect.right = rect.left + w;
    }
    if matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
        rect.top = rect.bottom - h;
    } else {
        rect.bottom = rect.top + h;
    }
}

#[test]
fn phone_preview_centers_portrait_and_landscape_without_cropping() {
    assert_eq!(fit_preview(1920, 1080, 576, 1280), (717, 0, 486, 1080));
    assert_eq!(fit_preview(528, 456, 1280, 720), (0, 79, 528, 297));
    let mut landscape = RECT {
        right: 1600,
        bottom: 720,
        ..Default::default()
    };
    size_compact(&mut landscape, WMSZ_RIGHT, 1280, 720);
    assert_eq!((landscape.right, landscape.bottom), (1600, 900));
    let mut portrait = RECT {
        left: 10,
        top: 20,
        right: 442,
        bottom: 980,
    };
    size_compact(&mut portrait, WMSZ_TOP, 540, 1200);
    assert_eq!(
        (
            portrait.right - portrait.left,
            portrait.bottom - portrait.top
        ),
        (432, 960)
    );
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
            WM_NCCALCSIZE if COMPACT_PHONE.get() => LRESULT(0),
            WM_NCHITTEST if COMPACT_PHONE.get() => {
                let mut r = RECT::default();
                let _ = GetWindowRect(hwnd, &mut r);
                let x = lparam.0 as i16 as i32;
                let y = (lparam.0 >> 16) as i16 as i32;
                let horizontal = if x < r.left + 8 {
                    -1
                } else if x >= r.right - 8 {
                    1
                } else {
                    0
                };
                let vertical = if y < r.top + 8 {
                    -1
                } else if y >= r.bottom - 8 {
                    1
                } else {
                    0
                };
                LRESULT(match (horizontal, vertical) {
                    (-1, -1) => HTTOPLEFT,
                    (1, -1) => HTTOPRIGHT,
                    (-1, 1) => HTBOTTOMLEFT,
                    (1, 1) => HTBOTTOMRIGHT,
                    (-1, _) => HTLEFT,
                    (1, _) => HTRIGHT,
                    (_, -1) => HTTOP,
                    (_, 1) => HTBOTTOM,
                    _ => HTCAPTION,
                } as isize)
            }
            WM_SIZE if COMPACT_PHONE.get() => {
                layout_compact(hwnd);
                LRESULT(0)
            }
            WM_SIZING if COMPACT_PHONE.get() && lparam.0 != 0 => {
                let (width, height) = phone_dimensions();
                // WM_SIZING provides a writable RECT valid for this message.
                size_compact(
                    &mut *(lparam.0 as *mut RECT),
                    wparam.0 as u32,
                    width,
                    height,
                );
                LRESULT(1)
            }
            WM_COMMAND
                if wparam.0 & 0xffff == SOURCE_LIST && wparam.0 >> 16 == LBN_SELCHANGE as usize =>
            {
                let _ = PostMessageW(Some(hwnd), COMMAND, WPARAM(SOURCE_LIST), LPARAM(0));
                LRESULT(0)
            }
            WM_COMMAND
                if wparam.0 >> 16 == 0
                    && matches!(
                        wparam.0,
                        START
                            | SEND
                            | STOP
                            | NAV_SCREENS
                            | NAV_SETTINGS
                            | WIFI
                            | PAIR
                            | REFRESH_SOURCES
                            | NODE
                            ..=NEXT
                                | VIEW_PHONE
                                | SHARE_WINDOW
                                | SHARE_DISPLAY
                                | VIDEO_PROFILE
                                | VIDEO_STATS
                                | VIDEO_CURSOR
                                | RESOLUTION
                                | TOUCH
                                | PHONE_MENU
                    ) =>
            {
                // Queue the action so opening the picker cannot reenter application state.
                let _ = PostMessageW(Some(hwnd), COMMAND, wparam, LPARAM(0));
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                // The system can send display notifications directly to the window proc.
                // Defer list updates until the Rust UI state is available in the message loop.
                let _ = PostMessageW(Some(hwnd), DISPLAY_CHANGED, WPARAM(0), LPARAM(0));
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

/// The GPU whose H.264 hardware encoder should receive captured textures.
/// Media Foundation needs a multithreaded apartment, so the lookup runs on its own thread.
fn encoder_adapter() -> Option<windows::Win32::Graphics::Dxgi::IDXGIAdapter1> {
    std::thread::spawn(|| {
        let _runtime = crate::codec::Runtime::start().ok()?;
        crate::gpu_video::preferred_adapter(crate::gpu_video::VideoCodec::H264)
            .ok()
            .flatten()
    })
    .join()
    .ok()
    .flatten()
}

/// Opens the transport to a phone and authenticates its pairing. Blocks; run off the UI thread.
fn connect_phone(
    serial: &str,
    slot: u32,
    wifi: Option<crate::lan::Pairing>,
) -> Result<(crate::lan::Link, android_usb::Target)> {
    let forward = if wifi.is_some() {
        crate::lan::Link::Wifi
    } else {
        let phone = android_adb::Phone::find(serial.trim())?;
        if !phone.receiver_ready() {
            return Err(Error::new(E_FAIL, "Abre Zenden en Android."));
        }
        crate::lan::Link::Usb(android_adb::Forward::open(phone)?)
    };
    let target = forward.target(slot, wifi)?;
    Ok((forward, target))
}

/// Starts capture of `item` and the worker that streams it to `target`.
/// Interactive USB sessions encode on the GPU when it has a hardware encoder.
fn start_android_stream(
    item: GraphicsCaptureItem,
    target: android_usb::Target,
    cursor: bool,
) -> Result<(Capture, Worker)> {
    let profile = target.capture_profile();
    let device = (!target.is_wifi() && target.interactive() && target.video_settings().is_some())
        .then(encoder_adapter)
        .flatten()
        .and_then(|adapter| crate::capture::gpu_device(&adapter).ok());
    let capture = Capture::start_with_profile(item, profile, cursor, device.clone())?;
    let codec = Worker::start_android(target, device.clone())?;
    if profile.interval < Duration::from_millis(20) {
        capture.set_frame_sink(codec.frame_sink())?;
    }
    if device.is_some() {
        capture.set_texture_sink(codec.texture_sink())?;
    }
    Ok((capture, codec))
}
