//! `canvas-rgb settings ...`, `about`, `safe-start`, `faults ...`, `setup ...` and `quit`.

use super::*;

/// The setting keys `settings set` may name, in the order `settings show` prints them. `rev` is
/// not one: the daemon sets it, and a write names the rev it was made from as `expected_rev`.
pub(super) const SETTINGS_KEYS: &[&str] =
    &["fps", "black_on_lock", "on_quit", "boot_color", "brightness", "power", "warmth"];

/// `canvas-rgb settings ...`
#[derive(Debug, Subcommand)]
pub enum SettingsCommand {
    /// Show the settings.
    Show,
    /// Change settings: `key=value` pairs, or a whole document from `--from <file>`.
    Set(SettingsSetArgs),
}

/// `canvas-rgb settings set <key=value>... [--from <file>]`
#[derive(Debug, Args)]
pub struct SettingsSetArgs {
    /// The settings to change, as `key=value` pairs. Give at least one, or use `--from`.
    #[arg(value_name = "KEY=VALUE")]
    pub pairs: Vec<String>,
    /// A JSON file holding the whole settings document, as `settings show --json` prints it.
    #[arg(long, value_name = "FILE")]
    pub from: Option<String>,
}

/// `canvas-rgb safe-start on|off`
#[derive(Debug, Args)]
pub struct SafeStartArgs {
    /// On for safe start, off to start normally. The daemon restarts when that changes the mode.
    #[arg(value_enum, value_name = "ON|OFF")]
    pub switch: Switch,
}

/// `canvas-rgb about [--report]`
#[derive(Debug, Args)]
pub struct AboutArgs {
    /// Print the shareable support report instead of the build facts.
    #[arg(long)]
    pub report: bool,
}

/// `canvas-rgb faults ...`
#[derive(Debug, Subcommand)]
pub enum FaultsCommand {
    /// Hide a hardware note. Its key is in `status --json`, under `faults`.
    Dismiss {
        /// The fault's dismissal key, from `status --json`.
        key: String,
    },
    /// Show a hidden hardware note again. Its key is in `status --json`, under `faults`.
    Restore {
        /// The fault's dismissal key, from `status --json`.
        key: String,
    },
}

/// `canvas-rgb setup ...`
#[derive(Debug, Subcommand)]
pub enum SetupCommand {
    /// Dismiss the first-run "size your ARGB headers" panel.
    DismissZonePanel,
    /// Say the first-run onboarding is complete.
    Complete,
}

/// `canvas-rgb settings show`: the settings as one `key  value` row each.
pub fn settings_show(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::SETTINGS, None)?;
    Ok(if json { Output::Json(answer.clone()) } else { Output::Text(settings_text(&answer)) })
}

/// `canvas-rgb settings set <key=value>... [--from <file>]`: changes only the named keys and
/// sends the whole document with the `rev` it read as `expected_rev`, so a save from an older
/// rev is the daemon's `409` and nothing is written. With `--from`, the rev in the file goes
/// when it has one, else the rev just read.
pub fn settings_set(api: &dyn Api, args: &SettingsSetArgs, json: bool) -> Result<Output, CliError> {
    if args.from.is_some() && !args.pairs.is_empty() {
        return Err(CliError::Other(
            "give KEY=VALUE pairs or --from <file>, not both".to_string(),
        ));
    }
    if args.from.is_none() && args.pairs.is_empty() {
        return Err(CliError::Other(
            "give at least one KEY=VALUE pair, or --from <file>".to_string(),
        ));
    }
    // The file is read before anything is asked of the daemon.
    let from_file = match &args.from {
        Some(file) => Some((file.as_str(), read_settings_file(file)?)),
        None => None,
    };
    // Every key and value is checked before anything is asked of the daemon.
    let pairs = if from_file.is_none() {
        let parsed = parse_prop_args(&args.pairs).map_err(CliError::Other)?;
        let mut checked = Vec::with_capacity(parsed.len());
        for (key, raw) in parsed {
            if !SETTINGS_KEYS.contains(&key.as_str()) {
                return Err(CliError::Other(format!(
                    "{key} is not a setting; the settings are: {}",
                    SETTINGS_KEYS.join(", ")
                )));
            }
            let value = settings_value(&key, &raw).map_err(CliError::Other)?;
            checked.push((raw, key, value));
        }
        Some(checked)
    } else {
        None
    };
    let current = api.call("GET", canvas_proto::api::routes::SETTINGS, None)?;
    let read_rev = current.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
    let (document, expected_rev, said) = match (from_file, pairs) {
        (Some((file, document)), _) => {
            let expected = document
                .get("rev")
                .and_then(|v| v.as_u64())
                .unwrap_or(read_rev);
            let said = format!("settings saved from {file}\n");
            (document, expected, said)
        }
        (None, Some(pairs)) => {
            let Some(mut document) = current.as_object().cloned() else {
                return Err(CliError::Other("the daemon's settings were not an object".to_string()));
            };
            let mut said = String::from("settings saved:");
            for (raw, key, value) in pairs {
                document.insert(key.clone(), value);
                said.push_str(&format!(" {key}={raw}"));
            }
            said.push('\n');
            (serde_json::Value::Object(document), read_rev, said)
        }
        (None, None) => unreachable!("one of --from or the pairs was given"),
    };
    let body = document.to_string();
    let path = format!("{}?expected_rev={expected_rev}", canvas_proto::api::routes::SETTINGS);
    let answer = api.call("PUT", &path, Some(&body))?;
    Ok(if json { Output::Json(answer) } else { Output::Text(said) })
}

/// `canvas-rgb about` and `canvas-rgb about --report`.
pub fn about(api: &dyn Api, args: &AboutArgs, json: bool) -> Result<Output, CliError> {
    let path = if args.report {
        canvas_proto::api::routes::ABOUT_REPORT
    } else {
        canvas_proto::api::routes::ABOUT
    };
    let answer = api.call("GET", path, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    if args.report {
        let markdown = answer.get("markdown").and_then(|v| v.as_str()).unwrap_or("?");
        let mut text = markdown.to_string();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        return Ok(Output::Text(text));
    }
    Ok(Output::Text(about_text(&answer)))
}

/// `canvas-rgb safe-start on|off`: asks the daemon to restart in that mode.
pub fn safe_start(api: &dyn Api, on: bool, json: bool) -> Result<Output, CliError> {
    let mode = if on { "safe" } else { "normal" };
    let body = serde_json::json!({ "mode": mode }).to_string();
    let answer = api.call("PUT", canvas_proto::api::routes::SAFE_START, Some(&body))?;
    if json {
        return Ok(Output::Json(answer));
    }
    let restarting = answer.get("restarting").and_then(|v| v.as_bool()).unwrap_or(false);
    let word = if on { "on" } else { "off" };
    let text = if restarting {
        format!("asked for safe start {word}; the daemon restarts in a moment, and canvas-rgb status shows the mode\n")
    } else {
        format!("safe start is already {word}\n")
    };
    Ok(Output::Text(text))
}

/// `canvas-rgb faults dismiss <key>`.
pub fn faults_dismiss(api: &dyn Api, key: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("POST", &fault_path(key), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("dismissed {key}\n"))
    })
}

/// `canvas-rgb faults restore <key>`: the note shows again.
pub fn faults_restore(api: &dyn Api, key: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("DELETE", &fault_path(key), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("restored {key}\n"))
    })
}

/// `canvas-rgb setup dismiss-zone-panel`.
pub fn setup_dismiss_zone_panel(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("POST", canvas_proto::api::routes::DISMISS_ZONE_PANEL, None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text("zone panel dismissed\n".to_string())
    })
}

/// `canvas-rgb setup complete`.
pub fn setup_complete(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("POST", canvas_proto::api::routes::ONBOARDING_COMPLETE, None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text("onboarding complete\n".to_string())
    })
}

/// `canvas-rgb quit`: ends the daemon. The daemon may close the connection as it answers; when
/// it does and a `status` ask then finds no daemon, the quit worked and this exits 0.
pub fn quit(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    match api.call("POST", canvas_proto::api::routes::QUIT, None) {
        Ok(answer) => Ok(if json {
            Output::Json(answer)
        } else {
            Output::Text("quitting\n".to_string())
        }),
        Err(error @ (CliError::Api { .. } | CliError::NotRunning(_) | CliError::NotTrusted(_))) => {
            Err(error)
        }
        Err(error) => match api.call("GET", canvas_proto::api::routes::STATUS, None) {
            Err(CliError::NotRunning(_) | CliError::NotTrusted(_)) => Ok(if json {
                Output::Json(serde_json::json!({ "quitting": true }))
            } else {
                Output::Text("quitting\n".to_string())
            }),
            _ => Err(error),
        },
    }
}

/// Runs one `canvas-rgb settings` command.
pub fn run_settings(api: &dyn Api, command: &SettingsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        SettingsCommand::Show => settings_show(api, json),
        SettingsCommand::Set(args) => settings_set(api, args, json),
    }
}

/// Runs one `canvas-rgb faults` command.
pub fn run_faults(api: &dyn Api, command: &FaultsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        FaultsCommand::Dismiss { key } => faults_dismiss(api, key, json),
        FaultsCommand::Restore { key } => faults_restore(api, key, json),
    }
}

/// Runs one `canvas-rgb setup` command.
pub fn run_setup(api: &dyn Api, command: &SetupCommand, json: bool) -> Result<Output, CliError> {
    match command {
        SetupCommand::DismissZonePanel => setup_dismiss_zone_panel(api, json),
        SetupCommand::Complete => setup_complete(api, json),
    }
}

/// The path of one fault's dismissal.
fn fault_path(key: &str) -> String {
    canvas_proto::api::routes::FAULT_DISMISS.replace("{key}", &path_segment(key))
}

/// The settings as `settings show` prints them: one row per key, then the rev.
pub(super) fn settings_text(answer: &serde_json::Value) -> String {
    let mut out = String::new();
    for key in SETTINGS_KEYS {
        if let Some(value) = answer.get(key) {
            out.push_str(&format!("{key:<14} {}\n", settings_value_text(value)));
        }
    }
    if let Some(rev) = answer.get("rev").and_then(|v| v.as_u64()) {
        out.push_str(&format!("{:<14} {rev}\n", "rev"));
    }
    out
}

/// One setting's value as text: `none` for a null `boot_color`, the string itself otherwise.
fn settings_value_text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "none".to_string(),
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The build facts as `about` prints them.
fn about_text(answer: &serde_json::Value) -> String {
    let shown = |key: &str| match answer.get(key) {
        Some(serde_json::Value::String(text)) => text.clone(),
        _ => "unknown".to_string(),
    };
    format!(
        "version        {}\ncommit         {}\nbuilt          {}\nos             {}\nservice        {}\nlast exit      {}\n",
        shown("version"),
        shown("commit"),
        shown("build_date"),
        shown("os"),
        shown("service_version"),
        shown("last_exit"),
    )
}

/// A `key=value` pair's value as the JSON the settings document carries, checked against the
/// key's own kind. The daemon's ranges still apply on its side.
fn settings_value(key: &str, raw: &str) -> Result<serde_json::Value, String> {
    let number = |raw: &str| -> Result<serde_json::Value, String> {
        raw.parse::<u64>()
            .map(serde_json::Value::from)
            .map_err(|_| format!("{key}: {raw:?} is not a number"))
    };
    match key {
        "fps" | "brightness" | "warmth" => number(raw),
        "black_on_lock" => match raw.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Ok(serde_json::Value::Bool(true)),
            "false" | "no" | "off" | "0" => Ok(serde_json::Value::Bool(false)),
            _ => Err(format!("black_on_lock: {raw:?} is not a boolean (true or false)")),
        },
        "power" => match raw {
            "running" | "paused" => Ok(serde_json::Value::String(raw.to_string())),
            _ => Err(format!("power: {raw:?} is not one of running, paused")),
        },
        "on_quit" => match raw {
            "black" | "leave_last_frame" => Ok(serde_json::Value::String(raw.to_string())),
            _ => Err(format!("on_quit: {raw:?} is not one of black, leave_last_frame")),
        },
        "boot_color" => {
            if raw == "none" || raw == "null" {
                return Ok(serde_json::Value::Null);
            }
            let color: canvas_proto::Rgb8 =
                raw.parse().map_err(|e| format!("boot_color: {e}"))?;
            Ok(serde_json::json!(color))
        }
        _ => Err(format!("{key} is not a setting")),
    }
}

/// A `--from` file's settings document: the JSON in the file, unwrapped when it wraps the
/// document under `settings` (or `current`), refused when it is not an object.
fn read_settings_file(file: &str) -> Result<serde_json::Value, CliError> {
    // Read through the daemon's one read path, so a file over the size cap is refused (#635).
    let bytes = crate::paths::read_checked(std::path::Path::new(file))
        .map_err(|e| CliError::Other(format!("could not read {file}: {e}")))?
        .ok_or_else(|| CliError::Other(format!("could not read {file}: it does not exist")))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| CliError::Other(format!("{file} is not text (UTF-8)")))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| CliError::Other(format!("{file} is not valid JSON: {e}")))?;
    let document = match value.get("settings").or_else(|| value.get("current")) {
        Some(inner) if inner.is_object() => inner.clone(),
        _ => value,
    };
    if !document.is_object() {
        return Err(CliError::Other(format!("{file} does not hold a settings object")));
    }
    Ok(document)
}
