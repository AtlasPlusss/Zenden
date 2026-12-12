use super::{START, STOP};
use std::cell::RefCell;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_DISABLED, ODS_FOCUS, ODS_SELECTED};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const TEXT: COLORREF = COLORREF(0x00f6eee6);
const MUTED: COLORREF = COLORREF(0x00c9b9a6);
const INK: COLORREF = COLORREF(0x0028200e);
const CARD: RECT = RECT {
    left: 28,
    top: 105,
    right: 450,
    bottom: 192,
};

thread_local! {
    static THEME: RefCell<Option<UsbTheme>> = const { RefCell::new(None) };
}

struct UsbTheme {
    card_label: HWND,
    card_status: HWND,
    background: HBRUSH,
    panel: HBRUSH,
    accent: HBRUSH,
    disabled: HBRUSH,
    pressed: HBRUSH,
    stop: HBRUSH,
    body: HFONT,
    title: HFONT,
}

pub(super) fn install(
    buttons: [(HWND, i32, i32); 3],
    heading: &[HWND; 3],
    fields: &[HWND; 4],
    status: HWND,
    metrics: HWND,
) {
    // All HWNDs belong to this thread and stay alive until window destruction.
    unsafe {
        let theme = UsbTheme {
            card_label: heading[2],
            card_status: status,
            background: CreateSolidBrush(COLORREF(0x00221810)),
            panel: CreateSolidBrush(COLORREF(0x0033261a)),
            accent: CreateSolidBrush(COLORREF(0x00e6d57e)),
            disabled: CreateSolidBrush(COLORREF(0x003c2c22)),
            pressed: CreateSolidBrush(COLORREF(0x00b9ad62)),
            stop: CreateSolidBrush(COLORREF(0x004b2c35)),
            body: font(16, FW_MEDIUM.0 as i32),
            title: font(33, FW_SEMIBOLD.0 as i32),
        };
        for (button, x, width) in buttons {
            let style = GetWindowLongPtrW(button, GWL_STYLE);
            SetWindowLongPtrW(button, GWL_STYLE, (style & !0x0f) | (BS_OWNERDRAW as isize));
            let _ = SetWindowPos(
                button,
                None,
                x,
                315,
                width,
                44,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        for control in heading
            .iter()
            .chain(fields)
            .copied()
            .chain([status, metrics])
        {
            let font = if control == heading[0] {
                theme.title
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
            46,
            146,
            383,
            40,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let _ = SetWindowPos(
            metrics,
            None,
            28,
            380,
            420,
            26,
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
                WM_ERASEBKGND => {
                    let dc = HDC(wparam.0 as *mut _);
                    let mut rect = RECT::default();
                    if GetClientRect(hwnd, &mut rect).is_ok() {
                        FillRect(dc, &rect, theme.background);
                        FillRect(dc, &CARD, theme.panel);
                        FillRect(
                            dc,
                            &RECT {
                                right: CARD.left + 3,
                                ..CARD
                            },
                            theme.accent,
                        );
                    }
                    Some(LRESULT(1))
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                    let dc = HDC(wparam.0 as *mut _);
                    let control = HWND(lparam.0 as *mut _);
                    let on_panel = control == theme.card_label
                        || control == theme.card_status
                        || message == WM_CTLCOLOREDIT;
                    let _ = SetTextColor(dc, TEXT);
                    let _ = SetBkMode(dc, OPAQUE);
                    let _ = SetBkColor(
                        dc,
                        if on_panel {
                            COLORREF(0x0033261a)
                        } else {
                            COLORREF(0x00221810)
                        },
                    );
                    let brush = if on_panel {
                        theme.panel
                    } else {
                        theme.background
                    };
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

impl UsbTheme {
    fn button(&self, item: &DRAWITEMSTRUCT) {
        let disabled = item.itemState.0 & ODS_DISABLED.0 != 0;
        let pressed = item.itemState.0 & ODS_SELECTED.0 != 0;
        let primary = item.CtlID as usize == START;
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

impl Drop for UsbTheme {
    fn drop(&mut self) {
        for object in [
            self.background.into(),
            self.panel.into(),
            self.accent.into(),
            self.disabled.into(),
            self.pressed.into(),
            self.stop.into(),
            self.body.into(),
            self.title.into(),
        ] {
            let _ = unsafe { DeleteObject(object) };
        }
    }
}
