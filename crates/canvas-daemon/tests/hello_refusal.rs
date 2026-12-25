//! A-177 (#926): the answer to `Hello` decides whether anything else is sent.
//!
//! The service refuses a connection before greeting it (admission, the client limit, a
//! protocol mismatch) and the daemon used to discard that refusal and send its request
//! down the closed pipe anyway. Each refusal must come back as an error carrying the
//! service's reason, and the fake service must see no second frame. A break after the
//! request was sent is a different error: the request may have started.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use canvas_daemon::pipe_client::{fan_poll, PipeClient, PipeError, PipeLink, ServicePipe};
use canvas_proto::pipe::{decode_body, decode_len, encode, PipeRequest, PipeResponse, PROTOCOL_VERSION};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};

fn unique_pipe(test: &str) -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    format!(r"\\.\pipe\canvas-rgb-test-{}-{test}-{n}", std::process::id())
}

async fn read_request(pipe: &mut NamedPipeServer) -> Option<PipeRequest> {
    let mut prefix = [0u8; 4];
    let first = pipe.read_exact(&mut prefix[..1]).await.ok()?;
    if first == 0 {
        return None;
    }
    pipe.read_exact(&mut prefix[1..]).await.ok()?;
    let len = decode_len(prefix).ok()? as usize;
    let mut body = vec![0u8; len];
    if len > 0 {
        pipe.read_exact(&mut body).await.ok()?;
    }
    decode_body(&body).ok()
}

async fn write_response(pipe: &mut NamedPipeServer, response: &PipeResponse) {
    let frame = encode(response).expect("an encoded answer");
    pipe.write_all(&frame).await.expect("the answer");
    pipe.flush().await.expect("the answer flushes");
}

fn hello_ok() -> PipeResponse {
    PipeResponse::Hello {
        protocol: PROTOCOL_VERSION,
        service_version: "fake".into(),
        start_mode: canvas_proto::api::SafeStartMode::Normal,
        last_exit: canvas_proto::api::LastExit::Unknown,
        safe_start: None,
    }
}

/// One fake-service run: read the greeting, answer it as told, then keep reading until
/// the client goes away, recording every frame. Returns the frames it saw.
async fn refusing_service(name: &str, answer: PipeResponse) -> Arc<Mutex<Vec<PipeRequest>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(name)
        .expect("the fake service pipe is created");
    let recorded = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut server = server;
        server.connect().await.expect("the daemon connects");
        if let Some(request) = read_request(&mut server).await {
            recorded.lock().unwrap().push(request);
        }
        write_response(&mut server, &answer).await;
        while let Ok(Some(request)) = tokio::time::timeout(Duration::from_secs(2), read_request(&mut server)).await {
            recorded.lock().unwrap().push(request);
        }
    });
    seen
}

async fn fan_poll_against(answer: PipeResponse) -> (String, Arc<Mutex<Vec<PipeRequest>>>) {
    let name = unique_pipe("hello-refusal");
    let seen = refusing_service(&name, answer).await;
    let mut client = PipeClient::connect_named(&name).await.expect("the test pipe opens");
    let result = fan_poll(&mut client).await;
    drop(client);
    let text = match &result {
        Ok(response) => format!("answered {response:?}"),
        Err(error) => error.to_string(),
    };
    // Give the fake service its moment to record (or not record) a second frame.
    tokio::time::sleep(Duration::from_millis(200)).await;
    (text, seen)
}

#[tokio::test]
async fn an_admission_refusal_sends_nothing_and_carries_its_reason() {
    let (text, seen) = fan_poll_against(PipeResponse::Error {
        code: "unauthorized".into(),
        message: "the daemon is not the one this service launched".into(),
    })
    .await;
    assert!(text.contains("not the one this service launched"), "the refusal reason rides along: {text}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "only the greeting was sent: {seen:?}");
    assert!(matches!(seen[0], PipeRequest::Hello { .. }));
}

#[tokio::test]
async fn a_client_limit_refusal_sends_nothing_and_carries_its_reason() {
    let (text, seen) = fan_poll_against(PipeResponse::Error {
        code: "service_unavailable".into(),
        message: "the pipe server is at its client limit (32)".into(),
    })
    .await;
    assert!(text.contains("client limit"), "the refusal reason rides along: {text}");
    assert_eq!(seen.lock().unwrap().len(), 1, "only the greeting was sent");
}

#[tokio::test]
async fn a_protocol_refusal_sends_nothing_and_carries_its_reason() {
    let (text, seen) = fan_poll_against(PipeResponse::Error {
        code: "validation".into(),
        message: "protocol 99 is not supported; the service speaks 1".into(),
    })
    .await;
    assert!(text.contains("not supported"), "the refusal reason rides along: {text}");
    assert_eq!(seen.lock().unwrap().len(), 1, "only the greeting was sent");
}

#[tokio::test]
async fn a_wrong_version_hello_sends_nothing() {
    let mut answer = hello_ok();
    if let PipeResponse::Hello { protocol, .. } = &mut answer {
        *protocol = 99;
    }
    let (text, seen) = fan_poll_against(answer).await;
    assert!(text.contains("99"), "the wrong version is named: {text}");
    assert_eq!(seen.lock().unwrap().len(), 1, "only the greeting was sent");
}

#[tokio::test]
async fn an_accepted_hello_still_sends_the_request() {
    let (text, seen) = fan_poll_against(hello_ok()).await;
    // The fake service never answers FanStatus, so this ends in a timeout; what matters
    // is that the request frame was sent after the greeting.
    let seen = seen.lock().unwrap();
    assert!(
        seen.iter().any(|r| matches!(r, PipeRequest::FanStatus)),
        "FanStatus followed the accepted greeting: {seen:?} ({text})"
    );
}

/// The update route's path (`ServicePipe::exchange`): a greeting refusal comes back as
/// `Refused` and the install request is never sent, so the route can answer 503 and the
/// tray can fall back (A-177).
#[tokio::test]
async fn a_refused_greeting_never_sends_the_install_request() {
    let name = unique_pipe("hello-service-pipe");
    let seen = refusing_service(
        &name,
        PipeResponse::Error {
            code: "unauthorized".into(),
            message: "the daemon is not the one this service launched".into(),
        },
    )
    .await;
    let pipe = ServicePipe::new(name);
    let result = pipe
        .exchange(&PipeRequest::InstallUpdate {
            installer: r"C:\fake\setup.exe".into(),
            signature: "c2ln".into(),
        })
        .await;
    match result {
        Err(PipeError::Refused { code, message }) => {
            assert_eq!(code, "unauthorized");
            assert!(message.contains("not the one"), "{message}");
        }
        other => panic!("a refused greeting is a refusal, got {other:?}"),
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1, "only the greeting was sent: {seen:?}");
    assert!(matches!(seen[0], PipeRequest::Hello { .. }));
}

#[tokio::test]
async fn a_break_after_the_request_was_sent_is_not_a_refusal() {
    let name = unique_pipe("hello-break");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .create(&name)
        .expect("the fake service pipe is created");
    let recorded = Arc::clone(&seen);
    let peer = tokio::spawn(async move {
        let mut server = server;
        server.connect().await.expect("the daemon connects");
        if let Some(request) = read_request(&mut server).await {
            recorded.lock().unwrap().push(request);
        }
        write_response(&mut server, &hello_ok()).await;
        if let Some(request) = read_request(&mut server).await {
            recorded.lock().unwrap().push(request);
        }
        // Drop the pipe without answering: the request may have started.
    });
    let mut client = PipeClient::connect_named(&name).await.expect("the test pipe opens");
    let result = fan_poll(&mut client).await;
    peer.await.expect("the fake service finishes");
    let error = result.expect_err("a break after sending is an error");
    let text = error.to_string();
    assert!(
        text.contains("io") || text.contains("unexpected end") || text.contains("connection"),
        "a break after sending reads as a broken exchange, not a refusal: {text}"
    );
    assert_eq!(seen.lock().unwrap().len(), 2, "greeting and request were both sent");
}
