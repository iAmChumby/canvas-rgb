//! `canvas-rgb diag ...`

use super::*;
use canvas_diag::diagnose;
use canvas_proto::api::{DiagReport, ProblemKind};

/// `canvas-rgb diag ...`
#[derive(Debug, Subcommand)]
pub enum DiagCommand {
    /// Look for the usual causes when something does not work. Changes nothing, needs no
    /// administrator, and works while canvas-rgb is not answering.
    Check {
        /// `service_down`, `lights_not_working`, `device_missing`, `fans_not_working` or
        /// `other`. Without it, every check runs.
        #[arg(long)]
        problem: Option<String>,
    },
    /// Dump the colors as the hardware reports them.
    Readback,
    /// Render frames locally, without the daemon.
    DumpFrames(DumpFramesArgs),
    /// Zip the logs and the config. With a daemon running and no `--out`, the daemon writes the
    /// bundle; with `--out`, or with no daemon, it is written locally.
    Bundle {
        /// Write the bundle without asking the daemon. It always goes to the app's own diagnostics
        /// folder, whatever this path says, and the command prints where.
        #[arg(long)]
        out: Option<String>,
        /// List what the bundle would hold. Reads locally if the background service is not running.
        #[arg(long)]
        list: bool,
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

/// `canvas-rgb diag bundle [--out <zip>] [--list]`: the daemon's bundle when it answers, a local
/// bundle when `--out` is given or no daemon is running (including `--list`). A daemon that is up
/// and refuses is an error, never a silent fallback.
pub fn diag_bundle(api: &dyn Api, out: &Option<String>, list: bool, json: bool) -> Result<Output, CliError> {
    diag_bundle_with_local_list(api, out, list, json, || canvas_diag::bundle::Bundle::new().list())
}

/// Same as [`diag_bundle`] with the local `--list` reader injected so tests never touch real
/// app directories.
pub(crate) fn diag_bundle_with_local_list(
    api: &dyn Api,
    out: &Option<String>,
    list: bool,
    json: bool,
    local_list: impl FnOnce() -> canvas_proto::api::DiagBundle,
) -> Result<Output, CliError> {
    if list && out.is_some() {
        return Err(CliError::Other(
            "--list asks what a bundle would hold; give --out or --list, not both".to_string(),
        ));
    }
    if list {
        let answer = match api.call("GET", canvas_proto::api::routes::DIAG_BUNDLE, None) {
            Ok(answer) => answer,
            // No background service answered: the token was never sent, so list locally. Any
            // other failure is the person's to see, never a silent fallback.
            Err(CliError::NotRunning(_) | CliError::NotTrusted(_)) => {
                serde_json::to_value(local_list()).map_err(|e| CliError::Other(e.to_string()))?
            }
            Err(error) => return Err(error),
        };
        return Ok(if json {
            Output::Json(answer)
        } else {
            Output::Text(diag_bundle_list_text(&answer))
        });
    }
    if out.is_none() {
        match api.call("POST", canvas_proto::api::routes::DIAG_BUNDLE, None) {
            Ok(answer) => {
                return Ok(if json {
                    Output::Json(answer)
                } else {
                    Output::Text(diag_bundle_written_text(&answer))
                });
            }
            // No daemon answered: the token was never sent, so the bundle is written locally,
            // exactly as `diag bundle` always was. Any other failure is the person's to see.
            Err(CliError::NotRunning(_) | CliError::NotTrusted(_)) => {}
            Err(error) => return Err(error),
        }
    }
    local_bundle(out, json)
}

/// `canvas-rgb diag bundle` written here: the bundle writer of `canvas-daemon`, unchanged.
fn local_bundle(out: &Option<String>, json: bool) -> Result<Output, CliError> {
    let target = match out {
        Some(path) => std::path::PathBuf::from(path),
        None => std::env::current_dir()
            .map_err(|e| CliError::Other(e.to_string()))?
            .join(format!("canvas-rgb-diag-{}.zip", crate::storage::timestamp())),
    };
    let path = crate::bundle::write_bundle(&target).map_err(|e| CliError::Other(e.to_string()))?;
    Ok(if json {
        Output::Json(serde_json::json!({ "path": path.display().to_string() }))
    } else {
        Output::Text(format!("wrote {}\n", path.display()))
    })
}

/// The files a bundle would hold, one per line.
fn diag_bundle_list_text(answer: &serde_json::Value) -> String {
    let mut text = String::new();
    if let Some(files) = answer.get("files").and_then(|v| v.as_array()) {
        for file in files {
            let name = file.get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let bytes = file.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
            text.push_str(&format!("{name}  {bytes}\n"));
        }
    }
    text
}

/// Where the daemon wrote the bundle.
fn diag_bundle_written_text(answer: &serde_json::Value) -> String {
    match answer.get("path").and_then(|v| v.as_str()) {
        Some(path) => format!("wrote {path}\n"),
        None => "wrote the diagnostics bundle\n".to_string(),
    }
}

/// `canvas-rgb diag check [--problem <kind>]`: the daemon's checks when it gives a report, the
/// same checks run here (`local`) when it does not, as the tray does.
pub fn diag_check(
    api: &dyn Api,
    problem: Option<&str>,
    json: bool,
    local: impl FnOnce(ProblemKind) -> DiagReport,
) -> Result<Output, CliError> {
    let problem = match problem {
        None => ProblemKind::Other,
        Some(name) => diagnose::parse_problem(name).ok_or_else(|| {
            CliError::Other(format!(
                "there is no problem called {name}; give service_down, lights_not_working, \
                 device_missing, fans_not_working or other"
            ))
        })?,
    };
    let name = serde_json::to_value(problem).map_err(|e| CliError::Other(e.to_string()))?;
    let path = format!("{}?problem={}", canvas_proto::api::routes::DIAG_CHECK, name.as_str().unwrap_or("other"));
    let asked = api.call("GET", &path, None).and_then(|answer| {
        serde_json::from_value(answer).map_err(|e| CliError::Other(format!("the answer was not a report: {e}")))
    });
    let report = diagnose::or_checked_here(asked, problem, local);
    Ok(if json {
        Output::Json(serde_json::to_value(&report).map_err(|e| CliError::Other(e.to_string()))?)
    } else {
        Output::Text(diagnose::to_text(&report))
    })
}

/// Runs one `canvas-rgb diag` command.
pub fn run_diag(api: &dyn Api, command: &DiagCommand, json: bool) -> Result<Output, CliError> {
    match command {
        DiagCommand::Readback => diag_readback(api, json),
        DiagCommand::Check { problem } => {
            diag_check(api, problem.as_deref(), json, |p| diagnose::run_checks_real(p, None))
        }
        DiagCommand::FailSensor { source, clear } => diag_fail_sensor(api, source, *clear, json),
        DiagCommand::Bundle { out, list } => diag_bundle(api, out, *list, json),
        // The binary runs this itself: it needs no daemon.
        DiagCommand::DumpFrames(_) => {
            Err(CliError::Other("this command runs without the daemon".to_string()))
        }
    }
}
