//! The fan commands (#831) through the daemon's own routes, with a model of the service's fan
//! config behind the pipe. No hardware and no real service.

use crate::common;

use axum::body::Body;
use axum::http::Request;
use canvas_daemon::api;
use canvas_daemon::cli::{run_fans, Api, Cli, CliError, Command, Output};
use canvas_daemon::pipe_client::{PipeError, PipeLink};
use canvas_daemon::state::App;
use canvas_proto::config::FansFile;
use canvas_proto::fans::*;
use canvas_proto::pipe::{PipeRequest, PipeResponse};
use clap::Parser;
use common::{FakeAdapter, FakeEngine};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const HEADERS: [&str; 2] = ["cpu_fan", "sys_fan1"];

const GPU_HEADERS: [&str; 2] = ["gpu_fan1", "gpu_fan2"];

/// What the service holds and does for the fan requests, as `canvas-svc` does. The last field
/// stands for a PC with no motherboard fan chip.
struct Service(Mutex<FansFile>, std::sync::atomic::AtomicBool, std::sync::atomic::AtomicBool, std::sync::atomic::AtomicBool);

impl Service {
    fn status(&self) -> FansStatus {
        let config = self.0.lock().unwrap();
        let active = config.profiles.iter().find(|p| p.name == config.active_profile);
        FansStatus {
            hot_limits_rev: config.hot_limits_rev,
            chip: Some("fake".into()),
            hardware_watchdog: None,
            headers: if self.3.load(std::sync::atomic::Ordering::SeqCst) { GPU_HEADERS } else { HEADERS }
                .iter()
                .map(|id| {
                    let mode = active.and_then(|p| p.headers.get(*id).cloned()).unwrap_or(FanMode::Bios);
                    FanHeaderStatus {
                        id: id.to_string(),
                        label: id.to_string(),
                        rpm: Some(900),
                        pwm_percent: Some(40),
                        on_bios: mode == FanMode::Bios,
                        mode,
                        override_reason: None,
                        available: true,
                        override_available: None,
                    }
                })
                .collect(),
            temps: Vec::new(),
            active_profile: config.active_profile.clone(),
            profiles: config.profiles.iter().map(|p| p.name.clone()).collect(),
            profile_revs: config.profiles.iter().map(|p| (p.name.clone(), p.rev)).collect(),
            floor_percent: config.floor_percent,
            hot: [HotKind::Cpu, HotKind::Gpu, HotKind::Board]
                .iter()
                .map(|kind| hot_limit_status(*kind, &config.hot_limits, None))
                .collect(),
            chip_problem: None,
            chip_checked: true,
            gpu_fans_without_board: self.2.load(std::sync::atomic::Ordering::SeqCst),
            read_only: false,
            newer_files: Default::default(),
            test: None,
            can_test: false,
        }
    }
}

fn refused(code: &str, message: String) -> PipeResponse {
    PipeResponse::Error { code: code.into(), message }
}

#[async_trait::async_trait]
impl PipeLink for Service {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        if matches!(request, PipeRequest::FanStatus) {
            if self.1.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(PipeError::Io(std::io::Error::from(std::io::ErrorKind::BrokenPipe)));
            }
            return Ok(PipeResponse::FanStatus { status: self.status() });
        }
        let mut config = self.0.lock().unwrap();
        let unknown = |header: &str| refused("validation", format!("unknown header {header}"));
        Ok(match request {
            PipeRequest::SetGpuFansWithoutBoard { enabled } => {
                self.2.store(*enabled, std::sync::atomic::Ordering::SeqCst);
                PipeResponse::Ok
            }
            PipeRequest::FanTest { action: FanTestAction::Start } => {
                refused("unauthorized", "Start the fan test from the app so Windows can ask for permission first.".into())
            }
            PipeRequest::FanTest { .. } => PipeResponse::Ok,
            PipeRequest::GetFanConfig => PipeResponse::FanConfig { config: config.clone() },
            PipeRequest::PutFanConfig { config: next } => {
                *config = next.clone();
                PipeResponse::Ok
            }
            PipeRequest::SetHeaderMode { header, mode } => {
                if !HEADERS.contains(&header.as_str()) {
                    return Ok(unknown(header));
                }
                let active = config.active_profile.clone();
                if let Some(profile) = config.profiles.iter_mut().find(|p| p.name == active) {
                    profile.headers.insert(header.clone(), mode.clone());
                    profile.rev += 1;
                }
                PipeResponse::Ok
            }
            PipeRequest::SetHeaderAvailability { header, .. } if !HEADERS.contains(&header.as_str()) => unknown(header),
            PipeRequest::SetProfile { name } => {
                if !config.profiles.iter().any(|p| p.name == *name) {
                    return Ok(refused("not_found", format!("no fan profile named {name:?}")));
                }
                config.active_profile = name.clone();
                PipeResponse::Ok
            }
            PipeRequest::PutProfile { profile } => {
                match config.profiles.iter_mut().find(|p| p.name == profile.name) {
                    Some(saved) => *saved = profile.clone(),
                    None => config.profiles.push(profile.clone()),
                }
                PipeResponse::Ok
            }
            PipeRequest::DeleteProfile { name } => {
                if config.active_profile == *name {
                    return Ok(refused("conflict", format!("{name:?} is the active profile; switch to another one first")));
                }
                config.profiles.retain(|p| p.name != *name);
                PipeResponse::Ok
            }
            _ => PipeResponse::Ok,
        })
    }
}

/// The command line's API over the daemon's router.
struct Daemon {
    router: axum::Router,
    app: Arc<App>,
    service: Arc<Service>,
    runtime: tokio::runtime::Runtime,
    home: std::path::PathBuf,
}

impl Daemon {
    fn new(tag: &str) -> Self {
        let home = std::env::temp_dir().join(format!("canvas-rgb-cli-fans-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("the temp directory is created");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            canvas_daemon::storage::Store::at(&home),
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            canvas_daemon::version(),
            tx,
        );
        let service = Arc::new(Service(Mutex::new(FansFile::default()), Default::default(), Default::default(), Default::default()));
        app.pipe = service.clone();
        let app = Arc::new(app);
        let daemon = Self {
            router: api::router(app.clone()),
            app,
            service,
            runtime: tokio::runtime::Runtime::new().expect("a runtime"),
            home,
        };
        daemon.poll();
        daemon
    }

    /// The daemon's fan status poll, run once at the start and never between two commands: what
    /// a command reads is what the daemon's own write left behind.
    fn poll(&self) {
        let status = self.service.status();
        self.runtime.block_on(async { *self.app.fans.write().await = Some(status) });
    }

    fn run(&self, line: &[&str]) -> Result<Output, CliError> {
        let cli = Cli::try_parse_from(["canvas-rgb", "fans"].iter().chain(line)).expect("the line parses");
        let Command::Fans(command) = &cli.command else { panic!("a fans command") };
        run_fans(self, command, cli.json)
    }

    fn text(&self, line: &[&str]) -> String {
        match self.run(line) {
            Ok(Output::Text(text)) => text,
            other => panic!("{line:?}: {other:?}"),
        }
    }

    fn refusal(&self, line: &[&str]) -> String {
        let before = self.profile("Default");
        let error = self.run(line).expect_err("a refusal").to_string();
        assert_eq!(self.profile("Default"), before, "{line:?} wrote nothing");
        error
    }

    fn profile(&self, name: &str) -> Option<FanProfile> {
        self.service.0.lock().unwrap().profiles.iter().find(|p| p.name == name).cloned()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl Api for Daemon {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<Value, CliError> {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:9430")
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(Body::from(body.unwrap_or_default().to_string()))
            .expect("the request builds");
        let (status, answer) = self.runtime.block_on(async {
            let response = self.router.clone().oneshot(request).await.expect("the router answers");
            let status = response.status().as_u16();
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("a bounded body");
            (status, serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null))
        });
        if status >= 400 {
            let message = answer["message"].as_str().unwrap_or_default().to_string();
            return Err(CliError::Api { status, message, body: Some(answer) });
        }
        Ok(answer)
    }
}

#[test]
fn a_copy_of_the_current_profile_takes_a_curve_and_the_first_one_is_unchanged() {
    let daemon = Daemon::new("story");
    let first = daemon.text(&["profile"]);
    let name = first.trim_end().strip_prefix("the fan profile is ").expect("the text").to_string();
    daemon.text(&["set", "sys_fan1", "--fixed", "45"]);
    let original = daemon.profile(&name).expect("the current profile");

    assert_eq!(daemon.text(&["profile-save", "Night"]), "saved fan profile Night\n");
    assert_eq!(daemon.profile("Night").expect("the copy").headers, original.headers);
    assert_eq!(daemon.profile(&name), Some(original.clone()), "reading a profile saves nothing");

    daemon.text(&["profile", "Night"]);
    assert_eq!(
        daemon.text(&["set", "sys_fan1", "--curve", "cpu", "--point", "30:30", "--point", "70:80"]),
        "sys_fan1 is curve (2 points), saved in the fan profile Night\n"
    );
    let Output::Json(status) = daemon.run(&["status", "--json"]).unwrap() else { panic!("json") };
    assert_eq!(status["active_profile"], "Night");
    assert_eq!(
        status["headers"][1]["mode"],
        json!({ "mode": "curve", "source": { "type": "cpu" },
                "points": [{ "temp_c": 30.0, "percent": 30 }, { "temp_c": 70.0, "percent": 80 }] })
    );
    daemon.text(&["profile", &name]);
    assert_eq!(daemon.profile(&name), Some(original));
}

#[test]
fn the_daemons_refusals_reach_the_person_and_nothing_is_written() {
    let daemon = Daemon::new("refusals");
    assert_eq!(
        daemon.refusal(&["set", "sys_fan1", "--fixed", "5"]),
        "the API returned 422: sys_fan1: 5% is below the floor of 20%"
    );
    assert_eq!(
        daemon.refusal(&["set", "sys_fan1", "--curve", "cpu", "--point", "30:30"]),
        "the API returned 422: sys_fan1: a curve needs 2 to 8 points, got 1"
    );
    let mut nine = vec!["set", "sys_fan1", "--curve", "cpu"];
    for point in ["10:30", "20:30", "30:30", "40:30", "50:30", "60:30", "70:30", "80:30", "90:30"] {
        nine.extend(["--point", point]);
    }
    assert_eq!(daemon.refusal(&nine), "the API returned 422: sys_fan1: a curve needs 2 to 8 points, got 9");
    assert_eq!(
        daemon.refusal(&["set", "sys_fan1", "--curve", "cpu", "--point", "70:40", "--point", "30:40"]),
        "the API returned 422: sys_fan1: curve points must be sorted by temperature with no repeats"
    );
    assert_eq!(daemon.refusal(&["set", "nope", "--bios"]), "the API returned 422: unknown header nope");
    assert_eq!(daemon.refusal(&["availability", "nope", "hidden"]), "the API returned 422: unknown header nope");
}

#[test]
fn a_save_from_an_older_revision_is_a_conflict() {
    let daemon = Daemon::new("stale");
    daemon.text(&["profile-save", "Night"]);
    let old = daemon.profile("Night").expect("saved");
    daemon.text(&["profile", "Night"]);
    daemon.text(&["set", "sys_fan1", "--fixed", "60"]);
    let newer = daemon.profile("Night");

    let file = daemon.home.join("night.json");
    std::fs::write(&file, serde_json::to_string(&old).unwrap()).unwrap();
    let error = daemon.run(&["profile-save", "Night", "--from", file.to_str().unwrap()]).unwrap_err().to_string();
    let rev = newer.as_ref().expect("still there").rev;
    assert_eq!(
        error,
        format!(
            "the API returned 409: this fan profile was changed in another window; its current state is in `current` (Night is at rev {rev} now)"
        )
    );
    assert_eq!(daemon.profile("Night"), newer, "nothing was written");
}

#[test]
fn two_hot_calls_in_a_row_keep_both_limits() {
    let daemon = Daemon::new("hot");
    daemon.text(&["hot", "--cpu", "70"]);
    daemon.text(&["hot", "--board", "60"]);
    let limits = daemon.service.0.lock().unwrap().hot_limits;
    assert_eq!((limits.cpu_c, limits.gpu_c, limits.board_c), (Some(70.0), None, Some(60.0)));
}

#[test]
fn a_set_right_after_a_switch_names_the_new_profile() {
    let daemon = Daemon::new("switch-set");
    daemon.text(&["profile-save", "Night"]);
    daemon.text(&["profile", "Night"]);
    assert_eq!(daemon.text(&["set", "sys_fan1", "--fixed", "50"]), "sys_fan1 is fixed 50%, saved in the fan profile Night\n");
}

#[test]
fn every_fan_write_shows_in_the_very_next_status() {
    let daemon = Daemon::new("fresh");
    let status = || {
        let Output::Json(status) = daemon.run(&["status", "--json"]).unwrap() else { panic!("json") };
        status
    };
    daemon.text(&["set", "sys_fan1", "--fixed", "45"]);
    assert_eq!(status()["headers"][1]["mode"], json!({ "mode": "fixed", "percent": 45 }));
    daemon.text(&["profile-save", "Night"]);
    assert!(status()["profiles"].as_array().unwrap().contains(&json!("Night")), "{}", status());
    assert!(status()["profile_revs"]["Night"].is_u64());
    daemon.call("DELETE", "/api/v1/fans/profiles/Night", None).unwrap();
    assert!(!status()["profiles"].as_array().unwrap().contains(&json!("Night")), "{}", status());
}

#[test]
fn a_status_that_cannot_be_read_after_a_write_does_not_fail_the_write() {
    let daemon = Daemon::new("status-down");
    daemon.text(&["profile-save", "Night"]);
    daemon.service.1.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(daemon.text(&["profile", "Night"]), "the fan profile is Night\n");
    assert_eq!(daemon.text(&["profile"]), "the fan profile is Night\n");
    daemon.text(&["set", "sys_fan1", "--fixed", "50"]);
    let Output::Json(status) = daemon.run(&["status", "--json"]).unwrap() else { panic!("json") };
    assert_eq!(status["headers"][1]["mode"], json!({ "mode": "fixed", "percent": 50 }));
    daemon.text(&["hot", "--cpu", "70"]);
    daemon.text(&["hot", "--board", "60"]);
    let limits = daemon.service.0.lock().unwrap().hot_limits;
    assert_eq!((limits.cpu_c, limits.board_c), (Some(70.0), Some(60.0)));
}

#[test]
fn a_shown_profile_can_be_edited_and_saved_back_and_a_stale_file_is_a_conflict() {
    let daemon = Daemon::new("show-edit");
    daemon.text(&["profile-save", "Night"]);
    daemon.text(&["profile", "Night"]);
    daemon.text(&["set", "sys_fan1", "--curve", "board:board_temp0", "--point", "30:30", "--point", "62.5:80"]);
    daemon.text(&["set", "cpu_fan", "--fixed", "55"]);
    let rev = daemon.profile("Night").expect("saved").rev;
    assert_eq!(
        daemon.text(&["profile-show", "Night"]),
        format!(
            "fan profile Night (rev {rev})\ncpu_fan        fixed 55%\nsys_fan1       curve on board:board_temp0: 30 C 30%, 62.5 C 80%\n"
        )
    );
    assert_eq!(daemon.text(&["profile-show", "Default"]), "fan profile Default (rev 0)\nevery header is on BIOS\n");

    let Output::Json(mut shown) = daemon.run(&["profile-show", "Night", "--json"]).unwrap() else { panic!("json") };
    assert_eq!(serde_json::from_value::<FanProfile>(shown.clone()).unwrap(), daemon.profile("Night").unwrap());
    shown["headers"]["cpu_fan"]["percent"] = json!(70);
    let file = daemon.home.join("night.json");
    std::fs::write(&file, serde_json::to_string_pretty(&shown).unwrap()).unwrap();
    let file = file.to_str().unwrap();
    assert_eq!(daemon.text(&["profile-save", "Night", "--from", file]), "saved fan profile Night\n");
    let saved = daemon.profile("Night").expect("saved");
    assert_eq!(saved.headers["cpu_fan"], FanMode::Fixed { percent: 70 });

    // The same file is now older than the profile.
    let error = daemon.run(&["profile-save", "Night", "--from", file]).unwrap_err();
    assert!(matches!(error, CliError::Api { status: 409, .. }), "{error}");
    assert_eq!(daemon.profile("Night"), Some(saved), "nothing was written");
    assert_eq!(
        daemon.run(&["profile-show", "nope"]).unwrap_err().to_string(),
        "the API returned 404: no fan profile named \"nope\""
    );
}

/// Issue #925: the advanced setting goes to the service and the answer carries it.
#[test]
fn gpu_without_board_reaches_the_service() {
    let daemon = Daemon::new("gpu-without-board");
    // A motherboard fan chip is there, so neither word changes anything on this PC.
    for (word, saved) in [("on", "on"), ("off", "off")] {
        assert_eq!(
            daemon.text(&["gpu-without-board", word]),
            format!("graphics fan control without a motherboard fan chip is saved as {saved}; this PC has a motherboard fan chip, so nothing changes now\n")
        );
    }
    daemon.service.3.store(true, std::sync::atomic::Ordering::SeqCst);
    daemon.poll();
    assert_eq!(daemon.text(&["gpu-without-board", "off"]), "graphics fan control without a motherboard fan chip is off; canvas-rgb no longer controls the graphics fans\n");
    assert_eq!(daemon.text(&["gpu-without-board", "on"]), "graphics fan control without a motherboard fan chip is on\n");
    assert!(daemon.service.2.load(std::sync::atomic::Ordering::SeqCst));
    let Ok(Output::Json(status)) = daemon.run(&["gpu-without-board", "off", "--json"]) else { panic!("json") };
    assert_eq!(status["gpu_fans_without_board"], json!(false));
    assert!(!daemon.service.2.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn fan_test_route_and_cli_exist() {
    let daemon = Daemon::new("fan-test-exists");
    let err = daemon.call("POST", "/api/v1/fans/test", Some(r#"{"action":"start"}"#)).unwrap_err();
    assert!(!matches!(err, CliError::Api { status: 404, .. }), "route missing: {err}");
    // Strict key check refuses unknown fields before reaching the service.
    let bad = daemon.call("POST", "/api/v1/fans/test", Some(r#"{"action":"start","extra":1}"#)).unwrap_err();
    assert!(matches!(bad, CliError::Api { status: 422, .. }), "expected 422, got {bad}");
    assert!(Cli::try_parse_from(["canvas-rgb", "fans", "test"]).is_ok(), "fans test subcommand missing");
    assert!(Cli::try_parse_from(["canvas-rgb", "fans", "test", "status"]).is_ok());
    assert!(Cli::try_parse_from(["canvas-rgb", "fans", "test", "cancel"]).is_ok());
    // --json refuses before contacting the daemon.
    let cli = Cli::try_parse_from(["canvas-rgb", "--json", "fans", "test"]).unwrap();
    let Command::Fans(cmd) = &cli.command else { panic!("fans") };
    let err = run_fans(&daemon, cmd, true).unwrap_err();
    assert_eq!(err.exit_code(), 2);
    assert_eq!(err.to_string(), "The fan test needs a person at this PC.");
}
