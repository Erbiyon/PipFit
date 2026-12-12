use std::sync::atomic::{AtomicIsize, Ordering};

use crate::window::monitor::MonitorRect;

pub const COMPACT_BAR_LOGICAL_WIDTH: f64 = 96.0;
pub const COMPACT_BAR_LOGICAL_HEIGHT: f64 = 28.0;
pub const COMPACT_BAR_IDLE_ALPHA: u8 = 72;
pub const COMPACT_BAR_OVERLAY_IDLE_ALPHA: u8 = 120;
pub const COMPACT_BAR_HOVER_ALPHA: u8 = 240;

pub const fn idle_alpha_for_mode(mode: CompactBarMode) -> u8 {
    match mode {
        CompactBarMode::Compact => COMPACT_BAR_IDLE_ALPHA,
        CompactBarMode::ClickThrough => COMPACT_BAR_OVERLAY_IDLE_ALPHA,
    }
}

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

/// Computes the physical-pixel placement of the PiP-style floating icon pill.
///
/// Always tucks cleanly inside the top-right corner of the video window with inset padding
/// so the compact/overlay window keeps an uncluttered silhouette without protruding outside.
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
    let pad = (bar_height / 3).max(6);

    let mut x = (win_right - clamped_w - pad).max(win_left + 4);
    let mut y = win_top + pad;

    if let Some(work) = work_area {
        let max_x = (work.right() as i32 - clamped_w - 4).max(work.x);
        let max_y = (work.bottom() as i32 - bar_height - 4).max(work.y);
        x = x.clamp(work.x, max_x);
        y = y.clamp(work.y, max_y);
    }

    BarRect {
        x,
        y,
        width: clamped_w,
        height: bar_height,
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
        BeginPaint, CreatePen, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, EndPaint,
        FillRect, GetMonitorInfoW, GetStockObject, InvalidateRect, LineTo, MonitorFromWindow,
        MoveToEx, Rectangle, RoundRect, SelectObject, SetWindowRgn, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, NULL_BRUSH, PAINTSTRUCT, PS_SOLID,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, GetWindowRect,
        LoadCursorW, RegisterClassExW, SendMessageW, SetCursor, SetLayeredWindowAttributes,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, CREATESTRUCTW, GWLP_USERDATA, HTCAPTION,
        HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, IDC_SIZEALL, LWA_ALPHA, SWP_NOACTIVATE, SW_HIDE,
        SW_SHOWNOACTIVATE, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        WM_NCCREATE, WM_NCLBUTTONDOWN, WM_PAINT, WM_SETCURSOR, WNDCLASSEXW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::{
        compute_compact_bar_rect, idle_alpha_for_mode, zone2_action, CompactBarAction,
        CompactBarMode, COMPACT_BAR_HOVER_ALPHA, COMPACT_BAR_LOGICAL_HEIGHT,
        COMPACT_BAR_LOGICAL_WIDTH,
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
        scale_factor: f64,
        last_region_size: (i32, i32),
        callback: ActionCallback,
    }

    fn zone_at_x(x: i32, width: i32) -> u8 {
        if width <= 0 {
            return 1;
        }
        let z1 = width / 3;
        let z2 = (width * 2) / 3;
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
            scale_factor: 1.0,
            last_region_size: (0, 0),
            callback,
        });
        let raw_ptr = Box::into_raw(boxed);

        // SAFETY: `raw_ptr` ownership transfers to `WM_NCCREATE` / `WM_DESTROY` if `CreateWindowExW`
        // succeeds; otherwise we reclaim and drop it immediately.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                CLASS_NAME,
                w!("PipFit Compact Bar"),
                WS_POPUP,
                0,
                0,
                96,
                28,
                Some(owner_hwnd),
                None,
                Some(hinstance.into()),
                Some(raw_ptr as *const c_void),
            )
        };

        match hwnd {
            Ok(h) if !h.0.is_null() => {
                unsafe {
                    let _ = SetLayeredWindowAttributes(
                        h,
                        COLORREF(0),
                        idle_alpha_for_mode(mode),
                        LWA_ALPHA,
                    );
                }
                Some(h)
            }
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

        let scale = scale_factor.clamp(1.0, 4.0);
        let mut is_hovered = false;
        unsafe {
            let ptr = GetWindowLongPtrW(bar_hwnd, GWLP_USERDATA) as *mut BarWindowData;
            if !ptr.is_null() {
                (*ptr).mode = mode;
                (*ptr).scale_factor = scale;
                is_hovered = (*ptr).hover_zone.is_some();
            }
        }

        if !visible {
            unsafe {
                let ptr = GetWindowLongPtrW(bar_hwnd, GWLP_USERDATA) as *mut BarWindowData;
                if !ptr.is_null() {
                    (*ptr).hover_zone = None;
                    (*ptr).tracking_leave = false;
                }
                let _ = SetLayeredWindowAttributes(
                    bar_hwnd,
                    COLORREF(0),
                    idle_alpha_for_mode(mode),
                    LWA_ALPHA,
                );
                let _ = ShowWindow(bar_hwnd, SW_HIDE);
            }
            return;
        }

        let mut win_rect = RECT::default();
        if unsafe { GetWindowRect(owner_hwnd, &mut win_rect) }.is_err() {
            return;
        }

        let work_area = monitor_work_area_for_window(owner_hwnd);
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
            let ptr = GetWindowLongPtrW(bar_hwnd, GWLP_USERDATA) as *mut BarWindowData;
            if !ptr.is_null() && (*ptr).last_region_size != (target.width, target.height) {
                let radius = target.height.min((16.0 * scale).round() as i32);
                let rgn = CreateRoundRectRgn(0, 0, target.width + 1, target.height + 1, radius, radius);
                if SetWindowRgn(bar_hwnd, Some(rgn), true) == 0 {
                    let _ = DeleteObject(rgn.into());
                } else {
                    (*ptr).last_region_size = (target.width, target.height);
                }
            }
            if !is_hovered {
                let _ = SetLayeredWindowAttributes(
                    bar_hwnd,
                    COLORREF(0),
                    idle_alpha_for_mode(mode),
                    LWA_ALPHA,
                );
            }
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
                    let was_idle = data.hover_zone.is_none();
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
                    if was_idle {
                        let _ = SetLayeredWindowAttributes(
                            hwnd,
                            COLORREF(0),
                            COMPACT_BAR_HOVER_ALPHA,
                            LWA_ALPHA,
                        );
                    }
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
                    let _ = SetLayeredWindowAttributes(
                        hwnd,
                        COLORREF(0),
                        idle_alpha_for_mode(data.mode),
                        LWA_ALPHA,
                    );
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
        let (hover_zone, mode, scale) = if !ptr.is_null() {
            ((*ptr).hover_zone, (*ptr).mode, (*ptr).scale_factor.clamp(1.0, 4.0))
        } else {
            (None, CompactBarMode::Compact, 1.0)
        };

        // Dark translucent-feeling pill (#141418) + crisp border (#483A3A)
        let bg_brush = CreateSolidBrush(COLORREF(0x0018_1414));
        let hover_brush = CreateSolidBrush(COLORREF(0x0038_2C2C));
        let exit_hover_brush = CreateSolidBrush(COLORREF(0x004A_3228));
        let unlock_bg_brush = CreateSolidBrush(COLORREF(0x0028_224A));
        let unlock_hover_brush = CreateSolidBrush(COLORREF(0x003C_307A));
        let border_pen = CreatePen(PS_SOLID, 1, COLORREF(0x004C_3E3E));
        let divider_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0034_2A2A));
        let icon_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00F4_F0F0));
        let icon_fill_brush = CreateSolidBrush(COLORREF(0x00F4_F0F0));

        FillRect(hdc, &rc, bg_brush);

        let z1 = w / 3;
        let z2 = (w * 2) / 3;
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

        // Rounded outer outline + subtle internal dividers
        let old_pen = SelectObject(hdc, border_pen.into());
        let old_brush = SelectObject(hdc, GetStockObject(NULL_BRUSH));
        let radius = h.min((16.0 * scale).round() as i32);
        let _ = RoundRect(hdc, 0, 0, w, h, radius, radius);
        let _ = SelectObject(hdc, divider_pen.into());
        let pad_div = (5.0 * scale).round() as i32;
        let _ = MoveToEx(hdc, z1, pad_div, None);
        let _ = LineTo(hdc, z1, h - pad_div);
        let _ = MoveToEx(hdc, z2, pad_div, None);
        let _ = LineTo(hdc, z2, h - pad_div);

        let _ = SelectObject(hdc, icon_pen.into());
        let _ = SelectObject(hdc, GetStockObject(NULL_BRUSH));

        for (idx, zrc) in zones.iter().enumerate() {
            let ix = (zrc.left + zrc.right) / 2;
            let iy = (zrc.top + zrc.bottom) / 2;

            match idx {
                0 => {
                    // 4-way Move icon
                    let r = (5.0 * scale).round().max(4.0) as i32;
                    let b = (2.0 * scale).round().max(2.0) as i32;
                    let _ = MoveToEx(hdc, ix - r, iy, None);
                    let _ = LineTo(hdc, ix + r + 1, iy);
                    let _ = MoveToEx(hdc, ix, iy - r, None);
                    let _ = LineTo(hdc, ix, iy + r + 1);
                    // Left arrow
                    let _ = MoveToEx(hdc, ix - r + b, iy - b, None);
                    let _ = LineTo(hdc, ix - r, iy);
                    let _ = LineTo(hdc, ix - r + b + 1, iy + b + 1);
                    // Right arrow
                    let _ = MoveToEx(hdc, ix + r - b, iy - b, None);
                    let _ = LineTo(hdc, ix + r, iy);
                    let _ = LineTo(hdc, ix + r - b - 1, iy + b + 1);
                    // Up arrow
                    let _ = MoveToEx(hdc, ix - b, iy - r + b, None);
                    let _ = LineTo(hdc, ix, iy - r);
                    let _ = LineTo(hdc, ix + b + 1, iy - r + b + 1);
                    // Down arrow
                    let _ = MoveToEx(hdc, ix - b, iy + r - b, None);
                    let _ = LineTo(hdc, ix, iy + r);
                    let _ = LineTo(hdc, ix + b + 1, iy + r - b - 1);
                }
                1 => {
                    // 3-bar Menu icon
                    let hw = (5.0 * scale).round().max(4.0) as i32;
                    let dy = (3.5 * scale).round().max(3.0) as i32;
                    for y_off in [-dy, 0, dy] {
                        let _ = MoveToEx(hdc, ix - hw, iy + y_off, None);
                        let _ = LineTo(hdc, ix + hw + 1, iy + y_off);
                    }
                }
                2 => match mode {
                    CompactBarMode::Compact => {
                        // PiP-Return / Expand back to Normal Mode icon (outer box + inset pip + arrow)
                        let aw = (6.0 * scale).round().max(5.0) as i32;
                        let ah = (4.5 * scale).round().max(4.0) as i32;
                        let _ = Rectangle(hdc, ix - aw, iy - ah, ix + aw + 1, iy + ah + 1);
                        let _ = SelectObject(hdc, icon_fill_brush.into());
                        let _ = Rectangle(hdc, ix - aw + 2, iy - ah + 2, ix, iy);
                        let _ = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                        let ax = ix + 1;
                        let ay = iy + 1;
                        let bx = ix + aw - 2;
                        let by = iy + ah - 1;
                        let _ = MoveToEx(hdc, ax, ay, None);
                        let _ = LineTo(hdc, bx + 1, by + 1);
                        let _ = MoveToEx(hdc, bx - 2, by, None);
                        let _ = LineTo(hdc, bx, by);
                        let _ = LineTo(hdc, bx, by - 3);
                    }
                    CompactBarMode::ClickThrough => {
                        // Open Padlock icon (Unlock)
                        let bw = (4.5 * scale).round().max(4.0) as i32;
                        let bh = (3.5 * scale).round().max(3.0) as i32;
                        let _ = SelectObject(hdc, icon_fill_brush.into());
                        let _ = Rectangle(hdc, ix - bw, iy - 1, ix + bw + 1, iy + bh + 2);
                        let _ = SelectObject(hdc, GetStockObject(NULL_BRUSH));
                        let sw = (bw - 1).max(2);
                        let sh = (4.0 * scale).round().max(3.0) as i32;
                        // Open shackle lifted on right side
                        let _ = MoveToEx(hdc, ix - sw, iy - 1, None);
                        let _ = LineTo(hdc, ix - sw, iy - sh - 1);
                        let _ = LineTo(hdc, ix + sw, iy - sh - 1);
                        let _ = LineTo(hdc, ix + sw, iy - sh + 2);
                    }
                },
                _ => {}
            }
        }

        SelectObject(hdc, old_brush);
        SelectObject(hdc, old_pen);
        let _ = DeleteObject(icon_fill_brush.into());
        let _ = DeleteObject(icon_pen.into());
        let _ = DeleteObject(divider_pen.into());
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
    use super::{
        compute_compact_bar_rect, idle_alpha_for_mode, zone2_action, CompactBarAction,
        CompactBarMode, COMPACT_BAR_IDLE_ALPHA, COMPACT_BAR_OVERLAY_IDLE_ALPHA,
    };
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
    fn idle_alpha_uses_subtle_opacity_and_higher_visibility_for_unlock() {
        assert_eq!(idle_alpha_for_mode(CompactBarMode::Compact), COMPACT_BAR_IDLE_ALPHA);
        assert_eq!(
            idle_alpha_for_mode(CompactBarMode::ClickThrough),
            COMPACT_BAR_OVERLAY_IDLE_ALPHA
        );
        assert!(
            idle_alpha_for_mode(CompactBarMode::ClickThrough)
                > idle_alpha_for_mode(CompactBarMode::Compact)
        );
    }

    #[test]
    fn places_compact_bar_inside_top_right_corner_of_video() {
        let work = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let rect = compute_compact_bar_rect(400, 200, 1040, 96, 28, Some(work));
        assert_eq!(rect.x, 1040 - 96 - 9);
        assert_eq!(rect.y, 200 + 9);
        assert_eq!(rect.width, 96);
        assert_eq!(rect.height, 28);
    }

    #[test]
    fn clamps_compact_bar_inside_top_right_at_monitor_top_edge() {
        let work = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let rect = compute_compact_bar_rect(400, 0, 1040, 96, 28, Some(work));
        assert_eq!(rect.x, 1040 - 96 - 9);
        assert_eq!(rect.y, 9);
        assert_eq!(rect.width, 96);
        assert_eq!(rect.height, 28);
    }
}
