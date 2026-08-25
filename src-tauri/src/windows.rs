use std::time::Duration;

use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize};

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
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
            speaker.set_position(PhysicalPosition::new(speaker_monitor.x, speaker_monitor.y))?;
            speaker.set_size(PhysicalSize::new(speaker_monitor.width, speaker_monitor.height))?;
            speaker.show()?;

            audience.set_position(PhysicalPosition::new(audience_monitor.x, audience_monitor.y))?;
            audience.set_fullscreen(true)?;
            audience.show()?;
        }
        WindowPlan::SingleScreen { screen } => {
            // Rehearsal mode: both views on the one available screen, side by
            // side rather than overlapping, neither fullscreen.
            speaker.set_position(PhysicalPosition::new(screen.x, screen.y))?;
            speaker.set_size(PhysicalSize::new(screen.width / 2, screen.height))?;
            speaker.show()?;

            audience.set_position(PhysicalPosition::new(screen.x + (screen.width / 2) as i32, screen.y))?;
            audience.set_size(PhysicalSize::new(screen.width / 2, screen.height))?;
            audience.set_fullscreen(false)?;
            audience.show()?;
        }
    }
    Ok(())
}

fn current_monitors(app: &AppHandle) -> tauri::Result<Vec<MonitorInfo>> {
    let window = app.get_webview_window("speaker").expect("speaker window must exist");
    Ok(window
        .available_monitors()?
        .into_iter()
        .map(|m| MonitorInfo {
            name: m.name().cloned().unwrap_or_default(),
            x: m.position().x,
            y: m.position().y,
            width: m.size().width,
            height: m.size().height,
        })
        .collect())
}

/// ponytail: polls every second instead of subscribing to macOS's
/// NSApplicationDidChangeScreenParametersNotification via objc2 — a ~1s
/// worst-case delay reacting to a projector cable drop is imperceptible
/// during a talk, and this avoids hand-written AppKit FFI. Upgrade to a
/// native notification subscription if 1s ever proves too slow in practice.
pub fn watch_for_display_changes(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_monitors = current_monitors(&app).unwrap_or_default();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let monitors = match current_monitors(&app) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if monitors != last_monitors {
                let plan = choose_roles(&monitors);
                let _ = apply_plan(&app, &plan);
                last_monitors = monitors;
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

    fn monitor(name: &str, x: i32, y: i32, w: u32, h: u32) -> MonitorInfo {
        MonitorInfo { name: name.into(), x, y, width: w, height: h }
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
