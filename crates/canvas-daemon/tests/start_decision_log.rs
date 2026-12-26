//! #1057: a reporter's daemon log showed four starts, three of them beginning with "output
//! resumed", and nothing that said why: not that they were safe starts, not how the run before
//! had ended, not whether the service had answered the daemon's heartbeats. The daemon now logs
//! the service's first answer and every heartbeat that goes unanswered, so the daemon's log alone
//! tells a crash from heartbeats that stopped.

use crate::common;
use std::sync::Arc;
use std::time::Duration;

use canvas_daemon::pipe_client::{self, PipeClient, PipeError, PipeLink};
use canvas_daemon::state::App;
use canvas_proto::api::{LastExit, SafeStartMode};
use canvas_proto::pipe::{decode_body, decode_len, encode, PipeRequest, PipeResponse, PROTOCOL_VERSION};
use common::{FakeAdapter, FakeEngine};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A service that answers `Hello` with a chosen decision.
struct StubPipe {
    mode: SafeStartMode,
    last: LastExit,
}

#[async_trait::async_trait]
impl PipeLink for StubPipe {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        if matches!(request, PipeRequest::Hello { .. }) {
            return Ok(PipeResponse::Hello {
                protocol: PROTOCOL_VERSION,
                service_version: "test".into(),
                start_mode: self.mode,
                last_exit: self.last,
                safe_start: None,
            });
        }
        Ok(PipeResponse::Ok)
    }
}

fn build(home: &std::path::Path) -> App {
    let store = canvas_daemon::storage::Store::at(home);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    App::new(store, Arc::new(FakeEngine::default()), Box::new(FakeAdapter::default()), TOKEN.into(), "0.1.0-test".into(), tx)
}

fn temp_home(name: &str) -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("canvas-rgb-start-log-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

/// Both ways in log it, and only the answer that decides the run does.
#[tokio::test]
async fn the_start_decision_and_how_the_last_run_ended_are_in_the_log() {
    let logs = common::LogBuf::default();
    let _installed = logs.install();

    // The start `Hello`: the service says the run before never sent a first heartbeat.
    let home = temp_home("a");
    let mut app = build(&home);
    app.pipe = Arc::new(StubPipe { mode: SafeStartMode::Safe, last: LastExit::StartupFailure });
    let app = Arc::new(app);
    assert_eq!(pipe_client::read_start_decision(&app).await, SafeStartMode::Safe);
    let text = logs.text();
    assert!(text.contains("starts in safe start"), "no start decision line: {text}");
    assert!(text.contains("StartupFailure"), "the verdict of the last run is missing: {text}");

    // A later answer decides nothing and logs nothing more.
    pipe_client::apply_hello(&app, SafeStartMode::Normal, LastExit::Clean, None).await;
    assert_eq!(logs.text().matches("starts in safe start").count(), 1, "a later answer was logged as a decision");
    assert!(!logs.text().contains("starts normally"), "a later answer was logged as a decision");

    // A late `Hello` (the start one got no answer in time) decides the run too.
    let home_b = temp_home("b");
    let app = Arc::new(build(&home_b));
    pipe_client::apply_hello(&app, SafeStartMode::Normal, LastExit::Unclean, None).await;
    let text = logs.text();
    assert!(text.contains("starts normally"), "a normal start left no line: {text}");
    assert!(text.contains("Unclean"), "the verdict of the last run is missing: {text}");

    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&home_b);
}

fn unique_pipe(test: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    format!(r"\\.\pipe\canvas-rgb-start-log-{}-{test}-{n}", std::process::id())
}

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

async fn write_response(pipe: &mut NamedPipeServer, response: &PipeResponse) {
    let frame = encode(response).expect("an encoded answer");
    pipe.write_all(&frame).await.expect("the answer");
    pipe.flush().await.expect("the answer flushes");
}

/// A fake service that answers `Hello`, then `answered` heartbeats with `Ok`, then reads one more
/// heartbeat and goes away without answering it, as a service that stopped does.
async fn service_that_stops(server: NamedPipeServer, answered: usize, done: tokio::sync::oneshot::Sender<()>) {
    let mut server = server;
    server.connect().await.expect("the daemon connects");
    assert!(matches!(read_request(&mut server).await, PipeRequest::Hello { .. }), "Hello comes first");
    write_response(
        &mut server,
        &PipeResponse::Hello {
            protocol: PROTOCOL_VERSION,
            service_version: "fake".into(),
            start_mode: SafeStartMode::Normal,
            last_exit: LastExit::Unknown,
            safe_start: None,
        },
    )
    .await;
    for _ in 0..answered {
        assert_eq!(read_request(&mut server).await, PipeRequest::Heartbeat);
        write_response(&mut server, &PipeResponse::Ok).await;
    }
    assert_eq!(read_request(&mut server).await, PipeRequest::Heartbeat);
    drop(server);
    let _ = done.send(());
}

/// The daemon's log says when the first heartbeat was answered, and when one was not: the line a
/// report of "the service ended my daemon" needs from the daemon's side (#1057).
#[tokio::test(start_paused = true)]
async fn the_first_answered_heartbeat_and_the_first_unanswered_one_are_in_the_log() {
    let logs = common::LogBuf::default();
    let _installed = logs.install();

    let name = unique_pipe("beats");
    let server = ServerOptions::new().first_pipe_instance(true).create(&name).expect("the fake service pipe");
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(service_that_stops(server, 3, done_tx));

    let home = temp_home("beats");
    let mut app = build(&home);
    app.pipe = Arc::new(StubPipe { mode: SafeStartMode::Normal, last: LastExit::Unknown });
    let app = Arc::new(app);
    let connect_name = name.clone();
    let loop_task = tokio::spawn(pipe_client::run_pipe_client(app.clone(), move || {
        let connect_name = connect_name.clone();
        async move { PipeClient::connect_named(&connect_name).await }
    }));

    tokio::time::timeout(Duration::from_secs(60), done_rx).await.expect("the service saw its heartbeats").ok();
    peer.await.expect("the fake service ends");
    for _ in 0..200 {
        if logs.text().contains("got no answer") {
            break;
        }
        tokio::task::yield_now().await;
    }
    loop_task.abort();
    let _ = loop_task.await;

    let text = logs.text();
    assert_eq!(text.matches("answered the first heartbeat").count(), 1, "the first answer is logged once: {text}");
    assert!(text.contains("a heartbeat got no answer"), "the unanswered heartbeat left no line: {text}");
    assert!(text.contains("answered=3"), "the line must say how many beats were answered first: {text}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A service that keeps refusing heartbeats must not fill the log: the loop reconnects every few
/// seconds, and only one line a minute may come of it (#1057).
#[tokio::test(start_paused = true)]
async fn a_service_that_keeps_going_away_gets_one_line_a_minute() {
    let logs = common::LogBuf::default();
    let _installed = logs.install();

    const PASSES: usize = 10;
    let name = unique_pipe("noise");
    let mut servers: Vec<_> = Vec::new();
    for i in 0..PASSES {
        servers.push(
            ServerOptions::new().first_pipe_instance(i == 0).create(&name).expect("a fake service pipe"),
        );
    }
    let home = temp_home("noise");
    let mut app = build(&home);
    app.pipe = Arc::new(StubPipe { mode: SafeStartMode::Normal, last: LastExit::Unknown });
    let app = Arc::new(app);
    let mut ends = Vec::new();
    let mut peers = Vec::new();
    for server in servers {
        let (tx, rx) = tokio::sync::oneshot::channel();
        peers.push(tokio::spawn(service_that_stops(server, 1, tx)));
        ends.push(rx);
    }
    let started = tokio::time::Instant::now();
    let connect_name = name.clone();
    let loop_task = tokio::spawn(pipe_client::run_pipe_client(app.clone(), move || {
        let connect_name = connect_name.clone();
        async move { PipeClient::connect_named(&connect_name).await }
    }));
    for end in ends {
        tokio::time::timeout(Duration::from_secs(600), end).await.expect("every pass is served").ok();
    }
    let minutes = started.elapsed().as_secs() / 60;
    loop_task.abort();
    let _ = loop_task.await;

    let text = logs.text();
    let lines = text.matches("a heartbeat got no answer").count() as u64;
    assert!(lines >= 1, "the first failure left no line: {text}");
    assert!(lines <= minutes + 1, "{lines} lines in {minutes} min over {PASSES} failures: {text}");
    let ups = text.matches("the service is up").count() as u64;
    assert!((1..=minutes + 1).contains(&ups), "{ups} 'service is up' lines in {minutes} min: {text}");
    assert_eq!(text.matches("answered the first heartbeat").count(), 1, "once per run, not per connection: {text}");
    let _ = std::fs::remove_dir_all(&home);
}
