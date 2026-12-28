//! `canvas-rgb fans ...`

use super::*;
use canvas_proto::api::routes;
use canvas_proto::fans::{CurvePoint, FanMode, HotKind, HotLimitStatus, HotLimits, TempSource};

/// `canvas-rgb fans ...`
#[derive(Debug, Subcommand)]
pub enum FansCommand {
    /// Show the fan headers, temperatures and the active profile.
    Status,
    /// Show the fan profile in force, or switch to another.
    Profile {
        /// The profile to switch to. With no name, the current one is printed.
        name: Option<String>,
    },
    /// Set one header's mode. It is written into the active profile.
    Set(FanSetArgs),
    /// Show one saved fan profile: every header's mode.
    ProfileShow {
        /// The profile's name.
        name: String,
    },
    /// Save a fan profile: from a file, or as a copy of the current one.
    ProfileSave(FanProfileSaveArgs),
    /// Delete a fan profile this run saved.
    ProfileDelete(FanProfileDeleteArgs),
    /// Rename a fan profile, whole or not at all (#473). Takes no `--run`.
    ProfileRename(FanProfileRenameArgs),
    /// Set the temperatures not to exceed. A limit you do not name stays as it is.
    Hot(FanHotArgs),
    /// Advanced: control the graphics fans with no motherboard fan chip. Off by default.
    GpuWithoutBoard {
        /// `on`, or `off` to hand the graphics fans back to automatic.
        #[arg(value_enum)]
        switch: SwitchWord,
    },
    /// Say whether a header is on your board.
    Availability {
        /// The header's id, as `fans status` shows it.
        header: String,
        /// `shown`, `hidden`, or `auto` for the board's own list.
        #[arg(value_enum)]
        word: HeaderWord,
    },
    /// Test which fans canvas-rgb can control. Needs a person at this PC.
    Test(FanTestArgs),
}

/// `canvas-rgb fans test [status|cancel]` (#1173).
#[derive(Debug, Args)]
pub struct FanTestArgs {
    /// Optional subcommand: `status` or `cancel`. With none, starts the interactive test.
    #[command(subcommand)]
    pub action: Option<FanTestSubcommand>,
    /// Refused: the fan test needs a person at this PC and never takes `--run`.
    #[arg(long, hide = true)]
    pub run: Option<String>,
}

/// Subcommands of `canvas-rgb fans test`.
#[derive(Debug, Subcommand)]
pub enum FanTestSubcommand {
    /// Show the fan test's progress and results.
    Status,
    /// Stop a running fan test and save nothing.
    Cancel,
}

/// The word `fans gpu-without-board` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SwitchWord {
    On,
    Off,
}

/// `canvas-rgb fans set <header> --bios | --fixed <percent> | --curve <source> --point ...`
#[derive(Debug, Args)]
#[command(group = clap::ArgGroup::new("how").required(true).multiple(false))]
pub struct FanSetArgs {
    /// The header's id, as `fans status` shows it.
    pub header: String,
    /// Give the header back to the BIOS.
    #[arg(long, group = "how")]
    pub bios: bool,
    /// Hold the header at this percent.
    #[arg(long, group = "how", value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(0..=100))]
    pub fixed: Option<u8>,
    /// Follow a curve on this temperature: `cpu`, `gpu` or `board:<name>`.
    #[arg(long, group = "how", value_name = "SOURCE", value_parser = parse_temp_source)]
    pub curve: Option<TempSource>,
    /// One point of the curve, in rising temperature. Give it once per point, 2 to 8 times.
    #[arg(long = "point", value_name = "TEMP:PERCENT", value_parser = parse_curve_point, requires = "curve", conflicts_with = "bios", conflicts_with = "fixed", allow_hyphen_values = true)]
    pub points: Vec<CurvePoint>,
}

/// `canvas-rgb fans profile-save <name> [--from <file>] [--run <run>]`
#[derive(Debug, Args)]
pub struct FanProfileSaveArgs {
    /// The profile's name. An existing profile of that name is replaced.
    pub name: String,
    /// A fan profile as JSON, as `profile-show --json` prints it. Without it, the current profile is copied.
    #[arg(long, value_name = "FILE")]
    pub from: Option<String>,
    /// The run this save belongs to: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: Option<String>,
}

/// `canvas-rgb fans profile-rename <name> <new name> [--dry-run]` (#473 row 4)
///
/// Renames in one call: the daemon pushes one whole config, so the active profile stays active
/// under its new name and nothing changes when the service refuses. Takes no `--run`, like
/// `scenes rename`: it may rename a profile a person made.
#[derive(Debug, Args)]
pub struct FanProfileRenameArgs {
    /// The fan profile's current name.
    pub name: String,
    /// The new name.
    pub new_name: String,
    /// Run the checks and print what would happen; rename nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb fans profile-delete <name> --run <run> [--dry-run]`
#[derive(Debug, Args)]
pub struct FanProfileDeleteArgs {
    /// The profile's name.
    pub name: String,
    /// The run that saved the profile: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Run the checks and print what would happen; delete nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb fans hot [--cpu <c|auto>] [--gpu <c|auto>] [--board <c|auto>]`
#[derive(Debug, Args)]
pub struct FanHotArgs {
    /// The CPU limit in degrees C, or `auto`.
    #[arg(long, value_name = "C|auto", value_parser = parse_hot_value, allow_hyphen_values = true)]
    pub cpu: Option<HotValue>,
    /// The GPU limit in degrees C, or `auto`.
    #[arg(long, value_name = "C|auto", value_parser = parse_hot_value, allow_hyphen_values = true)]
    pub gpu: Option<HotValue>,
    /// The limit for every board sensor in degrees C, or `auto`.
    #[arg(long, value_name = "C|auto", value_parser = parse_hot_value, allow_hyphen_values = true)]
    pub board: Option<HotValue>,
}

/// What `fans hot` was asked for one kind of source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HotValue {
    /// The automatic limit.
    Auto,
    /// The person's own limit, in degrees C.
    Celsius(f32),
}

/// The word on a header: on this board, not on it, or the board table's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum HeaderWord {
    /// Show it anyway.
    Shown,
    /// Not on my board.
    Hidden,
    /// The board table decides.
    Auto,
}

/// `cpu`, `gpu` or `board:<name>`. A board sensor's name is sent as written: the service matches
/// it exactly.
fn parse_temp_source(text: &str) -> Result<TempSource, String> {
    if text.eq_ignore_ascii_case("cpu") {
        return Ok(TempSource::Cpu);
    }
    if text.eq_ignore_ascii_case("gpu") {
        return Ok(TempSource::Gpu);
    }
    match text.split_once(':') {
        Some((kind, name)) if kind.eq_ignore_ascii_case("board") && !name.is_empty() => {
            Ok(TempSource::Board(name.to_string()))
        }
        _ => Err("use cpu, gpu or board:<name>".to_string()),
    }
}

/// A temperature the wire can carry: JSON has no NaN or infinity, and either would arrive as
/// `null`, which in `fans hot` means automatic.
fn parse_celsius(text: &str) -> Result<f32, String> {
    text.parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("{text:?} is not a temperature"))
}

fn parse_curve_point(text: &str) -> Result<CurvePoint, String> {
    let (temp, percent) = text.split_once(':').ok_or_else(|| "use <temp>:<percent>, such as 40:30".to_string())?;
    let percent = percent.parse().map_err(|_| format!("{percent:?} is not a percent"))?;
    Ok(CurvePoint { temp_c: parse_celsius(temp)?, percent })
}

fn parse_hot_value(text: &str) -> Result<HotValue, String> {
    if text.eq_ignore_ascii_case("auto") {
        Ok(HotValue::Auto)
    } else {
        parse_celsius(text).map(HotValue::Celsius)
    }
}

/// `canvas-rgb fans status`: the fan headers, the temperatures and the active profile.
///
/// The JSON answer is the API's own, unchanged: it carries every field, `available`
/// among them. The text is the table below.
pub fn fans_status(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::FANS, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(fans_status_text(&answer))
    })
}

/// The text `fans status` prints.
///
/// The MODE column says what the chip is doing. A header that is not on this board
/// (`available: false`, issue #153) says that and nothing else: the asked mode is left
/// out, because nothing was asked of a header that is not wired up.
pub fn fans_status_text(answer: &serde_json::Value) -> String {
    let mut text = String::new();
    text.push_str(&format!(
        "chip          {}\n",
        answer
            .get("chip")
            .and_then(|v| v.as_str())
            .unwrap_or("not detected")
    ));
    text.push_str(&format!(
        "profile       {}\n",
        answer
            .get("active_profile")
            .and_then(|v| v.as_str())
            .unwrap_or("?")
    ));
    text.push_str(&format!(
        "floor         {}%\n",
        answer
            .get("floor_percent")
            .and_then(|v| v.as_u64())
            .unwrap_or(0)
    ));
    let headers = answer
        .get("headers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if headers.is_empty() {
        text.push_str("no fan headers\n");
    } else {
        text.push_str(&format!(
            "{:<14} {:<10} {:<8} MODE\n",
            "HEADER", "RPM", "DUTY"
        ));
        let read_only = answer.get("read_only").and_then(|v| v.as_bool()).unwrap_or(false);
        let hide_speeds = answer
            .get("test")
            .and_then(|t| t.get("phase"))
            .and_then(|v| v.as_str())
            .is_some_and(|p| matches!(p, "measuring" | "spinning" | "restoring" | "asking"));
        for header in &headers {
            let id = header.get("id").and_then(|v| v.as_str()).unwrap_or("?");
            let rpm = if hide_speeds {
                "-".into()
            } else {
                header
                    .get("rpm")
                    .and_then(|v| v.as_u64())
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "-".into())
            };
            let duty = if hide_speeds {
                "-".into()
            } else {
                header
                    .get("pwm_percent")
                    .and_then(|v| v.as_u64())
                    .map(|v| format!("{v}%"))
                    .unwrap_or_else(|| "-".into())
            };
            text.push_str(&format!(
                "{:<14} {:<10} {:<8} {}\n",
                id,
                rpm,
                duty,
                header_mode_text(header, read_only)
            ));
        }
    }
    // Issue #925: with no board chip a header left on BIOS shows no reason above, so say it here.
    let graphics_only = !headers.is_empty()
        && headers.iter().all(|h| str_of(h, "id").starts_with(canvas_proto::fans::GPU_FAN_HEADER_PREFIX));
    if graphics_only {
        if answer.get("gpu_fans_without_board").and_then(|v| v.as_bool()) == Some(true) {
            text.push_str("graphics fans are controlled without a motherboard fan chip (advanced setting on)\n");
        } else if let Some(reason) = headers[0].get("override_reason").and_then(|v| v.as_str()) {
            text.push_str(&format!("{reason}\nturn it on with: canvas-rgb fans gpu-without-board on\n"));
        }
    }
    let temps = answer
        .get("temps")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for temp in &temps {
        let label = temp.get("label").and_then(|v| v.as_str()).unwrap_or("?");
        let celsius = temp
            .get("celsius")
            .and_then(|v| v.as_f64())
            .map(|v| format!("{v:.1} C"))
            .unwrap_or_else(|| "-".into());
        text.push_str(&format!("{:<14} {celsius}\n", label));
    }
    text
}

/// The MODE column of one fan header.
///
/// A header that is not on this board is read first and says so: it is never written,
/// so nothing was asked of it and the BIOS is not refusing anything. Every other header
/// says what the chip is doing; what was asked is shown only when it differs. On a board
/// canvas-rgb only reads, what drives the header is unknown (#1085).
pub(super) fn header_mode_text(header: &serde_json::Value, read_only: bool) -> String {
    let available = header
        .get("available")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    if !available {
        return "not on this board".to_string();
    }
    let asked = describe_mode(header.get("mode"));
    let on_bios = header
        .get("on_bios")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let reason = header.get("override_reason").and_then(|v| v.as_str());
    let doing = if read_only { "read only" } else { "BIOS" };
    match (on_bios, asked.as_str(), reason) {
        (true, "BIOS", _) => doing.to_string(),
        (true, _, Some(reason)) => format!("{doing} (asked {asked}; {reason})"),
        (true, _, None) => format!("{doing} (asked {asked})"),
        (false, _, Some(reason)) => format!("{asked} ({reason})"),
        (false, _, None) => asked,
    }
}

/// A one-line description of a fan mode.
pub(super) fn describe_mode(mode: Option<&serde_json::Value>) -> String {
    let Some(mode) = mode else {
        return "?".into();
    };
    match mode.get("mode").and_then(|v| v.as_str()) {
        Some("bios") => "BIOS".into(),
        Some("fixed") => {
            let percent = mode.get("percent").and_then(|v| v.as_u64()).unwrap_or(0);
            format!("fixed {percent}%")
        }
        Some("curve") => {
            let points = mode
                .get("points")
                .and_then(|v| v.as_array())
                .map(|p| p.len())
                .unwrap_or(0);
            format!("curve ({points} points)")
        }
        _ => "?".into(),
    }
}

/// `canvas-rgb fans profile <name>`.
pub fn fans_profile(api: &dyn Api, name: &str, json: bool) -> Result<Output, CliError> {
    let body = serde_json::json!({ "name": name }).to_string();
    let answer = api.call("PATCH", canvas_proto::api::routes::FAN_PROFILE, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("the fan profile is {name}\n"))
    })
}

/// `canvas-rgb fans profile`: the profile in force.
pub fn fans_profile_show(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", routes::FAN_PROFILE, None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("the fan profile is {}\n", str_of(&answer, "name")))
    })
}

/// `canvas-rgb fans set <header> ...`.
///
/// The daemon and the service own every limit, so the mode goes out as asked. A header's mode is
/// saved in the active profile, and the text names that profile.
pub fn fans_set(api: &dyn Api, args: &FanSetArgs, json: bool) -> Result<Output, CliError> {
    let mode = if let Some(source) = &args.curve {
        FanMode::Curve { source: source.clone(), points: args.points.clone() }
    } else if let Some(percent) = args.fixed {
        FanMode::Fixed { percent }
    } else {
        FanMode::Bios
    };
    let body = serde_json::to_string(&mode).map_err(|e| CliError::Other(e.to_string()))?;
    let path = routes::FAN_HEADER.replace("{h}", &path_segment(&args.header));
    let answer = api.call("PATCH", &path, Some(&body))?;
    if json {
        return Ok(Output::Json(answer));
    }
    let asked = describe_mode(serde_json::to_value(&mode).ok().as_ref());
    // The write has happened, so a name that cannot be read is not a failed command.
    let profile = match api.call("GET", routes::FAN_PROFILE, None) {
        Ok(current) => format!("the fan profile {}", str_of(&current, "name")),
        Err(e) => format!("the active fan profile (its name could not be read: {e})"),
    };
    Ok(Output::Text(format!("{} is {asked}, saved in {profile}\n", args.header)))
}

/// `canvas-rgb fans hot [--cpu <c|auto>] [--gpu <c|auto>] [--board <c|auto>]`.
///
/// The route refuses a body that leaves a limit out, so the limits the person set are read
/// first and all three are sent back, with null for automatic on every kind that was not named.
pub fn fans_hot(api: &dyn Api, args: &FanHotArgs, json: bool) -> Result<Output, CliError> {
    if args.cpu.is_none() && args.gpu.is_none() && args.board.is_none() {
        return Err(CliError::Other("give --cpu, --gpu or --board; nothing was changed".to_string()));
    }
    let status = api.call("GET", routes::FANS, None)?;
    let rows: Vec<HotLimitStatus> = status
        .get("hot")
        .and_then(|hot| serde_json::from_value(hot.clone()).ok())
        .unwrap_or_default();
    let limit = |kind: HotKind, asked: Option<HotValue>| match asked {
        Some(HotValue::Auto) => Ok(None),
        Some(HotValue::Celsius(c)) => Ok(Some(c)),
        None => rows
            .iter()
            .find(|row| row.kind == kind)
            .map(|row| row.user_set.then_some(row.limit_c))
            .ok_or_else(|| {
                CliError::Other(
                    "the daemon did not report the limits in force, so give --cpu, --gpu and --board; nothing was changed"
                        .to_string(),
                )
            }),
    };
    let limits = HotLimits {
        cpu_c: limit(HotKind::Cpu, args.cpu)?,
        gpu_c: limit(HotKind::Gpu, args.gpu)?,
        board_c: limit(HotKind::Board, args.board)?,
    };
    let body = serde_json::to_string(&limits).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PUT", routes::FAN_HOT, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(fans_hot_text(&answer))
    })
}

/// The text `fans hot` prints: the limit in force for each kind, and whose it is.
fn fans_hot_text(answer: &serde_json::Value) -> String {
    let mut text = String::new();
    for row in answer.get("hot").and_then(|v| v.as_array()).into_iter().flatten() {
        let limit = row.get("limit_c").and_then(|v| v.as_f64()).unwrap_or_default();
        let whose = if row.get("user_set").and_then(|v| v.as_bool()) == Some(true) { "yours" } else { "automatic" };
        text.push_str(&format!("{:<6} {limit} C ({whose})\n", str_of(row, "kind")));
    }
    text
}

/// `canvas-rgb fans availability <header> shown|hidden|auto`.
pub fn fans_availability(api: &dyn Api, header: &str, word: HeaderWord, json: bool) -> Result<Output, CliError> {
    let (available, said) = match word {
        HeaderWord::Shown => (Some(true), "shown"),
        HeaderWord::Hidden => (Some(false), "hidden as not on this board"),
        HeaderWord::Auto => (None, "left to the board's own list"),
    };
    let body = serde_json::json!({ "available": available }).to_string();
    let path = routes::FAN_HEADER_AVAILABILITY.replace("{h}", &path_segment(header));
    let answer = api.call("PUT", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("{header} is {said}\n"))
    })
}

/// `canvas-rgb fans gpu-without-board on|off`.
pub fn fans_gpu_without_board(api: &dyn Api, switch: SwitchWord, json: bool) -> Result<Output, CliError> {
    let enabled = switch == SwitchWord::On;
    let body = serde_json::json!({ "enabled": enabled }).to_string();
    let answer = api.call("PUT", routes::FAN_GPU_WITHOUT_BOARD, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let headers = answer["headers"].as_array().map_or(&[][..], Vec::as_slice);
        let graphics = |h: &serde_json::Value| str_of(h, "id").starts_with(canvas_proto::fans::GPU_FAN_HEADER_PREFIX);
        let word = if enabled { "on" } else { "off" };
        let said = if !headers.iter().all(graphics) {
            format!("saved as {word}; this PC has a motherboard fan chip, so nothing changes now")
        } else if !enabled && !headers.is_empty() && headers.iter().all(|h| h["on_bios"] == true) {
            "off; canvas-rgb no longer controls the graphics fans".to_string()
        } else {
            word.to_string()
        };
        Output::Text(format!("graphics fan control without a motherboard fan chip is {said}\n"))
    })
}

/// The path of one fan profile.
fn fan_profile_path(name: &str) -> String {
    routes::FAN_PROFILES.replace("{name}", &path_segment(name))
}

/// The saved profile `name` as the service holds it, or `None` when there is none.
fn read_fan_profile(api: &dyn Api, name: &str) -> Result<Option<serde_json::Value>, CliError> {
    match api.call("GET", &fan_profile_path(name), None) {
        Ok(profile) => Ok(Some(profile)),
        Err(CliError::Api { status: 404, .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `canvas-rgb fans profile-show <name>`: one saved profile.
///
/// The JSON answer is the API's own, so it can be edited and given to `profile-save --from`,
/// which sends its `rev` and so refuses to save over a newer edit.
pub fn fans_profile_show_saved(api: &dyn Api, name: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", &fan_profile_path(name), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(fan_profile_text(&answer))
    })
}

/// The text `fans profile-show` prints: each header with its mode, a curve's points written out.
fn fan_profile_text(profile: &serde_json::Value) -> String {
    let rev = profile.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
    let mut text = format!("fan profile {} (rev {rev})\n", str_of(profile, "name"));
    let headers = profile.get("headers").and_then(|v| v.as_object());
    if headers.is_none_or(|headers| headers.is_empty()) {
        text.push_str("every header is on BIOS\n");
    }
    for (id, mode) in headers.into_iter().flatten() {
        let said = match serde_json::from_value::<FanMode>(mode.clone()) {
            Ok(FanMode::Curve { source, points }) => {
                let source = match source {
                    TempSource::Cpu => "cpu".to_string(),
                    TempSource::Gpu => "gpu".to_string(),
                    TempSource::Board(name) => format!("board:{name}"),
                };
                let points: Vec<String> = points.iter().map(|p| format!("{} C {}%", p.temp_c, p.percent)).collect();
                format!("curve on {source}: {}", points.join(", "))
            }
            _ => describe_mode(Some(mode)),
        };
        text.push_str(&format!("{id:<14} {said}\n"));
    }
    text
}

/// The document of a `--from` file. The daemon judges its shape.
fn fan_profile_file(file: &str) -> Result<serde_json::Value, CliError> {
    let bytes = crate::paths::read_checked(std::path::Path::new(file))
        .map_err(|e| CliError::Other(format!("could not read {file}: {e}")))?
        .ok_or_else(|| CliError::Other(format!("could not read {file}: it does not exist")))?;
    serde_json::from_slice(&bytes).map_err(|e| CliError::Other(format!("{file} is not valid JSON: {e}")))
}

/// `canvas-rgb fans profile-save <name> [--from <file>] [--run <run>]`.
///
/// The profile is read first, so the save names the `rev` it was made from: the file's own when
/// it has one. With `--run`, a profile that did not exist before is recorded as the run's, pending
/// before the request goes out; one that was already there stays the person's.
pub fn fans_profile_save(api: &dyn Api, args: &FanProfileSaveArgs, json: bool) -> Result<Output, CliError> {
    let existing = match &args.run {
        Some(run) => crate::agent_run::read(run)?,
        None => None,
    };
    let from = args.from.as_deref().map(fan_profile_file).transpose()?;
    let name = args.name.as_str();
    let saved = read_fan_profile(api, name)?;
    let document = match from {
        Some(document) => document,
        None => {
            let answer = api.call("GET", routes::FAN_PROFILE, None)?;
            let current = str_of(&answer, "name");
            let source = if current == name { saved.clone() } else { read_fan_profile(api, current)? };
            let Some(source) = source else {
                return Err(CliError::Other(format!(
                    "the current fan profile {current} is not in the service's config; nothing was changed"
                )));
            };
            serde_json::json!({ "name": name, "headers": source.get("headers") })
        }
    };
    let rev_of = |profile: &serde_json::Value| profile.get("rev").and_then(|v| v.as_u64());
    if saved.is_none() {
        refuse_rev_on_missing(&format!("the fan profile {name}"), rev_of(&document))?;
    }
    let mut path = fan_profile_path(name);
    if let Some(rev) = rev_of(&document).or_else(|| saved.as_ref().and_then(rev_of)) {
        path.push_str(&format!("?expected_rev={rev}"));
    }

    let mut record = None;
    if let Some(run) = &args.run {
        let mut started = if let Some(current_profile) = &saved {
            // A profile that is already there is the person's, unless this run made it.
            let Some(existing_record) = existing.clone() else {
                return Err(CliError::Other(format!(
                    "the fan profile {name} was not made by run {run}; nothing changed"
                )));
            };
            if !existing_record.made_fan_profile(name) {
                return Err(not_made_by(&existing_record, run, &format!("the fan profile {name}")));
            }
            let mut started = existing_record;
            if let Some(detail) = started.made_fan_profile_detail(name).cloned() {
                if fan_profile_changed(&detail, current_profile) {
                    // Saving over someone else's edit needs the rev just read in the file;
                    // the detail is marked changed before the write goes out.
                    let same = detail.fingerprint.as_ref() == Some(&fingerprint_of(current_profile));
                    if !read_since_the_change(rev_of(&document), rev_of(current_profile), same, detail.rev) {
                        return Err(CliError::Other(changed_sentence(
                            &format!("the fan profile {name}"),
                            run,
                            "nothing changed",
                        )));
                    }
                    started.mark_fan_profile_changed(name);
                }
            }
            // The copy goes first: the profile is still there if the save fails.
            crate::agent_run::save_fan_profile_copy(run, name, current_profile)?;
            started
        } else {
            record_for_write(api, run, existing.clone())?
        };
        begin_write(&mut started, "profile-save", name)?;
        record = Some(started);
    }
    let answer = match api.call("PUT", &path, Some(&document.to_string())) {
        Ok(answer) => answer,
        Err(e) => {
            if let Some(record) = record.as_mut() {
                settle_pending(record, "profile-save", name, &e);
            }
            return Err(e);
        }
    };
    let owned = record.is_some();
    if let Some(mut record) = record {
        let rev = answer.get("rev").and_then(|v| v.as_u64());
        record.note_fan_profile(name, rev, Some(fingerprint_of(&answer)));
        record.finish("profile-save", name);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the fan profile {name} was saved, but its run record could not be written: {e}"
            ))
        })?;
    }
    Ok(if json {
        match &args.run {
            None => Output::Json(answer),
            Some(run) => Output::Json(serde_json::json!({
                "saved": true,
                "run": run,
                "owned": owned,
                "profile": answer,
            })),
        }
    } else {
        let note = match &args.run {
            Some(run) if !owned => format!("; it was there before run {run}, so the run cannot delete it"),
            _ => String::new(),
        };
        Output::Text(format!("saved fan profile {name}{note}\n"))
    })
}

/// `canvas-rgb fans profile-delete <name> --run <run> [--dry-run]`.
///
/// Only a profile the run saved may be deleted: any other is refused before anything is sent.
/// The profile is copied into the run's folder before the delete goes out. A dry run writes
/// nothing, here or in the daemon.
pub fn fans_profile_delete(api: &dyn Api, args: &FanProfileDeleteArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let name = args.name.as_str();
    if !record.made_fan_profile(name) {
        return Err(not_made_by(&record, &args.run, &format!("the fan profile {name}")));
    }
    let detail = record.made_fan_profile_detail(name).cloned();
    let refused_changed = |current: &serde_json::Value| -> Option<CliError> {
        detail.as_ref().filter(|detail| fan_profile_changed(detail, current)).map(|_| {
            CliError::Other(changed_sentence(&format!("the fan profile {name}"), &args.run, "nothing deleted"))
        })
    };
    let mut note = "";
    if args.dry_run {
        // A profile that is not there is the daemon's own 404.
        let current = api.call("GET", &fan_profile_path(name), None)?;
        if let Some(error) = refused_changed(&current) {
            return Err(error);
        }
        if str_of(&api.call("GET", routes::FAN_PROFILE, None)?, "name") == name {
            note = " (it is the active profile now, which the daemon refuses to delete)";
        }
    } else {
        // The copy goes first: the profile is still there if the delete fails. One that is
        // already gone has nothing to copy, and the delete says so.
        if let Some(profile) = read_fan_profile(api, name)? {
            if let Some(error) = refused_changed(&profile) {
                return Err(error);
            }
            crate::agent_run::save_fan_profile_copy(&args.run, name, &profile)?;
        }
        begin_write(&mut record, "profile-delete", name)?;
        if let Err(e) = api.call("DELETE", &fan_profile_path(name), None) {
            settle_pending(&mut record, "profile-delete", name, &e);
            return Err(e);
        }
        record.forget_fan_profile(name);
        record.finish("profile-delete", name);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the fan profile {name} was deleted, but its run record could not be written: {e}"
            ))
        })?;
    }
    Ok(if json {
        Output::Json(serde_json::json!({ "saved": !args.dry_run, "run": args.run, "deleted": name }))
    } else {
        let said = if args.dry_run { "would delete" } else { "deleted" };
        Output::Text(format!("{said} fan profile {name}{note}\n"))
    })
}

/// `canvas-rgb fans profile-rename <name> <new name> [--dry-run]` (#473 row 4).
///
/// The profile is read first, so the rename names the `rev` it was made from. A dry run reads
/// both names and sends nothing.
pub fn fans_profile_rename(api: &dyn Api, args: &FanProfileRenameArgs, json: bool) -> Result<Output, CliError> {
    let new_name = args.new_name.trim().to_string();
    if new_name.is_empty() {
        return Err(CliError::Other("the new name is empty".to_string()));
    }
    let name = args.name.as_str();
    if args.dry_run {
        if read_fan_profile(api, name)?.is_none() {
            return Err(CliError::Other(format!("there is no fan profile named {name}")));
        }
        if read_fan_profile(api, &new_name)?.is_some() {
            return Err(CliError::Other(format!("a fan profile named {new_name} already exists")));
        }
        return Ok(if json {
            Output::Json(serde_json::json!({ "saved": false, "renamed": name, "to": new_name }))
        } else {
            Output::Text(format!("would rename fan profile {name} to {new_name}\n"))
        });
    }
    let existing = read_fan_profile(api, name)?;
    let mut path = routes::FAN_PROFILE_RENAME.replace("{name}", &path_segment(name));
    if let Some(rev) = existing.as_ref().and_then(|p| p.get("rev")).and_then(|v| v.as_u64()) {
        path.push_str(&format!("?expected_rev={rev}"));
    }
    let body = serde_json::json!({ "name": new_name }).to_string();
    let answer = api.call("PUT", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("renamed fan profile {name} to {new_name}\n"))
    })
}

/// Exact refusal text when `canvas-rgb fans test` is invoked non-interactively, with `--json`,
/// or with `--run` (#1173).
pub const FAN_TEST_NEEDS_PERSON: &str = "The fan test needs a person at this PC.";

/// `canvas-rgb fans test status [--json]`.
pub fn fans_test_status(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", routes::FANS, None)?;
    let test = answer.get("test").cloned().unwrap_or(serde_json::Value::Null);
    if json {
        return Ok(Output::Json(test));
    }
    Ok(Output::Text(fan_test_status_text(&test)))
}

const FAN_TEST_RESTART_HINT: &str = "If a fan is silent or has stopped, restart your PC.";
const FAN_TEST_BIOS_AND_RESTART: &str =
    "Your BIOS controls your fans again. If one is silent or has stopped, restart your PC.";

fn fan_test_stop_message(test: &serde_json::Value) -> String {
    let reason = test.get("message").and_then(|v| v.as_str()).unwrap_or("").trim();
    let tail = match test.get("stop").and_then(|v| v.as_str()) {
        Some("after_write") => Some(FAN_TEST_BIOS_AND_RESTART),
        Some("before_write") => None,
        // fan_fault, or an older service that sends no stop field: careful wording.
        _ => Some(FAN_TEST_RESTART_HINT),
    };
    match (reason.is_empty(), tail) {
        (true, Some(tail)) => format!("The test stopped and saved nothing. {tail}"),
        (true, None) => "The test stopped and saved nothing.".to_string(),
        (false, Some(tail)) => format!("The test stopped and saved nothing. {reason} {tail}"),
        (false, None) => format!("The test stopped and saved nothing. {reason}"),
    }
}

fn fan_test_status_text(test: &serde_json::Value) -> String {
    if test.is_null() {
        return "no fan test has run\n".into();
    }
    let phase = str_of(test, "phase");
    let step = test.get("step").and_then(|v| v.as_u64()).unwrap_or(0);
    let steps = test.get("steps").and_then(|v| v.as_u64()).unwrap_or(0);
    let mut text = if steps > 0 {
        format!("fan test: {phase} (step {step} of {steps})\n")
    } else {
        format!("fan test: {phase}\n")
    };
    if phase == "stopped" {
        text.push_str(&format!("{}\n", fan_test_stop_message(test)));
    } else if let Some(msg) = test.get("message").and_then(|v| v.as_str()) {
        text.push_str(&format!("{msg}\n"));
    }
    for row in test.get("results").and_then(|v| v.as_array()).into_iter().flatten() {
        let header = str_of(row, "header");
        let kind = row.get("result").and_then(|r| r.get("kind")).and_then(|v| v.as_str()).unwrap_or("?");
        text.push_str(&format!("{header:<14} {kind}\n"));
    }
    text
}

/// `canvas-rgb fans test cancel`.
pub fn fans_test_cancel(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let body = serde_json::json!({ "action": "cancel" }).to_string();
    let answer = api.call("POST", routes::FAN_TEST, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text("fan test canceled; nothing was saved\n".into())
    })
}

/// Checks the interactive gate before touching the token, daemon, or permission prompt.
pub fn fans_test_refusal(json: bool, run: Option<&str>, is_terminal: bool) -> Option<CliError> {
    if json || run.is_some() || !is_terminal {
        Some(CliError::NeedsPerson(FAN_TEST_NEEDS_PERSON.into()))
    } else {
        None
    }
}

/// `canvas-rgb fans test` (interactive).
pub fn fans_test(api: &dyn Api, args: &FanTestArgs, json: bool) -> Result<Output, CliError> {
    match args.action {
        Some(FanTestSubcommand::Status) => fans_test_status(api, json),
        Some(FanTestSubcommand::Cancel) => fans_test_cancel(api, json),
        None => {
            use std::io::IsTerminal;
            if let Some(err) = fans_test_refusal(json, args.run.as_deref(), std::io::stdin().is_terminal()) {
                return Err(err);
            }
            let exe = std::env::current_exe()
                .map_err(|e| CliError::Other(format!("could not locate the app directory: {e}")))?;
            let svc_exe = exe.parent().unwrap_or(std::path::Path::new(".")).join("canvas-rgb-svc.exe");
            let mut prompt = |line: &str| -> Result<String, CliError> {
                use std::io::Write;
                print!("{line}");
                let _ = std::io::stdout().flush();
                let mut input = String::new();
                std::io::stdin()
                    .read_line(&mut input)
                    .map_err(|e| CliError::Other(format!("could not read input: {e}")))?;
                Ok(input.trim().to_string())
            };
            run_interactive_fan_test(
                api,
                || canvas_client::launch::run_allow_fan_test(&svc_exe).map_err(|e| match e {
                    canvas_client::launch::RunError::Declined => CliError::Other("Permission was declined.".into()),
                    canvas_client::launch::RunError::Failed(msg) => CliError::Other(msg),
                }),
                &mut prompt,
                || std::thread::sleep(Duration::from_secs(1)),
            )
        }
    }
}

fn answer_choice(input: &str) -> Option<&'static str> {
    match input.trim() {
        "1" => Some("cpu_cooler"),
        "2" => Some("case_fan"),
        "3" => Some("pump_or_radiator"),
        "4" => Some("nothing"),
        "5" => Some("not_sure"),
        "6" => Some("something_slowed"),
        _ => None,
    }
}

pub(crate) fn run_interactive_fan_test(
    api: &dyn Api,
    elevate: impl FnOnce() -> Result<(), CliError>,
    prompt: &mut impl FnMut(&str) -> Result<String, CliError>,
    mut wait: impl FnMut(),
) -> Result<Output, CliError> {
    elevate()?;
    let start_body = serde_json::json!({ "action": "start" }).to_string();
    api.call("POST", routes::FAN_TEST, Some(&start_body))?;
    let mut asked_step: Option<u64> = None;
    let mut ready_step: Option<u64> = None;
    loop {
        let status = api.call("GET", routes::FANS, None)?;
        let Some(test) = status.get("test") else {
            return Err(CliError::Other("The background service did not report a fan test.".into()));
        };
        let phase = str_of(test, "phase");
        let step = test.get("step").and_then(|v| v.as_u64()).unwrap_or(0);
        let steps = test.get("steps").and_then(|v| v.as_u64()).unwrap_or(0);
        match phase {
            "ready" if step > 0 && ready_step != Some(step) => {
                ready_step = Some(step);
                let line = prompt(&format!(
                    "Fan {step} of {steps}. Listen and look inside your PC. Press Enter to speed it up, or q to cancel: "
                ))?;
                if line.eq_ignore_ascii_case("q") {
                    return fans_test_cancel(api, false);
                }
                api.call("POST", routes::FAN_TEST, Some(&serde_json::json!({ "action": "run_next" }).to_string()))?;
            }
            "asking" if asked_step != Some(step) => {
                asked_step = Some(step);
                loop {
                    let choice = prompt(
                        "Which fan sped up?\n  1) CPU cooler\n  2) Case fan\n  3) Pump or radiator\n  4) Nothing\n  5) Not sure\n  6) A fan slowed or stopped\n  q) Cancel\n> ",
                    )?;
                    if choice.eq_ignore_ascii_case("q") {
                        return fans_test_cancel(api, false);
                    }
                    if let Some(answer) = answer_choice(&choice) {
                        api.call(
                            "POST",
                            routes::FAN_TEST,
                            Some(&serde_json::json!({ "action": "answer", "answer": answer }).to_string()),
                        )?;
                        break;
                    }
                    println!("Enter 1 to 6, or q to cancel.");
                }
            }
            "done" => {
                let passed = test
                    .get("results")
                    .and_then(|v| v.as_array())
                    .map(|rows| {
                        rows.iter()
                            .filter(|r| r.get("result").and_then(|x| x.get("kind")).and_then(|v| v.as_str()) == Some("passed"))
                            .count()
                    })
                    .unwrap_or(0);
                let summary = if passed == 0 {
                    "No fan passed. Your BIOS still controls them all.\n".to_string()
                } else {
                    format!("{passed} fans can now be controlled. The rest stay with your BIOS.\n")
                };
                return Ok(Output::Text(summary));
            }
            "stopped" => {
                return Err(CliError::Other(fan_test_stop_message(test)));
            }
            _ => wait(),
        }
    }
}

/// Runs one `canvas-rgb fans` command.
pub fn run_fans(api: &dyn Api, command: &FansCommand, json: bool) -> Result<Output, CliError> {
    match command {
        FansCommand::Status => fans_status(api, json),
        FansCommand::Profile { name: Some(name) } => fans_profile(api, name, json),
        FansCommand::Profile { name: None } => fans_profile_show(api, json),
        FansCommand::Set(args) => fans_set(api, args, json),
        FansCommand::ProfileShow { name } => fans_profile_show_saved(api, name, json),
        FansCommand::ProfileSave(args) => fans_profile_save(api, args, json),
        FansCommand::ProfileDelete(args) => fans_profile_delete(api, args, json),
        FansCommand::ProfileRename(args) => fans_profile_rename(api, args, json),
        FansCommand::Hot(args) => fans_hot(api, args, json),
        FansCommand::GpuWithoutBoard { switch } => fans_gpu_without_board(api, *switch, json),
        FansCommand::Availability { header, word } => fans_availability(api, header, *word, json),
        FansCommand::Test(args) => fans_test(api, args, json),
    }
}
