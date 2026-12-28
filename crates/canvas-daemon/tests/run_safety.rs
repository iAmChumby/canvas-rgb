//! #856, through the real router: a thing a run saved and nobody touched since still deletes
//! under `--run`, for every kind. The CLI commands run against the daemon's own routes on a
//! temporary home with fake devices and a model of the fan service behind the pipe: no port
//! is bound and no hardware is touched. `CANVAS_RGB_HOME` is this binary's alone, as the
//! run records live under it.

mod common;

use axum::body::Body;
use axum::http::Request;
use canvas_daemon::api;
use canvas_daemon::cli::{
    run_effects, run_fans, run_patterns, run_scenes, run_stacks, Api, Cli, CliError, Command, Output,
};
use canvas_daemon::pipe_client::{PipeError, PipeLink};
use canvas_daemon::state::App;
use canvas_proto::config::FansFile;
use canvas_proto::fans::*;
use canvas_proto::pipe::{PipeRequest, PipeResponse};
use canvas_proto::scene::{Arrangement, Light, LightsFile, LIGHTS_FILE, LIGHTS_SCHEMA, SCENES_FILE};
use clap::Parser;
use common::{FakeAdapter, FakeEngine};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const HEADERS: [&str; 2] = ["cpu_fan", "sys_fan1"];
const LIGHT_A: &str = "openrgb:fake#a1";
const LIGHT_B: &str = "openrgb:fake#a2";

/// One test at a time moves `CANVAS_RGB_HOME`; the guard rides in the rig.
static HOME_LOCK: Mutex<()> = Mutex::new(());

/// A valid user effect: it parses, it draws, and it moves, with one numeric property.
const VALID: &str = r##"<head>
  <title>Spark</title>
  <meta description="A test effect." />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="10" />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("stage");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#101020";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#ffcc00";
    ctx.fillRect(x, 40, 30, 30);
    x = (x + 3) % 300;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// What the fan service holds and does for the fan requests, as `canvas-svc` does: the slice
/// `tests/cli_fans.rs` drives.
struct Service(Mutex<FansFile>);

impl Service {
    fn status(&self) -> FansStatus {
        let config = self.0.lock().unwrap();
        let active = config.profiles.iter().find(|p| p.name == config.active_profile);
        FansStatus {
            hot_limits_rev: config.hot_limits_rev,
            chip: Some("fake".into()),
            hardware_watchdog: None,
            headers: HEADERS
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
            gpu_fans_without_board: false,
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
            return Ok(PipeResponse::FanStatus { status: self.status() });
        }
        let mut config = self.0.lock().unwrap();
        Ok(match request {
            PipeRequest::GetFanConfig => PipeResponse::FanConfig { config: config.clone() },
            PipeRequest::PutFanConfig { config: next } => {
                *config = next.clone();
                PipeResponse::Ok
            }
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

fn light(id: &str, zone_index: u32, first: u32) -> Light {
    Light {
        id: id.to_string(),
        device_id: canvas_proto::device::DeviceId("openrgb:fake".to_string()),
        zone_index,
        leds: Some(canvas_proto::layout::LedSlice { start: first, count: 8, extra: Default::default() }),
        name: None,
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    }
}

/// The daemon and its home: fakes, two lights, one saved scene (`gaming`, active), a fan
/// service model behind the pipe, and the router built the way the daemon builds it.
struct Rig {
    router: axum::Router,
    app: Arc<App>,
    service: Arc<Service>,
    runtime: tokio::runtime::Runtime,
    home: std::path::PathBuf,
    previous_home: Option<std::ffi::OsString>,
    _guard: MutexGuard<'static, ()>,
}

impl Rig {
    fn new(tag: &str) -> Self {
        let guard = HOME_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let home = std::env::temp_dir().join(format!("canvas-rgb-run-safety-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("the temp home is created");
        let previous_home = std::env::var_os(canvas_proto::consts::HOME_ENV);
        std::env::set_var(canvas_proto::consts::HOME_ENV, &home);

        let lights = LightsFile {
            chains: Vec::new(),
            schema_version: LIGHTS_SCHEMA,
            lights: vec![light(LIGHT_A, 0, 0), light(LIGHT_B, 0, 8)],
            extra: Default::default(),
        };
        std::fs::write(home.join(LIGHTS_FILE), serde_json::to_vec(&lights).unwrap()).expect("the lights file");
        let scenes = json!({
            "schema_version": 1,
            "active": "gaming",
            "scenes": [{
                "id": "gaming", "name": "Gaming", "rev": 1,
                "groups": [{
                    "id": "g-one", "name": "Strips", "members": [LIGHT_A, LIGHT_B],
                    "plays": { "type": "off" }, "mode": "flow_across", "brightness": 100
                }]
            }]
        });
        std::fs::write(home.join(SCENES_FILE), serde_json::to_vec(&scenes).unwrap()).expect("the scenes file");
        let effects = home.join("effects");
        std::fs::create_dir_all(&effects).expect("the effects folder is created");

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            canvas_daemon::storage::Store::load_from(&home),
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            canvas_daemon::version(),
            tx,
        );
        app.fakes = true;
        app.effects_dir = effects;
        let service = Arc::new(Service(Mutex::new(FansFile::default())));
        app.pipe = service.clone();
        let app = Arc::new(app);
        let rig = Self {
            router: api::router(app.clone()),
            runtime: tokio::runtime::Runtime::new().expect("a runtime"),
            app,
            service,
            home,
            previous_home,
            _guard: guard,
        };
        // The daemon's fan status poll, run once at the start and never between commands.
        let status = rig.service.status();
        rig.runtime.block_on(async { *rig.app.fans.write().await = Some(status) });
        rig
    }

    fn write(&self, name: &str, content: &str) -> String {
        let path = self.home.join(name);
        std::fs::write(&path, content).expect("the file is written");
        path.to_str().expect("a utf-8 path").to_string()
    }

    fn run(&self, line: &[&str]) -> Result<Output, CliError> {
        let cli = Cli::try_parse_from(["canvas-rgb"].iter().chain(line)).expect("the line parses");
        match &cli.command {
            Command::Scenes(command) => run_scenes(self, command, cli.json),
            Command::Stacks(command) => run_stacks(self, command, cli.json),
            Command::Patterns(command) => run_patterns(self, command, cli.json),
            Command::Effects(command) => run_effects(self, command, cli.json),
            Command::Fans(command) => run_fans(self, command, cli.json),
            other => panic!("not a run-safety command: {other:?}"),
        }
    }

    fn text(&self, line: &[&str]) -> String {
        match self.run(line) {
            Ok(Output::Text(text)) => text,
            other => panic!("{line:?}: {other:?}"),
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        match &self.previous_home {
            Some(value) => std::env::set_var(canvas_proto::consts::HOME_ENV, value),
            None => std::env::remove_var(canvas_proto::consts::HOME_ENV),
        }
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl Api for Rig {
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
fn a_scene_saved_by_a_run_and_not_touched_since_deletes_under_the_run() {
    let rig = Rig::new("scene");
    rig.text(&["scenes", "create", "Night", "--run", "r1"]);
    assert_eq!(rig.text(&["scenes", "delete", "night", "--run", "r1"]), "deleted night\n");
}

#[test]
fn a_stack_saved_by_a_run_and_not_touched_since_deletes_under_the_run() {
    let rig = Rig::new("stack");
    let document = json!({
        "id": "stack:Glow",
        "layers": [
            { "id": "l1", "name": "Base", "effect": "gradient", "area": { "kind": "canvas" },
              "blend": "normal", "opacity": 100, "visible": true },
            { "id": "l2", "name": "Heat", "effect": "gradient", "area": { "kind": "canvas" },
              "blend": "add", "opacity": 70, "visible": true }
        ]
    });
    let file = rig.write("stack.json", &document.to_string());
    rig.text(&["stacks", "save", "Glow", "--from", &file, "--run", "r1"]);
    rig.text(&["stacks", "delete", "Glow", "--run", "r1"]);
    assert!(rig.call("GET", "/api/v1/stacks/stack%3AGlow", None).is_err(), "the stack is gone");
}

#[test]
fn a_pattern_saved_by_a_run_and_not_touched_since_deletes_under_the_run() {
    let rig = Rig::new("pattern");
    let document = json!({
        "id": "pattern:Wave",
        "built_on": { "led_count": 2, "arrangement": "strip" },
        "frames": [{ "colors": ["#ff0000", "#00ff00"], "hold": 250 }],
        "motion": { "type": "none" },
        "playback": { "loop": true }
    });
    let file = rig.write("pattern.json", &document.to_string());
    rig.text(&["patterns", "save", "Wave", "--from", &file, "--run", "r1"]);
    rig.text(&["patterns", "delete", "Wave", "--run", "r1"]);
    assert!(rig.call("GET", "/api/v1/patterns/pattern%3AWave", None).is_err(), "the pattern is gone");
}

#[test]
fn a_fan_profile_saved_by_a_run_and_not_touched_since_deletes_under_the_run() {
    let rig = Rig::new("fan");
    rig.text(&["fans", "profile-save", "Night", "--run", "r1"]);
    assert_eq!(rig.text(&["fans", "profile-delete", "Night", "--run", "r1"]), "deleted fan profile Night\n");
}

#[test]
fn an_effect_imported_by_a_run_and_not_touched_since_deletes_under_the_run() {
    let rig = Rig::new("effect");
    let file = rig.write("spark.html", VALID);
    rig.text(&["effects", "import", &file, "--run", "r1"]);
    assert_eq!(rig.text(&["effects", "delete", "html:spark", "--run", "r1"]), "deleted html:spark\n");
}

#[test]
fn a_preset_saved_by_a_run_and_not_touched_since_deletes_under_the_run() {
    let rig = Rig::new("preset");
    let file = rig.write("spark.html", VALID);
    rig.text(&["effects", "import", &file]);
    rig.text(&["effects", "preset", "save", "html:spark", "Night", "--prop", "speed=7", "--run", "r1"]);
    assert_eq!(
        rig.text(&["effects", "preset", "delete", "html:spark", "Night", "--run", "r1"]),
        "deleted preset \"Night\" of html:spark\n"
    );
}
