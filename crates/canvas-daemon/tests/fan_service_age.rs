//! Issue #919: the fan status is unavailable while the service is down, a kept status says when
//! its readings were read, and the down clock counts from the last answer of this outage.

use crate::common;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::pipe_client::{self, PipeClient, PipeError, PipeLink};
use canvas_daemon::state::App;
use canvas_proto::api::routes;
use canvas_proto::fans::FansStatus;
use canvas_proto::pipe::{decode_body, decode_len, encode, PipeRequest, PipeResponse};
use common::{FakeAdapter, FakeEngine};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tower::ServiceExt;

/// The token the tests use.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A temporary directory that is removed when it is dropped.
struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-fan-age-{}-{name}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp directory is created");
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// A request with the token.
fn request(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("the request builds")
}

/// A request with a JSON body.
fn request_with_body(method: &str, path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("the request builds")
}

/// The body of a response, as JSON.
async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the body is bounded");
    serde_json::from_slice(&bytes).expect("the body is JSON")
}

/// A fake fan service: answers the header write and reports one fan status.
struct FanPipe {
    status: Mutex<FansStatus>,
}

#[async_trait::async_trait]
impl PipeLink for FanPipe {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        Ok(match request {
            PipeRequest::SetHeaderMode { .. } => PipeResponse::Ok,
            PipeRequest::FanStatus => PipeResponse::FanStatus {
                status: self.status.lock().unwrap().clone(),
            },
            other => {
                return Err(PipeError::Io(std::io::Error::other(format!(
                    "the test fake does not answer {other:?}"
                ))))
            }
        })
    }
}

/// A service that never answers, so `apply_hello`'s boot color sync cannot reach the real pipe.
struct NoService;

#[async_trait::async_trait]
impl PipeLink for NoService {
    async fn exchange(&self, _request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        Err(PipeError::Io(std::io::Error::from_raw_os_error(2)))
    }
}

/// The router and app with `pipe` behind them.
fn build(pipe: Arc<dyn PipeLink>) -> (axum::Router, Arc<App>, TempHome) {
    let home = TempHome::new("api");
    let store = canvas_daemon::storage::Store::at(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.into(),
        "0.1.0-test".into(),
        tx,
    );
    app.pipe = pipe;
    let app = Arc::new(app);
    (api::router(app.clone()), app, home)
}

/// A service status as the pipe delivers it, before the daemon has stamped a read time.
fn pipe_status() -> FansStatus {
    canvas_daemon::fakes::fake_fans_status()
}

/// After one write refreshes the status, the cached reading carries when it was read.
#[tokio::test]
async fn a_fan_status_read_carries_the_time_it_was_read() {
    let pipe = Arc::new(FanPipe { status: Mutex::new(pipe_status()) });
    let (router, _app, _home) = build(pipe);

    let response = router
        .clone()
        .oneshot(request_with_body(
            "PATCH",
            "/api/v1/fans/headers/cpu_fan",
            r#"{"mode":"bios"}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let response = router.oneshot(request("GET", routes::FANS)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let status = json(response).await;
    let read_at = status
        .get("read_at_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or_else(|| panic!("the fan status does not carry when it was read: {status}"));
    assert!(read_at > 0, "the read time is Unix milliseconds: {status}");
}

/// While the service is down `/fans` answers 503 instead of old readings as current; the daemon
/// keeps the cached status for its writes, and its age stays the time it was read.
#[tokio::test]
async fn the_fans_route_answers_503_while_the_service_is_down_and_keeps_the_read_time() {
    let pipe = Arc::new(FanPipe { status: Mutex::new(pipe_status()) });
    let (router, app, _home) = build(pipe);

    // One refresh fills the cache, as the daemon's fan poller does.
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PATCH",
            "/api/v1/fans/headers/cpu_fan",
            r#"{"mode":"bios"}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let response = router.clone().oneshot(request("GET", routes::FANS)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let before = json(response).await;
    let read_before = before.get("read_at_ms").and_then(|v| v.as_u64());
    let headers_before = before.get("headers").cloned();

    // The service has been gone for hours: the old readings must not answer as current.
    app.service_down_ms.store(11_520_000, Ordering::SeqCst);
    let response = router.clone().oneshot(request("GET", routes::FANS)).await.expect("the router answers");
    assert_eq!(
        response.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "GET /fans answered the cached readings while the service is down"
    );
    let error = json(response).await;
    assert_eq!(error.get("error").and_then(|v| v.as_str()), Some("service_unavailable"), "{error}");
    assert_eq!(error.get("message").and_then(|v| v.as_str()), Some("the fan service is not reachable"), "{error}");
    assert!(
        app.fans.read().await.is_some(),
        "the cached status is kept for the write paths that read it"
    );

    // The service answers again before the next poll: the kept readings keep their age.
    app.service_down_ms.store(0, Ordering::SeqCst);
    let response = router.oneshot(request("GET", routes::FANS)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let after = json(response).await;
    let read_at = after
        .get("read_at_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or_else(|| panic!("the kept fan status lost when it was read: {after}"));
    assert!(read_at > 0, "the read time is Unix milliseconds: {after}");
    assert_eq!(
        Some(read_at),
        read_before,
        "the kept fan readings lost their age: {after}"
    );
    assert_eq!(after.get("headers").cloned(), headers_before, "{after}");
}

/// A pipe name unique to this test process and this test, so parallel tests never share one.
fn unique_pipe(test: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    format!(r"\\.\pipe\canvas-rgb-fan-age-{}-{test}-{n}", std::process::id())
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

/// Serves one service connection: answers `Hello`, answers `heartbeats` heartbeats, then drops
/// the pipe as a stopped service does.
async fn serve_connection(
    mut server: NamedPipeServer,
    heartbeats: usize,
    done: tokio::sync::oneshot::Sender<()>,
) {
    server.connect().await.expect("the daemon connects");
    assert!(
        matches!(read_request(&mut server).await, PipeRequest::Hello { .. }),
        "the daemon greets the service first"
    );
    write_response(&mut server, &hello_response()).await;
    for _ in 0..heartbeats {
        assert_eq!(read_request(&mut server).await, PipeRequest::Heartbeat);
        write_response(&mut server, &PipeResponse::Ok).await;
    }
    drop(server);
    let _ = done.send(());
}

/// The app for the pipe-loop test, with no real pipe behind `apply_hello`.
fn loop_app() -> Arc<App> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::default(),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.into(),
        "0.1.0-test".into(),
        tx,
    );
    app.pipe = Arc::new(NoService);
    Arc::new(app)
}

/// Lets the pipe client consume the last buffered answer before the test moves the clock.
async fn settle_pipe() {
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
}

/// Waits until the loop stores a non-zero down time.
async fn down_time(app: &App) -> u64 {
    for _ in 0..1000 {
        let down = app.service_down_ms.load(Ordering::SeqCst);
        if down != 0 {
            return down;
        }
        tokio::task::yield_now().await;
    }
    panic!("the service went down but its down time stayed 0");
}

/// A long healthy connection must not make the next missed heartbeat report the whole connection
/// age. The clock counts from the last answer, and a new outage counts from its own.
#[tokio::test(start_paused = true)]
async fn the_down_clock_counts_from_the_last_answer_of_this_outage() {
    let name = unique_pipe("down-clock");
    let first = ServerOptions::new().create(&name).expect("the fake service pipe is created");
    let (first_done_tx, first_done_rx) = tokio::sync::oneshot::channel();
    let first_peer = tokio::spawn(serve_connection(first, 30, first_done_tx));

    let app = loop_app();
    let connect_name = name.clone();
    let loop_app = app.clone();
    let loop_task = tokio::spawn(async move {
        pipe_client::run_pipe_client(loop_app, move || {
            let connect_name = connect_name.clone();
            async move { PipeClient::connect_named(&connect_name).await }
        })
        .await;
    });

    // Thirty answered heartbeats: half a minute of healthy service on the paused clock.
    first_done_rx.await.expect("the fake service answered its heartbeats");
    first_peer.await.expect("the fake service task finishes");
    settle_pipe().await;
    assert_eq!(app.service_down_ms.load(Ordering::SeqCst), 0, "answered heartbeats keep the service up");

    // The service stopped after its last answer; the next heartbeat fails one interval later.
    tokio::time::advance(Duration::from_millis(canvas_proto::consts::HEARTBEAT_INTERVAL_MS)).await;
    let first_down = down_time(&app).await;
    assert_eq!(
        first_down,
        canvas_proto::consts::HEARTBEAT_INTERVAL_MS,
        "the down clock must count from the last answer, not from the connection's age"
    );

    // A restarted service answers a new Hello and twenty more heartbeats, then stops again.
    let second = ServerOptions::new().create(&name).expect("the restarted fake service pipe is created");
    let (second_done_tx, second_done_rx) = tokio::sync::oneshot::channel();
    let second_peer = tokio::spawn(serve_connection(second, 20, second_done_tx));
    tokio::time::advance(pipe_client::RECONNECT_INTERVAL).await;
    second_done_rx.await.expect("the restarted service answered its heartbeats");
    second_peer.await.expect("the restarted fake service task finishes");
    settle_pipe().await;
    assert_eq!(app.service_down_ms.load(Ordering::SeqCst), 0, "a new Hello clears the down clock");

    tokio::time::advance(Duration::from_millis(canvas_proto::consts::HEARTBEAT_INTERVAL_MS)).await;
    let second_down = down_time(&app).await;
    assert_eq!(
        second_down,
        canvas_proto::consts::HEARTBEAT_INTERVAL_MS,
        "the second outage must count from its own last answer"
    );

    loop_task.abort();
    let _ = loop_task.await;
}
