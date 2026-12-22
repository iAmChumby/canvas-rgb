//! `canvas-rgb output ...`

use super::*;

/// `canvas-rgb output ...`
#[derive(Debug, Subcommand)]
pub enum OutputCommand {
    /// Show the output state: power, brightness and warmth.
    Status,
    /// Pause the lighting: black once, then the render loop stops.
    Pause,
    /// Resume the lighting.
    Resume,
}

/// `canvas-rgb output pause|resume`.
pub fn output_power(api: &dyn Api, power: &str, json: bool) -> Result<Output, CliError> {
    let body = serde_json::json!({ "power": power }).to_string();
    let answer = api.call("PATCH", canvas_proto::api::routes::OUTPUT, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("output is {power}\n"))
    })
}

/// `canvas-rgb output status`: the power, brightness and warmth in force.
pub fn output_status(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::OUTPUT, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let warmth = match answer.get("warmth").and_then(|v| v.as_u64()) {
        Some(value) => value.to_string(),
        None => match answer.get("warmth") {
            Some(serde_json::Value::Null) => "off".to_string(),
            _ => "?".to_string(),
        },
    };
    Ok(Output::Text(format!(
        "power      {}\nbrightness {}\nwarmth     {}\n",
        answer.get("power").and_then(|v| v.as_str()).unwrap_or("?"),
        answer.get("brightness").and_then(|v| v.as_u64()).map(|v| v.to_string()).unwrap_or_else(|| "?".to_string()),
        warmth,
    )))
}

/// Runs one `canvas-rgb output` command.
pub fn run_output(api: &dyn Api, command: &OutputCommand, json: bool) -> Result<Output, CliError> {
    match command {
        OutputCommand::Status => output_status(api, json),
        OutputCommand::Pause => output_power(api, "paused", json),
        OutputCommand::Resume => output_power(api, "running", json),
    }
}
