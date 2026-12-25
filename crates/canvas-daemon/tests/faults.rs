//! Issue #580: hardware notes on the fakes. No real device, service or config folder is touched.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::faults::{clear_fan_if_healthy, clear_openrgb_if_healthy, key};
use canvas_daemon::state::App;
use canvas_proto::api::{routes, FaultKind, LinkState, Status};
use canvas_proto::fans::{ChipProblem, FansStatus};
use common::{FakeAdapter, FakeEngine};
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-faults-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the test home is created");
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn build() -> (axum::Router, Arc<App>, TempHome) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    (api::router(app.clone()), app, home)
}

fn request(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("the request builds")
}

async fn body<T: serde::de::DeserializeOwned>(response: axum::response::Response) -> T {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.expect("the body is read");
    serde_json::from_slice(&bytes).expect("the body is the answer type")
}

fn bad_fans(problem: ChipProblem) -> FansStatus {
    let mut status = canvas_daemon::fakes::fake_fans_status();
    status.chip_problem = Some(problem);
    status
}

async fn status_of(router: &axum::Router) -> Status {
    body::<Status>(router.clone().oneshot(request("GET", routes::STATUS)).await.expect("the router answers")).await
}

#[tokio::test]
async fn faults_appear_on_a_bad_state_and_not_on_connecting_or_unchecked() {
    let (router, app, _home) = build();
    *app.fans.write().await = Some(bad_fans(ChipProblem::PawnIoUnavailable));
    *app.openrgb.write().await = LinkState::Down;
    let status = status_of(&router).await;
    assert_eq!(status.faults.len(), 2, "both definite bad states are notes");
    assert!(status.faults.iter().any(|f| f.kind == FaultKind::FanChip));
    assert!(status.faults.iter().any(|f| f.kind == FaultKind::OpenRgbDown));

    *app.openrgb.write().await = LinkState::Connecting;
    let status = status_of(&router).await;
    assert_eq!(status.faults.len(), 1, "connecting is not a fault");

    let mut unchecked = bad_fans(ChipProblem::ChipNotFound);
    unchecked.chip_checked = false;
    *app.fans.write().await = Some(unchecked);
    assert!(status_of(&router).await.faults.is_empty(), "an unchecked service is silent");
}

#[tokio::test]
async fn the_dismiss_route_hides_the_page_note_and_keeps_the_strip_count() {
    let (router, app, home) = build();
    *app.openrgb.write().await = LinkState::Connected;
    *app.fans.write().await = Some(bad_fans(ChipProblem::PawnIoUnavailable));
    let fault_key = status_of(&router).await.faults[0].key.clone();
    assert_eq!(fault_key, key(FaultKind::FanChip, None, "pawn_io_unavailable"));

    let response = router
        .clone()
        .oneshot(request("POST", &routes::FAULT_DISMISS.replace("{key}", &fault_key)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let answer: serde_json::Value = body(response).await;
    assert_eq!(answer["ok"], true);

    let status = status_of(&router).await;
    assert_eq!(status.faults.len(), 1, "a dismissed fault stays in the list");
    assert!(status.faults[0].dismissed);
    let saved = std::fs::read_to_string(home.path.join("config.toml")).expect("the config was written");
    assert!(saved.contains(&fault_key), "the key is stored in config.toml");

    // A bad key is refused, so arbitrary text never enters the store.
    let response = router
        .oneshot(request("POST", "/api/v1/faults/not-a-key/dismiss"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_clear_needs_an_observed_healthy_state_and_writes_only_when_the_key_is_present() {
    let (_router, app, home) = build();
    let config_path = home.path.join("config.toml");
    let fan_key = key(FaultKind::FanChip, None, "pawn_io_unavailable");
    let openrgb_key = key(FaultKind::OpenRgbDown, None, "down");
    // The spaced-out first line is written in a form no save produces, so it says whether a
    // write happened without leaning on the clock (an unknown field no longer does: a save
    // keeps the fields a later version wrote, #913).
    let untouched = "schema_version    =    1";
    let seed = format!(
        "{untouched}\nfirst_run_done = true\nzone_panel_dismissed = true\nonboarding_complete = true\ndismissed_faults = [\"{fan_key}\", \"{openrgb_key}\"]\n[settings]\nfps = 30\nblack_on_lock = false\non_quit = \"black\"\nbrightness = 100\npower = \"running\"\n"
    );
    std::fs::write(&config_path, seed).expect("the test config is written");
    let mut store = app.store.write().await;
    store.config = toml::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    drop(store);

    let mut unchecked = canvas_daemon::fakes::fake_fans_status();
    unchecked.chip_checked = false;
    clear_fan_if_healthy(&app, &unchecked).await;
    clear_openrgb_if_healthy(&app, LinkState::Connecting).await;
    clear_openrgb_if_healthy(&app, LinkState::Down).await;
    let text = std::fs::read_to_string(&config_path).unwrap();
    assert!(text.contains(untouched), "no healthy observation wrote nothing");
    assert!(text.contains(&fan_key) && text.contains(&openrgb_key));

    clear_fan_if_healthy(&app, &bad_fans(ChipProblem::ChipNotFound)).await;
    let text = std::fs::read_to_string(&config_path).unwrap();
    assert!(text.contains(untouched), "a still-bad chip wrote nothing");

    // The cause change's old key waits for a healthy chip, not merely for absence.
    let healthy = canvas_daemon::fakes::fake_fans_status();
    clear_fan_if_healthy(&app, &healthy).await;
    clear_openrgb_if_healthy(&app, LinkState::Connected).await;
    let text = std::fs::read_to_string(&config_path).unwrap();
    assert!(!text.contains(untouched), "a clear saved the config");
    assert!(!text.contains(&fan_key) && !text.contains(&openrgb_key));

    // A second clear with nothing present is a no-op and writes no file again.
    clear_fan_if_healthy(&app, &healthy).await;
    let text = std::fs::read_to_string(&config_path).unwrap();
    assert!(!text.contains(&fan_key), "the key stays gone");
    assert!(app.store.read().await.config.dismissed_faults.is_empty());
}

#[tokio::test]
async fn an_old_config_without_dismissed_faults_loads() {
    let home = TempHome::new();
    std::fs::write(
        home.path.join("config.toml"),
        "schema_version = 1\nfirst_run_done = true\nzone_panel_dismissed = true\nonboarding_complete = true\n\n[settings]\nfps = 30\nblack_on_lock = false\non_quit = \"black\"\nbrightness = 100\npower = \"running\"\n",
    )
    .expect("the old config is written");
    let store = canvas_daemon::storage::Store::at(&home.path);
    assert!(store.config.dismissed_faults.is_empty());
    // A status read with that store still has no notes and never writes the file back.
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(store, Arc::new(FakeEngine::default()), Box::new(FakeAdapter::default()), TOKEN.to_string(), "test".into(), tx));
    *app.openrgb.write().await = LinkState::Connected;
    let router = api::router(app);
    assert!(status_of(&router).await.faults.is_empty());
    let text = std::fs::read_to_string(home.path.join("config.toml")).unwrap();
    assert!(!text.contains("dismissed_faults"));
}

/// A config with a marker field that a save would drop, so a write is observable without a clock.
fn seeded_app(keys: &[String]) -> (axum::Router, Arc<App>, TempHome) {
    let home = TempHome::new();
    let list = keys.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    let config = format!(
        "schema_version = 1\nfirst_run_done = true\nzone_panel_dismissed = true\nonboarding_complete = true\ndismissed_faults = [{list}]\n\n[settings]\nfps = 30\nblack_on_lock = false\non_quit = \"black\"\nbrightness = 100\npower = \"running\"\n"
    );
    std::fs::write(home.path.join("config.toml"), &config).expect("the test config is written");
    let mut store = canvas_daemon::storage::Store::at(&home.path);
    store.config = toml::from_str(&config).expect("the seeded config parses");
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(store, engine, Box::new(FakeAdapter::default()), TOKEN.to_string(), "test".into(), tx));
    (api::router(app.clone()), app, home)
}

#[tokio::test]
async fn an_unknown_hex_key_is_refused_and_writes_nothing() {
    let (router, app, _home) = seeded_app(&[]);
    *app.openrgb.write().await = LinkState::Connected;
    *app.fans.write().await = Some(bad_fans(ChipProblem::PawnIoUnavailable));
    let unknown = "deadbeefdeadbeef";
    let response = router
        .oneshot(request("POST", &routes::FAULT_DISMISS.replace("{key}", unknown)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let answer: serde_json::Value = body(response).await;
    assert_eq!(answer["error"], "not_found", "the spine's 404 code names no unknown_fault code");
    assert!(answer["message"].as_str().unwrap_or("").contains("not active"));
    assert!(app.store.read().await.config.dismissed_faults.is_empty(), "a refused key was not stored");
}

#[tokio::test]
async fn the_dismissal_store_is_capped_at_32_keys() {
    // Start over the cap: one dismiss must shrink the list to 32, not drop a single key.
    let old: Vec<String> = (0..40).map(|n| format!("{n:016x}")).collect();
    let current = key(FaultKind::FanChip, None, "pawn_io_unavailable");
    let (router, app, _home) = seeded_app(&old);
    assert_eq!(app.store.read().await.config.dismissed_faults.len(), 40, "the seeded keys loaded");
    *app.openrgb.write().await = LinkState::Connected;
    *app.fans.write().await = Some(bad_fans(ChipProblem::PawnIoUnavailable));
    let response = router
        .oneshot(request("POST", &routes::FAULT_DISMISS.replace("{key}", &current)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let stored = app.store.read().await.config.dismissed_faults.clone();
    assert_eq!(stored.len(), 32, "the oversized list was trimmed to the cap in one go");
    assert!(stored.contains(&current));
    // 40 seeded keys plus the new one makes 41; the nine oldest go in one trim.
    for dropped in &old[..9] {
        assert!(!stored.contains(dropped), "the nine oldest keys were dropped");
    }
    assert!(stored.contains(&old[9]), "the tenth key is kept");
}

#[tokio::test]
async fn healthy_polls_with_no_key_do_not_touch_the_store() {
    let (_router, app, home) = seeded_app(&[]);
    let path = home.path.join("config.toml");
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let healthy = canvas_daemon::fakes::fake_fans_status();
    for _ in 0..100 {
        clear_fan_if_healthy(&app, &healthy).await;
        clear_openrgb_if_healthy(&app, LinkState::Connected).await;
    }
    // A save writes a new file: its bytes and its timestamp both change. Neither is a process-
    // global counter, so other tests saving in parallel cannot move this test's verdict.
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "the config file was not rewritten");
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before, "the config file's time did not move");
}

#[tokio::test]
async fn show_again_removes_a_dismissal_key() {
    let current = key(FaultKind::FanChip, None, "pawn_io_unavailable");
    let (router, app, _home) = seeded_app(std::slice::from_ref(&current));
    *app.openrgb.write().await = LinkState::Connected;
    *app.fans.write().await = Some(bad_fans(ChipProblem::PawnIoUnavailable));
    let response = router
        .clone()
        .oneshot(request("DELETE", &routes::FAULT_DISMISS.replace("{key}", &current)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.store.read().await.config.dismissed_faults.is_empty());
    let faults = status_of(&router.clone()).await.faults;
    assert_eq!(faults.len(), 1);
    assert!(!faults[0].dismissed);
}

/// #473 review: a dismissal that cannot be cleared on disk is still cleared in memory, so a fault
/// that comes back is shown and no later healthy poll writes again.
#[tokio::test]
async fn a_clear_that_cannot_be_saved_still_lets_the_note_come_back() {
    let (_router, app, home) = build();
    let openrgb_key = key(FaultKind::OpenRgbDown, None, "down");
    app.store.write().await.config.dismissed_faults.push(openrgb_key.clone());
    canvas_daemon::storage::write_gate_in(&home.path).fail_next();
    clear_openrgb_if_healthy(&app, LinkState::Connected).await;
    assert!(app.store.read().await.config.dismissed_faults.is_empty());
}

/// #909 A-200: damaged files that were copied aside each raise one dismissible note naming the
/// file and its copy, without any full path. Clean, first-run, empty and locked homes raise none.
#[tokio::test]
async fn damaged_saved_files_raise_notes_that_can_be_dismissed() {
    let home = TempHome::new();
    std::fs::write(home.path.join("config.toml"), "not = [valid toml").unwrap();
    std::fs::write(home.path.join("effects.json"), "{ not json").unwrap();
    std::fs::write(home.path.join("stacks.json"), "{ broken stacks").unwrap();

    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    app.stacks.reload_with(&canvas_daemon::stacks::KnownEffects::default());
    *app.openrgb.write().await = LinkState::Connected;
    let router = api::router(app.clone());

    let status = status_of(&router).await;
    let home_str = home.path.to_string_lossy();
    let mut keys = std::collections::BTreeMap::new();
    for file in ["config.toml", "effects.json", "stacks.json"] {
        let matches: Vec<_> = status
            .faults
            .iter()
            .filter(|f| f.kind == FaultKind::SavedFileSetAside && f.affected.contains(file))
            .collect();
        assert_eq!(matches.len(), 1, "expected one note for {file}, got: {:?}", status.faults);
        let note = matches[0];
        assert!(
            note.fix.contains(&format!("{file}.")) && note.fix.contains(".corrupt"),
            "expected {file} copy name in fix: {}",
            note.fix
        );
        assert!(!note.affected.contains(home_str.as_ref()), "full path leaked in affected");
        assert!(!note.fix.contains(home_str.as_ref()), "full path leaked in fix");
        assert!(!note.dismissed);
        keys.insert(file, note.key.clone());
    }
    assert_eq!(status.faults.len(), 3, "no extra notes: {:?}", status.faults);

    // Dismissing one note persists in config.toml and keeps it in the list as dismissed.
    let effects_key = keys["effects.json"].clone();
    let response = router
        .clone()
        .oneshot(request("POST", &routes::FAULT_DISMISS.replace("{key}", &effects_key)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let after = status_of(&router).await;
    let effects_note = after.faults.iter().find(|f| f.key == effects_key).unwrap();
    assert!(effects_note.dismissed);
    assert_eq!(after.faults.len(), 3);

    // Reloading status keeps the notes while the daemon runs.
    let reloaded = status_of(&router).await;
    assert_eq!(reloaded.faults.len(), 3);
    assert!(reloaded.faults.iter().find(|f| f.key == effects_key).unwrap().dismissed);

    // A different damaged copy of the same file gets a new key, so the old dismissal does not hide it.
    std::fs::write(home.path.join("effects.json"), "{ different broken json").unwrap();
    let _ = canvas_daemon::storage::read_parsed_recorded::<canvas_proto::config::EffectsFile>(
        &home.path.join("effects.json"),
        canvas_proto::config::EFFECTS_SCHEMA,
        "effects.json",
    );
    let replaced = status_of(&router).await;
    let new_effects = replaced
        .faults
        .iter()
        .filter(|f| f.affected.contains("effects.json"))
        .collect::<Vec<_>>();
    assert_eq!(new_effects.len(), 1, "still one note per file");
    assert_ne!(new_effects[0].key, effects_key, "new copy must have a new key");
    assert!(!new_effects[0].dismissed, "old dismissal must not hide the new copy");
}

/// #909 A-200 round 2 (B1): a valid `patterns.json` with one dropped entry keeps the good pattern
/// and copies the old file aside on the first save — it must NOT raise a "could not be read and
/// was reset / defaults were used" note.
#[tokio::test]
async fn a_dropped_pattern_entry_and_save_raise_no_set_aside_note() {
    use canvas_proto::pattern::{BuiltOn, Frame, Motion, Pattern, PatternsFile, PATTERNS_FILE, PATTERNS_SCHEMA};
    use canvas_proto::scene::Arrangement;
    use canvas_proto::Rgb8;
    let home = TempHome::new();
    let good = Pattern {
        rev: 0,
        id: "pattern:Good".into(),
        built_on: BuiltOn { led_count: 2, arrangement: Arrangement::Ring, grid: None , extra: Default::default() },
        frames: vec![Frame {
            colors: vec![Rgb8::new(255, 0, 0), Rgb8::new(0, 255, 0)],
            hold: 0,
            transition: None,
            extra: Default::default(),
        }],
        motion: Motion::none(),
        playback: None,
        extra: Default::default(),
    };
    let bad = serde_json::json!({
        "id": "pattern:Bad",
        "built_on": { "led_count": 2, "arrangement": "ring" },
        "frames": [{ "colors": ["not-a-color"], "hold": 0 }],
    });
    let file = serde_json::json!({
        "schema_version": PATTERNS_SCHEMA,
        "patterns": [serde_json::to_value(&good).unwrap(), bad],
    });
    let _ = PatternsFile::default();
    std::fs::write(home.path.join(PATTERNS_FILE), serde_json::to_vec_pretty(&file).unwrap()).unwrap();

    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    *app.openrgb.write().await = LinkState::Connected;
    assert_eq!(app.patterns.all().len(), 1, "the good pattern loaded");

    // Save a new pattern: triggers keep_aside_after_a_dropped_load -> storage::quarantine.
    let mut new_pat = app.patterns.all()[0].clone();
    new_pat.id = "pattern:Second".into();
    app.patterns.put(new_pat).expect("saving the second pattern works");

    let copied = std::fs::read_dir(&home.path)
        .unwrap()
        .flatten()
        .any(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("patterns.json.") && n.ends_with(".corrupt")
        });
    assert!(copied, "keep_aside_after_a_dropped_load must have copied patterns.json aside");

    let status = status_of(&api::router(app)).await;
    assert!(
        status.faults.iter().all(|f| f.kind != FaultKind::SavedFileSetAside),
        "a partial load and save must raise no set-aside note, got: {:?}",
        status.faults
    );
}

/// #909 A-200 round 2 (B1): a valid `stacks.json` with one dropped stack keeps the good stack
/// and copies the old file aside on the first save — it must NOT raise a set-aside note.
#[tokio::test]
async fn a_dropped_stack_entry_and_save_raise_no_set_aside_note() {
    use canvas_proto::stack::{BlendMode, LayerArea, Stack, StackFile, StackLayer, STACKS_FILE, STACKS_SCHEMA};
    let home = TempHome::new();
    let good = Stack {
        rev: 1,
        id: "stack:Good".into(),
        layers: vec![StackLayer {
            id: "l1".into(),
            name: "Base".into(),
            effect: "solid".into(),
            props: Default::default(),
            area: LayerArea::Canvas,
            blend: BlendMode::Normal,
            opacity: 100,
            visible: true,
            mask: None,
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    let bad = Stack {
        rev: 1,
        id: "not-a-stack-id".into(),
        layers: Vec::new(),
        extra: Default::default(),
    };
    let file = StackFile { schema_version: STACKS_SCHEMA, stacks: vec![good, bad] , extra: Default::default() };
    std::fs::write(home.path.join(STACKS_FILE), serde_json::to_vec_pretty(&file).unwrap()).unwrap();

    let schemas: Vec<_> = canvas_effects::registry().into_iter().map(|f| f().schema()).collect();
    let known = canvas_daemon::stacks::KnownEffects::from_schemas(&schemas);
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    app.stacks.reload_with(&known);
    *app.openrgb.write().await = LinkState::Connected;
    app.stacks.save().expect("saving the kept stacks works");

    let copied = std::fs::read_dir(&home.path)
        .unwrap()
        .flatten()
        .any(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.starts_with("stacks.json.") && n.ends_with(".corrupt")
        });
    assert!(copied, "keep_aside_after_a_dropped_load must have copied stacks.json aside");

    let status = status_of(&api::router(app)).await;
    assert!(
        status.faults.iter().all(|f| f.kind != FaultKind::SavedFileSetAside),
        "a partial stacks load and save must raise no set-aside note, got: {:?}",
        status.faults
    );
}

/// #909 A-200 round 2 (B2): a damaged `chain-intent.json` replaced by a new setup, and mid-run
/// export/import reads (`stacks::read_file`, `storage::load_fans_last`), must NOT raise a
/// "could not be read and was reset / defaults were used" note.
#[tokio::test]
async fn chain_recovery_records_and_mid_run_reads_raise_no_set_aside_note() {
    use canvas_daemon::chain_records::{write_records, IntentRecord, RestoreRecord};
    use canvas_proto::device::DeviceId;
    use canvas_proto::scene::CHAIN_INTENT_FILE;
    let home = TempHome::new();
    std::fs::write(home.path.join(CHAIN_INTENT_FILE), "{ damaged intent").unwrap();
    let restore = RestoreRecord { device_id: DeviceId("dev:1".into()), zone_index: 0, leds: 12 };
    let intent = IntentRecord {
        device_id: DeviceId("dev:1".into()),
        zone_index: 0,
        restore_leds: 12,
        final_leds: 24,
        snapshot: "snap-1".into(),
        files_restored: false,
    };
    write_records(&home.path, &restore, &intent).expect("new setup writes its records");

    let store = canvas_daemon::storage::Store::at(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    *app.openrgb.write().await = LinkState::Connected;

    // Mid-run export/import reads after a file becomes damaged post-startup.
    std::fs::write(home.path.join(canvas_proto::stack::STACKS_FILE), "{ damaged later").unwrap();
    let _ = canvas_daemon::stacks::read_file(&home.path);
    std::fs::write(home.path.join(canvas_daemon::storage::FANS_LAST_FILE), "not = [toml").unwrap();
    let _ = canvas_daemon::storage::load_fans_last(&home.path);

    let status = status_of(&api::router(app)).await;
    assert!(
        status.faults.iter().all(|f| f.kind != FaultKind::SavedFileSetAside),
        "check_before_replace and mid-run reads must raise no set-aside note, got: {:?}",
        status.faults
    );
}

/// #909 A-200 round 2: every saved file that falls back to defaults at load raises exactly one
/// `SavedFileSetAside` note naming the file and its `.corrupt` copy, with no full path.
#[tokio::test]
async fn every_file_that_falls_back_to_defaults_raises_one_note() {
    let home = TempHome::new();
    let files = [
        "config.toml",
        "zones.json",
        "effects.json",
        "displays.json",
        "peripherals.json",
        "fans.last.toml",
        "lights.json",
        "scenes.json",
        "stacks.json",
        "patterns.json",
        "peripheral-values.json",
    ];
    for file in files {
        let body = if file.ends_with(".toml") { "not = [valid toml" } else { "{ not json" };
        std::fs::write(home.path.join(file), body).unwrap();
    }

    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    app.stacks.reload_with(&canvas_daemon::stacks::KnownEffects::default());
    *app.openrgb.write().await = LinkState::Connected;
    let status = status_of(&api::router(app)).await;
    let home_str = home.path.to_string_lossy();
    for file in files {
        let matches: Vec<_> = status
            .faults
            .iter()
            .filter(|f| f.kind == FaultKind::SavedFileSetAside && f.affected.contains(file))
            .collect();
        assert_eq!(matches.len(), 1, "expected one note for {file}, got: {:?}", status.faults);
        let note = matches[0];
        assert!(
            note.fix.contains(&format!("{file}.")) && note.fix.contains(".corrupt"),
            "expected {file} copy name in fix: {}",
            note.fix
        );
        assert!(!note.affected.contains(home_str.as_ref()), "full path leaked in affected");
        assert!(!note.fix.contains(home_str.as_ref()), "full path leaked in fix");
    }
    assert_eq!(status.faults.len(), files.len());
}

/// #909 A-200: a first run, a clean start, an empty file, and a locked file raise no
/// `SavedFileSetAside` note.
#[tokio::test]
async fn clean_first_run_empty_and_locked_files_raise_no_set_aside_note() {
    // First run (empty home).
    let first = TempHome::new();
    let store = canvas_daemon::storage::Store::load_from(&first.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    *app.openrgb.write().await = LinkState::Connected;
    assert!(status_of(&api::router(app)).await.faults.is_empty());

    // Clean start with valid files and an empty effects.json.
    let clean = TempHome::new();
    std::fs::write(
        clean.path.join("config.toml"),
        "schema_version = 1\nfirst_run_done = true\nzone_panel_dismissed = true\nonboarding_complete = true\n\n[settings]\nfps = 30\nblack_on_lock = false\non_quit = \"black\"\nbrightness = 100\npower = \"running\"\n",
    )
    .unwrap();
    std::fs::write(clean.path.join("effects.json"), "").unwrap();
    let store = canvas_daemon::storage::Store::load_from(&clean.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    *app.openrgb.write().await = LinkState::Connected;
    assert!(status_of(&api::router(app)).await.faults.is_empty());

    // Locked file (share mode none on Windows): blocked, not set aside.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let locked_home = TempHome::new();
        let locked_file = locked_home.path.join("effects.json");
        std::fs::write(&locked_file, "{ \"schema_version\": 1 }").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&locked_file)
            .unwrap();
        let store = canvas_daemon::storage::Store::load_from(&locked_home.path);
        drop(held);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Arc::new(App::new(
            store,
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
        ));
        *app.openrgb.write().await = LinkState::Connected;
        assert!(
            status_of(&api::router(app))
                .await
                .faults
                .iter()
                .all(|f| f.kind != FaultKind::SavedFileSetAside)
        );
    }
}
