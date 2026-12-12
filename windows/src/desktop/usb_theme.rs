use super::STOP;
use std::cell::RefCell;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const TEXT: COLORREF = COLORREF(0xf8f5ee);
const MUTED: COLORREF = COLORREF(0xc3ad99);
const ACCENT: COLORREF = COLORREF(0xf1ef17);
const INK: COLORREF = COLORREF(0x21160d);
const BACKGROUND: COLORREF = COLORREF(0x1d140d);
const SIDEBAR: COLORREF = COLORREF(0x21190f);
const PANEL: COLORREF = COLORREF(0x2c2116);
const BORDER: COLORREF = COLORREF(0x4b3b29);
const ACTIVE: COLORREF = COLORREF(0x93ee5a);
const MAP: RECT = rect(182, 84, 714, 544);
const DETAILS: RECT = rect(734, 84, 974, 544);

thread_local! {
    static THEME: RefCell<Option<UsbTheme>> = const { RefCell::new(None) };
}

struct UsbTheme {
    sidebar_label: HWND,
    card_label: HWND,
    card_status: HWND,
    card_metrics: HWND,
    fields: [HWND; 4],
    primary: usize,
    ready: bool,
    streaming: bool,
    background: HBRUSH,
    sidebar: HBRUSH,
    panel: HBRUSH,
    accent: HBRUSH,
    disabled: HBRUSH,
    pressed: HBRUSH,
    stop: HBRUSH,
    body: HFONT,
    title: HFONT,
    subtitle: HFONT,
}

pub(super) fn install(
    buttons: [(HWND, i32); 3],
    heading: &[HWND; 3],
    fields: &[HWND; 4],
    status: HWND,
    metrics: HWND,
    primary: usize,
) {
    // All HWNDs belong to this thread and stay alive until window destruction.
    unsafe {
        let theme = UsbTheme {
            sidebar_label: heading[0],
            card_label: heading[2],
            card_status: status,
            card_metrics: metrics,
            fields: *fields,
            primary,
            ready: false,
            streaming: false,
            background: CreateSolidBrush(BACKGROUND),
            sidebar: CreateSolidBrush(SIDEBAR),
            panel: CreateSolidBrush(PANEL),
            accent: CreateSolidBrush(ACCENT),
            disabled: CreateSolidBrush(COLORREF(0x3d3125)),
            pressed: CreateSolidBrush(COLORREF(0xd8c924)),
            stop: CreateSolidBrush(COLORREF(0x523048)),
            body: font(16, FW_MEDIUM.0 as i32),
            title: font(34, FW_SEMIBOLD.0 as i32),
            subtitle: font(25, FW_SEMIBOLD.0 as i32),
        };
        for (button, y) in buttons {
            let style = GetWindowLongPtrW(button, GWL_STYLE);
            SetWindowLongPtrW(button, GWL_STYLE, (style & !0x0f) | (BS_OWNERDRAW as isize));
            let _ = SetWindowPos(button, None, 753, y, 202, 39, SWP_NOACTIVATE | SWP_NOZORDER);
        }
        for control in heading
            .iter()
            .chain(fields)
            .copied()
            .chain([status, metrics])
        {
            let font = if control == heading[1] {
                theme.title
            } else if control == heading[0] || control == heading[2] {
                theme.subtitle
            } else {
                theme.body
            };
            let _ = SendMessageW(
                control,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        let _ = SetWindowPos(
            status,
            None,
            760,
            145,
            190,
            82,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let _ = SetWindowPos(
            metrics,
            None,
            760,
            230,
            190,
            20,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        THEME.with(|current| current.replace(Some(theme)));
    }
}

unsafe fn font(size: i32, weight: i32) -> HFONT {
    // Segoe UI is installed on the Windows target.
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }
}

pub(super) fn style_caption(hwnd: HWND) {
    for (attribute, color) in [
        (DWMWA_CAPTION_COLOR, BACKGROUND),
        (DWMWA_TEXT_COLOR, TEXT),
        (DWMWA_BORDER_COLOR, BORDER),
    ] {
        // The color lives through the call. Unsupported attributes leave the system frame in place.
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute,
                (&raw const color).cast(),
                std::mem::size_of::<COLORREF>() as u32,
            )
        };
    }
}

pub(super) fn set_link(hwnd: HWND, ready: bool, streaming: bool) {
    let changed = THEME.with(|current| {
        let mut current = current.borrow_mut();
        let Some(theme) = current.as_mut() else {
            return false;
        };
        let changed = (theme.ready, theme.streaming) != (ready, streaming);
        theme.ready = ready;
        theme.streaming = streaming;
        changed
    });
    if changed {
        // Only the diagram depends on this state.
        let _ = unsafe { InvalidateRect(Some(hwnd), Some(&MAP), false) };
    }
}

pub(super) fn remove() {
    THEME.with(|current| current.replace(None));
}

pub(super) fn handle(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    THEME.with(|current| {
        let current = current.borrow();
        let theme = current.as_ref()?;
        // For these messages Windows supplies a paint DC or a live DRAWITEMSTRUCT.
        unsafe {
            match message {
                WM_ERASEBKGND => Some(LRESULT(1)),
                WM_PAINT => {
                    let mut paint = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut paint);
                    let mut client = RECT::default();
                    if GetClientRect(hwnd, &mut client).is_ok() {
                        theme.dashboard(dc, client);
                    }
                    let _ = EndPaint(hwnd, &paint);
                    Some(LRESULT(0))
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                    let dc = HDC(wparam.0 as *mut _);
                    let control = HWND(lparam.0 as *mut _);
                    let on_panel = control == theme.card_label
                        || control == theme.card_status
                        || control == theme.card_metrics
                        || theme.fields.contains(&control);
                    let on_sidebar = control == theme.sidebar_label;
                    let (color, brush) = if on_panel {
                        (PANEL, theme.panel)
                    } else if on_sidebar {
                        (SIDEBAR, theme.sidebar)
                    } else {
                        (BACKGROUND, theme.background)
                    };
                    let text = if control == theme.card_status || control == theme.card_metrics {
                        MUTED
                    } else {
                        TEXT
                    };
                    let _ = SetTextColor(dc, text);
                    let _ = SetBkMode(dc, OPAQUE);
                    let _ = SetBkColor(dc, color);
                    Some(LRESULT(brush.0 as isize))
                }
                WM_DRAWITEM if lparam.0 != 0 => {
                    theme.button(&*(lparam.0 as *const DRAWITEMSTRUCT));
                    Some(LRESULT(1))
                }
                _ => None,
            }
        }
    })
}

const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

impl UsbTheme {
    fn dashboard(&self, dc: HDC, client: RECT) {
        // Borrow the paint DC and restore its GDI objects before returning.
        unsafe {
            FillRect(dc, &client, self.background);
            FillRect(dc, &rect(0, 0, 160, client.bottom), self.sidebar);

            let brush = SelectObject(dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(dc, GetStockObject(DC_PEN));
            let font = SelectObject(dc, self.body.into());
            let _ = SetBkMode(dc, TRANSPARENT);
            box_at(dc, rect(12, 84, 146, 126), PANEL, BORDER, 12);
            box_at(dc, rect(12, 94, 15, 116), ACCENT, ACCENT, 2);
            text_in(dc, "Pantallas", rect(24, 84, 137, 126), TEXT);
            box_at(dc, MAP, BACKGROUND, BORDER, 22);
            box_at(dc, DETAILS, PANEL, BORDER, 22);
            for y in (106..532).step_by(18) {
                for x in (204..703).step_by(18) {
                    let _ = SetPixelV(dc, x, y, BORDER);
                }
            }

            let link = if self.streaming {
                ACTIVE
            } else if self.ready {
                ACCENT
            } else {
                BORDER
            };
            box_at(dc, rect(418, 291, 532, 293), link, link, 0);
            box_at(dc, rect(447, 278, 504, 306), PANEL, link, 14);
            text_in(
                dc,
                "USB",
                rect(447, 278, 504, 306),
                if self.ready { link } else { MUTED },
            );
            box_at(dc, rect(212, 224, 418, 360), PANEL, BORDER, 18);
            box_at(dc, rect(532, 244, 686, 340), PANEL, link, 18);

            box_at(dc, rect(293, 248, 337, 279), INK, TEXT, 6);
            box_at(dc, rect(314, 279, 316, 285), TEXT, TEXT, 0);
            box_at(dc, rect(303, 285, 327, 287), TEXT, TEXT, 0);
            box_at(
                dc,
                rect(598, 258, 620, 289),
                INK,
                if self.ready { link } else { MUTED },
                6,
            );
            text_in(dc, "PC", rect(212, 289, 418, 330), TEXT);
            text_in(
                dc,
                "Android",
                rect(532, 288, 686, 329),
                if self.ready { TEXT } else { MUTED },
            );

            for object in [font, pen, brush] {
                SelectObject(dc, object);
            }
        }
    }

    fn button(&self, item: &DRAWITEMSTRUCT) {
        let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
        let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
        let primary = item.CtlID as usize == self.primary;
        let brush = if disabled {
            self.disabled
        } else if pressed {
            self.pressed
        } else if primary {
            self.accent
        } else if item.CtlID as usize == STOP {
            self.stop
        } else {
            self.panel
        };
        let foreground = if disabled {
            MUTED
        } else if primary || pressed {
            INK
        } else {
            TEXT
        };
        // Restore the objects previously selected into the borrowed paint DC.
        unsafe {
            let dc = item.hDC;
            FillRect(dc, &item.rcItem, self.panel);
            let old_brush = SelectObject(dc, brush.into());
            let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
            let old_font = SelectObject(dc, self.body.into());
            let rect = item.rcItem;
            let _ = RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, 16, 16);
            let _ = SetBkMode(dc, TRANSPARENT);
            let _ = SetTextColor(dc, foreground);
            let mut text = [0; 128];
            let len = GetWindowTextW(item.hwndItem, &mut text) as usize;
            let mut bounds = rect;
            DrawTextW(
                dc,
                &mut text[..len],
                &mut bounds,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            if item.itemState.0 & ODS_FOCUS.0 != 0 {
                let focus = RECT {
                    left: rect.left + 4,
                    top: rect.top + 4,
                    right: rect.right - 4,
                    bottom: rect.bottom - 4,
                };
                let _ = DrawFocusRect(dc, &focus);
            }
            for object in [old_font, old_pen, old_brush] {
                SelectObject(dc, object);
            }
        }
    }
}

unsafe fn box_at(dc: HDC, r: RECT, fill: COLORREF, outline: COLORREF, radius: i32) {
    // The caller has selected the stock DC brush and pen.
    unsafe {
        SetDCBrushColor(dc, fill);
        SetDCPenColor(dc, outline);
        if radius == 0 {
            let _ = Rectangle(dc, r.left, r.top, r.right, r.bottom);
        } else {
            let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
        }
    }
}

unsafe fn text_in(dc: HDC, text: &str, mut bounds: RECT, color: COLORREF) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            &mut wide,
            &mut bounds,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

impl Drop for UsbTheme {
    fn drop(&mut self) {
        for object in [
            self.background.into(),
            self.sidebar.into(),
            self.panel.into(),
            self.accent.into(),
            self.disabled.into(),
            self.pressed.into(),
            self.stop.into(),
            self.body.into(),
            self.title.into(),
            self.subtitle.into(),
        ] {
            let _ = unsafe { DeleteObject(object) };
        }
    }
}
