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
    /// List unsupported HID devices through Windows HID enumeration (metadata access only; no reports sent).
    Unknown,
    /// Open (or print) a filled-in GitHub device support request for an entry from `devices unknown`.
    Request {
        /// The entry number printed by `devices unknown`, starting at 1.
        index: usize,
        /// Print the preview and request address without opening a browser.
        #[arg(long)]
        print: bool,
    },
    /// List untested drivers whose HID device is currently present (opens nothing).
    Drivers,
    /// Switch an untested driver on or off for its device's current firmware release.
    Driver {
        /// The driver's id, as `devices drivers` shows it.
        id: String,
        /// Turn the driver `on` or `off`.
        state: DriverSwitch,
    },
}

/// Switch state for `canvas-rgb devices driver <id> on|off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum DriverSwitch {
    On,
    Off,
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
    let balance = canvas_proto::color::WhiteBalance { red, green, blue, extra: Default::default() };
    // Neutral gains store nothing and clear a leftover entry, so they need no known device; any
    // other gains are refused for an id neither list knows, before anything is written (#913).
    if !balance.is_neutral() && !white_balance_device_known(api, id)? {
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

/// The maximum encoded length of a pre-filled GitHub issue URL, matching `REPORT_URL_MAX`.
pub(crate) const REPORT_URL_MAX: usize = 6000;
const ISSUE_NEW: &str = "https://github.com/iAmChumby/canvas-rgb/issues/new";
const DEVICE_REQUEST_TEMPLATE: &str = "device_support.yml";
const REQUEST_PREVIEW_NOTE: &str =
    "This is what goes into the public request. Edit anything, then post it on GitHub.";

/// Percent-encodes one query component like JavaScript's `encodeURIComponent`.
fn encode_query_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Cuts `value` on UTF-8 character boundaries so its percent-encoded length stays within `budget`.
fn cut_to_encoded(value: &str, budget: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for ch in value.chars() {
        let mut buf = [0u8; 4];
        let width = encode_query_component(ch.encode_utf8(&mut buf)).len();
        if used + width > budget {
            break;
        }
        out.push(ch);
        used += width;
    }
    out
}

fn openrgb_option(in_openrgb: Option<bool>) -> &'static str {
    match in_openrgb {
        Some(true) => "Yes, but it is listed as partial or not working in OpenRGB",
        Some(false) => "No, OpenRGB does not list it",
        None => "I have not checked",
    }
}

fn bus_label(bus: canvas_proto::device::DeviceBus) -> &'static str {
    match bus {
        canvas_proto::device::DeviceBus::Usb => "USB",
        canvas_proto::device::DeviceBus::Bluetooth => "Bluetooth",
        canvas_proto::device::DeviceBus::Unknown => "connection not known",
    }
}

/// Builds the pre-filled `device_support.yml` URL for one unsupported device, capped at
/// [`REPORT_URL_MAX`] encoded characters. Never includes a serial, path or container id.
pub fn build_device_request_url(device: &canvas_proto::device::UnknownDevice) -> (String, Vec<(&'static str, String)>) {
    let product = canvas_diag::scrub::scrub_device_ids(&device.product);
    let vid_pid = format!("VID_{:04X}&PID_{:04X}", device.vid, device.pid);
    let openrgb = openrgb_option(device.in_openrgb).to_string();
    let ifaces = device
        .interfaces
        .iter()
        .map(|i| format!("if={} usage_page=0x{:04X} usage=0x{:04X}", i.interface, i.usage_page, i.usage))
        .collect::<Vec<_>>()
        .join(", ");
    let notes = canvas_diag::scrub::scrub_device_ids(&format!(
        "Connection: {}\nRelease: 0x{:04X}\nInterfaces: {}",
        if device.bus == canvas_proto::device::DeviceBus::Unknown { "not known" } else { bus_label(device.bus) },
        device.release,
        if ifaces.is_empty() { "none" } else { &ifaces }
    ));

    let mut fields: Vec<(&'static str, String)> = vec![
        ("template", DEVICE_REQUEST_TEMPLATE.to_string()),
        ("device", product),
        ("vid-pid", vid_pid),
        ("openrgb", openrgb),
        ("leds-zones", "unknown".to_string()),
        ("notes", notes),
    ];

    let assemble = |f: &[(&'static str, String)]| -> String {
        let query = f
            .iter()
            .map(|(k, v)| format!("{}={}", encode_query_component(k), encode_query_component(v)))
            .collect::<Vec<_>>()
            .join("&");
        format!("{ISSUE_NEW}?{query}")
    };

    for key in ["notes", "device"] {
        if assemble(&fields).len() <= REPORT_URL_MAX {
            break;
        }
        let marker = " (shortened)";
        let idx = fields.iter().position(|(k, _)| *k == key).expect("field exists");
        let cur_len = encode_query_component(&fields[idx].1).len();
        let overhead = assemble(&fields).len() - cur_len;
        let room = REPORT_URL_MAX.saturating_sub(overhead + encode_query_component(marker).len());
        let cut = cut_to_encoded(&fields[idx].1, room);
        fields[idx].1 = format!("{cut}{marker}");
    }

    (assemble(&fields), fields)
}

fn unknown_response(api: &dyn Api) -> Result<(serde_json::Value, canvas_proto::device::UnknownDevicesResponse), CliError> {
    let raw = api.call("GET", canvas_proto::api::routes::DEVICES_UNKNOWN, None)?;
    let parsed: canvas_proto::device::UnknownDevicesResponse = serde_json::from_value(raw.clone())
        .map_err(|e| CliError::Other(format!("could not read unsupported devices: {e}")))?;
    Ok((raw, parsed))
}

fn format_unknown_row(index: usize, device: &canvas_proto::device::UnknownDevice) -> String {
    format!(
        "{index}. {} ({}, {:04X}:{:04X})\n",
        device.product,
        bus_label(device.bus),
        device.vid,
        device.pid,
    )
}

/// `canvas-rgb devices unknown [--json]`.
pub fn devices_unknown(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let (raw, parsed) = unknown_response(api)?;
    if json {
        return Ok(Output::Json(raw));
    }
    if parsed.devices.is_empty() && parsed.other.is_empty() {
        return Ok(Output::Text("No other unsupported devices found.\n".to_string()));
    }
    let mut text = String::new();
    let mut index = 1usize;
    if !parsed.devices.is_empty() {
        text.push_str("Not supported yet\n");
        for device in &parsed.devices {
            text.push_str(&format_unknown_row(index, device));
            index += 1;
        }
    }
    if !parsed.other.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("Other devices\n");
        for device in &parsed.other {
            text.push_str(&format_unknown_row(index, device));
            index += 1;
        }
    }
    Ok(Output::Text(text))
}

/// `canvas-rgb devices request <n> [--print]`.
pub fn devices_request(
    api: &dyn Api,
    index: usize,
    print: bool,
    json: bool,
    open_url: &dyn Fn(&str) -> Result<(), String>,
) -> Result<Output, CliError> {
    if index == 0 {
        return Err(CliError::Other("entry numbers start at 1".to_string()));
    }
    let (_, parsed) = unknown_response(api)?;
    let total = parsed.devices.len() + parsed.other.len();
    let Some(device) = parsed.devices.iter().chain(parsed.other.iter()).nth(index - 1) else {
        return Err(CliError::Other(format!(
            "no unsupported device at #{index} ({total} listed); run `canvas-rgb devices unknown`"
        )));
    };
    let (url, fields) = build_device_request_url(device);
    // The address carries the name, so opening it sends the name to GitHub. A Bluetooth name often
    // holds a person's name: unless the device is known to be USB, the person reads it first.
    let check_name = device.bus != canvas_proto::device::DeviceBus::Usb;
    let open = !print && !json && !check_name;
    if open {
        open_url(&url).map_err(|e| CliError::Other(format!("could not open the browser: {e}")))?;
    }
    if json {
        let mut map = serde_json::Map::new();
        for (k, v) in &fields {
            map.insert((*k).to_string(), serde_json::Value::String(v.clone()));
        }
        return Ok(Output::Json(serde_json::json!({
            "index": index,
            "url": url,
            "fields": map,
            "opened": open,
        })));
    }
    let mut text = format!("{REQUEST_PREVIEW_NOTE}\n");
    for (k, v) in &fields {
        if *k == "template" {
            continue;
        }
        if v.contains('\n') {
            text.push_str(&format!("{k}:\n{v}\n"));
        } else {
            text.push_str(&format!("{k}: {v}\n"));
        }
    }
    text.push_str(&format!("url: {url}\n"));
    if print {
        text.push_str("Not opened (--print).\n");
    } else if check_name {
        text.push_str(
            "Not opened: the name of a Bluetooth device often holds a person's name. Check the device line, then open the address yourself.\n",
        );
    } else {
        text.push_str("Opened in your browser. Nothing is posted until you submit it on GitHub.\n");
    }
    Ok(Output::Text(text))
}

fn open_issue_in_browser(url: &str) -> Result<(), String> {
    if !url.starts_with("https://github.com/iAmChumby/canvas-rgb/issues/new?") {
        return Err("refused unexpected request URL".to_string());
    }
    #[cfg(windows)]
    {
        // token: the caller's own; opens the address checked above in the person's browser.
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        Err("opening a browser is only wired on Windows; use --print".to_string())
    }
}

/// `canvas-rgb devices drivers [--json]`.
pub fn devices_drivers(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::DRIVERS, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let drivers = answer
        .get("drivers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if drivers.is_empty() {
        return Ok(Output::Text("No untested drivers match your devices.\n".to_string()));
    }
    let mut text = String::new();
    for d in &drivers {
        let id = str_of(d, "id");
        let name = str_of(d, "name");
        let vid = d.get("vid").and_then(|v| v.as_u64()).unwrap_or(0);
        let pid = d.get("pid").and_then(|v| v.as_u64()).unwrap_or(0);
        let release = d.get("release").and_then(|v| v.as_u64()).unwrap_or(0);
        let on = d.get("on").and_then(|v| v.as_bool()).unwrap_or(false);
        let waiting = d.get("waiting").and_then(|v| v.as_bool()).unwrap_or(false);
        let state = match (on, waiting) {
            (true, _) => "on",
            (false, true) => "waiting",
            (false, false) => "off",
        };
        text.push_str(&format!("{id}  {name} ({vid:04X}:{pid:04X}, release 0x{release:04X})  {state}\n"));
        if let Some(prev) = d.get("changed_from_release").and_then(|v| v.as_u64()) {
            text.push_str(&format!(
                "  Firmware changed (was 0x{prev:04X}, now 0x{release:04X}); turned off until you enable it again.\n"
            ));
        }
        if let Some(reason) = d.get("blocked_reason").and_then(|v| v.as_str()) {
            text.push_str(&format!("  Blocked: {reason}\n"));
        }
        if let Some(err) = d.get("last_error").and_then(|v| v.as_str()) {
            text.push_str(&format!("  Error: {err}\n"));
        }
    }
    Ok(Output::Text(text))
}

/// `canvas-rgb devices driver <id> on|off [--json]`.
pub fn devices_driver(
    api: &dyn Api,
    id: &str,
    state: DriverSwitch,
    json: bool,
) -> Result<Output, CliError> {
    let on = state == DriverSwitch::On;
    let body = serde_json::to_string(&canvas_proto::device::SetDriverRequest { on })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::DRIVER.replace("{id}", &path_segment(id));
    let answer = api.call("PUT", &path, Some(&body))?;
    if json {
        return Ok(Output::Json(answer));
    }
    let name = str_of(&answer, "name");
    let now = if answer.get("on").and_then(|v| v.as_bool()).unwrap_or(false) { "on" } else { "off" };
    Ok(Output::Text(format!("{name}: {now}\n")))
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
        DevicesCommand::Unknown => devices_unknown(api, json),
        DevicesCommand::Request { index, print } => {
            devices_request(api, *index, *print, json, &open_issue_in_browser)
        }
        DevicesCommand::Drivers => devices_drivers(api, json),
        DevicesCommand::Driver { id, state } => devices_driver(api, id, *state, json),
    }
}
