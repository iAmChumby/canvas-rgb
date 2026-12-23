//! #801: a failed save answers with a sentence and a next step. The OS error and the path are for
//! the log.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_daemon::storage::{write_gate_in, Store};
use crate::common::{FakeAdapter, FakeEngine};
use std::path::Path;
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

#[tokio::test]
async fn a_failed_save_answers_without_the_os_error() {
    let home = std::env::temp_dir().join(format!("canvas-rgb-save-errors-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home is created");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        Store::at(&home),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    let router = api::router(Arc::clone(&app));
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
    "service is not reachable",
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
            let pasted = ["{e}", "{error}", "{err}", "{message}"].iter().any(|raw| line.contains(raw))
                && !line.trim_start().starts_with("//")
                && !line.contains("tracing::");
            if pasted && !NOT_A_WRITE.iter().any(|ok| line.contains(ok)) {
                found.push(format!("{}:{}: {}", path.display(), number + 1, line.trim()));
            }
        }
    }
    assert!(found.is_empty(), "a raw error in an answer (#801):\n{}", found.join("\n"));
}
