use crate::capture::{Capture, CaptureUpdate};
use crate::preview::{HEIGHT, Image, WIDTH};
use std::cell::RefCell;
use windows::Graphics::Capture::{
    GraphicsCaptureItem, GraphicsCapturePicker, GraphicsCaptureSession,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, S_OK, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLACK_BRUSH, BeginPaint, COLOR_WINDOW, DIB_RGB_COLORS,
    EndPaint, FillRect, GetStockObject, HBRUSH, InvalidateRect, PAINTSTRUCT, SRCCOPY,
    StretchDIBits,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::IInitializeWithWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HRESULT, HSTRING, Interface, PCWSTR, Result, w};
use windows_future::{AsyncStatus, IAsyncOperation};

const START: usize = 101;
const STOP: usize = 102;
const COMMAND: u32 = WM_APP + 1;
const TIMER: usize = 1;

thread_local! {
    // There is one preview control on the UI thread. Only owned, reduced images reach it.
    static PREVIEW: RefCell<Option<Image>> = const { RefCell::new(None) };
}

enum State {
    Idle,
    Selecting(IAsyncOperation<GraphicsCaptureItem>),
    Active(Capture),
}

struct Window {
    hwnd: HWND,
    start: HWND,
    stop: HWND,
    status: HWND,
    preview: HWND,
    state: State,
}

impl Window {
    fn start_selection(&mut self) -> Result<()> {
        if !matches!(self.state, State::Idle) {
            return Ok(());
        }
        if !GraphicsCaptureSession::IsSupported()? {
            self.controls("Screen capture is unavailable on this system.");
            return Ok(());
        }
        let picker = GraphicsCapturePicker::new()?;
        let initializer = picker.cast::<IInitializeWithWindow>()?;
        // The top-level HWND belongs to this STA and stays alive while the picker runs.
        unsafe { initializer.Initialize(self.hwnd)? };
        self.state = State::Selecting(picker.PickSingleItemAsync()?);
        self.controls("Choose a window or display in the Windows picker.");
        Ok(())
    }

    fn tick(&mut self) -> Result<()> {
        match &self.state {
            State::Idle => {}
            State::Selecting(operation) => match operation.Status()? {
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
                    self.state = State::Active(Capture::start(item)?);
                    self.controls("Capturing. Waiting for the first frame...");
                }
            },
            State::Active(capture) => match capture.update()? {
                CaptureUpdate::Busy => {}
                CaptureUpdate::SourceClosed => self.stop("The selected source closed."),
                CaptureUpdate::Active {
                    sample,
                    replacements,
                    preview,
                    clear_preview,
                } => {
                    if preview.is_some() || clear_preview {
                        self.show_preview(preview);
                    }
                    let Some(sample) = sample else { return Ok(()) };
                    let seconds = sample.elapsed_ticks as f64 / 10_000_000.0;
                    let fps = if seconds > 0.0 {
                        (sample.sequence - 1) as f64 / seconds
                    } else {
                        0.0
                    };
                    self.status(&format!(
                        "Capturing · {} × {} px\r\n{} frames · {:.1} average FPS · {} samples replaced\r\nLatest sample age: {} ms",
                        sample.size.Width,
                        sample.size.Height,
                        sample.sequence,
                        fps,
                        replacements,
                        sample.arrived.elapsed().as_millis(),
                    ));
                }
            },
        }
        Ok(())
    }

    fn stop(&mut self, status: &str) {
        self.show_preview(None);
        release(std::mem::replace(&mut self.state, State::Idle));
        self.controls(status);
    }

    fn show_preview(&self, image: Option<Image>) {
        PREVIEW.with(|current| current.replace(image));
        // This child HWND belongs to the UI thread. The next paint draws its owned image.
        let _ = unsafe { InvalidateRect(Some(self.preview), None, false) };
    }

    fn status(&self, text: &str) {
        // The child window handle belongs to this UI thread.
        let _ = unsafe { SetWindowTextW(self.status, &HSTRING::from(text)) };
    }

    fn controls(&self, status: &str) {
        self.status(status);
        let idle = matches!(self.state, State::Idle);
        // Both controls are owned by this parent window and UI thread.
        unsafe {
            let _ = EnableWindow(self.start, idle);
            let _ = EnableWindow(self.stop, !idle);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        PREVIEW.with(|current| current.replace(None));
        release(std::mem::replace(&mut self.state, State::Idle));
    }
}

fn release(state: State) {
    if let State::Selecting(operation) = state {
        let _ = operation.Cancel();
    }
}

pub(crate) fn run() -> Result<()> {
    let _apartment = Apartment::initialize()?;
    let mut window = create_window()?;
    window.controls("Ready. Choose a window or display to begin.");
    // The message buffer is initialized, and the HWND is owned by this thread.
    unsafe {
        if SetTimer(Some(window.hwnd), TIMER, 125, None) == 0 {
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
            if message.hwnd == window.hwnd {
                let result = match message.message {
                    COMMAND if message.wParam.0 == START => window.start_selection(),
                    COMMAND if message.wParam.0 == STOP => {
                        window.stop("Capture stopped.");
                        Ok(())
                    }
                    WM_TIMER if message.wParam.0 == TIMER => window.tick(),
                    _ => {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                        Ok(())
                    }
                };
                if let Err(error) = result {
                    let reason = if error.code() == windows::Win32::Foundation::E_INVALIDARG {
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

fn create_window() -> Result<Window> {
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
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            490,
            448,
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
            None,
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
        Ok(Window {
            hwnd,
            start,
            stop,
            status,
            preview,
            state: State::Idle,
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
                let current = current.borrow();
                let Some(image) = current.as_ref() else {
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
                StretchDIBits(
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
    // Windows supplies a valid handle and arguments for this registered window proc.
    unsafe {
        match message {
            WM_COMMAND if wparam.0 >> 16 == 0 && matches!(wparam.0, START | STOP) => {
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
