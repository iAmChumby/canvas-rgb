//! `canvas-rgb displays ...`

use super::*;
use canvas_proto::device::DeviceId;
use canvas_proto::display::{DisplayConfig, DisplaySource, DisplayUnit};

/// `canvas-rgb displays ...`
#[derive(Debug, Subcommand)]
pub enum DisplaysCommand {
    /// List numeric displays, their saved config and what they show now.
    List,
    /// Save what a numeric display shows.
    Set(DisplaySetArgs),
    /// Remove a display's saved config and stop driving it.
    Delete {
        /// The display's id.
        id: String,
    },
    /// Set or clear the number shown on a display using the `api` source.
    Value(DisplayValueArgs),
}

/// `canvas-rgb displays set <id> [--source <s>] [--unit <u>] [--decimals <n>] [--blink-above <v|off>]`
#[derive(Debug, Args)]
pub struct DisplaySetArgs {
    /// The display's id.
    pub id: String,
    /// Source: `cpu-temp`, `gpu-temp`, `board-temp:<sensor>`, `fan-rpm:<header>`, `fixed:<value>` or `api`.
    #[arg(long, value_name = "SOURCE")]
    pub source: Option<String>,
    /// Temperature unit: `celsius` (`c`) or `fahrenheit` (`f`).
    #[arg(long, value_name = "UNIT")]
    pub unit: Option<String>,
    /// Decimal digits to show: 0 or 1. A `fan-rpm` source takes 0, which it gets when this is not given.
    #[arg(long, value_name = "N")]
    pub decimals: Option<u8>,
    /// Blink while the shown value is at or above this number, or `off` to stop blinking.
    #[arg(long, value_name = "VALUE|off", allow_hyphen_values = true)]
    pub blink_above: Option<String>,
}

/// `canvas-rgb displays value <id> [<number>] [--clear]`
#[derive(Debug, Args)]
pub struct DisplayValueArgs {
    /// The display's id.
    pub id: String,
    /// The number to show on the display.
    #[arg(allow_hyphen_values = true, required_unless_present = "clear", conflicts_with = "clear")]
    pub value: Option<f32>,
    /// Clear the value (sends `null`; the display holds what it shows).
    #[arg(long, conflicts_with = "value")]
    pub clear: bool,
}

/// The path of one display.
pub(super) fn display_path(id: &str) -> String {
    format!("{}/{}", canvas_proto::api::routes::DISPLAYS, path_segment(id))
}

/// The path of one display's API value.
pub(super) fn display_value_path(id: &str) -> String {
    format!("{}/value", display_path(id))
}

/// Parses `--source` for `displays set`.
///
/// Empty sensor or header names are passed through so the daemon's own validation refuses them.
pub fn parse_display_source(raw: &str) -> Result<DisplaySource, String> {
    match raw {
        "cpu-temp" => Ok(DisplaySource::CpuTemp),
        "gpu-temp" => Ok(DisplaySource::GpuTemp),
        "api" => Ok(DisplaySource::Api),
        _ if raw.starts_with("board-temp:") => {
            Ok(DisplaySource::BoardTemp { sensor: raw["board-temp:".len()..].to_string() })
        }
        _ if raw.starts_with("fan-rpm:") => {
            Ok(DisplaySource::FanRpm { header: raw["fan-rpm:".len()..].to_string() })
        }
        _ if raw.starts_with("fixed:") => {
            let text = &raw["fixed:".len()..];
            let value: f32 = text
                .parse()
                .map_err(|_| format!("{text:?} is not a number for fixed:<value>"))?;
            if !value.is_finite() {
                return Err("the fixed value must be a finite number".to_string());
            }
            Ok(DisplaySource::Fixed { value })
        }
        _ => Err(format!(
            "unknown source {raw:?}; use cpu-temp, gpu-temp, board-temp:<sensor>, fan-rpm:<header>, fixed:<value> or api"
        )),
    }
}

/// Parses `--unit` for `displays set`.
pub fn parse_display_unit(raw: &str) -> Result<DisplayUnit, String> {
    match raw.to_ascii_lowercase().as_str() {
        "celsius" | "c" => Ok(DisplayUnit::Celsius),
        "fahrenheit" | "f" => Ok(DisplayUnit::Fahrenheit),
        _ => Err(format!("unknown unit {raw:?}; use celsius (c) or fahrenheit (f)")),
    }
}

/// Parses `--blink-above` for `displays set`.
pub fn parse_blink_above(raw: &str) -> Result<Option<f32>, String> {
    if raw.eq_ignore_ascii_case("off") {
        return Ok(None);
    }
    let value: f32 = raw
        .parse()
        .map_err(|_| format!("{raw:?} is not a number or \"off\" for --blink-above"))?;
    if !value.is_finite() {
        return Err("--blink-above must be a finite number or \"off\"".to_string());
    }
    Ok(Some(value))
}

/// `canvas-rgb displays list`.
pub fn displays_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::DISPLAYS, None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(displays_list_text(&answer))
    })
}

/// `canvas-rgb displays set`.
///
/// Reads `GET /displays` first so any flag not given keeps its value on a display that already
/// has a saved config. Does not duplicate the daemon's validation rules.
pub fn displays_set(api: &dyn Api, args: &DisplaySetArgs, json: bool) -> Result<Output, CliError> {
    if args.source.is_none()
        && args.unit.is_none()
        && args.decimals.is_none()
        && args.blink_above.is_none()
    {
        return Err(CliError::Other(
            "give at least one of --source, --unit, --decimals or --blink-above".to_string(),
        ));
    }
    let source = args.source.as_deref().map(parse_display_source).transpose()?;
    let unit = args.unit.as_deref().map(parse_display_unit).transpose()?;
    let blink_above = args.blink_above.as_deref().map(parse_blink_above).transpose()?;

    let listed = api.call("GET", canvas_proto::api::routes::DISPLAYS, None)?;
    // `displays list` knows every display this command may configure: the ones found now, with a
    // default config, and saved configs for displays that are away. An id in neither is refused
    // here, before anything is written, instead of storing a phantom config (#913). The list can
    // be empty right after a start (discovery has not answered yet); then nothing can be judged
    // and a `--source` goes through with a default config, as it did before. The API route itself
    // still accepts a display before it is connected.
    let entry = listed
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| {
            entry.pointer("/config/device").and_then(|v| v.as_str()) == Some(args.id.as_str())
                || entry.pointer("/info/id").and_then(|v| v.as_str()) == Some(args.id.as_str())
        });
    let existing = entry.and_then(|entry| entry.get("config")).cloned();

    let mut config = match existing {
        Some(value) => serde_json::from_value::<DisplayConfig>(value)
            .map_err(|e| CliError::Other(format!("could not read the config of {}: {e}", args.id)))?,
        None
            if (entry.is_some()
                || listed.as_array().is_some_and(|displays| displays.is_empty()))
                && source.is_some() =>
        {
            DisplayConfig {
                rev: 0,
                device: DeviceId(args.id.clone()),
                source: DisplaySource::CpuTemp,
                unit: DisplayUnit::Celsius,
                decimals: 1,
                blink_above: None,
                extra: Default::default(),
            }
        }
        None => {
            return Err(CliError::Other(format!(
                "no display with the id {}; nothing changed",
                args.id
            )));
        }
    };

    if let Some(source) = source {
        // A fan speed has no decimals, so moving to one drops them unless the person names a number.
        if matches!(source, DisplaySource::FanRpm { .. }) {
            config.decimals = 0;
        }
        config.source = source;
    }
    if let Some(unit) = unit {
        config.unit = unit;
    }
    if let Some(decimals) = args.decimals {
        config.decimals = decimals;
    }
    if let Some(blink_above) = blink_above {
        config.blink_above = blink_above;
    }

    let body = serde_json::to_string(&config).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PUT", &display_path(&args.id), Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(display_config_text(&args.id, &answer))
    })
}

/// `canvas-rgb displays delete <id>`.
pub fn displays_delete(api: &dyn Api, id: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("DELETE", &display_path(id), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("removed {id}\n"))
    })
}

/// `canvas-rgb displays value <id> <number>` or `canvas-rgb displays value <id> --clear`.
pub fn displays_value(api: &dyn Api, args: &DisplayValueArgs, json: bool) -> Result<Output, CliError> {
    let value = if args.clear {
        None
    } else {
        let number = args.value.ok_or_else(|| {
            CliError::Other("give a number or --clear".to_string())
        })?;
        if !number.is_finite() {
            return Err(CliError::Other("the value must be a finite number".to_string()));
        }
        Some(number)
    };
    let body = serde_json::to_string(&canvas_proto::api::SetDisplayValue { value })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PUT", &display_value_path(&args.id), Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(match value {
            Some(number) => format!("{}: {number}\n", args.id),
            None => format!("{}: cleared\n", args.id),
        })
    })
}

fn source_text(source: &serde_json::Value) -> String {
    match source.get("kind").and_then(|v| v.as_str()) {
        Some("cpu_temp") => "cpu-temp".to_string(),
        Some("gpu_temp") => "gpu-temp".to_string(),
        Some("board_temp") => format!("board-temp:{}", str_of(source, "sensor")),
        Some("fan_rpm") => format!("fan-rpm:{}", str_of(source, "header")),
        Some("fixed") => match source.get("value").and_then(|v| v.as_f64()) {
            Some(v) => format!("fixed:{v}"),
            None => "fixed:?".to_string(),
        },
        Some("api") => "api".to_string(),
        _ => "?".to_string(),
    }
}

fn unit_text(unit: Option<&str>) -> &'static str {
    match unit {
        Some("celsius") => "C",
        Some("fahrenheit") => "F",
        _ => "?",
    }
}

/// The text `displays list` prints.
pub fn displays_list_text(answer: &serde_json::Value) -> String {
    let displays = answer.as_array().cloned().unwrap_or_default();
    if displays.is_empty() {
        return "no displays\n".to_string();
    }
    let mut text = format!(
        "{:<24} {:<20} {:<18} {:<4} {:<4} {:<10} STATUS\n",
        "ID", "NAME", "SOURCE", "UNIT", "DEC", "SHOWN"
    );
    for entry in &displays {
        let info = entry.get("info").unwrap_or(&serde_json::Value::Null);
        let config = entry.get("config").unwrap_or(&serde_json::Value::Null);
        let id = str_of(info, "id");
        let name = str_of(info, "name");
        let source = source_text(config.get("source").unwrap_or(&serde_json::Value::Null));
        let unit = unit_text(config.get("unit").and_then(|v| v.as_str()));
        let decimals = config.get("decimals").and_then(|v| v.as_u64()).unwrap_or(0);
        let shown = match entry.get("shown").filter(|v| !v.is_null()) {
            Some(s) => match s.get("value").and_then(|v| v.as_f64()) {
                Some(v) => {
                    let dec = s.get("decimals").and_then(|d| d.as_u64()).unwrap_or(decimals) as usize;
                    let blink = if s.get("blink").and_then(|b| b.as_bool()).unwrap_or(false) {
                        " (blink)"
                    } else {
                        ""
                    };
                    format!("{v:.dec$}{blink}")
                }
                None => "-".to_string(),
            },
            None => "-".to_string(),
        };
        let status = if let Some(vendor) = info.get("blocked_by").and_then(|v| v.as_str()) {
            format!("blocked by {vendor}")
        } else if info.get("connected").and_then(|v| v.as_bool()).unwrap_or(false) {
            "connected".to_string()
        } else {
            "closed".to_string()
        };
        text.push_str(&format!(
            "{id:<24} {name:<20} {source:<18} {unit:<4} {decimals:<4} {shown:<10} {status}\n"
        ));
    }
    text
}

/// The text `displays set` prints.
pub fn display_config_text(id: &str, answer: &serde_json::Value) -> String {
    let source = source_text(answer.get("source").unwrap_or(&serde_json::Value::Null));
    let unit = unit_text(answer.get("unit").and_then(|v| v.as_str()));
    let decimals = answer.get("decimals").and_then(|v| v.as_u64()).unwrap_or(0);
    let blink = match answer.get("blink_above").and_then(|v| v.as_f64()) {
        Some(v) => format!(", blink above {v}"),
        None => String::new(),
    };
    format!("{id}: {source}, {unit}, {decimals} decimals{blink}\n")
}

/// Runs one `canvas-rgb displays` command.
pub fn run_displays(api: &dyn Api, command: &DisplaysCommand, json: bool) -> Result<Output, CliError> {
    match command {
        DisplaysCommand::List => displays_list(api, json),
        DisplaysCommand::Set(args) => displays_set(api, args, json),
        DisplaysCommand::Delete { id } => displays_delete(api, id, json),
        DisplaysCommand::Value(args) => displays_value(api, args, json),
    }
}
