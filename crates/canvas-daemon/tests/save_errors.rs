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
        ("PUT", "/api/v1/fans/hot", r#"{"cpu":null,"gpu":null,"board":null}"#),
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
        let (home, router) = build(&format!("import-{write}"), |_| {});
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
        let bundle = String::from_utf8(bundle.to_vec()).expect("the bundle is text");
        let (_, message) = send(&router, "POST", "/api/v1/config/import", &bundle).await;
        let _ = std::fs::remove_dir_all(&home);
        assert!(!message.contains("os error") && !message.contains("injected"), "{message}");
        if message.starts_with("The import is only half done.") {
            assert!(message.contains("general settings"), "{message}");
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
    "the service exchange broke",
    "the light was not removed: {e}",
    "{}: {error}",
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
