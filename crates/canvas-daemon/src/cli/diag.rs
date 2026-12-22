//! `canvas-rgb diag ...`

use super::*;

/// `canvas-rgb diag ...`
#[derive(Debug, Subcommand)]
pub enum DiagCommand {
    /// Dump the colours as the hardware reports them.
    Readback,
    /// Render frames locally, without the daemon.
    DumpFrames(DumpFramesArgs),
    /// Zip the logs and the config.
    Bundle {
        /// Where to write the zip.
        #[arg(long)]
        out: Option<String>,
    },
    /// Make a temperature source look failed (the safety test).
    FailSensor {
        /// `cpu`, `gpu` or `board:<name>`.
        source: String,
        /// Clear the failure instead of setting it.
        #[arg(long)]
        clear: bool,
    },
}

/// `canvas-rgb diag dump-frames --effect <id> --frames <n> --out <dir> ...`
#[derive(Debug, Args)]
pub struct DumpFramesArgs {
    /// The effect's id.
    #[arg(long)]
    pub effect: String,
    /// How many frames to render.
    #[arg(long, default_value_t = 60)]
    pub frames: u32,
    /// The frame rate to render at.
    #[arg(long, default_value_t = 60)]
    pub fps: u32,
    /// Where to write the frames.
    #[arg(long)]
    pub out: String,
    /// The frame width.
    #[arg(long, default_value_t = 320)]
    pub width: u32,
    /// The frame height.
    #[arg(long, default_value_t = 200)]
    pub height: u32,
    /// The properties, as `--prop k=v` pairs.
    #[arg(long = "prop", value_name = "KEY=VALUE")]
    pub props: Vec<String>,
}

/// `canvas-rgb diag readback`.
pub fn diag_readback(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::DIAG_READBACK, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let devices = answer
        .get("devices")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if devices.is_empty() {
        return Ok(Output::Text("no devices to read back\n".to_string()));
    }
    let mut text = String::new();
    for device in &devices {
        let name = device.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let id = device.get("device_id").and_then(|v| v.as_str()).unwrap_or("?");
        let colors = device
            .get("colors")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        text.push_str(&format!("{name} ({id})\n"));
        for (index, color) in colors.iter().enumerate() {
            text.push_str(&format!("  {index:>4}  {}\n", color.as_str().unwrap_or("?")));
        }
    }
    Ok(Output::Text(text))
}

/// `canvas-rgb diag fail-sensor <cpu|gpu|board:<name>> [--clear]`.
pub fn diag_fail_sensor(api: &dyn Api, source: &str, clear: bool, json: bool) -> Result<Output, CliError> {
    let body = serde_json::json!({ "source": source, "failed": !clear }).to_string();
    let answer = api.call("POST", "/api/v1/diag/fail-sensor", Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else if clear {
        Output::Text(format!("cleared the failure on {source}\n"))
    } else {
        Output::Text(format!("{source} now looks failed\n"))
    })
}

/// Runs one `canvas-rgb diag` command.
pub fn run_diag(api: &dyn Api, command: &DiagCommand, json: bool) -> Result<Output, CliError> {
    match command {
        DiagCommand::Readback => diag_readback(api, json),
        DiagCommand::FailSensor { source, clear } => diag_fail_sensor(api, source, *clear, json),
        // The binary runs these itself: neither needs the daemon.
        DiagCommand::DumpFrames(_) | DiagCommand::Bundle { .. } => {
            Err(CliError::Other("this command runs without the daemon".to_string()))
        }
    }
}
