//! `canvas-rgb output ...`

use super::*;
use canvas_proto::consts::{WARMTH_MIN, WARMTH_OFF};

/// `canvas-rgb output ...`
#[derive(Debug, Subcommand)]
pub enum OutputCommand {
    /// Show the output state: power, brightness and warmth.
    Status,
    /// Pause the lighting: black once, then the render loop stops.
    Pause,
    /// Resume the lighting.
    Resume,
    /// Set the output brightness, 0 to 100.
    Brightness {
        /// The brightness, 0 to 100.
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        brightness: u8,
    },
    /// Set the output warmth: kelvin, or `off`.
    Warmth {
        /// The warmth in kelvin (`WARMTH_MIN` to `WARMTH_OFF`), or `off`.
        warmth: String,
    },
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

/// `canvas-rgb output brightness <0-100>`.
pub fn output_brightness(api: &dyn Api, brightness: u8, json: bool) -> Result<Output, CliError> {
    let patch = canvas_proto::api::PatchOutput {
        power: None,
        brightness: Some(brightness),
        warmth: None,
    };
    let body = serde_json::to_string(&patch).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PATCH", canvas_proto::api::routes::OUTPUT, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        let value = answer.get("brightness").and_then(|v| v.as_u64()).unwrap_or(u64::from(brightness));
        Output::Text(format!("brightness is {value}\n"))
    })
}

/// `canvas-rgb output warmth <kelvin|off>`: `off` is `WARMTH_OFF`.
pub fn output_warmth(api: &dyn Api, warmth: &str, json: bool) -> Result<Output, CliError> {
    let value = if warmth.eq_ignore_ascii_case("off") {
        canvas_proto::consts::WARMTH_OFF
    } else {
        warmth.parse::<u16>().map_err(|_| {
            CliError::Other(format!(
                "warmth is kelvin ({WARMTH_MIN}..={WARMTH_OFF}) or off, not {warmth}"
            ))
        })?
    };
    let patch = canvas_proto::api::PatchOutput {
        power: None,
        brightness: None,
        warmth: Some(value),
    };
    let body = serde_json::to_string(&patch).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PATCH", canvas_proto::api::routes::OUTPUT, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        let shown = warmth_text(answer.get("warmth").and_then(|v| v.as_u64()).unwrap_or(u64::from(value)));
        Output::Text(format!("warmth is {shown}\n"))
    })
}

fn warmth_text(value: u64) -> String {
    if value == u64::from(WARMTH_OFF) {
        "off".to_string()
    } else {
        format!("{value} K")
    }
}

/// `canvas-rgb output status`: the power, brightness and warmth in force.
pub fn output_status(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::OUTPUT, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let warmth = match answer.get("warmth").and_then(|v| v.as_u64()) {
        Some(value) => warmth_text(value),
        None => "?".to_string(),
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
        OutputCommand::Brightness { brightness } => output_brightness(api, *brightness, json),
        OutputCommand::Warmth { warmth } => output_warmth(api, warmth, json),
    }
}
