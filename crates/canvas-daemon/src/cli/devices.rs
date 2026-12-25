//! `canvas-rgb devices ...`

use super::*;

/// `canvas-rgb devices ...`
#[derive(Debug, Subcommand)]
pub enum DevicesCommand {
    /// List the devices with their zones and LED counts.
    List {
        /// Ask OpenRGB to read the devices again, wait for the new list to apply (status, zones
        /// and frame sinks, as on every refresh) and answer with it. The scene keeps playing and
        /// frames do not wait on it; a changed device set gives the lights new sinks.
        #[arg(long)]
        rescan: bool,
    },
    /// Light one LED (or a few) for about 4 seconds, everything else black, to find the device.
    Identify {
        /// The device's id.
        id: String,
        /// The zone to light the LED in.
        #[arg(long)]
        zone: Option<u32>,
        /// The LED to light, from the start of the zone.
        #[arg(long)]
        led: Option<u32>,
        /// How many LEDs from `--led` to light. One by default.
        #[arg(long)]
        count: Option<u32>,
        /// Stop identifying: put the normal scene back.
        #[arg(long)]
        stop: bool,
    },
    /// Set a resizable zone's LED count.
    Zone {
        /// The device's id.
        id: String,
        /// The zone to resize.
        zone: u32,
        /// The zone's new LED count.
        #[arg(long)]
        leds: u32,
    },
    /// The white balances: one gain per channel per device.
    #[command(subcommand)]
    WhiteBalance(WhiteBalanceCommand),
}

/// `canvas-rgb devices white-balance ...`
#[derive(Debug, Subcommand)]
pub enum WhiteBalanceCommand {
    /// List every device that carries a white balance.
    List,
    /// Set one device's white-balance gains.
    Set {
        /// The device's id, as `devices list` shows it, or a device that already carries a white
        /// balance. An id neither list knows is refused.
        id: String,
        /// The red gain, from 0 to 1.
        #[arg(long)]
        red: f32,
        /// The green gain, from 0 to 1.
        #[arg(long)]
        green: f32,
        /// The blue gain, from 0 to 1.
        #[arg(long)]
        blue: f32,
    },
    /// Clear one device's white balance, back to neutral.
    Clear {
        /// The device's id.
        id: String,
    },
}

/// `canvas-rgb devices list [--rescan]`.
pub fn devices_list(api: &dyn Api, rescan: bool, json: bool) -> Result<Output, CliError> {
    let path = if rescan {
        format!("{}?rescan=1", canvas_proto::api::routes::DEVICES)
    } else {
        canvas_proto::api::routes::DEVICES.to_string()
    };
    let answer = api.call("GET", &path, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let devices = answer
        .get("devices")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if devices.is_empty() {
        return Ok(Output::Text("no devices\n".to_string()));
    }
    let mut text = format!("{:<28} {:<12} {:<22} ID\n", "NAME", "KIND", "ZONES");
    for device in &devices {
        let name = device.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let kind = device.get("kind").and_then(|v| v.as_str()).unwrap_or("?");
        let id = device.get("id").and_then(|v| v.as_str()).unwrap_or("?");
        let zones = device
            .get("zones")
            .and_then(|v| v.as_array())
            .map(|zones| {
                zones
                    .iter()
                    .map(|z| {
                        let index = z.get("index").and_then(|v| v.as_u64()).unwrap_or(0);
                        let leds = z.get("led_count").and_then(|v| v.as_u64()).unwrap_or(0);
                        format!("#{index}:{leds}")
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let total: u64 = device
            .get("zones")
            .and_then(|v| v.as_array())
            .map(|zones| zones.iter().filter_map(|z| z.get("led_count").and_then(|v| v.as_u64())).sum())
            .unwrap_or(0);
        text.push_str(&format!("{:<28} {:<12} {:<22} {} ({} LEDs)\n", name, kind, zones, id, total));
    }
    Ok(Output::Text(text))
}

/// `canvas-rgb devices identify <id> --zone <n> --led <n> [--count <n>]`, or `--stop`.
pub fn devices_identify(
    api: &dyn Api,
    id: &str,
    zone: Option<u32>,
    led: Option<u32>,
    count: Option<u32>,
    stop: bool,
    json: bool,
) -> Result<Output, CliError> {
    if stop && (zone.is_some() || led.is_some() || count.is_some()) {
        return Err(CliError::Other(
            "--stop takes no --zone, --led or --count".to_string(),
        ));
    }
    if !stop && (zone.is_none() || led.is_none()) {
        return Err(CliError::Other(
            "give --zone and --led, or --stop to stop identifying".to_string(),
        ));
    }
    let request = canvas_proto::api::IdentifyRequest {
        zone: zone.unwrap_or(0),
        led: led.unwrap_or(0),
        count,
        stop,
    };
    let body = serde_json::to_string(&request).map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::DEVICE_IDENTIFY.replace("{id}", &path_segment(id));
    let answer = api.call("POST", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else if stop {
        Output::Text(format!("{id}: identify stopped\n"))
    } else {
        Output::Text(format!(
            "{id}: identifying zone {} LED {} ({} LED(s))\n",
            zone.unwrap_or(0),
            led.unwrap_or(0),
            count.unwrap_or(1)
        ))
    })
}

/// `canvas-rgb devices zone <id> <zone> --leds <n>`.
pub fn devices_zone(
    api: &dyn Api,
    id: &str,
    zone: u32,
    leds: u32,
    json: bool,
) -> Result<Output, CliError> {
    let patch = canvas_proto::api::PatchZone { led_count: leds };
    let body = serde_json::to_string(&patch).map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::DEVICE_ZONE
        .replace("{id}", &path_segment(id))
        .replace("{zone}", &zone.to_string());
    let answer = api.call("PATCH", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(devices_zone_text(&answer))
    })
}

/// The text `devices zone` prints.
pub fn devices_zone_text(answer: &serde_json::Value) -> String {
    let id = str_of(answer, "device_id");
    let zone = answer.get("zone").and_then(|v| v.as_u64()).unwrap_or(0);
    let leds = answer.get("led_count").and_then(|v| v.as_u64()).unwrap_or(0);
    format!("{id} zone {zone}: {leds} LEDs\n")
}

/// `canvas-rgb devices white-balance list`.
pub fn devices_white_balance_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::WHITE_BALANCE, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(white_balances_text(&answer))
    })
}

/// Whether `id` is a device this command may set a white balance for: `devices list` knows it
/// now, or a saved light carries it (a device that is away), or a saved white balance already
/// carries it. Anything else is a mistyped id the API would store as a phantom entry (#913).
/// While the daemon is still starting (or OpenRGB is not connected) the held device list is
/// empty and nothing can be judged, so the write goes through as it did before. The API route
/// itself still accepts a device before it is connected.
fn white_balance_device_known(api: &dyn Api, id: &str) -> Result<bool, CliError> {
    let devices = api.call("GET", canvas_proto::api::routes::DEVICES, None)?;
    let listed_devices = devices.get("devices").and_then(|v| v.as_array());
    if listed_devices.is_some_and(|devices| devices.is_empty()) {
        return Ok(true);
    }
    if listed_devices
        .into_iter()
        .flatten()
        .any(|device| device.get("id").and_then(|v| v.as_str()) == Some(id))
    {
        return Ok(true);
    }
    let lights = api.call("GET", canvas_proto::api::routes::LIGHTS, None)?;
    if lights
        .get("lights")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .any(|view| view.pointer("/light/device_id").and_then(|v| v.as_str()) == Some(id))
    {
        return Ok(true);
    }
    let balances = api.call("GET", canvas_proto::api::routes::WHITE_BALANCE, None)?;
    Ok(balances
        .get("devices")
        .and_then(|v| v.as_object())
        .is_some_and(|saved| saved.contains_key(id)))
}

/// `canvas-rgb devices white-balance set <id> --red <0..1> --green <0..1> --blue <0..1>`.
pub fn devices_white_balance_set(
    api: &dyn Api,
    id: &str,
    red: f32,
    green: f32,
    blue: f32,
    json: bool,
) -> Result<Output, CliError> {
    for (channel, gain) in [("red", red), ("green", green), ("blue", blue)] {
        if !gain.is_finite() || !(0.0..=1.0).contains(&gain) {
            return Err(CliError::Other(format!(
                "--{channel} must be a number from 0 to 1, got {gain}"
            )));
        }
    }
    let balance = canvas_proto::color::WhiteBalance { red, green, blue };
    // Neutral gains store nothing and clear a leftover entry, so they need no known device; any
    // other gains are refused for an id neither list knows, before anything is written (#913).
    if balance != canvas_proto::color::WhiteBalance::NEUTRAL && !white_balance_device_known(api, id)? {
        return Err(CliError::Other(format!("no device with the id {id}; nothing changed")));
    }
    let body = serde_json::to_string(&balance).map_err(|e| CliError::Other(e.to_string()))?;
    let path =
        canvas_proto::api::routes::DEVICE_WHITE_BALANCE.replace("{id}", &path_segment(id));
    let answer = api.call("PUT", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(white_balance_text(id, &answer))
    })
}

/// `canvas-rgb devices white-balance clear <id>`.
pub fn devices_white_balance_clear(api: &dyn Api, id: &str, json: bool) -> Result<Output, CliError> {
    let path =
        canvas_proto::api::routes::DEVICE_WHITE_BALANCE.replace("{id}", &path_segment(id));
    let answer = api.call("DELETE", &path, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(white_balance_text(id, &answer))
    })
}

/// The text `devices white-balance list` prints: one line per device that carries a balance.
pub fn white_balances_text(answer: &serde_json::Value) -> String {
    let devices = answer.get("devices").and_then(|v| v.as_object());
    let Some(devices) = devices.filter(|d| !d.is_empty()) else {
        return "no white balances: every device is neutral\n".to_string();
    };
    let mut text = String::new();
    for (id, balance) in devices {
        text.push_str(&white_balance_line(id, balance));
    }
    text
}

/// The text `devices white-balance set|clear <id>` prints for that one device.
pub fn white_balance_text(id: &str, answer: &serde_json::Value) -> String {
    match answer.get("devices").and_then(|d| d.get(id)) {
        Some(balance) => white_balance_line(id, balance),
        None => format!("{id}: neutral (red 1, green 1, blue 1)\n"),
    }
}

fn white_balance_line(id: &str, balance: &serde_json::Value) -> String {
    let gain = |key: &str| balance.get(key).and_then(|v| v.as_f64()).unwrap_or(1.0);
    format!("{id}: red {} green {} blue {}\n", gain("red"), gain("green"), gain("blue"))
}

/// Runs one `canvas-rgb devices` command.
pub fn run_devices(api: &dyn Api, command: &DevicesCommand, json: bool) -> Result<Output, CliError> {
    match command {
        DevicesCommand::List { rescan } => devices_list(api, *rescan, json),
        DevicesCommand::Identify { id, zone, led, count, stop } => {
            devices_identify(api, id, *zone, *led, *count, *stop, json)
        }
        DevicesCommand::Zone { id, zone, leds } => devices_zone(api, id, *zone, *leds, json),
        DevicesCommand::WhiteBalance(command) => match command {
            WhiteBalanceCommand::List => devices_white_balance_list(api, json),
            WhiteBalanceCommand::Set { id, red, green, blue } => {
                devices_white_balance_set(api, id, *red, *green, *blue, json)
            }
            WhiteBalanceCommand::Clear { id } => devices_white_balance_clear(api, id, json),
        },
    }
}
