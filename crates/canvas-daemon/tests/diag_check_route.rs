//! `GET /api/v1/diag/check` (#1126) through the real router, on fakes: the daemon adds what only
//! it knows, and the PC's reads are all unreadable, so nothing real is touched.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_proto::api::{CheckId, CheckVerdict, DiagReport, LinkState, ProblemKind};
use common::{FakeAdapter, FakeEngine};
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

async fn get(path: &str) -> (StatusCode, Vec<u8>) {
    get_with(path, 0).await
}

async fn get_with(path: &str, service_down_ms: u64) -> (StatusCode, Vec<u8>) {
    let home = std::env::temp_dir().join(format!(
        "canvas-rgb-diag-check-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the test home is created");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::at(&home),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.diag_machine = Arc::new(canvas_diag::diagnose::NoPc);
    let app = Arc::new(app);
    app.set_openrgb_link(LinkState::Connected).await;
    app.service_down_ms.store(service_down_ms, std::sync::atomic::Ordering::SeqCst);
    let request = Request::builder()
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("the request builds");
    let response = api::router(app).oneshot(request).await.expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("bounded");
    let _ = std::fs::remove_dir_all(&home);
    (status, bytes.to_vec())
}

#[tokio::test]
async fn get_diag_check_returns_report_with_daemon_facts() {
    let (status, body) = get("/api/v1/diag/check?problem=lights_not_working").await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let report: DiagReport = serde_json::from_slice(&body).expect("a report");
    assert_eq!(report.problem, ProblemKind::LightsNotWorking);
    let check = |id| report.checks.iter().find(|c| c.id == id).expect("the check ran");
    // Only the daemon knows these two.
    assert_eq!(check(CheckId::Openrgb).summary, "canvas-rgb is connected to OpenRGB.");
    assert_eq!(check(CheckId::DeviceMissing).summary, "No devices are showing up right now.");
    // No fan status from the service yet, and an unreadable PC: never "looks fine".
    assert_eq!(check(CheckId::SavedFiles).verdict, CheckVerdict::Unknown);
    assert_eq!(check(CheckId::Service).verdict, CheckVerdict::Unknown);
}

/// #1192: the route passes on that the background service stopped answering.
#[tokio::test]
async fn get_diag_check_says_when_the_service_does_not_answer() {
    let (status, body) = get_with("/api/v1/diag/check?problem=service_down", 3000).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let report: DiagReport = serde_json::from_slice(&body).expect("a report");
    let service = report.checks.iter().find(|c| c.id == CheckId::Service).expect("the check ran");
    assert_eq!(service.verdict, CheckVerdict::Found, "{service:?}");
    assert!(service.summary.contains("not answering"), "{service:?}");
}

#[tokio::test]
async fn get_diag_check_without_a_problem_runs_every_check() {
    let (status, body) = get("/api/v1/diag/check").await;
    assert_eq!(status, StatusCode::OK);
    let report: DiagReport = serde_json::from_slice(&body).expect("a report");
    assert_eq!(report.checks.len(), 6);
}

#[tokio::test]
async fn get_diag_check_unknown_problem_returns_422() {
    let (status, body) = get("/api/v1/diag/check?problem=toaster").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{}", String::from_utf8_lossy(&body));
}

/// Finding 7: a retry after a failed attempt is "down", not "still connecting".
#[tokio::test]
async fn a_retry_after_a_failed_try_reads_as_down() {
    let home = std::env::temp_dir().join(format!("canvas-rgb-diag-retry-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("the test home is created");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::at(&home),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.diag_machine = Arc::new(canvas_diag::diagnose::NoPc);
    let app = Arc::new(app);
    app.set_openrgb_link(LinkState::Down).await;
    app.set_openrgb_link(LinkState::Connecting).await;
    let request = Request::builder()
        .uri("/api/v1/diag/check?problem=device_missing")
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("the request builds");
    let response = api::router(app).oneshot(request).await.expect("the router answers");
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("bounded");
    let _ = std::fs::remove_dir_all(&home);
    let report: DiagReport = serde_json::from_slice(&bytes).expect("a report");
    let openrgb = report.checks.iter().find(|c| c.id == CheckId::Openrgb).expect("the check ran");
    assert_eq!(openrgb.verdict, CheckVerdict::Found, "{openrgb:?}");
}
