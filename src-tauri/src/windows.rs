use std::time::Duration;

use tauri::{window::Color, AppHandle, Manager, PhysicalPosition, PhysicalSize};

// Matches the dark theme's `body { background: #101318 }` in both
// speaker.html and audience.html.
const APP_BACKGROUND: Color = Color(16, 19, 24, 255);

#[derive(Debug, Clone, PartialEq)]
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
}

#[derive(Debug, Clone, PartialEq)]
pub enum WindowPlan {
    DualScreen { speaker: MonitorInfo, audience: MonitorInfo },
    SingleScreen { screen: MonitorInfo },
}

/// Identifies the built-in display two ways, in order:
/// 1. Name contains "built-in" (works when the OS/toolkit actually returns
///    a human-readable name like "Built-in Retina Display").
/// 2. Falls back to the monitor at the global origin (0, 0) — on macOS this
///    is always whichever display is set as "primary" (holds the menu bar),
///    which for the overwhelming majority of real setups is the laptop's
///    own panel, since rearranging that takes a deliberate System Settings
///    change most people never make.
///
/// ponytail: verified against a real 3-monitor rig (1 built-in + 2 external)
/// where Tauri/wry reported every monitor's name as a synthetic "Monitor
/// #12345" — heuristic (1) never matches on that hardware/toolkit
/// combination, so (2) is what actually carries this case, not a rare
/// fallback. If more than one non-built-in monitor is connected, the first
/// one found becomes the audience screen — upgrade path is a manual screen
/// picker (already noted as a future idea in the spec) if speakers
/// regularly run 3+ monitors, or a real `CGDisplayIsBuiltin` check (not
/// exposed by Tauri's cross-platform `Monitor` type, would need raw
/// AppKit/objc2 access to `NSScreen` bypassing Tauri) if the origin
/// heuristic ever proves wrong for someone's display arrangement.
pub fn choose_roles(monitors: &[MonitorInfo]) -> WindowPlan {
    if monitors.len() < 2 {
        let screen = monitors.first().cloned().expect("at least one monitor must exist");
        return WindowPlan::SingleScreen { screen };
    }

    let builtin = monitors
        .iter()
        .find(|m| m.name.to_lowercase().contains("built-in"))
        .or_else(|| monitors.iter().find(|m| m.x == 0 && m.y == 0));

    match builtin {
        Some(speaker) => {
            let audience = monitors
                .iter()
                .find(|m| *m != speaker)
                .expect("dual-monitor branch guarantees a second monitor");
            WindowPlan::DualScreen { speaker: speaker.clone(), audience: audience.clone() }
        }
        None => WindowPlan::SingleScreen { screen: monitors[0].clone() },
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// A titled, non-fullscreen window can never cover the menu bar/Dock —
/// macOS's constrainFrameRect silently clamps such a window's frame down to
/// work_area when it's shown (confirmed on real hardware: using the full
/// monitor bounds here left the speaker window visibly cut off). Pulled out
/// as a pure function specifically so this property is unit-testable without
/// a live Tauri window — the original bug (`monitor.width`/`.height` instead
/// of `.work_width`/`.work_height`) lived entirely in this one calculation
/// and a real Tauri window would have silently absorbed either version.
pub fn speaker_rect(monitor: &MonitorInfo) -> Rect {
    Rect { x: monitor.work_x, y: monitor.work_y, width: monitor.work_width, height: monitor.work_height }
}

/// Borderless + fullscreen, so it's exempt from the work-area constraint
/// above and can legitimately cover the whole panel — position (not size)
/// is all that's needed since `set_fullscreen` takes care of sizing.
pub fn audience_position(monitor: &MonitorInfo) -> (i32, i32) {
    (monitor.x, monitor.y)
}

/// Rehearsal mode: both views split the one available screen's work area
/// side by side, neither fullscreen.
pub fn single_screen_rects(screen: &MonitorInfo) -> (Rect, Rect) {
    let half_width = screen.work_width / 2;
    let speaker = Rect { x: screen.work_x, y: screen.work_y, width: half_width, height: screen.work_height };
    let audience =
        Rect { x: screen.work_x + half_width as i32, y: screen.work_y, width: half_width, height: screen.work_height };
    (speaker, audience)
}

// `MonitorInfo` stores raw values from Tauri's `Monitor::position()`/`size()`,
// which are physical pixels. Positioning windows with the matching Physical*
// types (instead of Logical*) matters on Retina displays, where physical and
// logical pixels differ by the scale factor — mixing them would misplace or
// mis-size windows on any HiDPI screen, which is most Macs.
pub fn apply_plan(app: &AppHandle, plan: &WindowPlan) -> tauri::Result<()> {
    let speaker = app.get_webview_window("speaker").expect("speaker window must exist");
    let audience = app.get_webview_window("audience").expect("audience window must exist");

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
    // time, covering both the NSWindow and the WKWebView's own opaque
    // default canvas (macOS needs both set, or the webview's white canvas
    // hides the window color regardless — see tauri-apps/tauri#1564). But
    // apply_plan itself runs after creation, on every launch and again
    // whenever watch_for_display_changes detects a topology change — set it
    // again here so a resize/reposition/show sequence can't leave either
    // window back on its unstyled default white.
    speaker.set_background_color(Some(APP_BACKGROUND))?;
    audience.set_background_color(Some(APP_BACKGROUND))?;

    // Confirmed on real hardware: `set_background_color` above is not
    // sufficient by itself on macOS — the WKWebView's own opaque white
    // canvas still shows through (tauri-apps/tauri#1564 has multiple
    // independent reports of the tauri/wry-level API "not reacting" on
    // macOS specifically). The `speaker` window is configured
    // `"transparent": true` in tauri.conf.json so there's no native opaque
    // backing fighting the page's own paint, and this sets the NSWindow's
    // background directly via the raw AppKit API — the combination that's
    // actually been reported working on macOS.
    set_native_background(&speaker, APP_BACKGROUND);

    Ok(())
}

#[cfg(target_os = "macos")]
fn set_native_background(window: &tauri::WebviewWindow, color: Color) {
    use objc2_app_kit::{NSColor, NSWindow};

    let Ok(ns_window_ptr) = window.ns_window() else { return };
    let ns_window: &NSWindow = unsafe { &*(ns_window_ptr as *mut NSWindow) };
    let nscolor = NSColor::colorWithRed_green_blue_alpha(
        color.0 as f64 / 255.0,
        color.1 as f64 / 255.0,
        color.2 as f64 / 255.0,
        color.3 as f64 / 255.0,
    );
    ns_window.setBackgroundColor(Some(&nscolor));
}

fn current_monitors(app: &AppHandle) -> tauri::Result<Vec<MonitorInfo>> {
    let window = app.get_webview_window("speaker").expect("speaker window must exist");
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

/// ponytail: polls every second instead of subscribing to macOS's
/// NSApplicationDidChangeScreenParametersNotification via objc2 — a ~1s
/// worst-case delay reacting to a projector cable drop is imperceptible
/// during a talk, and this avoids hand-written AppKit FFI. Upgrade to a
/// native notification subscription if 1s ever proves too slow in practice.
pub fn watch_for_display_changes(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_topology = topology(&current_monitors(&app).unwrap_or_default());
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let monitors = match current_monitors(&app) {
                Ok(m) => m,
                Err(_) => continue,
            };
            let new_topology = topology(&monitors);
            if new_topology != last_topology {
                let plan = choose_roles(&monitors);
                let _ = apply_plan(&app, &plan);
                last_topology = new_topology;
            }
        }
    });
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let monitors = current_monitors(app)?;
    eprintln!("[presenter-kit] detected monitors: {monitors:?}");
    let plan = choose_roles(&monitors);
    eprintln!("[presenter-kit] chosen plan: {plan:?}");
    apply_plan(app, &plan)?;
    watch_for_display_changes(app.clone());
    Ok(())
}

#[cfg(test)]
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
        }
    }

    #[test]
    fn speaker_rect_uses_work_area_not_full_monitor_bounds() {
        // Reproduces the real bug: a titled window sized to the FULL monitor
        // (3456x2234) got silently clamped by macOS to the work area when
        // shown, cutting it off. speaker_rect must return the work area.
        let builtin = monitor_with_work_area((0, 0, 3456, 2234), (0, 66, 3456, 1924));
        assert_eq!(speaker_rect(&builtin), Rect { x: 0, y: 66, width: 3456, height: 1924 });
    }

    #[test]
    fn single_screen_rects_split_the_work_area_not_full_bounds() {
        let screen = monitor_with_work_area((0, 0, 2000, 1200), (0, 40, 1800, 1100));
        let (speaker, audience) = single_screen_rects(&screen);
        assert_eq!(speaker, Rect { x: 0, y: 40, width: 900, height: 1100 });
        assert_eq!(audience, Rect { x: 900, y: 40, width: 900, height: 1100 });
    }

    #[test]
    fn topology_ignores_work_area_so_dock_auto_hide_is_not_mistaken_for_a_display_change() {
        // Reproduces the real bug: NSScreen.visibleFrame legitimately
        // fluctuates in real time as an auto-hiding Dock shows/hides, with
        // nothing physically reconnected. The watcher must not treat that as
        // a topology change, or it re-lays-out (and jitters) the window
        // every time the Dock peeks out.
        let dock_visible = monitor_with_work_area((0, 0, 3456, 2234), (0, 66, 3456, 1924));
        let dock_hidden = monitor_with_work_area((0, 0, 3456, 2234), (0, 66, 3456, 2168));
        assert_eq!(topology(&[dock_visible]), topology(&[dock_hidden]));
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
        }
    }

    #[test]
    fn single_monitor_is_rehearsal_mode() {
        let m = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let plan = choose_roles(&[m.clone()]);
        assert_eq!(plan, WindowPlan::SingleScreen { screen: m });
    }

    #[test]
    fn builtin_plus_external_assigns_roles_correctly() {
        let builtin = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let external = monitor("DELL U2720Q", 1512, 0, 3840, 2160);
        let plan = choose_roles(&[builtin.clone(), external.clone()]);
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external }
        );
    }

    #[test]
    fn order_of_monitors_in_the_list_does_not_matter() {
        let builtin = monitor("Built-in Retina Display", 0, 0, 1512, 982);
        let external = monitor("DELL U2720Q", 1512, 0, 3840, 2160);
        let plan = choose_roles(&[external.clone(), builtin.clone()]);
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external }
        );
    }

    #[test]
    fn two_external_monitors_with_neither_named_builtin_nor_at_origin_falls_back_to_single_screen() {
        // Neither heuristic signal is present — genuinely can't tell. This
        // input shape is artificial (on real macOS *something* always sits
        // at the origin), but it documents choose_roles's fallback contract
        // when both signals are absent.
        let a = monitor("DELL U2720Q", 100, 100, 3840, 2160);
        let b = monitor("LG UltraFine", 4000, 100, 2560, 1440);
        let plan = choose_roles(&[a.clone(), b]);
        assert_eq!(plan, WindowPlan::SingleScreen { screen: a });
    }

    #[test]
    fn two_external_monitors_where_one_sits_at_the_origin_is_treated_as_dual_screen() {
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
        let plan = choose_roles(&[a.clone(), b.clone()]);
        assert_eq!(plan, WindowPlan::DualScreen { speaker: a, audience: b });
    }

    #[test]
    fn real_hardware_case_synthetic_monitor_names_resolved_by_origin_position() {
        // Reproduces an actual bug found on real hardware: Tauri/wry
        // reported every monitor's name as a synthetic "Monitor #12345"
        // (no toolkit-provided "Built-in ..." string at all, on any
        // monitor), so name-matching alone always fell back to
        // single-screen even with a real external display connected. Only
        // the origin-position fallback makes this resolve correctly.
        let builtin = monitor("Monitor #41055", 0, 0, 3456, 2234);
        let external_1 = monitor("Monitor #17122", 965, -1440, 2560, 1440);
        let external_2 = monitor("Monitor #17122", -1595, -1440, 2560, 1440);
        let plan = choose_roles(&[builtin.clone(), external_1.clone(), external_2]);
        assert_eq!(
            plan,
            WindowPlan::DualScreen { speaker: builtin, audience: external_1 }
        );
    }
}
