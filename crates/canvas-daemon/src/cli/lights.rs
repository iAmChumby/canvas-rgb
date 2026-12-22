//! `canvas-rgb lights ...`

use super::*;

/// `canvas-rgb lights ...`
#[derive(Debug, Subcommand)]
pub enum LightsCommand {
    /// List every light with its LED count and whether it is connected.
    List,
}

/// `canvas-rgb lights list [--json]`: every light, its LED count and whether it is connected.
pub fn lights_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::LIGHTS, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(lights_list_text(&answer))
    })
}

/// The lights, one per line: the id, the owner's label, its LEDs and whether it is connected.
pub fn lights_list_text(answer: &serde_json::Value) -> String {
    let lights = answer.get("lights").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if lights.is_empty() {
        return "no lights\n".to_string();
    }
    let mut text = format!("{:<28} {:<28} {:<6} CONNECTED\n", "ID", "LABEL", "LEDS");
    for light in &lights {
        let id = light.get("light").and_then(|l| l.get("id")).and_then(|v| v.as_str()).unwrap_or("?");
        let label = str_of(light, "label");
        let leds = light.get("led_count").and_then(|v| v.as_u64()).unwrap_or(0);
        let connected = if light.get("connected").and_then(|v| v.as_bool()).unwrap_or(false) {
            "yes"
        } else {
            "no"
        };
        text.push_str(&format!("{id:<28} {label:<28} {leds:<6} {connected}\n"));
    }
    text
}

/// Runs one `canvas-rgb lights` command.
pub fn run_lights(api: &dyn Api, command: &LightsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        LightsCommand::List => lights_list(api, json),
    }
}
