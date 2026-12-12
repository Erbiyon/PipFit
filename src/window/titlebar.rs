use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering};

pub const TITLEBAR_LOGICAL_HEIGHT: f64 = 32.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleBarMenuKind {
    PipFit,
    View,
    Media,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleBarAction {
    OpenSubmenu {
        kind: TitleBarMenuKind,
        anchor_x: i32,
        anchor_y: i32,
    },
    GoBack,
    GoForward,
    Reload,
    ToggleGamingMode,
    ToggleAlwaysOnTop,
    ToggleCompactMode,
    ToggleClickThrough,
    Minimize,
    ToggleMaximize,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TitleBarStateSnapshot {
    pub visible: bool,
    pub gaming_mode: bool,
    pub always_on_top: bool,
    pub compact_mode: bool,
    pub click_through: bool,
    pub maximized: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Menu(TitleBarMenuKind),
    NavBack,
    NavForward,
    NavReload,
    ToggleGaming,
    TogglePin,
    ToggleCompact,
    ToggleOverlay,
    Minimize,
    MaxRestore,
    Close,
    DragCaption,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitZone {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub target: HitTarget,
}

impl HitZone {
    pub const fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleBarLayout {
    pub width: i32,
    pub height: i32,
    pub brand_left: i32,
    pub brand_right: i32,
    pub zones: Vec<HitZone>,
    pub nav_divider_x: Option<i32>,
    pub divider_x: Option<i32>,
    pub title_left: i32,
    pub title_right: i32,
}

/// Computes DPI-scaled hit zones for the Antigravity-style single-row titlebar.
///
/// Layout:
/// - Left: Brand badge + `PipFit`, `View`, `Media`, `Settings`
/// - Center: Window title (`PipFit` / `PipFit — Gaming Mode`), draggable caption
/// - Right: Quick toggles (`Game`, `Pin`, `Compact`, `Overlay`) + divider + `—`, `□`, `✕`
pub fn compute_titlebar_layout(width: i32, height: i32, scale_factor: f64) -> TitleBarLayout {
    let s = scale_factor.clamp(1.0, 4.0);
    let px = |logical: f64| -> i32 { (logical * s).round() as i32 };

    let mut zones = Vec::with_capacity(12);
    let brand_left = px(6.0);
    let brand_right = brand_left + px(24.0);
    let mut left_cursor = brand_right + px(2.0);

    let menu_specs = [
        (TitleBarMenuKind::PipFit, 48.0),
        (TitleBarMenuKind::View, 44.0),
        (TitleBarMenuKind::Media, 50.0),
        (TitleBarMenuKind::Settings, 60.0),
    ];

    for (kind, lw) in menu_specs {
        let w = px(lw);
        zones.push(HitZone {
            left: left_cursor,
            top: px(3.0),
            right: left_cursor + w,
            bottom: height - px(3.0),
            target: HitTarget::Menu(kind),
        });
        left_cursor += w + px(2.0);
    }

    // Right side: window controls
    let win_btn_w = px(44.0);
    let mut right_cursor = width;

    let close_left = right_cursor - win_btn_w;
    zones.push(HitZone {
        left: close_left,
        top: 0,
        right: right_cursor,
        bottom: height,
        target: HitTarget::Close,
    });
    right_cursor = close_left;

    let max_left = right_cursor - win_btn_w;
    zones.push(HitZone {
        left: max_left,
        top: 0,
        right: right_cursor,
        bottom: height,
        target: HitTarget::MaxRestore,
    });
    right_cursor = max_left;

    let min_left = right_cursor - win_btn_w;
    zones.push(HitZone {
        left: min_left,
        top: 0,
        right: right_cursor,
        bottom: height,
        target: HitTarget::Minimize,
    });
    right_cursor = min_left;

    // Browser navigation buttons (`←`, `→`, `↻`) immediately follow `Settings` when space permits.
    let nav_btn_w = px(26.0);
    let nav_gap = px(2.0);
    let nav_total_w = px(12.0) + (nav_btn_w * 3) + (nav_gap * 2);
    let mut nav_divider_x = None;
    if right_cursor - left_cursor >= nav_total_w + px(8.0) {
        let div_x = left_cursor + px(4.0);
        nav_divider_x = Some(div_x);
        left_cursor = div_x + px(8.0);
        for target in [HitTarget::NavBack, HitTarget::NavForward, HitTarget::NavReload] {
            zones.push(HitZone {
                left: left_cursor,
                top: px(4.0),
                right: left_cursor + nav_btn_w,
                bottom: height - px(4.0),
                target,
            });
            left_cursor += nav_btn_w + nav_gap;
        }
    }

    // Quick-toggle icon buttons fit cleanly if there is sufficient room alongside the menu items.
    let toggle_specs = [
        (HitTarget::ToggleOverlay, 28.0),
        (HitTarget::ToggleCompact, 28.0),
        (HitTarget::TogglePin, 28.0),
        (HitTarget::ToggleGaming, 28.0),
    ];
    let toggles_total_w: i32 = toggle_specs.iter().map(|&(_, lw)| px(lw) + px(3.0)).sum::<i32>() + px(14.0);
    let min_gap = px(20.0);

    let mut divider_x = None;
    if right_cursor - left_cursor >= toggles_total_w + min_gap {
        let div_x = right_cursor - px(6.0);
        divider_x = Some(div_x);
        right_cursor = div_x - px(6.0);

        for (target, lw) in toggle_specs {
            let w = px(lw);
            let left = right_cursor - w;
            zones.push(HitZone {
                left,
                top: px(4.0),
                right: right_cursor,
                bottom: height - px(4.0),
                target,
            });
            right_cursor = left - px(3.0);
        }
    }

    TitleBarLayout {
        width,
        height,
        brand_left,
        brand_right,
        zones,
        nav_divider_x,
        divider_x,
        title_left: left_cursor,
        title_right: right_cursor.max(left_cursor),
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::{Arc, Once};

    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        Arc, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
        CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect,
        GetStockObject, InvalidateRect, LineTo, MoveToEx, Polygon, Rectangle, RoundRect,
        SelectObject, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
        DEFAULT_CHARSET, DEFAULT_PITCH, DT_CENTER, DT_END_ELLIPSIS, DT_SINGLELINE, DT_VCENTER,
        FF_DONTCARE, FW_MEDIUM, NULL_BRUSH, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
        PS_SOLID, SRCCOPY, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetWindowLongPtrW,
        LoadCursorW, RegisterClassExW, SendMessageW, SetCursor, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, CREATESTRUCTW, CS_DBLCLKS, GWLP_USERDATA, HTCAPTION, HWND_TOP, IDC_ARROW,
        SIZE_MINIMIZED, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, WINDOW_EX_STYLE,
        WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
        WM_NCCREATE, WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_PAINT, WM_SETCURSOR, WM_SIZE, WNDCLASSEXW,
        WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
    };

    use super::{
        compute_titlebar_layout, HitTarget, TitleBarAction, TitleBarLayout, TitleBarMenuKind,
        TitleBarStateSnapshot, TITLEBAR_LOGICAL_HEIGHT,
    };

    const CLASS_NAME: PCWSTR = w!("PipFitTitleBarClass");
    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
    const SUBCLASS_ID: usize = 0x5049_5046;
    static REGISTER_CLASS: Once = Once::new();

    type ActionCallback = Box<dyn Fn(TitleBarAction) + Send + Sync>;

    struct TitleBarData {
        owner_hwnd: isize,
        controller: ICoreWebView2Controller,
        state: TitleBarStateSnapshot,
        scale_factor: f64,
        hover_target: Option<HitTarget>,
        tracking_leave: bool,
        callback: ActionCallback,
    }

    struct HostSubclassData {
        controller: ICoreWebView2Controller,
        bar_hwnd: HWND,
        bar_height: Arc<AtomicI32>,
    }

    fn ensure_class_registered() {
        REGISTER_CLASS.call_once(|| unsafe {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(titlebar_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }

    pub fn attach_titlebar(
        owner_hwnd: HWND,
        controller: ICoreWebView2Controller,
        initial_state: TitleBarStateSnapshot,
        scale_factor: f64,
        bar_height: Arc<AtomicI32>,
        callback: ActionCallback,
    ) -> Option<HWND> {
        ensure_class_registered();
        let hinstance = unsafe { GetModuleHandleW(None) }.unwrap_or_default();

        let boxed_bar = Box::new(TitleBarData {
            owner_hwnd: owner_hwnd.0 as isize,
            controller: controller.clone(),
            state: initial_state,
            scale_factor,
            hover_target: None,
            tracking_leave: false,
            callback,
        });
        let bar_ptr = Box::into_raw(boxed_bar);

        let bar_hwnd = match unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS_NAME,
                w!("PipFit TitleBar"),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                1280,
                32,
                Some(owner_hwnd),
                None,
                Some(hinstance.into()),
                Some(bar_ptr as *const c_void),
            )
        } {
            Ok(h) if !h.0.is_null() => h,
            _ => {
                unsafe { drop(Box::from_raw(bar_ptr)) };
                return None;
            }
        };

        let subclass_data = Box::new(HostSubclassData {
            controller,
            bar_hwnd,
            bar_height: Arc::clone(&bar_height),
        });
        let sub_ptr = Box::into_raw(subclass_data);
        let installed = unsafe {
            SetWindowSubclass(
                owner_hwnd,
                Some(host_subclass_proc),
                SUBCLASS_ID,
                sub_ptr as usize,
            )
        };
        if !installed.as_bool() {
            unsafe { drop(Box::from_raw(sub_ptr)) };
        }

        update_titlebar(bar_hwnd, owner_hwnd, initial_state, scale_factor, &bar_height);
        Some(bar_hwnd)
    }

    pub fn update_titlebar(
        bar_hwnd: HWND,
        owner_hwnd: HWND,
        state: TitleBarStateSnapshot,
        scale_factor: f64,
        bar_height: &AtomicI32,
    ) {
        if bar_hwnd.0.is_null() {
            return;
        }

        let scale = scale_factor.clamp(1.0, 4.0);
        let h_bar = if state.visible {
            (TITLEBAR_LOGICAL_HEIGHT * scale).round() as i32
        } else {
            0
        };
        bar_height.store(h_bar, Ordering::Release);

        unsafe {
            let ptr = GetWindowLongPtrW(bar_hwnd, GWLP_USERDATA) as *mut TitleBarData;
            if !ptr.is_null() {
                (*ptr).state = state;
                (*ptr).scale_factor = scale;
                apply_host_layout(owner_hwnd, bar_hwnd, &(*ptr).controller, h_bar);
            }
        }
    }

    pub fn refresh_visual_state(
        bar_hwnd: HWND,
        state: TitleBarStateSnapshot,
        scale_factor: f64,
    ) {
        if bar_hwnd.0.is_null() {
            return;
        }
        let scale = scale_factor.clamp(1.0, 4.0);
        unsafe {
            let ptr = GetWindowLongPtrW(bar_hwnd, GWLP_USERDATA) as *mut TitleBarData;
            if !ptr.is_null() {
                (*ptr).state = state;
                (*ptr).scale_factor = scale;
                let _ = InvalidateRect(Some(bar_hwnd), None, false);
            }
        }
    }

    unsafe fn apply_host_layout(
        owner_hwnd: HWND,
        bar_hwnd: HWND,
        controller: &ICoreWebView2Controller,
        top_offset: i32,
    ) {
        let mut client = RECT::default();
        if GetClientRect(owner_hwnd, &mut client).is_err() {
            return;
        }
        let w = (client.right - client.left).max(0);
        let h = (client.bottom - client.top).max(0);
        let top = top_offset.clamp(0, h);
        let wv_h = (h - top).max(0);

        if top > 0 {
            let _ = SetWindowPos(
                bar_hwnd,
                Some(HWND_TOP),
                0,
                0,
                w,
                top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(bar_hwnd), None, false);
        } else {
            let _ = ShowWindow(bar_hwnd, SW_HIDE);
        }

        let mut wv_hwnd = HWND::default();
        if controller.ParentWindow(&mut wv_hwnd).is_ok() && !wv_hwnd.0.is_null() {
            let _ = SetWindowPos(
                wv_hwnd,
                None,
                0,
                top,
                w,
                wv_h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        let _ = controller.SetBounds(RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: wv_h,
        });
    }

    pub fn destroy_titlebar(hwnd: HWND) {
        if !hwnd.0.is_null() {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    unsafe extern "system" fn host_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        let res = DefSubclassProc(hwnd, msg, wparam, lparam);
        let data_ptr = dw_ref_data as *mut HostSubclassData;

        match msg {
            WM_SIZE if wparam.0 != SIZE_MINIMIZED as usize && !data_ptr.is_null() => {
                let data = &*data_ptr;
                let top_offset = data.bar_height.load(Ordering::Acquire);
                apply_host_layout(hwnd, data.bar_hwnd, &data.controller, top_offset);
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(host_subclass_proc), uid_subclass);
                if !data_ptr.is_null() {
                    drop(Box::from_raw(data_ptr));
                }
            }
            _ => {}
        }

        res
    }

    unsafe extern "system" fn titlebar_wnd_proc(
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
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TitleBarData;
                if !ptr.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(ptr));
                }
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_SETCURSOR => {
                if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
                    SetCursor(Some(cursor));
                }
                LRESULT(1)
            }
            WM_MOUSEMOVE => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TitleBarData;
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
                    let _ = GetClientRect(hwnd, &mut rc);
                    let layout = compute_titlebar_layout(rc.right, rc.bottom, data.scale_factor);
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let hit = hit_test(&layout, x, y);
                    let next_hover = if hit == HitTarget::DragCaption {
                        None
                    } else {
                        Some(hit)
                    };
                    if data.hover_target != next_hover {
                        data.hover_target = next_hover;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE_MSG => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TitleBarData;
                if !ptr.is_null() {
                    let data = &mut *ptr;
                    data.tracking_leave = false;
                    if data.hover_target.is_some() {
                        data.hover_target = None;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TitleBarData;
                if !ptr.is_null() {
                    let data = &*ptr;
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let layout = compute_titlebar_layout(rc.right, rc.bottom, data.scale_factor);
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    if hit_test(&layout, x, y) == HitTarget::DragCaption {
                        (data.callback)(TitleBarAction::ToggleMaximize);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TitleBarData;
                if !ptr.is_null() {
                    let data = &*ptr;
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let layout = compute_titlebar_layout(rc.right, rc.bottom, data.scale_factor);
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    let target = hit_test(&layout, x, y);

                    if target == HitTarget::DragCaption {
                        let _ = ReleaseCapture();
                        let owner = HWND(data.owner_hwnd as *mut c_void);
                        let _ = SendMessageW(
                            owner,
                            WM_NCLBUTTONDOWN,
                            Some(WPARAM(HTCAPTION as usize)),
                            Some(LPARAM(0)),
                        );
                    } else if let HitTarget::Menu(kind) = target {
                        if let Some(zone) = layout.zones.iter().find(|z| z.target == target) {
                            (data.callback)(TitleBarAction::OpenSubmenu {
                                kind,
                                anchor_x: zone.left,
                                anchor_y: layout.height,
                            });
                        }
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TitleBarData;
                if !ptr.is_null() {
                    let data = &*ptr;
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let layout = compute_titlebar_layout(rc.right, rc.bottom, data.scale_factor);
                    let x = (lparam.0 & 0xFFFF) as i16 as i32;
                    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                    match hit_test(&layout, x, y) {
                        HitTarget::NavBack => {
                            if data.state.can_go_back {
                                (data.callback)(TitleBarAction::GoBack);
                            }
                        }
                        HitTarget::NavForward => {
                            if data.state.can_go_forward {
                                (data.callback)(TitleBarAction::GoForward);
                            }
                        }
                        HitTarget::NavReload => (data.callback)(TitleBarAction::Reload),
                        HitTarget::ToggleGaming => (data.callback)(TitleBarAction::ToggleGamingMode),
                        HitTarget::TogglePin => (data.callback)(TitleBarAction::ToggleAlwaysOnTop),
                        HitTarget::ToggleCompact => {
                            (data.callback)(TitleBarAction::ToggleCompactMode)
                        }
                        HitTarget::ToggleOverlay => {
                            (data.callback)(TitleBarAction::ToggleClickThrough)
                        }
                        HitTarget::Minimize => (data.callback)(TitleBarAction::Minimize),
                        HitTarget::MaxRestore => (data.callback)(TitleBarAction::ToggleMaximize),
                        HitTarget::Close => (data.callback)(TitleBarAction::Close),
                        HitTarget::Menu(_) | HitTarget::DragCaption => {}
                    }
                }
                LRESULT(0)
            }
            WM_PAINT => {
                paint_titlebar(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn hit_test(layout: &TitleBarLayout, x: i32, y: i32) -> HitTarget {
        for zone in &layout.zones {
            if zone.contains(x, y) {
                return zone.target;
            }
        }
        HitTarget::DragCaption
    }

    fn hover_caption_label(
        hover: Option<HitTarget>,
        state: TitleBarStateSnapshot,
    ) -> Option<&'static str> {
        match hover? {
            HitTarget::ToggleGaming => Some("Gaming Mode"),
            HitTarget::TogglePin => Some("Always on Top"),
            HitTarget::ToggleCompact => Some("Borderless Compact"),
            HitTarget::ToggleOverlay => Some("Click-Through Overlay"),
            HitTarget::NavBack if state.can_go_back => Some("Back"),
            HitTarget::NavForward if state.can_go_forward => Some("Forward"),
            HitTarget::NavReload => Some("Reload"),
            _ => None,
        }
    }

    fn encode_utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    unsafe fn paint_titlebar(hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.is_invalid() {
            return;
        }

        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let w = rc.right.max(1);
        let h = rc.bottom.max(1);

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TitleBarData;
        let (state, scale, hover) = if !ptr.is_null() {
            let d = &*ptr;
            (d.state, d.scale_factor, d.hover_target)
        } else {
            (
                TitleBarStateSnapshot {
                    visible: true,
                    gaming_mode: false,
                    always_on_top: false,
                    compact_mode: false,
                    click_through: false,
                    maximized: false,
                    can_go_back: false,
                    can_go_forward: false,
                },
                1.0,
                None,
            )
        };

        let mem_dc = CreateCompatibleDC(Some(hdc));
        let mem_bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem_dc, mem_bmp.into());

        // Colors (COLORREF is 0x00BBGGRR)
        let bg_brush = CreateSolidBrush(COLORREF(0x001D_1818)); // #18181D
        let hover_brush = CreateSolidBrush(COLORREF(0x0036_2A2A)); // #2A2A36
        let pill_active_brush = CreateSolidBrush(COLORREF(0x007E_4C2B)); // #2B4C7E
        let overlay_active_brush = CreateSolidBrush(COLORREF(0x0036_2C6E)); // #6E2C36
        let close_hover_brush = CreateSolidBrush(COLORREF(0x001C_2BC4)); // #C42B1C
        let brand_bg_brush = CreateSolidBrush(COLORREF(0x0044_44EF)); // #EF4444
        let hairline_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0034_2A2A)); // #2A2A34
        let icon_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00E4_E0E0));
        let disabled_icon_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0066_5A5A));
        let pill_border_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0048_3A3A));

        FillRect(mem_dc, &rc, bg_brush);

        let layout = compute_titlebar_layout(w, h, scale);
        let s = scale.clamp(1.0, 4.0);

        // Brand badge + red play triangle
        let badge_pad = (6.0 * s).round() as i32;
        let badge_rc = RECT {
            left: layout.brand_left + (2.0 * s).round() as i32,
            top: badge_pad,
            right: layout.brand_right - (2.0 * s).round() as i32,
            bottom: h - badge_pad,
        };
        let null_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0044_44EF));
        let old_pen = SelectObject(mem_dc, null_pen.into());
        let old_brush = SelectObject(mem_dc, brand_bg_brush.into());
        let _ = RoundRect(
            mem_dc,
            badge_rc.left,
            badge_rc.top,
            badge_rc.right,
            badge_rc.bottom,
            (5.0 * s).round() as i32,
            (5.0 * s).round() as i32,
        );
        let white_brush = CreateSolidBrush(COLORREF(0x00FF_FFFF));
        let white_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00FF_FFFF));
        let _ = SelectObject(mem_dc, white_brush.into());
        let _ = SelectObject(mem_dc, white_pen.into());
        let cx = (badge_rc.left + badge_rc.right) / 2;
        let cy = (badge_rc.top + badge_rc.bottom) / 2;
        let dx = (3.5 * s).round() as i32;
        let dy = (4.0 * s).round() as i32;
        let tri = [
            POINT {
                x: cx - dx + 1,
                y: cy - dy,
            },
            POINT {
                x: cx - dx + 1,
                y: cy + dy,
            },
            POINT {
                x: cx + dx + 1,
                y: cy,
            },
        ];
        let _ = Polygon(mem_dc, &tri);
        let _ = DeleteObject(white_brush.into());
        let _ = DeleteObject(white_pen.into());
        let _ = DeleteObject(null_pen.into());

        // Fonts
        let font_px = -((12.5 * s).round() as i32).max(11);
        let font_regular = CreateFontW(
            font_px,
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

        let old_font = SelectObject(mem_dc, font_regular.into());
        SetBkMode(mem_dc, TRANSPARENT);

        for zone in &layout.zones {
            let is_hovered = hover == Some(zone.target);
            let is_active = match zone.target {
                HitTarget::ToggleGaming => state.gaming_mode,
                HitTarget::TogglePin => state.always_on_top,
                HitTarget::ToggleCompact => state.compact_mode,
                HitTarget::ToggleOverlay => state.click_through,
                _ => false,
            };

            let mut zrc = RECT {
                left: zone.left,
                top: zone.top,
                right: zone.right,
                bottom: zone.bottom,
            };

            match zone.target {
                HitTarget::Menu(kind) => {
                    if is_hovered {
                        let _ = SelectObject(mem_dc, hover_brush.into());
                        let _ = SelectObject(mem_dc, hairline_pen.into());
                        let _ = RoundRect(
                            mem_dc,
                            zrc.left,
                            zrc.top,
                            zrc.right,
                            zrc.bottom,
                            (5.0 * s).round() as i32,
                            (5.0 * s).round() as i32,
                        );
                    }
                    let label = match kind {
                        TitleBarMenuKind::PipFit => "PipFit",
                        TitleBarMenuKind::View => "View",
                        TitleBarMenuKind::Media => "Media",
                        TitleBarMenuKind::Settings => "Settings",
                    };
                    let _ = SelectObject(mem_dc, font_regular.into());
                    SetTextColor(
                        mem_dc,
                        COLORREF(if is_hovered { 0x00FF_FFFF } else { 0x00D8_D0D0 }),
                    );
                    let mut buf = encode_utf16(label);
                    DrawTextW(mem_dc, &mut buf, &mut zrc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                }
                HitTarget::NavBack | HitTarget::NavForward | HitTarget::NavReload => {
                    let enabled = match zone.target {
                        HitTarget::NavBack => state.can_go_back,
                        HitTarget::NavForward => state.can_go_forward,
                        HitTarget::NavReload => true,
                        _ => false,
                    };
                    if enabled && is_hovered {
                        let _ = SelectObject(mem_dc, hover_brush.into());
                        let _ = SelectObject(mem_dc, hairline_pen.into());
                        let _ = RoundRect(
                            mem_dc,
                            zrc.left,
                            zrc.top,
                            zrc.right,
                            zrc.bottom,
                            (5.0 * s).round() as i32,
                            (5.0 * s).round() as i32,
                        );
                    }
                    let pen = if enabled { icon_pen } else { disabled_icon_pen };
                    let _ = SelectObject(mem_dc, pen.into());
                    let _ = SelectObject(mem_dc, GetStockObject(NULL_BRUSH));
                    let ix = (zrc.left + zrc.right) / 2;
                    let iy = (zrc.top + zrc.bottom) / 2;
                    let aw = (5.0 * s).round().max(4.0) as i32;
                    let ah = (3.5 * s).round().max(3.0) as i32;

                    match zone.target {
                        HitTarget::NavBack => {
                            let _ = MoveToEx(mem_dc, ix - aw, iy, None);
                            let _ = LineTo(mem_dc, ix + aw + 1, iy);
                            let _ = MoveToEx(mem_dc, ix - aw + ah, iy - ah, None);
                            let _ = LineTo(mem_dc, ix - aw, iy);
                            let _ = LineTo(mem_dc, ix - aw + ah + 1, iy + ah + 1);
                        }
                        HitTarget::NavForward => {
                            let _ = MoveToEx(mem_dc, ix - aw, iy, None);
                            let _ = LineTo(mem_dc, ix + aw + 1, iy);
                            let _ = MoveToEx(mem_dc, ix + aw - ah, iy - ah, None);
                            let _ = LineTo(mem_dc, ix + aw, iy);
                            let _ = LineTo(mem_dc, ix + aw - ah - 1, iy + ah + 1);
                        }
                        HitTarget::NavReload => {
                            let r = (5.0 * s).round().max(4.0) as i32;
                            let d = (r * 7) / 10;
                            let tip_x = ix + d;
                            let tip_y = iy - d;
                            let _ = Arc(
                                mem_dc,
                                ix - r,
                                iy - r,
                                ix + r + 1,
                                iy + r + 1,
                                tip_x,
                                tip_y,
                                ix + r,
                                iy + (r / 3).max(1),
                            );
                            let barb = (3.0 * s).round().max(2.0) as i32;
                            let _ = MoveToEx(mem_dc, tip_x, tip_y, None);
                            let _ = LineTo(mem_dc, tip_x - barb - 1, tip_y);
                            let _ = MoveToEx(mem_dc, tip_x, tip_y, None);
                            let _ = LineTo(mem_dc, tip_x, tip_y - barb - 1);
                        }
                        _ => {}
                    }
                }
                HitTarget::ToggleGaming
                | HitTarget::TogglePin
                | HitTarget::ToggleCompact
                | HitTarget::ToggleOverlay => {
                    let fill_brush = if is_active {
                        if zone.target == HitTarget::ToggleOverlay {
                            overlay_active_brush
                        } else {
                            pill_active_brush
                        }
                    } else if is_hovered {
                        hover_brush
                    } else {
                        bg_brush
                    };
                    let _ = SelectObject(mem_dc, fill_brush.into());
                    let _ = SelectObject(mem_dc, pill_border_pen.into());
                    let _ = RoundRect(
                        mem_dc,
                        zrc.left,
                        zrc.top,
                        zrc.right,
                        zrc.bottom,
                        (6.0 * s).round() as i32,
                        (6.0 * s).round() as i32,
                    );
                    let active_pen_color = if is_active || is_hovered {
                        icon_pen
                    } else {
                        disabled_icon_pen
                    };
                    let _ = SelectObject(mem_dc, active_pen_color.into());
                    let _ = SelectObject(mem_dc, GetStockObject(NULL_BRUSH));
                    let ix = (zrc.left + zrc.right) / 2;
                    let iy = (zrc.top + zrc.bottom) / 2;

                    match zone.target {
                        HitTarget::ToggleGaming => {
                            // Crisp lightning bolt icon
                            let rw = (4.0 * s).round().max(3.0) as i32;
                            let rh = (6.0 * s).round().max(5.0) as i32;
                            let bolt = [
                                POINT { x: ix + (1.0 * s).round() as i32, y: iy - rh },
                                POINT { x: ix - rw, y: iy + (1.0 * s).round() as i32 },
                                POINT { x: ix, y: iy + (1.0 * s).round() as i32 },
                                POINT { x: ix - (1.0 * s).round() as i32, y: iy + rh },
                                POINT { x: ix + rw, y: iy - (1.0 * s).round() as i32 },
                                POINT { x: ix, y: iy - (1.0 * s).round() as i32 },
                            ];
                            let _ = Polygon(mem_dc, &bolt);
                        }
                        HitTarget::TogglePin => {
                            // Pushpin icon
                            let cap = (3.5 * s).round().max(3.0) as i32;
                            let flare = (4.5 * s).round().max(4.0) as i32;
                            let top_y = iy - (5.0 * s).round().max(4.0) as i32;
                            let collar_y = iy + (1.0 * s).round() as i32;
                            let tip_y = iy + (6.0 * s).round().max(5.0) as i32;
                            let _ = MoveToEx(mem_dc, ix - cap, top_y, None);
                            let _ = LineTo(mem_dc, ix + cap + 1, top_y);
                            let _ = MoveToEx(mem_dc, ix - (2.0 * s).round() as i32, top_y, None);
                            let _ = LineTo(mem_dc, ix - (2.0 * s).round() as i32, collar_y);
                            let _ = MoveToEx(mem_dc, ix + (2.0 * s).round() as i32, top_y, None);
                            let _ = LineTo(mem_dc, ix + (2.0 * s).round() as i32, collar_y);
                            let _ = MoveToEx(mem_dc, ix - flare, collar_y, None);
                            let _ = LineTo(mem_dc, ix + flare + 1, collar_y);
                            let _ = MoveToEx(mem_dc, ix, collar_y, None);
                            let _ = LineTo(mem_dc, ix, tip_y + 1);
                        }
                        HitTarget::ToggleCompact => {
                            // Picture-in-Picture / Compact video frame icon
                            let aw = (6.0 * s).round().max(5.0) as i32;
                            let ah = (4.5 * s).round().max(4.0) as i32;
                            let _ = Rectangle(mem_dc, ix - aw, iy - ah, ix + aw + 1, iy + ah + 1);
                            let pip_brush = CreateSolidBrush(COLORREF(if is_active || is_hovered {
                                0x00E4_E0E0
                            } else {
                                0x0088_7C7C
                            }));
                            let _ = SelectObject(mem_dc, pip_brush.into());
                            let _ = Rectangle(mem_dc, ix, iy, ix + aw - 1, iy + ah - 1);
                            let _ = SelectObject(mem_dc, GetStockObject(NULL_BRUSH));
                            let _ = DeleteObject(pip_brush.into());
                        }
                        HitTarget::ToggleOverlay => {
                            // Overlapping ghost layers icon (Click-Through Overlay)
                            let r = (5.5 * s).round().max(4.0) as i32;
                            let off = (2.0 * s).round().max(2.0) as i32;
                            let _ = Rectangle(mem_dc, ix - r, iy - r, ix + r - off, iy + r - off);
                            let _ = SelectObject(mem_dc, fill_brush.into());
                            let _ = Rectangle(
                                mem_dc,
                                ix - r + off + 1,
                                iy - r + off + 1,
                                ix + r + 1,
                                iy + r + 1,
                            );
                        }
                        _ => {}
                    }
                }
                HitTarget::Minimize | HitTarget::MaxRestore | HitTarget::Close => {
                    if is_hovered {
                        let brush = if zone.target == HitTarget::Close {
                            close_hover_brush
                        } else {
                            hover_brush
                        };
                        FillRect(mem_dc, &zrc, brush);
                    }
                    let _ = SelectObject(mem_dc, icon_pen.into());
                    let _ = SelectObject(mem_dc, GetStockObject(NULL_BRUSH));
                    let ix = (zrc.left + zrc.right) / 2;
                    let iy = (zrc.top + zrc.bottom) / 2;
                    let r = (4.5 * s).round() as i32;

                    match zone.target {
                        HitTarget::Minimize => {
                            let _ = MoveToEx(mem_dc, ix - r, iy, None);
                            let _ = LineTo(mem_dc, ix + r + 1, iy);
                        }
                        HitTarget::MaxRestore => {
                            if state.maximized {
                                let off = (2.0 * s).round() as i32;
                                let _ = Rectangle(
                                    mem_dc,
                                    ix - r + off,
                                    iy - r,
                                    ix + r + off,
                                    iy + r - off,
                                );
                                let _ = Rectangle(
                                    mem_dc,
                                    ix - r,
                                    iy - r + off,
                                    ix + r - off,
                                    iy + r,
                                );
                            } else {
                                let _ = Rectangle(mem_dc, ix - r, iy - r, ix + r + 1, iy + r + 1);
                            }
                        }
                        HitTarget::Close => {
                            let _ = MoveToEx(mem_dc, ix - r, iy - r, None);
                            let _ = LineTo(mem_dc, ix + r + 1, iy + r + 1);
                            let _ = MoveToEx(mem_dc, ix + r, iy - r, None);
                            let _ = LineTo(mem_dc, ix - r - 1, iy + r + 1);
                        }
                        _ => {}
                    }
                }
                HitTarget::DragCaption => {}
            }
        }

        // Divider between menus and browser navigation icons
        if let Some(ndx) = layout.nav_divider_x {
            let _ = SelectObject(mem_dc, hairline_pen.into());
            let _ = MoveToEx(mem_dc, ndx, (7.0 * s).round() as i32, None);
            let _ = LineTo(mem_dc, ndx, h - (7.0 * s).round() as i32);
        }

        // Divider between quick toggles and window controls
        if let Some(dx) = layout.divider_x {
            let _ = SelectObject(mem_dc, hairline_pen.into());
            let _ = MoveToEx(mem_dc, dx, (7.0 * s).round() as i32, None);
            let _ = LineTo(mem_dc, dx, h - (7.0 * s).round() as i32);
        }

        // Center title text (or instant icon hover hint)
        if layout.title_right - layout.title_left > (60.0 * s) as i32 {
            let title = hover_caption_label(hover, state).unwrap_or(if state.gaming_mode {
                "PipFit — Gaming Mode"
            } else {
                "PipFit"
            });
            let _ = SelectObject(mem_dc, font_regular.into());
            SetTextColor(mem_dc, COLORREF(0x00A8_9E9E));
            let mut title_rc = RECT {
                left: layout.title_left,
                top: 0,
                right: layout.title_right,
                bottom: h,
            };
            let mut buf = encode_utf16(title);
            DrawTextW(
                mem_dc,
                &mut buf,
                &mut title_rc,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        // Bottom hairline border
        let _ = SelectObject(mem_dc, hairline_pen.into());
        let _ = MoveToEx(mem_dc, 0, h - 1, None);
        let _ = LineTo(mem_dc, w, h - 1);

        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem_dc), 0, 0, SRCCOPY);

        let _ = SelectObject(mem_dc, old_font);
        let _ = SelectObject(mem_dc, old_pen);
        let _ = SelectObject(mem_dc, old_brush);
        let _ = SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(font_regular.into());
        let _ = DeleteObject(bg_brush.into());
        let _ = DeleteObject(hover_brush.into());
        let _ = DeleteObject(pill_active_brush.into());
        let _ = DeleteObject(overlay_active_brush.into());
        let _ = DeleteObject(close_hover_brush.into());
        let _ = DeleteObject(brand_bg_brush.into());
        let _ = DeleteObject(hairline_pen.into());
        let _ = DeleteObject(icon_pen.into());
        let _ = DeleteObject(disabled_icon_pen.into());
        let _ = DeleteObject(pill_border_pen.into());
        let _ = DeleteObject(mem_bmp.into());
        let _ = DeleteDC(mem_dc);

        let _ = EndPaint(hwnd, &ps);
    }
}

/// Thread-safe handle to the Antigravity-style single-row Win32 integrated titlebar.
pub struct TitleBar {
    hwnd: AtomicIsize,
    bar_height: std::sync::Arc<AtomicI32>,
}

impl Default for TitleBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TitleBar {
    pub fn new() -> Self {
        Self {
            hwnd: AtomicIsize::new(0),
            bar_height: std::sync::Arc::new(AtomicI32::new(0)),
        }
    }

    #[cfg(windows)]
    pub fn attach(
        &self,
        owner_hwnd: windows::Win32::Foundation::HWND,
        controller: webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
        initial_state: TitleBarStateSnapshot,
        scale_factor: f64,
        on_action: impl Fn(TitleBarAction) + Send + Sync + 'static,
    ) {
        let old = self.hwnd.swap(0, Ordering::AcqRel);
        if old != 0 {
            platform::destroy_titlebar(windows::Win32::Foundation::HWND(old as *mut std::ffi::c_void));
        }

        if let Some(created) = platform::attach_titlebar(
            owner_hwnd,
            controller,
            initial_state,
            scale_factor,
            std::sync::Arc::clone(&self.bar_height),
            Box::new(on_action),
        ) {
            self.hwnd.store(created.0 as isize, Ordering::Release);
        }
    }

    #[cfg(windows)]
    pub fn sync(
        &self,
        owner_hwnd: windows::Win32::Foundation::HWND,
        state: TitleBarStateSnapshot,
        scale_factor: f64,
    ) {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            let bar_hwnd = windows::Win32::Foundation::HWND(raw as *mut std::ffi::c_void);
            platform::update_titlebar(bar_hwnd, owner_hwnd, state, scale_factor, &self.bar_height);
        }
    }

    #[cfg(windows)]
    pub fn refresh_visual_state(&self, state: TitleBarStateSnapshot, scale_factor: f64) {
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            let bar_hwnd = windows::Win32::Foundation::HWND(raw as *mut std::ffi::c_void);
            platform::refresh_visual_state(bar_hwnd, state, scale_factor);
        }
    }
}

impl Drop for TitleBar {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            let raw = self.hwnd.swap(0, Ordering::AcqRel);
            if raw != 0 {
                platform::destroy_titlebar(windows::Win32::Foundation::HWND(
                    raw as *mut std::ffi::c_void,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_titlebar_layout, HitTarget, TitleBarMenuKind};

    #[test]
    fn normal_width_layout_has_non_overlapping_menus_toggles_and_window_controls() {
        let layout = compute_titlebar_layout(1280, 32, 1.0);
        assert!(layout.nav_divider_x.is_some());
        assert!(layout.divider_x.is_some());
        assert!(layout
            .zones
            .iter()
            .any(|z| z.target == HitTarget::Menu(TitleBarMenuKind::Settings)));
        assert!(layout.zones.iter().any(|z| z.target == HitTarget::NavBack));
        assert!(layout.zones.iter().any(|z| z.target == HitTarget::NavForward));
        assert!(layout.zones.iter().any(|z| z.target == HitTarget::NavReload));
        assert!(layout.zones.iter().any(|z| z.target == HitTarget::ToggleGaming));
        assert!(layout.zones.iter().any(|z| z.target == HitTarget::Close));
        assert!(layout.title_right > layout.title_left);

        for (i, a) in layout.zones.iter().enumerate() {
            for b in layout.zones.iter().skip(i + 1) {
                let overlaps_x = a.left < b.right && b.left < a.right;
                assert!(!overlaps_x, "titlebar zones {:?} and {:?} overlap", a.target, b.target);
            }
        }
    }

    #[test]
    fn narrow_width_hides_quick_toggles_without_collision() {
        let layout = compute_titlebar_layout(360, 32, 1.0);
        assert!(layout.nav_divider_x.is_none());
        assert!(layout.divider_x.is_none());
        assert!(!layout.zones.iter().any(|z| z.target == HitTarget::NavBack));
        assert!(!layout.zones.iter().any(|z| z.target == HitTarget::ToggleGaming));
        assert!(layout
            .zones
            .iter()
            .any(|z| z.target == HitTarget::Menu(TitleBarMenuKind::PipFit)));
        assert!(layout.zones.iter().any(|z| z.target == HitTarget::Close));
    }
}
