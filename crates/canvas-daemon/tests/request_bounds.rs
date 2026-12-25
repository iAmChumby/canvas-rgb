//! #636: the router's time bound and concurrency cap.
//!
//! The router had no request timeout and no concurrency cap: a handler waiting on
//! something that never answers held a connection and a task without end, and enough of
//! them made the editor show "Daemon connecting" while the port still listened. The bounds
//! live in `crates/canvas-daemon/src/api/bounds.rs`, run inside the auth guard.
//!
//! The tests use tokio's paused clock, so a 60 s bound costs no wall time, and every wait
//! is on an event: a test seam holds the handler, the clock moves only when the test moves
//! it or the bound is the only pending timer left (`cause:timing-test`).

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::api::bounds::{MAX_CONCURRENT_REQUESTS, REQUEST_TIMEOUT};
use canvas_daemon::api::diag::bundle_gate;
use canvas_daemon::api::scenes::ScenePutSeam;
use canvas_daemon::fakes::FakePipeLink;
use canvas_daemon::pipe_client::{PipeError, PipeLink, EXCHANGE_LIMIT};
use canvas_daemon::state::App;
use canvas_daemon::storage::Store;
use canvas_proto::api::routes;
use canvas_proto::api::{ApiError, ScenePut};
use canvas_proto::device::DeviceId;
use canvas_proto::layout::LedSlice;
use canvas_proto::scene::{Arrangement, Light, LightsFile, LIGHTS_FILE, LIGHTS_SCHEMA, SCENES_FILE};
use common::{FakeAdapter, FakeEngine};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A wait that must end on an event. On the paused clock it is three times the request
/// bound, so it only fires when the event never comes: a hang guard, never a verdict.
const HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(180);

/// The tests share one process-wide environment: the tests that need `CANVAS_RGB_HOME`
/// (the bundle write reads `canvas_diag::paths`) take this lock and set it to their own
/// temporary home.
static HOME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// A temporary test home, removed when it is dropped.
struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-request-bounds-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp home is created");
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Puts `CANVAS_RGB_HOME` back when dropped.
struct HomeEnv(Option<std::ffi::OsString>);

impl HomeEnv {
    fn set(home: &PathBuf) -> Self {
        let previous = std::env::var_os(canvas_proto::consts::HOME_ENV);
        std::env::set_var(canvas_proto::consts::HOME_ENV, home);
        Self(previous)
    }
}

impl Drop for HomeEnv {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            std::env::set_var(canvas_proto::consts::HOME_ENV, value);
        } else {
            std::env::remove_var(canvas_proto::consts::HOME_ENV);
        }
    }
}

/// Releases the bundle gate even if an assertion panics, so no parked blocking thread
/// outlives the test.
struct GateRelease;

impl Drop for GateRelease {
    fn drop(&mut self) {
        bundle_gate().release();
    }
}

/// The rig: fakes, a temporary home, a router built the way the daemon builds it.
fn build_with(store: Store) -> (axum::Router, Arc<App>, Arc<FakeEngine>) {
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.fakes = true;
    app.pipe = Arc::new(FakePipeLink::default());
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    let app = Arc::new(app);
    (api::router(app.clone()), app, engine)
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

/// The body of a response, as JSON.
async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the body is bounded");
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

fn light(id: &str, device_id: &str, zone_index: u32, leds: Option<(u32, u32)>) -> Light {
    Light {
        id: id.to_string(),
        device_id: DeviceId(device_id.to_string()),
        zone_index,
        leds: leds.map(|(start, count)| LedSlice { start, count , extra: Default::default() }),
        name: None,
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    }
}

fn lights_file(lights: Vec<Light>) -> LightsFile {
    LightsFile { chains: Vec::new(), schema_version: LIGHTS_SCHEMA, lights , extra: Default::default() }
}

/// The saved scenes: one scene, one group holding both lights, at rev 1.
fn scenes_with() -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1,
        "active": "gaming",
        "scenes": [{
            "id": "gaming", "name": "Gaming", "rev": 1,
            "groups": [{
                "id": "g-one", "name": "Strips", "members": [LIGHT_A, LIGHT_B],
                "plays": { "type": "off" }, "mode": "flow_across", "brightness": 100
            }]
        }]
    })
}

const LIGHT_A: &str = "openrgb:fake#a1";
const LIGHT_B: &str = "openrgb:fake#a2";

/// A home with the two lights and the scene loaded the way the daemon starts.
async fn rig_with_saved_scene() -> (axum::Router, Arc<App>, Arc<FakeEngine>, TempHome) {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    std::fs::write(
        home.path.join(LIGHTS_FILE),
        serde_json::to_vec(&lights_file(vec![
            light(LIGHT_A, "openrgb:fake", 0, Some((0, 8))),
            light(LIGHT_B, "openrgb:fake", 0, Some((8, 8))),
        ]))
        .expect("the lights file serialises"),
    )
    .expect("the lights file is written");
    std::fs::write(
        home.path.join(SCENES_FILE),
        serde_json::to_vec(&scenes_with()).expect("the scenes file serialises"),
    )
    .expect("the scenes file is written");
    let (router, app, engine) = build_with(Store::load_from(&home.path));
    (router, app, engine, home)
}

// ---------------------------------------------------------------- the time bound

/// Fires one `PUT /api/v1/scenes/gaming` of the scene as it is saved now, at rev 1.
async fn spawn_scene_put(router: &axum::Router, app: &Arc<App>) -> tokio::task::JoinHandle<axum::response::Response> {
    let scene = app.store.read().await.scenes.scenes[0].clone();
    let put = ScenePut { scene, expected_rev: 1, dry_run: false };
    let body = serde_json::to_string(&put).expect("the scene put serialises");
    let router = router.clone();
    tokio::spawn(async move {
        router
            .oneshot(request("PUT", &routes::SCENE.replace("{id}", "gaming"), Body::from(body)))
            .await
            .expect("the router answers")
    })
}

/// (a) A handler held on a gate answers the timeout error at the bound, and what it held is
/// given back: the scene order it took is free again, and the request's own slot is too.
///
/// The gate is the scene PUT's test seam (#497): the handler takes the scene order, holds it
/// across the seam and parks there. Dropping the handler future is what releases the order,
/// so a second PUT that reaches the seam is the proof the first was dropped, and it also
/// proves a new request is accepted (the slot was given back with the cut).
#[tokio::test(start_paused = true)]
async fn a_handler_held_on_a_gate_answers_the_timeout_error_and_its_gate_is_released() {
    let (router, app, _engine, _home) = rig_with_saved_scene().await;
    let seam = Arc::new(ScenePutSeam::default());
    app.set_scene_put_seam(seam.clone());

    let mut answer = spawn_scene_put(&router, &app).await;
    tokio::select! {
        biased;
        () = seam.wait_until_reached() => {}
        response = &mut answer => {
            let status = response.expect("the request task finished").status();
            panic!("the PUT answered {status} without reaching the seam");
        }
    }

    // The handler holds the scene order at the seam. The bound is the only pending timer
    // left, so the paused clock fires it here: the handler future is dropped with it.
    tokio::time::advance(REQUEST_TIMEOUT).await;
    let response = tokio::time::timeout(HANG_GUARD, &mut answer)
        .await
        .expect("the PUT answered at the bound: the handler was dropped, not left running")
        .expect("the request task finished");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "the bound answers 503");
    let error: ApiError = serde_json::from_value(json(response).await).expect("the body is an ApiError");
    assert_eq!(error.error, "request_timeout", "the body names the bound: {}", error.message);
    assert!(!error.hint.unwrap_or_default().is_empty(), "the answer says what to do next");

    // The slot was given back with the cut, and the scene order with it: a second PUT takes
    // both and reaches the seam again. The first never wrote, so the rev is still 1.
    assert_eq!(
        app.request_slots.available_permits(),
        MAX_CONCURRENT_REQUESTS,
        "the cut request's slot was not given back"
    );
    assert_eq!(app.store.read().await.scenes.scenes[0].rev, 1, "the cut PUT wrote nothing");
    let mut second = spawn_scene_put(&router, &app).await;
    tokio::time::timeout(HANG_GUARD, seam.wait_until_reached())
        .await
        .expect("the scene order was released with the cut: a second PUT reached the seam");
    seam.go();
    let response = tokio::time::timeout(HANG_GUARD, &mut second)
        .await
        .expect("the second PUT finished")
        .expect("the request task finished");
    assert_eq!(response.status(), StatusCode::OK, "the route still works after a cut");
}

/// A request body the client never finishes is cut at the bound: the body is read inside the
/// handler future (axum runs every extractor there), so the bound covers it. The client is a
/// real HTTP request over an in-memory connection that stops after a few body bytes.
#[tokio::test(start_paused = true)]
async fn a_body_that_never_finishes_is_cut_at_the_bound() {
    let (router, _app, _engine, _home) = rig_with_saved_scene().await;
    let server = common::serve_in_memory(router);
    let mut stream = server.connect();
    stream
        .write_all(
            b"PUT /api/v1/settings HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nAuthorization: Bearer \
              0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r\n\
              Content-Type: application/json\r\nContent-Length: 200\r\n\r\n{\"fps\":40",
        )
        .await
        .expect("the partial request is written");
    // The bound is the only pending timer left once the handler parks on the body.
    tokio::time::advance(REQUEST_TIMEOUT).await;
    let answer = tokio::time::timeout(HANG_GUARD, read_http_response(&mut stream))
        .await
        .expect("the half-sent request was answered at the bound, not left forever")
        .expect("the response reads");
    assert_eq!(answer.status, 503, "the bound answers 503");
    assert_eq!(answer.body.error, "request_timeout", "the body names the bound: {}", answer.body.message);
}

/// A pipe route whose service stalls answers the pipe's own error at the pipe's own bound,
/// not the router's generic one: the default bound sits above the pipe's exchange limit
/// (#628), so the user learns the fan service is not reachable, not that a request timed out.
#[tokio::test(start_paused = true)]
async fn a_stalled_pipe_answers_the_pipes_own_error_not_the_timeout() {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        Store::at(&home.path),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.fakes = true;
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    app.pipe = Arc::new(StallingPipe);
    let router = api::router(Arc::new(app));

    let started = tokio::time::Instant::now();
    let response = router
        .oneshot(request(
            "POST",
            "/api/v1/diag/fail-sensor",
            Body::from(r#"{"source":"cpu","failed":true}"#),
        ))
        .await
        .expect("the route answers");
    // The answer came at the pipe's own bound, so the generic one never fired.
    assert_eq!(
        tokio::time::Instant::now().duration_since(started),
        EXCHANGE_LIMIT,
        "the route answered at a different bound"
    );
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let error: ApiError = serde_json::from_value(json(response).await).expect("the body is an ApiError");
    assert_eq!(
        error.error, "service_unavailable",
        "the pipe's own code, not the generic timeout: {}",
        error.message
    );
    assert!(error.message.contains("not reachable"), "the body says what failed: {}", error.message);
}

// ---------------------------------------------------------------- the exempt routes

/// The WebSocket socket stays open past the default bound: the bound covers the handshake
/// only, and the socket's session runs in a task of its own. Frames a test submits to the
/// engine's preview sink still reach the client after the bound has passed twice over.
#[tokio::test(start_paused = true)]
async fn a_websocket_socket_stays_open_past_the_default_bound() {
    let (router, _app, engine, _home) = rig_with_saved_scene().await;
    let server = common::serve_in_memory(router);
    let mut stream = open_preview_socket(&server).await;
    let sink = preview_sink(&engine).await;
    // Twice the bound, with the handshake's own timer long gone.
    tokio::time::advance(REQUEST_TIMEOUT * 2).await;
    sink.submit(2, 1, vec![1, 2, 3]);
    let payload = tokio::time::timeout(HANG_GUARD, read_binary_message(&mut stream))
        .await
        .expect("the socket still forwards frames past the bound: the bound never covers the socket");
    assert_eq!(&payload[4..], &[1, 2, 3], "the frame the test submitted: {payload:?}");
}

/// The bundle write is not cut at the default bound. Its read-and-zip is parked at the test
/// gate on the blocking pool while the clock moves twice past the bound; the answer that
/// comes back is the route's own, with the zip written.
#[tokio::test(start_paused = true)]
async fn the_bundle_write_is_not_cut_by_the_default_bound() {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    std::fs::write(home.path.join("config.toml"), b"brightness = 80\n")
        .expect("the temp home has a config file");
    let (router, _app, _engine) = build_with(Store::at(&home.path));
    let _home = home;
    let gate = bundle_gate();
    gate.hold(std::thread::current().id());
    let _release = GateRelease;
    let mut answer = {
        let router = router.clone();
        tokio::spawn(async move {
            router.oneshot(request("POST", routes::DIAG_BUNDLE, Body::empty())).await.expect("the route answers")
        })
    };
    tokio::select! {
        biased;
        () = gate.entered() => {}
        response = &mut answer => {
            let status = response.expect("the request task finished").status();
            panic!("the bundle write answered {status} without its work reaching the gate");
        }
    }
    tokio::time::advance(REQUEST_TIMEOUT * 2).await;
    gate.release();
    let response = tokio::time::timeout(HANG_GUARD, &mut answer)
        .await
        .expect("the bundle write finished after the bound had passed twice over")
        .expect("the request task finished");
    assert_eq!(response.status(), StatusCode::OK, "the route answers its own success");
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("the body reads");
    let answer: canvas_proto::api::DiagBundle = serde_json::from_slice(&bytes).expect("the body is a bundle");
    assert!(answer.path.is_some(), "the write names the zip: {:?}", answer.files);
}

/// The config import is not cut at the default bound. It is parked at its test seam (#94)
/// while the clock moves twice past the bound; the answer that comes back is the import's
/// own.
#[tokio::test(start_paused = true)]
async fn the_config_import_is_not_cut_by_the_default_bound() {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    let (router, app, _engine) = build_with(Store::at(&home.path));
    let _home = home;
    let seam = Arc::new(canvas_daemon::api::settings::ImportSeam::new());
    app.set_import_seam(seam.clone());
    let settings =
        serde_json::to_value(&app.store.read().await.config.settings).expect("the settings serialise");
    let body = serde_json::json!({
        "schema_version": canvas_proto::config::EXPORT_SCHEMA,
        "exported_at": "2026-12-12T00:00:00Z",
        "app_version": "0.1.0-test",
        "settings": settings,
        "layouts": { "schema_version": canvas_proto::config::LAYOUTS_SCHEMA, "active": "", "layouts": [] },
        "zones": { "schema_version": canvas_proto::config::ZONES_SCHEMA, "sizes": {} },
        "effects": { "schema_version": canvas_proto::config::EFFECTS_SCHEMA, "saved": {}, "presets": {}, "favorites": [] },
        "fans": serde_json::to_value(canvas_proto::config::FansFile::default()).expect("the fans file serialises"),
    })
    .to_string();
    let mut answer = {
        let router = router.clone();
        tokio::spawn(async move {
            router
                .oneshot(request("POST", routes::CONFIG_IMPORT, Body::from(body)))
                .await
                .expect("the route answers")
        })
    };
    tokio::select! {
        biased;
        () = seam.wait_until_reached() => {}
        response = &mut answer => {
            let status = response.expect("the request task finished").status();
            panic!("the import answered {status} without reaching the seam");
        }
    }
    tokio::time::advance(REQUEST_TIMEOUT * 2).await;
    seam.go();
    let response = tokio::time::timeout(HANG_GUARD, &mut answer)
        .await
        .expect("the import finished after the bound had passed twice over")
        .expect("the request task finished");
    assert_eq!(response.status(), StatusCode::OK, "the import answers its own success");
}

// ---------------------------------------------------------------- the concurrency cap

/// (c) With the cap full of held requests, the next request answers `daemon_busy` at once —
/// never queued — and after one request ends a new one is served again.
///
/// The cap is filled with requests whose bodies the clients never finish: each holds its
/// slot parked at its body read, which is inside the handler future. The waits are on the
/// slots the semaphore reports and on the answers, never on a clock, so the test runs on the
/// real clock and costs milliseconds.
#[tokio::test]
async fn the_cap_answers_busy_at_once_and_a_freed_slot_is_served_again() {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    let (router, app, _engine) = build_with(Store::at(&home.path));
    let _home = home;
    let server = common::serve_in_memory(router);

    // One parked request per slot: a body that never finishes.
    let held = hold_the_cap(&server, &app, MAX_CONCURRENT_REQUESTS).await;

    // The next request is answered at once with the busy answer, not queued. The probe is a
    // route the cap counts: `GET /status` is outside the cap (it is the tray's health check
    // and the editor reads its only 503 as the render engine not answering).
    let mut busy = server.connect();
    busy.write_all(
        b"GET /api/v1/devices HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nAuthorization: Bearer \
          0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r\n\r\n",
    )
    .await
    .expect("the request is written");
    let answer = read_http_response(&mut busy).await.expect("the busy answer reads");
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE.as_u16(), "the cap answers 503");
    assert_eq!(answer.body.error, "daemon_busy", "the body names the cap: {}", answer.body.message);
    assert!(!answer.body.hint.unwrap_or_default().is_empty(), "the answer says what to do next");

    // One held request ends (its client goes away): a new request is served again.
    drop(held.into_iter().next());
    for _ in 0..200_000 {
        if app.request_slots.available_permits() >= 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    let mut fresh = server.connect();
    fresh.write_all(
        b"GET /api/v1/devices HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nAuthorization: Bearer \
          0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r\n\r\n",
    )
    .await
    .expect("the request is written");
    let answer = read_http_response(&mut fresh).await.expect("the answer reads");
    assert_eq!(answer.status, 200, "a freed slot serves the next request");
}

// ------------------------------------------------- the cap and the guard, in their order

/// A partial `PUT /settings`: head and thirty body bytes of two hundred promised. The
/// handler parks at its body read, which is inside the handler future, so the request holds
/// its slot for as long as the client stays.
const PARTIAL_PUT: &str = "PUT /api/v1/settings HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nAuthorization: Bearer \
      0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r\n\
      Content-Type: application/json\r\nContent-Length: 200\r\n\r\n{\"fps\":40";

/// Parks `slots` requests at their unfinished bodies, each holding one of the cap's slots.
/// The waits are on the slots the semaphore reports, never on a clock, and the test runs on
/// the real clock, so the parked requests' own bounds never fire during the test.
async fn hold_the_cap(
    server: &common::MemoryServer,
    app: &Arc<App>,
    slots: usize,
) -> Vec<tokio::io::DuplexStream> {
    let mut held = Vec::new();
    for _ in 0..slots {
        let mut stream = server.connect();
        stream.write_all(PARTIAL_PUT.as_bytes()).await.expect("the partial request is written");
        held.push(stream);
    }
    for _ in 0..200_000 {
        if app.request_slots.available_permits() == MAX_CONCURRENT_REQUESTS - slots {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(
        app.request_slots.available_permits(),
        MAX_CONCURRENT_REQUESTS - slots,
        "{slots} parked requests did not hold {slots} slots"
    );
    held
}

/// (1a) The busy answer to an allowed origin carries the CORS headers: the bounds run
/// inside the guard, so the guard's answer layer sees the busy 503 and adds what the editor
/// at `http://tauri.localhost` needs to read it. On the reverse order the bounds wrapped the
/// guard, the answer carried no CORS header, the webview blocked it, and the editor's client
/// reported "unreachable" and dropped the token.
#[tokio::test]
async fn a_busy_answer_to_an_allowed_origin_carries_the_cors_headers() {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    let (router, app, _engine) = build_with(Store::at(&home.path));
    let _home = home;
    let server = common::serve_in_memory(router);
    let _held = hold_the_cap(&server, &app, MAX_CONCURRENT_REQUESTS).await;

    let mut busy = server.connect();
    busy.write_all(
        b"GET /api/v1/devices HTTP/1.1\r\nHost: 127.0.0.1:9430\r\n\
          Origin: http://tauri.localhost\r\nAuthorization: Bearer \
          0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r\n\r\n",
    )
    .await
    .expect("the request is written");
    let answer = read_http_response(&mut busy).await.expect("the busy answer reads");
    assert_eq!(answer.status, StatusCode::SERVICE_UNAVAILABLE.as_u16(), "the cap answers 503");
    assert_eq!(answer.body.error, "daemon_busy", "{}", answer.body.message);
    assert_eq!(
        answer.header("access-control-allow-origin"),
        Some("http://tauri.localhost"),
        "the busy answer carries the CORS headers a 200 carries: {:?}",
        answer.headers
    );
}

/// (1c) With the cap full, a request with no token is still refused 401 by the guard, and it
/// took no permit: the guard runs before the bounds.
#[tokio::test]
async fn a_refused_request_answers_401_when_the_cap_is_full() {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    let (router, app, _engine) = build_with(Store::at(&home.path));
    let _home = home;
    let server = common::serve_in_memory(router);
    let _held = hold_the_cap(&server, &app, MAX_CONCURRENT_REQUESTS).await;

    let mut refused = server.connect();
    refused
        .write_all(b"GET /api/v1/devices HTTP/1.1\r\nHost: 127.0.0.1:9430\r\n\r\n")
        .await
        .expect("the request is written");
    let answer = read_http_response(&mut refused).await.expect("the refusal reads");
    assert_eq!(answer.status, 401, "the guard refuses it, not the cap: {}", answer.body.message);
    assert_eq!(
        app.request_slots.available_permits(),
        0,
        "the refused request took no permit: the cap is still full of the parked requests"
    );
}

/// (1d) A request the guard refuses while 47 are in flight does not consume the 48th slot:
/// after the 401 the last slot is still free, and a valid request takes it and is served.
#[tokio::test]
async fn a_request_the_guard_refuses_while_47_are_in_flight_takes_no_slot() {
    let (router, app, _engine, _home) = rig_with_saved_scene().await;
    let seam = Arc::new(ScenePutSeam::default());
    app.set_scene_put_seam(seam.clone());
    let server = common::serve_in_memory(router);
    let _held = hold_the_cap(&server, &app, MAX_CONCURRENT_REQUESTS - 1).await;

    // A request with a bad token: refused by the guard.
    let mut refused = server.connect();
    refused
        .write_all(
            b"GET /api/v1/devices HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nAuthorization: Bearer wrong\r\n\r\n",
        )
        .await
        .expect("the request is written");
    let answer = read_http_response(&mut refused).await.expect("the refusal reads");
    assert_eq!(answer.status, 401, "the guard refuses it: {}", answer.body.message);
    assert_eq!(
        app.request_slots.available_permits(),
        1,
        "the refused request took no permit: the last slot is still free"
    );

    // A valid request takes that last slot and is served: it reaches the seam.
    let scene = app.store.read().await.scenes.scenes[0].clone();
    let put = ScenePut { scene, expected_rev: 1, dry_run: false };
    let body = serde_json::to_string(&put).expect("the scene put serialises");
    let raw = format!(
        "PUT /api/v1/scenes/gaming HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
        body.len(),
        body
    );
    let mut accepted = server.connect();
    accepted.write_all(raw.as_bytes()).await.expect("the request is written");
    tokio::time::timeout(HANG_GUARD, seam.wait_until_reached())
        .await
        .expect("the valid request took the last slot and was served: it reached the seam");
    assert_eq!(
        app.request_slots.available_permits(),
        0,
        "the cap is full again with the accepted request parked"
    );
}

/// (2) The status route is outside the concurrency cap: the tray's health check is this
/// route (any failure makes the tray say the daemon is offline) and the editor reads its
/// only 503 as the render engine not answering, so a busy daemon must answer 200 here. It
/// keeps its time bound, which every non-exempt route shares.
#[tokio::test]
async fn status_answers_200_while_the_cap_is_full() {
    let _env_guard = HOME_LOCK.lock().await;
    let home = TempHome::new();
    let _env = HomeEnv::set(&home.path);
    let (router, app, _engine) = build_with(Store::at(&home.path));
    let _home = home;
    let server = common::serve_in_memory(router);
    let _held = hold_the_cap(&server, &app, MAX_CONCURRENT_REQUESTS).await;

    let mut status = server.connect();
    status.write_all(b"GET /api/v1/status HTTP/1.1\r\nHost: 127.0.0.1:9430\r\n\r\n")
        .await
        .expect("the request is written");
    let answer = read_http_response(&mut status).await.expect("the status answer reads");
    assert_eq!(answer.status, 200, "the health route answers while the cap is full");
    assert_eq!(app.request_slots.available_permits(), 0, "the cap is untouched by it");
}

/// (1b) The timeout answer to an allowed origin carries the CORS headers, like the busy
/// answer: the bounds run inside the guard, so the guard's answer layer sees the 503 the
/// bounds built and adds what the editor needs to read it.
#[tokio::test(start_paused = true)]
async fn a_timeout_answer_to_an_allowed_origin_carries_the_cors_headers() {
    let (router, app, _engine, _home) = rig_with_saved_scene().await;
    let seam = Arc::new(ScenePutSeam::default());
    app.set_scene_put_seam(seam.clone());
    let origin = "http://tauri.localhost";

    let scene = app.store.read().await.scenes.scenes[0].clone();
    let put = ScenePut { scene, expected_rev: 1, dry_run: false };
    let body = serde_json::to_string(&put).expect("the scene put serialises");
    let mut answer = {
        let router = router.clone();
        tokio::spawn(async move {
            let request = Request::builder()
                .method("PUT")
                .uri(routes::SCENE.replace("{id}", "gaming"))
                .header("host", "127.0.0.1:9430")
                .header("origin", origin)
                .header("authorization", format!("Bearer {TOKEN}"))
                .header("content-type", "application/json")
                .body(Body::from(body))
                .expect("the request builds");
            router.oneshot(request).await.expect("the router answers")
        })
    };
    tokio::select! {
        biased;
        () = seam.wait_until_reached() => {}
        response = &mut answer => {
            let status = response.expect("the request task finished").status();
            panic!("the PUT answered {status} without reaching the seam");
        }
    }
    tokio::time::advance(REQUEST_TIMEOUT).await;
    let response = tokio::time::timeout(HANG_GUARD, &mut answer)
        .await
        .expect("the PUT answered at the bound")
        .expect("the request task finished");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "the bound answers 503");
    assert_eq!(
        response.headers().get("access-control-allow-origin").and_then(|v| v.to_str().ok()),
        Some(origin),
        "the timeout answer carries the CORS headers: {:?}",
        response.headers()
    );
    let error: ApiError = serde_json::from_value(json(response).await).expect("the body is an ApiError");
    assert_eq!(error.error, "request_timeout", "{}", error.message);
}

// ---------------------------------------------------------------- the fakes of this file

/// A service pipe that takes the request and never answers (the #628 pattern).
struct StallingPipe;

#[async_trait::async_trait]
impl PipeLink for StallingPipe {
    async fn exchange(&self, _request: &canvas_proto::pipe::PipeRequest) -> Result<canvas_proto::pipe::PipeResponse, PipeError> {
        std::future::pending().await
    }
}

/// Opens the preview WebSocket and returns the client end once the 101 is read. The token
/// rides in the query, as a browser's must (#194's in-memory shape).
async fn open_preview_socket(server: &common::MemoryServer) -> tokio::io::DuplexStream {
    use tokio::io::AsyncReadExt;
    let mut stream = server.connect();
    let request = format!(
        "GET {}?token={TOKEN} HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        routes::PREVIEW
    );
    stream.write_all(request.as_bytes()).await.expect("the handshake is written");
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte).await.expect("the answer is read");
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    assert!(head.contains("101"), "the socket opened: {head}");
    stream
}

/// Waits (without a sleep) until the engine has a preview sink, then takes it.
async fn preview_sink(engine: &FakeEngine) -> Arc<dyn canvas_proto::traits::PreviewSink> {
    for _ in 0..2_000 {
        if let Some(sink) = engine.preview.lock().unwrap().clone() {
            return sink;
        }
        tokio::task::yield_now().await;
    }
    panic!("the preview sink was never registered");
}

/// Reads one server binary message (the server's frames are unmasked).
async fn read_binary_message(stream: &mut tokio::io::DuplexStream) -> Vec<u8> {
    let mut header = [0u8; 2];
    stream.read_exact(&mut header).await.expect("a frame header is read");
    assert_eq!(header[0] & 0x0f, 0x2, "a binary frame");
    assert_eq!(header[1] & 0x80, 0, "a server frame is unmasked");
    let mut len = u64::from(header[1] & 0x7f);
    if len == 126 {
        let mut extended = [0u8; 2];
        stream.read_exact(&mut extended).await.expect("the length");
        len = u64::from(u16::from_be_bytes(extended));
    } else if len == 127 {
        let mut extended = [0u8; 8];
        stream.read_exact(&mut extended).await.expect("the length");
        len = u64::from_be_bytes(extended);
    }
    let mut payload = vec![0u8; len as usize];
    stream.read_exact(&mut payload).await.expect("the payload is read");
    payload
}

/// One HTTP/1.1 answer over an in-memory connection: the status, and the JSON body parsed
/// into the API's error shape (a success body parses the same way: `error` is absent).
/// One HTTP/1.1 answer over an in-memory connection: the status, the headers and the JSON
/// body parsed into the API's error shape (a success body parses the same way: `error` is
/// absent).
struct HttpAnswer {
    status: u16,
    headers: Vec<(String, String)>,
    body: ApiError,
}

impl HttpAnswer {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

async fn read_http_response(stream: &mut tokio::io::DuplexStream) -> std::io::Result<HttpAnswer> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let read = stream.read(&mut byte).await?;
        if read == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "the connection closed"));
        }
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let status: u16 = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("no status in {head}")))?;
    let headers: Vec<(String, String)> = head
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect();
    let length = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    if length > 0 {
        stream.read_exact(&mut body).await?;
    }
    let parsed: ApiError = serde_json::from_slice(&body).unwrap_or_default();
    Ok(HttpAnswer { status, headers, body: parsed })
}
