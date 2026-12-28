//! #801: a failed save answers with a sentence and a next step. The OS error and the path are for
//! the log.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_daemon::pipe_client::{PipeError, PipeLink};
use canvas_daemon::storage::{write_gate_in, Store};
use canvas_proto::pipe::{PipeRequest, PipeResponse};
use crate::common::{FakeAdapter, FakeEngine};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// What the write gate's injected failure says: it stands for the OS error.
const OS_ERROR: &str = "injected write failure";

async fn send(router: &axum::Router, method: &str, path: &str, body: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("Host", "127.0.0.1:9430")
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("the request builds");
    let response = router.clone().oneshot(request).await.expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.expect("the body reads");
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    (status, body["message"].as_str().unwrap_or_default().to_string())
}

/// The router on fakes over a new home, after `change` has had the app.
fn build(tag: &str, change: impl FnOnce(&mut App)) -> (PathBuf, axum::Router) {
    let home = std::env::temp_dir().join(format!("canvas-rgb-save-errors-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home is created");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        Store::at(&home),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.fakes = true;
    change(&mut app);
    (home, api::router(Arc::new(app)))
}

#[tokio::test]
async fn a_failed_save_answers_without_the_os_error() {
    let (home, router) = build("save", |_| {});
    let preset = r#"{"name":"Gale","props":{}}"#;
    let routes: [(&str, &str, &str); 6] = [
        ("PATCH", "/api/v1/output", r#"{"brightness":40}"#),
        ("POST", "/api/v1/first-run/dismiss-zone-panel", ""),
        ("POST", "/api/v1/onboarding/complete", ""),
        ("PUT", "/api/v1/audio/source", r#"{"kind":"follow_default"}"#),
        ("PUT", "/api/v1/effects/aurora/favorite", r#"{"favorite":true}"#),
        ("POST", "/api/v1/effects/aurora/presets", preset),
    ];
    for (method, path, body) in routes {
        write_gate_in(&home).fail_next();
        let (status, message) = send(&router, method, path, body).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{method} {path}: {message}");
        assert!(
            message.starts_with("Couldn't ") && message.contains("try again"),
            "{method} {path} answers with a sentence and a next step: {message}"
        );
        assert!(!message.contains(OS_ERROR), "{method} {path} pasted the raw error: {message}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// A fan service that is down: every exchange fails the way a missing pipe does.
struct DownPipe;

#[async_trait::async_trait]
impl PipeLink for DownPipe {
    async fn exchange(&self, _request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        Err(PipeError::Io(std::io::Error::from_raw_os_error(2)))
    }
}

#[tokio::test]
async fn a_fan_save_with_the_service_down_answers_without_the_os_error() {
    let (home, router) = build("fans", |app| app.pipe = Arc::new(DownPipe));
    let saves: [(&str, &str, &str); 5] = [
        ("PATCH", "/api/v1/fans/headers/cpu_fan", r#"{"mode":"bios"}"#),
        ("PATCH", "/api/v1/fans/profile", r#"{"name":"Quiet"}"#),
        ("PUT", "/api/v1/fans/profiles/Quiet", r#"{"name":"Quiet","headers":{}}"#),
        ("DELETE", "/api/v1/fans/profiles/Quiet", ""),
        ("PUT", "/api/v1/fans/hot", r#"{"cpu_c":null,"gpu_c":null,"board_c":null}"#),
    ];
    for (method, path, body) in saves {
        let (status, message) = send(&router, method, path, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {path}: {message}");
        assert!(!message.contains("os error"), "{method} {path} pasted the raw error: {message}");
        // A write that first asks the service for its config stops there, with that sentence.
        if !message.starts_with("the service's fan config could not be read") {
            assert_eq!(
                message, "The fan service is not reachable. Check that it is running, then try again.",
                "{method} {path}"
            );
        }
    }
    // The writes that ask the service and nothing else.
    let installer = serde_json::json!({ "installer": home.join("setup.exe"), "signature": "c2ln" }).to_string();
    let fan = "The fan service is not reachable. Check that it is running, then try again.";
    let update = "Couldn't install the update: the canvas-rgb service is not reachable. Check that it \
                  is running, then install the update again.";
    for (method, path, body, expected) in [
        ("PUT", "/api/v1/fans/headers/cpu_fan/availability", r#"{"available":false}"#, fan),
        ("POST", "/api/v1/diag/fail-sensor", r#"{"source":"cpu","failed":true}"#, fan),
        ("POST", "/api/v1/update/install", installer.as_str(), update),
    ] {
        let (status, message) = send(&router, method, path, body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {path}: {message}");
        assert_eq!(message, expected, "{method} {path}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn a_save_over_a_file_unreadable_at_start_asks_for_a_restart() {
    let (home, router) = build("blocked", |app| {
        app.store.try_write().expect("the store is free").blocked.insert("effects.json");
    });
    let (status, message) =
        send(&router, "PUT", "/api/v1/effects/aurora/favorite", r#"{"favorite":true}"#).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{message}");
    assert!(message.contains("Restart canvas-rgb"), "{message}");
    assert!(!message.contains("Close any program"), "trying again cannot help: {message}");
    let _ = std::fs::remove_dir_all(&home);
}

/// An import whose second file cannot be moved into place, and whose first cannot be put back:
/// the person is told the import is half done, and which settings changed.
#[tokio::test]
async fn a_half_written_import_says_which_settings_changed() {
    // The count of the write that puts `config.toml` back depends on how many files the import
    // and its snapshot write, so each count is tried on a fresh home.
    let mut answers = Vec::new();
    for write in 1..60 {
        let engine = Arc::new(FakeEngine::default());
        let lights = engine.clone();
        let (home, router) = build(&format!("import-{write}"), |app| app.engine = lights);
        canvas_daemon::storage::write_toml(&home.join("config.toml"), &canvas_proto::config::ConfigFile::default())
            .expect("config.toml");
        let request = Request::builder()
            .uri("/api/v1/config/export")
            .header("Host", "127.0.0.1:9430")
            .header("Authorization", format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .expect("the request builds");
        let export = router.clone().oneshot(request).await.expect("the export answers");
        let bundle = axum::body::to_bytes(export.into_body(), 1 << 20).await.expect("the bundle");
        let gate = write_gate_in(&home);
        gate.fail_rename_of(home.join("zones.json"));
        gate.fail_write_at(write);
        let mut bundle: serde_json::Value = serde_json::from_slice(&bundle).expect("the bundle is json");
        bundle["settings"]["brightness"] = serde_json::json!(40);
        let bundle = bundle.to_string();
        let (_, message) = send(&router, "POST", "/api/v1/config/import", &bundle).await;
        // #473: what the daemon holds is what the file holds, so a later save cannot write the
        // old settings back over the imported ones.
        let held = answer(&router, "GET", "/api/v1/settings", "").await.1;
        let file = canvas_daemon::storage::Store::load_from(&home).config.settings;
        let _ = std::fs::remove_dir_all(&home);
        assert!(!message.contains("os error") && !message.contains("injected"), "{message}");
        if message.starts_with("The import is only half done.") {
            assert!(message.contains("general settings"), "{message}");
            assert_eq!(held, serde_json::to_value(file).expect("the settings serialise"), "memory is behind the file");
            assert_eq!(engine.brightness.load(std::sync::atomic::Ordering::SeqCst), 40, "the lights are behind the file");
            return;
        }
        answers.push(format!("{write}: {message}"));
    }
    panic!("no write count left the import half done: {:#?}", answers);
}

/// The raw errors an answer may still carry: none of them is a failed write. A new save path
/// takes `api::unwritten(..)` and `ApiFailure::logged(e)` instead of joining this list.
const NOT_A_WRITE: &[&str] = &[
    "did not finish",
    "task ended",
    "task stopped",
    "the body is not",
    "the request body does not parse",
    "the audio source does not parse",
    "the audio test body does not parse",
    "the white balance does not parse",
    "the display config does not parse",
    "the fan header mode does not parse",
    "the fan profile does not parse",
    "the fan hot limits do not parse",
    "the fan test action does not parse",
    "the peripheral access does not parse",
    "the scenes write does not parse",
    "the settings do not parse",
    "the effect does not parse",
    "the effect does not load",
    "the thumbnail render stopped",
    "could not activate the effect",
    "could not resize the zone",
    "could not re-discover the devices",
    "could not raise the header",
    "could not set the header",
    "could not put the header back",
    // A refused import's own words: fan limits, settings and the like, never a write.
    "_ => ApiFailure::internal(e.to_string())",
    "the light was not removed: {e}",
    "{}: {error}",
    // The service's own reason for refusing the greeting, written for a person (#926).
    "nothing was sent ({message})",
];

#[test]
fn no_new_answer_pastes_a_raw_error() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/api");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&folder).expect("src/api is read") {
        let path = entry.expect("an entry").path();
        let source = std::fs::read_to_string(&path).expect("the source is read");
        let code = source.split("#[cfg(test)]").next().unwrap_or_default();
        for (number, line) in code.lines().enumerate() {
            let answers_500 = line.contains("internal(") || line.contains("service_unavailable(");
            let pasted = (["{e}", "{error}", "{err}", "{message}", "{e:?}", "{error:?}", "{err:?}"]
                .iter()
                .any(|raw| line.contains(raw))
                || (line.contains("{}") && ["\", e)", "\", error)", "\", err)"].iter().any(|arg| line.contains(arg)))
                || (answers_500 && ["(e.to_string()", "(error.to_string()"].iter().any(|raw| line.contains(raw))))
                && !line.trim_start().starts_with("//")
                && !line.contains("tracing::");
            if pasted && !NOT_A_WRITE.iter().any(|ok| line.contains(ok)) {
                found.push(format!("{}:{}: {}", path.display(), number + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "a raw error in an answer (#801):\n{}", found.join("\n"));
}

/// One request's status and whole error body.
async fn answer(router: &axum::Router, method: &str, path: &str, body: &str) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("Host", "127.0.0.1:9430")
        .header("Authorization", format!("Bearer {TOKEN}"))
        .header("Content-Type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("the request builds");
    let response = router.clone().oneshot(request).await.expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.expect("the body reads");
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

/// #794: a failed display save keeps its sentence, and the raw error that names the cause comes
/// with it in `details`.
#[tokio::test]
async fn a_failed_display_save_carries_the_raw_error_in_details() {
    let (home, router) = build("display-details", |_| {});
    write_gate_in(&home).fail_next();
    let config = r#"{"device":"display:x","source":{"kind":"api"},"unit":"celsius","decimals":0,"blink_above":null}"#;
    let (status, body) = answer(&router, "PUT", "/api/v1/displays/display:x", config).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.starts_with("Couldn't save this display's settings."), "{body}");
    assert!(!message.contains(OS_ERROR), "{body}");
    assert!(body["details"].as_str().unwrap_or_default().contains(OS_ERROR), "{body}");
    // An answer with no raw error behind it has no field at all.
    let (_, body) = answer(&router, "DELETE", "/api/v1/displays/display:none", "").await;
    assert!(body.get("details").is_none(), "{body}");
    let _ = std::fs::remove_dir_all(&home);
}

/// #794: the effect read's raw error holds a path. The person can paste it into a public issue, so
/// the user name is out of it, by the daemon's one scrubber.
#[tokio::test]
async fn a_failed_effect_read_carries_details_without_the_user_name() {
    use std::os::windows::fs::OpenOptionsExt;
    let (home, router) = build("effect-details", |app| {
        let profile = std::env::temp_dir().join(format!("canvas-rgb-save-errors-effect-details-{}", std::process::id()));
        app.effects_dir = profile.join("effects");
        app.scrubber = std::sync::Mutex::new(canvas_daemon::scrub::Scrubber::new(
            Some(profile.to_string_lossy().into_owned()),
            Some("Alice".to_string()),
            None,
        ));
    });
    let file = home.join("effects").join("Locked.html");
    std::fs::create_dir_all(home.join("effects")).expect("the effects folder");
    std::fs::write(&file, "<html></html>").expect("the effect file");
    let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).expect("the lock");
    let (status, body) = answer(&router, "GET", "/api/v1/effects/html:Locked/source", "").await;
    drop(lock);
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    let details = body["details"].as_str().unwrap_or_default();
    assert!(details.contains("<profile>") && details.contains("Locked.html"), "{body}");
    assert!(details.contains("os error 32"), "the cause is named: {body}");
    assert!(!details.contains(&home.to_string_lossy().into_owned()), "{body}");
    assert!(!body["message"].as_str().unwrap_or_default().contains("os error"), "{body}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A pipe that opened and then broke.
struct BrokenPipe;

#[async_trait::async_trait]
impl PipeLink for BrokenPipe {
    async fn exchange(&self, _request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        Err(PipeError::Io(std::io::Error::from_raw_os_error(109)))
    }
}

#[tokio::test]
async fn an_update_whose_exchange_broke_answers_in_plain_words() {
    let (home, router) = build("update-broke", |app| app.pipe = Arc::new(BrokenPipe));
    let installer = serde_json::json!({ "installer": home.join("setup.exe"), "signature": "c2ln" }).to_string();
    let (status, body) = answer(&router, "POST", "/api/v1/update/install", &installer).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.starts_with("Couldn't tell whether the update started"), "{body}");
    assert!(!message.contains("os error"), "{body}");
    assert!(body["details"].as_str().unwrap_or_default().contains("os error 109"), "{body}");
    let _ = std::fs::remove_dir_all(&home);
}
