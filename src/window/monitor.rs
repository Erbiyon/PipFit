use crate::state::WindowBounds;

pub const MIN_WINDOW_WIDTH: u32 = 320;
pub const MIN_WINDOW_HEIGHT: u32 = 200;
const MIN_OVERLAP_WIDTH: i64 = 100;
const MIN_OVERLAP_HEIGHT: i64 = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Physical-pixel work area rectangle of an attached Windows display monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl MonitorRect {
    pub const fn right(&self) -> i64 {
        self.x as i64 + self.width as i64
    }

    pub const fn bottom(&self) -> i64 {
        self.y as i64 + self.height as i64
    }

    fn contains_point(&self, px: i64, py: i64) -> bool {
        px >= self.x as i64 && px < self.right() && py >= self.y as i64 && py < self.bottom()
    }

    fn overlap_dimensions(&self, bounds: WindowBounds) -> (i64, i64) {
        let b_left = bounds.x as i64;
        let b_top = bounds.y as i64;
        let b_right = b_left + bounds.width as i64;
        let b_bottom = b_top + bounds.height as i64;

        let overlap_w = (self.right().min(b_right) - (self.x as i64).max(b_left)).max(0);
        let overlap_h = (self.bottom().min(b_bottom) - (self.y as i64).max(b_top)).max(0);
        (overlap_w, overlap_h)
    }

    fn clamp_bounds(&self, bounds: WindowBounds) -> WindowBounds {
        let max_w = self.width.max(MIN_WINDOW_WIDTH);
        let max_h = self.height.max(MIN_WINDOW_HEIGHT);
        let width = bounds.width.clamp(MIN_WINDOW_WIDTH, max_w).min(self.width);
        let height = bounds.height.clamp(MIN_WINDOW_HEIGHT, max_h).min(self.height);

        let max_x = self.right() - width as i64;
        let max_y = self.bottom() - height as i64;
        let clamped_x = (bounds.x as i64).clamp(self.x as i64, max_x.max(self.x as i64));
        let clamped_y = (bounds.y as i64).clamp(self.y as i64, max_y.max(self.y as i64));

        WindowBounds {
            x: clamped_x as i32,
            y: clamped_y as i32,
            width,
            height,
        }
    }
}

/// Enumerates all active Windows display monitor work areas (`rcWork`) and returns
/// `(all_monitors, primary_monitor)` in physical pixels.
#[cfg(windows)]
pub fn enumerate_work_areas() -> (Vec<MonitorRect>, Option<MonitorRect>) {
    use std::mem::size_of;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };

    const MONITORINFOF_PRIMARY_FLAG: u32 = 1;

    struct EnumState {
        monitors: Vec<MonitorRect>,
        primary: Option<MonitorRect>,
    }

    unsafe extern "system" fn enum_proc(
        hmonitor: HMONITOR,
        _hdc: HDC,
        _lprect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut EnumState) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };

        if unsafe { GetMonitorInfoW(hmonitor, &mut info) }.as_bool() {
            let work = info.rcWork;
            let width = (work.right - work.left).max(0) as u32;
            let height = (work.bottom - work.top).max(0) as u32;
            if width > 0 && height > 0 {
                let rect = MonitorRect {
                    x: work.left,
                    y: work.top,
                    width,
                    height,
                };
                if (info.dwFlags & MONITORINFOF_PRIMARY_FLAG) != 0 {
                    state.primary = Some(rect);
                }
                state.monitors.push(rect);
            }
        }
        BOOL(1)
    }

    let mut state = EnumState {
        monitors: Vec::new(),
        primary: None,
    };

    // SAFETY: `enum_proc` only mutates `state` via a valid stack pointer for the duration
    // of the synchronous `EnumDisplayMonitors` call.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_proc),
            LPARAM(&mut state as *mut EnumState as isize),
        );
    }

    if state.primary.is_none() {
        state.primary = state.monitors.first().copied();
    }

    (state.monitors, state.primary)
}

#[cfg(not(windows))]
pub fn enumerate_work_areas() -> (Vec<MonitorRect>, Option<MonitorRect>) {
    (Vec::new(), None)
}

/// Validates saved window bounds against currently attached monitor work areas.
///
/// - Enforces minimum dimensions (`320x200`).
/// - Preserves placement on any connected secondary monitor (including negative coordinates)
///   when there is sufficient visible overlap or the window center lies on that monitor.
/// - Clamps oversized windows to the target monitor's work area.
/// - Falls back cleanly onto the primary monitor if a secondary display was disconnected.
pub fn validate_bounds_for_monitors(
    saved: WindowBounds,
    monitors: &[MonitorRect],
    primary: Option<MonitorRect>,
) -> WindowBounds {
    let sanitized = WindowBounds {
        x: saved.x,
        y: saved.y,
        width: saved.width.max(MIN_WINDOW_WIDTH),
        height: saved.height.max(MIN_WINDOW_HEIGHT),
    };

    if monitors.is_empty() && primary.is_none() {
        return sanitized;
    }

    let center_x = sanitized.x as i64 + (sanitized.width as i64 / 2);
    let center_y = sanitized.y as i64 + (sanitized.height as i64 / 2);

    // Prefer a monitor containing the window center or having >= 100x80 visible overlap.
    let best_monitor = monitors
        .iter()
        .copied()
        .find(|m| m.contains_point(center_x, center_y))
        .or_else(|| {
            monitors
                .iter()
                .copied()
                .filter_map(|m| {
                    let (ow, oh) = m.overlap_dimensions(sanitized);
                    if ow >= MIN_OVERLAP_WIDTH && oh >= MIN_OVERLAP_HEIGHT {
                        Some((m, ow * oh))
                    } else {
                        None
                    }
                })
                .max_by_key(|&(_, area)| area)
                .map(|(m, _)| m)
        });

    if let Some(target) = best_monitor {
        return target.clamp_bounds(sanitized);
    }

    // Disconnected monitor fallback: center or clamp onto primary monitor work area.
    if let Some(primary_rect) = primary.or_else(|| monitors.first().copied()) {
        let clamped_w = sanitized.width.min(primary_rect.width).max(MIN_WINDOW_WIDTH.min(primary_rect.width));
        let clamped_h = sanitized.height.min(primary_rect.height).max(MIN_WINDOW_HEIGHT.min(primary_rect.height));
        let fallback_x = primary_rect.x + ((primary_rect.width as i32 - clamped_w as i32) / 2).max(0);
        let fallback_y = primary_rect.y + ((primary_rect.height as i32 - clamped_h as i32) / 2).max(0);
        return primary_rect.clamp_bounds(WindowBounds {
            x: fallback_x,
            y: fallback_y,
            width: clamped_w,
            height: clamped_h,
        });
    }

    sanitized
}

/// Finds the monitor best matching `bounds` (center containment, then largest visible overlap,
/// falling back to `primary` or the first attached monitor).
pub fn monitor_for_bounds(
    bounds: WindowBounds,
    monitors: &[MonitorRect],
    primary: Option<MonitorRect>,
) -> Option<MonitorRect> {
    let center_x = bounds.x as i64 + (bounds.width as i64 / 2);
    let center_y = bounds.y as i64 + (bounds.height as i64 / 2);

    monitors
        .iter()
        .copied()
        .find(|m| m.contains_point(center_x, center_y))
        .or_else(|| {
            monitors
                .iter()
                .copied()
                .filter_map(|m| {
                    let (ow, oh) = m.overlap_dimensions(bounds);
                    if ow > 0 && oh > 0 {
                        Some((m, ow * oh))
                    } else {
                        None
                    }
                })
                .max_by_key(|&(_, area)| area)
                .map(|(m, _)| m)
        })
        .or(primary)
        .or_else(|| monitors.first().copied())
}

/// Computes physical-pixel bounds snapped cleanly into a corner of `work_area`,
/// reserving `top_clearance` on top corners so floating `CompactBar` stays flush above the window.
pub fn compute_corner_snap_bounds(
    current: WindowBounds,
    corner: SnapCorner,
    work_area: MonitorRect,
    margin: i32,
    top_clearance: i32,
) -> WindowBounds {
    let margin = margin.max(0);
    let top_pad = top_clearance.max(margin);

    let avail_w = (work_area.width as i64 - 2 * margin as i64).max(MIN_WINDOW_WIDTH as i64) as u32;
    let avail_h = (work_area.height as i64 - top_pad as i64 - margin as i64)
        .max(MIN_WINDOW_HEIGHT as i64) as u32;

    let width = current.width.clamp(MIN_WINDOW_WIDTH, avail_w).min(work_area.width);
    let height = current.height.clamp(MIN_WINDOW_HEIGHT, avail_h).min(work_area.height);

    let x = match corner {
        SnapCorner::TopLeft | SnapCorner::BottomLeft => (work_area.x as i64 + margin as i64)
            .min(work_area.right() - width as i64)
            .max(work_area.x as i64),
        SnapCorner::TopRight | SnapCorner::BottomRight => {
            (work_area.right() - width as i64 - margin as i64).max(work_area.x as i64)
        }
    };

    let y = match corner {
        SnapCorner::TopLeft | SnapCorner::TopRight => (work_area.y as i64 + top_pad as i64)
            .min(work_area.bottom() - height as i64)
            .max(work_area.y as i64),
        SnapCorner::BottomLeft | SnapCorner::BottomRight => {
            (work_area.bottom() - height as i64 - margin as i64).max(work_area.y as i64)
        }
    };

    WindowBounds {
        x: x as i32,
        y: y as i32,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dual_monitors() -> (Vec<MonitorRect>, Option<MonitorRect>) {
        let primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let left_secondary = MonitorRect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1040,
        };
        (vec![primary, left_secondary], Some(primary))
    }

    #[test]
    fn preserves_valid_bounds_on_left_secondary_monitor() {
        let (monitors, primary) = dual_monitors();
        let saved = WindowBounds {
            x: -1600,
            y: 120,
            width: 1280,
            height: 760,
        };

        let result = validate_bounds_for_monitors(saved, &monitors, primary);
        assert_eq!(result, saved);
    }

    #[test]
    fn falls_back_to_primary_when_secondary_monitor_disconnected() {
        let primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let saved_on_disconnected = WindowBounds {
            x: -1600,
            y: 120,
            width: 1280,
            height: 760,
        };

        let result = validate_bounds_for_monitors(saved_on_disconnected, &[primary], Some(primary));
        assert!(result.x >= primary.x);
        assert!(result.y >= primary.y);
        assert!(result.x as i64 + result.width as i64 <= primary.right());
        assert!(result.y as i64 + result.height as i64 <= primary.bottom());
        assert_eq!(result.width, 1280);
        assert_eq!(result.height, 760);
    }

    #[test]
    fn clamps_oversized_window_to_monitor_work_area() {
        let primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let oversized = WindowBounds {
            x: 500,
            y: 200,
            width: 3000,
            height: 2000,
        };

        let result = validate_bounds_for_monitors(oversized, &[primary], Some(primary));
        assert_eq!(result.width, 1920);
        assert_eq!(result.height, 1032);
        assert_eq!(result.x, 0);
        assert_eq!(result.y, 0);
    }

    #[test]
    fn enforces_minimum_window_dimensions() {
        let primary = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let tiny = WindowBounds {
            x: 100,
            y: 100,
            width: 120,
            height: 80,
        };

        let result = validate_bounds_for_monitors(tiny, &[primary], Some(primary));
        assert_eq!(result.width, MIN_WINDOW_WIDTH);
        assert_eq!(result.height, MIN_WINDOW_HEIGHT);
    }

    #[cfg(windows)]
    #[test]
    fn enumerate_work_areas_returns_live_primary_monitor() {
        let (monitors, primary) = enumerate_work_areas();
        assert!(!monitors.is_empty(), "expected at least one active monitor");
        assert!(primary.is_some(), "expected a primary monitor");
    }

    #[test]
    fn corner_snap_places_window_with_compact_bar_top_clearance() {
        let work = MonitorRect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1032,
        };
        let win = WindowBounds {
            x: 200,
            y: 200,
            width: 640,
            height: 360,
        };

        let tl = compute_corner_snap_bounds(win, SnapCorner::TopLeft, work, 12, 34);
        assert_eq!((tl.x, tl.y, tl.width, tl.height), (12, 34, 640, 360));

        let tr = compute_corner_snap_bounds(win, SnapCorner::TopRight, work, 12, 34);
        assert_eq!((tr.x, tr.y), (1920 - 640 - 12, 34));

        let bl = compute_corner_snap_bounds(win, SnapCorner::BottomLeft, work, 12, 34);
        assert_eq!((bl.x, bl.y), (12, 1032 - 360 - 12));

        let br = compute_corner_snap_bounds(win, SnapCorner::BottomRight, work, 12, 34);
        assert_eq!((br.x, br.y), (1920 - 640 - 12, 1032 - 360 - 12));
    }

    #[test]
    fn corner_snap_targets_secondary_monitor_containing_window() {
        let (monitors, primary) = dual_monitors();
        let on_left = WindowBounds {
            x: -1400,
            y: 200,
            width: 640,
            height: 360,
        };
        let target_mon = monitor_for_bounds(on_left, &monitors, primary).expect("monitor found");
        assert_eq!(target_mon.x, -1920);
        let br = compute_corner_snap_bounds(on_left, SnapCorner::BottomRight, target_mon, 16, 34);
        assert_eq!((br.x, br.y), (-640 - 16, 1040 - 360 - 16));
    }
}
