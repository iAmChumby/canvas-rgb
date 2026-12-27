//! The app and settings commands (#831), driven against the real router on fakes.
//!
//! The router's own answers are fed to the CLI functions through a recording fake `Api`, the
//! way `tests/peripherals.rs` does it, and the writes the CLI formed are then sent to the real
//! router to prove the daemon accepts them. No hardware, service or real config is touched:
//! the store lives in a temporary home.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::cli::{Api, CliError, Output};
use canvas_daemon::state::App;
use canvas_proto::api::routes;
use canvas_proto::fans::ChipProblem;
use common::{FakeAdapter, FakeEngine};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-app-cli-test-{}-{:?}",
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

fn request(method: &str, path: &str, body: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    builder
        .body(body.map(|text| Body::from(text.to_string())).unwrap_or_else(Body::empty))
        .expect("the request builds")
}

async fn call(router: &axum::Router, method: &str, path: &str, body: Option<&str>) -> axum::response::Response {
    router
        .clone()
        .oneshot(request(method, path, body))
        .await
        .expect("the router answers")
}

async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("the body is bounded");
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// An `Api` that answers with the router's own answers and records what it was asked for. A
/// write is answered with what was written, as the daemon answers one.
struct FakeApi {
    answers: BTreeMap<String, serde_json::Value>,
    calls: Mutex<Vec<(String, String, Option<String>)>>,
}

impl FakeApi {
    fn new() -> Self {
        Self { answers: BTreeMap::new(), calls: Mutex::new(Vec::new()) }
    }

    fn with(mut self, key: &str, answer: serde_json::Value) -> Self {
        self.answers.insert(key.to_string(), answer);
        self
    }

    fn calls(&self) -> Vec<(String, String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl Api for FakeApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if let Some(text) = body {
            if method == "PUT" || method == "PATCH" {
                return Ok(serde_json::from_str(text).unwrap_or(serde_json::Value::Null));
            }
        }
        Ok(self
            .answers
            .get(&format!("{method} {path}"))
            .cloned()
            .unwrap_or_else(|| serde_json::json!({ "ok": true })))
    }
}

#[tokio::test]
async fn settings_show_and_set_round_trip_through_the_router() {
    let (router, _app, _home) = build();

    let shown = json(call(&router, "GET", routes::SETTINGS, None).await).await;
    let api = FakeApi::new().with(&format!("GET {}", routes::SETTINGS), shown.clone());
    let Output::Json(answer) = canvas_daemon::cli::settings_show(&api, true).expect("the settings show")
    else {
        panic!("--json is json");
    };
    assert_eq!(answer, shown);
    let Output::Text(text) = canvas_daemon::cli::settings_show(&api, false).expect("the settings show")
    else {
        panic!("no --json is text");
    };
    assert!(text.contains("fps"), "{text}");

    let args = canvas_daemon::cli::SettingsSetArgs {
        pairs: vec!["fps=45".to_string()],
        from: None,
    };
    let Output::Text(text) = canvas_daemon::cli::settings_set(&api, &args, false).expect("the settings set")
    else {
        panic!("no --json is text");
    };
    assert!(text.contains("fps=45"), "{text}");
    let calls = api.calls();
    let put = calls.iter().find(|(method, _, _)| method == "PUT").expect("a write was sent");
    let rev = shown["rev"].as_u64().unwrap_or(0);
    assert_eq!(put.1, format!("{}?expected_rev={rev}", routes::SETTINGS));
    let body = put.2.as_deref().expect("a body");

    // The daemon itself takes the write the CLI formed, and a second one from the same rev is
    // the 409 the person must see.
    let response = call(&router, "PUT", &put.1, Some(body)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json(response).await;
    assert_eq!(saved["fps"], 45);
    assert_eq!(saved["rev"], rev + 1);

    let response = call(&router, "PUT", &put.1, Some(body)).await;
    assert_eq!(response.status(), StatusCode::CONFLICT, "a stale rev is refused whole");
    let refused = json(response).await;
    assert_eq!(refused["error"], "stale");
}

#[tokio::test]
async fn about_and_output_status_read_the_router_answers() {
    let (router, _app, _home) = build();

    let facts = json(call(&router, "GET", routes::ABOUT, None).await).await;
    let report = json(call(&router, "GET", routes::ABOUT_REPORT, None).await).await;
    let state = json(call(&router, "GET", routes::OUTPUT, None).await).await;
    let api = FakeApi::new()
        .with(&format!("GET {}", routes::ABOUT), facts)
        .with(&format!("GET {}", routes::ABOUT_REPORT), report.clone())
        .with(&format!("GET {}", routes::OUTPUT), state);

    let Output::Text(text) = canvas_daemon::cli::about(&api, &canvas_daemon::cli::AboutArgs { report: false }, false)
        .expect("about prints")
    else {
        panic!("no --json is text");
    };
    assert!(text.contains("version"), "{text}");

    let Output::Text(text) = canvas_daemon::cli::about(&api, &canvas_daemon::cli::AboutArgs { report: true }, false)
        .expect("the report prints")
    else {
        panic!("no --json is text");
    };
    assert_eq!(text.trim(), report["markdown"].as_str().unwrap_or("").trim(), "the report is the daemon's markdown");

    let Output::Text(text) = canvas_daemon::cli::output_status(&api, false).expect("the output state prints")
    else {
        panic!("no --json is text");
    };
    assert!(text.contains("power"), "{text}");
    assert!(text.contains("brightness"), "{text}");
}

#[tokio::test]
async fn faults_dismiss_and_restore_move_the_real_note() {
    let (router, app, _home) = build();
    let mut fans = canvas_daemon::fakes::fake_fans_status();
    fans.chip_problem = Some(ChipProblem::PawnIoUnavailable);
    *app.fans.write().await = Some(fans);

    let status = json(call(&router, "GET", routes::STATUS, None).await).await;
    let key = status["faults"][0]["key"].as_str().expect("a fault key").to_string();

    let dismissed = json(
        call(&router, "POST", &routes::FAULT_DISMISS.replace("{key}", &key), None).await,
    )
    .await;
    let api = FakeApi::new();
    let Output::Json(answer) = canvas_daemon::cli::faults_dismiss(&api, &key, true).expect("the dismiss")
    else {
        panic!("--json is json");
    };
    assert_eq!(answer["ok"], true, "the CLI says what the daemon said: {dismissed}");
    assert_eq!(api.calls()[0].1, routes::FAULT_DISMISS.replace("{key}", &key));

    let status = json(call(&router, "GET", routes::STATUS, None).await).await;
    assert_eq!(status["faults"][0]["dismissed"], true);

    let response = call(&router, "DELETE", &routes::FAULT_DISMISS.replace("{key}", &key), None).await;
    assert_eq!(response.status(), StatusCode::OK);
    let Output::Text(text) = canvas_daemon::cli::faults_restore(&api, &key, false).expect("the restore")
    else {
        panic!("no --json is text");
    };
    assert!(text.contains("restored"), "{text}");

    let status = json(call(&router, "GET", routes::STATUS, None).await).await;
    assert_eq!(status["faults"][0]["dismissed"], false, "the note shows again");
}

#[tokio::test]
async fn setup_commands_land_on_the_real_router() {
    let (router, app, _home) = build();
    let api = FakeApi::new();

    let Output::Text(text) = canvas_daemon::cli::setup_dismiss_zone_panel(&api, false).expect("dismiss")
    else {
        panic!("no --json is text");
    };
    assert!(text.contains("zone panel"), "{text}");
    let response = call(&router, "POST", routes::DISMISS_ZONE_PANEL, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.store.read().await.config.zone_panel_dismissed);

    let Output::Text(text) = canvas_daemon::cli::setup_complete(&api, false).expect("complete")
    else {
        panic!("no --json is text");
    };
    assert!(text.contains("onboarding"), "{text}");
    let response = call(&router, "POST", routes::ONBOARDING_COMPLETE, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.store.read().await.config.onboarding_complete);

    let calls = api.calls();
    assert_eq!(calls[0].1, routes::DISMISS_ZONE_PANEL);
    assert_eq!(calls[1].1, routes::ONBOARDING_COMPLETE);
}

#[tokio::test]
async fn diag_bundle_list_reads_the_router_list() {
    let (router, _app, _home) = build();
    let listed = json(call(&router, "GET", routes::DIAG_BUNDLE, None).await).await;
    let api = FakeApi::new().with(&format!("GET {}", routes::DIAG_BUNDLE), listed.clone());
    let Output::Json(answer) = canvas_daemon::cli::diag_bundle(&api, &None, true, true).expect("the list")
    else {
        panic!("--json is json");
    };
    assert_eq!(answer, listed);
    canvas_daemon::cli::diag_bundle(&api, &None, true, false).expect("the list as text");
    assert_eq!(api.calls()[0].0, "GET");
    assert_eq!(api.calls()[0].1, routes::DIAG_BUNDLE);
}

/// #913: the CLI reads a document whole and writes it back, so a
/// file holding a field this build does not know must still save through `settings set`
/// and `displays set` — the write the CLI formed is sent to the real router.
#[tokio::test]
async fn settings_set_and_displays_set_work_on_a_file_holding_an_unknown_field() {
    use canvas_daemon::displays::{default_config, DisplaysFile, DISPLAYS_FILE, DISPLAYS_SCHEMA};
    use canvas_proto::config::{ConfigFile, CONFIG_FILE};
    use canvas_proto::device::DeviceId;
    use std::sync::Arc;

    let home = TempHome::new();
    let mut config = ConfigFile::default();
    config.settings.fps = 30;
    let text = toml::to_string_pretty(&config).unwrap().replacen(
        "[settings]\n",
        "[settings]\nfuture_setting = 913\n",
        1,
    );
    std::fs::write(home.path.join(CONFIG_FILE), &text).unwrap();
    let mut displays = serde_json::to_value(DisplaysFile {
        schema_version: DISPLAYS_SCHEMA,
        displays: vec![default_config(DeviceId("openrgb:board".into()))],
        extra: Default::default(),
    })
    .unwrap();
    displays["displays"][0]["future_config"] = serde_json::json!(1);
    std::fs::write(
        home.path.join(DISPLAYS_FILE),
        serde_json::to_vec_pretty(&displays).unwrap(),
    )
    .unwrap();

    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        canvas_daemon::storage::Store::load_from(&home.path),
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    let router = api::router(app);

    // `settings set fps=45`: the CLI sends the whole document it read, kept field included.
    let shown = json(call(&router, "GET", routes::SETTINGS, None).await).await;
    assert_eq!(shown["future_setting"], 913, "the GET answer carries the kept field: {shown}");
    let api = FakeApi::new().with(&format!("GET {}", routes::SETTINGS), shown);
    let args = canvas_daemon::cli::SettingsSetArgs {
        pairs: vec!["fps=45".to_string()],
        from: None,
    };
    canvas_daemon::cli::settings_set(&api, &args, false).expect("the settings set");
    let put = api
        .calls()
        .into_iter()
        .find(|(method, _, _)| method == "PUT")
        .expect("a write was sent");
    let response = call(&router, "PUT", &put.1, put.2.as_deref()).await;
    assert_eq!(response.status(), StatusCode::OK, "the daemon takes the CLI's settings write");
    let saved = std::fs::read_to_string(home.path.join(CONFIG_FILE)).unwrap();
    assert!(saved.contains("future_setting = 913"), "kept through the CLI: {saved}");
    assert!(saved.contains("fps = 45"), "the change landed: {saved}");

    // `displays set <id> --decimals 0`: the CLI reserializes the config it read.
    let listed = json(call(&router, "GET", routes::DISPLAYS, None).await).await;
    let api = FakeApi::new().with(&format!("GET {}", routes::DISPLAYS), listed);
    let args = canvas_daemon::cli::DisplaySetArgs {
        id: "openrgb:board".to_string(),
        source: None,
        unit: None,
        decimals: Some(0),
        blink_above: None,
    };
    canvas_daemon::cli::displays_set(&api, &args, false).expect("the displays set");
    let put = api
        .calls()
        .into_iter()
        .find(|(method, _, _)| method == "PUT")
        .expect("a write was sent");
    let response = call(&router, "PUT", &put.1, put.2.as_deref()).await;
    assert_eq!(response.status(), StatusCode::OK, "the daemon takes the CLI's display write");
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.path.join(DISPLAYS_FILE)).unwrap()).unwrap();
    assert_eq!(saved["displays"][0]["future_config"], 1, "kept through the CLI: {saved}");
    assert_eq!(saved["displays"][0]["decimals"], 0, "the change landed: {saved}");
}

/// An `Api` that fails every call the same way.
struct FailingApi(fn() -> CliError);

impl Api for FailingApi {
    fn call(&self, _: &str, _: &str, _: Option<&str>) -> Result<serde_json::Value, CliError> {
        Err((self.0)())
    }
}

/// What the command line finds by itself, on a PC nothing can be read from.
fn checked_here(problem: canvas_proto::api::ProblemKind) -> canvas_proto::api::DiagReport {
    canvas_diag::diagnose::run_checks(
        problem,
        None,
        Arc::new(canvas_diag::diagnose::NoPc),
        &canvas_diag::scrub::Scrubber::new(None, None, None),
        canvas_diag::diagnose::CHECK_LIMIT,
    )
}

#[test]
fn diag_check_uses_daemon_when_up() {
    struct Up;
    impl Api for Up {
        fn call(&self, method: &str, path: &str, _: Option<&str>) -> Result<serde_json::Value, CliError> {
            assert_eq!((method, path), ("GET", "/api/v1/diag/check?problem=device_missing"));
            Ok(serde_json::json!({ "problem": "device_missing", "checks": [{
                "id": "device_missing", "verdict": "found", "title": "Devices",
                "summary": "No devices are showing up right now.", "next": "Check the cables, then rescan.", "fixes": []
            }]}))
        }
    }
    let local = |_| -> canvas_proto::api::DiagReport { panic!("the daemon answered") };
    let Output::Text(text) = canvas_daemon::cli::diag_check(&Up, Some("device_missing"), false, local).expect("a report")
    else {
        panic!("text")
    };
    assert_eq!(
        text,
        "[Problem] Devices: No devices are showing up right now.\n  Next: Check the cables, then rescan.\n"
    );
}

#[test]
fn diag_check_falls_back_locally_when_daemon_is_down() {
    let ways: [fn() -> CliError; 5] = [
        || CliError::NotRunning("x".into()),
        || CliError::NotTrusted("x".into()),
        // Half up: the port is open and nothing comes back.
        || CliError::NoAnswer("x".into()),
        || CliError::Other("the connection was reset".into()),
        // Finding 10: an older program still running (404), a refused token, a failure.
        || CliError::Api { status: 404, message: "x".into(), body: None },
    ];
    for way in ways {
        let Output::Json(answer) =
            canvas_daemon::cli::diag_check(&FailingApi(way), None, true, checked_here).expect("a report")
        else {
            panic!("json")
        };
        assert_eq!(answer["problem"], "other");
        assert_eq!(answer["checks"].as_array().map(Vec::len), Some(6), "{answer}");
    }
}

#[test]
fn diag_check_rejects_unknown_problem() {
    let api = FailingApi(|| CliError::NotRunning("x".into()));
    let error = canvas_daemon::cli::diag_check(&api, Some("toaster"), false, checked_here).expect_err("refused");
    let text = error.to_string();
    assert!(text.contains("toaster") && text.contains("service_down"), "{text}");
}
