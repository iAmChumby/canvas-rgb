//! The peripheral routes, tested against a fake adapter.
//!
//! No hardware is touched: the daemon's state is built from the fake in `common`, and the
//! fake records every connect, read and write, so the tests can check that the daemon opened
//! nothing it was not told to.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_adapters::fake_pad::FakePad;
use canvas_daemon::api;
use canvas_daemon::cli::{Api, CliError, Output};
use canvas_daemon::state::App;
use canvas_proto::api::routes;
use canvas_proto::device::DeviceId;
use canvas_proto::peripheral::PeripheralAccess;
use canvas_proto::props::PropValue;
use common::{FakeAdapter, FakeEngine, FakePeripheral};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tower::ServiceExt;

/// The token the tests use.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// How long a held read may take to reach its next step, and how long the read itself may take
/// to end. A test that waits for good is a test that never finishes: every wait here is
/// bounded, and a timeout fails the test with the step it was waiting for.
const WAIT: Duration = Duration::from_secs(10);

/// Waits for the next step of a held read, and fails the test when it does not come.
async fn next_step(reached: &mut tokio::sync::mpsc::UnboundedReceiver<()>, what: &str) {
    tokio::time::timeout(WAIT, reached.recv())
        .await
        .unwrap_or_else(|_| panic!("{what}: no step within {WAIT:?}"))
        .unwrap_or_else(|| panic!("{what}: the channel closed"));
}

/// Waits for a read to end, and fails the test when it does not.
async fn ends<T>(reader: tokio::task::JoinHandle<T>, what: &str) -> T {
    tokio::time::timeout(WAIT, reader)
        .await
        .unwrap_or_else(|_| panic!("{what}: the read did not end within {WAIT:?}"))
        .unwrap_or_else(|e| panic!("{what}: the read task failed: {e}"))
}

/// A temporary directory that is removed when it is dropped.
struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-peripheral-test-{}-{:?}",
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

/// Builds the router and the state the tests share.
///
/// The state lives in a temporary directory, so the tests never touch the user's real
/// configuration.
fn build(fixture: FakePeripheral) -> (axum::Router, Arc<App>, TempHome) {
    let home = TempHome::new();
    build_in(fixture, home.path.clone(), home)
}

/// Builds the app from the files in `home`, so a file that was written there first is read.
fn build_in(
    fixture: FakePeripheral,
    path: std::path::PathBuf,
    home: TempHome,
) -> (axum::Router, Arc<App>, TempHome) {
    let store = canvas_daemon::storage::Store::load_from(&path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(
        App::with_displays(
            store,
            engine,
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
            Box::new(canvas_daemon::displays::NoDisplays),
        )
        .with_peripherals(vec![
            Box::new(fixture) as Box<dyn canvas_daemon::peripherals::Peripheral>
        ]),
    );
    (api::router(app.clone()), app, home)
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

/// A request with a body.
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

/// Asks the router something. The router is cloned, so one router answers many requests.
async fn call(router: &axum::Router, method: &str, path: &str) -> axum::response::Response {
    router
        .clone()
        .oneshot(request(method, path))
        .await
        .expect("the router answers")
}

/// Asks the router something with a body.
async fn call_with_body(
    router: &axum::Router,
    method: &str,
    path: &str,
    body: &str,
) -> axum::response::Response {
    router
        .clone()
        .oneshot(request_with_body(method, path, body))
        .await
        .expect("the router answers")
}

/// The body of a response, as JSON.
async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the body is bounded");
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// The path of the fake peripheral.
fn path_of(id: &str) -> String {
    format!("{}/{id}", routes::PERIPHERALS)
}

/// The path of the fake peripheral's access.
fn access_path_of(id: &str) -> String {
    format!("{}/{id}/access", routes::PERIPHERALS)
}

#[tokio::test]
async fn the_peripherals_route_lists_what_the_adapters_see_without_opening_anything() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let response = call(&router, "GET", routes::PERIPHERALS).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    let peripherals = body
        .get("peripherals")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(peripherals.len(), 1);
    assert_eq!(
        peripherals[0].get("id").and_then(|v| v.as_str()),
        Some(fake.id().0.as_str())
    );
    assert_eq!(
        peripherals[0].get("kind").and_then(|v| v.as_str()),
        Some("mouse")
    );
    let log = fake.log();
    assert_eq!(log.connects, 0, "the enumeration opens nothing");
    assert_eq!(log.disconnects, 0);
    assert_eq!(log.reads, 0);
}

#[tokio::test]
async fn a_get_with_reads_off_never_reads_the_device() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let response = call(&router, "GET", &path_of(&fake.id().0)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    // The info and the schema are there; the values are not.
    assert_eq!(
        body.get("info").and_then(|i| i.get("id")).and_then(|v| v.as_str()),
        Some(fake.id().0.as_str())
    );
    assert!(body.get("schema").and_then(|s| s.get("sections")).is_some());
    assert!(body
        .get("values")
        .and_then(|v| v.as_object())
        .expect("the values are an object")
        .is_empty());
    let problem = body.get("problem").and_then(|v| v.as_str()).unwrap_or_default();
    assert!(problem.contains("Reads are off"), "{problem}");
    let log = fake.log();
    assert_eq!(log.reads, 0, "the device is not read");
    assert_eq!(log.connects, 0, "the device is not opened");
}

/// #127: a plain GET never touches the device. With nothing kept it says so; **Read again**
/// (`?fresh=true`) is the one ask that reads.
#[tokio::test]
async fn a_get_with_reads_on_reads_nothing_and_a_fresh_read_reads_the_device() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let access = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":false}"#,
    )
    .await;
    assert_eq!(access.status(), StatusCode::OK);

    let body = json(call(&router, "GET", &path_of(&id)).await).await;
    assert!(
        body.get("values").and_then(|v| v.as_object()).expect("the values").is_empty(),
        "no values are invented on a view open"
    );
    assert!(
        body.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
        "the response says nothing is read yet: {body}"
    );
    assert_eq!(fake.log().reads, 0, "opening the view is no device read");

    let fresh = json(call(&router, "GET", &format!("{}?fresh=true", path_of(&id))).await).await;
    assert_eq!(
        fresh.get("values").and_then(|v| v.as_object()).map(|v| v.len()),
        Some(3),
        "Read again reports the device's own values"
    );
    assert_eq!(fake.log().reads, 1, "Read again is the one ask that reads");
}

/// #127: the daemon start reads the kept values file, so the first open after a restart (or an
/// update, or a logon) is answered from it and makes zero device reads.
#[tokio::test]
async fn a_restart_answers_the_first_open_from_the_kept_values_file_and_reads_nothing() {
    let fake = FakePeripheral::default();
    let home = TempHome::new();
    let id = fake.id().0.clone();
    // The file the daemon wrote before it restarted, with the values the fake read then.
    // An older build wrote it: it names another app version, and the file is kept all the same.
    let mut file = serde_json::json!({"format": 1, "devices": {}});
    file["devices"][id.as_str()] = serde_json::json!({
        "adapter": "fake-peripheral",
        "adapter_version": "0.0.1",
        "read_at_ms": 1_700_000_000_000u64,
        "values": fake.log().values,
    });
    std::fs::write(home.path.join("peripheral-values.json"), serde_json::to_vec(&file).unwrap())
        .expect("the kept values file is written");
    std::fs::write(
        home.path.join("peripherals.json"),
        format!(r#"{{"schema_version":1,"peripherals":{{"{id}":{{"reads":true,"writes":false}}}}}}"#),
    )
    .expect("the access file is written");

    let (router, app, _home) = build_in(fake.clone(), home.path.clone(), home);
    canvas_daemon::peripherals::apply_saved(&app).await;

    let body = json(call(&router, "GET", &path_of(&id)).await).await;
    assert_eq!(
        body.get("values").and_then(|v| v.as_object()).map(|v| v.len()),
        Some(3),
        "the first open after the restart carries the file's values: {body}"
    );
    assert_eq!(body.get("problem"), Some(&serde_json::Value::Null));
    assert_eq!(
        body.get("read_at_ms").and_then(|v| v.as_u64()),
        Some(1_700_000_000_000),
        "the open says when the values were read: {body}"
    );
    assert_eq!(fake.log().reads, 0, "the restart and the first open read nothing");
}

/// #127: with no kept values file the first open still reads nothing, and the response says the
/// settings have not been read yet instead of inventing values.
#[tokio::test]
async fn a_first_open_with_no_kept_values_reads_nothing_and_says_so() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let access = call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":false}"#).await;
    assert_eq!(access.status(), StatusCode::OK);
    canvas_daemon::peripherals::apply_saved(&app).await;

    let body = json(call(&router, "GET", &path_of(&id)).await).await;
    assert!(
        body.get("values").and_then(|v| v.as_object()).expect("the values").is_empty(),
        "no value is invented: {body}"
    );
    assert!(
        body.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
        "the response says nothing is read yet: {body}"
    );
    assert_eq!(fake.log().reads, 0, "a first open with no file reads nothing");
}

/// #127: a kept values file that does not parse is ignored and logged; the daemon starts, the
/// route answers, and nothing is read.
#[tokio::test]
async fn a_corrupt_kept_values_file_is_ignored_logged_and_not_fatal() {
    let fake = FakePeripheral::default();
    let home = TempHome::new();
    let id = fake.id().0.clone();
    std::fs::write(home.path.join("peripheral-values.json"), b"{ this is not json")
        .expect("the corrupt file is written");
    let logs = common::LogBuf::default();
    let (router, _app, _home) = {
        let _capture = logs.install();
        build_in(fake.clone(), home.path.clone(), home)
    };
    let text = logs.text();
    assert!(
        text.contains("peripheral-values.json did not parse"),
        "the ignored file is logged: {text}"
    );

    let access = call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":false}"#).await;
    assert_eq!(access.status(), StatusCode::OK);
    let body = json(call(&router, "GET", &path_of(&id)).await).await;
    assert!(
        body.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
        "the daemon starts from nothing kept: {body}"
    );
    assert_eq!(fake.log().reads, 0, "a corrupt file never leads to a read on open");
    assert_eq!(
        corrupt_copy(&_home.path).and_then(|p| std::fs::read(p).ok()).as_deref(),
        Some(&b"{ this is not json"[..]),
        "a copy of the corrupt file is kept before the next save overwrites it"
    );
}

/// #127: a file with another format number is ignored too, and a copy of it is kept as
/// `peripheral-values.json.<stamp>.corrupt` before the first save overwrites it.
#[tokio::test]
async fn a_kept_values_file_of_another_format_is_copied_aside_and_ignored() {
    let fake = FakePeripheral::default();
    let home = TempHome::new();
    let id = fake.id().0.clone();
    let other = format!(
        r#"{{"format":0,"devices":{{"{id}":{{"adapter":"fake-peripheral","read_at_ms":1,"values":{{}}}}}}}}"#
    );
    std::fs::write(home.path.join("peripheral-values.json"), &other).expect("the file is written");
    let (router, _app, home) = build_in(fake.clone(), home.path.clone(), home);
    let path = reads_on(&router, &fake, false).await;
    let body = json(call(&router, "GET", &path).await).await;
    assert!(
        body.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
        "the other format's values are not served: {body}"
    );
    assert_eq!(body.get("read_at_ms"), None, "no read time without a read: {body}");
    assert_eq!(fake.log().reads, 0);
    assert_eq!(
        corrupt_copy(&home.path).and_then(|p| std::fs::read_to_string(p).ok()).as_deref(),
        Some(other.as_str()),
        "the other-format file is kept as a copy"
    );
    // Read again keeps what it reads in the usual file; the copy stays.
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    let saved = std::fs::read_to_string(home.path.join("peripheral-values.json")).unwrap();
    assert!(saved.contains("\"format\": 1"), "the new file has the current format: {saved}");
    assert!(corrupt_copy(&home.path).is_some(), "the copy stays");
}

/// The stamped copy of an unusable kept values file (`peripheral-values.json.<stamp>.corrupt`).
fn corrupt_copy(home: &std::path::Path) -> Option<std::path::PathBuf> {
    std::fs::read_dir(home).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("peripheral-values.json.") && n.ends_with(".corrupt"))
    })
}

/// Builds a second daemon on the same home, the way a restart does: new hub, new adapter.
fn restart(home: TempHome) -> (axum::Router, Arc<App>, TempHome, FakePeripheral) {
    let fake = FakePeripheral::default();
    let (router, app, home) = build_in(fake.clone(), home.path.clone(), home);
    (router, app, home, fake)
}

/// #127: what a daemon saves, the next one loads. The file is written by the hub (a Read again),
/// not by the test, and the restarted daemon answers its first open from it with the same read
/// time and no device read. The file names no app version, so an update keeps it.
#[tokio::test]
async fn saved_values_come_back_after_a_restart_with_the_time_they_were_read() {
    let fake = FakePeripheral::default();
    let (router, _app, home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    let first = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    let read_at = first.get("read_at_ms").and_then(|v| v.as_u64()).expect("a read has a time");
    assert!(read_at > 1_700_000_000_000, "the time is Unix milliseconds: {read_at}");
    let text = std::fs::read_to_string(home.path.join("peripheral-values.json")).unwrap();
    assert!(
        !text.contains(env!("CARGO_PKG_VERSION")),
        "the kept values file names no app version, so an update keeps it: {text}"
    );

    let (router, app, home, fake2) = restart(home);
    canvas_daemon::peripherals::apply_saved(&app).await;
    let again = json(call(&router, "GET", &path).await).await;
    assert_eq!(again.get("values"), first.get("values"), "the same values come back");
    assert_eq!(again.get("read_at_ms").and_then(|v| v.as_u64()), Some(read_at), "with the same read time");
    assert_eq!(again.get("problem"), Some(&serde_json::Value::Null));
    assert_eq!(fake2.log().reads, 0, "the restart and the first open read nothing");
    drop(home);
}

/// #127: a write is kept across a restart, and it does not change when the device was read.
#[tokio::test]
async fn a_write_survives_a_restart_and_keeps_the_last_real_read_time() {
    let fake = FakePeripheral::default();
    let (router, _app, home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    let read = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    let read_at = read.get("read_at_ms").and_then(|v| v.as_u64()).expect("a read has a time");
    tokio::time::sleep(Duration::from_millis(30)).await;
    let patched = call_with_body(
        &router,
        "PATCH",
        &path,
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    let after_write = json(call(&router, "GET", &path).await).await;
    assert_eq!(
        after_write.get("read_at_ms").and_then(|v| v.as_u64()),
        Some(read_at),
        "a write is not a read: the time stays the last real read's"
    );

    let (router, app, home, fake2) = restart(home);
    canvas_daemon::peripherals::apply_saved(&app).await;
    let again = json(call(&router, "GET", &path).await).await;
    assert_eq!(again.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()), Some(1600.0));
    assert_eq!(again.get("read_at_ms").and_then(|v| v.as_u64()), Some(read_at));
    assert_eq!(fake2.log().reads, 0);
    drop(home);
}

/// #127: two plain GETs at once (a reload, a second window) read the device zero times, with
/// nothing kept and with values kept.
#[tokio::test]
async fn two_concurrent_plain_gets_read_the_device_zero_times() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    let (a, b) = tokio::join!(call(&router, "GET", &path), call(&router, "GET", &path));
    let (a, b) = (json(a).await, json(b).await);
    for body in [&a, &b] {
        assert!(
            body.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
            "{body}"
        );
        assert_eq!(body.get("read_at_ms"), None);
    }
    assert_eq!(fake.log().reads, 0, "two opens with nothing kept read nothing");
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    let (a, b) = tokio::join!(call(&router, "GET", &path), call(&router, "GET", &path));
    assert_eq!(json(a).await.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()), Some(800.0));
    assert!(json(b).await.get("read_at_ms").and_then(|v| v.as_u64()).is_some());
    assert_eq!(fake.log().reads, 1, "two opens with values kept read nothing more");
}

/// #127: a device that is still listed but unplugged keeps answering from its kept values, and
/// says when they were read.
#[tokio::test]
async fn an_unplugged_but_still_listed_device_serves_its_kept_values_with_the_read_time() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    {
        let mut log = fake.0.lock().unwrap();
        log.connected = false;
        for info in &mut log.found {
            info.connected = false;
        }
    }
    let list = json(call(&router, "GET", routes::PERIPHERALS).await).await;
    assert_eq!(list.pointer("/peripherals/0/id").and_then(|v| v.as_str()), Some(fake.id().0.as_str()));
    let detail = json(call(&router, "GET", &path).await).await;
    assert_eq!(detail.get("values").and_then(|v| v.as_object()).map(|v| v.len()), Some(3), "{detail}");
    assert!(
        detail.get("read_at_ms").and_then(|v| v.as_u64()).is_some_and(|ms| ms > 0),
        "the kept values say when they were read: {detail}"
    );
    assert_eq!(detail.get("problem"), Some(&serde_json::Value::Null));
    assert_eq!(fake.log().reads, 1, "the unplugged device is not read");
}

/// The path of the fake peripheral's read stage.
fn read_path_of(id: &str) -> String {
    format!("{}/{id}/read", routes::PERIPHERALS)
}

/// The stage the read route reports now, as `(stage, done, total)`.
async fn stage_now(router: &axum::Router, id: &str) -> (String, u64, u64) {
    let response = call(router, "GET", &read_path_of(id)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    (
        body.get("stage").and_then(|v| v.as_str()).unwrap_or("?").to_string(),
        body.get("done").and_then(|v| v.as_u64()).unwrap_or(u64::MAX),
        body.get("total").and_then(|v| v.as_u64()).unwrap_or(u64::MAX),
    )
}

#[tokio::test]
async fn a_read_reports_its_stages_in_order_while_the_device_read_is_still_open() {
    use canvas_proto::peripheral::{ReadProgress, ReadStage};

    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    assert_eq!(stage_now(&router, &id).await, ("idle".into(), 0, 0), "nothing is reading yet");
    let access = call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":false}"#).await;
    assert_eq!(access.status(), StatusCode::OK);

    // The device dropped off: the read has to open it again, and every step is held so the test can
    // look at the stage while the read is open.
    let (reached_tx, mut reached_rx) = tokio::sync::mpsc::unbounded_channel();
    let go = Arc::new(tokio::sync::Semaphore::new(0));
    let sent = [
        ReadProgress::at(ReadStage::Waking),
        ReadProgress::reading(0, 2),
        ReadProgress::reading(1, 2),
        ReadProgress::reading(2, 2),
    ];
    {
        let mut log = fake.0.lock().unwrap();
        log.connected = false;
        log.stages = sent.to_vec();
        log.gate = Some(common::StageGate { reached: reached_tx, go: go.clone() });
        log.gate_connect = true;
    }

    let reader = {
        let router = router.clone();
        let path = format!("{}?fresh=true", path_of(&id));
        tokio::spawn(async move { call(&router, "GET", &path).await.status() })
    };

    let mut seen = Vec::new();
    // The open, then the four reported steps.
    for _ in 0..5 {
        next_step(&mut reached_rx, "the read reaches its next step").await;
        seen.push(stage_now(&router, &id).await);
        go.add_permits(1);
    }
    assert_eq!(ends(reader, "the read ends").await, StatusCode::OK);

    let want: Vec<(String, u64, u64)> = vec![
        ("opening".into(), 0, 0),
        ("waking".into(), 0, 0),
        ("reading".into(), 0, 2),
        ("reading".into(), 1, 2),
        ("reading".into(), 2, 2),
    ];
    assert_eq!(seen, want, "the stages come in the order the read went through them");
    assert_eq!(stage_now(&router, &id).await, ("idle".into(), 0, 0), "the stage is cleared when the read ends");
}

#[tokio::test]
async fn a_read_that_reports_nothing_is_one_stage_and_then_idle() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":false}"#).await;
    let (reached_tx, mut reached_rx) = tokio::sync::mpsc::unbounded_channel();
    let go = Arc::new(tokio::sync::Semaphore::new(0));
    {
        let mut log = fake.0.lock().unwrap();
        // One step held by the gate, with no stage reported by the adapter.
        log.stages = vec![canvas_proto::peripheral::ReadProgress::at(canvas_proto::peripheral::ReadStage::Reading)];
        log.gate = Some(common::StageGate { reached: reached_tx, go: go.clone() });
    }
    let reader = {
        let router = router.clone();
        let path = format!("{}?fresh=true", path_of(&id));
        tokio::spawn(async move { call(&router, "GET", &path).await.status() })
    };
    next_step(&mut reached_rx, "the read is open").await;
    assert_eq!(stage_now(&router, &id).await, ("reading".into(), 0, 0));
    go.add_permits(1);
    assert_eq!(ends(reader, "the read ends").await, StatusCode::OK);
    assert_eq!(stage_now(&router, &id).await, ("idle".into(), 0, 0));
    // An id that is not a device is idle too: asking opens nothing.
    assert_eq!(stage_now(&router, "nothing-here").await, ("idle".into(), 0, 0));
}

/// Starts a read of the fake that stops at its first reported stage, and waits for it to get there.
async fn start_held_read(
    router: &axum::Router,
    fake: &FakePeripheral,
) -> (tokio::task::JoinHandle<serde_json::Value>, tokio::sync::mpsc::UnboundedReceiver<()>, Arc<tokio::sync::Semaphore>) {
    use canvas_proto::peripheral::{ReadProgress, ReadStage};
    let id = fake.id().0.clone();
    let access = call_with_body(router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":false}"#).await;
    assert_eq!(access.status(), StatusCode::OK);
    let (reached_tx, mut reached_rx) = tokio::sync::mpsc::unbounded_channel();
    let go = Arc::new(tokio::sync::Semaphore::new(0));
    {
        let mut log = fake.0.lock().unwrap();
        log.stages = vec![ReadProgress::at(ReadStage::Reading), ReadProgress::reading(1, 2)];
        log.gate = Some(common::StageGate { reached: reached_tx, go: go.clone() });
    }
    let reader = {
        let router = router.clone();
        let path = format!("{}?fresh=true", path_of(&id));
        tokio::spawn(async move { json(call(&router, "GET", &path).await).await })
    };
    next_step(&mut reached_rx, "the read is open").await;
    (reader, reached_rx, go)
}

#[tokio::test]
async fn a_cancelled_read_leaves_the_stage_idle_even_when_the_device_still_reports() {
    use canvas_proto::peripheral::ReadProgress;

    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let (reader, _reached, _go) = start_held_read(&router, &fake).await;
    assert_eq!(stage_now(&router, &id).await.0, "reading", "the read is open and says so");

    // The editor navigated away: the request is dropped while the device thread is mid-read.
    reader.abort();
    let _ = tokio::time::timeout(WAIT, reader).await.expect("the dropped read ends within the timeout");
    assert_eq!(stage_now(&router, &id).await, ("idle".into(), 0, 0), "a dropped read clears its stage");

    // The device thread does not know yet and reports once more through the sink it was given.
    let sink = fake.0.lock().unwrap().sink.0.clone().expect("the daemon gave the adapter a sink");
    sink(ReadProgress::reading(2, 2));
    assert_eq!(
        stage_now(&router, &id).await,
        ("idle".into(), 0, 0),
        "a report that arrives after the read ended must not bring the stage back"
    );
}

#[tokio::test]
async fn a_read_that_fails_leaves_the_stage_idle() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let (reader, mut reached, go) = start_held_read(&router, &fake).await;
    assert_eq!(stage_now(&router, &id).await.0, "reading");
    fake.0.lock().unwrap().fail_read = 1;
    go.add_permits(1);
    next_step(&mut reached, "the second stage").await;
    go.add_permits(1);
    let body = ends(reader, "the read ends").await;
    assert!(body.get("problem").is_some_and(|p| p.is_string()), "the read failed and says so: {body}");
    assert_eq!(stage_now(&router, &id).await, ("idle".into(), 0, 0), "an error ends in idle, not in reading");
}

#[tokio::test]
async fn the_access_is_saved_and_survives_a_restart() {
    let fake = FakePeripheral::default();
    let (router, _app, home) = build(fake.clone());
    let id = fake.id().0.clone();
    let response = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);

    // The file holds it.
    let file = home.path.join("peripherals.json");
    assert!(file.exists(), "the access is saved in peripherals.json");
    let text = std::fs::read_to_string(&file).expect("the file is readable");
    println!("$ cat peripherals.json\n{text}");
    assert!(text.contains(&id), "{text}");
    assert!(text.contains("\"reads\": true"), "{text}");
    assert!(text.contains("\"writes\": true"), "{text}");

    // The adapter's gate follows the access.
    assert!(fake.log().writes_enabled, "the write gate is on");

    // A restart: the store reads the file again, and the daemon applies the access.
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let saved = store.peripherals.access(&DeviceId(id.clone()));
    assert_eq!(saved, PeripheralAccess { reads: true, writes: true , extra: Default::default() });

    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(
        App::with_displays(
            store,
            engine,
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
            Box::new(canvas_daemon::displays::NoDisplays),
        )
        .with_peripherals(vec![
            Box::new(fake.clone()) as Box<dyn canvas_daemon::peripherals::Peripheral>
        ]),
    );
    canvas_daemon::peripherals::apply_saved(&app).await;
    let log = fake.log();
    assert!(log.connected, "the device the owner allowed is open again");
    assert!(log.writes_enabled, "the write gate is on again");
}

#[tokio::test]
async fn writes_without_reads_are_refused() {
    let fake = FakePeripheral::default();
    let (router, _app, home) = build(fake.clone());
    let id = fake.id().0.clone();
    let response = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":false,"writes":true}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(
        body.get("error").and_then(|v| v.as_str()),
        Some(canvas_proto::api::error_codes::VALIDATION)
    );
    // Nothing was saved, so the device is still untouched.
    assert!(!home.path.join("peripherals.json").exists());
    assert!(!fake.log().writes_enabled);
}

#[tokio::test]
async fn a_patch_with_writes_off_is_refused_and_nothing_reaches_the_device() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let response = call_with_body(
        &router,
        "PATCH",
        &path_of(&id),
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(
        body.get("error").and_then(|v| v.as_str()),
        Some(canvas_proto::api::error_codes::VALIDATION)
    );
    assert!(fake.log().writes.is_empty(), "nothing reaches the device");
}

#[tokio::test]
async fn a_patch_with_writes_on_reaches_the_device_with_exactly_the_given_keys() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let access = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(access.status(), StatusCode::OK);

    let response = call_with_body(
        &router,
        "PATCH",
        &path_of(&id),
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let writes = fake.log().writes;
    assert_eq!(writes.len(), 1, "the device was written once");
    let keys: Vec<&String> = writes[0].keys().collect();
    assert_eq!(keys, vec!["dpi-stage-1"], "exactly the given keys");
    assert_eq!(writes[0].get("dpi-stage-1"), Some(&PropValue::Number(1600.0)));
}

/// #127: one view open makes zero device reads. The view-open here is the Rail's list, the
/// view's list, and the detail asked for twice at once (a reload or a second window) and again
/// right after.
#[tokio::test]
async fn one_view_open_reads_the_device_zero_times() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let access = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(access.status(), StatusCode::OK);

    call(&router, "GET", routes::PERIPHERALS).await;
    call(&router, "GET", routes::PERIPHERALS).await;
    let path = path_of(&id);
    let (a, b) = tokio::join!(call(&router, "GET", &path), call(&router, "GET", &path));
    assert_eq!(a.status(), StatusCode::OK);
    assert_eq!(b.status(), StatusCode::OK);
    let again = json(call(&router, "GET", &path).await).await;
    assert!(
        again.get("values").and_then(|v| v.as_object()).expect("the values").is_empty(),
        "the first open has nothing to show yet: {again}"
    );
    assert!(
        again.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
        "the first open says nothing is read yet: {again}"
    );
    assert_eq!(fake.log().reads, 0, "opening the view reads nothing");
    assert_eq!(fake.log().connects, 1, "the access opens the device; a read is what the idle rule gates");
}

/// Opens reads for the fake and returns its id path.
async fn reads_on(router: &axum::Router, fake: &FakePeripheral, writes: bool) -> String {
    let id = fake.id().0.clone();
    let body = format!(r#"{{"reads":true,"writes":{writes}}}"#);
    let access = call_with_body(router, "PUT", &access_path_of(&id), &body).await;
    assert_eq!(access.status(), StatusCode::OK);
    path_of(&id)
}

/// Issue #7/#127: the daemon keeps what it read. A second view-open, however much later, makes
/// no device read (a read stalls the pointer for seconds on the receiver's radio link).
#[tokio::test]
async fn kept_values_answer_a_get_more_than_two_seconds_later_without_a_device_read() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    // Read again is the one ask that reads; the opens after it are answered from the values.
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let again = json(call(&router, "GET", &path).await).await;
    assert_eq!(
        again.get("values").and_then(|v| v.as_object()).map(|v| v.len()),
        Some(3),
        "the kept values are the answer"
    );
    assert_eq!(again.get("problem"), Some(&serde_json::Value::Null));
    assert_eq!(fake.log().reads, 1, "one Read again and a view open 2.2 s later: one device read");
}

/// A write is merged into the kept values: the GET after it answers with the written value and
/// the device is not read again.
#[tokio::test]
async fn a_write_is_merged_into_the_kept_values_and_no_read_follows() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);
    let patched = call_with_body(
        &router,
        "PATCH",
        &path,
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    let detail = json(call(&router, "GET", &path).await).await;
    assert_eq!(fake.log().reads, 1, "no device read after the write");
    assert_eq!(
        detail.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()),
        Some(1600.0),
        "the written value is the kept value"
    );
    assert_eq!(
        detail.pointer("/values/dpi-stage-2/value").and_then(|v| v.as_f64()),
        Some(1600.0),
        "the keys that were not written stay"
    );
}

/// `?fresh=true` reads the device even when values are kept, and keeps what it read.
#[tokio::test]
async fn fresh_reads_the_device_even_with_kept_values() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    call(&router, "GET", &path).await;
    assert_eq!(fake.log().reads, 1);
    // The mouse changed on its own (its DPI button).
    fake.0.lock().unwrap().values.insert("dpi-stage-1".into(), PropValue::Number(1200.0));
    let fresh = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    assert_eq!(fake.log().reads, 2, "fresh made a device read");
    assert_eq!(fresh.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()), Some(1200.0));
    let after = json(call(&router, "GET", &path).await).await;
    assert_eq!(fake.log().reads, 2, "the plain GET after it is answered from what it read");
    assert_eq!(after.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()), Some(1200.0));
}

/// Turning reads off and on again closes and reopens the device: the kept values are stale, so
/// the view open says nothing is read yet and only Read again reads.
#[tokio::test]
async fn turning_reads_off_and_on_forgets_the_kept_values() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);
    let id = fake.id().0.clone();
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":false,"writes":false}"#).await;
    reads_on(&router, &fake, false).await;
    let body = json(call(&router, "GET", &path).await).await;
    assert!(
        body.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
        "the reopened device has nothing kept: {body}"
    );
    assert_eq!(fake.log().reads, 1, "the view open still reads nothing");
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 2, "Read again reads the reopened device");
}

/// F2: a change of `writes` alone, or the same access again, makes no device read.
#[tokio::test]
async fn a_writes_only_toggle_or_a_repeat_put_keeps_the_values_and_reads_nothing() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);
    reads_on(&router, &fake, true).await; // writes on
    call(&router, "GET", &path).await;
    reads_on(&router, &fake, true).await; // the same again
    call(&router, "GET", &path).await;
    reads_on(&router, &fake, false).await; // writes off
    let detail = json(call(&router, "GET", &path).await).await;
    assert_eq!(fake.log().reads, 1, "no device read for any of them");
    assert_eq!(detail.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()), Some(800.0));
}

/// F1: a key the device changes by itself on a write is in the kept values, not the stale one.
#[tokio::test]
async fn a_key_the_device_changed_by_itself_is_kept_as_the_device_reports_it() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    fake.0.lock().unwrap().side_effect = Some(("dpi-stage-2".into(), PropValue::Number(3200.0)));
    let patched = call_with_body(
        &router,
        "PATCH",
        &path,
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(patched.status(), StatusCode::OK);
    let detail = json(call(&router, "GET", &path).await).await;
    assert_eq!(fake.log().reads, 1, "no device read after the write");
    assert_eq!(detail.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()), Some(1600.0));
    assert_eq!(
        detail.pointer("/values/dpi-stage-2/value").and_then(|v| v.as_f64()),
        Some(3200.0),
        "the key the device changed itself is what the device now holds"
    );
}

/// F4: `fresh` takes true, false, 1 and 0; anything else is a JSON validation error.
#[tokio::test]
async fn fresh_takes_true_false_one_and_zero_and_refuses_anything_else_as_json() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);
    for (query, reads) in [("fresh=0", 1), ("fresh=false", 1), ("fresh=1", 2), ("fresh=true", 3)] {
        let response = call(&router, "GET", &format!("{path}?{query}")).await;
        assert_eq!(response.status(), StatusCode::OK, "{query}");
        assert_eq!(fake.log().reads, reads, "{query}");
    }
    let response = call(&router, "GET", &format!("{path}?fresh=yes")).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(
        body.get("error").and_then(|v| v.as_str()),
        Some(canvas_proto::api::error_codes::VALIDATION)
    );
    assert_eq!(fake.log().reads, 3, "a refused ask reads nothing");
}

/// Opens a hub on the fake, reads once, and gates the next reads, so a test can queue asks
/// behind one that is open. Returns the hub, the id, the gate's permits and its step channel.
async fn gated_hub(
    fake: &FakePeripheral,
) -> (
    Arc<canvas_daemon::peripherals::PeripheralHub>,
    DeviceId,
    Arc<tokio::sync::Semaphore>,
    tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    use canvas_daemon::peripherals::{Peripheral, PeripheralHub};
    use canvas_proto::peripheral::{ReadProgress, ReadStage};
    let hub = Arc::new(PeripheralHub::new(vec![Box::new(fake.clone()) as Box<dyn Peripheral>]));
    let id = fake.id();
    hub.apply(&id, PeripheralAccess { reads: true, writes: false , extra: Default::default() }).await.unwrap();
    hub.read_fresh(&id).await.unwrap();
    assert_eq!(fake.log().reads, 1);
    let (reached_tx, reached_rx) = tokio::sync::mpsc::unbounded_channel();
    let go = Arc::new(tokio::sync::Semaphore::new(0));
    {
        let mut log = fake.0.lock().unwrap();
        log.stages = vec![ReadProgress::at(ReadStage::Reading)];
        log.gate = Some(common::StageGate { reached: reached_tx, go: go.clone() });
    }
    (hub, id, go, reached_rx)
}

/// #127: a Read again that arrives while a read is already open does not take that read's
/// result: the read began before the click, so it may not show what the mouse holds now. The
/// ask waits for the open read to end and then reads for itself.
#[tokio::test]
async fn a_fresh_read_asked_while_a_read_is_open_reads_again_because_that_one_started_before_the_click() {
    let fake = FakePeripheral::default();
    let (hub, id, go, mut reached_rx) = gated_hub(&fake).await;
    let first = {
        let (hub, id) = (hub.clone(), id.clone());
        tokio::spawn(async move { hub.read_fresh(&id).await })
    };
    next_step(&mut reached_rx, "the first fresh read is open").await;
    let second = {
        let (hub, id) = (hub.clone(), id.clone());
        tokio::spawn(async move { hub.read_fresh(&id).await })
    };
    // The second ask is queued behind the first one's lock.
    tokio::time::sleep(Duration::from_millis(200)).await;
    go.add_permits(10);
    ends(first, "the first").await.unwrap();
    ends(second, "the second").await.unwrap();
    assert_eq!(fake.log().reads, 3, "the initial read, the open one, and one that started after the click");
}

/// F5, kept: two asks queued behind one open read are one read, because it started after both
/// arrived.
#[tokio::test]
async fn two_fresh_reads_queued_behind_an_open_read_share_the_read_that_starts_after_them() {
    let fake = FakePeripheral::default();
    let (hub, id, go, mut reached_rx) = gated_hub(&fake).await;
    let first = {
        let (hub, id) = (hub.clone(), id.clone());
        tokio::spawn(async move { hub.read_fresh(&id).await })
    };
    next_step(&mut reached_rx, "the first fresh read is open").await;
    let mut queued = Vec::new();
    for _ in 0..2 {
        let (hub, id) = (hub.clone(), id.clone());
        queued.push(tokio::spawn(async move { hub.read_fresh(&id).await }));
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    go.add_permits(10);
    ends(first, "the first").await.unwrap();
    for ask in queued {
        ends(ask, "a queued ask").await.unwrap();
    }
    assert_eq!(fake.log().reads, 3, "the initial read, the open one, and one read for both queued asks");
}

/// A write that failed on the device may have gone part of the way: the kept values are stale.
#[tokio::test]
async fn a_write_that_failed_on_the_device_drops_the_kept_values() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);
    fake.0.lock().unwrap().fail_write = 1;
    let failed = call_with_body(
        &router,
        "PATCH",
        &path,
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = json(call(&router, "GET", &path).await).await;
    assert!(
        body.get("problem").and_then(|v| v.as_str()).is_some_and(|p| p.contains("not been read yet")),
        "nothing is kept after the failed write: {body}"
    );
    assert_eq!(fake.log().reads, 1, "the view open after it still reads nothing");
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 2, "Read again reads the device");
}

/// A write the adapter refuses before sending anything changed nothing: the values stand.
#[tokio::test]
async fn a_refused_write_keeps_the_values_and_the_next_get_reads_nothing() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);
    for body in [
        r#"{"dpi-stage-99":{"type":"number","value":1600}}"#,
        r#"{"profile":{"type":"choice","value":"2"}}"#,
        r#"{"dpi-stage-1":{"type":"number","value":99999999}}"#,
    ] {
        let refused = call_with_body(&router, "PATCH", &path, body).await;
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let detail = json(call(&router, "GET", &path).await).await;
    assert_eq!(fake.log().reads, 1, "nothing was read again");
    assert_eq!(detail.pointer("/values/dpi-stage-1/value").and_then(|v| v.as_f64()), Some(800.0));
}

/// `fresh` given twice is the JSON validation error, not axum's plain-text rejection.
#[tokio::test]
async fn fresh_given_twice_is_a_json_validation_error() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    let response = call(&router, "GET", &format!("{path}?fresh=1&fresh=0")).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(
        body.get("error").and_then(|v| v.as_str()),
        Some(canvas_proto::api::error_codes::VALIDATION)
    );
    assert_eq!(fake.log().reads, 1);
}

/// A fresh read that fails leaves previously read values kept with their original read time
/// (#1155): the read wrote nothing, and the failure is still reported in `problem`.
#[tokio::test]
async fn a_failed_read_drops_the_kept_values() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    let first = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    let read_at = first["read_at_ms"].as_u64().expect("a read time");
    assert_eq!(fake.log().reads, 1);
    fake.0.lock().unwrap().fail_read = 1;
    let (connects, disconnects) = (fake.log().connects, fake.log().disconnects);
    let failed = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    assert!(failed.get("problem").and_then(|v| v.as_str()).is_some(), "the failure is reported");
    assert_eq!(failed["read_at_ms"].as_u64(), Some(read_at), "kept read time survives");
    assert_eq!(fake.log().reads, 2);
    // #568: an Io failure closes the device, so the next read opens it again.
    assert_eq!(fake.log().disconnects, disconnects + 1, "an Io read failure closes the device");
    let again = json(call(&router, "GET", &path).await).await;
    assert_eq!(fake.log().reads, 2, "the plain GET still reads nothing");
    assert_eq!(again["read_at_ms"].as_u64(), Some(read_at), "kept values survive the failed read");
    let fresh = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    assert_eq!(fake.log().reads, 3, "Read again reads");
    assert_eq!(fresh.get("problem"), Some(&serde_json::Value::Null));
    assert_eq!(fake.log().connects, connects + 1, "the read after the failure opened the device again");
}


/// #127: the values kept from a read are served while the device is not open. This is what a
/// restart looks like: the file's values answer the first open before the adapter is connected.
#[tokio::test]
async fn kept_values_are_served_while_the_device_is_not_open() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":false}"#).await;
    call(&router, "GET", &format!("{}?fresh=true", path_of(&id))).await;
    assert_eq!(fake.log().reads, 1);
    fake.0.lock().unwrap().connected = false;
    let detail = json(call(&router, "GET", &path_of(&id)).await).await;
    assert_eq!(
        detail.get("values").and_then(|v| v.as_object()).map(|v| v.len()),
        Some(3),
        "the open is answered from the values, not the closed device"
    );
    assert_eq!(fake.log().reads, 1, "the view open reads nothing");
}

#[tokio::test]
async fn the_adapter_refuses_an_unknown_key_and_nothing_is_sent() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let access = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(access.status(), StatusCode::OK);

    let response = call_with_body(
        &router,
        "PATCH",
        &path_of(&id),
        r#"{"dpi-stage-99":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(fake.log().writes.is_empty(), "nothing reaches the device");
}

#[tokio::test]
async fn the_adapter_refuses_a_read_only_key_and_nothing_is_sent() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let access = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(access.status(), StatusCode::OK);

    let response = call_with_body(
        &router,
        "PATCH",
        &path_of(&id),
        r#"{"profile":{"type":"choice","value":"2"}}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(fake.log().writes.is_empty(), "nothing reaches the device");
}

#[tokio::test]
async fn turning_writes_off_turns_the_write_gate_off() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let on = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(on.status(), StatusCode::OK);
    assert!(fake.log().writes_enabled, "the gate is on");

    let off = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":false}"#,
    )
    .await;
    assert_eq!(off.status(), StatusCode::OK);
    assert!(!fake.log().writes_enabled, "the gate is off again");

    // And a write is refused now.
    let response = call_with_body(
        &router,
        "PATCH",
        &path_of(&id),
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(fake.log().writes.is_empty());
}

#[tokio::test]
async fn turning_reads_off_disconnects_the_device() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let on = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":false}"#,
    )
    .await;
    assert_eq!(on.status(), StatusCode::OK);
    let log = fake.log();
    assert!(log.connected, "the device is open");
    assert_eq!(log.connects, 1);

    let off = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":false,"writes":false}"#,
    )
    .await;
    assert_eq!(off.status(), StatusCode::OK);
    let log = fake.log();
    assert!(!log.connected, "the device is closed, so the vendor app can take it back");
    assert_eq!(log.disconnects, 1);
    assert!(!log.writes_enabled, "the write gate is off with it");
}

/// #684: a new device id over 256 bytes is refused with a 422 that names the limit, so a script
/// with the API token cannot grow `peripherals.json` past the daemon's read cap.
#[tokio::test]
async fn a_new_device_id_over_the_length_limit_is_refused() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake);
    let over = "a".repeat(257);
    let response = call_with_body(
        &router,
        "PUT",
        &access_path_of(&over),
        r#"{"reads":true,"writes":false}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert!(
        body.get("message").and_then(|m| m.as_str()).is_some_and(|m| m.contains("256")),
        "the refusal names the limit: {body}"
    );
    assert!(
        app.store.read().await.peripherals.peripherals.is_empty(),
        "a refused id is not stored"
    );

    // 256 bytes is the limit, so an id at the limit is stored.
    let at_limit = "a".repeat(256);
    let response = call_with_body(
        &router,
        "PUT",
        &access_path_of(&at_limit),
        r#"{"reads":true,"writes":false}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(app.store.read().await.peripherals.peripherals.len(), 1);
}

/// #684: an access of both off is what a device that is not saved already is, so the route stores
/// nothing for a new id.
#[tokio::test]
async fn an_access_of_both_off_stores_nothing_for_a_new_id() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake);
    let response = call_with_body(
        &router,
        "PUT",
        &access_path_of("never-turned-on"),
        r#"{"reads":false,"writes":false}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        app.store.read().await.peripherals.peripherals.is_empty(),
        "both off stores no entry; a missing id already means both off"
    );
}

/// #684: the access map stops at 128 devices. The 129th new id is refused with a 422 that names
/// the limit, and none of the first 128 is lost.
#[tokio::test]
async fn a_129th_new_device_is_refused_and_the_first_128_are_kept() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake);
    for index in 0..128 {
        let id = format!("script-device-{index:03}");
        let response = call_with_body(
            &router,
            "PUT",
            &access_path_of(&id),
            r#"{"reads":true,"writes":false}"#,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "storing device {index}");
    }
    assert_eq!(app.store.read().await.peripherals.peripherals.len(), 128);

    let response = call_with_body(
        &router,
        "PUT",
        &access_path_of("script-device-128"),
        r#"{"reads":true,"writes":false}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert!(
        body.get("message").and_then(|m| m.as_str()).is_some_and(|m| m.contains("128")),
        "the refusal names the limit: {body}"
    );
    assert_eq!(
        app.store.read().await.peripherals.peripherals.len(),
        128,
        "the refused 129th id is not stored and the first 128 stay"
    );
}

/// #684, existing data: a `peripherals.json` with 200 entries, one of them a 400-byte id, still
/// loads, and every entry in it can still be changed and switched off through the route. The
/// caps are for new ids only.
#[tokio::test]
async fn a_saved_file_over_the_caps_still_loads_and_every_entry_can_be_changed_and_switched_off() {
    let home = TempHome::new();
    let long_id = "x".repeat(400);
    let mut entries = serde_json::Map::new();
    for index in 0..199 {
        entries.insert(
            format!("saved-device-{index:03}"),
            serde_json::json!({"reads": true, "writes": false}),
        );
    }
    entries.insert(long_id.clone(), serde_json::json!({"reads": true, "writes": false}));
    let file = serde_json::json!({"schema_version": 1, "peripherals": entries});
    std::fs::write(home.path.join("peripherals.json"), serde_json::to_vec(&file).unwrap())
        .expect("the saved file is written");

    let fake = FakePeripheral::default();
    let (router, app, home) = build_in(fake, home.path.clone(), home);
    assert_eq!(
        app.store.read().await.peripherals.peripherals.len(),
        200,
        "an over-cap file still loads"
    );
    let ids: Vec<String> =
        app.store.read().await.peripherals.peripherals.keys().cloned().collect();

    // Every saved entry, the over-long id among them, can still be changed through the route.
    for id in &ids {
        let response = call_with_body(
            &router,
            "PUT",
            &access_path_of(id),
            r#"{"reads":true,"writes":true}"#,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "changing the saved device {id:?}");
    }
    assert_eq!(
        app.store.read().await.peripherals.access(&DeviceId(long_id.clone())),
        PeripheralAccess { reads: true, writes: true , extra: Default::default() },
        "the over-long saved id took the change"
    );

    // Every one can still be switched off, and a switch-off removes its entry.
    for id in &ids {
        let response = call_with_body(
            &router,
            "PUT",
            &access_path_of(id),
            r#"{"reads":false,"writes":false}"#,
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK, "switching off the saved device {id:?}");
    }
    assert!(
        app.store.read().await.peripherals.peripherals.is_empty(),
        "every switch-off removed its entry"
    );
    let reloaded = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(
        reloaded.peripherals.peripherals.is_empty(),
        "the file on disk holds the switched-off state"
    );
}

#[tokio::test]
async fn a_saved_access_with_writes_but_no_reads_does_not_open_the_device() {
    let fake = FakePeripheral::default();
    let home = TempHome::new();
    let id = fake.id().0.clone();
    // A hand-edited file: the writes are on, the reads are not.
    std::fs::write(
        home.path.join("peripherals.json"),
        format!(
            "{{\"schema_version\":1,\"peripherals\":{{\"{id}\":{{\"reads\":false,\"writes\":true}}}}}}"
        ),
    )
    .expect("the file is written");
    let (router, _app, _home) = build_in(fake.clone(), home.path.clone(), home);

    // The daemon reads it, and the inconsistent access keeps the write gate off.
    canvas_daemon::peripherals::apply_saved(&_app).await;
    assert!(!fake.log().writes_enabled, "writes without reads keep the gate off");

    // A write is refused, and the device is never opened.
    let response = call_with_body(
        &router,
        "PATCH",
        &path_of(&id),
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let log = fake.log();
    assert!(log.writes.is_empty(), "nothing reaches the device");
    assert_eq!(log.connects, 0, "the device is not opened");
}

#[tokio::test]
async fn an_unknown_peripheral_is_not_found() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let response = call(&router, "GET", &path_of("nope:0000:0000")).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_peripheral_routes_need_the_token() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    // The list, one device, its access and its read stage: none answers without the token.
    for path in [routes::PERIPHERALS.to_string(), path_of(&id), access_path_of(&id), read_path_of(&id)] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(&path)
                    .header("host", "127.0.0.1:9430")
                    .body(Body::empty())
                    .expect("the request builds"),
            )
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "GET {path} needs the token");
    }
}

/// An API that answers with what it was given, and records what it was asked for.
struct FakeApi {
    answers: BTreeMap<String, serde_json::Value>,
    default: serde_json::Value,
    calls: Mutex<Vec<(String, String, Option<String>)>>,
}

impl FakeApi {
    fn new(default: serde_json::Value) -> Self {
        Self { answers: BTreeMap::new(), default, calls: Mutex::new(Vec::new()) }
    }

    fn with(mut self, key: &str, answer: serde_json::Value) -> Self {
        self.answers.insert(key.to_string(), answer);
        self
    }
}

impl Api for FakeApi {
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<serde_json::Value, CliError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        // A write is answered with what was written, the way the daemon answers a PUT with
        // the access it saved.
        if let Some(text) = body {
            if method == "PUT" || method == "PATCH" {
                return Ok(serde_json::from_str(text).unwrap_or(serde_json::Value::Null));
            }
        }
        Ok(self
            .answers
            .get(&format!("{method} {path}"))
            .cloned()
            .unwrap_or_else(|| self.default.clone()))
    }
}

#[tokio::test]
async fn the_cli_prints_the_peripherals_and_the_detail() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();

    // The answers the daemon's own routes gave.
    let list = json(call(&router, "GET", routes::PERIPHERALS).await).await;
    let detail = json(call(&router, "GET", &path_of(&id)).await).await;

    let encoded = id.replace(':', "%3A");
    let api = FakeApi::new(serde_json::Value::Null)
        .with(&format!("GET {}", routes::PERIPHERALS), list)
        .with(&format!("GET {}/{encoded}", routes::PERIPHERALS), detail);

    let Output::Text(text) = canvas_daemon::cli::peripherals_list(&api, false)
        .expect("the list prints")
    else {
        panic!("the list is text");
    };
    println!("$ canvas-rgb peripherals list\n{text}");
    assert!(text.contains("Fake Mouse"), "{text}");
    assert!(text.contains(&id), "{text}");

    let Output::Text(text) = canvas_daemon::cli::peripherals_show(&api, &id, false, false)
        .expect("the detail prints")
    else {
        panic!("the detail is text");
    };
    println!("$ canvas-rgb peripherals show {id}\n{text}");
    assert!(text.contains("reads off"), "{text}");
    assert!(text.contains("Reads are off"), "{text}");
    assert!(text.contains("dpi-stage-1"), "{text}");

    // With reads on, the detail carries the device's own values.
    let access = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":true,"writes":false}"#,
    )
    .await;
    assert_eq!(access.status(), StatusCode::OK);
    // A read has to happen first; Read again (fresh) is the one that does it (#127).
    let detail = json(call(&router, "GET", &format!("{}?fresh=true", path_of(&id))).await).await;
    let api = FakeApi::new(serde_json::Value::Null)
        .with(&format!("GET {}/{encoded}", routes::PERIPHERALS), detail);
    let Output::Text(text) = canvas_daemon::cli::peripherals_show(&api, &id, false, false)
        .expect("the detail prints")
    else {
        panic!("the detail is text");
    };
    println!("$ canvas-rgb peripherals show {id}   (reads on)\n{text}");
    assert!(text.contains("reads on"), "{text}");
    assert!(text.contains("800"), "the device's own values are shown: {text}");
}

#[tokio::test]
async fn the_cli_access_command_asks_the_daemon_for_the_right_thing() {
    let id = "fake-peripheral:0001:0001";
    let api = FakeApi::new(serde_json::json!({"reads": false, "writes": false}));
    let Output::Text(text) =
        canvas_daemon::cli::peripherals_access(&api, id, Some(true), Some(true), false)
            .expect("the access prints")
    else {
        panic!("the access is text");
    };
    println!("$ canvas-rgb peripherals access {id} --reads on --writes on\n{text}");
    assert_eq!(text, format!("{id}: reads on, writes on\n"));
    let calls = api.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "PUT");
    assert_eq!(calls[0].1, format!("{}/{}/access", routes::PERIPHERALS, id.replace(':', "%3A")));
    let body: serde_json::Value =
        serde_json::from_str(calls[0].2.as_deref().expect("the body")).expect("the body is JSON");
    assert_eq!(body.get("reads").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(body.get("writes").and_then(|v| v.as_bool()), Some(true));
}

#[tokio::test]
async fn the_cli_access_command_keeps_the_other_flag_when_only_one_is_given() {
    let id = "fake-peripheral:0001:0001";
    let detail = serde_json::json!({"access": {"reads": true, "writes": false}});
    let api = FakeApi::new(serde_json::json!({"reads": false, "writes": false}))
        .with(&format!("GET {}/{}", routes::PERIPHERALS, id.replace(':', "%3A")), detail);
    let Output::Text(text) =
        canvas_daemon::cli::peripherals_access(&api, id, None, Some(true), false)
            .expect("the access prints")
    else {
        panic!("the access is text");
    };
    assert_eq!(text, format!("{id}: reads on, writes on\n"));
    let calls = api.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, "GET");
    assert_eq!(calls[1].0, "PUT");
    let body: serde_json::Value =
        serde_json::from_str(calls[1].2.as_deref().expect("the body")).expect("the body is JSON");
    assert_eq!(body.get("reads").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(body.get("writes").and_then(|v| v.as_bool()), Some(true));
}

#[tokio::test]
async fn the_cli_refuses_writes_without_reads() {
    let id = "fake-peripheral:0001:0001";
    let api = FakeApi::new(serde_json::json!({"reads": false, "writes": false}));
    let error = canvas_daemon::cli::peripherals_access(&api, id, Some(false), Some(true), false)
        .expect_err("writes without reads are refused");
    assert!(error.to_string().contains("reads"), "{error}");
    assert!(api.calls.lock().unwrap().is_empty(), "nothing is asked for");
}

/// An [`Api`] that drives the real axum router in-process (no listening socket, no hardware).
struct RouterApi {
    router: axum::Router,
    handle: tokio::runtime::Handle,
}

impl Api for RouterApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        let req = match body {
            Some(text) => request_with_body(method, path, text),
            None => request(method, path),
        };
        let router = self.router.clone();
        let response = tokio::task::block_in_place(|| {
            self.handle.block_on(async move { router.oneshot(req).await.expect("the router answers") })
        });
        let status = response.status().as_u16();
        let value = tokio::task::block_in_place(|| self.handle.block_on(json(response)));
        if status >= 400 {
            let message = value
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("request failed")
                .to_string();
            return Err(CliError::Api { status, message, body: Some(value) });
        }
        Ok(value)
    }
}

/// #831: drives the real daemon router with `displays`, `peripherals set|read` and `audio` CLI commands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cli_drives_the_real_router_for_displays_peripherals_and_audio() {
    let fake = FakePeripheral::default();
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::with_displays(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
        Box::new(canvas_daemon::displays::NoDisplays),
    )
    .with_peripherals(vec![
        Box::new(fake.clone()) as Box<dyn canvas_daemon::peripherals::Peripheral>
    ]);
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    let router = api::router(Arc::new(app));
    let cli_api = RouterApi { router, handle: tokio::runtime::Handle::current() };

    // Peripherals: read progress is idle, set refuses while writes are off, then succeeds after enabling.
    let id = fake.id().0.clone();
    let Output::Text(read_text) = canvas_daemon::cli::peripherals_read(&cli_api, &id, false).unwrap() else {
        panic!("expected text");
    };
    assert_eq!(read_text, format!("{id}: idle\n"));

    let set_args = canvas_daemon::cli::PeripheralSetArgs {
        id: id.clone(),
        props: vec!["dpi-stage-1=1600".to_string()],
    };
    let err = canvas_daemon::cli::peripherals_set(&cli_api, &set_args, false).unwrap_err();
    assert!(err.to_string().contains("Changes are off"), "{err}");

    canvas_daemon::cli::peripherals_access(&cli_api, &id, Some(true), Some(true), false).unwrap();
    let Output::Json(written) = canvas_daemon::cli::peripherals_set(&cli_api, &set_args, true).unwrap() else {
        panic!("expected json");
    };
    assert_eq!(written["dpi-stage-1"], serde_json::json!({ "type": "number", "value": 1600.0 }));

    // Displays: set, list, value, clear, delete. The API pre-configures the display (#913 keeps
    // that); the command line then changes the saved config, as it may for a listed display.
    let display_id = "test-disp:1";
    cli_api
        .call(
            "PUT",
            "/api/v1/displays/test-disp%3A1",
            Some(r#"{"device":"test-disp:1","source":{"kind":"api"},"unit":"celsius","decimals":1,"blink_above":null}"#),
        )
        .unwrap();
    let disp_args = canvas_daemon::cli::DisplaySetArgs {
        id: display_id.to_string(),
        source: Some("api".to_string()),
        unit: Some("celsius".to_string()),
        decimals: Some(0),
        blink_above: None,
    };
    canvas_daemon::cli::displays_set(&cli_api, &disp_args, false).unwrap();
    let Output::Text(list_text) = canvas_daemon::cli::displays_list(&cli_api, false).unwrap() else {
        panic!("expected text");
    };
    assert!(list_text.contains(display_id) && list_text.contains("api"), "{list_text}");

    let val_args = canvas_daemon::cli::DisplayValueArgs {
        id: display_id.to_string(),
        value: Some(42.0),
        clear: false,
    };
    let Output::Json(val_json) = canvas_daemon::cli::displays_value(&cli_api, &val_args, true).unwrap() else {
        panic!("expected json");
    };
    assert_eq!(val_json["value"], 42.0);
    canvas_daemon::cli::displays_delete(&cli_api, display_id, false).unwrap();

    // Audio: list, set default, test start/status/stop, expired status.
    let Output::Json(sources) = canvas_daemon::cli::audio_list(&cli_api, true).unwrap() else {
        panic!("expected json");
    };
    assert!(sources.get("endpoints").is_some());
    canvas_daemon::cli::audio_set(&cli_api, "default", false).unwrap();

    let Output::Json(lease_json) = canvas_daemon::cli::audio_test_start(
        &cli_api,
        &canvas_daemon::cli::AudioTestStartArgs { listen: false },
        true,
    )
    .unwrap() else {
        panic!("expected json");
    };
    let lease = lease_json["lease_id"].as_str().unwrap().to_string();
    let Output::Json(status_json) = canvas_daemon::cli::audio_test_status(&cli_api, &lease, true).unwrap() else {
        panic!("expected json");
    };
    assert!(status_json.get("status").is_some());
    canvas_daemon::cli::audio_test_stop(&cli_api, &lease, false).unwrap();
    let expired = canvas_daemon::cli::audio_test_status(&cli_api, &lease, false).unwrap_err();
    assert!(expired.to_string().contains("410"), "{expired}");
}


/// #566: an open pad whose input reports carry its battery shows it in the list, and a device
/// that is not open is never asked.
#[tokio::test]
async fn the_list_shows_the_battery_of_an_open_device_and_asks_no_closed_one() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    fake.0.lock().unwrap().battery = Some((Some(83), false));

    // Reads are off: the device is not open, so the list asks it nothing.
    let closed = json(call(&router, "GET", routes::PERIPHERALS).await).await;
    assert_eq!(closed.pointer("/peripherals/0/battery"), None, "{closed}");
    assert_eq!(fake.log().battery_reads, 0, "a closed device is not asked for its battery");

    reads_on(&router, &fake, false).await;
    let open = json(call(&router, "GET", routes::PERIPHERALS).await).await;
    assert_eq!(open.pointer("/peripherals/0/battery").and_then(|v| v.as_u64()), Some(83), "{open}");
    assert_eq!(open.pointer("/peripherals/0/charging"), Some(&serde_json::Value::Bool(false)), "{open}");
    assert_eq!(fake.log().reads, 0, "the battery comes from input reports, not a settings read");
}

/// What a person reads after a failed Read again says what happened and what to do, and carries
/// no error-type prefix.
#[tokio::test]
async fn a_failed_read_is_told_in_plain_words() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0;
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":false}"#).await;
    fake.0.lock().unwrap().fail_read = 1;
    let body = json(call(&router, "GET", &format!("{}?fresh=true", path_of(&id))).await).await;
    let problem = body.get("problem").and_then(|v| v.as_str()).unwrap_or_default();
    assert!(!problem.starts_with("io:") && !problem.starts_with("protocol:"), "{problem}");
    assert!(problem.contains("Read again"), "{problem}");
}

/// #572: the guards on the write path name the device a person knows and the switch to press.
/// Nothing in an answer is an internal id, a config field or a fragment of a sentence.
#[tokio::test]
async fn write_guards_and_a_missing_device_are_in_plain_words() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = fake.id().0.clone();
    let write = r#"{"dpi-stage-1":{"type":"number","value":1600}}"#;

    // Changes are off: the device's display name and the UI's Change switch, not `id`.
    let path = reads_on(&router, &fake, false).await;
    let response = call_with_body(&router, "PATCH", &path, write).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    let message = body.get("message").and_then(|m| m.as_str()).unwrap_or_default();
    assert_eq!(message, "Changes are off for Fake Mouse. Turn on Change first.");
    assert!(!message.contains(&id), "{message}");

    // The saved access itself: writes need reads, and the UI calls that switch Read.
    let response = call_with_body(
        &router,
        "PUT",
        &access_path_of(&id),
        r#"{"reads":false,"writes":true}"#,
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(
        body.get("message").and_then(|m| m.as_str()),
        Some("Changes need reads as well. Turn on Read first.")
    );

    // A device that is not in the enumeration: no id in the answer, on a read or a write. Its
    // saved access is on, so the write gate does not refuse before the missing device is found.
    let missing_id = "nope:0000:0000";
    let saved = call_with_body(
        &router,
        "PUT",
        &access_path_of(missing_id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let missing = path_of(missing_id);
    for response in [
        call(&router, "GET", &missing).await,
        call_with_body(&router, "PATCH", &missing, write).await,
    ] {
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = json(response).await;
        let message = body.get("message").and_then(|m| m.as_str()).unwrap_or_default();
        assert_eq!(
            message,
            "The device is no longer there. Connect it again, then pick it from the list."
        );
        assert!(!message.contains(missing_id), "{message}");
    }
}

/// A pad whose connection carries no settings: a plain GET already says why, offers no section,
/// and no read is sent to it, with reads on or off.
#[tokio::test]
async fn a_pad_over_bluetooth_says_why_on_a_plain_get_and_offers_no_settings() {
    use canvas_adapters::eightbitdo_ultimate2::{
        EightBitDoUltimate2, Personality, BLUETOOTH_NO_SETTINGS,
    };
    let pad = canvas_adapters::fake_pad::FakePad::with_image(
        canvas_adapters::fake_pad::ring_fixture_image(),
        Personality::Bluetooth,
    );
    let adapter = EightBitDoUltimate2::with_opener(Arc::new(pad.clone()));
    let id = adapter.device_id().0;
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(
        App::with_displays(
            store,
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
            Box::new(canvas_daemon::displays::NoDisplays),
        )
        .with_peripherals(vec![Box::new(adapter) as Box<dyn canvas_daemon::peripherals::Peripheral>]),
    );
    let router = api::router(app);
    for reads in [false, true] {
        if reads {
            let access = r#"{"reads":true,"writes":true}"#;
            let put = call_with_body(&router, "PUT", &access_path_of(&id), access).await;
            assert_eq!(put.status(), StatusCode::OK);
        }
        for path in [path_of(&id), format!("{}?fresh=true", path_of(&id))] {
            let body = json(call(&router, "GET", &path).await).await;
            assert_eq!(body["problem"], BLUETOOTH_NO_SETTINGS, "reads={reads} {path}");
            assert_eq!(body["schema"]["sections"], serde_json::json!([]));
        }
    }
    assert!(pad.sent_reports().is_empty(), "nothing is sent to the pad");
}

/// The app and the id of a fake pad on the receiver, so a write can be tested on the route.
fn build_pad(pad: FakePad) -> (axum::Router, TempHome, String) {
    use canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2;

    let id = EightBitDoUltimate2::new().device_id().0;
    let home = TempHome::new();
    (build_pad_in(pad, &home), home, id)
}

/// [`build_pad`] on a home that holds an earlier run's files.
fn build_pad_in(pad: FakePad, home: &TempHome) -> axum::Router {
    use canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2;

    let adapter = EightBitDoUltimate2::with_opener(Arc::new(pad));
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(
        App::with_displays(
            store,
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
            Box::new(canvas_daemon::displays::NoDisplays),
        )
        .with_peripherals(vec![Box::new(adapter) as Box<dyn canvas_daemon::peripherals::Peripheral>]),
    );
    api::router(app)
}

/// Opens a pad on the receiver and reads it once, so a write has a profile to plan from.
async fn open_and_read_pad(router: &axum::Router, id: &str) -> String {
    let access = call_with_body(
        router,
        "PUT",
        &access_path_of(id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(access.status(), StatusCode::OK);
    let path = path_of(id);
    call(router, "GET", &format!("{path}?fresh=true")).await;
    path
}

const PADDLE_WRITE: &str = r#"{"profile-3-paddle-1":{"type":"choice","value":"a"}}"#;
const MOUSE_WRITE: &str = r#"{"dpi-stage-1":{"type":"number","value":1600}}"#;
const MOUSE_REFUSAL: &str = "The mouse did not take the change. Check that it is connected, then try again.";

/// #572: a link failure during a write has to say the change may be only partly applied, for
/// both devices. The fake mouse's I/O failure is the X6's shape; the silent pad commit is the
/// 8BitDo's. Neither answer may turn the person's sentence into "the device stopped answering".
#[tokio::test]
async fn a_partly_applied_write_says_so_in_the_http_answer_for_both_devices() {
    // Mouse: the I/O error has no sentence of its own, so the route adds the warning.
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    fake.0.lock().unwrap().fail_write = 1;
    let response = call_with_body(&router, "PATCH", &path, MOUSE_WRITE).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = json(response).await;
    let words = body.get("message").and_then(|m| m.as_str()).unwrap_or_default();
    assert!(words.contains("change may be incomplete"), "{words}");
    assert!(words.contains("Press Read again"), "{words}");
    assert!(!words.starts_with("io:"), "{words}");

    // Pad: the adapter's own sentence survives the write path intact.
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::{ring_fixture_image, FakePad};
    let pad = FakePad::with_image(ring_fixture_image(), Personality::XInput);
    let (router, _home, id) = build_pad(pad.clone());
    let path = open_and_read_pad(&router, &id).await;
    pad.silence_commits();
    let response = call_with_body(&router, "PATCH", &path, PADDLE_WRITE).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = json(response).await;
    let words = body.get("message").and_then(|m| m.as_str()).unwrap_or_default();
    assert_eq!(
        words,
        "The change may be only partly on the controller. Press Read again to see what it holds."
    );
}

/// #572: a refusal written for the person keeps its exact words on the HTTP answer, on both
/// adapters. The pad's "did not take the change" used to be swallowed by the Io wrapper.
#[tokio::test]
async fn a_refused_write_is_in_plain_words_on_the_http_answer_for_both_devices() {
    // Mouse: the adapter's refusal is already a person-written Protocol error.
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    fake.0.lock().unwrap().write_refusal = Some(MOUSE_REFUSAL.to_string());
    let response = call_with_body(&router, "PATCH", &path, MOUSE_WRITE).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(body.get("message").and_then(|m| m.as_str()), Some(MOUSE_REFUSAL));

    // Pad: a report the pad will not take produces the adapter's "did not take the change".
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::{ring_fixture_image, FakePad};
    let pad = FakePad::with_image(ring_fixture_image(), Personality::XInput);
    let (router, _home, id) = build_pad(pad.clone());
    let path = open_and_read_pad(&router, &id).await;
    pad.refuse_next_report();
    let response = call_with_body(&router, "PATCH", &path, PADDLE_WRITE).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = json(response).await;
    assert_eq!(
        body.get("message").and_then(|m| m.as_str()),
        Some("The controller did not take the change. Check that it is connected, then try again.")
    );
}

/// #572: one text for a gone device, with its name when the caller knows it.
#[tokio::test]
async fn a_missing_device_is_named_on_one_sentence() {
    let fake = FakePeripheral::default();
    let (router, _app, _home) = build(fake.clone());
    let id = "nope:0000:0000";
    let saved = call_with_body(
        &router,
        "PUT",
        &access_path_of(id),
        r#"{"reads":true,"writes":true}"#,
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    for response in [
        call(&router, "GET", &path_of(id)).await,
        call_with_body(&router, "PATCH", &path_of(id), MOUSE_WRITE).await,
    ] {
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = json(response).await;
        assert_eq!(
            body.get("message").and_then(|m| m.as_str()),
            Some("The device is no longer there. Connect it again, then pick it from the list.")
        );
    }
}

/// A-185: a failed access toggle leaves the kept readings, and they go only once the device
/// really closes. The writes gate follows the saved access at once.
#[tokio::test]
async fn a_failed_disconnect_keeps_the_kept_values_and_closes_the_writes_gate() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert!(app.peripherals.kept(&fake.id()).is_some(), "a read is kept");

    fake.0.lock().unwrap().fail_disconnect = 1;
    let failed = call_with_body(
        &router,
        "PUT",
        &access_path_of(&fake.id().0),
        r#"{"reads":false,"writes":false}"#,
    )
    .await;
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let log = fake.log();
    assert!(log.connected, "the device did not close, so it still reads as open");
    assert!(!log.writes_enabled, "changes are off from now on, whatever the device answers");
    assert!(app.peripherals.kept(&fake.id()).is_some(), "the kept readings survived a failed close");

    // The next toggle still counts as a change, so it forgets the readings.
    let off = call_with_body(
        &router,
        "PUT",
        &access_path_of(&fake.id().0),
        r#"{"reads":false,"writes":false}"#,
    )
    .await;
    assert_eq!(off.status(), StatusCode::OK);
    let log = fake.log();
    assert!(!log.connected, "the device really closed");
    assert!(!log.writes_enabled);
    assert!(app.peripherals.kept(&fake.id()).is_none(), "a real close forgets the kept readings");
}

/// A-185: a failed open keeps the kept readings too; the next toggle opens the device and then
/// forgets them.
#[tokio::test]
async fn a_failed_connect_keeps_the_kept_values_and_the_gate_follows_the_access() {
    let fake = FakePeripheral::default();
    let home = TempHome::new();
    let id = fake.id().0.clone();
    let file = serde_json::json!({
        "format": 1,
        "devices": {
            id.clone(): {
                "adapter": "fake-peripheral",
                "read_at_ms": 1_700_000_000_000u64,
                "values": fake.log().values,
            }
        }
    });
    std::fs::write(home.path.join("peripheral-values.json"), serde_json::to_vec(&file).unwrap())
        .expect("the kept values file is written");
    let hub = canvas_daemon::peripherals::PeripheralHub::with_home(
        vec![Box::new(fake.clone()) as Box<dyn canvas_daemon::peripherals::Peripheral>],
        home.path.clone(),
    );
    hub.apply(&fake.id(), PeripheralAccess { reads: false, writes: false , extra: Default::default() }).await.unwrap();
    assert!(hub.kept(&fake.id()).is_some(), "the file's kept values are loaded");

    fake.0.lock().unwrap().fail_connect = 1;
    let failed = hub.apply(&fake.id(), PeripheralAccess { reads: true, writes: true , extra: Default::default() }).await;
    assert!(failed.is_err(), "the device refused to open");
    let log = fake.log();
    assert!(!log.connected);
    assert!(log.writes_enabled, "a later read opens the device, and changes are on for it");
    assert!(hub.kept(&fake.id()).is_some(), "the kept readings survived a failed open");

    hub.apply(&fake.id(), PeripheralAccess { reads: true, writes: true , extra: Default::default() }).await.unwrap();
    let log = fake.log();
    assert!(log.connected, "the next toggle really opened the device");
    assert!(log.writes_enabled);
    assert!(hub.kept(&fake.id()).is_none(), "a real open forgets the kept readings");
}

/// A device that refused to open and was opened by a later read still loses its kept readings
/// when reading is turned off.
#[tokio::test]
async fn turning_reads_off_forgets_what_a_later_read_brought_in() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    let access = access_path_of(&fake.id().0);
    let off = r#"{"reads":false,"writes":false}"#;
    assert_eq!(call_with_body(&router, "PUT", &access, off).await.status(), StatusCode::OK);

    fake.0.lock().unwrap().fail_connect = 1;
    let on = r#"{"reads":true,"writes":false}"#;
    let refused = call_with_body(&router, "PUT", &access, on).await;
    assert_eq!(refused.status(), StatusCode::INTERNAL_SERVER_ERROR);
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert!(app.peripherals.kept(&fake.id()).is_some(), "the later read opened the device");

    assert_eq!(call_with_body(&router, "PUT", &access, off).await.status(), StatusCode::OK);
    assert!(app.peripherals.kept(&fake.id()).is_none(), "the readings went with the switch");
}

/// A-204: a client that leaves while the mouse write is still going does not lose the kept
/// values, and the next write waits for the first one to finish.
#[tokio::test]
async fn a_dropped_write_keeps_the_kept_values_and_the_next_write_waits() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    call(&router, "GET", &format!("{path}?fresh=true")).await;
    assert_eq!(fake.log().reads, 1);

    let (reached_tx, mut reached_rx) = tokio::sync::mpsc::unbounded_channel();
    let go = Arc::new(tokio::sync::Semaphore::new(0));
    fake.0.lock().unwrap().write_gate =
        Some(common::StageGate { reached: reached_tx, go: go.clone() });
    let first = tokio::spawn({
        let router = router.clone();
        let path = path.clone();
        async move {
            call_with_body(
                &router,
                "PATCH",
                &path,
                r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
            )
            .await
        }
    });
    next_step(&mut reached_rx, "the first write reached the device").await;
    first.abort();
    assert!(first.await.is_err(), "the first request's client left");

    // The next write runs normally once it gets its turn; the first device write is still held.
    fake.0.lock().unwrap().write_gate = None;
    let before = fake.log().writes.len();
    let second = tokio::spawn({
        let router = router.clone();
        let path = path.clone();
        async move {
            call_with_body(
                &router,
                "PATCH",
                &path,
                r#"{"dpi-stage-2":{"type":"number","value":3200}}"#,
            )
            .await
        }
    });
    for _ in 0..256 {
        tokio::task::yield_now().await;
    }
    assert!(!second.is_finished(), "the second write waited for the first");
    assert_eq!(fake.log().writes.len(), before, "the second write waited for the first");

    go.add_permits(1);
    let response = ends(second, "the second write").await;
    assert_eq!(response.status(), StatusCode::OK);
    let kept = app.peripherals.kept(&fake.id()).expect("kept values after the writes");
    assert_eq!(
        kept.get("dpi-stage-1"),
        Some(&PropValue::Number(1600.0)),
        "the dropped write's value is remembered: {kept:?}"
    );
    assert_eq!(
        kept.get("dpi-stage-2"),
        Some(&PropValue::Number(3200.0)),
        "the second write's value is remembered too: {kept:?}"
    );
}

/// A fake pad over Bluetooth in a hub, not opened yet.
fn unopened_bluetooth_pad() -> (FakePad, canvas_daemon::peripherals::PeripheralHub, DeviceId) {
    use canvas_adapters::eightbitdo_ultimate2::{EightBitDoUltimate2, Personality};
    use canvas_adapters::fake_pad::{ble_capture, ring_fixture_image};

    let pad = FakePad::with_image(ring_fixture_image(), Personality::Bluetooth);
    pad.send_gamepad(&ble_capture::REST);
    let adapter = EightBitDoUltimate2::with_opener(Arc::new(pad.clone()));
    let id = adapter.device_id();
    (pad, canvas_daemon::peripherals::PeripheralHub::new(vec![Box::new(adapter)]), id)
}

fn read_access() -> PeripheralAccess {
    PeripheralAccess { reads: true, writes: false, extra: Default::default() }
}

/// A fake pad over Bluetooth in a hub, open and showing its battery.
async fn bluetooth_pad_in_a_hub() -> (FakePad, canvas_daemon::peripherals::PeripheralHub, DeviceId) {
    let (pad, hub, id) = unopened_bluetooth_pad();
    hub.apply(&id, read_access()).await.unwrap();
    assert_eq!(list(&hub).await.and_then(|p| p.battery), Some(90));
    (pad, hub, id)
}

async fn list(hub: &canvas_daemon::peripherals::PeripheralHub) -> Option<canvas_proto::peripheral::PeripheralInfo> {
    let found = hub.discover_now().await;
    hub.with_batteries(found).await.into_iter().next()
}

/// #1088: the pad sleeps and wakes. The list finds it again with its battery.
#[tokio::test]
async fn a_pad_that_drops_over_bluetooth_is_listed_with_its_battery_when_it_returns_1088() {
    let (pad, hub, _id) = bluetooth_pad_in_a_hub().await;
    pad.drop_link();
    list(&hub).await;
    pad.set_listed(false);
    for _ in 0..3 {
        assert!(list(&hub).await.is_none());
    }
    assert_eq!(pad.gamepad_opens(), 1, "an absent pad is not opened");
    pad.set_listed(true);
    let back = list(&hub).await.expect("the pad is listed");
    assert_eq!(back.battery, Some(90));
    assert!(back.connected);
    assert_eq!(pad.gamepad_opens(), 2);
}

/// #1088: a list taken while the pad stays listed but dead recovers on a later list.
#[tokio::test]
async fn a_pad_still_listed_after_its_handle_died_is_opened_again_1088() {
    let (pad, hub, _id) = bluetooth_pad_in_a_hub().await;
    pad.drop_link();
    let dead = list(&hub).await.expect("the pad is listed");
    assert!(!dead.connected, "the list that finds the handle dead says so");
    let again = list(&hub).await.expect("the pad is listed");
    assert_eq!(again.battery, Some(90));
}

/// #1088: the pad is off when the app starts and turned on later.
#[tokio::test]
async fn a_pad_that_was_off_at_the_start_is_opened_when_it_appears_1088() {
    let (pad, hub, id) = unopened_bluetooth_pad();
    pad.set_listed(false);
    assert!(hub.apply(&id, read_access()).await.is_err(), "an absent pad does not open");
    assert!(list(&hub).await.is_none());
    pad.set_listed(true);
    let on = list(&hub).await.expect("the pad is listed");
    assert_eq!(on.battery, Some(90));
    assert!(on.connected);
}

/// #1088: reads turned off and on again while the pad is off still count when it appears.
#[tokio::test]
async fn a_pad_allowed_again_while_it_is_off_is_opened_when_it_appears_1088() {
    let (pad, hub, id) = unopened_bluetooth_pad();
    pad.set_listed(false);
    assert!(hub.apply(&id, read_access()).await.is_err());
    hub.apply(&id, PeripheralAccess::default()).await.unwrap();
    assert!(hub.apply(&id, read_access()).await.is_err());
    pad.set_listed(true);
    assert_eq!(list(&hub).await.and_then(|p| p.battery), Some(90));
}

/// #1088: a pad that does not open is not tried again on every list.
#[tokio::test]
async fn a_pad_that_does_not_open_is_left_alone_for_a_while_1088() {
    let (pad, hub, id) = unopened_bluetooth_pad();
    pad.refuse_open("held by another program");
    assert!(hub.apply(&id, read_access()).await.is_err());
    assert_eq!(list(&hub).await.and_then(|p| p.battery), None);
    pad.allow_open();
    assert_eq!(list(&hub).await.and_then(|p| p.battery), None, "too soon for another try");
    assert_eq!(pad.gamepad_opens(), 0);

    let hub = hub.with_reopen_after(std::time::Duration::ZERO);
    assert_eq!(list(&hub).await.and_then(|p| p.battery), Some(90), "the wait is over");
}

/// #1088: a device nobody allowed is never opened by the list.
#[tokio::test]
async fn a_pad_nobody_allowed_is_never_opened_by_the_list_1088() {
    let (pad, hub, _id) = unopened_bluetooth_pad();
    list(&hub).await;
    assert_eq!(pad.gamepad_opens(), 0);
}

/// #1088: with reads turned off the list never opens the pad, also after a drop.
#[tokio::test]
async fn a_dropped_pad_with_reads_off_is_never_opened_by_the_list_1088() {
    let (pad, hub, id) = bluetooth_pad_in_a_hub().await;
    pad.drop_link();
    list(&hub).await;
    hub.apply(&id, PeripheralAccess::default()).await.unwrap();
    for _ in 0..3 {
        assert_eq!(list(&hub).await.and_then(|p| p.battery), None);
    }
    assert_eq!(pad.gamepad_opens(), 1);
}

/// #1089: a pad with no saved profile. The page's plain GET and Read again both say so with no
/// controls, nothing is kept in the file, and a profile saved later is found by Read again.
#[tokio::test]
async fn a_pad_with_no_saved_profile_says_so_until_read_again_finds_one_1089() {
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::{blank_profile_image, real_profile_capture};

    let pad = FakePad::with_image(blank_profile_image(), Personality::XInput);
    let (router, home, id) = build_pad(pad.clone());
    let access = r#"{"reads":true,"writes":true}"#;
    let put = call_with_body(&router, "PUT", &access_path_of(&id), access).await;
    assert_eq!(put.status(), StatusCode::OK);
    let words = "This controller has no saved profile for the mode it is in (DInput), so there are no settings to show and its ring lights cannot be set.";
    for path in [format!("{}?fresh=true", path_of(&id)), path_of(&id), format!("{}?fresh=true", path_of(&id))] {
        let body = json(call(&router, "GET", &path).await).await;
        assert_eq!(body["problem"], words, "{path}");
        assert_eq!(body["schema"]["sections"], serde_json::json!([]), "{path}");
        assert_eq!(body["values"], serde_json::json!({}), "{path}");
    }
    let file = std::fs::read_to_string(home.path.join("peripheral-values.json")).unwrap_or_default();
    assert!(!file.contains("active-profile"), "{file}");
    assert_eq!(pad.non_read_reports(), 0, "nothing is written");

    // Silent when asked again: the answer is that, and not the old one.
    pad.go_silent_after(0);
    let body = json(call(&router, "GET", &format!("{}?fresh=true", path_of(&id))).await).await;
    let problem = body["problem"].as_str().unwrap();
    assert!(!problem.contains("no saved profile"), "{problem}");
    pad.go_silent_after(usize::MAX);

    pad.set_image(real_profile_capture().image);
    let body = json(call(&router, "GET", &format!("{}?fresh=true", path_of(&id))).await).await;
    assert_eq!(body["problem"], serde_json::Value::Null);
    assert_eq!(body["values"]["active-profile"]["value"], "1");
    assert_ne!(body["schema"]["sections"], serde_json::json!([]));
}

/// A person who has been away long enough for a background read.
struct Away;

impl canvas_daemon::peripherals::InputIdle for Away {
    fn idle_for(&self) -> std::time::Duration {
        std::time::Duration::from_secs(3600)
    }
}

/// #1089: the background read finds the blank profile once, warns about nothing and does not
/// come back for it.
#[tokio::test]
async fn the_background_read_of_a_blank_pad_is_quiet_and_not_repeated_1089() {
    use canvas_adapters::eightbitdo_ultimate2::{EightBitDoUltimate2, Personality};
    use canvas_adapters::fake_pad::blank_profile_image;

    let pad = FakePad::with_image(blank_profile_image(), Personality::XInput);
    let adapter = EightBitDoUltimate2::with_opener(Arc::new(pad.clone()));
    let id = adapter.device_id();
    let hub = canvas_daemon::peripherals::PeripheralHub::with_idle(vec![Box::new(adapter)], Arc::new(Away))
        .with_backoff_base(std::time::Duration::ZERO);
    hub.apply(&id, read_access()).await.unwrap();
    let logs = Logs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(logs.clone())
        .with_max_level(tracing::Level::WARN)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let ids = [id.clone()];
    hub.refresh_idle(&ids).await;
    let first = pad.sent_reports().len();
    for _ in 0..3 {
        hub.refresh_idle(&ids).await;
    }
    assert_eq!(first, 36, "one read finds it");
    assert!(hub.kept(&id).is_none(), "nothing of a blank image is kept");
    assert_eq!(pad.sent_reports().len(), first, "a blank pad is not read again and again");
    assert_eq!(logs.text(), "");
    assert!(!hub.backed_off(&id));
}

#[derive(Clone, Default)]
struct Logs(Arc<std::sync::Mutex<Vec<u8>>>);

impl Logs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logs {
    type Writer = Logs;
    fn make_writer(&'a self) -> Logs {
        self.clone()
    }
}

/// #1155: unplugging a device (missing from enumeration) keeps its values and original read time,
/// keeps it listed as not connected, and survives a restart. Turning reads off drops them.
#[tokio::test]
async fn an_absent_device_keeps_its_values_and_stays_listed_until_reads_turn_off() {
    use canvas_adapters::eightbitdo_ultimate2::{EightBitDoUltimate2, Personality};
    use canvas_adapters::fake_pad::ring_fixture_image;

    let pad = FakePad::with_image(ring_fixture_image(), Personality::XInput);
    let adapter = EightBitDoUltimate2::with_opener(Arc::new(pad.clone()));
    let id = adapter.device_id().0;
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(
        App::with_displays(
            store,
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
            Box::new(canvas_daemon::displays::NoDisplays),
        )
        .with_peripherals(vec![Box::new(adapter) as Box<dyn canvas_daemon::peripherals::Peripheral>]),
    );
    let router = api::router(app.clone());
    let path = open_and_read_pad(&router, &id).await;
    let first = json(call(&router, "GET", &path).await).await;
    let read_at = first["read_at_ms"].as_u64().expect("a read time");
    assert_eq!(first["values"]["active-profile"]["value"], "3");
    assert_eq!(first["read_from"], "receiver_or_cable");

    // Switch to Bluetooth: even before the discovery cache expires, a write sends nothing.
    pad.set_personality(Personality::Bluetooth);
    let sent_before_bt_write = pad.sent_reports().len();
    let early_write = call_with_body(
        &router,
        "PATCH",
        &path,
        r#"{"profile-3-paddle-1":{"type":"choice","value":"a"}}"#,
    )
    .await;
    assert_eq!(early_write.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(pad.sent_reports().len(), sent_before_bt_write, "nothing sent over Bluetooth (warm cache)");

    // After the discovery cache refreshes, detail shows Bluetooth with kept values intact.
    app.peripherals.discover_now().await;
    let bt_detail = json(call(&router, "GET", &path).await).await;
    assert_eq!(bt_detail["info"]["connection"], "bluetooth");
    assert_eq!(bt_detail["read_at_ms"].as_u64(), Some(read_at));
    assert_eq!(bt_detail["read_from"], "receiver_or_cable");
    assert_eq!(bt_detail["values"]["active-profile"]["value"], "3");
    assert_ne!(bt_detail["schema"]["sections"], serde_json::json!([]));
    assert!(
        bt_detail["problem"].as_str().is_some_and(|p| p.contains("Over Bluetooth")),
        "{bt_detail}"
    );
    let write_res = call_with_body(
        &router,
        "PATCH",
        &path,
        r#"{"profile-3-paddle-1":{"type":"choice","value":"a"}}"#,
    )
    .await;
    assert_eq!(write_res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(pad.sent_reports().len(), sent_before_bt_write, "nothing sent over Bluetooth");

    // Unplug the pad: the adapter lists nothing, yet the device stays listed as not connected.
    pad.set_listed(false);
    app.peripherals.discover_now().await;
    let list = json(call(&router, "GET", routes::PERIPHERALS).await).await;
    let rows = list["peripherals"].as_array().expect("peripherals array");
    let row = rows
        .iter()
        .find(|r| r["id"] == id)
        .expect("a device with kept values stays listed when unplugged");
    assert_eq!(row["connected"], false);

    let detail = json(call(&router, "GET", &path).await).await;
    assert_eq!(detail["read_at_ms"].as_u64(), Some(read_at));
    assert_eq!(detail["read_from"], "receiver_or_cable");
    assert_eq!(detail["values"]["active-profile"]["value"], "3");

    // CLI shows connection state, read_from, and the capability table.
    let Output::Text(list_text) = canvas_daemon::cli::peripherals_list(&FakeApi::new(list.clone()), false).unwrap() else {
        panic!("expected text");
    };
    assert!(list_text.contains("Not connected"), "{list_text}");
    let Output::Text(show_text) = canvas_daemon::cli::peripherals_show(&FakeApi::new(detail.clone()), &id, false, false).unwrap() else {
        panic!("expected text");
    };
    assert!(show_text.contains("Not connected"), "{show_text}");
    assert!(show_text.contains("2.4G receiver or cable"), "{show_text}");
    assert!(show_text.contains("What each connection can do"), "{show_text}");
    assert!(show_text.contains("Not tried"), "{show_text}");
    assert!(show_text.contains("Rough level"), "{show_text}");
    assert!(show_text.contains("Exact"), "{show_text}");
    assert!(show_text.contains("RGB rings"), "{show_text}");
    assert!(show_text.contains("DirectInput mode"), "{show_text}");
    assert!(!show_text.contains("2.4G receiver (no controller)"), "{show_text}");
    assert!(
        !show_text.lines().any(|l| l.trim_start().starts_with("2.4G receiver ") && !l.contains("or cable")),
        "idle receiver row is left out of the controller table:\n{show_text}"
    );

    // Restart the daemon on the same home while the pad is still unplugged: kept values survive.
    drop(router);
    let pad2 = FakePad::with_image(ring_fixture_image(), Personality::XInput);
    pad2.set_listed(false);
    let adapter2 = EightBitDoUltimate2::with_opener(Arc::new(pad2));
    let store2 = canvas_daemon::storage::Store::load_from(&home.path);
    let (tx2, _rx2) = tokio::sync::mpsc::unbounded_channel();
    let app2 = Arc::new(
        App::with_displays(
            store2,
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx2,
            Box::new(canvas_daemon::displays::NoDisplays),
        )
        .with_peripherals(vec![Box::new(adapter2) as Box<dyn canvas_daemon::peripherals::Peripheral>]),
    );
    let router2 = api::router(app2);
    let restarted = json(call(&router2, "GET", &path).await).await;
    assert_eq!(restarted["info"]["connected"], false);
    assert_eq!(restarted["read_at_ms"].as_u64(), Some(read_at));
    assert_eq!(restarted["read_from"], "receiver_or_cable");
    assert_eq!(restarted["values"]["active-profile"]["value"], "3");

    // Turn reads off: kept values are dropped.
    call_with_body(&router2, "PUT", &access_path_of(&id), r#"{"reads":false,"writes":false}"#).await;
    let after_off = json(call(&router2, "GET", routes::PERIPHERALS).await).await;
    assert!(
        after_off["peripherals"].as_array().unwrap().iter().all(|r| r["id"] != id),
        "turning reads off drops the kept offline entry"
    );
}

/// #1155: a transient read failure (sleep or unplug) keeps the previously read values and their
/// original read time.
#[tokio::test]
async fn a_transient_read_failure_keeps_values_and_read_time() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, false).await;
    let first = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    let read_at = first["read_at_ms"].as_u64().expect("a read time");

    fake.0.lock().unwrap().fail_read = 1;
    let failed = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    assert!(failed["problem"].as_str().is_some(), "the failure is reported");
    assert_eq!(failed["read_at_ms"].as_u64(), Some(read_at));
    assert_eq!(failed["values"]["dpi-stage-1"]["value"], 800.0);

    let (kept_props, kept_at) = app.peripherals.kept_stamped(&fake.id()).expect("values are kept");
    assert_eq!(kept_at, read_at);
    assert!(kept_props.contains_key("dpi-stage-1"));
}

/// #1155: a write attempt while disconnected must not drop kept values before connect fails.
#[tokio::test]
async fn a_write_while_disconnected_keeps_values() {
    let fake = FakePeripheral::default();
    let (router, app, _home) = build(fake.clone());
    let path = reads_on(&router, &fake, true).await;
    let first = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    let read_at = first["read_at_ms"].as_u64().expect("a read time");

    // Simulate unplug/sleep: adapter disconnects and refuses reconnect.
    fake.0.lock().unwrap().connected = false;
    fake.0.lock().unwrap().fail_connect = 1;
    let res = call_with_body(
        &router,
        "PATCH",
        &path,
        r#"{"dpi-stage-1":{"type":"number","value":1600}}"#,
    )
    .await;
    assert_ne!(res.status(), StatusCode::OK);
    let (_, kept_at) = app
        .peripherals
        .kept_stamped(&fake.id())
        .expect("kept values survive a failed reconnect on write");
    assert_eq!(kept_at, read_at);
}

/// #1172: POST /api/v1/peripherals/{id}/profile checks access, supports dry_run, saves a backup,
/// creates the first profile, and refuses a second create or a Bluetooth pad.
#[tokio::test]
async fn create_profile_route_enforces_access_dry_run_backup_and_bluetooth() {
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad;

    // Mode 1 (DInput), the blank pad a cable found (#1205 part 2: a first profile can be written
    // to it, into its own store).
    let pad = fake_pad::FakePad::with_image(fake_pad::blank_profile_image(), Personality::XInput);
    let (router, home, id) = build_pad(pad.clone());
    let profile_path = format!("{}/profile", path_of(&id));

    // Refused with writes off.
    let res = call_with_body(&router, "POST", &profile_path, r#"{"dry_run":false}"#).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(pad.report_counts().1, 0);

    // Turn reads and writes on.
    let put = call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":true}"#).await;
    assert_eq!(put.status(), StatusCode::OK);

    // Dry run checks without writing backup or pad.
    let dry = call_with_body(&router, "POST", &profile_path, r#"{"dry_run":true}"#).await;
    assert_eq!(dry.status(), StatusCode::OK);
    let dry_json = json(dry).await;
    assert_eq!(dry_json["created"], false);
    assert_eq!(dry_json["mode"], "DInput");
    assert_eq!(pad.report_counts().1, 0);
    assert!(!home.path.join("peripheral-backups").exists());

    // Bluetooth is refused with zero write chunks.
    pad.set_personality(Personality::Bluetooth);
    let _ = call(&router, "GET", routes::PERIPHERALS).await;
    let bt = call_with_body(&router, "POST", &profile_path, r#"{"dry_run":false}"#).await;
    assert_eq!(bt.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(pad.report_counts().1, 0);

    // Switch back to XInput and create the profile.
    pad.set_personality(Personality::XInput);
    let created = call_with_body(&router, "POST", &profile_path, r#"{}"#).await;
    assert_eq!(created.status(), StatusCode::OK);
    let created_json = json(created).await;
    assert_eq!(created_json["created"], true);
    assert_eq!(created_json["mode"], "DInput");
    let message = created_json["message"].as_str().unwrap();
    assert!(
        message.starts_with("Saved. Turn the controller off and on to check that it kept it."),
        "{message}"
    );
    let backup = created_json["backup"].as_str().expect("backup file name");
    assert!(home.path.join("peripheral-backups").join(backup).is_file());
    assert!(pad.report_counts().1 > 0);

    // Second call is refused because a profile now exists.
    let writes_after_first = pad.report_counts().1;
    let second = call_with_body(&router, "POST", &profile_path, r#"{"dry_run":false}"#).await;
    assert_eq!(second.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(pad.report_counts().1, writes_after_first);
}

/// #1205 part 2: a real profile in DInput mode is read and shown like one in XInput, and a change
/// is saved into the DInput store, leaving the XInput store byte for byte alone.
#[tokio::test]
async fn a_dinput_profile_is_shown_and_takes_a_change_in_its_own_store_1205() {
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::{self, ring_fixture_image};

    let mut image = ring_fixture_image();
    image[0x10] = 1;
    let pad = FakePad::with_image(image, Personality::XInput);
    let xinput_before = pad.xinput_store();
    let (router, _home, id) = build_pad(pad.clone());
    let path = open_and_read_pad(&router, &id).await;
    let body = json(call(&router, "GET", &path).await).await;
    assert_eq!(body["problem"], serde_json::Value::Null);
    assert_eq!(body["values"]["active-profile"]["value"], "3");
    let settings: usize = body["schema"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["properties"].as_array().unwrap().len())
        .sum();
    assert!(settings > 0);
    assert!(body["schema"]["read_only"].as_array().unwrap().len() < settings, "settings can be changed");

    let res = call_with_body(&router, "PATCH", &path, PADDLE_WRITE).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(pad.dinput_store(), pad.image(), "the change went to the DInput store");
    assert_eq!(pad.xinput_store(), xinput_before, "the XInput store is untouched");
    assert_eq!(xinput_before, fake_pad::blank_profile_for_mode(3));
}

/// #1205 part 2: after a new connection whose read shows the pad went back to the image from
/// before the last commit, the answer carries the note beside the values.
#[tokio::test]
async fn a_change_the_controller_did_not_keep_says_so_1205() {
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::ring_fixture_image;

    let pad = FakePad::with_image(ring_fixture_image(), Personality::XInput);
    let (router, _home, id) = build_pad(pad.clone());
    let path = open_and_read_pad(&router, &id).await;
    let res = call_with_body(&router, "PATCH", &path, PADDLE_WRITE).await;
    assert_eq!(res.status(), StatusCode::OK);
    let before = json(call(&router, "GET", &path).await).await;
    assert_eq!(before["problem"], serde_json::Value::Null);
    assert!(before.get("change_note").is_none(), "{before}");

    // The pad comes back on a new connection with the older image, as when the change did not
    // reach its store.
    pad.set_image(ring_fixture_image());
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":false,"writes":false}"#).await;
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":true}"#).await;
    let body = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    assert_eq!(body["problem"], serde_json::Value::Null, "{body}");
    assert_eq!(
        body["change_note"],
        canvas_adapters::eightbitdo_ultimate2::LAST_CHANGE_NOT_KEPT,
        "{body}"
    );
    assert_eq!(body["values"]["active-profile"]["value"], "3", "the settings are still shown");
}

/// #1205 part 2: a lost first profile leaves the no-profile sentence as the reason and carries
/// the note separately; the note lasts until the app restarts.
#[tokio::test]
async fn a_lost_first_profile_keeps_the_no_profile_reason_and_the_note_1205() {
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::blank_profile_image;

    let blank = blank_profile_image();
    let pad = FakePad::with_image(blank.clone(), Personality::XInput);
    let (router, home, id) = build_pad(pad.clone());
    let path = open_and_read_pad(&router, &id).await;
    let created = call_with_body(&router, "POST", &format!("{path}/profile"), r#"{"dry_run":false}"#).await;
    assert_eq!(created.status(), StatusCode::OK);
    // A profile was saved from this blank; now the pad loses it and reconnects.
    pad.set_image(blank.clone());
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":false,"writes":false}"#).await;
    call_with_body(&router, "PUT", &access_path_of(&id), r#"{"reads":true,"writes":true}"#).await;
    let words = "This controller has no saved profile for the mode it is in (DInput), so there are no settings to show and its ring lights cannot be set.";
    for request_path in [format!("{path}?fresh=true"), path.clone()] {
        let body = json(call(&router, "GET", &request_path).await).await;
        assert_eq!(body["problem"], words, "{request_path}: {body}");
        assert_eq!(
            body["change_note"],
            canvas_adapters::eightbitdo_ultimate2::LAST_CHANGE_NOT_KEPT,
            "{request_path}: {body}"
        );
    }
    // A new app (a new router on the same home) starts without the note; the reason stays.
    drop(router);
    let router = build_pad_in(FakePad::with_image(blank, Personality::XInput), &home);
    let body = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    assert_eq!(body["problem"], words, "{body}");
    assert!(body.get("change_note").is_none(), "{body}");
}

const MODE_NOT_KNOWN: &str = canvas_adapters::eightbitdo_ultimate2::MODE_NOT_KNOWN;

/// The settings of a detail answer, and how many of them are read-only.
fn settings_and_read_only(body: &serde_json::Value) -> (usize, usize) {
    let settings = body["schema"]["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["properties"].as_array().unwrap().len())
        .sum();
    (settings, body["schema"]["read_only"].as_array().unwrap().len())
}

/// #1205 part 2: values kept of a DInput pad stay editable after a replug or a restart of the app
/// before this run has read the pad: the kept mode says DInput, which is writable now.
#[tokio::test]
async fn kept_values_of_a_dinput_pad_stay_editable_before_a_new_read_1205() {
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::ring_fixture_image;

    let mut image = ring_fixture_image();
    image[0x10] = 1;
    let pad = FakePad::with_image(image.clone(), Personality::XInput);
    let (router, home, id) = build_pad(pad.clone());
    let path = open_and_read_pad(&router, &id).await;

    // A replug: gone, then listed again, with no read in between.
    for listed in [false, true] {
        pad.set_listed(listed);
        call(&router, "GET", routes::PERIPHERALS).await;
    }
    let body = json(call(&router, "GET", &path).await).await;
    assert_eq!(body["problem"], serde_json::Value::Null, "replug: {body}");
    let (settings, read_only) = settings_and_read_only(&body);
    assert!(read_only < settings, "replug: {read_only} of {settings}");
    drop(router);

    // A restart of the app: the kept file carries the mode.
    let file = std::fs::read_to_string(home.path.join("peripheral-values.json")).unwrap();
    assert!(file.contains("\"mode\": \"DInput\""), "{file}");
    let pad = FakePad::with_image(image, Personality::XInput);
    let router = build_pad_in(pad.clone(), &home);
    let body = json(call(&router, "GET", &path).await).await;
    assert_eq!(body["problem"], serde_json::Value::Null, "restart: {body}");
    let (settings, read_only) = settings_and_read_only(&body);
    assert!(read_only < settings, "restart: {read_only} of {settings}");
    assert!(pad.sent_reports().is_empty(), "the pad is not read for it");
}

/// #1205: values an earlier version kept have no mode: they are not changeable until a read says
/// the mode.
#[tokio::test]
async fn kept_values_with_no_mode_are_read_only_until_a_read_1205() {
    use canvas_adapters::eightbitdo_ultimate2::Personality;
    use canvas_adapters::fake_pad::ring_fixture_image;

    let pad = FakePad::with_image(ring_fixture_image(), Personality::XInput);
    let (router, home, id) = build_pad(pad);
    let path = open_and_read_pad(&router, &id).await;
    drop(router);
    let file = home.path.join("peripheral-values.json");
    let mut kept: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let entry = kept["devices"][&id].as_object_mut().unwrap();
    assert_eq!(entry.remove("mode"), Some(serde_json::json!("XInput")));
    std::fs::write(&file, serde_json::to_vec(&kept).unwrap()).unwrap();

    let router = build_pad_in(FakePad::with_image(ring_fixture_image(), Personality::XInput), &home);
    // The app opens the pad at start, as the saved access says; nothing is read by that.
    let access = r#"{"reads":true,"writes":true}"#;
    call_with_body(&router, "PUT", &access_path_of(&id), access).await;
    let body = json(call(&router, "GET", &path).await).await;
    assert_eq!(body["problem"], MODE_NOT_KNOWN, "{body}");
    let (settings, read_only) = settings_and_read_only(&body);
    assert!(settings > 0 && settings == read_only, "{read_only} of {settings}");

    let body = json(call(&router, "GET", &format!("{path}?fresh=true")).await).await;
    assert_eq!(body["problem"], serde_json::Value::Null, "{body}");
    let (settings, read_only) = settings_and_read_only(&body);
    assert!(read_only < settings, "{read_only} of {settings}");
}
