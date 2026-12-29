//! Inline source list for the USB workspace. Selection is explicit and kept on the STA.
use super::window_text;
use windows::Graphics::Capture::GraphicsCaptureItem;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{E_FAIL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    CDS_TYPE, ChangeDisplaySettingsExW, DEVMODEW, DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY,
    DM_PELSHEIGHT, DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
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

fn preferred_mode(width: u32, height: u32, hz: u32) -> u8 {
    if !(59..=60).contains(&hz) {
        return 0;
    }
    match (width, height) {
        (1280, 720) => 4,
        (1920, 1080) => 3,
        (1600, 900) => 2,
        (1366, 768) => 1,
        _ => 0,
    }
}

// Only called for the newly enumerated Zenden adapter. Never persist the mode.
fn configure_mode(name: &[u16; 32]) -> bool {
    let device = PCWSTR(name.as_ptr());
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // GDI fills a stack-allocated DEVMODE; device points to the live monitor name.
    if !unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool() {
        return false;
    }
    let score = |m: &DEVMODEW| preferred_mode(m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency);
    let mut best = score(&mode);
    let mut choice = None;
    for index in 0.. {
        if best == 4
            || !unsafe {
                EnumDisplaySettingsW(device, ENUM_DISPLAY_SETTINGS_MODE(index), &mut mode)
            }
            .as_bool()
        {
            break;
        }
        if mode.dmBitsPerPel == 32 && score(&mode) > best {
            best = score(&mode);
            choice = Some(mode);
        }
    }
    let Some(mut selected) = choice else {
        return false;
    };
    selected.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
    // Do not change desktop position. An unsupported mode leaves the existing mode usable.
    unsafe {
        ChangeDisplaySettingsExW(device, Some(&selected), None, CDS_TYPE(0), None)
            == DISP_CHANGE_SUCCESSFUL
    }
}

fn session_adapter(path: &str, slot: u32) -> bool {
    path.to_ascii_uppercase()
        .starts_with(&format!(r"\\?\SWD#ZENDEN#ANDROIDDISPLAY{slot}#"))
}

// GDI exposes only the generic hardware ID (MttVDD). Match the PnP instance
// behind the active source instead, even when another VDD is already running.
fn session_source(slot: u32, excluded: &[[u16; 32]]) -> Option<[u16; 32]> {
    let (mut count, mut modes) = (0, 0);
    // QueryDisplayConfig checks both capacities. A topology race is retried by the UI timer.
    unsafe {
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut count, &mut modes)
            .ok()
            .ok()?;
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); count as usize];
        let mut data = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut count,
            paths.as_mut_ptr(),
            &mut modes,
            data.as_mut_ptr(),
            None,
        )
        .ok()
        .ok()?;
        for path in paths.iter().take(count as usize) {
            let source = path.sourceInfo;
            let mut adapter = DISPLAYCONFIG_ADAPTER_NAME::default();
            adapter.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME;
            adapter.header.size = std::mem::size_of_val(&adapter) as u32;
            adapter.header.adapterId = source.adapterId;
            // Both query packets have a C-layout header followed by fixed-size output buffers.
            if DisplayConfigGetDeviceInfo(&raw mut adapter.header) != 0
                || !session_adapter(&String::from_utf16_lossy(&adapter.adapterDevicePath), slot)
            {
                continue;
            }
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            name.header.size = std::mem::size_of_val(&name) as u32;
            name.header.adapterId = source.adapterId;
            name.header.id = source.id;
            if DisplayConfigGetDeviceInfo(&raw mut name.header) == 0
                && !excluded.contains(&name.viewGdiDeviceName)
            {
                return Some(name.viewGdiDeviceName);
            }
        }
    }
    None
}

fn coordinate(origin: i32, length: u32, fraction: u16) -> i32 {
    origin + ((u64::from(fraction) * u64::from(length.saturating_sub(1)) + 32767) / 65535) as i32
}

// A phone can click only its own currently attached Zenden output. The helper
// never receives input events. Reject cloned, missing and non-16:9 displays.
pub(super) fn touch_point(
    name: [u16; 32],
    x: u16,
    y: u16,
) -> Option<windows::Win32::Foundation::POINT> {
    let mut other = monitor_names().ok()?;
    if !other.contains(&name) {
        return None;
    }
    other.retain(|n| *n != name);
    if session_source(1, &other) != Some(name) {
        return None;
    }
    let mut mode = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // EnumDisplaySettings returns physical pixels and the display arm of the union.
    unsafe {
        if !EnumDisplaySettingsW(PCWSTR(name.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool()
            || mode.dmPelsWidth == 0
            || mode.dmPelsWidth * 9 != mode.dmPelsHeight * 16
        {
            return None;
        }
        let pos = mode.Anonymous1.Anonymous2.dmPosition;
        Some(windows::Win32::Foundation::POINT {
            x: coordinate(pos.x, mode.dmPelsWidth, x),
            y: coordinate(pos.y, mode.dmPelsHeight, y),
        })
    }
}

pub(super) fn tap(name: [u16; 32], x: u16, y: u16) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    let Some(windows::Win32::Foundation::POINT { x: px, y: py }) = touch_point(name, x, y) else {
        return false;
    };
    unsafe {
        if SetPhysicalCursorPos(px, py).is_err() {
            return false;
        }
        let mut cursor = windows::Win32::Foundation::POINT::default();
        if GetPhysicalCursorPos(&mut cursor).is_err() || cursor.x != px || cursor.y != py {
            return false;
        }
        let events = [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP].map(|flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        });
        SendInput(&events, std::mem::size_of::<INPUT>() as i32) == 2
    }
}

pub(super) fn known_extension(
    owner: HWND,
    baseline: &[[u16; 32]],
    slot: u32,
    configure: &mut bool,
) -> Result<Option<(GraphicsCaptureItem, [u16; 32])>> {
    let Some(expected) = session_source(slot, baseline) else {
        return Ok(None);
    };
    for source in available(owner, Some(baseline), Kind::Display)? {
        let Target::Display(monitor, name) = source.target else {
            continue;
        };
        if name == expected {
            if std::mem::take(configure) && configure_mode(&name) {
                // A mode switch can invalidate HMONITOR. Re-enumerate on the next tick.
                return Ok(None);
            }
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            // A newly published adapter may briefly have no capture surface.
            // Let the bounded discovery timer enumerate a fresh handle.
            return match unsafe { interop.CreateForMonitor(monitor) } {
                Err(e) if e.code() == windows::Win32::Foundation::E_INVALIDARG => Ok(None),
                result => result.map(|item| Some((item, name))),
            };
        }
    }
    Ok(None)
}

/// A capture item for the monitor named `name`, if Windows still lists it.
pub(super) fn item_for(owner: HWND, name: &[u16; 32]) -> Result<Option<GraphicsCaptureItem>> {
    for source in available(owner, None, Kind::Display)? {
        if let Target::Display(monitor, found) = source.target
            && found == *name
        {
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            // The monitor handle was enumerated just now.
            return match unsafe { interop.CreateForMonitor(monitor) } {
                Err(e) if e.code() == windows::Win32::Foundation::E_INVALIDARG => Ok(None),
                result => result.map(Some),
            };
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

#[cfg(test)]
mod tests {
    use super::{preferred_mode, session_adapter};
    #[test]
    fn taps_stay_in_negative_and_positive_monitor_bounds() {
        assert_eq!(super::coordinate(-1280, 1280, 0), -1280);
        assert_eq!(super::coordinate(-1280, 1280, 65535), -1);
        assert_eq!(super::coordinate(1920, 1280, 65535), 3199);
    }
    #[test]
    fn match_only_the_requested_zenden_instance() {
        assert!(session_adapter(r"\\?\SWD#Zenden#AndroidDisplay1#{abc}", 1));
        assert!(!session_adapter(r"\\?\SWD#Zenden#AndroidDisplay2#{abc}", 1));
        assert!(!session_adapter(
            r"\\?\SWD#Zenden#AndroidDisplay10#{abc}",
            1
        ));
        assert!(!session_adapter("MttVDD", 1));
        assert!(session_adapter(
            r"\\?\SWD#ZENDEN#ANDROIDDISPLAY301#{abc}",
            301
        ));
    }
    #[test]
    fn prefer_native_stream_dimensions_at_desktop_refresh() {
        assert!(preferred_mode(1280, 720, 60) > preferred_mode(1920, 1080, 60));
        assert!(preferred_mode(1920, 1080, 59) > preferred_mode(800, 600, 60));
        assert_eq!(preferred_mode(1280, 720, 30), 0);
    }
}
