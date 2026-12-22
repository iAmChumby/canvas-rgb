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

/// `canvas-rgb peripherals show <id>`: what the device is, what it has and what it holds now.
pub fn peripherals_show(api: &dyn Api, id: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", &peripheral_path(id), None)?;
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

/// The path of one peripheral.
pub(super) fn peripheral_path(id: &str) -> String {
    format!("{}/{}", canvas_proto::api::routes::PERIPHERALS, id)
}

/// The path of one peripheral's access.
pub(super) fn access_path(id: &str) -> String {
    format!("{}/access", peripheral_path(id))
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
    text.push_str(&format!("{:<26} {:<15} {:<20} {:<10} ID\n", "NAME", "KIND", "ADAPTER", "OPEN"));
    for peripheral in &peripherals {
        let name = peripheral.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let kind = peripheral.get("kind").and_then(|v| v.as_str()).unwrap_or("?");
        let adapter = peripheral.get("adapter").and_then(|v| v.as_str()).unwrap_or("?");
        let id = peripheral.get("id").and_then(|v| v.as_str()).unwrap_or("?");
        let open = if peripheral.get("connected").and_then(|v| v.as_bool()).unwrap_or(false) {
            "open"
        } else {
            "closed"
        };
        text.push_str(&format!("{name:<26} {kind:<15} {adapter:<20} {open:<10} {id}\n"));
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
    text.push_str(&format!("{:<12} {}\n", "open", if connected { "yes" } else { "no" }));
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

/// Runs one `canvas-rgb peripherals` command.
pub fn run_peripherals(api: &dyn Api, command: &PeripheralsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        PeripheralsCommand::List => peripherals_list(api, json),
        PeripheralsCommand::Show { id } => peripherals_show(api, id, json),
        PeripheralsCommand::Access { id, reads, writes } => {
            peripherals_access(api, id, reads.map(Switch::is_on), writes.map(Switch::is_on), json)
        }
    }
}
