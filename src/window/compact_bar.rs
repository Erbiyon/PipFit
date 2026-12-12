use std::sync::atomic::{AtomicIsize, Ordering};

use crate::window::monitor::MonitorRect;

pub const COMPACT_BAR_LOGICAL_WIDTH: f64 = 176.0;
pub const COMPACT_BAR_LOGICAL_HEIGHT: f64 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactBarMode {
    Compact,
    ClickThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompactBarAction {
    OpenMenu,
    ExitCompact,
    DisableClickThrough,
}

pub const fn zone2_action(mode: CompactBarMode) -> CompactBarAction {
    match mode {
        CompactBarMode::Compact => CompactBarAction::ExitCompact,
        CompactBarMode::ClickThrough => CompactBarAction::DisableClickThrough,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Computes the physical-pixel placement of the Compact Mode floating handle.
///
/// Places the pill flush above the top-right corner of the compact window when space allows;
/// if the window sits near the top of the monitor work area, tucks the pill inside the
/// top-right corner so it never clips off-screen.
pub fn compute_compact_bar_rect(
    win_left: i32,
    win_top: i32,
    win_right: i32,
    bar_width: i32,
    bar_height: i32,
    work_area: Option<MonitorRect>,
) -> BarRect {
    let win_w = (win_right - win_left).max(bar_width);
    let clamped_w = bar_width.min(win_w);

    let above_y = win_top - bar_height;
    let fits_above = match work_area {
        Some(work) => above_y >= work.y,
        None => above_y >= 0,
    };

    if fits_above {
        let mut x = win_right - clamped_w;
        if let Some(work) = work_area {
            let max_x = (work.right() as i32 - clamped_w).max(work.x);
            x = x.clamp(work.x, max_x);
        }
        BarRect {
            x,
            y: above_y,
            width: clamped_w,
            height: bar_height,
        }
    } else {
        let pad = (bar_height / 4).max(4);
        BarRect {
            x: (win_right - clamped_w - pad).max(win_left + pad),
            y: win_top + pad,
            width: clamped_w,
            height: bar_height,
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::Once;

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
        FillRect, GetMonitorInfoW, InvalidateRect, LineTo, MonitorFromWindow, MoveToEx,
        SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
        DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE,
        FW_MEDIUM, MONITORINFO, MONITOR_DEFAULTTONEAREST, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
        PS_SOLID, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, GetWindowRect,
        LoadCursorW, RegisterClassExW, SendMessageW, SetCursor, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, CREATESTRUCTW, GWLP_USERDATA, HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST,
        IDC_ARROW, IDC_SIZEALL, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WM_DESTROY,
        WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_NCLBUTTONDOWN,
        WM_PAINT, WM_SETCURSOR, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::{
        compute_compact_bar_rect, zone2_action, CompactBarAction, CompactBarMode,
        COMPACT_BAR_LOGICAL_HEIGHT, COMPACT_BAR_LOGICAL_WIDTH,
    };
    use crate::window::monitor::MonitorRect;

    const CLASS_NAME: PCWSTR = w!("PipFitCompactHandleClass");
    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
    static REGISTER_CLASS: Once = Once::new();

    type ActionCallback = Box<dyn Fn(CompactBarAction) + Send + Sync>;

    struct BarWindowData {
        owner_hwnd: isize,
        mode: CompactBarMode,
        hover_zone: Option<u8>,
        tracking_leave: bool,
        callback: ActionCallback,
    }

    fn zone_at_x(x: i32, width: i32) -> u8 {
        if width <= 0 {
            return 1;
        }
        let z1 = (width * 30) / 100;
        let z2 = (width * 65) / 100;
        if x < z1 {
            0
        } else if x < z2 {
            1
        } else {
            2
        }
    }

    fn ensure_class_registered() {
        REGISTER_CLASS.call_once(|| unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }

    pub fn create_bar_hwnd(
        owner_hwnd: HWND,
        mode: CompactBarMode,
        callback: ActionCallback,
    ) -> Option<HWND> {
        ensure_class_registered();
        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let boxed = Box::new(BarWindowData {
            owner_hwnd: owner_hwnd.0 as isize,
            mode,
            hover_zone: None,
            tracking_leave: false,
            callback,
        });
        let raw_ptr = Box::into_raw(boxed);

        // SAFETY: `raw_ptr` ownership transfers to `WM_NCCREATE` / `WM_DESTROY` if `CreateWindowExW`
        // succeeds; otherwise we reclaim and drop it immediately.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS_NAME,
                w!("PipFit Compact Bar"),
                WS_POPUP,
                0,
                0,
                176,
                24,
                Some(owner_hwnd),
                None,
                Some(hinstance.into()),
                Some(raw_ptr as *const c_void),
            )
        };

        match hwnd {
            Ok(h) if !h.0.is_null() => Some(h),
            _ => {
                unsafe { drop(Box::from_raw(raw_ptr)) };
                None
            }
        }
    }

    pub fn destroy_bar_hwnd(hwnd: HWND) {
        if !hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    pub fn update_bar(
        bar_hwnd: HWND,
        owner_hwnd: HWND,
        visible: bool,
        topmost: bool,
        mode: CompactBarMode,
        scale_factor: f64,
    ) {
        if bar_hwnd.0.is_null() {
            return;
        }

        unsafe {
            let ptr = GetWindowLongPtrW(bar_hwnd, GWLP_USERDATA) as *mut BarWindowData;
            if !ptr.is_null() {
                (*ptr).mode = mode;
            }
        }

        if !visible {
            unsafe {
                let _ = ShowWindow(bar_hwnd, SW_HIDE);
            }
            return;
        }

        let mut win_rect = RECT::default();
        if unsafe { GetWindowRect(owner_hwnd, &mut win_rect) }.is_err() {
            return;
        }

        let work_area = monitor_work_area_for_window(owner_hwnd);
        let scale = scale_factor.clamp(1.0, 4.0);
        let bar_w = (COMPACT_BAR_LOGICAL_WIDTH * scale).round() as i32;
        let bar_h = (COMPACT_BAR_LOGICAL_HEIGHT * scale).round() as i32;

        let target = compute_compact_bar_rect(
            win_rect.left,
            win_rect.top,
            win_rect.right,
            bar_w,
            bar_h,
            work_area,
        );

        let insert_after = if topmost {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };

        unsafe {
            let _ = SetWindowPos(
                bar_hwnd,
                Some(insert_after),
                target.x,
                target.y,
                target.width,
                target.height,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(bar_hwnd, SW_SHOWNOACTIVATE);
            let _ = InvalidateRect(Some(bar_hwnd), None, false);
        }
    }

    fn monitor_work_area_for_window(hwnd: HWND) -> Option<MonitorRect> {
        unsafe {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            if hmon.0.is_null() {
                return None;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut info).as_bool() {
                let w = (info.rcWork.right - info.rcWork.left).max(0) as u32;
                let h = (info.rcWork.bottom - info.rcWork.top).max(0) as u32;
                if w > 0 && h > 0 {
                    return Some(MonitorRect {
                        x: info.rcWork.left,
                        y: info.rcWork.top,
                        width: w,
                        height: h,
                    });
                }
            }
            None
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_NCCREATE => {
                let cs = &*(lparam.0 as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DESTROY => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BarWindowData;
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SETCURSOR => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const BarWindowData;
                let zone = if !ptr.is_null() {
                    (*ptr).hover_zone
                } else {
                    None
                };
                let cursor_id = if zone == Some(0) {
                    IDC_SIZEALL
                } else {
                    IDC_ARROW
                };
                if let Ok(cursor) = LoadCursorW(None, cursor_id) {
                    SetCursor(Some(cursor));
                }
                LRESULT(1)
            }
            WM_MOUSEMOVE => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BarWindowData;
                if !ptr.is_null() {
                    let data = &mut *ptr;
                    if !data.tracking_leave {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        if TrackMouseEvent(&mut tme).is_ok() {
                            data.tracking_leave = true;
                        }
                    }
                    let mut rc = RECT::default();
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let zone = zone_at_x(x, rc.right);
                    if data.hover_zone != Some(zone) {
                        data.hover_zone = Some(zone);
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE_MSG => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BarWindowData;
                if !ptr.is_null() {
                    let data = &mut *ptr;
                    data.tracking_leave = false;
                    if data.hover_zone.is_some() {
                        data.hover_zone = None;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const BarWindowData;
                if !ptr.is_null() {
                    let data = &*ptr;
                    let mut rc = RECT::default();
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    if zone_at_x(x, rc.right) == 0 {
                        let _ = ReleaseCapture();
                        let owner = HWND(data.owner_hwnd as *mut c_void);
                        let _ = SendMessageW(
                            owner,
                            WM_NCLBUTTONDOWN,
                            Some(WPARAM(HTCAPTION as usize)),
                            Some(LPARAM(0)),
                        );
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const BarWindowData;
                if !ptr.is_null() {
                    let data = &*ptr;
                    let mut rc = RECT::default();
                    let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    match zone_at_x(x, rc.right) {
                        1 => (data.callback)(CompactBarAction::OpenMenu),
                        2 => (data.callback)(zone2_action(data.mode)),
                        _ => {}
                    }
                }
                LRESULT(0)
            }
            WM_PAINT => {
                paint_bar(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe fn paint_bar(hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.is_invalid() {
            return;
        }

        let mut rc = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
        let w = rc.right.max(1);
        let h = rc.bottom.max(1);

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const BarWindowData;
        let (hover_zone, mode) = if !ptr.is_null() {
            ((*ptr).hover_zone, (*ptr).mode)
        } else {
            (None, CompactBarMode::Compact)
        };

        // Background (#18181D) and border (#3A3A46)
        let bg_brush = CreateSolidBrush(COLORREF(0x001D_1818));
        let hover_brush = CreateSolidBrush(COLORREF(0x0038_2C2C));
        let exit_hover_brush = CreateSolidBrush(COLORREF(0x003C_2858));
        let unlock_bg_brush = CreateSolidBrush(COLORREF(0x0028_224A));
        let unlock_hover_brush = CreateSolidBrush(COLORREF(0x0036_2C6E));
        let border_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0046_3A3A));

        FillRect(hdc, &rc, bg_brush);

        let z1 = (w * 30) / 100;
        let z2 = (w * 65) / 100;
        let zones = [
            RECT {
                left: 1,
                top: 1,
                right: z1,
                bottom: h - 1,
            },
            RECT {
                left: z1,
                top: 1,
                right: z2,
                bottom: h - 1,
            },
            RECT {
                left: z2,
                top: 1,
                right: w - 1,
                bottom: h - 1,
            },
        ];

        if mode == CompactBarMode::ClickThrough {
            FillRect(hdc, &zones[2], unlock_bg_brush);
        }

        if let Some(hz) = hover_zone {
            let idx = hz as usize;
            if idx < zones.len() {
                let brush = match (idx, mode) {
                    (2, CompactBarMode::ClickThrough) => unlock_hover_brush,
                    (2, CompactBarMode::Compact) => exit_hover_brush,
                    _ => hover_brush,
                };
                FillRect(hdc, &zones[idx], brush);
            }
        }

        // Draw crisp border & dividers
        let old_pen = SelectObject(hdc, border_pen.into());
        let _ = MoveToEx(hdc, 0, 0, None);
        let _ = LineTo(hdc, w - 1, 0);
        let _ = LineTo(hdc, w - 1, h - 1);
        let _ = LineTo(hdc, 0, h - 1);
        let _ = LineTo(hdc, 0, 0);
        let _ = MoveToEx(hdc, z1, 3, None);
        let _ = LineTo(hdc, z1, h - 3);
        let _ = MoveToEx(hdc, z2, 3, None);
        let _ = LineTo(hdc, z2, h - 3);

        // Draw zone labels
        let font_height = -((h as f32 * 0.54).round() as i32).max(11);
        let font = CreateFontW(
            font_height,
            0,
            0,
            0,
            FW_MEDIUM.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
            w!("Segoe UI"),
        );
        let old_font = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, COLORREF(0x00F7_F2F2));

        let zone2_label: &[u16] = match mode {
            CompactBarMode::Compact => &[
                b'N' as u16,
                b'o' as u16,
                b'r' as u16,
                b'm' as u16,
                b'a' as u16,
                b'l' as u16,
            ],
            CompactBarMode::ClickThrough => &[
                b'U' as u16,
                b'n' as u16,
                b'l' as u16,
                b'o' as u16,
                b'c' as u16,
                b'k' as u16,
            ],
        };

        let labels: [&[u16]; 3] = [
            &[b'M' as u16, b'o' as u16, b'v' as u16, b'e' as u16],
            &[b'M' as u16, b'e' as u16, b'n' as u16, b'u' as u16],
            zone2_label,
        ];

        for (idx, mut zrc) in zones.into_iter().enumerate() {
            let mut buf: Vec<u16> = labels[idx].to_vec();
            DrawTextW(
                hdc,
                &mut buf,
                &mut zrc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }

        SelectObject(hdc, old_font);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(border_pen.into());
        let _ = DeleteObject(bg_brush.into());
        let _ = DeleteObject(hover_brush.into());
        let _ = DeleteObject(exit_hover_brush.into());
        let _ = DeleteObject(unlock_bg_brush.into());
        let _ = DeleteObject(unlock_hover_brush.into());

        let _ = EndPaint(hwnd, &ps);
    }
}

/// Thread-safe handle to the owned Win32 Compact Mode floating handle (`Move | Menu | Normal`).
pub struct CompactBar {
    hwnd: AtomicIsize,
}

impl Default for CompactBar {
    fn default() -> Self {
        Self::new()
    }
}

impl CompactBar {
    pub const fn new() -> Self {
        Self {
            hwnd: AtomicIsize::new(0),
        }
    }

    #[cfg(windows)]
    pub fn sync_visibility_and_position(
        &self,
        owner_hwnd: windows::Win32::Foundation::HWND,
        visible: bool,
        topmost: bool,
        mode: CompactBarMode,
        scale_factor: f64,
        on_action: impl Fn(CompactBarAction) + Send + Sync + 'static,
    ) {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HWND;

        let mut raw = self.hwnd.load(Ordering::Acquire);
        if raw == 0 {
            if !visible {
                return;
            }
            let Some(created) = platform::create_bar_hwnd(owner_hwnd, mode, Box::new(on_action))
            else {
                return;
            };
            raw = created.0 as isize;
            self.hwnd.store(raw, Ordering::Release);
        }

        let bar_hwnd = HWND(raw as *mut c_void);
        platform::update_bar(bar_hwnd, owner_hwnd, visible, topmost, mode, scale_factor);
    }

    #[cfg(not(windows))]
    pub fn sync_visibility_and_position(
        &self,
        _owner_hwnd: isize,
        _visible: bool,
        _topmost: bool,
        _mode: CompactBarMode,
        _scale_factor: f64,
        _on_action: impl Fn(CompactBarAction) + Send + Sync + 'static,
    ) {
    }
}

impl Drop for CompactBar {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use std::ffi::c_void;
            use windows::Win32::Foundation::HWND;

            let raw = self.hwnd.swap(0, Ordering::AcqRel);
            if raw != 0 {
                platform::destroy_bar_hwnd(HWND(raw as *mut c_void));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_compact_bar_rect, zone2_action, CompactBarAction, CompactBarMode};
    use crate::window::monitor::MonitorRect;

    #[test]
    fn zone2_action_matches_bar_mode() {
        assert_eq!(zone2_action(CompactBarMode::Compact), CompactBarAction::ExitCompact);
        assert_eq!(
            zone2_action(CompactBarMode::ClickThrough),
            CompactBarAction::DisableClickThrough
        );
    }

    #[test]
    fn places_compact_bar_above_top_right_when_space_available() {
        let work = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let rect = compute_compact_bar_rect(400, 200, 1040, 176, 24, Some(work));
        assert_eq!(rect.x, 1040 - 176);
        assert_eq!(rect.y, 200 - 24);
        assert_eq!(rect.width, 176);
        assert_eq!(rect.height, 24);
    }

    #[test]
    fn tucks_compact_bar_inside_top_right_when_window_at_top_edge() {
        let work = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let rect = compute_compact_bar_rect(400, 0, 1040, 176, 24, Some(work));
        assert_eq!(rect.x, 1040 - 176 - 6);
        assert_eq!(rect.y, 6);
        assert_eq!(rect.width, 176);
        assert_eq!(rect.height, 24);
    }
}
