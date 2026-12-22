//! `canvas-rgb devices ...`

use super::*;

/// `canvas-rgb devices ...`
#[derive(Debug, Subcommand)]
pub enum DevicesCommand {
    /// List the devices with their zones and LED counts.
    List,
}

/// `canvas-rgb devices list`.
pub fn devices_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::DEVICES, None)?;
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

/// Runs one `canvas-rgb devices` command.
pub fn run_devices(api: &dyn Api, command: &DevicesCommand, json: bool) -> Result<Output, CliError> {
    match command {
        DevicesCommand::List => devices_list(api, json),
    }
}
