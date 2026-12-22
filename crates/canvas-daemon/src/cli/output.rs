//! `canvas-rgb output ...`

use super::*;

/// `canvas-rgb output ...`
#[derive(Debug, Subcommand)]
pub enum OutputCommand {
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

/// Runs one `canvas-rgb output` command.
pub fn run_output(api: &dyn Api, command: &OutputCommand, json: bool) -> Result<Output, CliError> {
    match command {
        OutputCommand::Pause => output_power(api, "paused", json),
        OutputCommand::Resume => output_power(api, "running", json),
    }
}
