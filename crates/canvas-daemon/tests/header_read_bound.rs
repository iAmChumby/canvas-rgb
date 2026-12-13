//! The listener's bound on a request head (#636).
//!
//! These tests start the daemon's real `api::serve::serve` loop on `127.0.0.1:0` and drive it
//! with real sockets. The in-memory harness has no listener, so it cannot prove a listener's
//! timeout. The clock is tokio's paused clock wherever the bound has to pass: it moves only
//! when the bound is the only pending timer left, and every wait is on a socket event
//! (`cause:timing-test`). The outer `timeout` is a hang guard, always several times the bound,
//! never the verdict.

mod common;

use canvas_daemon::api;
use canvas_daemon::api::serve::{serve, HEADER_READ_TIMEOUT};
use canvas_daemon::state::App;
use canvas_proto::api::routes;
use common::{FakeAdapter, FakeEngine};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The token the tests' app has.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The `Host` the guard allows. Its turns come from `consts::API_ALLOWED_HOSTS`; the router
/// does not check the port it was actually bound to.
const HOST: &str = "127.0.0.1:9430";

/// A hang guard on the paused clock: six times the bound, so the bound always fires first and
/// this only fires when the bound never does.
const HANG_GUARD: Duration = Duration::from_secs(HEADER_READ_TIMEOUT.as_secs() * 6);

/// A hang guard on the real clock, for the tests that do not need the bound to pass: a loopback
/// answer takes milliseconds, and 10 s only fires when the loop is broken.
const REAL_GUARD: Duration = Duration::from_secs(10);

/// A temporary directory that is removed when it is dropped.
struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("canvas-rgb-head-bound-{}-{name}", std::process::id()));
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

/// The daemon's state and its serve loop, on a real loopback listener.
struct Running {
    addr: SocketAddr,
    engine: Arc<FakeEngine>,
    _home: TempHome,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start(name: &str) -> Running {
    let home = TempHome::new(name);
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("the test listener binds a free loopback port, never 9430");
    let addr = listener.local_addr().expect("the listener address");
    // The status route answers the engine's numbers from the daemon's copy; fill it once here so
    // the route never depends on the engine call's own 500 ms bound.
    let _ = app.status().await;
    let router = api::router(app.clone());
    let task = tokio::spawn(serve(listener, router));
    Running { addr, engine, _home: home, task }
}

async fn connect(running: &Running) -> TcpStream {
    TcpStream::connect(running.addr).await.expect("the test client connects to the loopback listener")
}

fn get(path: &str, extra: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\n{extra}\r\n")
}

/// One answer's status and body, read by `Content-Length`.
async fn read_answer(stream: &mut TcpStream) -> (u16, Vec<u8>) {
    let head = read_head(stream).await;
    let status = status_of(&head);
    let length: usize = head
        .lines()
        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).await.expect("the answer body is read");
    (status, body)
}

/// An answer's head, up to the blank line.
async fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte).await.expect("the answer head is read");
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&head).into_owned()
}

fn status_of(head: &str) -> u16 {
    head.lines()
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|c| c.parse().ok())
        .expect("a status line")
}

/// Reads until the server ends the connection. A reset counts as an end. Returns what the
/// server sent before it (the answer to a 408, or nothing).
async fn read_until_end(stream: &mut TcpStream) -> Vec<u8> {
    let mut got = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        match stream.read(&mut buf).await {
            Ok(0) | Err(_) => return got,
            Ok(n) => got.extend_from_slice(&buf[..n]),
        }
    }
}

// ---------------------------------------------------------------- the bound

/// A client that sends half a request head, or no byte at all, and then nothing, is cut at the
/// bound: its read returns an end, with no answer or with a 408. The two cases cover both
/// timers: an HTTP/1 header (hyper's) and the protocol probe before it (the listener's).
#[tokio::test(start_paused = true)]
async fn a_head_that_never_finishes_and_a_connection_that_sends_nothing_are_cut_at_the_bound() {
    let running = start("cut").await;

    let mut half = connect(&running).await;
    half.write_all(b"GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1:9430\r\n")
        .await
        .expect("half a head is written");
    let sent = tokio::time::timeout(HANG_GUARD, read_until_end(&mut half))
        .await
        .expect("the daemon cuts a half-sent head at its bound, not later");
    assert!(
        sent.is_empty() || sent.starts_with(b"HTTP/1.1 408"),
        "a cut connection answers nothing or 408: {:?}",
        String::from_utf8_lossy(&sent)
    );

    let mut silent = connect(&running).await;
    let sent = tokio::time::timeout(HANG_GUARD, read_until_end(&mut silent))
        .await
        .expect("the daemon cuts a connection that never starts a head at its bound, not later");
    assert!(
        sent.is_empty(),
        "a head that never started gets no answer, just an end: {:?}",
        String::from_utf8_lossy(&sent)
    );
}

/// One keep-alive connection serves two requests inside the bound, and is closed at the bound
/// once it goes idle: hyper's header timer is already waiting for the next head once a response
/// is written (hyper-1.12.0/src/proto/h1/conn.rs:1155-1161). The editor's next request opens a
/// new connection; this is the behaviour change #636 lists.
#[tokio::test(start_paused = true)]
async fn one_keep_alive_connection_serves_two_requests_and_is_closed_when_it_goes_idle() {
    let running = start("keep-alive").await;
    let mut client = connect(&running).await;
    client.write_all(get(routes::STATUS, "").as_bytes()).await.expect("the first request is written");
    let (first, _) = read_answer(&mut client).await;
    assert_eq!(first, 200);
    client
        .write_all(get(routes::ABOUT, &format!("Authorization: Bearer {TOKEN}\r\n")).as_bytes())
        .await
        .expect("the second request is written on the same connection");
    let (second, _) = read_answer(&mut client).await;
    assert_eq!(second, 200, "the second request answers on the same connection");
    let sent = tokio::time::timeout(HANG_GUARD, read_until_end(&mut client))
        .await
        .expect("an idle keep-alive connection is closed at the header bound");
    assert!(sent.is_empty(), "an idle close sends nothing: {:?}", String::from_utf8_lossy(&sent));
}

// ---------------------------------------------------------------- the loop still serves

/// The loop still serves: the status route answers with no token, a token route answers with
/// the token, and the guard's refusals are the same (401 without a token, 403 for a foreign
/// `Host`, with the rebinding guard's code).
#[tokio::test]
async fn the_loop_serves_and_the_auth_guard_still_runs_on_it() {
    let running = start("serve").await;

    let mut client = connect(&running).await;
    client
        .write_all(get(routes::STATUS, "Connection: close\r\n").as_bytes())
        .await
        .expect("the request is written");
    let (status, body) = tokio::time::timeout(REAL_GUARD, read_answer(&mut client))
        .await
        .expect("the status route answers through the new loop");
    assert_eq!(status, 200);
    let json: serde_json::Value = serde_json::from_slice(&body).expect("status answers its JSON");
    assert!(json.get("version").is_some(), "the status answer names the version: {json}");

    let mut allowed = connect(&running).await;
    allowed
        .write_all(get(routes::ABOUT, &format!("Authorization: Bearer {TOKEN}\r\nConnection: close\r\n")).as_bytes())
        .await
        .expect("the allowed request is written");
    let (status, _) = tokio::time::timeout(REAL_GUARD, read_answer(&mut allowed))
        .await
        .expect("the allowed request answers");
    assert_eq!(status, 200, "an allowed host and a valid token answer");

    let mut tokenless = connect(&running).await;
    tokenless
        .write_all(get(routes::ABOUT, "Connection: close\r\n").as_bytes())
        .await
        .expect("the tokenless request is written");
    let (status, _) = tokio::time::timeout(REAL_GUARD, read_answer(&mut tokenless))
        .await
        .expect("the tokenless request answers");
    assert_eq!(status, 401, "no token is refused");

    let mut rebinding = connect(&running).await;
    let request = format!("GET {} HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer {TOKEN}\r\n\r\n", routes::ABOUT);
    rebinding.write_all(request.as_bytes()).await.expect("the foreign-host request is written");
    let (status, body) = tokio::time::timeout(REAL_GUARD, read_answer(&mut rebinding))
        .await
        .expect("the foreign-host request answers");
    assert_eq!(status, 403, "a foreign Host is refused");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).expect("the refusal is JSON")["error"],
        canvas_proto::api::error_codes::BAD_HOST
    );
}

/// A WebSocket upgrade on the preview route still completes, and the socket carries a frame:
/// a 101 alone would not prove the connection is served with upgrades enabled.
#[tokio::test]
async fn a_websocket_upgrade_on_a_preview_route_still_completes() {
    let running = start("preview").await;
    let mut client = connect(&running).await;
    let handshake = format!(
        "GET {}?token={TOKEN} HTTP/1.1\r\nHost: {HOST}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        routes::PREVIEW
    );
    client.write_all(handshake.as_bytes()).await.expect("the handshake is written");
    let head = tokio::time::timeout(REAL_GUARD, read_head(&mut client))
        .await
        .expect("the upgrade's answer arrives");
    assert_eq!(status_of(&head), 101, "the preview socket upgrades: {head}");

    // The upgrade is live only if a frame the route hands the engine reaches this socket.
    let sink = preview_sink(&running).await;
    sink.submit(2, 1, vec![1, 2, 3, 4, 5, 6]);
    let (opcode, payload) = tokio::time::timeout(REAL_GUARD, read_frame(&mut client))
        .await
        .expect("a frame crosses the upgraded socket");
    assert_eq!(opcode, 2, "a preview frame is binary");
    assert_eq!(payload, [2, 0, 1, 0, 1, 2, 3, 4, 5, 6], "the frame is width, height, then RGB");
}

/// The engine's preview sink, once the route's session has registered it. Waits by yielding:
/// no clock, no sleep.
async fn preview_sink(running: &Running) -> Arc<dyn canvas_proto::traits::PreviewSink> {
    for _ in 0..10_000 {
        if let Some(sink) = running.engine.preview.lock().unwrap_or_else(|e| e.into_inner()).clone() {
            return sink;
        }
        tokio::task::yield_now().await;
    }
    panic!("the preview session registered its sink");
}

/// One server frame: its opcode and payload. The test's picture is two pixels, so the short
/// length form is the one it reads; a longer frame fails here rather than reading wrong bytes.
async fn read_frame(stream: &mut TcpStream) -> (u8, Vec<u8>) {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await.expect("a frame header is read");
    let opcode = header[0] & 0x0f;
    assert_eq!(header[1] & 0x80, 0, "a server frame is unmasked");
    let len = u64::from(header[1] & 0x7f);
    assert!(len < 126, "the test's frame uses the short length form: {len}");
    let mut payload = vec![0u8; len as usize];
    stream.read_exact(&mut payload).await.expect("the payload is read");
    (opcode, payload)
}
