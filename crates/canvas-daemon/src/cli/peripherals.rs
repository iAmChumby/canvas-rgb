//! `canvas-rgb peripherals ...`

use super::*;

/// `canvas-rgb peripherals ...`
#[derive(Debug, Subcommand)]
pub enum PeripheralsCommand {
    /// List the peripherals the adapters see.
    List,
    /// Show one peripheral: what it has, what it holds and what the daemon may do with it.
    Show {
        /// The peripheral's id.
        id: String,
        /// Read the device now for its values, instead of the values it holds.
        #[arg(long)]
        fresh: bool,
    },
    /// Turn reads and config writes on or off for one device.
    Access {
        /// The peripheral's id.
        id: String,
        /// Read the device's settings. Off means the daemon never opens it.
        #[arg(long, value_enum)]
        reads: Option<Switch>,
        /// Write config changes to the device. Needs reads.
        #[arg(long, value_enum)]
        writes: Option<Switch>,
    },
    /// Write settings to one peripheral.
    Set(PeripheralSetArgs),
    /// Check the stage of a peripheral read that is running now.
    Read {
        /// The peripheral's id.
        id: String,
    },
    /// Create a first saved profile on a controller with no saved profile.
    CreateProfile {
        /// The peripheral's id.
        id: String,
        /// Check preconditions on a fresh read without saving a copy or writing.
        #[arg(long)]
        dry_run: bool,
    },
}

/// `canvas-rgb peripherals set <id> --prop <key=value>...`
#[derive(Debug, Args)]
pub struct PeripheralSetArgs {
    /// The peripheral's id.
    pub id: String,
    /// A setting to write, as `key=value`. Repeatable.
    #[arg(long = "prop", value_name = "KEY=VALUE", required = true)]
    pub props: Vec<String>,
}

/// `canvas-rgb peripherals list`: the peripherals the adapters see.
///
/// The enumeration opens nothing: a listed peripheral is not one the daemon may touch.
pub fn peripherals_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::PERIPHERALS, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(peripherals_list_text(&answer))
    })
}

/// `canvas-rgb peripherals show <id> [--fresh]`: what the device is, what it has and what it
/// holds now, or freshly read with `--fresh`.
pub fn peripherals_show(api: &dyn Api, id: &str, fresh: bool, json: bool) -> Result<Output, CliError> {
    let mut path = peripheral_path(id);
    if fresh {
        path.push_str("?fresh=true");
    }
    let answer = api.call("GET", &path, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(peripherals_show_text(&answer))
    })
}

/// `canvas-rgb peripherals access <id> --reads on|off --writes on|off`.
///
/// A flag that is not given keeps what it is now, so the daemon is asked for the current
/// access first.
pub fn peripherals_access(
    api: &dyn Api,
    id: &str,
    reads: Option<bool>,
    writes: Option<bool>,
    json: bool,
) -> Result<Output, CliError> {
    if reads.is_none() && writes.is_none() {
        return Err(CliError::Other(
            "give --reads and/or --writes".to_string(),
        ));
    }
    let mut access = PeripheralAccess::default();
    if reads.is_none() || writes.is_none() {
        // One flag only: the other keeps the value it has now.
        let detail = api.call("GET", &peripheral_path(id), None)?;
        let current = detail
            .get("access")
            .cloned()
            .ok_or_else(|| CliError::Other(format!("the daemon did not report the access of {id}")))?;
        access = serde_json::from_value(current)
            .map_err(|e| CliError::Other(format!("could not read the access of {id}: {e}")))?;
    }
    if let Some(reads) = reads {
        access.reads = reads;
    }
    if let Some(writes) = writes {
        access.writes = writes;
    }
    if access.writes && !access.reads {
        return Err(CliError::Other(
            "config writes need reads: turn reads on too".to_string(),
        ));
    }
    let body = serde_json::to_string(&access).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PUT", &access_path(id), Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(peripherals_access_text(id, &answer))
    })
}

/// `canvas-rgb peripherals set <id> --prop <key=value>...`.
///
/// Each value is typed from the schema in `GET /peripherals/{id}`, as `effects activate` does.
/// Access and read-only refusals are left to the daemon.
pub fn peripherals_set(
    api: &dyn Api,
    args: &PeripheralSetArgs,
    json: bool,
) -> Result<Output, CliError> {
    let pairs = parse_prop_args(&args.props)?;
    let detail = api.call("GET", &peripheral_path(&args.id), None)?;
    let properties: Vec<serde_json::Value> = detail
        .get("schema")
        .and_then(|s| s.get("sections"))
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("properties").and_then(|v| v.as_array()))
        .flatten()
        .cloned()
        .collect();
    let mut props = canvas_proto::props::Props::new();
    for (key, raw) in &pairs {
        let Some(kind) = json_prop_kind(&properties, key)? else {
            return Err(CliError::Other(format!(
                "{key} is not a property of this peripheral"
            )));
        };
        let value = parse_prop_value(&kind, raw)
            .map_err(|e| CliError::Other(format!("--prop {key}: {e}")))?;
        props.insert(key.clone(), value);
    }
    let body = serde_json::to_string(&props).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PATCH", &peripheral_path(&args.id), Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(peripherals_set_text(&args.id, &answer))
    })
}

/// `canvas-rgb peripherals read <id>`: the stage of the read that is running now.
pub fn peripherals_read(api: &dyn Api, id: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", &read_path(id), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(peripherals_read_text(id, &answer))
    })
}

/// `canvas-rgb peripherals create-profile <id> [--dry-run]`: create a first saved profile on a
/// controller whose fresh read shows a blank image.
pub fn peripherals_create_profile(
    api: &dyn Api,
    id: &str,
    dry_run: bool,
    json: bool,
) -> Result<Output, CliError> {
    let body = serde_json::json!({ "dry_run": dry_run }).to_string();
    let answer = api.call("POST", &create_profile_path(id), Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let message = answer
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("done");
        Output::Text(format!("{message}\n"))
    })
}

/// The path of one peripheral.
pub(super) fn peripheral_path(id: &str) -> String {
    format!("{}/{}", canvas_proto::api::routes::PERIPHERALS, path_segment(id))
}

/// The path of one peripheral's access.
pub(super) fn access_path(id: &str) -> String {
    format!("{}/access", peripheral_path(id))
}

/// The path of one peripheral's read progress.
pub(super) fn read_path(id: &str) -> String {
    format!("{}/read", peripheral_path(id))
}

/// The path to create a peripheral's first saved profile.
pub(super) fn create_profile_path(id: &str) -> String {
    format!("{}/profile", peripheral_path(id))
}

/// Plain label for a `ConnectionKind` JSON value (#1155).
fn connection_kind_label(value: &serde_json::Value) -> Option<&'static str> {
    match value.as_str()? {
        "receiver_or_cable" => Some("2.4G receiver or cable"),
        "receiver" => Some("2.4G receiver"),
        "bluetooth" => Some("Bluetooth"),
        "cable" => Some("USB cable"),
        "dinput" => Some("DirectInput mode"),
        _ => None,
    }
}

/// Plain text for a peripheral's current connection (#1155).
fn connection_status_text(info: &serde_json::Value) -> String {
    let connected = info.get("connected").and_then(|v| v.as_bool()).unwrap_or(false);
    if !connected {
        return "Not connected".to_string();
    }
    match info.get("connection").and_then(connection_kind_label) {
        Some(label) => format!("Connected over {label}"),
        None => "Connected".to_string(),
    }
}

fn battery_kind_label(value: &serde_json::Value) -> &'static str {
    match value.as_str() {
        Some("exact") => "Exact",
        Some("coarse") => "Rough level",
        _ => "No",
    }
}

fn yes_no(value: Option<bool>) -> &'static str {
    if value == Some(true) { "Yes" } else { "No" }
}

/// The text `peripherals list` prints.
pub fn peripherals_list_text(answer: &serde_json::Value) -> String {
    let peripherals = answer
        .get("peripherals")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if peripherals.is_empty() {
        return "no peripherals\n".to_string();
    }
    let mut text = String::new();
    text.push_str(&format!(
        "{:<26} {:<15} {:<24} {:<10} ID\n",
        "NAME", "KIND", "CONNECTION", "OPEN"
    ));
    for peripheral in &peripherals {
        let name = peripheral.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let kind = peripheral.get("kind").and_then(|v| v.as_str()).unwrap_or("?");
        let conn = peripheral
            .get("connection")
            .and_then(connection_kind_label)
            .unwrap_or_else(|| {
                if peripheral.get("connected").and_then(|v| v.as_bool()).unwrap_or(false) {
                    "-"
                } else {
                    "Not connected"
                }
            });
        let id = peripheral.get("id").and_then(|v| v.as_str()).unwrap_or("?");
        let open = if peripheral.get("connected").and_then(|v| v.as_bool()).unwrap_or(false) {
            "open"
        } else {
            "closed"
        };
        text.push_str(&format!("{name:<26} {kind:<15} {conn:<24} {open:<10} {id}\n"));
    }
    text
}

/// The text `peripherals show <id>` prints.
pub fn peripherals_show_text(answer: &serde_json::Value) -> String {
    let mut text = String::new();
    let info = answer.get("info").cloned().unwrap_or(serde_json::Value::Null);
    let mut row = |key: &str, label: &str| {
        let value = info.get(key).and_then(|v| v.as_str()).unwrap_or("");
        let value = if value.is_empty() { "-" } else { value };
        text.push_str(&format!("{label:<12} {value}\n"));
    };
    row("id", "id");
    row("name", "name");
    row("vendor", "vendor");
    row("kind", "kind");
    row("adapter", "adapter");
    row("serial", "serial");
    row("location", "location");
    let connected = info.get("connected").and_then(|v| v.as_bool()).unwrap_or(false);
    text.push_str(&format!("{:<12} {}\n", "connection", connection_status_text(&info)));
    text.push_str(&format!("{:<12} {}\n", "open", if connected { "yes" } else { "no" }));
    if let Some(read_at_ms) = answer.get("read_at_ms").and_then(|v| v.as_u64()) {
        match answer.get("read_from").and_then(connection_kind_label) {
            Some(from) => text.push_str(&format!("{:<12} {read_at_ms} (over {from})\n", "read")),
            None => text.push_str(&format!("{:<12} {read_at_ms}\n", "read")),
        }
    }
    let access = answer.get("access").cloned().unwrap_or(serde_json::Value::Null);
    let reads = access.get("reads").and_then(|v| v.as_bool()).unwrap_or(false);
    let writes = access.get("writes").and_then(|v| v.as_bool()).unwrap_or(false);
    text.push_str(&format!(
        "{:<12} reads {}, writes {}\n",
        "access",
        if reads { "on" } else { "off" },
        if writes { "on" } else { "off" }
    ));
    match answer.get("problem").and_then(|v| v.as_str()) {
        Some(problem) => text.push_str(&format!("{:<12} {problem}\n", "problem")),
        None => text.push_str(&format!("{:<12} none\n", "problem")),
    }
    if let Some(connections) = info.get("connections").and_then(|v| v.as_array()) {
        let is_controller = info.get("kind").and_then(|v| v.as_str()) == Some("game_controller");
        let is_mouse = info.get("kind").and_then(|v| v.as_str()) == Some("mouse");
        let dinput = answer
            .get("problem")
            .and_then(|v| v.as_str())
            .is_some_and(|p| p.starts_with(canvas_adapters::eightbitdo_ultimate2::DINPUT_CANNOT_SAVE));
        let shown: Vec<&serde_json::Value> = connections
            .iter()
            .filter(|c| !(is_controller && c.get("kind").and_then(|v| v.as_str()) == Some("receiver")))
            .collect();
        if !shown.is_empty() {
            text.push_str("\nWhat each connection can do\n");
            text.push_str(&format!(
                "  {:<24} {:<20} {:<13} {:<15} {:<17} {}\n",
                "Connection", "Buttons and sticks", "Battery", "Read settings", "Change settings", "RGB rings"
            ));
            for c in shown {
                let label = c
                    .get("kind")
                    .and_then(connection_kind_label)
                    .unwrap_or("?");
                let supported = c.get("supported").and_then(|v| v.as_bool()).unwrap_or(true);
                let tried = c.get("tried").and_then(|v| v.as_bool()).unwrap_or(false);
                if !supported {
                    text.push_str(&format!("  {label:<24} Not supported yet\n"));
                } else if !tried {
                    text.push_str(&format!("  {label:<24} Not tried\n"));
                } else {
                    let buttons = if is_mouse {
                        "—"
                    } else {
                        yes_no(c.get("buttons_sticks").and_then(|v| v.as_bool()))
                    };
                    let battery = c.get("battery").map(battery_kind_label).unwrap_or("No");
                    let read = yes_no(c.get("read_settings").and_then(|v| v.as_bool()));
                    // A pad in DInput mode takes no change on the connection in use (#1205).
                    let blocked = dinput && c.get("kind") == info.get("connection");
                    let change = yes_no(c.get("change_settings").and_then(|v| v.as_bool()).map(|v| v && !blocked));
                    let rings = yes_no(c.get("rings").and_then(|v| v.as_bool()).map(|v| v && !blocked));
                    text.push_str(&format!(
                        "  {label:<24} {buttons:<20} {battery:<13} {read:<15} {change:<17} {rings}\n"
                    ));
                }
            }
        }
    }
    let values = answer.get("values").cloned().unwrap_or(serde_json::Value::Null);
    let sections = answer
        .get("schema")
        .and_then(|s| s.get("sections"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for section in &sections {
        let title = section.get("title").and_then(|v| v.as_str()).unwrap_or("");
        text.push_str(&format!("\n{title}\n"));
        for property in section
            .get("properties")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let key = property.get("key").and_then(|v| v.as_str()).unwrap_or("?");
            let kind = property.get("kind").cloned().unwrap_or(serde_json::Value::Null);
            let value = values
                .get(key)
                .map(prop_value_text)
                .unwrap_or_else(|| "-".to_string());
            text.push_str(&format!(
                "  {key:<24} {:<22} {value}\n",
                prop_kind_summary(&kind)
            ));
        }
    }
    text
}

/// The text `peripherals access <id>` prints.
pub fn peripherals_access_text(id: &str, answer: &serde_json::Value) -> String {
    let reads = answer.get("reads").and_then(|v| v.as_bool()).unwrap_or(false);
    let writes = answer.get("writes").and_then(|v| v.as_bool()).unwrap_or(false);
    format!(
        "{id}: reads {}, writes {}\n",
        if reads { "on" } else { "off" },
        if writes { "on" } else { "off" }
    )
}

/// The text `peripherals set <id>` prints.
pub fn peripherals_set_text(id: &str, answer: &serde_json::Value) -> String {
    let mut text = format!("{id}:\n");
    if let Some(map) = answer.as_object() {
        for (key, value) in map {
            text.push_str(&format!("  {key:<24} {}\n", prop_value_text(value)));
        }
    }
    text
}

/// The text `peripherals read <id>` prints.
pub fn peripherals_read_text(id: &str, answer: &serde_json::Value) -> String {
    let stage = str_of(answer, "stage");
    if stage == "reading" {
        let done = answer.get("done").and_then(|v| v.as_u64()).unwrap_or(0);
        let total = answer.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
        if total > 0 {
            return format!("{id}: {stage} ({done}/{total})\n");
        }
        return format!("{id}: {stage} ({done})\n");
    }
    format!("{id}: {stage}\n")
}

/// Runs one `canvas-rgb peripherals` command.
pub fn run_peripherals(api: &dyn Api, command: &PeripheralsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        PeripheralsCommand::List => peripherals_list(api, json),
        PeripheralsCommand::Show { id, fresh } => peripherals_show(api, id, *fresh, json),
        PeripheralsCommand::Access { id, reads, writes } => {
            peripherals_access(api, id, reads.map(Switch::is_on), writes.map(Switch::is_on), json)
        }
        PeripheralsCommand::Set(args) => peripherals_set(api, args, json),
        PeripheralsCommand::Read { id } => peripherals_read(api, id, json),
        PeripheralsCommand::CreateProfile { id, dry_run } => {
            peripherals_create_profile(api, id, *dry_run, json)
        }
    }
}
