//! `canvas-rgb chains ...`

use super::*;

/// `canvas-rgb chains ...`
#[derive(Debug, Subcommand)]
pub enum ChainsCommand {
    /// List the chains: the resizable headers, with their parts.
    List,
    /// Set up one chain: walk its parts and commit them, or cancel.
    #[command(subcommand)]
    Setup(ChainSetupCommand),
}

/// `canvas-rgb chains setup ...`
#[derive(Debug, Subcommand)]
pub enum ChainSetupCommand {
    /// Start a setup on one header: it raises the header and holds the lights. `commit`, `cancel`
    /// or `empty` ends it, and it cancels itself 6 seconds after the start or the last `light`.
    Start(SetupStartArgs),
    /// End a setup and put the header's earlier length back. `empty` ends one too.
    Cancel(SetupCancelArgs),
    /// Show coloured runs on the header while its setup is open.
    Light(SetupLightArgs),
    /// Save the parts and end the setup.
    Commit(SetupCommitArgs),
    /// End the setup and record that nothing is plugged into the header.
    Empty(SetupEmptyArgs),
}

/// `canvas-rgb chains setup start <device> <zone>`
#[derive(Debug, Args)]
pub struct SetupStartArgs {
    /// The device id, as `chains list` prints it.
    pub device: String,
    /// The zone index on the device.
    pub zone: u32,
}

/// `canvas-rgb chains setup cancel <device> <zone> --session <session>`
#[derive(Debug, Args)]
pub struct SetupCancelArgs {
    /// The device id, as `chains list` prints it.
    pub device: String,
    /// The zone index on the device.
    pub zone: u32,
    /// The setup session `chains setup start` answered with.
    #[arg(long, value_name = "SESSION")]
    pub session: String,
}

/// `canvas-rgb chains setup light <device> <zone> --session <session> --run <start:count:color>...`
#[derive(Debug, Args)]
pub struct SetupLightArgs {
    /// The device id, as `chains list` prints it.
    pub device: String,
    /// The zone index on the device.
    pub zone: u32,
    /// The setup session `chains setup start` answered with.
    #[arg(long, value_name = "SESSION")]
    pub session: String,
    /// One coloured run, `start:count:#rrggbb`; repeat it for each run.
    #[arg(long = "run", value_name = "START:COUNT:COLOR", required = true)]
    pub runs: Vec<String>,
}

/// `canvas-rgb chains setup commit <device> <zone> --session <session> --part <name:leds[:copies]:kind>...`
#[derive(Debug, Args)]
pub struct SetupCommitArgs {
    /// The device id, as `chains list` prints it.
    pub device: String,
    /// The zone index on the device.
    pub zone: u32,
    /// The setup session `chains setup start` answered with.
    #[arg(long, value_name = "SESSION")]
    pub session: String,
    /// One part, `name:leds:kind` or `name:leds:copies:kind`, in chain order; repeat it. The kind
    /// is `fan`, `strip` or `other`, and the name holds no `:`.
    #[arg(long = "part", value_name = "NAME:LEDS[:COPIES]:KIND", required = true)]
    pub parts: Vec<String>,
}

/// `canvas-rgb chains setup empty <device> <zone> --session <session>`
#[derive(Debug, Args)]
pub struct SetupEmptyArgs {
    /// The device id, as `chains list` prints it.
    pub device: String,
    /// The zone index on the device.
    pub zone: u32,
    /// The setup session `chains setup start` answered with.
    #[arg(long, value_name = "SESSION")]
    pub session: String,
}

/// A setup route with `{device}` and `{zone}` filled in.
fn setup_route(route: &str, device: &str, zone: u32) -> String {
    route.replace("{device}", &path_segment(device)).replace("{zone}", &zone.to_string())
}

/// `canvas-rgb chains list`: the resizable headers, one per line, with their parts under each.
pub fn chains_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::CHAINS, None)?;
    Ok(if json { Output::Json(answer.clone()) } else { Output::Text(chains_list_text(&answer)) })
}

/// The chains, one header per line: the device and zone, its state and length, then its parts.
pub(super) fn chains_list_text(answer: &serde_json::Value) -> String {
    let chains = answer.get("chains").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if chains.is_empty() {
        return "no chains\n".into();
    }
    let mut out = String::new();
    for chain in &chains {
        let state = str_of(chain, "state").replace('_', " ");
        let leds = chain.get("leds").and_then(|v| v.as_u64()).unwrap_or_default();
        let min = chain.get("min_leds").and_then(|v| v.as_u64()).unwrap_or_default();
        let max = chain.get("max_leds").and_then(|v| v.as_u64()).unwrap_or_default();
        out.push_str(&format!(
            "{} {} zone {} ({}): {state}, {leds} LEDs ({min}..{max})\n",
            str_of(chain, "device_id"),
            str_of(chain, "device_name"),
            chain.get("zone_index").and_then(|v| v.as_u64()).unwrap_or_default(),
            str_of(chain, "zone_name"),
        ));
        let parts = chain.get("parts").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        for part in &parts {
            let id = part.get("light").and_then(|light| light.get("id")).and_then(|v| v.as_str()).unwrap_or("?");
            out.push_str(&format!(
                "  {}: {} LEDs\n",
                part.get("label").and_then(|v| v.as_str()).unwrap_or(id),
                part.get("led_count").and_then(|v| v.as_u64()).unwrap_or_default()
            ));
        }
    }
    out
}

/// `canvas-rgb chains setup start <device> <zone>`: raises the header to its maximum and opens a
/// setup session that holds the lights. `commit` or `cancel` (or `empty`) ends it.
pub fn chains_setup_start(api: &dyn Api, args: &SetupStartArgs, json: bool) -> Result<Output, CliError> {
    let path = setup_route(canvas_proto::api::routes::CHAIN_SETUP, &args.device, args.zone);
    let answer = api.call("POST", &path, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let started: canvas_proto::api::SetupStarted = serde_json::from_value(answer)
        .map_err(|e| CliError::Other(format!("the daemon's answer was not a setup start: {e}")))?;
    Ok(Output::Text(format!(
        "setup {} on {} zone {}: raised to {} LEDs (was {}); commit or cancel ends it\n",
        started.session, args.device, args.zone, started.raised_to, started.restore_to
    )))
}

/// `canvas-rgb chains setup cancel <device> <zone> --session <session>`: ends the setup and puts
/// the header's earlier length back.
pub fn chains_setup_cancel(api: &dyn Api, args: &SetupCancelArgs, json: bool) -> Result<Output, CliError> {
    let body = serde_json::to_string(&canvas_proto::api::SetupEmpty { session: args.session.clone() })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let path = setup_route(canvas_proto::api::routes::CHAIN_SETUP, &args.device, args.zone);
    let answer = api.call("DELETE", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(setup_end_text("cancelled the setup on", &args.device, args.zone, &answer))
    })
}

/// `canvas-rgb chains setup empty <device> <zone> --session <session>`: ends the setup and records
/// that nothing is plugged into the header.
pub fn chains_setup_empty(api: &dyn Api, args: &SetupEmptyArgs, json: bool) -> Result<Output, CliError> {
    let body = serde_json::to_string(&canvas_proto::api::SetupEmpty { session: args.session.clone() })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let path = setup_route(canvas_proto::api::routes::CHAIN_SETUP_EMPTY, &args.device, args.zone);
    let answer = api.call("POST", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(setup_end_text("ended the setup on", &args.device, args.zone, &answer))
    })
}

/// One line for a setup that ended without a commit: what ended, where, and the length that went
/// back when the answer carries one.
fn setup_end_text(verb: &str, device: &str, zone: u32, answer: &serde_json::Value) -> String {
    match answer.get("leds").and_then(|v| v.as_u64()) {
        Some(leds) => format!("{verb} {device} zone {zone}: {leds} LEDs back\n"),
        None => format!("{verb} {device} zone {zone}\n"),
    }
}

/// One `--run START:COUNT:COLOR` argument, parsed.
fn parse_setup_run(raw: &str) -> Result<canvas_proto::api::SetupRun, CliError> {
    let parts: Vec<&str> = raw.split(':').collect();
    let bad = || CliError::Other(format!("--run {raw:?} is not START:COUNT:COLOR"));
    let [start, count, color] = parts.as_slice() else { return Err(bad()) };
    let start: u32 = start.parse().map_err(|_| bad())?;
    let count: u32 = count.parse().map_err(|_| bad())?;
    let color: canvas_proto::Rgb8 = color.parse().map_err(|e| CliError::Other(format!("--run {raw:?}: {e}")))?;
    Ok(canvas_proto::api::SetupRun { start, count, color })
}

/// `canvas-rgb chains setup light <device> <zone> --session <session> --run ...`: shows the
/// coloured runs on the header, and keeps the session alive.
pub fn chains_setup_light(api: &dyn Api, args: &SetupLightArgs, json: bool) -> Result<Output, CliError> {
    if args.runs.is_empty() {
        return Err(CliError::Other("give at least one --run START:COUNT:COLOR".to_string()));
    }
    let mut runs = Vec::with_capacity(args.runs.len());
    for raw in &args.runs {
        runs.push(parse_setup_run(raw)?);
    }
    let lit: u64 = runs.iter().map(|run| u64::from(run.count)).sum();
    let body = serde_json::to_string(&canvas_proto::api::SetupLight { session: args.session.clone(), runs })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let path = setup_route(canvas_proto::api::routes::CHAIN_SETUP_LIGHT, &args.device, args.zone);
    let answer = api.call("POST", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("lit {lit} LEDs on {} zone {}\n", args.device, args.zone))
    })
}

/// One `--part` argument: `NAME:LEDS:KIND` or `NAME:LEDS:COPIES:KIND`, the kind `fan`, `strip`
/// or `other`. A part name holds no `:`.
fn parse_setup_part(raw: &str) -> Result<canvas_proto::api::SetupPart, CliError> {
    let bad = || {
        CliError::Other(format!(
            "--part {raw:?} is not NAME:LEDS[:COPIES]:KIND with kind fan, strip or other"
        ))
    };
    let fields: Vec<&str> = raw.split(':').collect();
    let (name, leds, copies, kind) = match fields.as_slice() {
        [name, leds, kind] => (*name, *leds, None, *kind),
        [name, leds, copies, kind] => (*name, *leds, Some(*copies), *kind),
        _ => return Err(bad()),
    };
    if name.is_empty() {
        return Err(bad());
    }
    let leds: u32 = leds.parse().map_err(|_| bad())?;
    let copies = match copies {
        Some(copies) => Some(copies.parse().map_err(|_| bad())?),
        None => None,
    };
    let kind = match kind.to_ascii_lowercase().as_str() {
        "fan" => canvas_proto::scene::ChainPartKind::Fan,
        "strip" => canvas_proto::scene::ChainPartKind::Strip,
        "other" => canvas_proto::scene::ChainPartKind::Other,
        _ => return Err(bad()),
    };
    Ok(canvas_proto::api::SetupPart { name: name.to_string(), kind, leds, copies })
}

/// `canvas-rgb chains setup commit <device> <zone> --session <session> --part ...`: saves the
/// parts in chain order, resizes the header to their sum, and ends the setup.
pub fn chains_setup_commit(api: &dyn Api, args: &SetupCommitArgs, json: bool) -> Result<Output, CliError> {
    if args.parts.is_empty() {
        return Err(CliError::Other("give at least one --part NAME:LEDS[:COPIES]:KIND".to_string()));
    }
    let mut parts = Vec::with_capacity(args.parts.len());
    for raw in &args.parts {
        parts.push(parse_setup_part(raw)?);
    }
    let body = serde_json::to_string(&canvas_proto::api::SetupCommit { session: args.session.clone(), parts })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let path = setup_route(canvas_proto::api::routes::CHAIN_SETUP_COMMIT, &args.device, args.zone);
    let answer = api.call("POST", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        let count = answer.get("lights").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let leds = answer.get("final_leds").and_then(|v| v.as_u64()).unwrap_or_default();
        Output::Text(format!(
            "committed {} zone {}: {count} parts, {leds} LEDs\n",
            args.device, args.zone
        ))
    })
}

/// Runs one `canvas-rgb chains` command.
pub fn run_chains(api: &dyn Api, command: &ChainsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        ChainsCommand::List => chains_list(api, json),
        ChainsCommand::Setup(ChainSetupCommand::Start(args)) => chains_setup_start(api, args, json),
        ChainsCommand::Setup(ChainSetupCommand::Cancel(args)) => chains_setup_cancel(api, args, json),
        ChainsCommand::Setup(ChainSetupCommand::Light(args)) => chains_setup_light(api, args, json),
        ChainsCommand::Setup(ChainSetupCommand::Commit(args)) => chains_setup_commit(api, args, json),
        ChainsCommand::Setup(ChainSetupCommand::Empty(args)) => chains_setup_empty(api, args, json),
    }
}
