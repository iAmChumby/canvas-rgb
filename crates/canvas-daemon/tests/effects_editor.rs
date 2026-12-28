//! The effect editor's daemon routes: an effect's source, a draft's preview, and the draft on
//! the lights.
//!
//! Every test runs against the in-test fake engine and adapter and a temporary data folder, so
//! no device, no saved file and nothing in the owner's own folder is touched.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_proto::api::{routes, EffectSource};
use common::{FakeAdapter, FakeEngine};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

/// The token the tests use.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A temporary directory that is removed when it is dropped.
struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-editor-{}-{:?}",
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

/// The router, the state, the home and the effects folder.
async fn build() -> (axum::Router, Arc<App>, TempHome, PathBuf) {
    let (router, app, _engine, home, folder, _clock) = build_with_clock().await;
    (router, app, home, folder)
}

/// A clock the test moves by hand: a draft lease is tested without waiting.
#[derive(Clone)]
struct TestClock {
    now: Arc<std::sync::Mutex<std::time::Duration>>,
}

impl TestClock {
    fn new() -> Self {
        Self { now: Arc::new(std::sync::Mutex::new(std::time::Duration::ZERO)) }
    }

    /// The clock the draft reads.
    fn clock(&self) -> canvas_daemon::draft::Clock {
        let now = self.now.clone();
        Arc::new(move || *now.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    /// Moves the clock on.
    fn advance(&self, by: std::time::Duration) {
        let mut now = self.now.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *now += by;
    }
}

/// Like [`build`], with the fake engine and the draft's clock handed back too.
async fn build_with_clock(
) -> (axum::Router, Arc<App>, Arc<FakeEngine>, TempHome, PathBuf, TestClock) {
    build_with_clock_and_scene(true).await
}

/// [`build_with_clock`] with the scene left off the lights: the daemon in its legacy mode,
/// where the layout's one effect is what plays.
async fn build_with_clock_and_scene(
    scene: bool,
) -> (axum::Router, Arc<App>, Arc<FakeEngine>, TempHome, PathBuf, TestClock) {
    let home = TempHome::new();
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    let store = canvas_daemon::storage::Store::at(&home.path);
    let mut store = store;
    // The scene a draft takes over from: one group playing the solid effect (Scenes, 0.14.0:
    // the prior is the active scene).
    let (lights, scenes) = common::a_scene("solid", &canvas_proto::props::Props::new());
    store.lights = lights;
    store.scenes = scenes;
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
    // The routes work on this folder, never on the owner's.
    app.effects_dir = folder.clone();
    // A lease is driven by the test's clock, never by the wall clock.
    let clock = TestClock::new();
    app.draft = canvas_daemon::draft::Draft::with_clock(clock.clock());
    let app = Arc::new(app);
    // The scene runs, so the daemon is in scene mode: a draft takes over the groups of the
    // active scene, and the old layout path stays out of the engine.
    if scene {
        canvas_daemon::scenes::apply_active(&app, false).await;
    }
    (api::router(app.clone()), app, engine, home, folder, clock)
}

/// A request with the token and a body.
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

/// A request with the token and no body.
fn request(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("the request builds")
}

/// The body of a response, as JSON.
async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .expect("the body is bounded");
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// A moving effect whose block is painted with a property, so a test can see the props reach
/// the picture.
const MOVING: &str = r##"<head>
  <title>Moving</title>
  <meta property="tint" label="Tint" type="color" default="#ffcc00" />
</head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#101020";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = tint;
    ctx.fillRect(x, 40, 40, 40);
    x = (x + 4) % 280;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// An effect that draws one flat colour and never changes it.
const FLAT: &str = r##"<head><title>Flat</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#3366cc";
  function draw() { window.requestAnimationFrame(draw); }
  window.requestAnimationFrame(draw);
</script>"##;

/// A file with no script: the parser refuses it.
const NO_SCRIPT: &str = "<head><title>Empty</title></head><body></body>";

// ---------------------------------------------------------------- source

#[tokio::test]
async fn a_user_effect_serves_its_source_and_the_file_name_save_would_use() {
    let (router, app, _home, folder) = build().await;
    std::fs::write(folder.join("My Effect.html"), MOVING).expect("the effect is written");
    app.user_effects.rescan(&folder);

    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:My%20Effect/source"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let source: EffectSource = serde_json::from_value(json(response).await).expect("an EffectSource");
    assert_eq!(source.source, MOVING);
    assert_eq!(source.file_name, "My Effect.html");
}

#[tokio::test]
async fn a_stock_effect_serves_its_source_and_a_file_name_for_save() {
    let (router, _app, _home, _folder) = build().await;
    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:ink-drop/source"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let source: EffectSource = serde_json::from_value(json(response).await).expect("an EffectSource");
    assert!(!source.source.is_empty(), "the stock source is there");
    assert_eq!(source.file_name, "ink-drop.html");
}

#[tokio::test]
async fn a_rust_built_in_has_no_source() {
    let (router, _app, _home, _folder) = build().await;
    let response = router
        .oneshot(request("GET", &routes::EFFECT_SOURCE.replace("{id}", "solid")))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = json(response).await;
    let message = body.get("message").and_then(|m| m.as_str()).unwrap_or_default();
    assert!(message.contains("built-in"), "the message says why: {message}");
    assert!(message.contains("no HTML source"), "the message says why: {message}");
}

#[tokio::test]
async fn an_unknown_effect_has_no_source() {
    let (router, _app, _home, _folder) = build().await;
    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:not-there/source"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_file_that_does_not_parse_still_serves_its_source() {
    let (router, app, _home, folder) = build().await;
    std::fs::write(folder.join("broken.html"), NO_SCRIPT).expect("the broken effect is written");
    app.user_effects.rescan(&folder);
    // The file is not in the library, but it is exactly what needs editing.
    assert!(app.user_effects.schemas().iter().all(|s| s.id != "html:broken"));

    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:broken/source"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let source: EffectSource = serde_json::from_value(json(response).await).expect("an EffectSource");
    assert_eq!(source.source, NO_SCRIPT);
    assert_eq!(source.file_name, "broken.html");
}

#[tokio::test]
async fn a_source_id_cannot_reach_out_of_the_effects_folder() {
    let (router, _app, _home, _folder) = build().await;
    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:..%2Fsecret/source"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_source_route_needs_the_token() {
    let (router, _app, _home, _folder) = build().await;
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/effects/html:ink-drop/source")
                .header("host", "127.0.0.1:9430")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

// ---------------------------------------------------------------- preview

/// A preview request body for `html` at `props` (already JSON).
fn preview_body(html: &str, props: serde_json::Value) -> String {
    serde_json::json!({ "html": html, "props": props }).to_string()
}

/// The loop a preview answer carries, decoded.
fn thumbnail(value: &serde_json::Value) -> Vec<u8> {
    use base64::Engine as _;
    let text = value.get("thumbnail").and_then(|t| t.as_str()).expect("the answer has a loop");
    base64::engine::general_purpose::STANDARD.decode(text).expect("the loop is base64")
}

/// A POST to the preview route with the token.
async fn post_preview(router: axum::Router, body: String) -> axum::response::Response {
    router
        .oneshot(request_with_body("POST", routes::EFFECT_PREVIEW, &body))
        .await
        .expect("the router answers")
}

#[tokio::test]
async fn a_moving_draft_previews_with_its_schema_and_loop() {
    let (router, _app, _home, _folder) = build().await;
    let response = post_preview(
        router,
        preview_body(MOVING, serde_json::json!({ "tint": { "type": "color", "value": "#ff0000" } })),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let answer = json(response).await;

    assert_eq!(answer["schema"]["name"], "Moving");
    assert_eq!(
        answer["source_hash"].as_str(),
        Some(canvas_daemon::user_effects::source_hash(MOVING).as_str()),
        "the hash is of the exact draft"
    );
    assert_eq!(answer["errors"], serde_json::json!([]), "a good draft has no errors");
    assert_eq!(answer["warnings"], serde_json::json!([]), "and no warnings");

    let loop_bytes = thumbnail(&answer);
    assert_eq!(&loop_bytes[..6], &[64u8, 0, 40, 0, 24, 0][..], "64x40, 24 frames");
    assert_eq!(loop_bytes.len(), 6 + 24 * 64 * 40 * 3);
    assert!(canvas_daemon::thumbnail::body_moves(&loop_bytes), "the loop moves");
    assert!(!canvas_daemon::thumbnail::body_is_flat(&loop_bytes), "and is not one colour");

    // The editor's props reach the render: another tint is another picture.
    let (router2, _app2, _home2, _folder2) = build().await;
    let other = post_preview(
        router2,
        preview_body(MOVING, serde_json::json!({ "tint": { "type": "color", "value": "#00ff00" } })),
    )
    .await;
    assert_eq!(other.status(), StatusCode::OK);
    assert_ne!(
        thumbnail(&json(other).await),
        loop_bytes,
        "the draft was rendered with the props the editor sent"
    );
}

#[tokio::test]
async fn a_still_draft_previews_with_the_check_warnings() {
    let (router, _app, _home, _folder) = build().await;
    let response = post_preview(router, preview_body(FLAT, serde_json::json!({}))).await;
    assert_eq!(response.status(), StatusCode::OK);
    let answer = json(response).await;
    let warnings: Vec<String> = answer["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .filter_map(|w| w.as_str().map(str::to_string))
        .collect();
    assert!(
        warnings.iter().any(|w| w == canvas_daemon::thumbnail::NO_MOVEMENT),
        "the still picture is reported: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w == canvas_daemon::thumbnail::FLAT_COLOUR),
        "the flat picture is reported: {warnings:?}"
    );
}

#[tokio::test]
async fn a_draft_that_does_not_parse_is_refused() {
    let (router, _app, _home, _folder) = build().await;
    let response = post_preview(router, preview_body(NO_SCRIPT, serde_json::json!({}))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let message = json(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("parse"), "the parser's message is kept: {message}");
}

#[tokio::test]
async fn a_script_that_throws_is_reported_with_its_loop() {
    let source = r##"<head><title>Throws</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#ff8800";
  ctx.fillRect(0, 0, 320, 200);
  function draw() {
    notAFunction();
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;
    let (router, _app, _home, _folder) = build().await;
    let response = post_preview(router, preview_body(source, serde_json::json!({}))).await;
    assert_eq!(response.status(), StatusCode::OK, "the loop is still served");
    let answer = json(response).await;
    let errors = answer["errors"].as_array().expect("errors");
    assert!(!errors.is_empty(), "the thrown error is reported: {answer}");
    assert!(
        errors.iter().any(|e| e["message"].as_str().unwrap_or_default().contains("notAFunction")),
        "the error names what threw: {errors:?}"
    );
    let first = errors.first().expect("one error");
    assert_eq!(first["line"], serde_json::json!(7), "the runtime's line is structured: {first}");
    assert_eq!(first["column"], serde_json::json!(5), "and its column: {first}");
    let loop_bytes = thumbnail(&answer);
    assert_eq!(loop_bytes.len(), 6 + 24 * 64 * 40 * 3, "the last good frame is still a loop");
}

#[tokio::test]
async fn a_runaway_draft_is_stopped_and_the_api_keeps_answering() {
    let runaway = r##"<head><title>Runaway</title></head>
<body><canvas id="c"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  while (true) {}
</script>"##;
    let (router, _app, _home, _folder) = build().await;
    // The runtime's own load budget stops the script; this bound only keeps a broken build
    // from hanging the test run.
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        post_preview(router.clone(), preview_body(runaway, serde_json::json!({}))),
    )
    .await
    .expect("the preview answers; the runaway script does not hold it");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let message = json(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("too long"), "the answer says what happened: {message}");

    // The API kept answering, and a good preview still renders.
    let status = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::STATUS)
                .header("host", "127.0.0.1:9430")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(status.status(), StatusCode::OK);
    let good = post_preview(router, preview_body(MOVING, serde_json::json!({}))).await;
    assert_eq!(good.status(), StatusCode::OK, "the next draft renders");
}

#[tokio::test]
async fn a_preview_body_over_the_limit_is_refused() {
    let (router, _app, _home, _folder) = build().await;
    // The html is exactly the body's cap; the JSON wrapper around it puts the body over.
    let html = "a".repeat(canvas_daemon::api::effects::IMPORT_BODY_LIMIT);
    let body = preview_body(&html, serde_json::json!({}));
    let response = post_preview(router, body).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let error = json(response).await["error"].as_str().unwrap_or_default().to_string();
    assert_eq!(error, canvas_proto::api::error_codes::VALIDATION);
}

#[tokio::test]
async fn the_preview_route_needs_the_token() {
    let (router, _app, _home, _folder) = build().await;
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(routes::EFFECT_PREVIEW)
                .header("host", "127.0.0.1:9430")
                .header("content-type", "application/json")
                .body(Body::from(preview_body(MOVING, serde_json::json!({}))))
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

// ---------------------------------------------------------------- draft on the lights

/// A `color` prop, as the editor sends it.
fn color(hex: &str) -> canvas_proto::props::Props {
    let mut props = canvas_proto::props::Props::new();
    props.insert(
        "color".to_string(),
        canvas_proto::PropValue::Color(hex.parse().expect("a #rrggbb colour")),
    );
    props
}

/// Makes `id` the active scene's effect, and runs it: this is what a draft takes over from.
///
/// The prior is the active scene now (Scenes, 0.14.0), so the scene's group plays the effect
/// and the scene is applied to the engine.
async fn prior_effect(app: &Arc<App>, id: &str, props: canvas_proto::props::Props) {
    {
        let mut store = app.store.write().await;
        if let Some(scene) = store.scenes.scenes.first_mut() {
            if let Some(group) = scene.groups.first_mut() {
                group.plays = canvas_proto::scene::Plays::Effect {
                    effect: id.to_string(),
                    props: props.clone(),
                };
            }
        }
        store.save_scenes().expect("the scenes are saved");
    }
    canvas_daemon::scenes::apply_active_ungated(app, false).await;
    let store = app.store.read().await;
    let plays = store.scenes.scenes.iter().flat_map(|s| s.groups.iter()).any(|group| {
        matches!(&group.plays,
            canvas_proto::scene::Plays::Effect { effect, .. } if effect == id)
    });
    assert!(plays, "the prior effect is the scene's: {id}");
}

/// What the fake engine is running, and with which props.
fn running(engine: &FakeEngine) -> (Option<String>, canvas_proto::props::Props) {
    (
        engine.effect_id.lock().unwrap().clone(),
        engine.props.lock().unwrap().clone(),
    )
}

/// A PUT to the draft route.
async fn put_draft(
    router: axum::Router,
    html: &str,
    props: serde_json::Value,
) -> axum::response::Response {
    let body = serde_json::json!({ "html": html, "props": props }).to_string();
    router
        .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &body))
        .await
        .expect("the router answers")
}

/// The draft state the daemon reports.
async fn draft_state(router: axum::Router) -> canvas_proto::api::DraftStatus {
    let response = router
        .oneshot(request("GET", routes::EFFECT_DRAFT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_value(json(response).await).expect("a DraftStatus")
}

#[tokio::test]
async fn a_draft_runs_on_the_lights_and_stop_puts_the_prior_effect_back() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    let prior = color("#112233");
    prior_effect(&app, "solid", prior.clone()).await;
    assert_eq!(running(&engine).0.as_deref(), Some("solid"));

    let props = serde_json::json!({ "tint": { "type": "color", "value": "#ff0000" } });
    let response = put_draft(router.clone(), MOVING, props.clone()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let status: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(response).await).expect("a DraftStatus");
    let hash = canvas_daemon::user_effects::source_hash(MOVING);
    assert!(status.active, "the draft is on");
    assert_eq!(status.id.as_deref(), Some(format!("draft:{hash}").as_str()));
    assert_eq!(status.source_hash.as_deref(), Some(hash.as_str()));
    assert_eq!(status.props.len(), 1, "the props are reported: {:?}", status.props);
    assert_eq!(status.heartbeat_ms, 5_000);
    assert_eq!(status.lease_ms, 15_000);
    assert!(status.lease_remaining_ms > 0, "the lease is running");

    let (id, engine_props) = running(&engine);
    assert_eq!(id.as_deref(), Some(format!("draft:{hash}").as_str()));
    assert_eq!(engine_props.len(), 1, "the draft was handed to the engine with its props");

    // The same draft is reported for a reload.
    let state = draft_state(router.clone()).await;
    assert!(state.active);
    assert_eq!(state.id, status.id);

    let response = router
        .clone()
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let stopped: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(response).await).expect("a DraftStatus");
    assert!(!stopped.active, "the draft is over");

    let (id, engine_props) = running(&engine);
    assert_eq!(id.as_deref(), Some("solid"), "the prior effect is back");
    assert_eq!(engine_props, prior, "with the props it had");
    assert!(!draft_state(router).await.active);
}

#[tokio::test]
async fn a_beat_renews_the_lease_and_a_beat_after_the_lease_still_runs() {
    let (router, app, engine, _home, _folder, clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;

    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    clock.advance(std::time::Duration::from_secs(10));
    // A second draft replaces the code but keeps the visit: the prior is still solid.
    let changed = MOVING.replace("#ffcc00", "#00ff00");
    assert_eq!(put_draft(router.clone(), &changed, serde_json::json!({})).await.status(), StatusCode::OK);
    clock.advance(std::time::Duration::from_secs(10));

    let state = draft_state(router.clone()).await;
    assert!(state.active, "the second beat renewed the lease");
    assert_eq!(
        state.source_hash.as_deref(),
        Some(canvas_daemon::user_effects::source_hash(&changed).as_str())
    );
    assert_eq!(running(&engine).0.as_deref(), Some(format!("draft:{}", canvas_daemon::user_effects::source_hash(&changed)).as_str()));

    // Sixteen seconds after the last beat the lease is over: the prior effect is back.
    clock.advance(std::time::Duration::from_secs(16));
    assert!(!draft_state(router).await.active);
    assert_eq!(running(&engine).0.as_deref(), Some("solid"));
}

/// A PUT to the draft route with a page epoch and sequence, as the editor now sends (#917).
async fn put_draft_epoch(
    router: axum::Router,
    html: &str,
    epoch: &str,
    seq: u64,
) -> (StatusCode, canvas_proto::api::DraftStatus) {
    let body = serde_json::json!({ "html": html, "props": {}, "epoch": epoch, "seq": seq }).to_string();
    let response = router
        .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &body))
        .await
        .expect("the router answers");
    let status = response.status();
    let parsed: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(response).await).expect("a DraftStatus");
    (status, parsed)
}

/// #917: two windows' HTML drafts in both orders. The newest page's beat lands; an older
/// page's later beat, and an older sequence from the owning page, answer `applied: false`
/// and leave the newer draft on the lights. A DELETE from the losing page ends nothing.
#[tokio::test]
async fn two_windows_html_drafts_keep_the_newer_one_in_both_orders() {
    let changed = MOVING.replace("#ffcc00", "#00ff00");
    let older = "1111111111111111";
    let newer = "2222222222222222";
    for (first, second) in [(older, newer), (newer, older)] {
        let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
        prior_effect(&app, "solid", color("#112233")).await;
        let first_html = if first == newer { &changed } else { MOVING };
        let second_html = if second == newer { &changed } else { MOVING };
        let (status, first_answer) = put_draft_epoch(router.clone(), first_html, first, 1).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(first_answer.applied, Some(true), "the first page's draft lands");
        assert_eq!(first_answer.epoch.as_deref(), Some(first));
        let (status, second_answer) = put_draft_epoch(router.clone(), second_html, second, 1).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(second_answer.applied, Some(true), "the second page's draft lands: it was seen later");
        // The first page again, with a higher sequence of its own: still superseded.
        let (status, stale) = put_draft_epoch(router.clone(), first_html, first, 2).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stale.applied, Some(false), "an older page never takes the draft back");
        assert_eq!(
            stale.source_hash.as_deref(),
            Some(canvas_daemon::user_effects::source_hash(second_html).as_str()),
            "the newer draft is still on the lights"
        );
        assert_eq!(
            running(&engine).0.as_deref(),
            Some(format!("draft:{}", canvas_daemon::user_effects::source_hash(second_html)).as_str())
        );
        // The owning page's own stale sequence is dropped too.
        let (status, stale_seq) = put_draft_epoch(router.clone(), second_html, second, 1).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stale_seq.applied, Some(false), "a sequence already seen is dropped");
        // The losing page's Stop ends nothing; the owner's Stop does.
        let lost = router
            .clone()
            .oneshot(request("DELETE", &format!("{}?epoch={first}", routes::EFFECT_DRAFT)))
            .await
            .expect("the router answers");
        let lost: canvas_proto::api::DraftStatus =
            serde_json::from_value(json(lost).await).expect("a DraftStatus");
        if first == older {
            assert_eq!(lost.applied, Some(false), "the older page does not own the draft");
            assert!(lost.active, "the newer draft keeps running");
        }
        let owned = router
            .clone()
            .oneshot(request("DELETE", &format!("{}?epoch={second}", routes::EFFECT_DRAFT)))
            .await
            .expect("the router answers");
        let owned: canvas_proto::api::DraftStatus =
            serde_json::from_value(json(owned).await).expect("a DraftStatus");
        assert_eq!(owned.applied, Some(true), "the owning page's Stop lands");
        assert!(!owned.active, "the draft is over");
    }
}

/// #917 round 2: a refused PUT takes no ownership. Window B presses Try on a broken effect
/// while A's draft is running: B is refused, and A beats on, owns the route and can Stop it.
#[tokio::test]
async fn a_refused_put_leaves_the_running_draft_and_its_owner_alone() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    let owner = "aaaaaaaaaaaaaaaa";
    let (status, answer) = put_draft_epoch(router.clone(), MOVING, owner, 1).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer.applied, Some(true), "the owner's draft lands");

    let broken = "<head><title>Syntax</title></head><body><canvas id=\"c\"></canvas></body><script>\nvar c = document.getElementById('c');\nvar ctx = c.getContext('2d');\nvar = ;\n</script>";
    let refused_body =
        serde_json::json!({ "html": broken, "props": {}, "epoch": "bbbbbbbbbbbbbbbb", "seq": 1 }).to_string();
    let refused = router
        .clone()
        .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &refused_body))
        .await
        .expect("the router answers")
        .status();
    assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY, "the broken source is refused");

    let (status, beat) = put_draft_epoch(router.clone(), MOVING, owner, 2).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(beat.applied, Some(true), "the owner's next beat still applies");
    assert_eq!(
        running(&engine).0.as_deref(),
        Some(format!("draft:{}", canvas_daemon::user_effects::source_hash(MOVING)).as_str()),
        "the owner's draft is still on the lights"
    );
    let stopped = router
        .clone()
        .oneshot(request("DELETE", &format!("{}?epoch={owner}", routes::EFFECT_DRAFT)))
        .await
        .expect("the router answers");
    let stopped: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(stopped).await).expect("a DraftStatus");
    assert_eq!(stopped.applied, Some(true), "the owner's Stop still ends its draft");
}

/// #917 round 2: a refused PUT with nothing running leaves no owner behind, so an epoch-less
/// PUT (the command line) still works.
#[tokio::test]
async fn a_refused_put_with_nothing_running_leaves_no_owner_behind() {
    let (router, app, _engine, _home, _folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    let broken = "<head><title>Syntax</title></head><body><canvas id=\"c\"></canvas></body><script>\nvar c = document.getElementById('c');\nvar ctx = c.getContext('2d');\nvar = ;\n</script>";
    let refused_body =
        serde_json::json!({ "html": broken, "props": {}, "epoch": "bbbbbbbbbbbbbbbb", "seq": 1 }).to_string();
    let refused = router
        .clone()
        .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &refused_body))
        .await
        .expect("the router answers")
        .status();
    assert_eq!(refused, StatusCode::UNPROCESSABLE_ENTITY, "the broken source is refused");

    // An epoch-less PUT (the command line) is not locked out by the refused window's visit.
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    let state = draft_state(router.clone()).await;
    assert!(state.active, "the epoch-less draft is on the lights");
    // And the refused window itself lands when its source is fixed.
    let changed = MOVING.replace("#ffcc00", "#00ff00");
    let (status, answer) = put_draft_epoch(router.clone(), &changed, "bbbbbbbbbbbbbbbb", 2).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer.applied, Some(true), "the refused window's fixed source lands on a retry");
}

#[tokio::test]
async fn a_draft_whose_lease_runs_out_restores_the_prior_effect() {
    let (router, app, engine, _home, _folder, clock) = build_with_clock().await;
    let prior = color("#224466");
    prior_effect(&app, "solid", prior.clone()).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    assert_eq!(
        running(&engine).0,
        Some(format!("draft:{}", canvas_daemon::user_effects::source_hash(MOVING)))
    );

    clock.advance(canvas_proto::consts::DRAFT_LEASE);
    assert!(!draft_state(router).await.active, "the lease ran out");
    let (id, props) = running(&engine);
    assert_eq!(id.as_deref(), Some("solid"), "the prior effect is back");
    assert_eq!(props, prior, "with the props it had");
}

#[tokio::test]
async fn a_saved_activation_ends_the_draft_without_restoring_it() {
    let (router, app, engine, _home, _folder, clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);

    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            &routes::EFFECT_ACTIVATE.replace("{id}", "gradient"),
            r#"{"props": {}, "preset": null}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(running(&engine).0.as_deref(), Some("gradient"));

    // The draft is gone, and time passing does not bring the old effect back.
    assert!(!draft_state(router.clone()).await.active);
    clock.advance(canvas_proto::consts::DRAFT_LEASE * 2);
    assert!(!draft_state(router).await.active);
    assert_eq!(
        running(&engine).0.as_deref(),
        Some("gradient"),
        "the owner chose gradient; nothing restored solid over it"
    );
}

/// A scene that cannot be built leaves the lights dark and the takeover over: the build task
/// died, so nothing is left on the takeover.
#[tokio::test]
async fn a_failed_scene_build_leaves_the_lights_dark_and_the_takeover_over() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    assert!(!app.scene.held().takeover.is_empty(), "the draft holds the lights");

    // The engine panics on the next scene: the build task dies with it.
    engine
        .panic_on_set_scene
        .store(1, std::sync::atomic::Ordering::SeqCst);

    // The activation ends the draft: the whole scene goes on again.
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            "/api/v1/effects/solid/activate",
            &serde_json::json!({ "props": {}, "preset": null }).to_string(),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    // The takeover is over and the groups are dark: the failure is named.
    assert!(app.scene.held().takeover.is_empty(), "the takeover is over");
    let failures = app.scene.failures();
    assert!(!failures.is_empty(), "the failure is named: {failures:?}");
    assert_eq!(running(&engine).0, None, "the groups are dark");
}

/// Without a scene on the lights the props route is refused while a draft runs: the draft's
#[tokio::test]
async fn a_bad_draft_leaves_the_running_draft_alone() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    let hash = canvas_daemon::user_effects::source_hash(MOVING);

    let response = put_draft(router.clone(), NO_SCRIPT, serde_json::json!({})).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let message = json(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("parse"), "the parser's message is kept: {message}");

    let state = draft_state(router).await;
    assert!(state.active, "the good draft still runs");
    assert_eq!(state.source_hash.as_deref(), Some(hash.as_str()));
    assert_eq!(running(&engine).0, Some(format!("draft:{hash}")));
}

#[tokio::test]
async fn a_beat_with_new_props_updates_the_lights_without_a_reload() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    assert!(running(&engine).1.is_empty(), "no props on the first beat");

    let response = put_draft(
        router.clone(),
        MOVING,
        serde_json::json!({ "tint": { "type": "color", "value": "#ff0000" } }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let state: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(response).await).expect("a DraftStatus");
    assert_eq!(state.id.as_deref(), Some(format!("draft:{}", canvas_daemon::user_effects::source_hash(MOVING)).as_str()));
    let (id, props) = running(&engine);
    assert_eq!(id, state.id, "the same draft still runs");
    assert_eq!(props.len(), 1, "the new props reached the engine: {props:?}");
}

#[tokio::test]
async fn a_draft_stop_puts_the_active_scene_back() {
    let (router, _app, engine, _home, _folder, _clock) = build_with_clock().await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    let hash = canvas_daemon::user_effects::source_hash(MOVING);
    assert_eq!(
        running(&engine).0.as_deref(),
        Some(format!("draft:{hash}").as_str()),
        "the draft is on the lights"
    );
    assert_eq!(
        router
            .clone()
            .oneshot(request("DELETE", routes::EFFECT_DRAFT))
            .await
            .expect("the router answers")
            .status(),
        StatusCode::OK
    );
    let (id, props) = running(&engine);
    assert_eq!(id.as_deref(), Some("solid"), "the active scene is back");
    assert_eq!(
        props,
        canvas_proto::props::Props::new(),
        "the scene's own values are back"
    );
}

#[tokio::test]
async fn a_frame_that_never_returns_is_stopped_and_the_api_still_answers() {
    let runaway = r##"<head><title>Runaway frame</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#00ff00";
  ctx.fillRect(0, 0, 320, 200);
  function draw() { while (true) {} }
  window.requestAnimationFrame(draw);
</script>"##;
    let (router, _app, _home, _folder) = build().await;
    let pending = tokio::spawn(post_preview(router.clone(), preview_body(runaway, serde_json::json!({}))));
    // The API answers while the preview's frame is stopped at its deadline on a blocking
    // thread: the render loop's thread is not the API's.
    let status = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::STATUS)
                .header("host", "127.0.0.1:9430")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(status.status(), StatusCode::OK);

    // A frame is given one whole frame at the slowest rate (100 ms), so the render is bounded.
    let response = tokio::time::timeout(std::time::Duration::from_secs(60), pending)
        .await
        .expect("the preview answers; the runaway frame does not hold it")
        .expect("the task ends");
    assert_eq!(response.status(), StatusCode::OK, "the last good loop is still served");
    let answer = json(response).await;
    let errors = answer["errors"].as_array().expect("errors");
    assert!(
        errors.iter().any(|e| e["message"].as_str().unwrap_or_default().contains("ran longer than")),
        "the frame deadline is reported: {errors:?}"
    );
    assert_eq!(thumbnail(&answer).len(), 6 + 24 * 64 * 40 * 3);
}

#[tokio::test]
async fn a_draft_writes_nothing_to_the_saved_files_or_the_effects_folder() {
    let (router, app, engine, home, folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    {
        let store = app.store.read().await;
        store.save_effects().expect("effects.json is written");
        store.save_scenes().expect("scenes.json is written");
    }
    let snapshot = || {
        let effects = std::fs::read(home.path.join("effects.json")).expect("effects.json");
        let scenes = std::fs::read(home.path.join("scenes.json")).expect("scenes.json");
        let files: Vec<String> = std::fs::read_dir(&folder)
            .expect("the effects folder")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        (effects, scenes, files)
    };
    let before = snapshot();

    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    assert!(draft_state(router.clone()).await.active);
    // A beat with new code rebuilds the draft; it still saves nothing.
    assert_eq!(
        put_draft(router.clone(), &MOVING.replace("#ffcc00", "#00ff00"), serde_json::json!({}))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        router
            .clone()
            .oneshot(request("DELETE", routes::EFFECT_DRAFT))
            .await
            .expect("the router answers")
            .status(),
        StatusCode::OK
    );

    assert_eq!(snapshot(), before, "a draft never writes the effects or scenes file");
    assert!(running(&engine).0.as_deref() == Some("solid"));
    let plays = app.store.read().await.scenes.scenes.iter().flat_map(|s| s.groups.iter()).any(
        |group| matches!(&group.plays,
            canvas_proto::scene::Plays::Effect { effect, .. } if effect == "solid"),
    );
    assert!(plays, "the draft never became a group's effect");
}

#[tokio::test]
async fn a_draft_body_over_the_limit_is_refused() {
    let (router, _app, _engine, _home, _folder, _clock) = build_with_clock().await;
    // The html is exactly the body's cap; the JSON wrapper around it puts the body over.
    let html = "a".repeat(canvas_daemon::api::effects::IMPORT_BODY_LIMIT);
    let response = put_draft(router, &html, serde_json::json!({})).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn the_draft_route_needs_the_token() {
    let (router, _app, _engine, _home, _folder, _clock) = build_with_clock().await;
    for method in ["GET", "PUT", "DELETE"] {
        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(routes::EFFECT_DRAFT)
                    .header("host", "127.0.0.1:9430")
                    .body(Body::empty())
                    .expect("the request builds"),
            )
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method}");
    }
}

#[tokio::test]
async fn a_draft_with_a_syntax_error_is_refused() {
    let broken = "<head><title>Syntax</title></head><body><canvas id=\"c\"></canvas></body><script>\nvar c = document.getElementById('c');\nvar ctx = c.getContext('2d');\nvar = ;\n</script>";
    let (router, _app, _home, _folder) = build().await;
    let response = post_preview(router, preview_body(broken, serde_json::json!({}))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let message = json(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("eval_script:4"), "the runtime's line is kept: {message}");
}
// ---------------------------------------------------------------- round-1 fixes

/// Writes a user effect into the folder and rescans, so the library has it.
fn add_user_effect(app: &Arc<App>, folder: &std::path::Path, file: &str, html: &str) {
    std::fs::write(folder.join(file), html).expect("the effect is written");
    app.user_effects.rescan(folder);
}

#[tokio::test]
async fn deleting_a_drafts_prior_ends_the_draft_at_once() {
    let (router, app, engine, _home, folder, _clock) = build_with_clock().await;
    add_user_effect(&app, &folder, "foo.html", MOVING);
    prior_effect(&app, "html:foo", canvas_proto::props::Props::new()).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);

    // The prior's file goes through the route while the draft holds the lights. The draft is
    // in memory only, and deleting what the lights show is what the owner asked for, so the
    // draft ends here (the group of the scene goes dark) instead of the route refusing with a
    // 409.
    let deleted = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/html:foo"))
        .await
        .expect("the router answers");
    assert_eq!(deleted.status(), StatusCode::OK);
    let answer = json(deleted).await;
    let note = answer["draft_ended"]["note"].as_str().unwrap_or_default();
    assert!(
        note.contains("html:foo"),
        "the delete answer says what happened: {answer}"
    );

    let state = draft_state(router.clone()).await;
    assert!(!state.active, "the delete ended the draft");
    assert_eq!(running(&engine).0, None, "the group of the scene is dark");
    let stopped = router
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .expect("the router answers");
    assert_eq!(stopped.status(), StatusCode::OK, "a Stop after the delete is a no-op");
}

#[tokio::test]
async fn a_playing_effect_delete_is_refused_until_force() {
    let (router, app, _engine, _home, folder, _clock) = build_with_clock().await;
    add_user_effect(&app, &folder, "foo.html", MOVING);
    prior_effect(&app, "html:foo", canvas_proto::props::Props::new()).await;

    // A group of a scene plays it: the delete is refused and names the scene, and the file stays.
    let refused = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/html:foo"))
        .await
        .expect("the router answers");
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    let answer = json(refused).await;
    let message = answer["message"].as_str().unwrap_or_default();
    assert_eq!(
        message,
        "foo plays in Everything. Delete it anyway and the groups that play it go dark."
    );
    assert!(folder.join("foo.html").exists(), "the refused delete removed no file");

    // Delete anyway: the API's force flag removes it.
    let forced = router
        .oneshot(request("DELETE", "/api/v1/effects/html:foo?force=true"))
        .await
        .expect("the router answers");
    assert_eq!(forced.status(), StatusCode::OK);
    let answer = json(forced).await;
    assert_eq!(answer["id"], serde_json::json!("html:foo"));
    assert!(!folder.join("foo.html").exists(), "the forced delete removed the file");
}

#[tokio::test]
async fn deleting_an_effect_without_a_draft_says_nothing_about_one() {
    let (router, app, _engine, _home, folder, _clock) = build_with_clock().await;
    add_user_effect(&app, &folder, "bar.html", MOVING);
    let response = router
        .oneshot(request("DELETE", "/api/v1/effects/html:bar"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let answer = json(response).await;
    assert_eq!(answer["id"], serde_json::json!("html:bar"));
    assert!(
        answer.get("draft_ended").is_none(),
        "no draft ended, so the answer says nothing about one: {answer}"
    );
}

#[tokio::test]
async fn a_prior_that_vanishes_ends_the_draft_on_expiry() {
    let (router, app, engine, _home, folder, clock) = build_with_clock().await;
    add_user_effect(&app, &folder, "foo.html", MOVING);
    prior_effect(&app, "html:foo", canvas_proto::props::Props::new()).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);

    // The file goes behind the daemon's back (Explorer, a sync client): the rescan drops it
    // from the library while the draft still holds the lights.
    std::fs::remove_file(folder.join("foo.html")).expect("the effect file is removed");
    app.user_effects.rescan(&folder);

    clock.advance(canvas_proto::consts::DRAFT_LEASE);
    let state = draft_state(router).await;
    assert!(!state.active, "the lease ended the draft instead of stranding it");
    let note = state.note.as_deref().unwrap_or_default();
    assert!(note.contains("html:foo"), "the expiry answer says what happened: {note}");
    assert_eq!(
        running(&engine).0,
        None,
        "the scene's group cannot build its effect, so it is dark"
    );
}

#[tokio::test]
async fn a_prior_that_vanishes_stop_answers_200_with_a_note() {
    let (router, app, engine, _home, folder, _clock) = build_with_clock().await;
    add_user_effect(&app, &folder, "foo.html", MOVING);
    prior_effect(&app, "html:foo", canvas_proto::props::Props::new()).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    std::fs::remove_file(folder.join("foo.html")).expect("the effect file is removed");
    app.user_effects.rescan(&folder);

    let response = router
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "Stop answers 200, not 500");
    let body = json(response).await;
    assert_eq!(body["active"], serde_json::json!(false));
    let note = body["note"].as_str().unwrap_or_default();
    assert!(note.contains("html:foo"), "the note names the effect: {note}");
    assert_eq!(running(&engine).0, None, "the group of the scene is dark");
}

#[tokio::test]
async fn a_prior_that_vanishes_stop_after_an_expiry_still_answers_200() {
    let (router, app, engine, _home, folder, clock) = build_with_clock().await;
    add_user_effect(&app, &folder, "foo.html", MOVING);
    prior_effect(&app, "html:foo", canvas_proto::props::Props::new()).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    std::fs::remove_file(folder.join("foo.html")).expect("the effect file is removed");
    app.user_effects.rescan(&folder);

    clock.advance(canvas_proto::consts::DRAFT_LEASE);
    let _ = canvas_daemon::draft::expire_if_due(&app).await;
    let response = router
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "Stop after an expiry answers 200");
    assert_eq!(running(&engine).0, None, "the group of the scene is dark");
}

#[tokio::test]
async fn the_onboarding_timer_does_not_touch_a_draft() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    assert_eq!(put_draft(router, MOVING, serde_json::json!({})).await.status(), StatusCode::OK);

    canvas_daemon::transient::restore(&app).await;
    assert_eq!(
        running(&engine).0,
        Some(format!("draft:{}", canvas_daemon::user_effects::source_hash(MOVING))),
        "the onboarding restore left the draft on the lights"
    );
}

#[tokio::test]
async fn a_draft_cancels_an_armed_onboarding_restore() {
    let (router, app, _engine, _home, _folder, _clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    canvas_daemon::transient::arm(&app, canvas_effects::onboard::HELLO_ID);
    assert!(app.transient.is_pending(), "the onboarding restore is armed");

    assert_eq!(put_draft(router, MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    assert!(
        !app.transient.is_pending(),
        "a draft started after the transient, so the transient must not restore over it"
    );
}


/// A user-effect builder whose next build waits for `go` once `block` is set, so a test can
/// hold an activation's apply open and interleave a PUT with it.
struct SlowBuild {
    block: Arc<std::sync::atomic::AtomicBool>,
    started: std::sync::mpsc::Receiver<()>,
    go: std::sync::mpsc::Sender<()>,
}

/// Like [`build_with_clock`], with a gated user-effect builder for activations and a fast fake
/// builder for drafts.
/// The app and the handles a slow-activation test reads back.
struct SlowActivation {
    router: axum::Router,
    app: Arc<App>,
    engine: Arc<FakeEngine>,
    folder: PathBuf,
    /// Kept alive for the whole test, so the temp folder outlives the app.
    _home: TempHome,
    slow: SlowBuild,
    draft_builds: Arc<std::sync::atomic::AtomicUsize>,
}

async fn build_slow_activation() -> SlowActivation {
    let home = TempHome::new();
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    let store = canvas_daemon::storage::Store::at(&home.path);
    let mut store = store;
    // The scene a draft takes over from: one group playing the solid effect (Scenes, 0.14.0:
    // the prior is the active scene).
    let (lights, scenes) = common::a_scene("solid", &canvas_proto::props::Props::new());
    store.lights = lights;
    store.scenes = scenes;
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let block = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (started_tx, started) = std::sync::mpsc::channel::<()>();
    let (go, go_rx) = std::sync::mpsc::channel::<()>();
    let go_rx = Arc::new(std::sync::Mutex::new(go_rx));
    let user_builder: canvas_daemon::user_effects::Builder = {
        let block = block.clone();
        let go_rx = go_rx.clone();
        Arc::new(move |id: &str, _source: &str| {
            if block.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = started_tx.send(());
                let _ = go_rx.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).recv();
            }
            Ok(Box::new(common::FakeEffect::new(id)) as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    let draft_builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let draft_builder: canvas_daemon::user_effects::Builder = {
        let draft_builds = draft_builds.clone();
        Arc::new(move |id: &str, _source: &str| {
            draft_builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Box::new(common::FakeEffect::new(id)) as Box<dyn canvas_proto::traits::Effect>)
        })
    };

    let mut app = App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.effects_dir = folder.clone();
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock(user_builder, &[]));
    let clock = TestClock::new();
    app.draft = canvas_daemon::draft::Draft::with_builder(clock.clock(), draft_builder);
    let app = Arc::new(app);
    // The scene runs, so the daemon is in scene mode: the activation plays on the groups of
    // the active scene, and the old layout path stays out of the engine.
    canvas_daemon::scenes::apply_active(&app, false).await;
    SlowActivation {
        router: api::router(app.clone()),
        app,
        engine,
        folder,
        _home: home,
        slow: SlowBuild { block, started, go },
        draft_builds,
    }
}

#[tokio::test]
async fn a_put_waits_for_an_activation_that_ends_the_draft() {
    let SlowActivation { router, app, engine, folder, slow, draft_builds, _home } = build_slow_activation().await;
    add_user_effect(&app, &folder, "slow.html", MOVING);
    assert!(
        app.user_effects.schemas().iter().any(|s| s.id == "html:slow"),
        "the slow effect is in the library"
    );
    prior_effect(&app, "solid", color("#112233")).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);

    let SlowBuild { block, started, go } = slow;
    block.store(true, std::sync::atomic::Ordering::SeqCst);
    let activate = tokio::spawn({
        let router = router.clone();
        async move {
            router
                .oneshot(request_with_body(
                    "POST",
                    &routes::EFFECT_ACTIVATE.replace("{id}", "html:slow"),
                    r#"{"props": {}, "preset": null}"#,
                ))
                .await
                .expect("the router answers")
        }
    });
    // The activation is inside its build: the draft is already ended and the gate is held.
    tokio::task::spawn_blocking(move || started.recv_timeout(std::time::Duration::from_secs(10)))
        .await
        .expect("the wait ends")
        .expect("the activation's build started");

    // The first draft's own build is not what this test counts.
    draft_builds.store(0, std::sync::atomic::Ordering::SeqCst);
    let changed = MOVING.replace("#ffcc00", "#00ff00");
    let hash = canvas_daemon::user_effects::source_hash(&changed);
    let put_router = router.clone();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let put = tokio::spawn(async move {
        let _ = entered_tx.send(());
        put_draft(put_router, &changed, serde_json::json!({})).await
    });
    entered_rx.await.expect("the PUT task started");
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(!put.is_finished(), "the PUT waits while the activation holds the draft gate");
    assert_eq!(
        draft_builds.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the draft does not build while the activation holds the gate"
    );
    go.send(()).expect("the build is released");
    assert_eq!(activate.await.expect("the task ends").status(), StatusCode::OK);
    assert_eq!(put.await.expect("the task ends").status(), StatusCode::OK);
    assert_eq!(
        draft_builds.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "exactly one draft build, after the activation finished"
    );

    assert_eq!(
        running(&engine).0,
        Some(format!("draft:{hash}")),
        "the PUT that waited is the last thing on the lights"
    );
    assert!(draft_state(router).await.active, "and its slot is the one reported");
}
#[tokio::test]
async fn at_most_two_previews_render_at_once() {
    let runaway_frame = r##"<head><title>Slow</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#00ff00";
  ctx.fillRect(0, 0, 320, 200);
  function draw() { while (true) {} }
  window.requestAnimationFrame(draw);
</script>"##;
    let (router, _app, _home, _folder) = build().await;
    let mut pending = Vec::new();
    for _ in 0..3 {
        pending.push(tokio::spawn(post_preview(
            router.clone(),
            preview_body(runaway_frame, serde_json::json!({})),
        )));
    }
    let mut ok = 0;
    let mut busy = 0;
    let mut retry_after = None;
    for task in pending {
        let response = task.await.expect("the request task ends");
        match response.status() {
            StatusCode::OK => ok += 1,
            StatusCode::SERVICE_UNAVAILABLE => {
                busy += 1;
                retry_after = response
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
            }
            other => panic!("unexpected status {other}"),
        }
    }
    assert!(ok <= 2, "at most two previews render at once, got {ok}");
    assert!(busy >= 1, "the third preview is refused while two run");
    assert_eq!(retry_after.as_deref(), Some("1"), "the busy answer says when to retry");
}

#[tokio::test]
async fn a_put_after_the_lease_starts_a_new_draft_with_the_current_prior() {
    let (router, app, engine, _home, _folder, clock) = build_with_clock().await;
    prior_effect(&app, "solid", color("#112233")).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);

    // The saved effect changes while the lease runs out, as an edit outside the editor would.
    {
        let mut store = app.store.write().await;
        if let Some(scene) = store.scenes.scenes.first_mut() {
            if let Some(group) = scene.groups.first_mut() {
                group.plays = canvas_proto::scene::Plays::Effect {
                    effect: "gradient".to_string(),
                    props: canvas_proto::props::Props::new(),
                };
            }
        }
    }
    clock.advance(canvas_proto::consts::DRAFT_LEASE);

    // The same source, after the lease: the dead draft must not be renewed.
    let response = put_draft(router.clone(), MOVING, serde_json::json!({})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let state: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(response).await).expect("a DraftStatus");
    assert!(state.active);
    assert!(state.lease_remaining_ms > 0, "the new draft has a fresh lease");

    // Stopping it puts back what the scene names now, not what the dead draft took over from.
    assert_eq!(
        router
            .oneshot(request("DELETE", routes::EFFECT_DRAFT))
            .await
            .expect("the router answers")
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        running(&engine).0.as_deref(),
        Some("gradient"),
        "the new draft's prior is the scene in force when it started"
    );
}

#[tokio::test]
async fn a_draft_put_with_a_syntax_error_carries_its_line() {
    let broken = "<head><title>Syntax</title></head><body><canvas id=\"c\"></canvas></body><script>\nvar c = document.getElementById('c');\nvar ctx = c.getContext('2d');\nvar = ;\n</script>";
    let (router, _app, _engine, _home, _folder, _clock) = build_with_clock().await;
    let response = put_draft(router, broken, serde_json::json!({})).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(body["line"], serde_json::json!(4), "the 422 carries the line: {body}");
    assert_eq!(body["column"], serde_json::json!(5), "and the column: {body}");
}

#[tokio::test]
async fn the_sweepers_ending_keeps_its_note_for_a_later_get() {
    let (router, app, engine, _home, folder, clock) = build_with_clock().await;
    add_user_effect(&app, &folder, "foo.html", MOVING);
    prior_effect(&app, "html:foo", canvas_proto::props::Props::new()).await;
    assert_eq!(put_draft(router.clone(), MOVING, serde_json::json!({})).await.status(), StatusCode::OK);
    std::fs::remove_file(folder.join("foo.html")).expect("the effect file is removed");
    app.user_effects.rescan(&folder);
    clock.advance(canvas_proto::consts::DRAFT_LEASE);

    // What the sweeper does on a tick: call `expire_if_due` and throw its outcome away.
    let _ = canvas_daemon::draft::expire_if_due(&app).await;

    let state = draft_state(router).await;
    assert!(!state.active, "the sweeper ended the draft");
    let note = state.note.as_deref().unwrap_or_default();
    assert!(
        note.contains("html:foo"),
        "the GET after the sweeper still says what happened: {note:?}"
    );
    assert_eq!(running(&engine).0, None, "the group of the scene is dark");
}

// ---------------------------------------------------------------- #94

/// Waits until `check` is true, for at most ten seconds. The test waits for the daemon's
/// task; it does not measure how long it took.
async fn wait_until(mut check: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline {
        if check() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("the condition did not come true");
}

/// Waits until the engine runs the draft of `source`, and says so when it does not come.
async fn wait_for_draft(engine: &FakeEngine, source: &str) {
    let id = format!("draft:{}", canvas_daemon::user_effects::source_hash(source));
    wait_until(|| running(engine).0.as_deref() == Some(id.as_str())).await;
}

/// The moving effect padded with a comment to exactly `size` bytes: the same effect, with
/// the room the HTML cap allows.
fn padded_effect(size: usize) -> String {
    let mut html = MOVING.to_string();
    let overhead = "<!--".len() + "-->".len();
    assert!(html.len() + overhead <= size, "the effect fits in the size");
    let filler = size - html.len() - overhead;
    html.push_str("<!--");
    html.push_str(&"x".repeat(filler));
    html.push_str("-->");
    assert_eq!(html.len(), size, "the padded effect is exactly the size");
    html
}

#[tokio::test]
async fn an_import_ends_the_draft_on_the_lights() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    let prior = color("#112233");
    prior_effect(&app, "solid", prior.clone()).await;
    assert_eq!(
        put_draft(router.clone(), MOVING, serde_json::json!({}))
            .await
            .status(),
        StatusCode::OK
    );
    assert!(
        draft_state(router.clone()).await.active,
        "the draft is on the lights"
    );

    // A bundle that brings an effect of its own in the active layout.
    let mut bundle = json(
        router
            .clone()
            .oneshot(request("GET", routes::CONFIG_EXPORT))
            .await
            .expect("the router answers"),
    )
    .await;
    // In scene mode the import plays the bundle's scenes, so the bundle's own effect goes there too.
    bring_gradient_in_scenes(&mut bundle);
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::CONFIG_IMPORT,
            &bundle.to_string(),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the bundle imports");

    // The import swapped the layout under the draft, so the draft is over: it must not end
    // later and put the effect from before the import back over the imported one (#94).
    assert!(
        !draft_state(router.clone()).await.active,
        "the import ended the draft"
    );
    // The ending went the normal way: the scene that was in force went back, and the import
    // then brought its own store, whose scene plays now (#94).
    let (id, _props) = running(&engine);
    assert_ne!(
        id.as_deref(),
        Some("solid"),
        "the pre-import scene is not put back over the imported one"
    );
}

#[tokio::test]
async fn a_draft_put_in_the_gap_of_an_import_reads_the_imported_layout() {
    let (router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    // The layout in force before the import names "solid".
    prior_effect(&app, "solid", color("#112233")).await;
    // A draft is on the lights when the import starts: the import ends it and puts "solid"
    // back, the normal way.
    assert_eq!(
        put_draft(router.clone(), MOVING, serde_json::json!({}))
            .await
            .status(),
        StatusCode::OK
    );

    // The bundle brings an active layout with an effect of its own.
    let mut bundle = json(
        router
            .clone()
            .oneshot(request("GET", routes::CONFIG_EXPORT))
            .await
            .expect("the router answers"),
    )
    .await;
    // In scene mode the import plays the bundle's scenes, so the bundle's own effect goes there too.
    bring_gradient_in_scenes(&mut bundle);

    // The seam: the import waits between the end of the draft and the swap of the store.
    let seam = Arc::new(canvas_daemon::api::settings::ImportSeam::new());
    app.set_import_seam(seam.clone());

    let import = tokio::spawn({
        let router = router.clone();
        let body = bundle.to_string();
        async move {
            router
                .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &body))
                .await
                .expect("the router answers")
        }
    });
    // The import is at the seam: between the end of the draft and the swap of the store.
    seam.wait_until_reached().await;

    // Does the import hold the draft gate there? It does when the end of the draft, the
    // swap of the store and the layout that goes with it are one step (#94). A PUT that
    // goes in the gap then waits for the import to finish and reads the layout the import
    // brought in. When the import does not hold the gate, the PUT in the gap reads the
    // layout that is in force now, and its later restore puts that effect back over the
    // imported one.
    let gate_held = app.draft.gate().try_lock().is_err();

    // The PUT goes in the gap, with a source of its own, so the draft it leaves is that
    // one and not the draft the import ended.
    let put = tokio::spawn({
        let router = router.clone();
        async move { put_draft(router, FLAT, serde_json::json!({})).await }
    });
    if !gate_held {
        // Nothing holds the PUT off, so its draft lands, with the prior the layout in
        // force now names.
        wait_for_draft(&engine, FLAT).await;
    }

    // The import goes on.
    seam.go();
    let response = import.await.expect("the import task ends");
    assert_eq!(response.status(), StatusCode::OK, "the bundle imports");
    let response = put.await.expect("the put task ends");
    assert_eq!(response.status(), StatusCode::OK, "the draft in the gap is accepted");

    // The draft ends: its prior goes back on the lights.
    let response = router
        .clone()
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the draft stops");

    // The lights show the imported scene, not the effect of the layout that was in force
    // before the import (#94). The prior is the active scene now, and the import brought a
    // store of its own.
    let (id, _props) = running(&engine);
    assert_ne!(
        id.as_deref(),
        Some("solid"),
        "the pre-import scene is not put back over the imported one"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn a_broken_effect_file_over_the_cap_is_refused() {
    use std::os::windows::fs::OpenOptionsExt;

    let (router, app, _home, folder) = build().await;
    // A file that does not parse (so it is not in the library and the source route falls
    // back to the file) and is over the library's read cap. It is sparse and held with every
    // share mode off, so an open would fail: the 422 below proves the length was checked
    // before any read, and the answer says the size and the limit in plain words.
    let path = folder.join("big.html");
    let file = std::fs::File::create(&path).expect("the sparse file is created");
    file.set_len(1024 * 1024 * 1024).expect("the file is one GiB without the bytes");
    drop(file);
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("the file is held with every share mode off");
    app.user_effects.rescan(&folder);
    assert!(
        app.user_effects
            .schemas()
            .iter()
            .all(|s| s.id != "html:big"),
        "the file does not parse, so the route reads the file itself"
    );

    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:big/source"))
        .await
        .expect("the router answers");
    drop(held);
    assert_eq!(
        response.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "a file over the cap is refused with a validation error, not a 500"
    );
    let message = json(response).await["message"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        message.contains("1.0 GiB"),
        "the answer names the file's size: {message}"
    );
    assert!(
        message.contains("the limit is 8 MiB"),
        "the answer names the limit: {message}"
    );
    assert!(
        !message.contains("could not read"),
        "the file was opened and read: {message}"
    );
}

#[cfg(windows)]
#[tokio::test]
async fn a_locked_effect_file_answers_a_sentence_and_keeps_the_os_code_in_the_log() {
    use std::os::windows::fs::OpenOptionsExt;

    let (router, app, _home, folder) = build().await;
    // A file that does not parse, so the source route falls back to reading the file, held
    // with every share mode off: the read fails the way a file another program has open does.
    let path = folder.join("locked.html");
    std::fs::write(&path, "not an effect at all").expect("the file is written");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("the file is held with every share mode off");
    app.user_effects.rescan(&folder);

    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:locked/source"))
        .await
        .expect("the router answers");
    drop(held);
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let message = json(response).await["message"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        message.starts_with("The file for locked could not be read:"),
        "the answer is an authored sentence that names the effect: {message}"
    );
    assert!(
        !message.contains("os error") && !message.contains("locked.html"),
        "the OS code and the path stay in the log: {message}"
    );
}

#[tokio::test]
async fn a_file_that_is_not_text_answers_a_sentence_and_keeps_the_encoding_detail_in_the_log() {
    let (router, app, _home, folder) = build().await;
    // A file that does not parse, so the source route falls back to reading the file, and
    // whose bytes are not UTF-8: the editor cannot show them as code.
    let path = folder.join("binary.html");
    std::fs::write(&path, [0xff, 0xfe, 0x00, 0x80]).expect("the file is written");
    app.user_effects.rescan(&folder);

    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:binary/source"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let message = json(response).await["message"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        message.starts_with("The file for binary is not text"),
        "the answer is an authored sentence that names the effect: {message}"
    );
    assert!(
        !message.contains("UTF-8") && !message.contains("binary.html"),
        "the encoding detail and the path stay in the log: {message}"
    );
}

#[tokio::test]
async fn a_preview_at_the_html_cap_is_rendered() {
    let (router, _app, _home, _folder) = build().await;
    let html = padded_effect(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES);
    let response = post_preview(router, preview_body(&html, serde_json::json!({}))).await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "the cap itself is allowed"
    );
}

#[tokio::test]
async fn a_preview_one_byte_over_the_html_cap_is_refused() {
    let (router, _app, _home, _folder) = build().await;
    let html = padded_effect(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES + 1);
    let response = post_preview(router, preview_body(&html, serde_json::json!({}))).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let message = json(response).await["message"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        message.contains("the limit is"),
        "the answer names the limit: {message}"
    );
}

#[tokio::test]
async fn a_draft_at_the_html_cap_runs() {
    let (router, _app, engine, _home, _folder, _clock) = build_with_clock().await;
    let html = padded_effect(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES);
    let response = put_draft(router, &html, serde_json::json!({})).await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "the cap itself is allowed"
    );
    assert!(
        running(&engine).0.is_some(),
        "the draft at the cap is on the lights"
    );
}

#[tokio::test]
async fn a_draft_one_byte_over_the_html_cap_is_refused() {
    let (router, _app, _engine, _home, _folder, _clock) = build_with_clock().await;
    let html = padded_effect(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES + 1);
    let response = put_draft(router, &html, serde_json::json!({})).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let message = json(response).await["message"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert!(
        message.contains("the limit is"),
        "the answer names the limit: {message}"
    );
}

#[tokio::test]
async fn a_panic_in_the_sweeper_does_not_stop_the_next_sweep() {
    let (router, app, engine, _home, _folder, clock) = build_with_clock().await;
    let prior = color("#112233");
    prior_effect(&app, "solid", prior.clone()).await;
    assert_eq!(
        put_draft(router.clone(), MOVING, serde_json::json!({}))
            .await
            .status(),
        StatusCode::OK
    );
    clock.advance(canvas_proto::consts::DRAFT_LEASE);

    // The restore that ends the draft panics: the sweep that runs into it dies with it.
    engine
        .panic_on_set_scene
        .store(1, std::sync::atomic::Ordering::SeqCst);
    canvas_daemon::draft::spawn_sweeper(app.clone());

    // The first sweep takes the draft and dies in the restore. The slot empties before the
    // restore runs (`draft.rs` `expire_locked`), so the wait is on the panic itself (#282).
    wait_until(|| {
        engine
            .set_scene_panics
            .load(std::sync::atomic::Ordering::SeqCst)
            > 0
    })
    .await;
    assert!(!app.draft.is_active());
    // The build task died with the panic: the groups go dark and the takeover is over, so the
    // lights are not left on the draft nothing owns.
    wait_until(|| app.scene.held().takeover.is_empty() && running(&engine).0.is_none()).await;
    assert!(
        !app.scene.failures().is_empty(),
        "the failure is named: {:?}",
        app.scene.failures()
    );
    assert_eq!(running(&engine).0, None, "the groups are dark");

    // The sweeper is still there: the next draft ends the same way, without a panic.
    engine
        .panic_on_set_scene
        .store(0, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        put_draft(router.clone(), MOVING, serde_json::json!({}))
            .await
            .status(),
        StatusCode::OK
    );
    clock.advance(canvas_proto::consts::DRAFT_LEASE);
    // The restore lands after the slot empties: wait for the engine, not the slot (#282).
    wait_until(|| running(&engine).0.as_deref() == Some("solid")).await;
    assert!(!app.draft.is_active());
    let (id, props) = running(&engine);
    assert_eq!(id.as_deref(), Some("solid"), "the second draft ended too");
    assert_eq!(props, prior, "with the props the prior effect had");

    app.shutting_down
        .store(1, std::sync::atomic::Ordering::SeqCst);
}

// Runs on the default current-thread runtime on purpose: the onboarding timer (armed at scale 0)
// first runs when the test yields after taking the gate, so the order below is fixed. The order is
// enforced by the held gate; `wait_until` polls only to see the timer reach it. A multi-thread
// flavor would race the timer against the gate.
#[tokio::test]
async fn a_stale_onboarding_timer_does_not_restore_over_a_rearmed_onboarding_effect() {
    let (_router, app, engine, _home, _folder, _clock) = build_with_clock().await;
    let prior = color("#112233");
    prior_effect(&app, "solid", prior.clone()).await;

    // The greeting is on the lights, the way the activate route leaves them, and its timer
    // is armed. Waits run at zero, so the timer fires on the next poll, not after hello's
    // run plus the grace.
    app.transient.set_time_scale(0.0);
    canvas_daemon::scenes::apply_takeover(
        &app,
        canvas_effects::onboard::HELLO_ID,
        &canvas_proto::Props::new(),
        None,
        canvas_daemon::takeover_builder(&app, canvas_effects::onboard::HELLO_ID),
    )
    .await
    .expect("hello applies");
    canvas_daemon::transient::arm(&app, canvas_effects::onboard::HELLO_ID);
    // The re-armed timer must not fire in this test, so waits run at the normal rate again.
    app.transient.set_time_scale(1.0);

    // The draft gate is held, so the timer's restore blocks on it.
    let gate = app.draft.gate().lock().await;
    // The timer has passed its own check: it is pending on the gate, with hello's generation.
    wait_until(|| !app.transient.is_pending()).await;

    // Meanwhile the owner activates the sweep, as the route does: the effect goes on the
    // lights and a fresh timer is armed.
    canvas_daemon::scenes::apply_takeover(
        &app,
        canvas_effects::onboard::SWEEP_ID,
        &canvas_proto::Props::new(),
        None,
        canvas_daemon::takeover_builder(&app, canvas_effects::onboard::SWEEP_ID),
    )
    .await
    .expect("sweep applies");
    canvas_daemon::transient::arm(&app, canvas_effects::onboard::SWEEP_ID);

    // The stale timer goes in next. Once we hold the gate behind it, it is over.
    drop(gate);
    let _after = app.draft.gate().lock().await;

    let (id, _props) = running(&engine);
    assert_eq!(
        id.as_deref(),
        Some(canvas_effects::onboard::SWEEP_ID),
        "the stale timer must not restore the saved effect over the just-activated onboarding effect"
    );
}

/// Makes every group of every scene in an exported bundle play `gradient`, so an import of it
/// plays something other than the `solid` the tests start from.
fn bring_gradient_in_scenes(bundle: &mut serde_json::Value) {
    let Some(scenes) = bundle["scenes"]["scenes"].as_array_mut() else {
        return;
    };
    for scene in scenes {
        for group in scene["groups"].as_array_mut().into_iter().flatten() {
            group["plays"] = serde_json::json!({ "type": "effect", "effect": "gradient", "props": {} });
        }
    }
}
