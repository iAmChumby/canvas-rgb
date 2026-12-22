//! `cause:blocking-io` guard for the service pipe (#628).
//!
//! A service that takes the connection and never answers must not hold the fan poller, the
//! heartbeat loop or a route for the rest of the run. Every exchange goes through one bounded
//! helper in `pipe_client`, and a timeout closes the connection so the loop reconnects.
//!
//! The tests use a private named pipe for the fake service (`PipeClient::connect_named`) and
//! tokio's paused clock, so a ten-second bound costs no wall time (`cause:timing-test`).

use crate::common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::pipe_client::{self, PipeClient, PipeError, PipeLink, EXCHANGE_LIMIT};
use canvas_daemon::state::App;
use canvas_proto::pipe::{decode_body, decode_len, encode, PipeRequest, PipeResponse};
use common::{FakeAdapter, FakeEngine};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A pipe name unique to this test process and this test, so parallel tests never share one.
fn unique_pipe(test: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    format!(r"\\.\pipe\canvas-rgb-test-{}-{test}-{n}", std::process::id())
}

/// Reads one framed request from the fake service's pipe.
async fn read_request(pipe: &mut NamedPipeServer) -> PipeRequest {
    let mut prefix = [0u8; 4];
    pipe.read_exact(&mut prefix).await.expect("a frame prefix");
    let len = decode_len(prefix).expect("a frame length") as usize;
    let mut body = vec![0u8; len];
    if len > 0 {
        pipe.read_exact(&mut body).await.expect("a frame body");
    }
    decode_body(&body).expect("a request body")
}

/// Writes one framed answer from the fake service.
async fn write_response(pipe: &mut NamedPipeServer, response: &PipeResponse) {
    let frame = encode(response).expect("an encoded answer");
    pipe.write_all(&frame).await.expect("the answer");
    pipe.flush().await.expect("the answer flushes");
}

fn hello_response() -> PipeResponse {
    PipeResponse::Hello {
        protocol: canvas_proto::pipe::PROTOCOL_VERSION,
        service_version: "fake".into(),
        start_mode: canvas_proto::api::SafeStartMode::Normal,
        last_exit: canvas_proto::api::LastExit::Unknown,
        safe_start: None,
    }
}

/// The fan poller's path (`pipe_client::fan_poll`): the fake service answers `Hello` and then
/// never answers `FanStatus`. The poller gets an error at the bound, and the connection is
/// closed, so the next pass reconnects. Red on the unbounded client (the outer 2x timeout would
/// be the only thing that ends the wait).
#[tokio::test(start_paused = true)]
async fn the_fan_poller_gives_up_when_the_service_greets_then_stalls() {
    let name = unique_pipe("fan-poller");
    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&name)
        .expect("the fake service pipe is created");
    let peer = tokio::spawn(async move {
        let mut server = server;
        server.connect().await.expect("the daemon connects");
        assert!(
            matches!(read_request(&mut server).await, PipeRequest::Hello { .. }),
            "the poller greets the service first"
        );
        write_response(&mut server, &hello_response()).await;
        assert_eq!(read_request(&mut server).await, PipeRequest::FanStatus);
        // The client must close the stalled connection: the fake service sees the end of the
        // pipe. A client that kept the handle open would leave this read pending for good.
        let mut byte = [0u8; 1];
        let seen = server.read(&mut byte).await;
        assert!(
            matches!(seen, Ok(0) | Err(_)),
            "the timed-out connection was left open: {seen:?}"
        );
    });

    let mut client = PipeClient::connect_named(&name).await.expect("the test pipe opens");
    let started = tokio::time::Instant::now();
    let answer = tokio::time::timeout(EXCHANGE_LIMIT * 2, pipe_client::fan_poll(&mut client))
        .await
        .expect("the fan poller is bounded: a stalled service must not hold it");
    let error = answer.expect_err("a stalled service is an error");
    assert!(
        matches!(error, PipeError::Timeout(limit) if limit == EXCHANGE_LIMIT),
        "the poller did not get the exchange timeout: {error}"
    );
    assert_eq!(
        tokio::time::Instant::now().duration_since(started),
        EXCHANGE_LIMIT,
        "the poller gave up at a different bound"
    );
    peer.await.expect("the fake service finishes");
}

/// A fake service that never answers (the fan poller's Hello is covered above). The route
/// must answer 503 at the bound rather than wait for the daemon's life.
struct StallingPipe {
    seen: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl PipeLink for StallingPipe {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        self.seen.lock().unwrap().push(format!("{request:?}"));
        std::future::pending().await
    }
}

fn app_with(pipe: Arc<StallingPipe>) -> Arc<App> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::default(),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.into(),
        "0.1.0-test".into(),
        tx,
    );
    app.pipe = pipe;
    Arc::new(app)
}

fn request_with_body(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("the request builds")
}

/// One route whose handler sends a pipe request (`POST /api/v1/diag/fail-sensor`). It answers
/// 503 at the bound while the service never answers.
#[tokio::test(start_paused = true)]
async fn a_route_answers_when_the_service_never_answers() {
    let pipe = Arc::new(StallingPipe { seen: Mutex::new(Vec::new()) });
    let app = app_with(Arc::clone(&pipe));
    let router = api::router(app);
    let started = tokio::time::Instant::now();
    let response = tokio::time::timeout(
        EXCHANGE_LIMIT * 2,
        router.oneshot(request_with_body(
            "/api/v1/diag/fail-sensor",
            r#"{"source":"cpu","failed":true}"#,
        )),
    )
    .await
    .expect("the route answered: a stalled service must not hold it")
    .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        tokio::time::Instant::now().duration_since(started),
        EXCHANGE_LIMIT,
        "the route gave up at a different bound"
    );
    assert_eq!(pipe.seen.lock().unwrap().len(), 1, "the route sent once");
}

/// The class check: the raw exchange in `pipe_client.rs` has exactly one caller,
/// `PipeClient::request`, which wraps it in the bound. Any daemon source that calls it directly
/// fails here with `file:line`.
#[test]
fn daemon_source_calls_the_unbounded_exchange_only_from_the_bounded_helper() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    source_files(&root, &mut files);
    assert!(!files.is_empty(), "the scan found no daemon source under {}", root.display());

    let mut findings = Vec::new();
    let mut declarations = 0;
    let mut calls_in_pipe_client = 0;
    for path in files {
        let rel = path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
        let text = fs::read_to_string(&path).expect("a source file is readable");
        for (line_no, line) in text.lines().enumerate() {
            if !line.contains("exchange_unbounded") {
                continue;
            }
            if rel != "pipe_client.rs" {
                findings.push(format!(
                    "crates/canvas-daemon/src/{rel}:{} calls the unbounded pipe exchange: {}",
                    line_no + 1,
                    line.trim()
                ));
            } else if line.contains("async fn exchange_unbounded") {
                declarations += 1;
                if line.contains("pub ") {
                    findings.push(format!(
                        "crates/canvas-daemon/src/{rel}:{} makes the unbounded exchange public: {}",
                        line_no + 1,
                        line.trim()
                    ));
                }
            } else {
                calls_in_pipe_client += 1;
            }
        }
    }
    if declarations != 1 {
        findings.push(format!("`exchange_unbounded` is declared {declarations} times; expected once"));
    }
    if calls_in_pipe_client != 1 {
        findings.push(format!(
            "`exchange_unbounded` is called {calls_in_pipe_client} times inside pipe_client.rs; expected once, from `PipeClient::request`"
        ));
    }
    let client = fs::read_to_string(root.join("pipe_client.rs")).expect("pipe_client.rs is readable");
    if !client.contains("timeout(limit, exchange_unbounded(self, request))") {
        findings.push(
            "`PipeClient::request` does not wrap `exchange_unbounded` in `timeout(limit, ...)`"
                .into(),
        );
    }
    assert!(findings.is_empty(), "the pipe timeout guard failed:\n{}", findings.join("\n"));
}

/// Every `.rs` file under `dir`, recursively.
fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            source_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
    out.sort();
}
