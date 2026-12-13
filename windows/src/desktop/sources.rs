//! Inline source list for the USB workspace. Selection is explicit and kept on the STA.
use super::window_text;
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Devices::Display::{SDC_APPLY, SDC_TOPOLOGY_EXTEND, SetDisplayConfig};
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFOEXW,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, HSTRING, PCWSTR, Result, factory};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Display,
    Window,
}

pub(super) fn request_extension() -> std::io::Result<()> {
    // Apply the user's explicit extension action without persisting display settings.
    let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
    if code == 0 {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(code))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Display(HMONITOR, [u16; 32]),
    Window(HWND, u32),
}

pub(super) struct Source {
    target: Target,
    label: String,
}

pub(super) fn monitor_names() -> Result<Vec<[u16; 32]>> {
    Ok(monitors()?
        .into_iter()
        .filter_map(|source| match source.target {
            Target::Display(_, name) => Some(name),
            Target::Window(..) => None,
        })
        .collect())
}

fn monitors() -> Result<Vec<Source>> {
    let mut sources: Vec<Source> = Vec::new();
    // Enumeration is synchronous. The output vector lives through all callbacks.
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(add_monitor),
            LPARAM((&raw mut sources) as isize),
        )
        .ok()?;
    }
    sources.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(sources)
}

unsafe extern "system" fn add_monitor(
    monitor: HMONITOR,
    _: HDC,
    _: *mut RECT,
    context: LPARAM,
) -> BOOL {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    // Windows supplies the monitor handle and the caller owns the output vector.
    unsafe {
        if GetMonitorInfoW(monitor, &raw mut info.monitorInfo).as_bool() {
            let name = String::from_utf16_lossy(&info.szDevice);
            let name = name.trim_end_matches('\0');
            let id = name.strip_prefix(r"\\.\DISPLAY").unwrap_or(name);
            let bounds = info.monitorInfo.rcMonitor;
            let primary = if info.monitorInfo.dwFlags != 0 {
                " · Principal"
            } else {
                ""
            };
            let label = format!(
                "Pantalla {id} · {} × {}{primary}",
                bounds.right - bounds.left,
                bounds.bottom - bounds.top
            );
            (*(context.0 as *mut Vec<Source>)).push(Source {
                target: Target::Display(monitor, info.szDevice),
                label,
            });
        }
    }
    true.into()
}

struct Windows {
    owner: HWND,
    sources: Vec<Source>,
}

unsafe extern "system" fn add_window(hwnd: HWND, context: LPARAM) -> BOOL {
    // EnumWindows calls back before the enumeration stack frame returns.
    let windows = unsafe { &mut *(context.0 as *mut Windows) };
    let mut pid = 0u32;
    let mut cloaked = 0u32;
    unsafe {
        if hwnd == windows.owner
            || !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || GetWindow(hwnd, GW_OWNER).is_ok()
            || (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize) != 0
        {
            return true.into();
        }
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
    }
    if cloaked == 0 && pid != 0 {
        let title = window_text(hwnd);
        if !title.trim().is_empty() {
            windows.sources.push(Source {
                target: Target::Window(hwnd, pid),
                label: format!("Ventana · {title}"),
            });
        }
    }
    true.into()
}

fn available(owner: HWND, baseline: Option<&[[u16; 32]]>, kind: Kind) -> Result<Vec<Source>> {
    if kind == Kind::Window {
        let mut windows = Windows {
            owner,
            sources: Vec::new(),
        };
        unsafe { EnumWindows(Some(add_window), LPARAM((&raw mut windows) as isize))? };
        windows.sources.sort_by(|a, b| a.label.cmp(&b.label));
        return Ok(windows.sources);
    }
    let mut sources = monitors()?;
    if let Some(before) = baseline {
        sources.retain(
            |source| matches!(source.target, Target::Display(_, name) if !before.contains(&name)),
        );
    }
    Ok(sources)
}

pub(super) fn known_extension(
    owner: HWND,
    baseline: &[[u16; 32]],
    slot: u8,
) -> Result<Option<GraphicsCaptureItem>> {
    let expected = format!(r"SWD\ZENDEN\ANDROIDDISPLAY{slot}");
    for source in available(owner, Some(baseline), Kind::Display)? {
        let Target::Display(monitor, name) = source.target else {
            continue;
        };
        for index in 0.. {
            let mut adapter = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            // The adapter flags and identifiers are populated synchronously by GDI.
            if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut adapter, 0) }.as_bool() {
                break;
            }
            let device_id = String::from_utf16_lossy(&adapter.DeviceID).to_ascii_uppercase();
            if adapter.DeviceName == name && device_id.trim_end_matches('\0') == expected {
                let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
                return unsafe { interop.CreateForMonitor(monitor) }.map(Some);
            }
        }
    }
    Ok(None)
}

pub(super) fn refresh(
    owner: HWND,
    list: HWND,
    baseline: Option<&[[u16; 32]]>,
    kind: Kind,
) -> Result<Vec<Source>> {
    let sources = available(owner, baseline, kind)?;
    unsafe {
        SendMessageW(list, LB_RESETCONTENT, None, None);
        for source in &sources {
            let title = HSTRING::from(&source.label);
            let result = SendMessageW(
                list,
                LB_ADDSTRING,
                None,
                Some(LPARAM(title.as_ptr() as isize)),
            );
            if result.0 < 0 {
                return Err(Error::new(
                    E_FAIL,
                    "No se pudo actualizar la lista de pantallas.",
                ));
            }
        }
    }
    Ok(sources)
}

pub(super) fn selected(
    owner: HWND,
    list: HWND,
    sources: &[Source],
    baseline: Option<&[[u16; 32]]>,
    kind: Kind,
) -> Result<Option<GraphicsCaptureItem>> {
    let index = unsafe { SendMessageW(list, LB_GETCURSEL, None, None) }.0;
    let Some(source) = sources.get(index as usize) else {
        return Ok(None);
    };
    // Revalidate the selected window or display after it may have closed or changed.
    let current = available(owner, baseline, kind)?;
    if !current
        .iter()
        .any(|entry| entry.target == source.target && entry.label == source.label)
    {
        return Ok(None);
    }
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let item = unsafe {
        match source.target {
            Target::Display(monitor, _) => interop.CreateForMonitor(monitor),
            Target::Window(window, _) => interop.CreateForWindow(window),
        }
    }?;
    Ok(Some(item))
}
