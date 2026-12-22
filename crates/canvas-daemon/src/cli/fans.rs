//! `canvas-rgb fans ...`

use super::*;

/// `canvas-rgb fans ...`
#[derive(Debug, Subcommand)]
pub enum FansCommand {
    /// Show the fan headers, temperatures and the active profile.
    Status,
    /// Switch to a fan profile.
    Profile {
        /// The profile's name.
        name: String,
    },
}

/// `canvas-rgb fans status`: the fan headers, the temperatures and the active profile.
///
/// The JSON answer is the API's own, unchanged: it carries every field, `available`
/// among them. The text is the table below.
pub fn fans_status(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::FANS, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(fans_status_text(&answer))
    })
}

/// The text `fans status` prints.
///
/// The MODE column says what the chip is doing. A header that is not on this board
/// (`available: false`, issue #153) says that and nothing else: the asked mode is left
/// out, because nothing was asked of a header that is not wired up.
pub fn fans_status_text(answer: &serde_json::Value) -> String {
    let mut text = String::new();
    text.push_str(&format!(
        "chip          {}\n",
        answer
            .get("chip")
            .and_then(|v| v.as_str())
            .unwrap_or("not detected")
    ));
    text.push_str(&format!(
        "profile       {}\n",
        answer
            .get("active_profile")
            .and_then(|v| v.as_str())
            .unwrap_or("?")
    ));
    text.push_str(&format!(
        "floor         {}%\n",
        answer
            .get("floor_percent")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
    ));
    let headers = answer
        .get("headers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if headers.is_empty() {
        text.push_str("no fan headers\n");
    } else {
        text.push_str(&format!(
            "{:<14} {:<10} {:<8} MODE\n",
            "HEADER", "RPM", "DUTY"
        ));
        for header in &headers {
            let id = header.get("id").and_then(|v| v.as_str()).unwrap_or("?");
            let rpm = header
                .get("rpm")
                .and_then(|v| v.as_u64())
                .map(|v| v.to_string())
                .unwrap_or_else(|| "-".into());
            let duty = header
                .get("pwm_percent")
                .and_then(|v| v.as_u64())
                .map(|v| format!("{v}%"))
                .unwrap_or_else(|| "-".into());
            text.push_str(&format!(
                "{:<14} {:<10} {:<8} {}\n",
                id,
                rpm,
                duty,
                header_mode_text(header)
            ));
        }
    }
    let temps = answer
        .get("temps")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for temp in &temps {
        let label = temp.get("label").and_then(|v| v.as_str()).unwrap_or("?");
        let celsius = temp
            .get("celsius")
            .and_then(|v| v.as_f64())
            .map(|v| format!("{v:.1} C"))
            .unwrap_or_else(|| "-".into());
        text.push_str(&format!("{:<14} {celsius}\n", label));
    }
    text
}

/// The MODE column of one fan header.
///
/// A header that is not on this board is read first and says so: it is never written,
/// so nothing was asked of it and the BIOS is not refusing anything. Every other header
/// says what the chip is doing; what was asked is shown only when it differs.
pub(super) fn header_mode_text(header: &serde_json::Value) -> String {
    let available = header
        .get("available")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if !available {
        return "not on this board".to_string();
    }
    let asked = describe_mode(header.get("mode"));
    let on_bios = header
        .get("on_bios")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let reason = header.get("override_reason").and_then(|v| v.as_str());
    match (on_bios, asked.as_str(), reason) {
        (true, "BIOS", _) => "BIOS".to_string(),
        (true, _, Some(reason)) => format!("BIOS (asked {asked}; {reason})"),
        (true, _, None) => format!("BIOS (asked {asked})"),
        (false, _, Some(reason)) => format!("{asked} ({reason})"),
        (false, _, None) => asked,
    }
}

/// A one-line description of a fan mode.
pub(super) fn describe_mode(mode: Option<&serde_json::Value>) -> String {
    let Some(mode) = mode else {
        return "?".into();
    };
    match mode.get("mode").and_then(|v| v.as_str()) {
        Some("bios") => "BIOS".into(),
        Some("fixed") => {
            let percent = mode.get("percent").and_then(|v| v.as_u64()).unwrap_or(0);
            format!("fixed {percent}%")
        }
        Some("curve") => {
            let points = mode
                .get("points")
                .and_then(|v| v.as_array())
                .map(|p| p.len())
                .unwrap_or(0);
            format!("curve ({points} points)")
        }
        _ => "?".into(),
    }
}

/// `canvas-rgb fans profile <name>`.
pub fn fans_profile(api: &dyn Api, name: &str, json: bool) -> Result<Output, CliError> {
    let body = serde_json::json!({ "name": name }).to_string();
    let answer = api.call("PATCH", canvas_proto::api::routes::FAN_PROFILE, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("the fan profile is {name}\n"))
    })
}

/// Runs one `canvas-rgb fans` command.
pub fn run_fans(api: &dyn Api, command: &FansCommand, json: bool) -> Result<Output, CliError> {
    match command {
        FansCommand::Status => fans_status(api, json),
        FansCommand::Profile { name } => fans_profile(api, name, json),
    }
}
