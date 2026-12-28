//! #473, the class check: after a failed save, memory, disk and the lights agree.
//!
//! Every route that writes a store is run with its next write failing. The store's documents in
//! memory, the files on disk and what the engine holds must all be as they were before. A new
//! route that takes PUT, PATCH, POST or DELETE is in [`cases`] or in [`NO_STORE_WRITE`], or the
//! first test fails.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_daemon::storage::{write_gate_in, Store};
use canvas_proto::api::{routes, LinkState};
use canvas_proto::device::{DeviceId, DeviceKind};
use canvas_proto::fans::ChipProblem;
use canvas_proto::scene::{Arrangement, Group, GroupMode, Light, LightsFile, Plays, Scene, ScenesFile};
use crate::common::{self, FakeAdapter, FakeEngine};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The mutating routes with no failed-write case here, each with why.
const NO_STORE_WRITE: &[(&str, &str)] = &[
    // Writes nothing of the daemon's.
    ("SAFE_START", "put"),
    ("DEVICE_IDENTIFY", "post"),
    ("EFFECT_PREVIEW", "post"),
    ("EFFECTS_INSPECT", "post"),
    ("EFFECT_DRAFT", "put"),
    ("EFFECT_DRAFT", "delete"),
    ("STACK_PREVIEW", "put"),
    ("STACK_PREVIEW", "delete"),
    ("LIGHTS_FLASH", "post"),
    ("DISPLAY_VALUE", "put"),
    ("PERIPHERAL", "patch"),
    // Its backup file is tested in the 8BitDo adapter: a failed save writes nothing to the pad.
    ("PERIPHERAL_CREATE_PROFILE", "post"),
    ("AUDIO_TEST", "put"),
    ("AUDIO_TEST", "delete"),
    ("QUIT", "post"),
    ("UPDATE_INSTALL", "post"),
    ("DIAG_BUNDLE", "post"),
    ("DIAG_READBACK", "post"),
    // One new file in the effects folder, read back from the folder: memory holds no copy.
    ("EFFECTS_IMPORT", "post"),
    // The fan service saves these: `fans_tests.rs` in canvas-svc fails its writes.
    ("FAN_HOT", "put"),
    ("FAN_GPU_WITHOUT_BOARD", "put"),
    ("FAN_TEST", "post"),
    ("FAN_HEADER", "patch"),
    ("FAN_HEADER_AVAILABILITY", "put"),
    ("FAN_PROFILE", "patch"),
    ("FAN_PROFILES", "put"),
    ("FAN_PROFILES", "delete"),
    ("FAN_PROFILE_RENAME", "put"),
    // Chain setup needs an open session: `chains.rs` fails each of its writes.
    ("CHAIN_SETUP", "post"),
    ("CHAIN_SETUP", "delete"),
    ("CHAIN_SETUP_LIGHT", "post"),
    ("CHAIN_SETUP_COMMIT", "post"),
    ("CHAIN_SETUP_EMPTY", "post"),
    // Its own file: `untested_drivers.rs` fails its write.
    ("DRIVER", "put"),
    // Writes a set of files: `save_errors.rs` leaves one half done and reads memory back.
    ("CONFIG_IMPORT", "post"),
];

const SPARK: &str = r##"<head><title>Spark</title></head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("stage").getContext("2d");
  function draw() { ctx.fillRect(0, 0, 320, 200); window.requestAnimationFrame(draw); }
  window.requestAnimationFrame(draw);
</script>"##;

struct Rig {
    router: axum::Router,
    app: Arc<App>,
    engine: Arc<FakeEngine>,
    home: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

const UNDRIVEN: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";

fn light(id: &str, device: &str) -> Light {
    Light {
        id: id.into(),
        device_id: DeviceId(device.into()),
        zone_index: 0,
        leds: None,
        name: None,
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    }
}

fn group(id: &str, member: &str) -> Group {
    Group {
        id: id.into(),
        name: id.into(),
        members: vec![member.into()],
        plays: Plays::Effect { effect: "aurora".into(), props: Default::default() },
        mode: GroupMode::default(),
        brightness: 100,
        sequence: None,
        extra: Default::default(),
    }
}

/// The daemon on fakes, with two lights in two scenes on disk and one resizable device.
async fn rig(number: usize) -> Rig {
    let home = std::env::temp_dir().join(format!("canvas-rgb-save-through-{number}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home");
    let lights = LightsFile {
        schema_version: canvas_proto::scene::LIGHTS_SCHEMA,
        lights: vec![light("one", "fake:a"), light("two", UNDRIVEN)],
        chains: Vec::new(),
        extra: Default::default(),
    };
    let scene = |id: &str, groups: Vec<Group>| Scene { id: id.into(), name: id.into(), rev: 1, groups, extra: Default::default() };
    let scenes = ScenesFile {
        schema_version: canvas_proto::scene::SCENES_SCHEMA,
        active: "main".into(),
        scenes: vec![scene("main", vec![group("g1", "one")]), scene("other", vec![group("g2", "two")])],
        extra: Default::default(),
    };
    canvas_daemon::storage::write_json(&home.join(canvas_proto::scene::LIGHTS_FILE), &lights).expect("lights.json");
    canvas_daemon::storage::write_json(&home.join(canvas_proto::scene::SCENES_FILE), &scenes).expect("scenes.json");

    let mut device = common::device("a", DeviceKind::Motherboard, 8);
    device.zones[0].resizable = true;
    device.zones[0].min_leds = 4;
    device.zones[0].max_leds = 16;
    let adapter = FakeAdapter::default();
    *adapter.devices.lock().unwrap() = vec![device.clone()];
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        Store::load_from(&home),
        engine.clone(),
        Box::new(adapter),
        TOKEN.into(),
        "0.0.0-test".into(),
        tx,
    );
    app.fakes = true;
    // An import writes here, never into the owner's effects folder.
    app.effects_dir = home.join("effects");
    std::fs::create_dir_all(&app.effects_dir).expect("the effects folder");
    let app = Arc::new(app);
    *app.devices.write().await = vec![device];
    // A note on the page, for the two fault routes.
    *app.openrgb.write().await = LinkState::Connected;
    let mut fans = canvas_daemon::fakes::fake_fans_status();
    fans.chip_problem = Some(ChipProblem::PawnIoUnavailable);
    *app.fans.write().await = Some(fans);
    Rig { router: api::router(app.clone()), app, engine, home }
}

async fn send(rig: &Rig, method: &str, path: &str, body: &str) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("Host", "127.0.0.1:9430")
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("the request builds");
    let response = rig.router.clone().oneshot(request).await.expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.expect("the body reads");
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// Every file in the home folder, by name. The snapshot folders are copies, not stores.
fn disk(home: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(home)
        .expect("the home is read")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.is_file())
        .map(|path| (path.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&path).expect("read")))
        .collect()
}

/// What the daemon holds of the stores, and what the engine was told.
async fn memory(rig: &Rig) -> String {
    let store = rig.app.store.read().await;
    format!(
        "{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\nengine {} {} {:?} {:?}",
        store.config,
        store.lights,
        store.scenes,
        store.zones,
        store.effects,
        store.displays,
        store.peripherals,
        rig.app.zones.read().await,
        // The counts only: the fake adapter narrows a resized zone's limits.
        rig.app.devices.read().await.iter().flat_map(|d| d.zones.iter().map(|z| z.led_count)).collect::<Vec<_>>(),
        rig.app.stacks.all(),
        rig.app.patterns.all(),
        rig.app.inputs.requested(),
        rig.engine.brightness.load(Ordering::SeqCst),
        rig.engine.warmth.load(Ordering::SeqCst),
        rig.engine.power.lock().unwrap(),
        rig.engine.white_balance.lock().unwrap(),
    )
}

struct Case {
    route: &'static str,
    verb: &'static str,
    /// Requests that must succeed first, so there is something to change.
    setup: Vec<(&'static str, String, String)>,
    path: String,
    body: String,
}

fn case(route: &'static str, verb: &'static str, path: impl Into<String>, body: impl Into<String>) -> Case {
    Case { route, verb, setup: Vec::new(), path: path.into(), body: body.into() }
}

impl Case {
    fn after(mut self, method: &'static str, path: impl Into<String>, body: impl Into<String>) -> Self {
        self.setup.push((method, path.into(), body.into()));
        self
    }
}

fn cases(fault: &str) -> Vec<Case> {
    let at = |route: &str, values: &[(&str, &str)]| {
        values.iter().fold(route.to_string(), |path, (key, value)| path.replace(&format!("{{{key}}}"), value))
    };
    let effect = |route| at(route, &[("id", "aurora")]);
    let presets = effect(routes::EFFECT_PRESETS);
    let preset = at(routes::EFFECT_PRESET, &[("id", "aurora"), ("name", "Gale")]);
    let gale = r#"{"name":"Gale","props":{}}"#;
    let white = at(routes::DEVICE_WHITE_BALANCE, &[("id", "fake:a")]);
    let gains = r#"{"red":0.5,"green":1.0,"blue":1.0}"#;
    let display = at(routes::DISPLAY, &[("id", "display:x")]);
    let screen = r#"{"device":"display:x","source":{"kind":"api"},"unit":"celsius","decimals":0,"blink_above":null}"#;
    let stack = at(routes::STACK, &[("id", "stack:S")]);
    let layers = r#"{"id":"stack:S","layers":[{"id":"l1","name":"Sky","effect":"aurora"}]}"#;
    let pattern = at(routes::PATTERN, &[("id", "pattern:P")]);
    let dots = serde_json::json!({
        "id": "pattern:P",
        "built_on": { "led_count": 1, "arrangement": "ring" },
        "frames": [{ "colors": ["#ff0000"], "hold": 0 }],
        "motion": canvas_proto::pattern::Motion::none(),
    })
    .to_string();
    let scene = |route| at(route, &[("id", "main"), ("group", "g1")]);
    let main = serde_json::json!({ "id": "main", "name": "Renamed", "rev": 1, "groups": [
        { "id": "g1", "name": "g1", "members": ["one"], "plays": { "type": "off" } }
    ]});
    let note = at(routes::FAULT_DISMISS, &[("key", fault)]);
    let empty = String::new;
    vec![
        case("OUTPUT", "patch", routes::OUTPUT, r#"{"brightness":40,"warmth":3000,"power":"paused"}"#),
        case("DEVICE_ZONE", "patch", at(routes::DEVICE_ZONE, &[("id", "fake:a"), ("zone", "0")]), r#"{"led_count":12}"#),
        case("DEVICE_WHITE_BALANCE", "put", white.clone(), gains),
        case("DEVICE_WHITE_BALANCE", "delete", white.clone(), empty()).after("PUT", white, gains),
        case("EFFECT", "put", effect(routes::EFFECT), empty()),
        // Only the user's own effect can be deleted: one is imported, with a favourite to lose.
        case("EFFECT", "delete", at(routes::EFFECT, &[("id", "html:spark")]), empty())
            .after("POST", routes::EFFECTS_IMPORT, serde_json::json!({ "file_name": "spark.html", "html": SPARK, "replace": false }).to_string())
            .after("PUT", at(routes::EFFECT_FAVORITE, &[("id", "html:spark")]), r#"{"favorite":true}"#),
        case("EFFECT_DEFAULTS", "patch", effect(routes::EFFECT_DEFAULTS), r#"{"speed":{"type":"number","value":3}}"#),
        case("EFFECT_FAVORITE", "put", effect(routes::EFFECT_FAVORITE), r#"{"favorite":true}"#),
        case("EFFECT_PRESETS", "post", presets.clone(), gale),
        case("EFFECT_PRESET", "put", preset.clone(), r#"{"rename_to":"Calm","props":{},"expected":{}}"#)
            .after("POST", presets.clone(), gale),
        case("EFFECT_PRESET", "delete", preset, empty()).after("POST", presets, gale),
        case("EFFECT_ACTIVATE", "post", effect(routes::EFFECT_ACTIVATE), "{}"),
        case("SCENES", "post", routes::SCENES, r#"{"name":"Third"}"#),
        case("SCENES", "put", routes::SCENES, r#"{"order":["other","main"],"expected_order":["main","other"]}"#),
        case("SCENE_ACTIVE", "put", routes::SCENE_ACTIVE, r#"{"id":"other"}"#),
        case("SCENE", "put", scene(routes::SCENE), serde_json::json!({ "scene": main, "expected_rev": 1 }).to_string()),
        case("SCENE", "delete", scene(routes::SCENE), empty()),
        case("GROUP_PROPS", "patch", scene(routes::GROUP_PROPS), r#"{"speed":{"type":"number","value":3}}"#),
        case("GROUP_BRIGHTNESS", "put", scene(routes::GROUP_BRIGHTNESS), r#"{"brightness":30}"#),
        case("GROUP_MOVE", "post", scene(routes::GROUP_MOVE), r#"{"to":"other","copy":true,"expected_rev_from":1,"expected_rev_to":1}"#),
        case("LIGHT", "patch", at(routes::LIGHT, &[("id", "one")]), r#"{"name":"Desk"}"#),
        case("LIGHT", "delete", at(routes::LIGHT, &[("id", "two")]), empty()),
        case("STACK", "put", stack.clone(), layers),
        case("STACK", "delete", stack.clone(), empty()).after("PUT", stack, layers),
        case(
            "STACKS_IMPORT",
            "post",
            routes::STACKS_IMPORT,
            serde_json::json!({
                "pack": {
                    "format": "canvas-rgb-stack",
                    "format_version": 1,
                    "stack": { "id": "stack:Packed", "layers": [{ "id": "l1", "name": "Sky", "effect": "aurora" }] },
                    "effects": [],
                    "presets": {}
                }
            })
            .to_string(),
        ),
        case("PATTERN", "put", pattern.clone(), dots.clone()),
        case("PATTERN", "delete", pattern.clone(), empty()).after("PUT", pattern, dots),
        case("DISPLAY", "put", display.clone(), screen),
        case("DISPLAY", "delete", display.clone(), empty()).after("PUT", display, screen),
        case("PERIPHERAL_ACCESS", "put", at(routes::PERIPHERAL_ACCESS, &[("id", "x")]), r#"{"reads":true,"writes":false}"#),
        case("SETTINGS", "put", routes::SETTINGS, serde_json::json!(canvas_proto::config::Settings { fps: 45, ..Default::default() }).to_string()),
        case("AUDIO_SOURCE", "put", routes::AUDIO_SOURCE, r#"{"kind":"follow_default"}"#)
            .after("PUT", routes::AUDIO_SOURCE, r#"{"kind":"endpoint","id":"mic","flow":"capture","name_hint":"Mic"}"#),
        case("DISMISS_ZONE_PANEL", "post", routes::DISMISS_ZONE_PANEL, empty()),
        case("FAULT_DISMISS", "post", note.clone(), empty()),
        case("FAULT_DISMISS", "delete", note.clone(), empty()).after("POST", note, empty()),
        case("ONBOARDING_COMPLETE", "post", routes::ONBOARDING_COMPLETE, empty()),
    ]
}

/// The mutating verbs of every `.route(routes::NAME, ..)` in the router.
fn router_routes() -> Vec<(String, &'static str)> {
    let source = include_str!("../src/api/mod.rs");
    let mut found = Vec::new();
    for chunk in source.split(".route(").skip(1) {
        let Some(name) = chunk.split_once("routes::").map(|(_, rest)| {
            rest.chars().take_while(|c| c.is_ascii_uppercase() || *c == '_').collect::<String>()
        }) else {
            continue;
        };
        for verb in ["put", "patch", "post", "delete"] {
            let call = format!("{verb}(");
            let used = chunk.match_indices(&call).any(|(at, _)| {
                !chunk[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_')
            });
            if used {
                found.push((name.clone(), verb));
            }
        }
    }
    found
}

#[test]
fn every_mutating_route_has_a_failed_write_case_or_a_reason() {
    let found = router_routes();
    assert!(found.len() > 40, "the router was not read: {found:?}");
    let cases = cases("0");
    let missing: Vec<_> = found
        .iter()
        .filter(|(route, verb)| {
            !cases.iter().any(|c| c.route == route && c.verb == *verb)
                && !NO_STORE_WRITE.iter().any(|(r, v)| r == route && v == verb)
        })
        .collect();
    assert!(missing.is_empty(), "a route with no failed-write case (#473): {missing:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_save_leaves_memory_disk_and_the_lights_as_they_were() {
    let fault = canvas_daemon::faults::key(canvas_proto::api::FaultKind::FanChip, None, "pawn_io_unavailable");
    let mut wrong = Vec::new();
    for (number, mut case) in cases(&fault).into_iter().enumerate() {
        let rig = rig(number).await;
        let name = format!("{} {}", case.verb.to_uppercase(), case.path);
        for (method, path, body) in &case.setup {
            let (status, answer) = send(&rig, method, path, body).await;
            assert!(status.is_success(), "{name}: setup {method} {path}: {status} {answer}");
        }
        // A preset editor's PUT carries the whole detail, as the daemon gave it.
        if case.route == "EFFECT" && case.verb == "put" {
            let (_, mut detail) = send(&rig, "GET", &case.path, "").await;
            detail["favorite"] = serde_json::json!(true);
            case.body = detail.to_string();
        }
        let memory_before = memory(&rig).await;
        let disk_before = disk(&rig.home);
        let gate = write_gate_in(&rig.home);
        // The next write of the store fails, whichever file it is.
        gate.fail_next();
        let (status, answer) = send(&rig, &case.verb.to_uppercase(), &case.path, &case.body).await;
        if !status.is_server_error() {
            wrong.push(format!("{name}: the write did not fail: {status} {answer}"));
            continue;
        }
        let memory_after = memory(&rig).await;
        if memory_after != memory_before {
            let line = memory_before
                .lines()
                .zip(memory_after.lines())
                .find(|(a, b)| a != b)
                .map(|(a, b)| format!("\n  was {a}\n  is  {b}"))
                .unwrap_or_default();
            wrong.push(format!("{name}: memory changed{line}"));
        }
        if disk(&rig.home) != disk_before {
            wrong.push(format!("{name}: the files changed"));
        }
    }
    assert!(wrong.is_empty(), "after a failed save (#473):\n{}", wrong.join("\n"));
}

/// A zone save that failed and could not put the old length back says so.
#[tokio::test]
async fn a_zone_that_could_not_be_resized_back_is_said() {
    let home = std::env::temp_dir().join(format!("canvas-rgb-resize-back-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home");
    let mut device = common::device("a", DeviceKind::Motherboard, 8);
    device.zones[0].resizable = true;
    device.zones[0].max_leds = 16;
    let adapter = FakeAdapter::default();
    *adapter.devices.lock().unwrap() = vec![device.clone()];
    adapter.fail_zone_sizes.lock().unwrap().push((device.id.clone(), 0, 8));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        Store::at(&home),
        Arc::new(FakeEngine::default()),
        Box::new(adapter),
        TOKEN.into(),
        "0.0.0-test".into(),
        tx,
    ));
    *app.devices.write().await = vec![device];
    let router = api::router(app);
    write_gate_in(&home).fail_next();
    let request = Request::builder()
        .method("PATCH")
        .uri("/api/v1/devices/fake:a/zones/0")
        .header("Host", "127.0.0.1:9430")
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .body(Body::from(r#"{"led_count":12}"#))
        .expect("the request builds");
    let response = router.oneshot(request).await.expect("the router answers");
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.expect("the body reads");
    let _ = std::fs::remove_dir_all(&home);
    let answer: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("still has 12 LEDs"), "{message}");
}
