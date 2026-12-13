//! #649: both diagnostics bundle routes do their file work on the blocking pool, never on the
//! runtime thread.
//!
//! #631 moved the read-and-zip onto `spawn_blocking` and its test drives the helper
//! (`tests/diag_bundle_blocking.rs`). This file drives the real router instead: `POST` and `GET
//! /api/v1/diag/bundle` with the token, the fakes and a temp home, on a one-thread runtime. The
//! test gate in `api::diag` reports the thread that runs the file work and holds the work there,
//! so another task on the same runtime must still run while it is parked, and the route must
//! answer once it is released.
//!
//! The verdict rests on events and thread identity, never on time: the gate notifies the test
//! when the work arrives and the test releases it through the gate. A handler that does the work
//! inline either skips the gate (the route answers before it is reached) or reaches it on the
//! runtime thread, and either way the test fails. This file sets `CANVAS_RGB_HOME` for the whole
//! process, so it holds this one test.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::api::diag::bundle_gate;
use canvas_daemon::fakes::FakePipeLink;
use canvas_daemon::state::App;
use canvas_proto::api::DiagBundle;
use common::{FakeAdapter, FakeEngine};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A temporary test home, removed when the test ends. It is also the bundle's user directory:
/// `CANVAS_RGB_HOME` moves `canvas_diag::paths` there for this whole test binary.
struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-diag-route-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp home is created");
        std::env::set_var("CANVAS_RGB_HOME", &path);
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Releases the global gate even if an assertion panics, so no parked blocking thread outlives
/// the test.
struct GateRelease;

impl Drop for GateRelease {
    fn drop(&mut self) {
        bundle_gate().release();
    }
}

fn build(home: &TempHome) -> axum::Router {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::at(&home.path),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.fakes = true;
    app.pipe = Arc::new(FakePipeLink::default());
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    api::router(Arc::new(app))
}

fn request(method: &str, uri: &str, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(body)
        .expect("the request builds")
}

async fn read_bundle(response: axum::response::Response) -> DiagBundle {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the answer body reads");
    serde_json::from_slice(&bytes).expect("the answer is a diagnostics bundle")
}

/// Sends one bundle request through the router and proves the route's file work runs on the
/// blocking pool, not the runtime thread.
///
/// The gate is held before the request starts. The request runs in a task of its own so the test
/// stays free to await the gate: without that, a handler that ran the work inline would freeze
/// the only runtime thread. Work that reaches the gate on the runtime thread is reported and let
/// through, so the same inline handler fails the thread assert instead of hanging.
async fn send_with_the_bundle_held(
    router: axum::Router,
    method: &'static str,
    uri: &'static str,
    body: Body,
    what: &str,
) -> axum::response::Response {
    let runtime_thread = std::thread::current().id();
    let gate = bundle_gate();
    gate.hold(runtime_thread);
    let _release = GateRelease;

    let mut answer = tokio::spawn(async move {
        router
            .oneshot(request(method, uri, body))
            .await
            .expect("the route answers")
    });

    // Whichever comes first: the file work reaching the gate, or the route answering without
    // it. The second arm is the fail-fast guard for a handler that skipped the gate entirely;
    // awaiting the gate alone would hang on it.
    tokio::select! {
        biased;
        () = gate.entered() => {}
        response = &mut answer => {
            let status = response.expect("the request task finished").status();
            panic!("the {what} answered {status} without its file work reaching the bundle gate");
        }
    }

    let ran_on = gate.work_thread().expect("the bundle gate saw the file work");
    assert_ne!(ran_on, runtime_thread, "the {what} ran on the runtime thread");

    // The work is parked on the blocking pool. Another task on the same one-thread runtime
    // still runs.
    let (progress_tx, progress_rx) = tokio::sync::oneshot::channel::<u32>();
    tokio::spawn(async move {
        let _ = progress_tx.send(7);
    });
    assert_eq!(progress_rx.await.expect("the other task ran"), 7);

    gate.release();
    answer.await.expect("the request task finished")
}

/// `POST` writes the zip and `GET` lists it, and neither does its disk work on the runtime
/// thread. The POST ignores an unexpected body, answers with a path inside the temp home's
/// diagnostics folder, and the file is there; the GET answers the list without writing a zip.
#[tokio::test(flavor = "current_thread")]
async fn both_bundle_routes_do_their_file_work_off_the_runtime_thread() {
    let home = TempHome::new();
    std::fs::write(home.path.join("config.toml"), b"brightness = 80\n")
        .expect("the temp home has a config file");
    let router = build(&home);

    // A JSON body the handler does not declare: it must be ignored, not refused.
    let response = send_with_the_bundle_held(
        router.clone(),
        "POST",
        "/api/v1/diag/bundle",
        Body::from(r#"{"destination":"elsewhere"}"#),
        "bundle write",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK, "the POST answers");
    let answer = read_bundle(response).await;
    let path = PathBuf::from(answer.path.expect("the POST names the bundle path"));
    assert!(path.is_file(), "the bundle file exists at {}", path.display());
    let diagnostics = home.path.join("diagnostics");
    assert!(
        path.starts_with(&diagnostics),
        "the bundle went to the temp home's diagnostics folder: {}",
        path.display()
    );
    assert!(
        answer.files.iter().any(|f| f.name == "config/config.toml"),
        "the answer lists the config file: {:?}",
        answer.files
    );
    let files_before = std::fs::read_dir(&diagnostics)
        .expect("the diagnostics folder is there")
        .count();

    // The listing reads the same files; it must not write a zip.
    let response = send_with_the_bundle_held(
        router,
        "GET",
        "/api/v1/diag/bundle",
        Body::empty(),
        "bundle listing",
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK, "the GET answers");
    let answer = read_bundle(response).await;
    assert!(answer.path.is_none(), "the GET must not name a written zip");
    assert!(
        answer.files.iter().any(|f| f.name == "config/config.toml"),
        "the listing names the config file: {:?}",
        answer.files
    );
    let files_after = std::fs::read_dir(&diagnostics)
        .expect("the diagnostics folder is still there")
        .count();
    assert_eq!(files_after, files_before, "the GET listing wrote a zip");
}
