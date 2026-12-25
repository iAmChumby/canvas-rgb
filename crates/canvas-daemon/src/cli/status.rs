//! `canvas-rgb status`.

use super::*;

/// `canvas-rgb status`.
pub fn status(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let status = api.call("GET", canvas_proto::api::routes::STATUS, None)?;
    Ok(if json { Output::Json(status) } else { Output::Text(render_status(&status)) })
}

/// The table `canvas-rgb status` prints: the scene that is playing and the effects its groups
/// play, straight from what the daemon answered.
fn render_status(status: &serde_json::Value) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    // #577: the safe-start state is the first line, so a person who runs `status` after a crash
    // sees why the lights are doing something different before any other number.
    let safe = status.get("safe_start").and_then(|v| v.as_object());
    let active = safe.and_then(|s| s.get("active")).and_then(|v| v.as_bool()).unwrap_or(false);
    if active {
        let reason = safe
            .and_then(|s| s.get("reason"))
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        let streak = safe
            .and_then(|s| s.get("unclean_streak"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let fans = match safe
            .and_then(|s| s.get("fans_on_bios"))
            .and_then(|v| v.as_bool())
        {
            Some(true) => "fans on BIOS control",
            Some(false) => "fans not confirmed on BIOS",
            None => "fan state unknown",
        };
        let _ = writeln!(out, "  safe start ACTIVE ({reason}; {streak} unclean run(s); {fans})");
    } else {
        let _ = writeln!(out, "  safe start off");
    }
    let _ = writeln!(out, "canvas-rgb {}", status.get("version").and_then(|v| v.as_str()).unwrap_or("?"));
    let _ = writeln!(out,
        "  power        {}",
        status.get("power").and_then(|v| v.as_str()).unwrap_or("?")
    );
    let _ = writeln!(out,
        "  brightness   {}",
        status.get("brightness").and_then(|v| v.as_u64()).unwrap_or(0)
    );
    let _ = writeln!(out,
        "  fps          {} target, {} measured",
        status.get("fps_target").and_then(|v| v.as_u64()).unwrap_or(0),
        status
            .get("fps_measured")
            .and_then(|v| v.as_f64())
            .map(|v| format!("{v:.1}"))
            .unwrap_or_else(|| "?".into())
    );
    let _ = writeln!(out,
        "  frames       {} rendered{}",
        status.get("frames_rendered").and_then(|v| v.as_u64()).unwrap_or(0),
        if status.get("parked").and_then(|v| v.as_bool()).unwrap_or(false) {
            " (parked)"
        } else {
            ""
        }
    );
    let _ = writeln!(out,
        "  devices      {} connected",
        status.get("devices_connected").and_then(|v| v.as_u64()).unwrap_or(0)
    );
    let _ = writeln!(out,
        "  preview      {} subscriber(s)",
        status.get("preview_subscribers").and_then(|v| v.as_u64()).unwrap_or(0)
    );
    let _ = writeln!(out,
        "  openrgb      {}",
        status.get("openrgb").and_then(|v| v.as_str()).unwrap_or("?")
    );
    let service = status.get("service").and_then(|v| v.as_str()).unwrap_or("?");
    let _ = writeln!(out, "  service      {service}");
    if let Some(down) = status.get("service_down_ms").and_then(|v| v.as_u64()) {
        let _ = writeln!(out, "               not answered for {down} ms");
    }
    // The active scene: its name, and its id beside it.
    let scene = status.get("active_scene");
    let scene_name = scene
        .and_then(|s| s.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("none");
    let scene_id = scene
        .and_then(|s| s.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if scene_id.is_empty() {
        let _ = writeln!(out, "  scene        {scene_name}");
    } else {
        let _ = writeln!(out, "  scene        {scene_name} ({scene_id})");
    }
    // The effects the scene's groups play, one entry per distinct effect, in the scene's order:
    // the same list `Status.active_effects` carries.
    let effects: Vec<&str> = status
        .get("active_effects")
        .and_then(|v| v.as_array())
        .map(|list| list.iter().filter_map(|e| e.as_str()).collect())
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "  effects      {}",
        if effects.is_empty() { "none".to_string() } else { effects.join(", ") }
    );
    if status.get("show_zone_panel").and_then(|v| v.as_bool()).unwrap_or(false) {
        let _ = writeln!(out, "  zone panel   open (size your ARGB headers)");
    }

    // The conflict banner.
    if let Some(conflicts) = status.get("conflicts").and_then(|v| v.as_array()) {
        for conflict in conflicts {
            // The spine tags the conflict with `kind`.
            if conflict.get("kind").and_then(|v| v.as_str()) == Some("signal_rgb") {
                let process = conflict.get("process").and_then(|v| v.as_bool()).unwrap_or(false);
                let service = conflict.get("service").and_then(|v| v.as_bool()).unwrap_or(false);
                let mut parts = Vec::new();
                if process {
                    parts.push(canvas_proto::consts::SIGNALRGB_PROCESS.to_string());
                }
                if service {
                    parts.push(format!("{} service", canvas_proto::consts::SIGNALRGB_SERVICE));
                }
                let _ = writeln!(out,
                    "  CONFLICT     SignalRGB is running ({}): it will fight canvas-rgb for the devices",
                    parts.join(", ")
                );
            }
        }
    }
    // Notes from `Status.faults` (#580, #909).
    if let Some(faults) = status.get("faults").and_then(|v| v.as_array()) {
        for fault in faults {
            let affected = fault.get("affected").and_then(|v| v.as_str()).unwrap_or("");
            let fix = fault.get("fix").and_then(|v| v.as_str()).unwrap_or("");
            let dismissed = fault.get("dismissed").and_then(|v| v.as_bool()).unwrap_or(false);
            let tag = if dismissed { " (dismissed)" } else { "" };
            let _ = writeln!(out, "  note         {affected}{tag}");
            if !fix.is_empty() && !dismissed {
                let _ = writeln!(out, "               {fix}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::render_status;

    /// A note in `Status.faults` is printed with its fix while active, and marked dismissed once
    /// hidden (#909 A-200).
    #[test]
    fn the_status_table_prints_notes_and_their_fix() {
        let status = serde_json::json!({
            "version": "0.24.0",
            "faults": [
                {
                    "kind": "saved_file_set_aside",
                    "key": "0123456789abcdef",
                    "affected": "config.toml could not be read and was reset.",
                    "fix": "The old file is kept as config.toml.20261224-235000.corrupt in the canvas-rgb settings folder.",
                    "dismissed": false,
                },
                {
                    "kind": "open_rgb_down",
                    "key": "fedcba9876543210",
                    "affected": "Lights reached through OpenRGB are not available.",
                    "fix": "Start OpenRGB.",
                    "dismissed": true,
                },
            ],
        });
        let text = render_status(&status);
        assert!(text.contains("config.toml could not be read and was reset."), "{text}");
        assert!(text.contains("config.toml.20261224-235000.corrupt"), "{text}");
        assert!(text.contains("Lights reached through OpenRGB are not available. (dismissed)"), "{text}");
        assert!(!text.contains("Start OpenRGB."), "a dismissed note keeps its fix hidden:\n{text}");
    }

    /// The scene's name and the effects its groups play: the two fields the daemon fills now
    /// (`Status.active_scene`, `Status.active_effects`). The table used to print a layout and an
    /// effect that were always "none" (review of #337).
    #[test]
    fn the_status_table_names_the_scene_and_the_effects_it_plays() {
        let status = serde_json::json!({
            "version": "0.14.0",
            "active_scene": { "id": "main", "name": "Evening" },
            "active_effects": ["spiral", "solid"],
            "show_zone_panel": false,
            "conflicts": [],
        });

        let text = render_status(&status);

        assert!(text.contains("  scene        Evening (main)\n"), "{text}");
        assert!(text.contains("  effects      spiral, solid\n"), "{text}");
        assert!(!text.to_lowercase().contains("layout"), "the word layout is gone:\n{text}");
    }

    /// Nothing playing is said in words, not with an empty gap.
    #[test]
    fn the_status_table_says_none_when_the_scene_plays_nothing() {
        let status = serde_json::json!({
            "version": "0.14.0",
            "active_scene": { "id": "main", "name": "Evening" },
            "active_effects": [],
        });

        let text = render_status(&status);

        assert!(text.contains("  effects      none\n"), "{text}");
    }

    /// The service line says how long the fan service has not answered, from the down clock.
    #[test]
    fn the_status_table_shows_how_long_the_service_has_not_answered() {
        let down = serde_json::json!({
            "version": "0.24.0",
            "service": "down",
            "service_down_ms": 3000,
            "conflicts": [],
        });
        let text = render_status(&down);
        assert!(text.contains("  service      down\n"), "{text}");
        assert!(text.contains("               not answered for 3000 ms\n"), "{text}");

        let up = serde_json::json!({
            "version": "0.24.0",
            "service": "connected",
            "service_down_ms": null,
            "conflicts": [],
        });
        assert!(!render_status(&up).contains("not answered"), "{up}");
    }
}