use std::time::Duration;

use tauri::{window::Color, AppHandle, Manager, PhysicalPosition, PhysicalSize};

// Matches the dark theme's `body { background: #101318 }` in both
// speaker.html and audience.html.
const APP_BACKGROUND: Color = Color(16, 19, 24, 255);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    // Work area excludes the menu bar and Dock. A titled, non-fullscreen
    // window can never cover them — macOS's constrainFrameRect silently
    // clamps such a window's frame down to this rect when it's shown, so
    // any window using native decorations must be positioned/sized against
    // work_area, not the full monitor bounds (which only a borderless or
    // explicitly-fullscreen window, like the audience window, can occupy).
    pub work_x: i32,
    pub work_y: i32,
    pub work_width: u32,
    pub work_height: u32,
    /// The Mac's own panel, as macOS itself reports it.
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowPlan {
    DualScreen { speaker: MonitorInfo, audience: MonitorInfo },
    SingleScreen { screen: MonitorInfo },
}

/// The speaker's screen is the Mac's own panel; with none (a closed lid,
/// a desktop Mac) it is the primary display, the one at the global origin.
/// Every other display is the room's; with several, the first in the
/// canonical order `current_monitors` sorts into. `None` with no display.
pub fn choose_roles(monitors: &[MonitorInfo]) -> Option<WindowPlan> {
    let first = monitors.first()?;
    let builtin = monitors.iter().find(|m| m.builtin).or_else(|| monitors.iter().find(|m| m.x == 0 && m.y == 0));
    let pair = builtin.and_then(|speaker| monitors.iter().find(|m| *m != speaker).map(|audience| (speaker, audience)));
    Some(pair.map_or_else(
        || WindowPlan::SingleScreen { screen: first.clone() },
        |(speaker, audience)| WindowPlan::DualScreen { speaker: speaker.clone(), audience: audience.clone() },
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A titled, non-fullscreen window can never cover the menu bar/Dock —
/// macOS's `constrainFrameRect` silently clamps such a window's frame down to
/// `work_area` when it's shown (confirmed on real hardware: using the full
/// monitor bounds here left the speaker window visibly cut off). Pulled out
/// as a pure function specifically so this property is unit-testable without
/// a live Tauri window — the original bug (`monitor.width`/`.height` instead
/// of `.work_width`/`.work_height`) lived entirely in this one calculation
/// and a real Tauri window would have silently absorbed either version.
pub const fn speaker_rect(monitor: &MonitorInfo) -> Rect {
    Rect { x: monitor.work_x, y: monitor.work_y, width: monitor.work_width, height: monitor.work_height }
}

/// Borderless + fullscreen, so it's exempt from the work-area constraint
/// above and can legitimately cover the whole panel — position (not size)
/// is all that's needed since `set_fullscreen` takes care of sizing.
pub const fn audience_position(monitor: &MonitorInfo) -> (i32, i32) {
    (monitor.x, monitor.y)
}

/// Rehearsal mode: both views split the one available screen's work area
/// side by side, neither fullscreen.
pub const fn single_screen_rects(screen: &MonitorInfo) -> (Rect, Rect) {
    let half_width = screen.work_width / 2;
    let speaker = Rect { x: screen.work_x, y: screen.work_y, width: half_width, height: screen.work_height };
    let audience =
        Rect { x: screen.work_x + half_width.cast_signed(), y: screen.work_y, width: half_width, height: screen.work_height };
    (speaker, audience)
}

// `MonitorInfo` stores raw values from Tauri's `Monitor::position()`/`size()`,
// which are physical pixels. Positioning windows with the matching Physical*
// types (instead of Logical*) matters on Retina displays, where physical and
// logical pixels differ by the scale factor — mixing them would misplace or
// mis-size windows on any HiDPI screen, which is most Macs.
pub fn apply_plan(app: &AppHandle, plan: &WindowPlan) -> tauri::Result<()> {
    // both are gone while the app quits
    let (Some(speaker), Some(audience)) = (app.get_webview_window("speaker"), app.get_webview_window("audience")) else {
        return Ok(());
    };

    match plan {
        WindowPlan::DualScreen { speaker: speaker_monitor, audience: audience_monitor } => {
            let rect = speaker_rect(speaker_monitor);
            speaker.set_position(PhysicalPosition::new(rect.x, rect.y))?;
            speaker.set_size(PhysicalSize::new(rect.width, rect.height))?;
            speaker.show()?;

            let (x, y) = audience_position(audience_monitor);
            audience.set_position(PhysicalPosition::new(x, y))?;
            audience.set_fullscreen(true)?;
            audience.show()?;
        }
        WindowPlan::SingleScreen { screen } => {
            let (speaker_rect, audience_rect) = single_screen_rects(screen);

            speaker.set_position(PhysicalPosition::new(speaker_rect.x, speaker_rect.y))?;
            speaker.set_size(PhysicalSize::new(speaker_rect.width, speaker_rect.height))?;
            speaker.show()?;

            audience.set_position(PhysicalPosition::new(audience_rect.x, audience_rect.y))?;
            audience.set_size(PhysicalSize::new(audience_rect.width, audience_rect.height))?;
            audience.set_fullscreen(false)?;
            audience.show()?;
        }
    }

    // tauri.conf.json's `backgroundColor` sets this at window-*creation*
    // time already, but apply_plan runs after creation (on every launch,
    // and again whenever watch_for_display_changes detects a topology
    // change) and repositions/resizes/shows both windows — set it again
    // here so that sequence can't leave either window on its unstyled
    // default white for the brief window before first paint.
    speaker.set_background_color(Some(APP_BACKGROUND))?;
    audience.set_background_color(Some(APP_BACKGROUND))?;

    Ok(())
}

/// Top-left corners, in points, of the displays macOS marks as built in.
/// Tauri's monitor type does not carry that flag, so CoreGraphics is asked
/// directly, and a monitor is matched to a display by where it sits.
#[cfg(target_os = "macos")]
#[allow(unsafe_code, reason = "CoreGraphics is a C API")]
#[allow(clippy::cast_possible_truncation, reason = "a rounded display origin in points is far inside i32")]
fn builtin_display_origins() -> Vec<(i32, i32)> {
    #[repr(C)]
    struct CGRect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
        fn CGDisplayIsBuiltin(display: u32) -> u32;
        fn CGDisplayBounds(display: u32) -> CGRect;
    }
    const MAX_DISPLAYS: u32 = 32;
    let mut displays = [0u32; MAX_DISPLAYS as usize];
    let mut count = 0u32;
    // SAFETY: the buffer holds `max` ids and CoreGraphics writes at most that many.
    if unsafe { CGGetActiveDisplayList(MAX_DISPLAYS, displays.as_mut_ptr(), &raw mut count) } != 0 {
        return Vec::new();
    }
    displays[..count as usize]
        .iter()
        // SAFETY: plain queries on display ids CoreGraphics just returned.
        .filter(|&&d| unsafe { CGDisplayIsBuiltin(d) } != 0)
        .map(|&d| {
            // SAFETY: as above.
            let bounds = unsafe { CGDisplayBounds(d) };
            (bounds.x.round() as i32, bounds.y.round() as i32)
        })
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn builtin_display_origins() -> Vec<(i32, i32)> {
    Vec::new()
}

#[allow(clippy::cast_possible_truncation, reason = "a rounded display origin in points is far inside i32")]
fn current_monitors(app: &AppHandle) -> tauri::Result<Vec<MonitorInfo>> {
    // gone while the app quits: no displays to place anything on
    let Some(window) = app.get_webview_window("speaker") else { return Ok(Vec::new()) };
    let mut monitors: Vec<MonitorInfo> = window
        .available_monitors()?
        .into_iter()
        .map(|m| MonitorInfo {
            name: m.name().cloned().unwrap_or_default(),
            x: m.position().x,
            y: m.position().y,
            width: m.size().width,
            height: m.size().height,
            work_x: m.work_area().position.x,
            work_y: m.work_area().position.y,
            work_width: m.work_area().size.width,
            work_height: m.work_area().size.height,
            builtin: builtin_display_origins()
                .contains(&((f64::from(m.position().x) / m.scale_factor()).round() as i32, (f64::from(m.position().y) / m.scale_factor()).round() as i32)),
        })
        .collect();
    // available_monitors() doesn't guarantee stable ordering across calls.
    // Sorting gives a canonical order so two calls describing the same
    // physical layout always compare equal — otherwise
    // watch_for_display_changes spuriously detects "changes" every poll
    // (confirmed on real hardware: this alone caused apply_plan to be
    // re-invoked ~3x per second, racing concurrent set_position/set_size
    // calls on the same window and corrupting its frame nondeterministically)
    // and also made which external monitor becomes "audience" flip randomly
    // between polls when two are otherwise indistinguishable.
    monitors.sort_by_key(|m| (m.x, m.y, m.width, m.height, m.name.clone()));
    Ok(monitors)
}

// Only the monitor's identity/bounds — not work_area, which legitimately
// fluctuates in real time whenever an auto-hiding Dock shows or hides
// (confirmed on real hardware: work_height alone flip-flopped between two
// values every ~1s poll with nothing physically reconnected). Reacting to
// that would jitter-resize the speaker window every time the Dock peeks out.
fn topology(monitors: &[MonitorInfo]) -> Vec<(String, i32, i32, u32, u32)> {
    monitors.iter().map(|m| (m.name.clone(), m.x, m.y, m.width, m.height)).collect()
}

/// Checks the displays once a second: a projector plugged in or dropped is
/// picked up within that second, which no one in the room can tell from
/// instant, and the check is the same `current_monitors` the start uses.
pub fn watch_for_display_changes(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_topology = topology(&current_monitors(&app).unwrap_or_default());
        let mut placed = !current_monitors(&app).unwrap_or_default().is_empty();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // A clamshell Mac can report no display for a moment while the
            // external one reconnects; wait for a real one.
            let monitors = match current_monitors(&app) {
                Ok(m) if !m.is_empty() => m,
                _ => continue,
            };
            let new_topology = topology(&monitors);
            if new_topology != last_topology || !placed {
                placed = true;
                if let Some(plan) = choose_roles(&monitors) {
                    let _ = apply_plan(&app, &plan);
                }
                last_topology = new_topology;
            }
        }
    });
}

#[allow(clippy::print_stderr, reason = "the app has no logger: stderr is where `tauri dev` and Console show it")]
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let monitors = current_monitors(app)?;
    eprintln!("[presenter-kit] detected monitors: {monitors:?}");
    // With no display reported yet, the watcher places the windows once
    // one appears.
    if let Some(plan) = choose_roles(&monitors) {
        eprintln!("[presenter-kit] chosen plan: {plan:?}");
        apply_plan(app, &plan)?;
    }
    watch_for_display_changes(app.clone());
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unnecessary_wraps, reason = "the team test standard: every test returns Result")]
mod tests {
    use super::*;

    fn monitor_with_work_area(full: (i32, i32, u32, u32), work: (i32, i32, u32, u32)) -> MonitorInfo {
        MonitorInfo {
            name: "Monitor".into(),
            x: full.0,
            y: full.1,
            width: full.2,
            height: full.3,
            work_x: work.0,
            work_y: work.1,
            work_width: work.2,
            work_height: work.3,
            builtin: false,
        }
    }

    #[test]
    fn test_speaker_rect_uses_work_area_not_full_monitor_bounds() -> Result<(), Box<dyn std::error::Error>> {
        // Reproduces the real bug: a titled window sized to the FULL monitor
        // (3456x2234) got silently clamped by macOS to the work area when
        // shown, cutting it off. speaker_rect must return the work area.
        let builtin = monitor_with_work_area((0, 0, 3456, 2234), (0, 66, 3456, 1924));
        assert_eq!(speaker_rect(&builtin), Rect { x: 0, y: 66, width: 3456, height: 1924 });
        Ok(())
    }

    #[test]
    fn test_single_screen_rects_split_the_work_area_not_full_bounds() -> Result<(), Box<dyn std::error::Error>> {
        let screen = monitor_with_work_area((0, 0, 2000, 1200), (0, 40, 1800, 1100));
        let (speaker, audience) = single_screen_rects(&screen);
        assert_eq!(speaker, Rect { x: 0, y: 40, width: 900, height: 1100 });
        assert_eq!(audience, Rect { x: 900, y: 40, width: 900, height: 1100 });
        Ok(())
    }

    #[test]
    fn test_topology_ignores_work_area_so_dock_auto_hide_is_not_mistaken_for_a_display_change() -> Result<(), Box<dyn std::error::Error>> {
        // Reproduces the real bug: NSScreen.visibleFrame legitimately
        // fluctuates in real time as an auto-hiding Dock shows/hides, with
        // nothing physically reconnected. The watcher must not treat that as
        // a topology change, or it re-lays-out (and jitters) the window
        // every time the Dock peeks out.
        let dock_visible = monitor_with_work_area((0, 0, 3456, 2234), (0, 66, 3456, 1924));
        let dock_hidden = monitor_with_work_area((0, 0, 3456, 2234), (0, 66, 3456, 2168));
        assert_eq!(topology(&[dock_visible]), topology(&[dock_hidden]));
        Ok(())
    }

    fn monitor(name: &str, x: i32, y: i32, w: u32, h: u32) -> MonitorInfo {
        MonitorInfo {
            name: name.into(),
            x,
            y,
            width: w,
            height: h,
            work_x: x,
            work_y: y,
            work_width: w,
            work_height: h,
            builtin: false,
        }
    }

    #[test]
    fn test_single_monitor_is_rehearsal_mode() -> Result<(), Box<dyn std::error::Error>> {
        let m = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let plan = choose_roles(std::slice::from_ref(&m)).ok_or("no plan for a non-empty monitor list")?;
        assert_eq!(plan, WindowPlan::SingleScreen { screen: m });
        Ok(())
    }

    #[test]
    fn test_builtin_plus_external_assigns_roles_correctly() -> Result<(), Box<dyn std::error::Error>> {
        let builtin = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let external = monitor("DELL U2720Q", 1512, 0, 3840, 2160);
        let plan = choose_roles(&[builtin.clone(), external.clone()]).ok_or("no plan for a non-empty monitor list")?;
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external }
        );
        Ok(())
    }

    #[test]
    fn test_order_of_monitors_in_the_list_does_not_matter() -> Result<(), Box<dyn std::error::Error>> {
        let builtin = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let external = monitor("DELL U2720Q", 1512, 0, 3840, 2160);
        let plan = choose_roles(&[external.clone(), builtin.clone()]).ok_or("no plan for a non-empty monitor list")?;
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external }
        );
        Ok(())
    }

    #[test]
    fn test_two_external_monitors_with_neither_named_builtin_nor_at_origin_falls_back_to_single_screen() -> Result<(), Box<dyn std::error::Error>> {
        // Neither heuristic signal is present — genuinely can't tell. This
        // input shape is artificial (on real macOS *something* always sits
        // at the origin), but it documents choose_roles's fallback contract
        // when both signals are absent.
        let a = monitor("DELL U2720Q", 100, 100, 3840, 2160);
        let b = monitor("LG UltraFine", 4000, 100, 2560, 1440);
        let plan = choose_roles(&[a.clone(), b]).ok_or("no plan for a non-empty monitor list")?;
        assert_eq!(plan, WindowPlan::SingleScreen { screen: a });
        Ok(())
    }

    #[test]
    fn test_two_external_monitors_where_one_sits_at_the_origin_is_treated_as_dual_screen() -> Result<(), Box<dyn std::error::Error>> {
        // Real Mac mini/Studio-with-two-externals rigs DO have one monitor
        // at (0,0) — whichever is set primary — even though neither is
        // actually a laptop panel. The origin heuristic can't distinguish
        // this from a real built-in, so it picks that one as "speaker"
        // rather than correctly falling back to single-screen. Accepted
        // trade-off: this case is rarer than the laptop-plus-external case
        // the origin heuristic exists to fix (see choose_roles's doc
        // comment), and the result is still a working dual-screen layout,
        // just with an arbitrarily-assigned role rather than a graceful
        // single-screen fallback.
        let a = monitor("DELL U2720Q", 0, 0, 3840, 2160);
        let b = monitor("LG UltraFine", 3840, 0, 2560, 1440);
        let plan = choose_roles(&[a.clone(), b.clone()]).ok_or("no plan for a non-empty monitor list")?;
        assert_eq!(plan, WindowPlan::DualScreen { speaker: a, audience: b });
        Ok(())
    }

    #[test]
    fn test_the_macs_own_panel_is_the_speakers_even_when_the_projector_is_primary() -> Result<(), Box<dyn std::error::Error>> {
        let projector = monitor("Monitor #17122", 0, 0, 1920, 1080);
        let panel = MonitorInfo { builtin: true, ..monitor("Monitor #41055", 1920, 0, 1512, 982) };
        let plan = choose_roles(&[projector.clone(), panel.clone()]).ok_or("no plan for a non-empty monitor list")?;
        assert_eq!(plan, WindowPlan::DualScreen { speaker: panel, audience: projector });
        Ok(())
    }

    #[test]
    fn test_real_hardware_case_synthetic_monitor_names_resolved_by_origin_position() -> Result<(), Box<dyn std::error::Error>> {
        // Reproduces an actual bug found on real hardware: Tauri/wry
        // reported every monitor's name as a synthetic "Monitor #12345"
        // (no toolkit-provided "Built-in ..." string at all, on any
        // monitor), so name-matching alone always fell back to
        // single-screen even with a real external display connected. Only
        // the origin-position fallback makes this resolve correctly.
        let builtin = monitor("Monitor #41055", 0, 0, 3456, 2234);
        let external_1 = monitor("Monitor #17122", 965, -1440, 2560, 1440);
        let external_2 = monitor("Monitor #17122", -1595, -1440, 2560, 1440);
        let plan = choose_roles(&[builtin.clone(), external_1.clone(), external_2]).ok_or("no plan for a non-empty monitor list")?;
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external_1 }
        );
        Ok(())
    }
}
