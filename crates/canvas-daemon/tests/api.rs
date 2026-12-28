//! The API's behaviour, tested against the in-test fakes.
//!
//! These tests never touch the real hardware and never call the real engine, effects or
//! adapters: the daemon's state is built from the fakes in `common`.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_proto::api::{routes, ApiError};
use canvas_proto::traits::Effect;
use common::{FakeAdapter, FakeEngine};
use std::sync::Arc;
use tower::ServiceExt;

/// The token the tests use.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A temporary directory that is removed when it is dropped.
struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-test-{}-{:?}",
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
fn build() -> (axum::Router, Arc<App>, TempHome) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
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

/// The body of a response, as JSON.
async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the body is bounded");
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

#[tokio::test]
async fn status_needs_no_token() {
    let (router, _app, _home) = build();
    let response = router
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
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert!(body.get("version").is_some());
}

#[tokio::test]
async fn a_request_without_a_token_is_refused() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body = json(response).await;
    let error: ApiError = serde_json::from_value(body).expect("the body is an ApiError");
    assert_eq!(error.error, canvas_proto::api::error_codes::UNAUTHORIZED);
}

#[tokio::test]
async fn a_request_with_a_wrong_token_is_refused() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .header("authorization", "Bearer not-the-token")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_browser_origin_is_refused() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .header("origin", "https://evil.example")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = json(response).await;
    let error: ApiError = serde_json::from_value(body).expect("the body is an ApiError");
    assert_eq!(error.error, canvas_proto::api::error_codes::FORBIDDEN_ORIGIN);
}

#[tokio::test]
async fn a_foreign_host_is_refused() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::DEVICES)
                .header("host", "evil.example")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = json(response).await;
    let error: ApiError = serde_json::from_value(body).expect("the body is an ApiError");
    assert_eq!(error.error, canvas_proto::api::error_codes::BAD_HOST);
}

#[tokio::test]
async fn the_tauri_origin_is_allowed_and_gets_cors_headers() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .header("origin", "http://tauri.localhost")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("access-control-allow-origin").map(|v| v.to_str().unwrap()),
        Some("http://tauri.localhost")
    );
}

#[tokio::test]
async fn a_preflight_from_the_tauri_origin_is_answered() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .header("origin", "http://tauri.localhost")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(response.headers().contains_key("access-control-allow-methods"));
}

#[tokio::test]
async fn a_preflight_from_an_unknown_origin_is_refused() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_output_can_be_paused_and_resumed() {
    let (router, _app, _home) = build();
    let response = router
        .clone()
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"power":"paused"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body.get("power").and_then(|v| v.as_str()), Some("paused"));

    let response = router
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"power":"running"}"#))
        .await
        .expect("the router answers");
    let body = json(response).await;
    assert_eq!(body.get("power").and_then(|v| v.as_str()), Some("running"));
}

#[tokio::test]
async fn the_fans_are_unavailable_when_the_service_is_down() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", routes::FANS))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    let error: ApiError = serde_json::from_value(body).expect("the body is an ApiError");
    assert_eq!(error.error, canvas_proto::api::error_codes::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_fan_value_below_the_floor_is_refused_with_422() {
    let (router, _app, _home) = build();
    // The service is down, but the validation happens first, so the answer is 422 and
    // not 503.
    let response = router
        .oneshot(request_with_body(
            "PATCH",
            "/api/v1/fans/headers/sys_fan1",
            r#"{"mode":"fixed","percent":5}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    let error: ApiError = serde_json::from_value(body).expect("the body is an ApiError");
    assert_eq!(error.error, canvas_proto::api::error_codes::VALIDATION);
    assert!(error.message.contains("floor"), "the message says why: {}", error.message);
}

#[tokio::test]
async fn the_cpu_fan_never_goes_below_30_percent() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request_with_body(
            "PATCH",
            "/api/v1/fans/headers/cpu_fan",
            r#"{"mode":"fixed","percent":25}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_effects_are_listed() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", routes::EFFECTS))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    let effects = body.get("effects").and_then(|v| v.as_array()).expect("the effects list");
    let ids: Vec<&str> =
        effects.iter().filter_map(|e| e.get("id").and_then(|v| v.as_str())).collect();
    // Exactly these: the 12 built-ins, then the 3 stock paint effects that ship in the daemon.
    let built_ins: Vec<String> = canvas_effects::registry().into_iter().map(|make| make().schema().id).collect();
    assert_eq!(built_ins.len(), 12, "there are 12 built-in effects");
    let stock = ["html:ink-drop", "html:palette-knife", "html:wet-smear"];
    let mut expected: Vec<&str> = built_ins.iter().map(|s| s.as_str()).chain(stock).collect();
    let mut got = ids.clone();
    expected.sort_unstable();
    got.sort_unstable();
    assert_eq!(got, expected, "the list is the built-ins plus the stock effects, nothing else");
}

/// The app with a user-effects folder holding one HTML effect. The builder is a fake, so
/// the canvas-html stub is never called.
fn build_with_user_effect() -> (axum::Router, Arc<App>, TempHome, std::path::PathBuf) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    let fake: canvas_daemon::user_effects::Builder =
        Arc::new(|id: &str, _source: &str| {
            Ok(Box::new(common::FakeEffect::new(id)) as Box<dyn canvas_proto::traits::Effect>)
        });
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::new(fake));

    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    std::fs::write(folder.join("fancy.html"), "Fancy\n<canvas></canvas>")
        .expect("the effect file is written");
    app.user_effects.rescan(&folder);

    let app = Arc::new(app);
    (api::router(app.clone()), app, home, folder)
}

#[tokio::test]
async fn user_html_effects_are_listed_after_the_built_ins() {
    let (router, _app, _home, _folder) = build_with_user_effect();
    let response = router
        .oneshot(request("GET", routes::EFFECTS))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    let ids: Vec<String> = body
        .get("effects")
        .and_then(|v| v.as_array())
        .expect("the effects list")
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect();
    let built_ins: Vec<String> =
        canvas_effects::registry().iter().map(|f| f().schema().id).collect();
    assert_eq!(ids.len(), built_ins.len() + 1);
    for (i, id) in built_ins.iter().enumerate() {
        assert_eq!(&ids[i], id, "built-in {i} comes first");
    }
    assert_eq!(ids[built_ins.len()], "html:fancy");
}

#[tokio::test]
async fn a_user_html_effect_can_be_detailed_and_activated() {
    let (router, _app, _home, _folder) = build_with_user_effect();
    let response = router
        .clone()
        .oneshot(request("GET", "/api/v1/effects/html:fancy"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .oneshot(request_with_body("POST", "/api/v1/effects/html:fancy/activate", "{}"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body.get("id").and_then(|v| v.as_str()), Some("html:fancy"));
}

/// The body of a response, as bytes.
async fn body_bytes(response: axum::response::Response) -> Vec<u8> {
    axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the body is read")
        .to_vec()
}

/// Checks the header of a thumbnail body and returns its length.
fn assert_thumbnail_format(bytes: &[u8]) {
    use canvas_daemon::thumbnail::{FRAMES, HEIGHT, WIDTH};
    assert!(bytes.len() >= 6, "the header is there");
    assert_eq!(u16::from_le_bytes([bytes[0], bytes[1]]), WIDTH);
    assert_eq!(u16::from_le_bytes([bytes[2], bytes[3]]), HEIGHT);
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), FRAMES);
    let expected = 6 + FRAMES as usize * WIDTH as usize * HEIGHT as usize * 3;
    assert_eq!(bytes.len(), expected, "the body is the header plus every frame");
}

#[tokio::test]
async fn the_thumbnail_of_solid_has_the_binary_format() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", "/api/v1/effects/solid/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-type").and_then(|v| v.to_str().ok()),
        Some("application/octet-stream")
    );
    assert_thumbnail_format(&body_bytes(response).await);
}

#[tokio::test]
async fn the_thumbnail_of_aurora_has_the_binary_format() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", "/api/v1/effects/aurora/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = body_bytes(response).await;
    assert_thumbnail_format(&bytes);
    // Aurora is not a flat colour after a second of warm-up.
    let first = &bytes[6..6 + 3];
    assert!(bytes[6..].chunks(3).any(|px| px != first), "the frames are not all one colour");
}

#[tokio::test]
async fn the_thumbnail_is_served_identically_from_the_cache() {
    let (router, app, _home) = build();
    let first = router
        .clone()
        .oneshot(request("GET", "/api/v1/effects/solid/thumbnail"))
        .await
        .expect("the router answers");
    let first = body_bytes(first).await;
    assert_eq!(app.thumbnails.len(), 1, "the render is cached");

    let second = router
        .oneshot(request("GET", "/api/v1/effects/solid/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(body_bytes(second).await, first, "the cached bytes are identical");
}

#[tokio::test]
async fn the_thumbnail_of_an_unknown_effect_is_a_404() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", "/api/v1/effects/not-an-effect/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// The app with a user-effects folder holding the named HTML effects, built by the fake
/// builder the test gives.
fn build_with_user_effects(
    names: &[&str],
    builder: canvas_daemon::user_effects::Builder,
) -> (axum::Router, Arc<App>, TempHome) {
    build_with_user_effects_and_cache(names, builder, canvas_daemon::thumbnail::ThumbnailCache::default())
}

/// The same, with the thumbnail cache the test gives (its render budget and its retry interval).
fn build_with_user_effects_and_cache(
    names: &[&str],
    builder: canvas_daemon::user_effects::Builder,
    cache: canvas_daemon::thumbnail::ThumbnailCache,
) -> (axum::Router, Arc<App>, TempHome) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::new(builder));
    app.thumbnails = cache;
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    for name in names {
        std::fs::write(folder.join(format!("{name}.html")), format!("{name}\n<canvas></canvas>"))
            .expect("the effect file is written");
    }
    app.user_effects.rescan(&folder);
    let app = Arc::new(app);
    (api::router(app.clone()), app, home)
}

/// A slow effect that counts the renders running at the same time.
struct SlowEffect {
    running: Arc<std::sync::atomic::AtomicUsize>,
    peak: Arc<std::sync::atomic::AtomicUsize>,
}

impl Effect for SlowEffect {
    fn schema(&self) -> canvas_proto::props::PropertySchema {
        canvas_proto::props::PropertySchema {
            id: "slow".into(),
            name: "Slow".into(),
            description: String::new(),
            needs: Default::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }
    fn init(&mut self, _props: &canvas_proto::props::Props) {}
    fn update(
        &mut self,
        _dt: f32,
        _canvas: &mut canvas_proto::traits::Canvas,
        _inputs: &canvas_proto::traits::Inputs,
    ) {
        // Every update is slow, so a render takes a while.
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

impl Drop for SlowEffect {
    fn drop(&mut self) {
        // The effect lives as long as its render, so the count is the number of renders
        // running at the same time.
        let now = self.running.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        self.peak.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The render cap holds even when a client goes away.
///
/// The permit belongs to the render, not to the request: a client that disconnects while
/// its tile is rendering must not hand a slot back, or more renders run at once than the
/// cap allows.
#[tokio::test]
async fn at_most_two_tiles_render_at_once_even_when_a_client_goes_away() {
    let running = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let peak = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let builder: canvas_daemon::user_effects::Builder = {
        let running = running.clone();
        let peak = peak.clone();
        Arc::new(move |_id: &str, _source: &str| {
            let now = running.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            peak.fetch_max(now, std::sync::atomic::Ordering::SeqCst);
            Ok(Box::new(SlowEffect { running: running.clone(), peak: peak.clone() })
                as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    let names = ["slow-0", "slow-1", "slow-2", "slow-3"];
    let (router, _app, _home) = build_with_user_effects(&names, builder);
    let renders_running = || running.load(std::sync::atomic::Ordering::SeqCst);

    // The first client asks for its tile and waits until the render is in flight.
    let abandoned = {
        let router = router.clone();
        tokio::spawn(async move {
            let _ = router.oneshot(request("GET", "/api/v1/effects/html:slow-0/thumbnail")).await;
        })
    };
    assert!(
        wait_until(|| renders_running() >= 1).await,
        "the first tile never started rendering, so the test has nothing to measure"
    );
    // Then the client goes away. Its render goes on: the slot belongs to the render.
    abandoned.abort();
    let _ = abandoned.await;
    assert!(
        renders_running() >= 1,
        "the render of the client that went away was no longer in flight"
    );

    // Three more ask for a tile at the same time.
    let mut waiting = Vec::new();
    for name in &names[1..] {
        let router = router.clone();
        let path = format!("/api/v1/effects/html:{name}/thumbnail");
        waiting.push(tokio::spawn(async move {
            let _ = router.oneshot(request("GET", &path)).await;
        }));
    }
    // Two renders run at once (the abandoned one and one more): the cap is reached, so the
    // test cannot pass without exercising it.
    assert!(
        wait_until(|| peak.load(std::sync::atomic::Ordering::SeqCst) >= 2).await,
        "two renders never ran at once"
    );
    for task in waiting {
        tokio::time::timeout(std::time::Duration::from_secs(60), task)
            .await
            .expect("the tiles finish")
            .expect("the request task ends");
    }

    let peak = peak.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        peak,
        canvas_daemon::thumbnail::CONCURRENT_RENDERS,
        "{peak} tiles rendered at once; the cap is {} and it is reached",
        canvas_daemon::thumbnail::CONCURRENT_RENDERS
    );
}

/// Polls `condition` for up to 10 seconds. True when it held.
async fn wait_until(condition: impl Fn() -> bool) -> bool {
    for _ in 0..1000 {
        if condition() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    condition()
}

/// A tile that cannot be rendered is remembered, so the library does not ask for it again
/// on every open, and the answer says the tile was given up.
#[tokio::test]
async fn a_tile_that_cannot_be_rendered_says_so_and_is_not_rendered_again() {
    let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = builds.clone();
        Arc::new(move |_id: &str, _source: &str| {
            let count = builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if count > 1 {
                // The effect built when the folder was scanned, but it cannot be built
                // again, so the tile render fails.
                return Err("the effect could not be built".to_string());
            }
            Ok(Box::new(common::FakeEffect::new("broken")) as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    let (router, _app, _home) = build_with_user_effects(&["broken"], builder);

    let response = router
        .clone()
        .oneshot(request("GET", "/api/v1/effects/html:broken/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    let message = body.get("message").and_then(|m| m.as_str()).unwrap_or_default();
    assert!(message.contains("given up"), "the answer does not say the tile was given up: {message}");

    // The second request is answered from the remembered failure: the effect is not built
    // again, so the library does not pay for the render on every open.
    let after_the_first = builds.load(std::sync::atomic::Ordering::SeqCst);
    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:broken/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        builds.load(std::sync::atomic::Ordering::SeqCst),
        after_the_first,
        "the effect was built again for the second request"
    );
}

/// A render that panics is a tile that was given up, like any other failure: the answer is a
/// 503 that says so, and the panic is remembered, so the library does not run the render again
/// on every open.
#[tokio::test]
async fn a_tile_whose_render_panics_is_given_up_and_is_not_rendered_again() {
    let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = builds.clone();
        Arc::new(move |_id: &str, _source: &str| {
            let count = builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if count > 1 {
                // The effect built when the folder was scanned; the tile render panics.
                panic!("the effect blew up while it was built for its tile");
            }
            Ok(Box::new(common::FakeEffect::new("panics")) as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    let (router, _app, _home) = build_with_user_effects(&["panics"], builder);

    let response = router
        .clone()
        .oneshot(request("GET", "/api/v1/effects/html:panics/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "a panic is a given-up tile, not a 500");
    let body = json(response).await;
    let message = body.get("message").and_then(|m| m.as_str()).unwrap_or_default();
    assert!(message.contains("given up"), "the answer does not say the tile was given up: {message}");
    assert!(message.contains("blew up"), "the answer does not say what happened: {message}");
    assert_eq!(message.matches("given up").count(), 1, "the prefix is doubled: {message}");

    let after_the_first = builds.load(std::sync::atomic::Ordering::SeqCst);
    let response = router
        .oneshot(request("GET", "/api/v1/effects/html:panics/thumbnail"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        builds.load(std::sync::atomic::Ordering::SeqCst),
        after_the_first,
        "the render that panicked was run again for the second request"
    );
}

/// A render that panics caches its failure before its slot is released, so a request that
/// waited for the slot is answered from the cache and does not render the tile again.
#[tokio::test]
async fn a_request_waiting_for_a_slot_is_not_given_the_render_that_panicked_to_run_again() {
    let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = builds.clone();
        Arc::new(move |_id: &str, _source: &str| {
            let count = builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if count > 1 {
                // Both slots are busy for a while, then the render panics.
                std::thread::sleep(std::time::Duration::from_millis(1000));
                panic!("the effect blew up while it was built for its tile");
            }
            Ok(Box::new(common::FakeEffect::new("panics")) as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    let (router, _app, _home) = build_with_user_effects(&["panics"], builder);
    let ask = |router: axum::Router| {
        tokio::spawn(async move {
            router
                .oneshot(request("GET", "/api/v1/effects/html:panics/thumbnail"))
                .await
                .expect("the router answers")
                .status()
        })
    };
    // Two requests take both slots; two more ask once both are rendering, so they wait.
    let first = ask(router.clone());
    let second = ask(router.clone());
    assert!(
        wait_until(|| builds.load(std::sync::atomic::Ordering::SeqCst) >= 3).await,
        "the two renders never started"
    );
    let third = ask(router.clone());
    let fourth = ask(router.clone());
    let statuses = [first.await.unwrap(), second.await.unwrap(), third.await.unwrap(), fourth.await.unwrap()];
    assert!(statuses.iter().all(|s| *s == StatusCode::SERVICE_UNAVAILABLE), "{statuses:?}");
    // The scan built it once; the two renders in the slots built it twice. The two requests that
    // waited were answered from the remembered failure.
    assert_eq!(
        builds.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "a request that waited for the slot ran the render that panicked again"
    );
}

/// A request that waited for a render slot while another request gave the same tile up is
/// answered from the remembered failure, and the sentence says "given up" once.
#[tokio::test]
async fn a_tile_given_up_while_a_request_waited_for_a_slot_is_worded_once() {
    let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = builds.clone();
        Arc::new(move |_id: &str, _source: &str| {
            let count = builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if count > 1 {
                // Both slots are busy for a while, then the tile is given up.
                std::thread::sleep(std::time::Duration::from_millis(1500));
                return Err("the effect could not be built".to_string());
            }
            Ok(Box::new(common::FakeEffect::new("race")) as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    let (router, _app, _home) = build_with_user_effects(&["race"], builder);
    let ask = |router: axum::Router| {
        tokio::spawn(async move {
            let response = router
                .oneshot(request("GET", "/api/v1/effects/html:race/thumbnail"))
                .await
                .expect("the router answers");
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            let body = json(response).await;
            body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string()
        })
    };
    // Two requests take both slots; the third asks once they are both rendering, so it waits.
    let first = ask(router.clone());
    let second = ask(router.clone());
    assert!(
        wait_until(|| builds.load(std::sync::atomic::Ordering::SeqCst) >= 3).await,
        "the two renders never started"
    );
    let third = ask(router.clone());
    for message in [first.await.unwrap(), second.await.unwrap(), third.await.unwrap()] {
        assert_eq!(message.matches("given up").count(), 1, "the prefix is doubled: {message}");
    }
    // The third did not build the effect: it was answered from the remembered failure.
    assert_eq!(
        builds.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "the request that waited built the effect again"
    );
}

/// A render that runs past its budget says how busy the PC was, not what the effect is: the
/// tile is given up for a while, then tried again. A failure of the effect is remembered for good
/// (the test above).
#[tokio::test]
async fn a_tile_that_ran_past_its_budget_is_tried_again_after_the_retry_interval() {
    let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = builds.clone();
        Arc::new(move |id: &str, _source: &str| {
            builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(Box::new(common::FakeEffect::new(id.trim_start_matches("html:"))) as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    // A budget of nothing: every render runs past it.
    let retry = std::time::Duration::from_millis(300);
    let cache = canvas_daemon::thumbnail::ThumbnailCache::with_limits(std::time::Duration::ZERO, retry);
    let (router, _app, _home) = build_with_user_effects_and_cache(&["slow"], builder, cache);
    let ask = || {
        let router = router.clone();
        async move {
            router
                .oneshot(request("GET", "/api/v1/effects/html:slow/thumbnail"))
                .await
                .expect("the router answers")
        }
    };

    let response = ask().await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    let message = body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string();
    assert!(message.contains("budget"), "the answer does not name the budget: {message}");

    // Inside the interval the timeout is remembered: the effect is not rendered again.
    let after_the_first = builds.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(ask().await.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        builds.load(std::sync::atomic::Ordering::SeqCst),
        after_the_first,
        "a timeout inside the retry interval was rendered again"
    );

    // After the interval the tile is tried again.
    tokio::time::sleep(retry * 2).await;
    assert_eq!(ask().await.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        builds.load(std::sync::atomic::Ordering::SeqCst) > after_the_first,
        "a timeout was remembered for good: the tile was never tried again"
    );
}

/// An effect whose top-level script runs past the load budget on a busy PC is not an effect
/// that fails for good: the tile is tried again after the retry interval, like a render that
/// ran past its budget.
#[tokio::test]
async fn a_tile_whose_load_ran_out_of_time_is_tried_again_after_the_retry_interval() {
    const BUSY_AT_LOAD: &str = r##"<head><title>Busy</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>while (true) {}</script>"##;
    let builds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = builds.clone();
        Arc::new(move |id: &str, _source: &str| {
            let count = builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if count > 1 {
                // The tile build: the real HTML loader, whose top-level script never returns.
                return canvas_daemon::user_effects::html_builder_seeded(1)(id, BUSY_AT_LOAD)
                    .map_err(|error| error.reason);
            }
            Ok(Box::new(common::FakeEffect::new("busy")) as Box<dyn canvas_proto::traits::Effect>)
        })
    };
    let retry = std::time::Duration::from_secs(3);
    let cache = canvas_daemon::thumbnail::ThumbnailCache::with_limits(std::time::Duration::from_secs(30), retry);
    let (router, _app, _home) = build_with_user_effects_and_cache(&["busy"], builder, cache);
    let ask = || {
        let router = router.clone();
        async move {
            router
                .oneshot(request("GET", "/api/v1/effects/html:busy/thumbnail"))
                .await
                .expect("the router answers")
        }
    };
    assert_eq!(ask().await.status(), StatusCode::SERVICE_UNAVAILABLE);
    let after_the_first = builds.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(ask().await.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        builds.load(std::sync::atomic::Ordering::SeqCst),
        after_the_first,
        "a load timeout inside the retry interval was built again"
    );
    tokio::time::sleep(retry * 2).await;
    assert_eq!(ask().await.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        builds.load(std::sync::atomic::Ordering::SeqCst) > after_the_first,
        "a load timeout was remembered for good: the tile was never tried again"
    );
}

/// A fake service. It answers every request the same way.
struct FakePipe {
    reply: FakeReply,
}

#[derive(Clone, Copy)]
enum FakeReply {
    Ok,
    Started(&'static str),
    Error(&'static str),
    Down,
    /// The pipe opened and then broke: the request may have been acted on.
    Broke,
    /// Answers Ok to everything except FanStatus, which fails like a dropped pipe.
    OkButFanStatusDown,
}

#[async_trait::async_trait]
impl canvas_daemon::pipe_client::PipeLink for FakePipe {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, canvas_daemon::pipe_client::PipeError> {
        // The whole-config pushes ask the service for the config it holds first (#295); this fake
        // holds a default one. `Down` and `Broke` still fail: that is the service not answering.
        if matches!(request, canvas_proto::pipe::PipeRequest::GetFanConfig)
            && !matches!(self.reply, FakeReply::Down | FakeReply::Broke)
        {
            return Ok(canvas_proto::pipe::PipeResponse::FanConfig {
                config: canvas_proto::config::FansFile::default(),
            });
        }
        match self.reply {
            FakeReply::Ok => Ok(canvas_proto::pipe::PipeResponse::Ok),
            FakeReply::Started(version) => Ok(canvas_proto::pipe::PipeResponse::UpdateStarted {
                version: version.to_string(),
            }),
            FakeReply::Error(code) => Ok(canvas_proto::pipe::PipeResponse::Error {
                code: code.to_string(),
                message: format!("the service said {code}"),
            }),
            FakeReply::Down => Err(canvas_daemon::pipe_client::PipeError::Io(
                std::io::Error::new(std::io::ErrorKind::NotFound, "the pipe is not up"),
            )),
            FakeReply::Broke => Err(canvas_daemon::pipe_client::PipeError::Io(
                std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the pipe broke"),
            )),
            FakeReply::OkButFanStatusDown => match request {
                canvas_proto::pipe::PipeRequest::FanStatus => Err(canvas_daemon::pipe_client::PipeError::Io(
                    std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the pipe broke on FanStatus"),
                )),
                _ => Ok(canvas_proto::pipe::PipeResponse::Ok),
            },
        }
    }
}

/// The app with a fake service behind it.
fn build_with_pipe(reply: FakeReply) -> (axum::Router, Arc<App>, TempHome) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.pipe = Arc::new(FakePipe { reply });
    let app = Arc::new(app);
    (api::router(app.clone()), app, home)
}

// ---- Issue #130: PUT /api/v1/fans/hot ----

use canvas_proto::fans::{hot_limit_status, HotKind, HotLimits};

/// A fan status with a rated 7800X3D (89 C) and an 88 C GPU fallback behind it.
fn fans_with_hot() -> canvas_proto::fans::FansStatus {
    let mut status = canvas_proto::fans::FansStatus {
        hot_limits_rev: 0,
        profile_revs: Default::default(),
        chip_problem: None,
        chip_checked: true,
        gpu_fans_without_board: false,
        read_only: false,
        newer_files: Default::default(),
        test: None,
        can_test: false,
        chip: Some("NCT6687D-R @ 0xA20".into()),
        hardware_watchdog: None,
        headers: Vec::new(),
        temps: Vec::new(),
        active_profile: "Default".into(),
        profiles: vec!["Default".into()],
        floor_percent: 20,
        hot: Vec::new(),
    };
    let limits = HotLimits::default();
    status.hot = vec![
        hot_limit_status(HotKind::Cpu, &limits, Some(89.0)),
        hot_limit_status(HotKind::Gpu, &limits, Some(88.0)),
        hot_limit_status(HotKind::Board, &limits, None),
    ];
    status
}

/// Logs every pipe request the daemon makes. `GetFanConfig` is answered from `config`, as the
/// service's own config (the base of a whole-config push, issue #295).
struct LogPipe {
    sent: Arc<std::sync::Mutex<Vec<canvas_proto::pipe::PipeRequest>>>,
    status: Option<canvas_proto::fans::FansStatus>,
    config: canvas_proto::config::FansFile,
}

#[async_trait::async_trait]
impl canvas_daemon::pipe_client::PipeLink for LogPipe {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, canvas_daemon::pipe_client::PipeError> {
        self.sent.lock().unwrap().push(request.clone());
        match request {
            canvas_proto::pipe::PipeRequest::FanStatus => match &self.status {
                Some(status) => Ok(canvas_proto::pipe::PipeResponse::FanStatus { status: status.clone() }),
                None => Err(canvas_daemon::pipe_client::PipeError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "the pipe is not up",
                ))),
            },
            canvas_proto::pipe::PipeRequest::GetFanConfig => Ok(canvas_proto::pipe::PipeResponse::FanConfig {
                config: self.config.clone(),
            }),
            _ => Ok(canvas_proto::pipe::PipeResponse::Ok),
        }
    }
}

/// The app with a recording service behind it and a live fan status.
fn build_with_recording_pipe(
    status: canvas_proto::fans::FansStatus,
) -> (axum::Router, Arc<App>, TempHome, Arc<std::sync::Mutex<Vec<canvas_proto::pipe::PipeRequest>>>) {
    build_with_recording_pipe_holding(status, canvas_proto::config::FansFile::default())
}

/// [`build_with_recording_pipe`], with the fan config the service holds.
fn build_with_recording_pipe_holding(
    status: canvas_proto::fans::FansStatus,
    config: canvas_proto::config::FansFile,
) -> (axum::Router, Arc<App>, TempHome, Arc<std::sync::Mutex<Vec<canvas_proto::pipe::PipeRequest>>>) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    app.pipe = Arc::new(LogPipe {
        sent: Arc::clone(&sent),
        status: Some(status.clone()),
        config,
    });
    let app = Arc::new(app);
    (api::router(app.clone()), app, home, sent)
}

/// A service whose first whole-config push is held in flight while the second
/// goes through, for the concurrency proof. `entered` counts the pushes that
/// started, so the test can launch the second PUT once the first is in flight.
struct SlowFirstPipe {
    sent: Arc<std::sync::Mutex<Vec<canvas_proto::pipe::PipeRequest>>>,
    entered: Arc<std::sync::Mutex<u32>>,
    status: canvas_proto::fans::FansStatus,
    /// The config the service holds, answered by `GetFanConfig` and replaced by `PutFanConfig`.
    config: std::sync::Mutex<canvas_proto::config::FansFile>,
}

#[async_trait::async_trait]
impl canvas_daemon::pipe_client::PipeLink for SlowFirstPipe {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, canvas_daemon::pipe_client::PipeError> {
        if matches!(request, canvas_proto::pipe::PipeRequest::PutFanConfig { .. }) {
            let n = {
                let mut entered = self.entered.lock().unwrap();
                *entered += 1;
                *entered
            };
            // The first push stays in flight 400 ms; a later one 50 ms. Without the
            // fans-config lock the first (stale) push finishes last and lands on the
            // service after the second, dropping the second's change.
            tokio::time::sleep(std::time::Duration::from_millis(if n == 1 { 400 } else { 50 })).await;
        }
        self.sent.lock().unwrap().push(request.clone());
        match request {
            canvas_proto::pipe::PipeRequest::FanStatus => Ok(canvas_proto::pipe::PipeResponse::FanStatus { status: self.status.clone() }),
            canvas_proto::pipe::PipeRequest::GetFanConfig => Ok(canvas_proto::pipe::PipeResponse::FanConfig {
                config: self.config.lock().unwrap().clone(),
            }),
            canvas_proto::pipe::PipeRequest::PutFanConfig { config } => {
                *self.config.lock().unwrap() = config.clone();
                Ok(canvas_proto::pipe::PipeResponse::Ok)
            }
            _ => Ok(canvas_proto::pipe::PipeResponse::Ok),
        }
    }
}

#[tokio::test]
async fn issue130_put_fans_hot_valid_sends_put_fan_config_with_the_values() {
    let status = fans_with_hot();
    let (router, app, _home, sent) = build_with_recording_pipe(status);
    *app.fans.write().await = Some(fans_with_hot());
    let response = router
        .oneshot(request_with_body("PUT", routes::FAN_HOT, r#"{"cpu_c":70.0,"gpu_c":null,"board_c":60.0}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    let hot = body.get("hot").and_then(|v| v.as_array()).expect("the new status carries hot");
    let cpu = hot.iter().find(|s| s.get("kind").and_then(|v| v.as_str()) == Some("cpu")).expect("cpu row");
    assert_eq!(cpu.get("limit_c").and_then(|v| v.as_f64()), Some(70.0));
    assert_eq!(cpu.get("user_set").and_then(|v| v.as_bool()), Some(true));

    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 3, "the base the service holds, the whole config, then the status again: {sent:?}");
    assert!(matches!(&sent[2], canvas_proto::pipe::PipeRequest::FanStatus), "{sent:?}");
    assert!(
        matches!(&sent[0], canvas_proto::pipe::PipeRequest::GetFanConfig),
        "the push starts from the config the service holds, not from a file the daemon read: {sent:?}"
    );
    match &sent[1] {
        canvas_proto::pipe::PipeRequest::PutFanConfig { config } => {
            assert_eq!(config.hot_limits.cpu_c, Some(70.0));
            assert_eq!(config.hot_limits.gpu_c, None);
            assert_eq!(config.hot_limits.board_c, Some(60.0));
        }
        other => panic!("expected PutFanConfig, got {other:?}"),
    }
}

#[tokio::test]
async fn issue130_put_fans_hot_out_of_range_is_422_and_sends_nothing() {
    let (router, app, _home, sent) = build_with_recording_pipe(fans_with_hot());
    *app.fans.write().await = Some(fans_with_hot());
    // 83 C is past the 7800X3D max_settable of 82 C.
    let response = router
        .oneshot(request_with_body("PUT", routes::FAN_HOT, r#"{"cpu_c":83.0,"gpu_c":null,"board_c":null}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(body.get("error").and_then(|v| v.as_str()), Some("validation"));
    assert!(
        body.get("message").and_then(|v| v.as_str()).unwrap_or_default().contains("Cpu"),
        "the error names the kind: {body}"
    );
    assert!(sent.lock().unwrap().is_empty(), "nothing is sent for a refused value");
}

/// #835: the export carries the fan config the service holds, whole: every profile with its header
/// modes, the boot colour, the floor and the person's hot limits (issue #130). It used to be built
/// from the fan status, which lists the profiles by name only, so each one was exported empty.
#[tokio::test]
async fn the_export_carries_the_fan_config_the_service_holds() {
    use canvas_proto::fans::{CurvePoint, FanMode, FanProfile, TempSource};
    let profile = |name: &str, mode: FanMode| FanProfile {
        rev: 3,
        name: name.into(),
        headers: [("cpu_fan".to_string(), mode)].into(),
    };
    let held = canvas_proto::config::FansFile {
        floor_percent: 25,
        active_profile: "Night".into(),
        profiles: vec![
            profile("Default", FanMode::Fixed { percent: 45 }),
            profile("Night", FanMode::Curve {
                source: TempSource::Cpu,
                points: vec![CurvePoint { temp_c: 30.0, percent: 30 }, CurvePoint { temp_c: 70.0, percent: 80 }],
            }),
        ],
        boot_color: Some(canvas_proto::color::Rgb8 { r: 1, g: 2, b: 3 }),
        hot_limits: HotLimits { cpu_c: Some(70.0), gpu_c: None, board_c: Some(60.0) },
        ..Default::default()
    };
    let mut status = fans_with_hot();
    status.active_profile = "Night".into();
    status.profiles = vec!["Default".into(), "Night".into()];
    let (router, app, _home, _sent) = build_with_recording_pipe_holding(status.clone(), held.clone());
    *app.fans.write().await = Some(status);

    let response = router
        .oneshot(request("GET", routes::CONFIG_EXPORT))
        .await
        .expect("the router answers");

    assert_eq!(response.status(), StatusCode::OK);
    let bundle: canvas_proto::config::ExportBundle =
        serde_json::from_value(json(response).await).expect("the answer is a bundle");
    assert_eq!(bundle.fans, held);
}

/// #835: with the service up and its fan config out of reach, the export refuses. A bundle whose
/// fans are missing would look like a whole backup.
#[tokio::test]
async fn an_export_that_cannot_read_the_services_fan_config_is_refused() {
    let (router, app, _home) = build_with_pipe(FakeReply::Down);
    *app.fans.write().await = Some(fans_with_hot());

    let response = router
        .oneshot(request("GET", routes::CONFIG_EXPORT))
        .await
        .expect("the router answers");

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let message = json(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("nothing was exported"), "{message}");
}

#[tokio::test]
async fn put_fans_hot_with_the_service_down_is_a_503_and_saves_nothing() {
    let (router, app, _home) = build_with_pipe(FakeReply::Down);
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let response = router
        .oneshot(request_with_body("PUT", routes::FAN_HOT, r#"{"cpu_c":70.0,"gpu_c":null,"board_c":null}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let saved = app.fans_last.read().await.clone().expect("the fans_last entry stays");
    assert_eq!(saved.hot_limits.cpu_c, None, "a refused PUT leaves fans_last unchanged");
}

#[tokio::test]
async fn put_fans_hot_the_service_refuses_is_mapped_and_saves_nothing() {
    let (router, app, _home) = build_with_pipe(FakeReply::Error("validation"));
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let response = router
        .oneshot(request_with_body("PUT", routes::FAN_HOT, r#"{"cpu_c":70.0,"gpu_c":null,"board_c":null}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let saved = app.fans_last.read().await.clone().expect("the fans_last entry stays");
    assert_eq!(saved.hot_limits.cpu_c, None, "a service refusal leaves fans_last unchanged: {saved:?}");
}

#[tokio::test]
async fn two_concurrent_puts_keep_both_changes() {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let entered = Arc::new(std::sync::Mutex::new(0u32));
    app.pipe = Arc::new(SlowFirstPipe {
        sent: Arc::clone(&sent),
        entered: Arc::clone(&entered),
        status: fans_with_hot(),
        config: std::sync::Mutex::new(canvas_proto::config::FansFile::default()),
    });
    let app = Arc::new(app);
    *app.fans.write().await = Some(fans_with_hot());
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let router = api::router(app.clone());
    let hot_req = request_with_body("PUT", routes::FAN_HOT, r#"{"cpu_c":70.0,"gpu_c":null,"board_c":null}"#);
    let profile_body = serde_json::json!({
        "name": "quiet",
        "headers": {"cpu_fan": {"mode": "fixed", "percent": 40}}
    })
    .to_string();
    let router_hot = router.clone();
    let router_profile = router.clone();
    let hot_task = tokio::spawn(async move { router_hot.oneshot(hot_req).await.expect("the hot router answers") });
    // Launch the second PUT only once the first is in flight.
    for _ in 0..100 {
        if *entered.lock().unwrap() >= 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let profile_task = tokio::spawn(async move {
        router_profile
            .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", &profile_body))
            .await
            .expect("the profile router answers")
    });
    let hot_resp = hot_task.await.expect("the hot task joins");
    let profile_resp = profile_task.await.expect("the profile task joins");
    assert_eq!(hot_resp.status(), StatusCode::OK);
    assert_eq!(profile_resp.status(), StatusCode::OK);
    let saved = app.fans_last.read().await.clone().expect("fans_last is saved");
    assert_eq!(saved.hot_limits.cpu_c, Some(70.0), "the hot change survived: {saved:?}");
    assert!(saved.profiles.iter().any(|p| p.name == "quiet"), "the profile change survived: {saved:?}");
    // The service's last whole-config push carries both changes: with the lock
    // held across read-modify-send-save the second PUT builds from the first's
    // saved config, so its push is the union.
    let recorded = sent.lock().unwrap();
    let pushes: Vec<&canvas_proto::config::FansFile> = recorded
        .iter()
        .filter_map(|r| match r {
            canvas_proto::pipe::PipeRequest::PutFanConfig { config } => Some(config),
            _ => None,
        })
        .collect();
    let last = pushes.last().expect("at least one whole-config push reached the service");
    assert_eq!(last.hot_limits.cpu_c, Some(70.0), "the last service push keeps the hot change: {last:?}");
    assert!(
        last.profiles.iter().any(|p| p.name == "quiet"),
        "the last service push keeps the profile change: {last:?}"
    );
}

#[tokio::test]
async fn deleting_a_fan_profile_the_service_removes_is_200() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Ok);
    let response = router
        .oneshot(request("DELETE", "/api/v1/fans/profiles/quiet"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn deleting_the_active_or_last_fan_profile_is_a_409() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Error("conflict"));
    let response = router
        .oneshot(request("DELETE", "/api/v1/fans/profiles/balanced"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = json(response).await;
    assert_eq!(body.get("error").and_then(|v| v.as_str()), Some("conflict"));
}

#[tokio::test]
async fn deleting_an_unknown_fan_profile_is_a_404() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Error("not_found"));
    let response = router
        .oneshot(request("DELETE", "/api/v1/fans/profiles/nope"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn deleting_a_fan_profile_with_the_service_down_is_a_503() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Down);
    let response = router
        .oneshot(request("DELETE", "/api/v1/fans/profiles/quiet"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

// ---- Issue #225: the fans PATCH routes read the service's answer ----

#[tokio::test]
async fn issue225_patching_to_a_profile_the_service_does_not_have_is_a_404_and_saves_nothing() {
    let (router, app, _home) = build_with_pipe(FakeReply::Error("not_found"));
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let before = app.fans_last.read().await.clone().expect("fans_last is set").active_profile;
    let response = router
        .oneshot(request_with_body("PATCH", routes::FAN_PROFILE, r#"{"name":"Nope"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(json(response).await.get("error").and_then(|v| v.as_str()), Some("not_found"));
    let saved = app.fans_last.read().await.clone().expect("fans_last stays");
    assert_eq!(saved.active_profile, before, "a refused switch leaves active_profile unchanged");
    assert_ne!(saved.active_profile, "Nope");
}

#[tokio::test]
async fn issue225_patching_to_a_profile_the_service_takes_saves_the_name() {
    let (router, app, _home) = build_with_pipe(FakeReply::Ok);
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let response = router
        .oneshot(request_with_body("PATCH", routes::FAN_PROFILE, r#"{"name":"Quiet"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let saved = app.fans_last.read().await.clone().expect("fans_last stays");
    assert_eq!(saved.active_profile, "Quiet");
}

#[tokio::test]
async fn issue225_patching_the_profile_with_the_service_down_is_a_503_and_saves_nothing() {
    let (router, app, _home) = build_with_pipe(FakeReply::Down);
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let response = router
        .oneshot(request_with_body("PATCH", routes::FAN_PROFILE, r#"{"name":"Quiet"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(app.fans_last.read().await.clone().expect("fans_last stays").active_profile, "Default");
}

#[tokio::test]
async fn issue225_a_header_mode_the_service_refuses_is_an_error_status() {
    for (code, status) in [
        ("validation", StatusCode::UNPROCESSABLE_ENTITY),
        ("not_found", StatusCode::NOT_FOUND),
        ("conflict", StatusCode::CONFLICT),
    ] {
        let (router, _app, _home) = build_with_pipe(FakeReply::Error(code));
        let response = router
            .oneshot(request_with_body("PATCH", "/api/v1/fans/headers/cpu_fan", r#"{"mode":"fixed","percent":100}"#))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), status, "service code {code}");
        assert_eq!(json(response).await.get("error").and_then(|v| v.as_str()), Some(code));
    }
}

#[tokio::test]
async fn issue225_a_header_mode_the_service_takes_is_200() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Ok);
    let response = router
        .oneshot(request_with_body("PATCH", "/api/v1/fans/headers/cpu_fan", r#"{"mode":"fixed","percent":100}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await.get("ok").and_then(|v| v.as_bool()), Some(true));
}

#[tokio::test]
async fn issue225_a_fail_sensor_the_service_refuses_is_an_error_status() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Error("validation"));
    let response = router
        .oneshot(request_with_body("POST", "/api/v1/diag/fail-sensor", r#"{"source":"cpu","failed":true}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn issue225_a_fail_sensor_the_service_takes_is_200() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Ok);
    let response = router
        .oneshot(request_with_body("POST", "/api/v1/diag/fail-sensor", r#"{"source":"cpu","failed":true}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
}
// ---- Issue #225: put_profile holds the fans-config lock across both of its sends ----

/// A service that logs each request as it ARRIVES and holds `PutProfile` until the test
/// opens the gate. No clock: the test drives the interleaving. It keeps a fans config as the
/// service does (#295): `GetFanConfig` answers it, `PutProfile` adds to it, `PutFanConfig`
/// replaces it, so every push starts from what the service holds.
struct GatedPutProfilePipe {
    sent: Arc<std::sync::Mutex<Vec<canvas_proto::pipe::PipeRequest>>>,
    gate: Arc<tokio::sync::Notify>,
    config: Arc<std::sync::Mutex<canvas_proto::config::FansFile>>,
}

#[async_trait::async_trait]
impl canvas_daemon::pipe_client::PipeLink for GatedPutProfilePipe {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, canvas_daemon::pipe_client::PipeError> {
        self.sent.lock().unwrap().push(request.clone());
        match request {
            canvas_proto::pipe::PipeRequest::GetFanConfig => {
                return Ok(canvas_proto::pipe::PipeResponse::FanConfig { config: self.config.lock().unwrap().clone() });
            }
            canvas_proto::pipe::PipeRequest::PutProfile { profile } => {
                self.gate.notified().await;
                let mut config = self.config.lock().unwrap();
                config.profiles.retain(|p| p.name != profile.name);
                config.profiles.push(profile.clone());
            }
            canvas_proto::pipe::PipeRequest::PutFanConfig { config } => {
                *self.config.lock().unwrap() = config.clone();
            }
            _ => {}
        }
        Ok(canvas_proto::pipe::PipeResponse::Ok)
    }
}

/// Lets every other ready task run: on the test's single-threaded runtime each yield polls
/// the spawned tasks once, so a task that is not blocked reaches the pipe within a few.
async fn let_other_tasks_run() {
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn issue225_put_profile_holds_the_fans_lock_across_both_sends() {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let gate = Arc::new(tokio::sync::Notify::new());
    app.pipe = Arc::new(GatedPutProfilePipe {
        sent: Arc::clone(&sent),
        gate: Arc::clone(&gate),
        config: Arc::new(std::sync::Mutex::new(canvas_proto::config::FansFile::default())),
    });
    let app = Arc::new(app);
    *app.fans.write().await = Some(fans_with_hot());
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let router = api::router(app.clone());

    let profile_body = serde_json::json!({
        "name": "quiet",
        "headers": {"cpu_fan": {"mode": "fixed", "percent": 40}}
    })
    .to_string();
    let router_profile = router.clone();
    let profile_task = tokio::spawn(async move {
        router_profile
            .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", &profile_body))
            .await
            .expect("the profile router answers")
    });
    // The profile PUT is now in flight: PutProfile reached the service and waits at the gate.
    let_other_tasks_run().await;
    assert!(
        sent.lock().unwrap().iter().any(|r| matches!(r, canvas_proto::pipe::PipeRequest::PutProfile { .. })),
        "the PutProfile send is in flight"
    );

    let router_hot = router.clone();
    let hot_task = tokio::spawn(async move {
        router_hot
            .oneshot(request_with_body("PUT", routes::FAN_HOT, r#"{"cpu_c":70.0,"gpu_c":null,"board_c":null}"#))
            .await
            .expect("the hot router answers")
    });
    // Give the hot PUT every chance to push its config while PutProfile is held.
    let_other_tasks_run().await;
    // The hot PUT is still waiting (on the fans lock): were it done already, the test below
    // would pass without proving anything.
    assert!(!hot_task.is_finished(), "the hot PUT finished while PutProfile was still held");
    gate.notify_one();
    let profile_resp = profile_task.await.expect("the profile task joins");
    let hot_resp = hot_task.await.expect("the hot task joins");
    assert_eq!(profile_resp.status(), StatusCode::OK);
    assert_eq!(hot_resp.status(), StatusCode::OK);

    // The service saw the profile PUT's two sends back to back: the first config push after
    // PutProfile is the profile's own (it carries the profile), not the hot PUT's.
    let recorded = sent.lock().unwrap().clone();
    let after_put_profile = recorded
        .iter()
        .skip_while(|r| !matches!(r, canvas_proto::pipe::PipeRequest::PutProfile { .. }))
        .find_map(|r| match r {
            canvas_proto::pipe::PipeRequest::PutFanConfig { config } => Some(config),
            _ => None,
        })
        .expect("a config push follows PutProfile");
    assert!(
        after_put_profile.profiles.iter().any(|p| p.name == "quiet"),
        "a concurrent hot-limit push interleaved between the two sends of put_profile: {recorded:?}"
    );

    let saved = app.fans_last.read().await.clone().expect("fans_last is saved");
    assert_eq!(saved.hot_limits.cpu_c, Some(70.0), "the hot change survived");
    assert!(saved.profiles.iter().any(|p| p.name == "quiet"), "the profile change survived");
}

/// A service that answers `Ok` to everything (and its default fans config to `GetFanConfig`,
/// so a push reaches the send under test) except one request kind, which it never answers.
struct HangingPipe {
    hang_on: fn(&canvas_proto::pipe::PipeRequest) -> bool,
}

#[async_trait::async_trait]
impl canvas_daemon::pipe_client::PipeLink for HangingPipe {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, canvas_daemon::pipe_client::PipeError> {
        if (self.hang_on)(request) {
            std::future::pending::<()>().await;
        }
        if matches!(request, canvas_proto::pipe::PipeRequest::GetFanConfig) {
            return Ok(canvas_proto::pipe::PipeResponse::FanConfig { config: canvas_proto::config::FansFile::default() });
        }
        Ok(canvas_proto::pipe::PipeResponse::Ok)
    }
}

/// Issue #225: a service that never answers must not hold `fans_last` for ever. The route
/// answers 503 within the bound and the lock is free afterwards.
async fn assert_hung_service_is_a_503_and_frees_the_lock(
    hang_on: fn(&canvas_proto::pipe::PipeRequest) -> bool,
    method: &str,
    uri: &str,
    body: &str,
) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.pipe = Arc::new(HangingPipe { hang_on });
    app.fans_pipe_limit = std::time::Duration::from_millis(150);
    let app = Arc::new(app);
    *app.fans.write().await = Some(fans_with_hot());
    *app.fans_last.write().await = Some(canvas_proto::config::FansFile::default());
    let router = api::router(app.clone());

    // The outer 3 s (20x the 150 ms bound) keeps a regression (no bound) from hanging the test run: it fails here.
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        router.oneshot(request_with_body(method, uri, body)),
    )
    .await
    .expect("the route answered within 3 s: a hung service must not hang the route")
    .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    // The lock is free: another fans_last user proceeds at once.
    let free = tokio::time::timeout(std::time::Duration::from_millis(500), app.fans_last.write()).await;
    assert!(free.is_ok(), "fans_last is still held after the route answered 503");
}

fn profile_body_quiet() -> String {
    serde_json::json!({
        "name": "quiet",
        "headers": {"cpu_fan": {"mode": "fixed", "percent": 40}}
    })
    .to_string()
}

#[tokio::test]
async fn issue225_put_profile_with_a_service_that_never_answers_put_profile_is_a_503_and_frees_the_lock() {
    assert_hung_service_is_a_503_and_frees_the_lock(
        |r| matches!(r, canvas_proto::pipe::PipeRequest::PutProfile { .. }),
        "PUT",
        "/api/v1/fans/profiles/quiet",
        &profile_body_quiet(),
    )
    .await;
}

#[tokio::test]
async fn issue225_put_profile_with_a_service_that_never_answers_the_config_push_is_a_503_and_frees_the_lock() {
    assert_hung_service_is_a_503_and_frees_the_lock(
        |r| matches!(r, canvas_proto::pipe::PipeRequest::PutFanConfig { .. }),
        "PUT",
        "/api/v1/fans/profiles/quiet",
        &profile_body_quiet(),
    )
    .await;
}

#[tokio::test]
async fn issue225_put_fans_hot_with_a_service_that_never_answers_is_a_503_and_frees_the_lock() {
    assert_hung_service_is_a_503_and_frees_the_lock(
        |r| matches!(r, canvas_proto::pipe::PipeRequest::PutFanConfig { .. }),
        "PUT",
        routes::FAN_HOT,
        r#"{"cpu_c":70.0,"gpu_c":null,"board_c":null}"#,
    )
    .await;
}

fn install_body(installer: &str, signature: &str) -> String {
    serde_json::json!({ "installer": installer, "signature": signature }).to_string()
}

#[tokio::test]
async fn an_update_the_service_starts_is_a_202_with_the_version() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Started("0.2.1"));
    let response = router
        .oneshot(request_with_body("POST", routes::UPDATE_INSTALL, &install_body(r"C:\x\setup.exe", "c2ln")))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(json(response).await.get("version").and_then(|v| v.as_str()), Some("0.2.1"));
}

#[tokio::test]
async fn an_update_the_service_refuses_is_a_422_and_the_message_comes_through() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Error("validation"));
    let response = router
        .oneshot(request_with_body("POST", routes::UPDATE_INSTALL, &install_body(r"C:\x\setup.exe", "c2ln")))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(body.get("error").and_then(|v| v.as_str()), Some("validation"));
    assert_eq!(body.get("message").and_then(|v| v.as_str()), Some("the service said validation"));
}

#[tokio::test]
async fn an_update_while_one_runs_is_a_409() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Error("conflict"));
    let response = router
        .oneshot(request_with_body("POST", routes::UPDATE_INSTALL, &install_body(r"C:\x\setup.exe", "c2ln")))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn an_update_with_the_service_down_is_a_503() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Down);
    let response = router
        .oneshot(request_with_body("POST", routes::UPDATE_INSTALL, &install_body(r"C:\x\setup.exe", "c2ln")))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json(response).await.get("error").and_then(|v| v.as_str()), Some("service_unavailable"));
}

/// The tray falls back to the permission prompt only on 503. Every other answer below must be a
/// status it does not fall back on.
#[tokio::test]
async fn only_an_absent_pipe_is_a_503_for_an_update() {
    let cases: [(FakeReply, StatusCode); 6] = [
        (FakeReply::Down, StatusCode::SERVICE_UNAVAILABLE),
        (FakeReply::Broke, StatusCode::BAD_GATEWAY),
        (FakeReply::Error("unauthorized"), StatusCode::FORBIDDEN),
        (FakeReply::Error("internal"), StatusCode::INTERNAL_SERVER_ERROR),
        (FakeReply::Error("service_unavailable"), StatusCode::INTERNAL_SERVER_ERROR),
        (FakeReply::Error("something_new"), StatusCode::INTERNAL_SERVER_ERROR),
    ];
    for (reply, want) in cases {
        let (router, _app, _home) = build_with_pipe(reply);
        let response = router
            .oneshot(request_with_body("POST", routes::UPDATE_INSTALL, &install_body(r"C:\x\setup.exe", "c2ln")))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), want);
    }
}

#[tokio::test]
async fn an_answer_that_is_not_for_an_update_is_a_502() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Ok);
    let response = router
        .oneshot(request_with_body("POST", routes::UPDATE_INSTALL, &install_body(r"C:\x\setup.exe", "c2ln")))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
}

#[tokio::test]
async fn a_bad_update_body_is_a_422_before_the_service_hears_of_it() {
    // The fake would answer 202; a 422 proves the daemon refused first.
    for body in [
        install_body("setup.exe", "c2ln"),
        install_body(r"C:\x\setup.exe", ""),
        install_body(r"C:\x\setup.exe", &"a".repeat(4097)),
    ] {
        let (router, _app, _home) = build_with_pipe(FakeReply::Started("0.2.1"));
        let response = router
            .oneshot(request_with_body("POST", routes::UPDATE_INSTALL, &body))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn the_update_route_needs_the_token() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Started("0.2.1"));
    let response = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(routes::UPDATE_INSTALL)
                .header("host", "127.0.0.1:9430")
                .header("content-type", "application/json")
                .body(Body::from(install_body(r"C:\x\setup.exe", "c2ln")))
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_unknown_effect_is_a_404() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", "/api/v1/effects/not-an-effect"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_layout_routes_are_gone() {
    let (router, _app, _home) = build();
    for path in ["/api/v1/layouts", "/api/v1/layouts/default"] {
        let response = router
            .clone()
            .oneshot(request("GET", path))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path} is gone (#310)");
    }
    let response = router
        .oneshot(request_with_body("PUT", "/api/v1/layouts/active", r#"{"id":"x"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND, "the active layout route is gone (#310)");
}

#[tokio::test]
async fn the_devices_are_listed() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", routes::DEVICES))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert!(body.get("devices").and_then(|v| v.as_array()).is_some());
}

#[tokio::test]
async fn the_settings_round_trip() {
    let (router, _app, _home) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            routes::SETTINGS,
            r#"{"fps":25,"black_on_lock":true,"on_quit":"leave_last_frame","boot_color":null,"brightness":80,"power":"running"}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body.get("fps").and_then(|v| v.as_u64()), Some(25));
    assert_eq!(body.get("black_on_lock").and_then(|v| v.as_bool()), Some(true));

    let response = router
        .oneshot(request("GET", routes::SETTINGS))
        .await
        .expect("the router answers");
    let body = json(response).await;
    assert_eq!(body.get("fps").and_then(|v| v.as_u64()), Some(25));
    assert_eq!(body.get("brightness").and_then(|v| v.as_u64()), Some(80));
}

#[tokio::test]
async fn the_settings_refuse_an_out_of_range_fps() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request_with_body(
            "PUT",
            routes::SETTINGS,
            r#"{"fps":200,"black_on_lock":false,"on_quit":"black","boot_color":null,"brightness":100,"power":"running"}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_zone_panel_is_dismissed() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("POST", routes::DISMISS_ZONE_PANEL))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn onboarding_complete_is_saved_and_reported_in_status() {
    let (router, app, _home) = build();
    // A fresh install is not complete.
    let status = json(
        router.clone().oneshot(request("GET", routes::STATUS)).await.expect("the router answers"),
    )
    .await;
    assert_eq!(status.get("onboarding_complete").and_then(|v| v.as_bool()), Some(false));
    assert!(!app.store.read().await.config.onboarding_complete);

    // The route needs the token.
    let refused = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(routes::ONBOARDING_COMPLETE)
                .header("host", "127.0.0.1:9430")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(!app.store.read().await.config.onboarding_complete);

    let response = router
        .clone()
        .oneshot(request("POST", routes::ONBOARDING_COMPLETE))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.store.read().await.config.onboarding_complete);

    let status = json(
        router.oneshot(request("GET", routes::STATUS)).await.expect("the router answers"),
    )
    .await;
    assert_eq!(status.get("onboarding_complete").and_then(|v| v.as_bool()), Some(true));

    // It was written to disk, not only held in memory.
    let reloaded = canvas_daemon::storage::Store::load_from(&_home.path);
    assert!(reloaded.config.onboarding_complete, "the flag survives a reload");
}

#[tokio::test]
async fn the_onboarding_effects_are_hidden_from_the_list_but_activate() {
    let (router, app, _home) = build();
    let list = json(
        router.clone().oneshot(request("GET", routes::EFFECTS)).await.expect("the router answers"),
    )
    .await;
    let ids: Vec<&str> = list
        .get("effects")
        .and_then(|v| v.as_array())
        .expect("the effects list")
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()))
        .collect();
    assert!(!ids.contains(&"onboard-hello") && !ids.contains(&"onboard-sweep"));

    for id in ["onboard-hello", "onboard-sweep"] {
        let path = routes::EFFECT_ACTIVATE.replace("{id}", id);
        let response = router
            .clone()
            .oneshot(request_with_body("POST", &path, "{}"))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::OK, "{id} activates");
        // The onboarding effects are transient: no scene group is left playing one.
        let store = app.store.read().await;
        let plays = store.scenes.scenes.iter().flat_map(|s| s.groups.iter()).any(|g| {
            matches!(&g.plays, canvas_proto::scene::Plays::Effect { effect, .. } if effect == id)
        });
        assert!(!plays, "{id} is never saved as a group's effect");
        assert!(!store.effects.saved.contains_key(id), "{id} has no saved values");
    }
}

/// An app whose fake engine the test can read back.
fn build_with_engine() -> (axum::Router, Arc<App>, Arc<FakeEngine>, TempHome) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let mut store = store;
    // The scene the onboarding effect takes over from (Scenes, 0.14.0: the prior is the active
    // scene).
    let (lights, scenes) = common::a_scene("solid", &canvas_proto::props::Props::new());
    store.lights = lights;
    store.scenes = scenes;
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
    (api::router(app.clone()), app, engine, home)
}

async fn engine_effect(engine: &FakeEngine) -> Option<String> {
    engine.effect_id.lock().unwrap().clone()
}

#[tokio::test(start_paused = true)]
async fn an_onboarding_effect_restores_the_previous_effect_and_is_never_saved() {
    // The waits below are tokio sleeps on a PAUSED clock (class `cause:timing-test`, #72): they
    // advance virtual time to the onboarding timers instead of asking the machine to wait, so a
    // stalled runner cannot fire a restore early or delay one past the assert.
    let (router, app, engine, home) = build_with_engine();
    // Waits run 100 times faster: hello's 2 s + 8 s grace is 100 ms.
    app.transient.set_time_scale(0.01);

    // The owner's effect.
    let path = routes::EFFECT_ACTIVATE.replace("{id}", "rainbow_wave");
    let r = router.clone().oneshot(request_with_body("POST", &path, "{}")).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(engine_effect(&engine).await.as_deref(), Some("rainbow_wave"));

    // Hello plays: it runs on the engine, but the layout and the files keep rainbow-wave.
    let path = routes::EFFECT_ACTIVATE.replace("{id}", "onboard-hello");
    let r = router.clone().oneshot(request_with_body("POST", &path, "{}")).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(engine_effect(&engine).await.as_deref(), Some("onboard-hello"));
    assert!(app.transient.is_pending());
    {
        let store = app.store.read().await;
        let saved = store.scenes.scenes.iter().flat_map(|s| s.groups.iter()).find_map(|g| {
            match &g.plays {
                canvas_proto::scene::Plays::Effect { effect, .. } if effect == "rainbow_wave" => {
                    Some(effect.clone())
                }
                _ => None,
            }
        });
        assert_eq!(saved.as_deref(), Some("rainbow_wave"), "the scene still plays rainbow-wave");
        assert!(!store.effects.saved.contains_key("onboard-hello"));
    }
    let on_disk = std::fs::read_to_string(home.path.join("scenes.json")).unwrap_or_default()
        + &std::fs::read_to_string(home.path.join("effects.json")).unwrap_or_default();
    assert!(!on_disk.contains("onboard-"), "no onboard-* id reaches the files");

    // A second activation (the sweep) restarts the wait: hello's timer is outdated.
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    let path = routes::EFFECT_ACTIVATE.replace("{id}", "onboard-sweep");
    let r = router.clone().oneshot(request_with_body("POST", &path, "{}")).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    tokio::time::sleep(std::time::Duration::from_millis(70)).await;
    assert_eq!(
        engine_effect(&engine).await.as_deref(),
        Some("onboard-sweep"),
        "hello's old timer (100 ms) must not fire at 130 ms: the sweep re-armed it to 105 ms from 60 ms"
    );

    // Silence: the sweep (25 ms) + 80 ms grace after its start, the previous effect returns.
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    assert_eq!(engine_effect(&engine).await.as_deref(), Some("rainbow_wave"));
    assert!(!app.transient.is_pending());
}

#[tokio::test(start_paused = true)]
async fn activating_a_normal_effect_cancels_the_onboarding_restore() {
    // Paused clock: the 300 ms wait advances virtual time past the cancelled restore timer
    // (class `cause:timing-test`, #72); the machine's speed cannot decide the verdict.
    let (router, app, engine, _home) = build_with_engine();
    app.transient.set_time_scale(0.01);
    for id in ["onboard-hello", "solid"] {
        let path = routes::EFFECT_ACTIVATE.replace("{id}", id);
        let r = router.clone().oneshot(request_with_body("POST", &path, "{}")).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(engine_effect(&engine).await.as_deref(), Some("solid"), "the owner's choice stays");
}

#[tokio::test]
async fn the_config_is_exported_and_imported() {
    let (router, _app, _home) = build();
    let response = router
        .clone()
        .oneshot(request("GET", routes::CONFIG_EXPORT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let bundle = json(response).await;
    assert!(bundle.get("schema_version").is_some());
    assert!(bundle.get("layouts").is_some());
    assert!(bundle.get("zones").is_some());
    assert!(bundle.get("effects").is_some());
    assert!(bundle.get("fans").is_some());

    // The token is never in the bundle.
    let text = serde_json::to_string(&bundle).unwrap();
    assert!(!text.contains(TOKEN), "the bundle never carries the API token");

    // Import it back.
    let response = router
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &text))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_large_pattern_export_imports_back_and_other_routes_keep_the_default_limit() {
    use canvas_proto::color::Rgb8;
    use canvas_proto::pattern::{BuiltOn, Frame, Motion, Pattern};
    use canvas_proto::scene::Arrangement;

    let (router, app, _home) = build();
    // Three animated patterns (300 LEDs, 256 frames each): the exported JSON is over 2 MiB.
    for n in 1..=3u8 {
        let colors: Vec<Rgb8> = (0..300u32)
            .map(|i| Rgb8::new((i as u8).wrapping_add(n), (i as u8).wrapping_mul(2), (i as u8).wrapping_mul(3)))
            .collect();
        let frames: Vec<Frame> = (0..256)
            .map(|_| Frame {
                colors: colors.clone(),
                hold: 100,
                transition: None,
                extra: serde_json::Map::new(),
            })
            .collect();
        let pattern = Pattern {
            rev: 0,
            id: format!("pattern:Big{n}"),
            built_on: BuiltOn { led_count: 300, arrangement: Arrangement::Strip, grid: None, extra: Default::default() },
            frames,
            motion: Motion::none(),
            playback: None,
            extra: serde_json::Map::new(),
        };
        app.patterns.put_checked(pattern, None).expect("the pattern saves");
    }

    let export = router
        .clone()
        .oneshot(request("GET", routes::CONFIG_EXPORT))
        .await
        .expect("the export answers");
    assert_eq!(export.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(export.into_body(), 16 * 1024 * 1024)
        .await
        .expect("the export reads");
    // The bundle holds every file at once, so a backup can be larger than any one of them may be:
    // spaces after the JSON stand in for the scenes and stacks of a full setup.
    let text = String::from_utf8(bytes.to_vec()).expect("utf8 json");
    let text = format!("{text}{}", " ".repeat(canvas_daemon::paths::MAX_CONFIG_BYTES as usize));

    let imported = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &text))
        .await
        .expect("the import answers");
    assert_eq!(
        imported.status(),
        StatusCode::OK,
        "an export of {} bytes must import again",
        text.len()
    );

    // Over the import route's own limit, the daemon answers 413 with the API error shape.
    let huge = format!(
        "{{\"pad\":\"{}\"}}",
        "x".repeat(canvas_daemon::paths::MAX_BUNDLE_BYTES as usize + 1024)
    );
    let refused = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &huge))
        .await
        .expect("the import answers");
    assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let body = json(refused).await;
    assert_eq!(
        body.get("error").and_then(|v| v.as_str()),
        Some(canvas_proto::api::error_codes::VALIDATION),
        "{body}"
    );
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    assert!(message.contains("over the limit"), "{message}");

    // Another route keeps axum's 2 MiB default body limit.
    let over_default = format!("{{\"pad\":\"{}\"}}", "x".repeat(2 * 1024 * 1024 + 1024));
    let other = router
        .oneshot(request_with_body("PUT", routes::SETTINGS, &over_default))
        .await
        .expect("the route answers");
    assert_eq!(other.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

/// The bundle this test app exports, as the request body an import takes.
async fn exported_bundle(router: &axum::Router) -> String {
    let response = router
        .clone()
        .oneshot(request("GET", routes::CONFIG_EXPORT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    json(response).await.to_string()
}

/// The snapshot folder an import left, with its skip record. Panics when there is none.
fn snapshot_with_skips(home: &std::path::Path) -> std::path::PathBuf {
    let backups = canvas_daemon::paths::backups_dir_in(home);
    std::fs::read_dir(&backups)
        .expect("the backups folder is there")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| {
            path.is_dir()
                && path.join(canvas_daemon::storage::SNAPSHOT_SKIPS_FILE).is_file()
        })
        .expect("a snapshot with a skip record")
}

/// #632 review: an oversized `peripherals.json` is the #635 left-alone state. The import never
/// writes it, so its snapshot skips it, records the skip, and the import succeeds.
#[tokio::test]
async fn an_oversized_peripherals_file_does_not_refuse_the_import() {
    use std::io::Write as _;
    let (router, _app, home) = build();
    let bundle = exported_bundle(&router).await;
    // One file the import writes, so the snapshot has something to hold beside the skip record.
    canvas_daemon::storage::write_toml(
        &home.path.join("config.toml"),
        &canvas_proto::config::ConfigFile::default(),
    )
    .expect("the config is written");

    let path = home.path.join("peripherals.json");
    let mut file = std::fs::File::create(&path).expect("the oversized file is made");
    file.write_all(b"LOCKED").expect("the marker is written");
    file.set_len(canvas_daemon::paths::MAX_CONFIG_BYTES + 1)
        .expect("the file is grown past the cap");
    drop(file);
    let before = std::fs::read(&path).expect("the oversized file is readable in the test");

    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the import goes on");
    assert_eq!(
        std::fs::read(&path).expect("the file is still there"),
        before,
        "peripherals.json is byte for byte what it was"
    );

    let snapshot = snapshot_with_skips(&home.path);
    assert!(snapshot.join("config.toml").is_file(), "the files it writes are in the snapshot");
    let skips: serde_json::Value =
        serde_json::from_slice(&std::fs::read(snapshot.join(canvas_daemon::storage::SNAPSHOT_SKIPS_FILE)).expect("the skip record")).unwrap();
    assert!(
        skips.get("peripherals.json").is_some(),
        "the snapshot records that peripherals.json was not captured: {skips}"
    );

    // The import applied: the route saved over the settings, so their rev went up.
    let settings = json(
        router
            .oneshot(request("GET", routes::SETTINGS))
            .await
            .expect("the router answers"),
    )
    .await;
    assert_eq!(settings["rev"], 1, "the import wrote the settings: {settings}");
}

/// #632 review: a `layouts.json` another program holds is not a file the import writes. The
/// snapshot skips it, records the skip, and the import succeeds with the file untouched.
#[cfg(windows)]
#[tokio::test]
async fn a_locked_layouts_file_does_not_refuse_the_import() {
    use std::os::windows::fs::OpenOptionsExt;
    let (router, _app, home) = build();
    let bundle = exported_bundle(&router).await;

    let path = home.path.join("layouts.json");
    let before = br#"{"schema_version":1,"active":"mine","layouts":[]}"#;
    std::fs::write(&path, before).expect("the layouts file is written");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("the file is held");

    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the import goes on");
    drop(held);
    assert_eq!(
        std::fs::read(&path).expect("the file is still there"),
        before,
        "layouts.json is byte for byte what it was"
    );

    let snapshot = snapshot_with_skips(&home.path);
    let skips: serde_json::Value =
        serde_json::from_slice(&std::fs::read(snapshot.join(canvas_daemon::storage::SNAPSHOT_SKIPS_FILE)).expect("the skip record")).unwrap();
    assert!(
        skips.get("layouts.json").is_some(),
        "the snapshot records that layouts.json was not captured: {skips}"
    );
}

/// #632 review: a file the import WILL write that cannot be snapshotted refuses the import before
/// anything changes. It is a conflict, and the message names the file and the snapshot.
#[tokio::test]
async fn an_import_conflicts_when_a_file_it_writes_cannot_be_snapshotted() {
    let (router, _app, home) = build();
    let bundle = exported_bundle(&router).await;
    let config = home.path.join("config.toml");
    canvas_daemon::storage::write_toml(&config, &canvas_proto::config::ConfigFile::default())
        .expect("the config is written");
    let before = std::fs::read(&config).expect("the config is readable");

    let gate = canvas_daemon::storage::write_gate_in(&home.path);
    gate.fail_next();
    let response = router
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT, "a blocked store is a conflict");
    let body = json(response).await;
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.contains("config.toml"), "the message names the file: {message}");
    assert!(message.contains("snapshot"), "the message names the snapshot: {message}");
    assert_eq!(
        std::fs::read(&config).expect("the config is still there"),
        before,
        "config.toml is byte for byte what it was"
    );
    assert!(!home.path.join("effects.json").exists(), "nothing after the snapshot was written");
}

#[tokio::test]
async fn an_import_with_a_fan_value_below_the_floor_is_refused() {    let (router, _app, _home) = build();
    let bad = serde_json::json!({
        "schema_version": 1,
        "exported_at": "2026-10-26T00:00:00Z",
        "app_version": "0.1.0",
        "settings": {
            "fps": 30, "black_on_lock": false, "on_quit": "black",
            "boot_color": null, "brightness": 100, "power": "running"
        },
        "layouts": { "schema_version": 1, "active": "default", "layouts": [] },
        "zones": { "schema_version": 1, "sizes": {} },
        "effects": { "schema_version": 1, "saved": {}, "presets": {}, "favorites": [] },
        "fans": {
            "schema_version": 1,
            "floor_percent": 20,
            "active_profile": "Default",
            "profiles": [{
                "name": "Default",
                "headers": { "sys_fan1": { "mode": "fixed", "percent": 5 } }
            }],
            "boot_color": null
        }
    });
    let response = router
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bad.to_string()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

/// Review 323 S5: the config import and export, driven through the routes. The route hands the
/// daemon's devices to the migration, so a 0.13 bundle's matrix zone becomes a Grid light (with no
/// devices it could only be a Strip), and the export carries the scenes the import wrote.
#[tokio::test]
async fn a_0_13_import_migrates_with_the_devices_and_the_export_carries_the_scenes() {
    use canvas_proto::config::{EffectsFile, ExportBundle, LayoutsFile, ZonesFile};
    use canvas_proto::device::{DeviceId, DeviceInfo, ZoneInfo, ZoneKind};
    use canvas_proto::layout::{CaseForm, Layout, PlacedZone, ZoneShape};
    use canvas_proto::scene::Arrangement;

    /// A keyboard with one 2-LED matrix zone.
    fn keyboard() -> DeviceInfo {
        DeviceInfo {
            id: DeviceId("openrgb:kb".into()),
            name: "Keyboard".into(),
            vendor: "v".into(),
            kind: canvas_proto::device::DeviceKind::Keyboard,
            adapter: "openrgb".into(),
            adapter_index: 1,
            serial: String::new(),
            location: String::new(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "Keys".into(),
                kind: ZoneKind::Matrix { width: 2, height: 1, map: vec![Some(0), Some(1)] },
                led_count: 2,
                min_leds: 0,
                max_leds: 2,
                resizable: false,
            }],
            connected: true,
        }
    }

    let (router, app, home) = build();
    *app.devices.write().await = vec![keyboard()];

    // A 0.13 bundle: layouts only, no lights and no scenes.
    let layouts = LayoutsFile {
        schema_version: canvas_proto::config::LAYOUTS_SCHEMA,
        active: "a".into(),
        layouts: vec![Layout {
            id: "a".into(),
            name: "Gaming".into(),
            render_scale: Default::default(),
            sampling: Default::default(),
            zones: vec![PlacedZone {
                device_id: DeviceId("openrgb:kb".into()),
                zone_index: 0,
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
                rotation_deg: 0.0,
                reversed: false,
                visible: true,
                shape: ZoneShape::Auto,
                label: None,
                leds: None,
                part: None,
                locked: false,
            }],
            effect: None,
            case_form: CaseForm::None,
            landmarks: Vec::new(),
        }],
    };
    let bundle = ExportBundle {
        patterns: Vec::new(),
        schema_version: canvas_proto::config::EXPORT_SCHEMA,
        exported_at: "2026-11-12T00:00:00Z".into(),
        app_version: "0.13.0".into(),
        settings: canvas_proto::config::Settings::default(),
        layouts,
        zones: ZonesFile { schema_version: canvas_proto::config::ZONES_SCHEMA, sizes: Default::default(), extra: Default::default() },
        effects: EffectsFile { schema_version: canvas_proto::config::EFFECTS_SCHEMA, ..EffectsFile::default() },
        fans: canvas_proto::config::FansFile::default(),
        displays: Vec::new(),
        stacks: Vec::new(),
        lights: None,
        scenes: None,
    };
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &serde_json::to_string(&bundle).unwrap()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    // The migration ran with the route's device list: the keyboard's zone is a Grid light, not a
    // Strip one, and the scene carries the layout's name.
    let lights: canvas_proto::scene::LightsFile =
        serde_json::from_slice(&std::fs::read(home.path.join(canvas_proto::scene::LIGHTS_FILE)).unwrap())
            .expect("the import wrote lights.json");
    let kb = lights.lights.iter().find(|l| l.id == "openrgb:kb#z0").expect("the keyboard's zone is a light");
    assert_eq!(kb.arrangement, Arrangement::Grid, "the daemon's devices reached the migration");
    assert_eq!(app.store.read().await.scenes.scenes[0].name, "Gaming", "the store the route swapped in holds the scenes");

    // The export carries the scenes and the lights the import wrote.
    let response = router.oneshot(request("GET", routes::CONFIG_EXPORT)).await.expect("the router answers");
    let exported = json(response).await;
    assert_eq!(exported["scenes"]["scenes"][0]["name"], "Gaming", "the export carries the scenes: {exported}");
    assert_eq!(exported["lights"]["lights"][0]["id"], "openrgb:kb#z0", "and the lights");
}

#[tokio::test]
async fn the_readback_lists_the_devices() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(request("GET", routes::DIAG_READBACK))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert!(body.get("devices").and_then(|v| v.as_array()).is_some());
}

/// The headers a browser sends with a WebSocket handshake.
const UPGRADE_HEADERS: &str = "Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==";

/// Sends a raw HTTP request over an in-memory connection and returns the answer's status line.
///
/// The server is in memory (`common::serve_in_memory`), not on a loopback port: the test checks the
/// handshake the daemon's HTTP code answers, and a real socket added the operating system's own
/// faults to it (`10060` on connect, `10054` on read, #194).
///
/// The request names `127.0.0.1:9430` as its host, because that is the host the daemon's
/// guard allows.
async fn raw_get(server: &common::MemoryServer, target: &str, extra: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = server.connect();
    let request = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:9430\r\n{extra}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("the request is written");
    // The status line may arrive in more than one read.
    let mut answer = Vec::new();
    let mut buf = [0u8; 512];
    while !answer.contains(&b'\n') {
        let n = stream.read(&mut buf).await.expect("the answer is read");
        assert!(n > 0, "the server closed before it answered");
        answer.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&answer).lines().next().unwrap_or("").to_string()
}

/// A WebSocket upgrade for the preview route. A browser cannot put a header on the handshake,
/// so the token rides in the query string.
fn preview_upgrade(query: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(format!("{}{}", routes::PREVIEW, query))
        .header("host", "127.0.0.1:9430")
        .header("connection", "Upgrade")
        .header("upgrade", "websocket")
        .header("sec-websocket-version", "13")
        .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
        .body(Body::empty())
        .expect("the request builds")
}

#[tokio::test]
async fn the_preview_upgrade_with_only_a_query_token_passes_the_guard() {
    let (router, _app, _home) = build();
    // No Authorization header: the browser cannot send one on a WebSocket handshake. The
    // guard must let the handshake through, and the route checks the token in the query.
    let response = router
        .oneshot(preview_upgrade(&format!("?token={TOKEN}")))
        .await
        .expect("the router answers");
    assert_ne!(
        response.status(),
        StatusCode::UNAUTHORIZED,
        "the guard must not refuse the preview handshake"
    );
    // The route accepted the token and reached the upgrade itself. A unit test has no
    // hyper upgrade state, so the upgrade cannot happen here (426), but the answer is the
    // route's, not the guard's refusal.
    let body = json(response).await;
    assert!(
        body.get("error").is_none(),
        "the answer is not the guard's refusal: {body}"
    );
}

#[tokio::test]
async fn the_preview_socket_opens_with_only_a_query_token() {
    let (router, _app, _home) = build();
    let server = common::serve_in_memory(router);
    // The whole point of F1: a browser sends the token in the query and nothing else, and
    // the socket opens.
    let status = raw_get(&server, &format!("{}?token={TOKEN}", routes::PREVIEW), UPGRADE_HEADERS).await;
    assert!(status.contains("101"), "the socket opened: {status}");
}

#[tokio::test]
async fn the_preview_socket_without_a_token_is_refused() {
    let (router, _app, _home) = build();
    let server = common::serve_in_memory(router);
    let status = raw_get(&server, routes::PREVIEW, UPGRADE_HEADERS).await;
    assert!(status.contains("401"), "the handshake was refused: {status}");
}

#[tokio::test]
async fn the_preview_socket_with_a_wrong_query_token_is_refused() {
    let (router, _app, _home) = build();
    let server = common::serve_in_memory(router);
    let status = raw_get(&server, &format!("{}?token=not-the-token", routes::PREVIEW), UPGRADE_HEADERS).await;
    assert!(status.contains("401"), "the handshake was refused: {status}");
}

#[tokio::test]
async fn a_refused_request_from_the_tauri_origin_carries_the_cors_headers() {
    let (router, _app, _home) = build();
    // No token: the guard refuses it. A browser cannot read a 401 that comes back without
    // the CORS headers, and the editor would say "the daemon did not answer".
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .header("origin", "http://tauri.localhost")
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.headers().get("access-control-allow-origin").map(|v| v.to_str().unwrap()),
        Some("http://tauri.localhost"),
        "the browser must be able to read the refusal"
    );
}

#[tokio::test]
async fn a_refused_request_from_an_unknown_origin_carries_no_cors_headers() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(routes::DEVICES)
                .header("host", "127.0.0.1:9430")
                .header("origin", "https://evil.example")
                .header("authorization", format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(
        !response.headers().contains_key("access-control-allow-origin"),
        "an unknown origin gets no CORS headers"
    );
}

// ---------------------------------------------------------------- numeric displays

use canvas_daemon::displays;
use canvas_proto::device::DeviceId;
use canvas_proto::display::{DisplayConfig, DisplaySource, DisplayUnit};
use canvas_proto::fans::{FanHeaderStatus, FanMode, FansStatus, TempReading, TempSource};
use common::{chione_info, DisplayLog, FakeDisplay};
use std::sync::Mutex as StdMutex;
use std::time::{Duration, Instant};

/// The CHIONE's id, as the spine names it.
const ID: &str = "chione:1b80:b53c";

/// The display route for the CHIONE.
fn display_path() -> String {
    routes::DISPLAY.replace("{id}", ID)
}

/// The value route for the CHIONE.
fn value_path() -> String {
    routes::DISPLAY_VALUE.replace("{id}", ID)
}

/// Builds the app with a fake numeric display. The fake's log is returned for the assertions.
fn build_with_display(found: bool) -> (axum::Router, Arc<App>, TempHome, Arc<StdMutex<DisplayLog>>) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let log = Arc::new(StdMutex::new(DisplayLog {
        found: if found { vec![chione_info()] } else { Vec::new() },
        ..DisplayLog::default()
    }));
    let app = Arc::new(App::with_displays(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
        Box::new(FakeDisplay(log.clone())),
    ));
    // The tests never look at the real machine: ZEUS CAST really runs on it.
    app.displays.set_vendor_check(Arc::new(|| false));
    (api::router(app.clone()), app, home, log)
}

/// A saved config for the CHIONE.
fn config(source: DisplaySource, unit: DisplayUnit, decimals: u8, blink_above: Option<f32>) -> DisplayConfig {
    DisplayConfig { rev: 0, device: DeviceId(ID.into()), source, unit, decimals, blink_above, extra: Default::default() }
}

/// A `PUT` of a config to the CHIONE's route.
async fn put_config(router: &axum::Router, body: &DisplayConfig) -> axum::response::Response {
    let text = serde_json::to_string(body).expect("the config serializes");
    router
        .clone()
        .oneshot(request_with_body("PUT", &display_path(), &text))
        .await
        .expect("the router answers")
}

/// Fan status with temperatures and fan headers.
fn fans(temps: Vec<(TempSource, f32)>, headers: Vec<(&str, u32)>) -> FansStatus {
    FansStatus {
        hot_limits_rev: 0,
        profile_revs: Default::default(),
        chip_problem: None,
        chip_checked: true,
        gpu_fans_without_board: false,
        read_only: false,
        newer_files: Default::default(),
        test: None,
        can_test: false,
        chip: Some("NCT6687D-R @ 0xA20".into()),
        hardware_watchdog: None,
        headers: headers
            .into_iter()
            .map(|(id, rpm)| FanHeaderStatus {
                id: id.to_string(),
                label: id.to_string(),
                rpm: Some(rpm),
                pwm_percent: None,
                mode: FanMode::Bios,
                on_bios: true,
                override_reason: None,
                available: true,
                override_available: None,
            })
            .collect(),
        temps: temps
            .into_iter()
            .map(|(source, c)| TempReading { label: String::new(), source, celsius: Some(c) })
            .collect(),
        active_profile: "Default".into(),
        profiles: vec!["Default".into()],
        floor_percent: 30,
        hot: Vec::new(),
    }
}

/// Runs one pass of the display task at `now`. Returns the wait it asked for.
async fn pass(app: &App, now: Instant) -> Duration {
    displays::tick(app, now).await
}

#[tokio::test]
async fn an_unconfigured_display_is_never_connected_or_written() {
    let (_router, app, _home, log) = build_with_display(true);
    let mut now = Instant::now();
    for _ in 0..3 {
        now += pass(&app, now).await;
    }
    let log = log.lock().unwrap();
    assert_eq!(log.connects, 0, "a display with no saved config is never connected");
    assert!(log.writes.is_empty(), "and never written");
    assert_eq!(log.discovers, 0, "the task does not even enumerate with nothing saved");
}

#[tokio::test]
async fn a_configured_display_that_is_not_plugged_in_is_not_opened() {
    let (router, app, _home, log) = build_with_display(false);
    let response = put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let wait = pass(&app, Instant::now()).await;
    assert_eq!(wait, displays::ABSENT_POLL, "a missing display is looked for again later");
    let log = log.lock().unwrap();
    assert_eq!(log.discovers, 1, "it is enumerated");
    assert_eq!(log.connects, 0, "and not opened");
    assert!(log.writes.is_empty());
}

#[tokio::test]
async fn a_saved_config_is_written_at_the_interval_with_the_value() {
    let (router, app, _home, log) = build_with_display(true);
    let response = put_config(&router, &config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 1, None)).await;
    assert_eq!(response.status(), StatusCode::OK);
    *app.fans.write().await = Some(fans(vec![(TempSource::Cpu, 42.5)], vec![]));

    let now = Instant::now();
    let wait = pass(&app, now).await;
    assert_eq!(wait, Duration::from_millis(250));
    {
        let log = log.lock().unwrap();
        assert_eq!(log.connects, 1);
        assert_eq!(log.writes.len(), 1);
        let (device, value) = &log.writes[0];
        assert_eq!(device.0, ID);
        assert_eq!(value.value, Some(42.5));
        assert_eq!(value.decimals, 1);
        assert_eq!(value.unit, DisplayUnit::Celsius);
        assert!(!value.blink);
    }
    pass(&app, now + Duration::from_millis(250)).await;
    assert_eq!(log.lock().unwrap().writes.len(), 2, "the next write is one interval later");
}

#[tokio::test]
async fn fahrenheit_is_rounded_and_blinks_at_blink_above() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::CpuTemp, DisplayUnit::Fahrenheit, 0, Some(100.0))).await;
    let now = Instant::now();
    *app.fans.write().await = Some(fans(vec![(TempSource::Cpu, 37.8)], vec![]));
    pass(&app, now).await;
    *app.fans.write().await = Some(fans(vec![(TempSource::Cpu, 37.4)], vec![]));
    pass(&app, now + Duration::from_millis(250)).await;

    let log = log.lock().unwrap();
    let (_, hot) = &log.writes[0];
    assert_eq!(hot.value, Some(100.0), "37.8 C is 100.04 F, shown as 100");
    assert!(hot.blink, "100 is at blink_above 100");
    assert_eq!(hot.unit, DisplayUnit::Fahrenheit);
    let (_, cool) = &log.writes[1];
    assert_eq!(cool.value, Some(99.0), "37.4 C is 99.32 F, shown as 99");
    assert!(!cool.blink);
}

#[tokio::test]
async fn the_api_source_writes_nothing_until_a_value_arrives_and_holds_it_after_null() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::Api, DisplayUnit::Celsius, 1, None)).await;
    let mut now = Instant::now();
    now += pass(&app, now).await;
    {
        let log = log.lock().unwrap();
        assert_eq!(log.connects, 1, "the display is connected");
        assert!(log.writes.is_empty(), "no value yet, so no packet at all, blank or otherwise");
    }

    let set = |v: serde_json::Value| router.clone().oneshot(request_with_body("PUT", &value_path(), &v.to_string()));
    assert_eq!(set(serde_json::json!({ "value": 12.5 })).await.unwrap().status(), StatusCode::OK);
    pass(&app, now).await;
    assert_eq!(log.lock().unwrap().writes.last().unwrap().1.value, Some(12.5));

    let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(status[0]["shown"]["value"], serde_json::json!(12.5));
    assert_eq!(status[0]["info"]["connected"], serde_json::json!(true));

    // null is "no value": nothing is written and the display holds 12.5
    assert_eq!(set(serde_json::json!({ "value": null })).await.unwrap().status(), StatusCode::OK);
    now += Duration::from_millis(250);
    pass(&app, now).await;
    pass(&app, now + Duration::from_millis(250)).await;
    let log = log.lock().unwrap();
    assert_eq!(log.writes.len(), 1, "null writes no blank packet");
    assert!(log.writes.iter().all(|(_, v)| v.value.is_some()));
}

#[tokio::test]
async fn a_value_for_an_unknown_display_is_a_404() {
    let (router, _app, _home, _log) = build_with_display(true);
    let path = routes::DISPLAY_VALUE.replace("{id}", "chione:0000:0000");
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &path, r#"{"value": 1.0}"#))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(json(response).await["error"], "not_found");
}

#[tokio::test]
async fn a_value_the_display_refuses_writes_nothing_and_is_logged_once() {
    let (router, app, _home, log) = build_with_display(true);
    log.lock().unwrap().refuse_at = Some(1000.0);
    put_config(&router, &config(DisplaySource::Fixed { value: 1234.0 }, DisplayUnit::Celsius, 0, Some(10.0))).await;
    let mut now = Instant::now();
    for _ in 0..3 {
        now += pass(&app, now).await;
    }
    {
        let log = log.lock().unwrap();
        assert!(log.writes.is_empty(), "a refusal writes nothing, not even a blank");
        assert_eq!(log.connects, 1, "a refusal keeps the connection");
        assert_eq!(log.disconnects, 0);
    }
    {
        let runtime = app.displays.runtime.read().await;
        assert_eq!(runtime.refusal_warnings, 1, "the refusal is logged once");
        assert!(runtime.shown.is_empty(), "the refused value, and its blink flag, are not recorded");
    }

    // A value that fits clears the streak, so the next refusal is logged again.
    put_config(&router, &config(DisplaySource::Fixed { value: 500.0 }, DisplayUnit::Celsius, 0, None)).await;
    pass(&app, now).await;
    assert_eq!(log.lock().unwrap().writes.last().unwrap().1.value, Some(500.0));
    put_config(&router, &config(DisplaySource::Fixed { value: 1234.0 }, DisplayUnit::Celsius, 0, None)).await;
    pass(&app, now + Duration::from_millis(500)).await;
    assert_eq!(app.displays.runtime.read().await.refusal_warnings, 2);
    assert_eq!(log.lock().unwrap().writes.len(), 1, "still only the accepted 500");
}

#[tokio::test]
async fn a_missing_sensor_reading_writes_nothing() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 1, None)).await;
    // No fan status yet (the service is down): the CPU reading is missing.
    pass(&app, Instant::now()).await;
    assert!(log.lock().unwrap().writes.is_empty(), "no reading, no packet");
    assert_eq!(log.lock().unwrap().connects, 1);
    // A reading arrives and is written; it then goes missing again and the display is left alone.
    *app.fans.write().await = Some(fans(vec![(TempSource::Cpu, 40.0)], vec![]));
    pass(&app, Instant::now()).await;
    *app.fans.write().await = Some(fans(vec![], vec![]));
    pass(&app, Instant::now()).await;
    assert_eq!(log.lock().unwrap().writes.len(), 1);
}

#[tokio::test]
async fn a_cached_fan_reading_is_not_shown_after_the_pipe_warning_time_and_returns_with_the_service() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 1, None)).await;
    *app.fans.write().await = Some(fans(vec![(TempSource::Cpu, 42.5)], vec![]));
    let now = Instant::now();

    // The service has been away 5 s: a shorter gap than the warning keeps the reading.
    app.service_down_ms.store(5_000, std::sync::atomic::Ordering::SeqCst);
    pass(&app, now).await;
    {
        let log = log.lock().unwrap();
        assert_eq!(log.writes.len(), 1, "a short gap dropped the reading");
        assert_eq!(log.writes[0].1.value, Some(42.5), "{:?}", log.writes);
    }

    // Away 11 s, past PIPE_LOST_WARN_MS: the reading counts as not read and is not written.
    app.service_down_ms
        .store(canvas_proto::fans::PIPE_LOST_WARN_MS + 1_000, std::sync::atomic::Ordering::SeqCst);
    pass(&app, now + Duration::from_millis(250)).await;
    assert_eq!(
        log.lock().unwrap().writes.len(),
        1,
        "a cached reading was written after the warning time"
    );

    // The service returns: the reading shows again.
    app.service_down_ms.store(0, std::sync::atomic::Ordering::SeqCst);
    pass(&app, now + Duration::from_millis(500)).await;
    let log = log.lock().unwrap();
    assert_eq!(log.writes.len(), 2, "the reading did not return with the service");
    assert_eq!(log.writes[1].1.value, Some(42.5), "{:?}", log.writes);
}

#[tokio::test]
async fn a_fan_rpm_display_shows_the_header_speed() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::FanRpm { header: "pump_fan".into() }, DisplayUnit::Celsius, 0, None)).await;
    *app.fans.write().await = Some(fans(vec![], vec![("pump_fan", 2400)]));
    pass(&app, Instant::now()).await;
    let log = log.lock().unwrap();
    let (_, value) = &log.writes[0];
    assert_eq!(value.value, Some(2400.0));
    assert_eq!(value.mode, canvas_proto::display::DisplayMode::FanRpm);
}

#[tokio::test]
async fn a_failed_connect_backs_off_and_the_wait_doubles() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;
    log.lock().unwrap().fail_connect = 2;
    let t0 = Instant::now();
    assert_eq!(pass(&app, t0).await, Duration::from_secs(1), "first error: wait 1 s");
    assert_eq!(pass(&app, t0 + Duration::from_millis(500)).await, Duration::from_millis(500), "waits, no call");
    assert_eq!(log.lock().unwrap().connects, 1, "no connect while backing off");
    let t1 = t0 + Duration::from_secs(1);
    assert_eq!(pass(&app, t1).await, Duration::from_secs(2), "second error: wait doubles to 2 s");
    assert_eq!(log.lock().unwrap().connects, 2);
    let t2 = t1 + Duration::from_secs(2);
    assert_eq!(pass(&app, t2).await, Duration::from_millis(250), "connected and writing");
    let log = log.lock().unwrap();
    assert_eq!(log.connects, 3);
    assert_eq!(log.writes.len(), 1);
    assert_eq!(log.disconnects, 2, "each failure closes the device");
}

#[tokio::test]
async fn a_failed_write_drops_the_connection_and_retries_after_backoff() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;
    log.lock().unwrap().fail_write = 1;
    let t0 = Instant::now();
    assert_eq!(pass(&app, t0).await, Duration::from_secs(1));
    {
        let log = log.lock().unwrap();
        assert!(!log.connected, "the device is closed after the failed write");
        assert!(log.writes.is_empty());
    }
    assert!(app.displays.runtime.read().await.shown.is_empty(), "nothing is shown while closed");
    assert_eq!(pass(&app, t0 + Duration::from_secs(1)).await, Duration::from_millis(250));
    assert_eq!(log.lock().unwrap().writes.len(), 1, "reconnected and written");
}

#[tokio::test]
async fn delete_stops_the_writes_and_closes_the_device() {
    let (router, app, _home, log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;
    let now = Instant::now();
    pass(&app, now).await;
    assert_eq!(log.lock().unwrap().writes.len(), 1);

    let response = router.clone().oneshot(request("DELETE", &display_path())).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    {
        let log = log.lock().unwrap();
        assert_eq!(log.disconnects, 1, "the device is closed");
        assert!(!log.connected);
    }
    let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    // The config is gone, so the display is listed again with the default config: it is there,
    // but it is not driven.
    assert_eq!(status.as_array().map(Vec::len), Some(1), "the display is listed again");
    assert_eq!(status[0]["config"]["source"]["kind"], serde_json::json!("cpu_temp"));
    assert_eq!(status[0]["shown"], serde_json::json!(null));
    assert_eq!(status[0]["info"]["connected"], serde_json::json!(false));

    let wait = pass(&app, now + Duration::from_millis(250)).await;
    assert_eq!(wait, displays::IDLE_POLL, "nothing to drive");
    {
        let log = log.lock().unwrap();
        assert_eq!(log.writes.len(), 1, "no write after the delete");
        assert_eq!(log.connects, 1, "and no reconnect");
    }

    let again = router.clone().oneshot(request("DELETE", &display_path())).await.unwrap();
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_bad_config_is_refused_with_422_and_nothing_is_saved() {
    let (router, _app, home, _log) = build_with_display(true);
    let other_device = DisplayConfig {
        rev: 0,
        device: DeviceId("chione:0000:0000".into()),
        ..config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 1, None)
    };
    let refused = [
        other_device,
        config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 2, None),
        config(DisplaySource::FanRpm { header: "pump_fan".into() }, DisplayUnit::Celsius, 1, None),
    ];
    for body in &refused {
        let response = put_config(&router, body).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{body:?}");
        assert_eq!(json(response).await["error"], "validation");
    }
    assert!(!home.path.join("displays.json").exists(), "a refused config writes nothing");
}

#[tokio::test]
async fn a_saved_config_is_written_to_displays_json_and_reloaded() {
    let (router, _app, home, _log) = build_with_display(true);
    let saved = config(DisplaySource::BoardTemp { sensor: "board_temp0".into() }, DisplayUnit::Fahrenheit, 1, Some(90.0));
    assert_eq!(put_config(&router, &saved).await.status(), StatusCode::OK);
    let file = home.path.join("displays.json");
    assert!(file.exists(), "displays.json is in the user directory");
    let reloaded = canvas_daemon::storage::Store::load_from(&home.path);
    assert_eq!(reloaded.displays.displays, vec![canvas_proto::display::DisplayConfig { rev: 1, ..saved }]);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"schema_version\": 1"), "{text}");
}

#[tokio::test]
async fn a_value_for_a_display_not_on_the_api_source_is_a_422() {
    let (router, _app, _home, _log) = build_with_display(true);
    put_config(&router, &config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 1, None)).await;
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &value_path(), r#"{"value": 40.0}"#))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(json(response).await["error"], "validation");
}

// ---------------------------------------------------------------- an unconfigured display is listed

#[tokio::test]
async fn an_unconfigured_display_is_listed_but_never_opened() {
    let (router, app, _home, log) = build_with_display(true);
    let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(status.as_array().map(Vec::len), Some(1), "the display is listed");
    assert_eq!(status[0]["info"]["id"], serde_json::json!(ID));
    assert_eq!(status[0]["info"]["name"], serde_json::json!("GAMDIAS CHIONE Digital Display"));
    assert_eq!(status[0]["info"]["digits"], serde_json::json!(4));
    assert_eq!(status[0]["info"]["connected"], serde_json::json!(false), "it is never opened");
    // The default config: CPU temperature, Celsius, one decimal, no blink.
    assert_eq!(status[0]["config"]["device"], serde_json::json!(ID));
    assert_eq!(status[0]["config"]["source"]["kind"], serde_json::json!("cpu_temp"));
    assert_eq!(status[0]["config"]["unit"], serde_json::json!("celsius"));
    assert_eq!(status[0]["config"]["decimals"], serde_json::json!(1));
    assert_eq!(status[0]["config"]["blink_above"], serde_json::json!(null));
    assert_eq!(status[0]["shown"], serde_json::json!(null), "nothing is shown yet");

    // The task does not drive it: with no saved config nothing is opened or written.
    let mut now = Instant::now();
    for _ in 0..3 {
        now += pass(&app, now).await;
    }
    let log = log.lock().unwrap();
    assert_eq!(log.connects, 0, "a display with no saved config is never connected");
    assert!(log.writes.is_empty(), "and never written");
}

#[tokio::test]
async fn the_enumeration_is_cached_so_a_polling_page_does_not_enumerate_again() {
    let (router, _app, _home, log) = build_with_display(true);
    for _ in 0..3 {
        let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
        assert_eq!(status.as_array().map(Vec::len), Some(1), "the display is listed every time");
    }
    assert_eq!(log.lock().unwrap().discovers, 1, "the enumeration is cached");
}

#[tokio::test]
async fn configuring_a_listed_display_drives_it_and_deleting_it_lists_it_again() {
    let (router, app, _home, log) = build_with_display(true);
    let listed = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(listed[0]["config"]["source"]["kind"], serde_json::json!("cpu_temp"), "the default config");

    // Saving a config makes the task drive it.
    let saved = config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None);
    assert_eq!(put_config(&router, &saved).await.status(), StatusCode::OK);
    let now = Instant::now();
    pass(&app, now).await;
    {
        let log = log.lock().unwrap();
        assert_eq!(log.connects, 1, "the display is opened once it has a config");
        assert_eq!(log.writes.len(), 1);
    }
    let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(status.as_array().map(Vec::len), Some(1), "listed once, not twice");
    assert_eq!(status[0]["config"]["source"]["kind"], serde_json::json!("fixed"), "the saved config, not the default");
    assert_eq!(status[0]["info"]["connected"], serde_json::json!(true));

    // Deleting it: listed again with the default config, and no longer driven.
    assert_eq!(router.clone().oneshot(request("DELETE", &display_path())).await.unwrap().status(), StatusCode::OK);
    let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(status.as_array().map(Vec::len), Some(1), "listed again");
    assert_eq!(status[0]["config"]["source"]["kind"], serde_json::json!("cpu_temp"), "back to the default config");
    assert_eq!(status[0]["shown"], serde_json::json!(null));
    assert_eq!(status[0]["info"]["connected"], serde_json::json!(false), "and not connected");
    pass(&app, now + Duration::from_millis(250)).await;
    let log = log.lock().unwrap();
    assert_eq!(log.writes.len(), 1, "no write after the delete");
    assert_eq!(log.connects, 1, "and no reconnect");
}

// ---------------------------------------------------------------- F3, F5, F6

/// A display whose write waits for the test, to prove the routes answer while the device is busy.
struct SlowDisplay {
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
    connected: bool,
}

impl canvas_adapters::resume::ResumeBehavior for SlowDisplay {
    fn on_resume(&self) -> canvas_adapters::resume::OnResume {
        // A test fake: it holds no mode.
        canvas_adapters::resume::OnResume::NothingToRestore
    }
}

#[async_trait::async_trait]
impl canvas_proto::traits::NumericDisplayAdapter for SlowDisplay {
    fn name(&self) -> &'static str {
        "slow-display"
    }
    async fn connect(&mut self) -> Result<(), canvas_proto::traits::AdapterError> {
        self.connected = true;
        Ok(())
    }
    async fn disconnect(&mut self) -> Result<(), canvas_proto::traits::AdapterError> {
        self.connected = false;
        Ok(())
    }
    fn is_connected(&self) -> bool {
        self.connected
    }
    async fn discover(&mut self) -> Result<Vec<canvas_proto::display::DisplayInfo>, canvas_proto::traits::AdapterError> {
        Ok(vec![chione_info()])
    }
    async fn write_value(
        &mut self,
        _device: &DeviceId,
        _value: &canvas_proto::display::DisplayValue,
    ) -> Result<(), canvas_proto::traits::AdapterError> {
        self.started.notify_one();
        self.release.notified().await;
        Ok(())
    }
    fn write_interval_ms(&self) -> u32 {
        250
    }
}

#[tokio::test]
async fn the_routes_answer_while_a_write_is_in_flight() {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let app = Arc::new(App::with_displays(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
        Box::new(SlowDisplay { started: started.clone(), release: release.clone(), connected: false }),
    ));
    app.displays.set_vendor_check(Arc::new(|| false));
    let router = api::router(app.clone());
    put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;

    let task = {
        let app = app.clone();
        tokio::spawn(async move { displays::tick(&app, Instant::now()).await })
    };
    started.notified().await; // the tick is inside write_value, holding the adapter

    let wait = Duration::from_secs(2);
    let get = tokio::time::timeout(wait, router.clone().oneshot(request("GET", routes::DISPLAYS)))
        .await
        .expect("GET /displays answers while the device is busy")
        .unwrap();
    assert_eq!(get.status(), StatusCode::OK);
    let put = tokio::time::timeout(
        wait,
        router.clone().oneshot(request_with_body("PUT", &value_path(), r#"{"value": 1.0}"#)),
    )
    .await
    .expect("PUT /value answers while the device is busy")
    .unwrap();
    // 422: the saved source is Fixed, not Api. The point is that the route answered at all.
    assert_eq!(put.status(), StatusCode::UNPROCESSABLE_ENTITY);

    release.notify_one();
    task.await.unwrap();
}

#[tokio::test]
async fn the_display_is_not_opened_while_the_vendor_app_runs() {
    let (router, app, _home, log) = build_with_display(true);
    let running = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let checks = Arc::new(std::sync::atomic::AtomicU32::new(0));
    {
        let (running, checks) = (running.clone(), checks.clone());
        app.displays.set_vendor_check(Arc::new(move || {
            checks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            running.load(std::sync::atomic::Ordering::SeqCst)
        }));
    }
    put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;

    let t0 = Instant::now();
    assert_eq!(pass(&app, t0).await, displays::VENDOR_POLL);
    assert_eq!(log.lock().unwrap().connects, 0, "ZEUS CAST is running: nothing is opened");
    assert!(log.lock().unwrap().writes.is_empty());
    let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(status[0]["info"]["connected"], serde_json::json!(false), "reported as not connected");
    assert!(app.displays.runtime.read().await.vendor_blocked);

    // Still running at the next poll: still closed, still one check per poll.
    assert_eq!(pass(&app, t0 + displays::VENDOR_POLL).await, displays::VENDOR_POLL);
    assert_eq!(log.lock().unwrap().connects, 0);
    assert_eq!(checks.load(std::sync::atomic::Ordering::SeqCst), 2, "re-checked on each poll");

    // ZEUS CAST exits: the next poll opens the display and writes.
    running.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(pass(&app, t0 + displays::VENDOR_POLL * 2).await, Duration::from_millis(250));
    assert_eq!(log.lock().unwrap().connects, 1);
    assert_eq!(log.lock().unwrap().writes.len(), 1);
    assert!(!app.displays.runtime.read().await.vendor_blocked);
}

/// #14 review: a vendor check that panics is "unknown", never "not running". The display stays
/// closed (no connect, no write) until a check succeeds.
#[tokio::test]
async fn a_panicking_vendor_check_keeps_the_display_closed() {
    let (router, app, _home, log) = build_with_display(true);
    let broken = Arc::new(std::sync::atomic::AtomicBool::new(true));
    {
        let broken = broken.clone();
        app.displays.set_vendor_check(Arc::new(move || {
            if broken.load(std::sync::atomic::Ordering::SeqCst) {
                panic!("process snapshot failed");
            }
            false
        }));
    }
    put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;

    let t0 = Instant::now();
    assert_eq!(pass(&app, t0).await, displays::VENDOR_POLL);
    assert_eq!(pass(&app, t0 + displays::VENDOR_POLL).await, displays::VENDOR_POLL);
    assert_eq!(log.lock().unwrap().connects, 0, "unknown: nothing is opened");
    assert!(log.lock().unwrap().writes.is_empty(), "unknown: nothing is written");
    assert!(app.displays.runtime.read().await.vendor_unknown);
    assert!(!app.displays.runtime.read().await.vendor_blocked, "unknown is not claimed as ZEUS CAST");

    // The check recovers: the display opens and writes.
    broken.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(pass(&app, t0 + displays::VENDOR_POLL * 2).await, Duration::from_millis(250));
    assert_eq!(log.lock().unwrap().connects, 1);
    assert_eq!(log.lock().unwrap().writes.len(), 1);
    assert!(!app.displays.runtime.read().await.vendor_unknown);

    // It breaks again while the display is open: the display is closed at the next vendor poll.
    broken.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(pass(&app, t0 + displays::VENDOR_POLL * 3).await, displays::VENDOR_POLL);
    assert!(app.displays.runtime.read().await.vendor_unknown);
    let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(status[0]["info"]["connected"], serde_json::json!(false));
}

/// #14: the editor warned about ZEUS CAST on every visit because the API never said whether it ran.
/// `info.blocked_by` follows the poll loop's own process check, both ways, within one poll.
#[tokio::test]
async fn the_api_reports_the_vendor_app_within_one_poll_of_it_starting_and_exiting() {
    let (router, app, _home, _log) = build_with_display(true);
    let running = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let running = running.clone();
        app.displays
            .set_vendor_check(Arc::new(move || running.load(std::sync::atomic::Ordering::SeqCst)));
    }
    put_config(&router, &config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None)).await;
    let blocked_by = || async {
        let status = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
        status[0]["info"]["blocked_by"].clone()
    };

    // ZEUS CAST is not running: connected, nothing blocks it.
    let t0 = Instant::now();
    pass(&app, t0).await;
    assert_eq!(blocked_by().await, serde_json::Value::Null, "not running: no warning");
    let connected = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(connected[0]["info"]["connected"], serde_json::json!(true));

    // It starts while the display is open: the next vendor poll reports it by name, closes the
    // display, and the status reads as not connected.
    running.store(true, std::sync::atomic::Ordering::SeqCst);
    pass(&app, t0 + displays::VENDOR_POLL).await;
    assert_eq!(blocked_by().await, serde_json::json!("ZEUS CAST"));
    let held = json(router.clone().oneshot(request("GET", routes::DISPLAYS)).await.unwrap()).await;
    assert_eq!(held[0]["info"]["connected"], serde_json::json!(false));

    // It exits: the next poll clears it.
    running.store(false, std::sync::atomic::Ordering::SeqCst);
    pass(&app, t0 + displays::VENDOR_POLL * 2).await;
    assert_eq!(blocked_by().await, serde_json::Value::Null, "exited: the warning goes");
}

#[tokio::test]
async fn the_real_vendor_check_matches_a_process_name_exactly() {
    // Not the real machine's answer (ZEUS CAST may be running here); only that it runs and returns.
    let _ = displays::vendor_app_running();
    assert_eq!(displays::VENDOR_EXE, "ZEUS CAST.exe");
}

#[tokio::test]
async fn repeating_an_unchanged_put_does_not_reset_the_backoff() {
    let (router, app, _home, log) = build_with_display(true);
    let body = config(DisplaySource::Fixed { value: 5.0 }, DisplayUnit::Celsius, 0, None);
    put_config(&router, &body).await;
    log.lock().unwrap().fail_connect = 5;
    let t0 = Instant::now();
    assert_eq!(pass(&app, t0).await, Duration::from_secs(1));
    assert_eq!(pass(&app, t0 + Duration::from_secs(1)).await, Duration::from_secs(2));
    assert_eq!(log.lock().unwrap().connects, 2);

    // The same config again: the backoff keeps counting (no connect, no reset to 1 s).
    assert_eq!(put_config(&router, &body).await.status(), StatusCode::OK);
    assert_eq!(pass(&app, t0 + Duration::from_millis(1500)).await, Duration::from_millis(1500), "still waiting out the 2 s");
    assert_eq!(log.lock().unwrap().connects, 2, "an unchanged PUT retries nothing");
    assert_eq!(pass(&app, t0 + Duration::from_secs(3)).await, Duration::from_secs(4), "the wait keeps doubling");

    // A changed config does drop the pacing and retry at once.
    let changed = config(DisplaySource::Fixed { value: 6.0 }, DisplayUnit::Celsius, 0, None);
    put_config(&router, &changed).await;
    assert_eq!(pass(&app, t0 + Duration::from_millis(3100)).await, Duration::from_secs(1));
    assert_eq!(log.lock().unwrap().connects, 4);
}

// ---------------------------------------------------------------- export and import of displays

#[tokio::test]
async fn displays_are_exported_and_a_bundle_without_the_field_still_imports() {
    let (router, app, home, _log) = build_with_display(true);
    let saved = config(DisplaySource::BoardTemp { sensor: "board_temp0".into() }, DisplayUnit::Fahrenheit, 1, Some(90.0));
    put_config(&router, &saved).await;
    // The first save of a display is at rev 1, and the export carries it.
    let saved = canvas_proto::display::DisplayConfig { rev: 1, ..saved };

    let bundle = json(router.clone().oneshot(request("GET", routes::CONFIG_EXPORT)).await.unwrap()).await;
    assert_eq!(bundle["displays"].as_array().map(Vec::len), Some(1), "the export carries the display configs");
    assert_eq!(bundle["displays"][0]["device"], serde_json::json!(ID));

    // Delete the display, then import the bundle: displays.json comes back from it.
    router.clone().oneshot(request("DELETE", &display_path())).await.unwrap();
    assert!(app.store.read().await.displays.displays.is_empty());
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle.to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(app.store.read().await.displays.displays, vec![saved.clone()]);
    let reloaded = canvas_daemon::storage::Store::load_from(&home.path);
    assert_eq!(reloaded.displays.displays, vec![saved]);

    // A bundle from before displays has no `displays` key and still imports. As with the other
    // files, the import replaces what was saved, so the display configs are now empty.
    let mut old = bundle.clone();
    old.as_object_mut().unwrap().remove("displays");
    assert!(old.get("displays").is_none());
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &old.to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "a bundle without displays imports");
    assert!(app.store.read().await.displays.displays.is_empty());
    assert!(canvas_daemon::storage::Store::load_from(&home.path).displays.displays.is_empty());
}

#[tokio::test]
async fn an_import_with_a_bad_display_config_is_refused() {
    let (router, app, _home, _log) = build_with_display(true);
    let mut bundle = json(router.clone().oneshot(request("GET", routes::CONFIG_EXPORT)).await.unwrap()).await;
    let bad = config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 2, None);
    bundle["displays"] = serde_json::json!([bad]);
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle.to_string()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(app.store.read().await.displays.displays.is_empty());
}

#[tokio::test]
async fn identify_is_an_override_that_stop_ends_even_with_output_paused() {
    use canvas_proto::device::DeviceKind;
    use canvas_proto::traits::FrameSink;
    let (router, app, _home) = build();
    *app.devices.write().await = vec![
        common::device("Board", DeviceKind::Motherboard, 12),
        common::device("Ram", DeviceKind::Motherboard, 8),
    ];
    // Paused output: the engine renders nothing, and identify must still show.
    let response = router
        .clone()
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"power":"paused"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let (tx, rx) = tokio::sync::watch::channel(Vec::new());
    let sink = canvas_daemon::state::DeviceSink::with_gate(
        canvas_proto::DeviceId("fake:Board".into()),
        tx,
        app.identify.clone(),
    );

    let path = routes::DEVICE_IDENTIFY.replace("{id}", "fake:Board");
    let response = router
        .clone()
        .oneshot(request_with_body("POST", &path, r#"{"zone":0,"led":4,"count":3}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.identify.is_active());
    let frame = rx.borrow().clone();
    let lit: Vec<usize> =
        frame.iter().enumerate().filter(|(_, c)| **c != canvas_proto::Rgb8::BLACK).map(|(i, _)| i).collect();
    assert_eq!(lit, vec![4, 5, 6]);

    // The engine's own frames are silent during the override.
    sink.submit(vec![canvas_proto::Rgb8::WHITE; 12]);
    let still: Vec<usize> = rx
        .borrow()
        .iter()
        .enumerate()
        .filter(|(_, c)| **c != canvas_proto::Rgb8::BLACK)
        .map(|(i, _)| i)
        .collect();
    assert_eq!(still, vec![4, 5, 6], "the engine's frame was dropped");

    // A zone or LED that does not exist is a validation error.
    let response = router
        .clone()
        .oneshot(request_with_body("POST", &path, r#"{"zone":3,"led":0}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let response = router
        .clone()
        .oneshot(request_with_body("POST", &path, r#"{"zone":0,"led":12}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // `stop` ends it.
    let response = router
        .oneshot(request_with_body("POST", &path, r#"{"zone":0,"led":0,"stop":true}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(!app.identify.is_active());
    sink.submit(vec![canvas_proto::Rgb8::WHITE; 12]);
    assert_eq!(rx.borrow().len(), 12, "engine frames flow again");
}

/// #715: an identify that would light no LED (the stick rings take no frame) is refused, and the
/// other lights are not blacked out for it.
#[tokio::test]
async fn an_identify_that_would_light_nothing_is_refused_and_blacks_nothing() {
    use canvas_proto::device::DeviceKind;
    let (router, app, _home) = build();
    let mut ring = common::device("Pad", DeviceKind::Other, 12);
    ring.id = canvas_proto::DeviceId("ring:pad".into());
    let mut away = common::device("Away", DeviceKind::Dram, 8);
    away.connected = false;
    *app.devices.write().await = vec![common::device("Board", DeviceKind::Motherboard, 12), ring, away];
    let (tx, rx) = tokio::sync::watch::channel(Vec::new());
    app.identify.register(canvas_proto::DeviceId("fake:Board".into()), tx);

    for (id, words) in [("ring:pad", "stick rings"), ("fake:Away", "not connected")] {
        let path = routes::DEVICE_IDENTIFY.replace("{id}", id);
        let (status, answer) = send(&router, "POST", &path, serde_json::json!({ "zone": 0, "led": 0 })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{id}: {answer}");
        assert!(answer.to_string().contains(words), "{id}: {answer}");
        assert!(!app.identify.is_active(), "{id} holds no light");
        assert!(rx.borrow().is_empty(), "{id}: no other device got a frame");
    }
}

/// #81: each identify request logs the OpenRGB controller it went to and whether the frame was
/// queued for the writer, so a stick that stays dark can be told apart from an identify that
/// never went out.
#[tokio::test]
async fn an_identify_request_logs_the_controller_and_whether_the_frame_was_queued() {
    use canvas_proto::device::DeviceKind;
    let logs = common::LogBuf::default();
    let _log = logs.install();
    let (router, app, _home) = build();
    let mut ram = common::device("Ram", DeviceKind::Dram, 8);
    ram.adapter = "openrgb".into();
    ram.adapter_index = 3;
    ram.location = "SMBus 0x73".into();
    *app.devices.write().await = vec![common::device("Board", DeviceKind::Motherboard, 12), ram];

    // A writer for both devices, so their frames are queued.
    let (board_tx, _board_rx) = tokio::sync::watch::channel(Vec::new());
    let (ram_tx, _ram_rx) = tokio::sync::watch::channel(Vec::new());
    app.identify.register(canvas_proto::DeviceId("fake:Board".into()), board_tx);
    app.identify.register(canvas_proto::DeviceId("fake:Ram".into()), ram_tx);

    let path = routes::DEVICE_IDENTIFY.replace("{id}", "fake:Ram");
    let response = router
        .clone()
        .oneshot(request_with_body("POST", &path, r#"{"zone":0,"led":2,"count":3}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let text = logs.text();
    let line = text
        .lines()
        .find(|l| l.contains("identify queued for"))
        .unwrap_or_else(|| panic!("no identify-queued line:
{text}"));
    assert!(line.contains("INFO"), "{line}");
    assert!(line.contains("openrgb controller 3 (fake:Ram; Ram, SMBus 0x73)"), "{line}");
    assert!(line.contains("3 of 8 LEDs white from zone 0 LED 2"), "{line}");
    assert!(line.contains("1 other device gets an all-black frame"), "{line}");
    assert_eq!(text.lines().filter(|l| l.contains("identify queued for")).count(), 1, "one line per request: {text}");

    // A device with no writer: the frame goes nowhere, and the line says so.
    let mut orphan = common::device("Orphan", DeviceKind::Dram, 4);
    orphan.adapter = "openrgb".into();
    orphan.adapter_index = 4;
    orphan.location = "SMBus 0x74".into();
    *app.devices.write().await = vec![common::device("Board", DeviceKind::Motherboard, 12), orphan];
    let path = routes::DEVICE_IDENTIFY.replace("{id}", "fake:Orphan");
    let response = router
        .oneshot(request_with_body("POST", &path, r#"{"zone":0,"led":0,"count":1}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let text = logs.text();
    let line = text
        .lines()
        .find(|l| l.contains("identify dropped for"))
        .unwrap_or_else(|| panic!("no identify-dropped line:
{text}"));
    assert!(line.contains("INFO"), "{line}");
    assert!(line.contains("openrgb controller 4 (fake:Orphan; Orphan, SMBus 0x74)"), "{line}");
    assert!(line.contains("the device has no writer"), "{line}");
    assert!(line.contains("nothing was sent"), "{line}");
}

// ---- user presets (#9) ----

/// A number property value as the API writes it.
fn num(v: f64) -> serde_json::Value {
    serde_json::json!({ "type": "number", "value": v })
}

/// Sends one request and returns the status and the JSON body.
async fn send(
    router: &axum::Router,
    method: &str,
    path: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let response = router
        .clone()
        .oneshot(request_with_body(method, path, &body.to_string()))
        .await
        .expect("the router answers");
    let status = response.status();
    (status, json(response).await)
}

fn preset_names(body: &serde_json::Value) -> Vec<String> {
    body.get("user_presets")
        .and_then(|v| v.as_array())
        .expect("the user presets")
        .iter()
        .filter_map(|p| p.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .collect()
}

/// Names a person might type, shared with the other #946 tests: a space, capitals, accents,
/// Japanese, and the characters that change a URL path.
const AWKWARD_NAMES: &[&str] = &[
    "Night Storm",
    "CAFÉ NOIR",
    "夜の光",
    "a#b",
    "a%b",
    "a?b",
    "My Effect 2",
];

/// One path segment, as a client sends it: every byte but an unreserved one percent-encoded.
fn segment(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The same name with its ASCII letters the other way round.
fn other_case(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else if c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c
            }
        })
        .collect()
}

#[tokio::test]
async fn a_preset_is_applied_on_the_defaults_not_on_the_saved_values() {
    // D9.1. Before the fix the saved values (here speed 77, set by a patch) were laid over the
    // preset, so applying a one-key preset kept the speed of the last session. The saved values
    // are the effect's starting values now (`PATCH /effects/{id}/defaults`).
    let (router, _app, engine, _home) = build_with_engine();
    let (status, _) = send(&router, "POST", "/api/v1/effects/aurora/activate", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &router,
        "PATCH",
        "/api/v1/effects/aurora/defaults",
        serde_json::json!({ "speed": num(77.0), "bands": num(5.0) }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // A user preset with a single key.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Only scale", "props": { "scale": num(2.0) } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/activate",
        serde_json::json!({ "preset": "Only scale" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let props = body.get("props").expect("the props come back");
    // The schema defaults (speed 20, bands 3) plus the preset's key, nothing from the patch.
    assert_eq!(props["speed"]["value"], 20.0);
    assert_eq!(props["bands"]["value"], 3.0);
    assert_eq!(props["scale"]["value"], 2.0);
    // The engine got the same, and a full map: every key of the schema.
    let running = engine.props.lock().unwrap().clone();
    assert_eq!(running.len(), 6, "the effect is started with every property");
    assert_eq!(running.get("speed"), Some(&canvas_proto::props::PropValue::Number(20.0)));

    // The request's own props still come last.
    let (_, body) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/activate",
        serde_json::json!({ "preset": "Only scale", "props": { "speed": num(9.0) } }),
    )
    .await;
    assert_eq!(body["props"]["speed"]["value"], 9.0);
    assert_eq!(body["props"]["scale"]["value"], 2.0);
}

#[tokio::test]
async fn a_user_preset_is_found_by_name_when_the_effect_is_activated() {
    let (router, _app, _home) = build();
    send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Storm", "props": { "speed": num(61.0) } }),
    )
    .await;
    // Case does not matter to activation, as for the built-in presets.
    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/activate",
        serde_json::json!({ "preset": "STORM" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["props"]["speed"]["value"], 61.0);

    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/activate",
        serde_json::json!({ "preset": "Nope" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a missing preset is a 404");
}

#[tokio::test]
async fn a_preset_name_that_clashes_is_a_409_ignoring_case() {
    let (router, _app, _home) = build();
    let create = |name: &str| serde_json::json!({ "name": name, "props": { "speed": num(1.0) } });
    // A built-in preset of Aurora, in other case.
    let (status, body) = send(&router, "POST", "/api/v1/effects/aurora/presets", create("EMBER")).await;
    assert_eq!(status, StatusCode::CONFLICT, "the built-in preset Ember is taken");
    assert_eq!(body["error"], "conflict");

    let (status, _) = send(&router, "POST", "/api/v1/effects/aurora/presets", create("Storm")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(&router, "POST", "/api/v1/effects/aurora/presets", create("sTORM")).await;
    assert_eq!(status, StatusCode::CONFLICT, "the user preset Storm is taken");

    // A name only has to be free for its own effect.
    let (status, _) = send(&router, "POST", "/api/v1/effects/rain/presets", create("Storm")).await;
    assert_eq!(status, StatusCode::OK);

    // An empty name and an unknown effect.
    let (status, _) = send(&router, "POST", "/api/v1/effects/aurora/presets", create("   ")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send(&router, "POST", "/api/v1/effects/nothing/presets", create("X")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_user_preset_is_replaced_renamed_and_the_stale_edit_is_refused() {
    let (router, _app, _home) = build();
    send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Storm", "props": { "speed": num(61.0) } }),
    )
    .await;
    send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Calm", "props": { "speed": num(3.0) } }),
    )
    .await;

    // Overwrite with the right `expected`.
    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/effects/aurora/presets/Storm",
        serde_json::json!({
            "props": { "speed": num(70.0) },
            "expected": { "speed": num(61.0) },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["user_presets"][0]["props"]["speed"]["value"], 70.0);

    // The same request again is stale: the stored props are no longer what the window saw.
    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/effects/aurora/presets/Storm",
        serde_json::json!({
            "props": { "speed": num(80.0) },
            "expected": { "speed": num(61.0) },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "a stale expected is a 409");
    assert_eq!(body["error"], "conflict");
    let (_, detail) = send(&router, "GET", "/api/v1/effects/aurora", serde_json::json!({})).await;
    assert_eq!(
        detail["user_presets"][0]["props"]["speed"]["value"], 70.0,
        "the stale edit changed nothing"
    );

    // Rename keeps the place in the list; a case-only change of its own name is allowed.
    let same = serde_json::json!({ "props": { "speed": num(70.0) }, "expected": { "speed": num(70.0) } });
    let mut rename = same.clone();
    rename["rename_to"] = "Gale".into();
    let (status, body) = send(&router, "PUT", "/api/v1/effects/aurora/presets/Storm", rename).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(preset_names(&body), ["Gale", "Calm"]);

    let mut case_only = same.clone();
    case_only["rename_to"] = "GALE".into();
    let (status, body) = send(&router, "PUT", "/api/v1/effects/aurora/presets/Gale", case_only).await;
    assert_eq!(status, StatusCode::OK, "a preset may change the case of its own name");
    assert_eq!(preset_names(&body), ["GALE", "Calm"]);

    // Renaming onto another preset, or a built-in one, is a 409.
    let mut onto = same.clone();
    onto["rename_to"] = "calm".into();
    let (status, _) = send(&router, "PUT", "/api/v1/effects/aurora/presets/GALE", onto).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut onto_built_in = same.clone();
    onto_built_in["rename_to"] = "ember".into();
    let (status, _) = send(&router, "PUT", "/api/v1/effects/aurora/presets/GALE", onto_built_in).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A missing preset is a 404.
    let (status, _) = send(&router, "PUT", "/api/v1/effects/aurora/presets/Nope", same).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn deleting_a_user_preset_removes_it_and_a_missing_one_is_a_404() {
    let (router, _app, _home) = build();
    send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Storm", "props": { "speed": num(61.0) } }),
    )
    .await;
    let (status, body) =
        send(&router, "DELETE", "/api/v1/effects/aurora/presets/Storm", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(preset_names(&body).is_empty());

    let (status, _) =
        send(&router, "DELETE", "/api/v1/effects/aurora/presets/Storm", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the preset is gone");
    let (status, _) =
        send(&router, "DELETE", "/api/v1/effects/nothing/presets/Storm", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no such effect");
    // A built-in preset is not the owner's to delete.
    let (status, _) =
        send(&router, "DELETE", "/api/v1/effects/aurora/presets/Ember", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// #946 (A-087): create and activate ignore ASCII case, so rename and delete must too. A look
/// saved as Night is renamed and deleted as night, through percent-encoded awkward names.
#[tokio::test]
async fn a_preset_can_be_renamed_and_deleted_under_a_different_case() {
    let (router, _app, _home) = build();
    for (i, name) in AWKWARD_NAMES.iter().enumerate() {
        let (status, body) = send(
            &router,
            "POST",
            "/api/v1/effects/aurora/presets",
            serde_json::json!({ "name": name, "props": { "speed": num(1.0) } }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "create {name:?}: {body}");

        let renamed = format!("Renamed {i}");
        let path = format!("/api/v1/effects/aurora/presets/{}", segment(&other_case(name)));
        let (status, body) = send(
            &router,
            "PUT",
            &path,
            serde_json::json!({
                "props": { "speed": num(2.0) },
                "expected": { "speed": num(1.0) },
                "rename_to": renamed,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "rename {name:?} as {:?}: {body}", other_case(name));
        assert_eq!(preset_names(&body), [renamed.as_str()]);

        let path = format!("/api/v1/effects/aurora/presets/{}", segment(&other_case(&renamed)));
        let (status, body) = send(&router, "DELETE", &path, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "delete {renamed:?} in other case: {body}");
        assert!(preset_names(&body).is_empty(), "delete {renamed:?}: {body}");
    }
}

/// #946 (A-087): `effects edit` can save two presets whose names differ only in case. Each one
/// stays reachable under its own name: a rename or delete of one leaves the other alone.
#[tokio::test]
async fn two_saved_presets_that_differ_only_in_case_stay_apart() {
    let (router, app, _home) = build();
    let preset = |name: &str, speed: f64| canvas_proto::props::Preset {
        name: name.to_string(),
        props: serde_json::from_value(serde_json::json!({ "speed": num(speed) })).expect("props"),
        extra: Default::default(),
    };
    app.store
        .write()
        .await
        .effects
        .presets
        .insert("aurora".to_string(), vec![preset("Night", 10.0), preset("night", 20.0)]);

    let (status, body) = send(
        &router,
        "PUT",
        "/api/v1/effects/aurora/presets/night",
        serde_json::json!({
            "props": { "speed": num(30.0) },
            "expected": { "speed": num(20.0) },
            "rename_to": "night",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["user_presets"][0]["props"]["speed"]["value"], 10.0, "Night is untouched");
    assert_eq!(body["user_presets"][1]["props"]["speed"]["value"], 30.0);

    let (status, body) =
        send(&router, "DELETE", "/api/v1/effects/aurora/presets/night", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(preset_names(&body), ["Night"]);
}

#[tokio::test]
async fn user_presets_are_saved_to_disk_and_survive_a_restart() {
    let (router, app, home) = build();
    send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Storm", "props": { "speed": num(61.0) } }),
    )
    .await;
    drop(app);
    // A second store over the same folder is the daemon after a restart.
    let reopened = canvas_daemon::storage::Store::load_from(&home.path);
    let names: Vec<&str> = reopened
        .effects
        .presets
        .get("aurora")
        .expect("the presets are on disk")
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["Storm"]);
}

/// The rule in `docs/preset-equality.json`. The editor's rule is the only production one; this
/// copy pins the fixture, with JavaScript's rounding. Missing keys take the default, a number rounds to
/// its step, a hue to a whole degree modulo 360, colours compare without case, keys the schema
/// does not name are ignored. An angle compares as its degrees, and a hue saved for an angle
/// property reads as the same degrees. The editor reads the same file in `presetMatch.test.ts`.
#[test]
fn the_preset_equality_fixture_holds() {
    use canvas_proto::props::{PropKind, PropValue, PropertyDef, Props};

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/preset-equality.json");
    let text = std::fs::read_to_string(&path).expect("the fixture is in docs/");
    let fixture: serde_json::Value = serde_json::from_str(&text).expect("the fixture is JSON");
    let defs: Vec<PropertyDef> =
        serde_json::from_value(fixture["properties"].clone()).expect("the properties are proto PropertyDefs");

    fn normal(defs: &[PropertyDef], props: &Props) -> Vec<(String, String)> {
        defs.iter()
            .map(|d| {
                let value = props.get(&d.key).cloned().unwrap_or_else(|| d.kind.default_value());
                let text = match (&d.kind, value) {
                    (PropKind::Number { step, .. }, PropValue::Number(v)) => {
                        let step = if *step > 0.0 { *step } else { 1.0 };
                        // JavaScript's Math.round: a half goes toward +infinity (f64::round goes
                        // away from zero, which differs for a negative half).
                        let rounded = (v / step + 0.5).floor() * step;
                        format!("{}", (rounded * 1e4 + 0.5).floor() / 1e4)
                    }
                    (PropKind::Hue { .. }, PropValue::Hue(v)) => {
                        format!("{}", (v + 0.5).floor().rem_euclid(360.0))
                    }
                    // An angle compares as its degrees; a hue saved for an angle property
                    // (before the kind existed) reads as the same degrees.
                    (PropKind::Angle { .. }, PropValue::Angle(v) | PropValue::Hue(v)) => {
                        format!("{}", (v + 0.5).floor().rem_euclid(360.0))
                    }
                    // A saved number was clamped to 0..360 by the reader it came from.
                    (PropKind::Angle { .. }, PropValue::Number(v)) => {
                        format!("{}", (v.clamp(0.0, 360.0) + 0.5).floor().rem_euclid(360.0))
                    }
                    (_, PropValue::Color(c)) => {
                        serde_json::to_value(c).unwrap().as_str().unwrap().to_lowercase()
                    }
                    (_, other) => serde_json::to_string(&other).unwrap(),
                };
                (d.key.clone(), text)
            })
            .collect()
    }

    let cases = fixture["cases"].as_array().expect("the cases");
    assert!(cases.len() >= 20, "the fixture has its cases");
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let preset: Props = serde_json::from_value(case["preset"].clone()).expect(name);
        let live: Props = serde_json::from_value(case["live"].clone()).expect(name);
        let equal = normal(&defs, &preset) == normal(&defs, &live);
        assert_eq!(equal, case["equal"].as_bool().unwrap(), "{name}");
    }
}

// ---- user presets: the fix pass ----

/// An app whose user effect `html:fancy` has one number property `speed` (0 to `max` in the file:
/// the file's text is `max=NN`), so a test can narrow the range by writing the file again.
fn build_with_speed_effect() -> (axum::Router, Arc<App>, TempHome, std::path::PathBuf) {
    use canvas_proto::props::{PropKind, PropertyDef};
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    let fake: canvas_daemon::user_effects::Builder = Arc::new(|id: &str, source: &str| {
        let max = source
            .strip_prefix("max=")
            .and_then(|n| n.trim().parse::<f64>().ok())
            .unwrap_or(100.0);
        let mut effect = common::FakeEffect::new(id);
        effect.schema.properties = vec![PropertyDef {
            key: "speed".to_string(),
            label: "Speed".to_string(),
            kind: PropKind::Number { min: 0.0, max, step: 1.0, default: 20.0 },
        }];
        Ok(Box::new(effect) as Box<dyn canvas_proto::traits::Effect>)
    });
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::new(fake));
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    std::fs::write(folder.join("fancy.html"), "max=100").expect("the effect file is written");
    app.user_effects.rescan(&folder);
    app.effects_dir = folder.clone();
    let app = Arc::new(app);
    (api::router(app.clone()), app, home, folder)
}

#[tokio::test]
async fn a_failed_save_leaves_no_ghost_preset() {
    // The save fails because effects.json is a folder. Before the fix the preset was already in
    // memory, so the next GET listed a preset that was not on disk.
    let (router, _app, home) = build();
    std::fs::create_dir_all(home.path.join("effects.json")).expect("the blocker is made");
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Ghost", "props": { "speed": num(61.0) } }),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "the save failed");
    let (_, detail) = send(&router, "GET", "/api/v1/effects/aurora", serde_json::json!({})).await;
    assert!(
        detail["user_presets"].as_array().unwrap().is_empty(),
        "no ghost preset in memory: {detail}"
    );
}

#[tokio::test]
async fn a_failed_save_rolls_back_a_replace_and_a_delete() {
    let (router, _app, home) = build();
    send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Storm", "props": { "speed": num(61.0) } }),
    )
    .await;
    // The disk fails from here on.
    let file = home.path.join("effects.json");
    std::fs::remove_file(&file).expect("the file is removed");
    std::fs::create_dir_all(&file).expect("the blocker is made");

    let (status, _) = send(
        &router,
        "PUT",
        "/api/v1/effects/aurora/presets/Storm",
        serde_json::json!({
            "rename_to": "Gale",
            "props": { "speed": num(70.0) },
            "expected": { "speed": num(61.0) },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let (status, _) =
        send(&router, "DELETE", "/api/v1/effects/aurora/presets/Storm", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let (_, detail) = send(&router, "GET", "/api/v1/effects/aurora", serde_json::json!({})).await;
    assert_eq!(detail["user_presets"][0]["name"], "Storm", "the rename did not stick");
    assert_eq!(detail["user_presets"][0]["props"]["speed"]["value"], 61.0, "the overwrite did not stick");
}

#[tokio::test]
async fn preset_props_are_fitted_to_the_schema_and_capped() {
    let (router, _app, _home) = build();
    // An unknown key is dropped and a number is clamped to the schema's range (Aurora speed 0-100).
    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({
            "name": "Wild",
            "props": { "speed": num(9999.0), "ghost": num(1.0), "bands": { "type": "bool", "value": true } },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let props = &body["user_presets"][0]["props"];
    assert_eq!(props["speed"]["value"], 100.0, "clamped to the schema's max");
    assert!(props.get("ghost").is_none(), "an unknown key is dropped");
    assert!(props.get("bands").is_none(), "a value of the wrong type is dropped");

    // Over the caps: too many keys, too many bytes, too many presets.
    let many: serde_json::Map<String, serde_json::Value> =
        (0..65).map(|i| (format!("k{i}"), num(1.0))).collect();
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Many", "props": many }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "65 keys is over the cap");
    let long = "x".repeat(9000);
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Big", "props": { "mode": { "type": "choice", "value": long } } }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "9 KB of values is over the cap");
    for i in 0..99 {
        let (status, _) = send(
            &router,
            "POST",
            "/api/v1/effects/aurora/presets",
            serde_json::json!({ "name": format!("P{i}"), "props": {} }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "preset {i}");
    }
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "One too many", "props": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "the 101st preset is refused");
}

#[tokio::test]
async fn a_saved_hue_for_the_gradient_angle_is_listed_and_used_as_the_same_degrees() {
    // A gradient saved before the angle kind existed stores its angle as a hue. The fitter must
    // read it as the same degrees, both when the preset is listed and when it is used — not
    // silently drop it and let the 90° default show.
    let (router, _app, _home) = build();
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/gradient/presets",
        serde_json::json!({
            "name": "Twelve o'clock",
            "props": { "angle": { "type": "hue", "value": 120.0 } },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the preset is saved");

    // Listed as the angle it was stored for.
    let (_, detail) = send(&router, "GET", "/api/v1/effects/gradient", serde_json::json!({})).await;
    let props = &detail["user_presets"][0]["props"];
    assert_eq!(
        props["angle"]["type"], "angle",
        "the saved hue is listed as the angle it was stored for"
    );
    assert_eq!(props["angle"]["value"], 120.0, "the degrees survive, not the 90 default");

    // Used as the angle it was stored for.
    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/effects/gradient/activate",
        serde_json::json!({ "preset": "Twelve o'clock" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the preset is applied");
    assert_eq!(body["props"]["angle"]["type"], "angle", "the used value is an angle");
    assert_eq!(body["props"]["angle"]["value"], 120.0, "the used angle is the saved degrees");
}

#[tokio::test]
async fn a_preset_saved_before_the_effect_narrowed_applies_clamped() {
    let (router, app, _home, folder) = build_with_speed_effect();
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/html:fancy/presets",
        serde_json::json!({ "name": "Fast", "props": { "speed": num(90.0) } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // The file is imported again with a narrower range, and a stored key it no longer has.
    std::fs::write(folder.join("fancy.html"), "max=50").expect("the file is written");
    app.user_effects.rescan(&folder);
    let (status, body) = send(
        &router,
        "POST",
        "/api/v1/effects/html:fancy/activate",
        serde_json::json!({ "preset": "Fast" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["props"]["speed"]["value"], 50.0, "applied clamped to the new range");
}

#[tokio::test]
async fn a_preset_name_with_invisible_or_bidirectional_characters_is_refused() {
    let (router, _app, _home) = build();
    for bad in ["Evil\u{202E}txt", "Zero\u{200B}width", "Bom\u{FEFF}", "Tab\tname", "Line\nbreak"] {
        let (status, _) = send(
            &router,
            "POST",
            "/api/v1/effects/aurora/presets",
            serde_json::json!({ "name": bad, "props": {} }),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}");
    }
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "x".repeat(41), "props": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "41 characters is too long");
    // A plain accented name is fine.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "Soir\u{e9}e", "props": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn the_clash_rule_is_ascii_only_not_unicode() {
    let (router, _app, _home) = build();
    send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "\u{c9}t\u{e9}", "props": {} }),
    )
    .await;
    // E-acute in lower case is another name for the ASCII rule: both are kept.
    let (status, _) = send(
        &router,
        "POST",
        "/api/v1/effects/aurora/presets",
        serde_json::json!({ "name": "\u{e9}t\u{e9}", "props": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "only ASCII letters fold, as the web rule does");
}

/// Save, apply by name, rename and delete a preset of an effect, whatever kind it is.
async fn preset_round_trip(router: &axum::Router, id: &str, key: &str) {
    let base = format!("/api/v1/effects/{id}");
    let (status, _) = send(
        router,
        "POST",
        &format!("{base}/presets"),
        serde_json::json!({ "name": "Mine", "props": { key: num(33.0) } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{id}: saved");
    let (status, body) =
        send(router, "POST", &format!("{base}/activate"), serde_json::json!({ "preset": "mine" })).await;
    assert_eq!(status, StatusCode::OK, "{id}: applied by name");
    assert_eq!(body["props"][key]["value"], 33.0, "{id}: the preset's value is running");
    let (status, body) = send(
        router,
        "PUT",
        &format!("{base}/presets/Mine"),
        serde_json::json!({
            "rename_to": "Yours",
            "props": { key: num(44.0) },
            "expected": { key: num(33.0) },
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{id}: renamed");
    assert_eq!(preset_names(&body), ["Yours"]);
    let (status, body) = send(router, "DELETE", &format!("{base}/presets/Yours"), serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK, "{id}: deleted");
    assert!(preset_names(&body).is_empty());
}

#[tokio::test]
async fn presets_work_for_a_built_in_a_stock_html_and_a_user_html_effect() {
    // A Rust built-in.
    let (router, _app, _home) = build();
    preset_round_trip(&router, "aurora", "speed").await;
    // A stock HTML effect: the first number property it has.
    let (_, detail) = send(&router, "GET", "/api/v1/effects/html:ink-drop", serde_json::json!({})).await;
    let key = detail["schema"]["properties"]
        .as_array()
        .and_then(|ps| ps.iter().find(|p| p["kind"]["type"] == "number"))
        .and_then(|p| p["key"].as_str())
        .expect("the stock effect has a number property")
        .to_string();
    let min = detail["schema"]["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == key.as_str())
        .unwrap()["kind"]["min"]
        .as_f64()
        .unwrap();
    assert!(min <= 33.0, "the test value sits inside the stock range");
    preset_round_trip(&router, "html:ink-drop", &key).await;
    // A user HTML effect.
    let (router, _app, _home, _folder) = build_with_speed_effect();
    preset_round_trip(&router, "html:fancy", "speed").await;
}

#[tokio::test]
async fn deleting_a_user_effect_removes_its_presets_unless_they_are_kept() {
    // Default: the presets go with the effect, so importing the file again starts clean.
    let (router, app, home, folder) = build_with_speed_effect();
    send(
        &router,
        "POST",
        "/api/v1/effects/html:fancy/presets",
        serde_json::json!({ "name": "Fast", "props": { "speed": num(90.0) } }),
    )
    .await;
    let (status, body) =
        send(&router, "DELETE", "/api/v1/effects/html:fancy", serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["presets_removed"], 1);
    assert!(!app.store.read().await.effects.presets.contains_key("html:fancy"), "no orphan in memory");
    let on_disk = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(!on_disk.effects.presets.contains_key("html:fancy"), "no orphan on disk");
    std::fs::write(folder.join("fancy.html"), "max=100").expect("the file is imported again");
    app.user_effects.rescan(&folder);
    let (_, detail) = send(&router, "GET", "/api/v1/effects/html:fancy", serde_json::json!({})).await;
    assert!(detail["user_presets"].as_array().unwrap().is_empty(), "the presets did not come back");

    // keep_presets=true: they stay, and come back with the file.
    send(
        &router,
        "POST",
        "/api/v1/effects/html:fancy/presets",
        serde_json::json!({ "name": "Fast", "props": { "speed": num(90.0) } }),
    )
    .await;
    let (status, body) = send(
        &router,
        "DELETE",
        "/api/v1/effects/html:fancy?keep_presets=true",
        serde_json::json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["presets_removed"], 0);
    std::fs::write(folder.join("fancy.html"), "max=100").expect("the file is imported again");
    app.user_effects.rescan(&folder);
    let (_, detail) = send(&router, "GET", "/api/v1/effects/html:fancy", serde_json::json!({})).await;
    assert_eq!(preset_names(&detail), ["Fast"], "the kept preset is back");
}

/// A deleted effect takes its starting values and its favourite with it, with its presets kept or
/// not: the same file imported again starts from the file's own values. An effect with none of the
/// three leaves `effects.json` alone. The id may come in another case than the file's name.
#[tokio::test]
async fn deleting_a_user_effect_removes_its_starting_values_and_its_favourite() {
    for (typed, query) in [("fancy", ""), ("Fancy", ""), ("fancy", "?keep_presets=true")] {
        let (router, app, home, folder) = build_with_speed_effect();
        let fancy = "/api/v1/effects/html:fancy";
        let (_, fresh) = send(&router, "GET", fancy, serde_json::json!({})).await;
        // Another effect's entries, which the delete must leave alone.
        for id in ["html:fancy", "aurora"] {
            let base = format!("/api/v1/effects/{id}");
            let speed = serde_json::json!({ "speed": num(90.0) });
            let (status, _) = send(&router, "PATCH", &format!("{base}/defaults"), speed).await;
            assert_eq!(status, StatusCode::OK, "{id}: starting value");
            let on = serde_json::json!({ "favorite": true });
            let (status, _) = send(&router, "PUT", &format!("{base}/favorite"), on).await;
            assert_eq!(status, StatusCode::OK, "{id}: favourite");
        }
        let preset = serde_json::json!({ "name": "Fast", "props": { "speed": num(80.0) } });
        let (status, _) = send(&router, "POST", &format!("{fancy}/presets"), preset).await;
        assert_eq!(status, StatusCode::OK, "a preset");
        let deleted = format!("/api/v1/effects/html:{typed}{query}");
        let (status, body) = send(&router, "DELETE", &deleted, serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["id"], "html:fancy", "{query}: the file's own id");
        let on_disk = canvas_daemon::storage::Store::load_from(&home.path);
        for (place, effects) in [("memory", &app.store.read().await.effects), ("disk", &on_disk.effects)] {
            assert!(!effects.saved.contains_key("html:fancy"), "{query} {place}: no starting values left");
            assert_eq!(effects.presets.contains_key("html:fancy"), !query.is_empty(), "{query} {place}: presets");
            assert_eq!(effects.favorites, ["aurora"], "{query} {place}: only the other favourite");
            assert!(effects.saved.contains_key("aurora"), "{query} {place}: the other values stay");
        }
        std::fs::write(folder.join("fancy.html"), "max=100").expect("the file is imported again");
        app.user_effects.rescan(&folder);
        let (_, again) = send(&router, "GET", fancy, serde_json::json!({})).await;
        assert_eq!(again["props"], fresh["props"], "{query}: the old values did not come back");
        assert_eq!(again["favorite"], false, "{query}");

        if !query.is_empty() {
            continue;
        }
        // Nothing of it in effects.json: the delete does not rewrite the file.
        std::fs::remove_file(home.path.join("effects.json")).expect("effects.json was written");
        let (status, _) = send(&router, "DELETE", &format!("{fancy}{query}"), serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(!home.path.join("effects.json").exists(), "{query}: effects.json was left alone");
    }
}

// ---- Issue #146: PUT /api/v1/fans/headers/{h}/availability ----

/// The route for one header's availability.
fn availability_path(header: &str) -> String {
    routes::FAN_HEADER_AVAILABILITY.replace("{h}", header)
}

/// A status with one header on it.
fn status_with_header() -> FansStatus {
    fans(vec![(TempSource::Cpu, 40.0)], vec![("sys_fan1", 900)])
}

/// The owner's word goes to the service as one pipe request, and the answer is the new status.
#[tokio::test]
async fn issue146_put_header_availability_sends_the_word_to_the_service() {
    let status = status_with_header();
    let (router, app, _home, sent) = build_with_recording_pipe(status.clone());
    *app.fans.write().await = Some(status);
    let response = router
        .oneshot(request_with_body("PUT", &availability_path("sys_fan1"), r#"{"available":false}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert!(
        body.get("headers").and_then(|v| v.as_array()).is_some(),
        "the answer carries the new status: {body}"
    );

    let sent = sent.lock().unwrap();
    let request = sent
        .iter()
        .find(|r| matches!(r, canvas_proto::pipe::PipeRequest::SetHeaderAvailability { .. }))
        .expect("the word went to the service");
    match request {
        canvas_proto::pipe::PipeRequest::SetHeaderAvailability { header, available } => {
            assert_eq!(header, "sys_fan1");
            assert_eq!(*available, Some(false), "the word is 'not on my board'");
        }
        other => panic!("expected SetHeaderAvailability, got {other:?}"),
    }
}

/// Clearing the word sends null: the board table decides again.
#[tokio::test]
async fn issue146_clearing_the_word_sends_null() {
    let status = status_with_header();
    let (router, app, _home, sent) = build_with_recording_pipe(status.clone());
    *app.fans.write().await = Some(status);
    let response = router
        .oneshot(request_with_body("PUT", &availability_path("sys_fan1"), r#"{"available":null}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let sent = sent.lock().unwrap();
    let request = sent
        .iter()
        .find(|r| matches!(r, canvas_proto::pipe::PipeRequest::SetHeaderAvailability { .. }))
        .expect("the word went to the service");
    match request {
        canvas_proto::pipe::PipeRequest::SetHeaderAvailability { available, .. } => {
            assert_eq!(*available, None, "the word is off");
        }
        other => panic!("expected SetHeaderAvailability, got {other:?}"),
    }
}

/// The service refuses an unknown header, and that refusal is a 422.
#[tokio::test]
async fn issue146_a_validation_refusal_from_the_service_is_a_422() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Error("validation"));
    let response = router
        .oneshot(request_with_body("PUT", &availability_path("sys_fan9"), r#"{"available":false}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    assert_eq!(body.get("error").and_then(|v| v.as_str()), Some("validation"));
}

/// The route is behind the same guard as the other fan routes.
#[tokio::test]
async fn issue146_the_route_needs_the_token() {
    let (router, _app, _home) = build();
    let response = router
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(availability_path("sys_fan1"))
                .header("host", "127.0.0.1:9430")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"available":false}"#.to_string()))
                .expect("the request builds"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// When the service took the word but FanStatus fails, the daemon does not claim
/// failure: it answers 200 with the cached status patched for that header.
#[tokio::test]
async fn issue146_when_fan_status_fails_after_the_word_the_cached_status_is_patched() {
    let status = status_with_header();
    let (router, app, _home) = build_with_pipe(FakeReply::OkButFanStatusDown);
    *app.fans.write().await = Some(status.clone());
    let response = router
        .oneshot(request_with_body("PUT", &availability_path("sys_fan1"), r#"{"available":false}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the word was taken: the answer is not 503");
    let body = json(response).await;
    let headers = body.get("headers").and_then(|v| v.as_array()).expect("the answer carries headers");
    let header = headers.iter().find(|h| h.get("id").and_then(|v| v.as_str()) == Some("sys_fan1")).expect("sys_fan1");
    assert_eq!(header.get("available"), Some(&serde_json::json!(false)), "available follows the word: {header}");
    assert_eq!(header.get("override_available"), Some(&serde_json::json!(false)), "the word is carried: {header}");
    let cached = app.fans.read().await.clone().expect("a cached status remains");
    let cached_header = cached.headers.iter().find(|h| h.id == "sys_fan1").expect("sys_fan1 in cache");
    assert!(!cached_header.available, "the cache is patched too");
    assert_eq!(cached_header.override_available, Some(false));
}

/// When the service took the word, FanStatus fails and there is no cached status,
/// the daemon answers 200 {"ok":true} rather than claiming the change failed.
#[tokio::test]
async fn issue146_when_fan_status_fails_and_nothing_is_cached_the_answer_is_ok_true() {
    let (router, _app, _home) = build_with_pipe(FakeReply::OkButFanStatusDown);
    let response = router
        .oneshot(request_with_body("PUT", &availability_path("sys_fan1"), r#"{"available":false}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body.get("ok"), Some(&serde_json::json!(true)), "the answer is ok:true: {body}");
}

/// The daemon validates the header id before sending: an unknown id (against the
/// cached status) and an over-long id are 422 and never reach the service.
#[tokio::test]
async fn issue146_an_unknown_or_over_long_header_is_a_422_before_the_service() {
    let status = status_with_header();
    let (router, app, _home, sent) = build_with_recording_pipe(status.clone());
    *app.fans.write().await = Some(status);
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &availability_path("sys_fan9"), r#"{"available":false}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "an unknown header is 422");
    let long = "x".repeat(100);
    let response = router
        .oneshot(request_with_body("PUT", &availability_path(&long), r#"{"available":false}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "an over-long header is 422");
    let sent = sent.lock().unwrap();
    assert!(
        !sent.iter().any(|r| matches!(r, canvas_proto::pipe::PipeRequest::SetHeaderAvailability { .. })),
        "a refused header never reaches the service"
    );
}

/// A body without `available` and a body with an unknown field are both refused.
#[tokio::test]
async fn issue146_a_body_without_available_or_with_an_unknown_field_is_a_422() {
    let (router, _app, _home) = build_with_pipe(FakeReply::Ok);
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &availability_path("sys_fan1"), r#"{}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "a missing available is 422");
    let response = router
        .oneshot(request_with_body("PUT", &availability_path("sys_fan1"), r#"{"available":true,"x":1}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "an unknown field is 422");
}

/// The audio test lease, through the routes: take, read (200), expire, read
/// again (410) (S9). No socket, no device.
#[tokio::test]
async fn an_audio_test_lease_answers_200_then_410_after_it_ends() {
    let (router, app, _home) = build();
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", routes::AUDIO_TEST, r#"{"listen":false}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let lease = json(response).await;
    let lease_id = lease.get("lease_id").and_then(|v| v.as_str()).expect("a lease id").to_string();

    let response = router
        .clone()
        .oneshot(request("GET", &format!("{}?lease={lease_id}", routes::AUDIO_TEST)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "a live lease reads");
    let body = json(response).await;
    assert!(body.get("status").is_some());

    // An unknown lease is already 410.
    let response = router
        .clone()
        .oneshot(request("GET", &format!("{}?lease=nope", routes::AUDIO_TEST)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::GONE);

    // The lease ends: sweep it, and the read answers 410 again.
    let later = std::time::Instant::now() + canvas_proto::consts::AUDIO_TEST_LEASE + std::time::Duration::from_secs(1);
    assert!(app.inputs.expire_leases_at(later));
    app.inputs.sweep_leases().await;
    let response = router
        .oneshot(request("GET", &format!("{}?lease={lease_id}", routes::AUDIO_TEST)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::GONE, "an expired lease answers 410");
}

/// S2 through the routes: releasing a lease ends it at once (the next read is
/// 410 without waiting for expiry).
#[tokio::test]
async fn releasing_an_audio_test_lease_ends_it_at_once() {
    let (router, _app, _home) = build();
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", routes::AUDIO_TEST, r#"{"listen":false}"#))
        .await
        .expect("the router answers");
    let lease_id = json(response).await.get("lease_id").and_then(|v| v.as_str()).expect("a lease id").to_string();
    let response = router
        .clone()
        .oneshot(request("DELETE", &format!("{}?lease={lease_id}", routes::AUDIO_TEST)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let response = router
        .oneshot(request("GET", &format!("{}?lease={lease_id}", routes::AUDIO_TEST)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::GONE);
}

/// `PUT /settings` never moves the audio-source pick (S9).
#[tokio::test]
async fn put_settings_leaves_the_audio_source_pick_alone() {
    let (router, app, _home) = build();
    let before = app.inputs.requested();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            routes::SETTINGS,
            r#"{"fps":30,"black_on_lock":false,"on_quit":"black","boot_color":null,"brightness":80,"power":"running"}"#,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(app.inputs.requested(), before, "the pick is unchanged");
    assert_eq!(app.store.read().await.config.audio_source, before);
}

/// B1: the persisted pick is applied when the app is built.
#[tokio::test]
async fn the_persisted_audio_source_pick_is_applied_at_startup() {
    let home = TempHome::new();
    let mut store = canvas_daemon::storage::Store::at(&home.path);
    store.config.audio_source = canvas_proto::audio::AudioSource::Endpoint {
        id: "mic-id".to_string(),
        flow: canvas_proto::audio::AudioFlow::Capture,
        name_hint: "Microphone".to_string(),
    };
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    assert_eq!(app.inputs.requested(), canvas_proto::audio::AudioSource::Endpoint {
        id: "mic-id".to_string(),
        flow: canvas_proto::audio::AudioFlow::Capture,
        name_hint: "Microphone".to_string(),
    });
}

// ---------------------------------------------------------------- #50 warmth and white balance

#[tokio::test]
async fn the_warmth_is_validated_applied_and_saved() {
    let (router, app, fake, home) = build_with_engine();
    for bad in [r#"{"warmth":1000}"#, r#"{"warmth":7000}"#] {
        let response = router
            .clone()
            .oneshot(request_with_body("PATCH", routes::OUTPUT, bad))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    }
    assert_eq!(app.store.read().await.config.settings.warmth, canvas_proto::consts::WARMTH_OFF);

    let response = router
        .clone()
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"warmth":2700}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await.get("warmth").and_then(|v| v.as_u64()), Some(2700));
    assert_eq!(fake.warmth.load(std::sync::atomic::Ordering::SeqCst), 2700);
    let saved = std::fs::read_to_string(home.path.join("config.toml")).expect("the config is saved");
    assert!(saved.contains("warmth = 2700"), "{saved}");

    // A PATCH that only pauses leaves the warmth alone.
    let response = router
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"power":"paused"}"#))
        .await
        .expect("the router answers");
    assert_eq!(json(response).await.get("warmth").and_then(|v| v.as_u64()), Some(2700));
}

#[tokio::test]
async fn a_settings_put_out_of_range_warmth_is_refused() {
    let (router, app, _home) = build();
    let mut settings = app.store.read().await.config.settings.clone();
    settings.warmth = 100;
    let body = serde_json::to_string(&settings).unwrap();
    let response = router
        .oneshot(request_with_body("PUT", routes::SETTINGS, &body))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_white_balance_is_validated_applied_saved_and_cleared() {
    let (router, app, fake, home) = build_with_engine();
    let path = routes::DEVICE_WHITE_BALANCE.replace("{id}", "openrgb:KB-1");
    for bad in [
        r#"{"red":1.5,"green":1,"blue":1}"#,
        r#"{"red":-0.1,"green":1,"blue":1}"#,
        r#"{"red":1,"green":1}"#,
    ] {
        let response = router
            .clone()
            .oneshot(request_with_body("PUT", &path, bad))
            .await
            .expect("the router answers");
        assert!(response.status().is_client_error(), "{bad} answered {}", response.status());
    }
    assert!(app.store.read().await.config.white_balance.is_empty());

    // The device need not be connected: the gains are kept by fingerprint.
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &path, r#"{"red":1,"green":0.8,"blue":0.6}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["devices"]["openrgb:KB-1"]["green"].as_f64().map(|v| (v * 100.0).round()), Some(80.0), "{body}");
    let want = canvas_proto::color::WhiteBalance { red: 1.0, green: 0.8, blue: 0.6, extra: Default::default() };
    let id = canvas_proto::device::DeviceId("openrgb:KB-1".into());
    assert_eq!(fake.white_balance.lock().unwrap().get(&id), Some(&want));
    let saved = std::fs::read_to_string(home.path.join("config.toml")).expect("the config is saved");
    assert!(saved.contains("openrgb:KB-1"), "{saved}");

    let response = router
        .clone()
        .oneshot(request("GET", routes::WHITE_BALANCE))
        .await
        .expect("the router answers");
    assert_eq!(json(response).await["devices"]["openrgb:KB-1"]["blue"].as_f64().map(|v| (v * 100.0).round()), Some(60.0));

    // DELETE is neutral again, and a neutral balance is stored as no entry.
    let response = router
        .clone()
        .oneshot(request("DELETE", &path))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.store.read().await.config.white_balance.is_empty());
    assert!(fake.white_balance.lock().unwrap().is_empty());

    // A whole-object settings write never touches the white balance.
    router
        .clone()
        .oneshot(request_with_body("PUT", &path, r#"{"red":0.9,"green":1,"blue":1}"#))
        .await
        .expect("the router answers");
    let settings = serde_json::to_string(&app.store.read().await.config.settings).unwrap();
    assert!(!settings.contains("white_balance"), "{settings}");
    let response = router
        .oneshot(request_with_body("PUT", routes::SETTINGS, &settings))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(app.store.read().await.config.white_balance.len(), 1);
}

#[tokio::test]
async fn a_settings_put_without_warmth_keeps_the_stored_warmth() {
    let (router, app, fake, home) = build_with_engine();
    router
        .clone()
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"warmth":2700}"#))
        .await
        .expect("the router answers");
    // A client older than #50: its settings snapshot has no warmth.
    let mut old = serde_json::to_value(&app.store.read().await.config.settings).unwrap();
    old.as_object_mut().unwrap().remove("warmth");
    old["fps"] = serde_json::json!(45);
    let response = router
        .oneshot(request_with_body("PUT", routes::SETTINGS, &old.to_string()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await.get("warmth").and_then(|v| v.as_u64()), Some(2700));
    assert_eq!(app.store.read().await.config.settings.warmth, 2700);
    assert_eq!(fake.warmth.load(std::sync::atomic::Ordering::SeqCst), 2700);
    let saved = std::fs::read_to_string(home.path.join("config.toml")).unwrap();
    assert!(saved.contains("warmth = 2700") && saved.contains("fps = 45"), "{saved}");
}

#[tokio::test]
async fn the_warmth_range_ends_are_accepted_and_a_refused_patch_changes_nothing() {
    let (router, app, fake, _home) = build_with_engine();
    for ok in [1800, 6500] {
        let response = router
            .clone()
            .oneshot(request_with_body("PATCH", routes::OUTPUT, &format!(r#"{{"warmth":{ok}}}"#)))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::OK, "{ok}");
    }
    // Brightness is valid, warmth is not: neither is applied.
    let response = router
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"brightness":40,"warmth":7000}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(fake.brightness.load(std::sync::atomic::Ordering::SeqCst), 100);
    assert_eq!(app.store.read().await.config.settings.brightness, 100);
}

#[tokio::test]
async fn white_balance_refuses_infinity_and_long_ids_and_a_neutral_put_clears() {
    let (router, app, _fake, _home) = build_with_engine();
    let path = routes::DEVICE_WHITE_BALANCE.replace("{id}", "openrgb:KB-1");
    // 1e999 is out of range for serde_json, which refuses it before the handler runs.
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &path, r#"{"red":1e999,"green":1,"blue":1}"#))
        .await
        .expect("the router answers");
    assert!(response.status().is_client_error(), "1e999 answered {}", response.status());
    assert!(app.store.read().await.config.white_balance.is_empty());
    let long = routes::DEVICE_WHITE_BALANCE.replace("{id}", &"a".repeat(257));
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &long, r#"{"red":0.5,"green":1,"blue":1}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    router
        .clone()
        .oneshot(request_with_body("PUT", &path, r#"{"red":0.5,"green":1,"blue":1}"#))
        .await
        .expect("the router answers");
    assert_eq!(app.store.read().await.config.white_balance.len(), 1);
    let response = router
        .oneshot(request_with_body("PUT", &path, r#"{"red":1,"green":1,"blue":1}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(app.store.read().await.config.white_balance.is_empty(), "neutral is stored as no entry");
}

#[tokio::test]
async fn white_balance_stops_at_the_device_cap() {
    let (router, app, _fake, _home) = build_with_engine();
    for i in 0..canvas_daemon::api::devices::WHITE_BALANCE_MAX_DEVICES {
        app.store.write().await.config.white_balance.insert(
            canvas_proto::device::DeviceId(format!("fake:{i}")),
            canvas_proto::color::WhiteBalance { red: 0.5, green: 1.0, blue: 1.0, extra: Default::default() },
        );
    }
    let path = routes::DEVICE_WHITE_BALANCE.replace("{id}", "fake:one-more");
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &path, r#"{"red":0.5,"green":1,"blue":1}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // A device already in the map can still be changed at the cap.
    let path = routes::DEVICE_WHITE_BALANCE.replace("{id}", "fake:0");
    let response = router
        .oneshot(request_with_body("PUT", &path, r#"{"red":0.25,"green":1,"blue":1}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
}

// ---- Issue #295: a hot-limit PUT must not reset the header modes ----

/// What the fake service answers to `GetFanConfig`. The daemon asks the service for the config a
/// whole-config push starts from (issue #295 review): it never reads the service's file itself.
#[derive(Clone, Copy, PartialEq)]
enum ConfigAnswer {
    /// The config the fake holds.
    Config,
    /// The service refuses the read.
    Refuse,
    /// The service never answers.
    Hang,
}

/// A fake fan service that keeps a config the way the real one does: `SetHeaderMode` writes the
/// mode into the ACTIVE profile, `SetProfile` switches the active profile, `PutFanConfig` replaces
/// the whole config, and `GetFanConfig` answers from it. It records every request.
struct ModelService {
    config: std::sync::Mutex<canvas_proto::config::FansFile>,
    sent: Arc<std::sync::Mutex<Vec<canvas_proto::pipe::PipeRequest>>>,
    /// Behind a mutex so a test can take the service down and bring it back (issue #847).
    answer: std::sync::Mutex<ConfigAnswer>,
    /// The push's landing: `entered` fires when a whole config arrives and `release` holds it until
    /// the test lets it go, so a push can be held in flight while another route tries its own write
    /// (the window a header-mode or profile PATCH must not slip into).
    entered: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    /// The service refuses every whole-config push with this sentence (another board's headers).
    refuse_push: std::sync::Mutex<Option<String>>,
    /// The service takes every whole-config push and its answer is lost.
    lose_push_answer: std::sync::Mutex<bool>,
    /// Headers the fake chip does not report now: `PutProfile` keeps their stored entries (#910).
    absent: std::sync::Mutex<Vec<String>>,
    /// The same held answer as `entered`/`release`, for the next `PutProfile`: the change lands,
    /// then the answer waits until the test lets it go, so the daemon's pipe limit fires first
    /// (A-178). A dropped future (the daemon gave up) simply never takes the release.
    put_entered: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    put_release: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    /// The held answer for the next `DeleteProfile`, as `put_entered`/`put_release` (A-178).
    delete_entered: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    delete_release: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    /// Whether a `DeleteProfile` lands before its answer is held. Off: the answer is held but the
    /// profile stays, as a service that never got to the delete (A-178's refused case).
    delete_applies: std::sync::Mutex<bool>,
}

impl ModelService {
    fn new(config: canvas_proto::config::FansFile, answer: ConfigAnswer) -> Self {
        Self {
            config: std::sync::Mutex::new(config),
            sent: Arc::new(std::sync::Mutex::new(Vec::new())),
            answer: std::sync::Mutex::new(answer),
            entered: std::sync::Mutex::new(None),
            release: std::sync::Mutex::new(None),
            refuse_push: std::sync::Mutex::new(None),
            lose_push_answer: std::sync::Mutex::new(false),
            absent: std::sync::Mutex::new(Vec::new()),
            put_entered: std::sync::Mutex::new(None),
            put_release: std::sync::Mutex::new(None),
            delete_entered: std::sync::Mutex::new(None),
            delete_release: std::sync::Mutex::new(None),
            delete_applies: std::sync::Mutex::new(true),
        }
    }

    /// Takes the fake service down or brings it back, as a service restart would.
    fn set_answer(&self, answer: ConfigAnswer) {
        *self.answer.lock().unwrap() = answer;
    }

    /// Holds the next whole-config push: the returned receiver fires when it arrives, and the
    /// returned sender lets it land.
    fn gate(&self) -> (tokio::sync::oneshot::Receiver<()>, tokio::sync::oneshot::Sender<()>) {
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        *self.entered.lock().unwrap() = Some(entered_tx);
        *self.release.lock().unwrap() = Some(release_rx);
        (entered_rx, release_tx)
    }

    /// Holds the next `PutProfile` answer after the profile lands (A-178).
    fn gate_put(&self) -> (tokio::sync::oneshot::Receiver<()>, tokio::sync::oneshot::Sender<()>) {
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        *self.put_entered.lock().unwrap() = Some(entered_tx);
        *self.put_release.lock().unwrap() = Some(release_rx);
        (entered_rx, release_tx)
    }

    /// Holds the next `DeleteProfile` answer after the delete lands (or not, when
    /// `delete_applies` is off) (A-178).
    fn gate_delete(&self) -> (tokio::sync::oneshot::Receiver<()>, tokio::sync::oneshot::Sender<()>) {
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        *self.delete_entered.lock().unwrap() = Some(entered_tx);
        *self.delete_release.lock().unwrap() = Some(release_rx);
        (entered_rx, release_tx)
    }
}

#[async_trait::async_trait]
impl canvas_daemon::pipe_client::PipeLink for ModelService {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, canvas_daemon::pipe_client::PipeError> {
        use canvas_proto::pipe::{PipeRequest, PipeResponse};
        self.sent.lock().unwrap().push(request.clone());
        match request {
            PipeRequest::GetFanConfig => {
                // Copied out first: the `Hang` arm awaits, and a held guard is not `Send`.
                let answer = *self.answer.lock().unwrap();
                match answer {
                    ConfigAnswer::Refuse => {
                        return Ok(PipeResponse::Error {
                            code: canvas_proto::api::error_codes::SERVICE_UNAVAILABLE.into(),
                            message: "the service refused the test read".into(),
                        })
                    }
                    ConfigAnswer::Hang => std::future::pending::<()>().await,
                    ConfigAnswer::Config => {}
                }
                Ok(PipeResponse::FanConfig { config: self.config.lock().unwrap().clone() })
            }
            PipeRequest::SetHeaderMode { header, mode } => {
                let mut config = self.config.lock().unwrap();
                let active = config.active_profile.clone();
                if let Some(profile) = config.profiles.iter_mut().find(|p| p.name == active) {
                    profile.headers.insert(header.clone(), mode.clone());
                }
                Ok(PipeResponse::Ok)
            }
            PipeRequest::SetProfile { name } => {
                self.config.lock().unwrap().active_profile = name.clone();
                Ok(PipeResponse::Ok)
            }
            PipeRequest::PutProfile { profile } => {
                {
                    let mut config = self.config.lock().unwrap();
                    let absent = self.absent.lock().unwrap();
                    match config.profiles.iter_mut().find(|p| p.name == profile.name) {
                        Some(existing) => {
                            let mut merged = profile.clone();
                            for (id, mode) in &existing.headers {
                                if absent.contains(id) {
                                    merged.headers.insert(id.clone(), mode.clone());
                                }
                            }
                            *existing = merged;
                        }
                        None => config.profiles.push(profile.clone()),
                    }
                }
                // The profile has landed; a held answer now simulates a service that saved the
                // profile but whose answer arrives after the daemon's pipe limit (A-178).
                if let Some(tx) = self.put_entered.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let waiting = self.put_release.lock().unwrap().take();
                if let Some(rx) = waiting {
                    let _ = rx.await;
                }
                Ok(PipeResponse::Ok)
            }
            PipeRequest::DeleteProfile { name } => {
                if *self.delete_applies.lock().unwrap() {
                    self.config.lock().unwrap().profiles.retain(|p| &p.name != name);
                }
                if let Some(tx) = self.delete_entered.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let waiting = self.delete_release.lock().unwrap().take();
                if let Some(rx) = waiting {
                    let _ = rx.await;
                }
                Ok(PipeResponse::Ok)
            }
            PipeRequest::PutFanConfig { config: next } => {
                // The push has landed: let the test hold it here, as a slow service would.
                if let Some(tx) = self.entered.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let waiting = self.release.lock().unwrap().take();
                if let Some(rx) = waiting {
                    let _ = rx.await;
                }
                if let Some(message) = self.refuse_push.lock().unwrap().clone() {
                    let code = canvas_proto::api::error_codes::VALIDATION.into();
                    return Ok(PipeResponse::Error { code, message });
                }
                *self.config.lock().unwrap() = next.clone();
                if *self.lose_push_answer.lock().unwrap() {
                    let code = canvas_proto::api::error_codes::SERVICE_UNAVAILABLE.into();
                    return Ok(PipeResponse::Error { code, message: "no answer".into() });
                }
                Ok(PipeResponse::Ok)
            }
            _ => Ok(PipeResponse::Ok),
        }
    }
}

fn curve_mode() -> canvas_proto::fans::FanMode {
    canvas_proto::fans::FanMode::Curve {
        source: canvas_proto::fans::TempSource::Cpu,
        points: vec![
            canvas_proto::fans::CurvePoint { temp_c: 30.0, percent: 30 },
            canvas_proto::fans::CurvePoint { temp_c: 70.0, percent: 70 },
        ],
    }
}

/// The app with a [`ModelService`] behind it. The service starts with `cpu_fan` on a curve in the
/// Default profile, as it does after a restart of the daemon alone. Nothing is written to disk: the
/// service's config is reachable only through `GetFanConfig`, as the real one is.
fn build_with_model_service(answer: ConfigAnswer) -> (axum::Router, Arc<App>, TempHome, Arc<ModelService>) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    build_with_model_service_in(home, store, answer, std::time::Duration::from_secs(5))
}

/// [`build_with_model_service`] with a short pipe limit, so a held answer times out in the test
/// instead of after 5 s (A-178). The limit only decides when the daemon gives up waiting; the
/// held answer never comes, so the verdict does not ride on wall-clock speed.
fn build_with_model_service_timed(answer: ConfigAnswer, pipe_limit: std::time::Duration) -> (axum::Router, Arc<App>, TempHome, Arc<ModelService>) {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    build_with_model_service_in(home, store, answer, pipe_limit)
}

/// [`build_with_model_service`] on a home and store the test set up first, so a test can load the
/// store from files it made before the daemon starts.
fn build_with_model_service_in(
    home: TempHome,
    store: canvas_daemon::storage::Store,
    answer: ConfigAnswer,
    pipe_limit: std::time::Duration,
) -> (axum::Router, Arc<App>, TempHome, Arc<ModelService>) {
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(store, engine, Box::new(FakeAdapter::default()), TOKEN.to_string(), "0.1.0-test".to_string(), tx);
    app.fans_pipe_limit = pipe_limit;
    let mut config = canvas_proto::config::FansFile::default();
    config.profiles[0].headers.insert("cpu_fan".into(), curve_mode());
    let service = Arc::new(ModelService::new(config, answer));
    app.pipe = service.clone();
    let app = Arc::new(app);
    let status = fans_with_hot();
    app.fans.try_write().expect("nothing holds the status").replace(status);
    (api::router(app.clone()), app, home, service)
}

/// #626: a `fans.last.toml` that could not be read at start is left alone. The profile still
/// reaches the service, because that file is only the daemon's copy. The block is set at load, so
/// it stands even once the file can be read again, until the daemon restarts.
#[cfg(windows)]
#[tokio::test]
async fn an_unreadable_fans_last_file_is_not_written_over() {
    use std::os::windows::fs::OpenOptionsExt;
    let home = TempHome::new();
    let path = home.path.join(canvas_daemon::storage::FANS_LAST_FILE);
    let before = b"the daemon's copy of the fans".to_vec();
    std::fs::write(&path, &before).expect("the file is written");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("the file is held");
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(
        store.blocked.contains(canvas_daemon::storage::FANS_LAST_FILE),
        "the file that could not be read is held as blocked"
    );
    // The file can be read again, but the block stands until the daemon restarts.
    drop(held);

    let (router, _app, home, service) = build_with_model_service_in(home, store, ConfigAnswer::Config, std::time::Duration::from_secs(5));
    let response = router
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", QUIET_BODY))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the fan change still succeeds");
    assert!(
        service.config.lock().unwrap().profiles.iter().any(|p| p.name == "quiet"),
        "the profile reached the service"
    );
    assert_eq!(
        std::fs::read(home.path.join(canvas_daemon::storage::FANS_LAST_FILE)).expect("the file is read"),
        before,
        "fans.last.toml is byte for byte what it was"
    );
}

const HOT_BODY: &str = r#"{"cpu_c":70.0,"gpu_c":null,"board_c":null}"#;
const FIXED_55_BODY: &str = r#"{"mode":"fixed","percent":55}"#;
const QUIET_BODY: &str = r#"{"name":"quiet","headers":{"cpu_fan":{"mode":"fixed","percent":40}}}"#;

fn cpu_fan_mode(service: &ModelService) -> Option<canvas_proto::fans::FanMode> {
    service.config.lock().unwrap().profiles[0].headers.get("cpu_fan").cloned()
}

/// The requests of one kind the service got after `from`.
fn count_since(
    service: &ModelService,
    from: usize,
    want: impl Fn(&canvas_proto::pipe::PipeRequest) -> bool,
) -> usize {
    service.sent.lock().unwrap()[from..].iter().filter(|r| want(r)).count()
}

fn pushes_since(service: &ModelService, from: usize) -> usize {
    count_since(service, from, |r| matches!(r, canvas_proto::pipe::PipeRequest::PutFanConfig { .. }))
}

// ---- Issue #847: the boot colour setting reaches the fan service ----

fn boot_colour(r: u8, g: u8, b: u8) -> canvas_proto::Rgb8 {
    canvas_proto::Rgb8::new(r, g, b)
}

/// Saves the settings with `boot_color` set to `color`, as the editor's Settings page does.
async fn put_boot_color(
    router: &axum::Router,
    app: &Arc<App>,
    color: Option<canvas_proto::Rgb8>,
) -> axum::response::Response {
    let mut settings = app.store.read().await.config.settings.clone();
    settings.boot_color = color;
    let body = serde_json::to_string(&settings).unwrap();
    router
        .clone()
        .oneshot(request_with_body("PUT", routes::SETTINGS, &body))
        .await
        .expect("the router answers")
}

#[tokio::test]
async fn issue847_a_boot_color_setting_reaches_the_fan_service() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let before = service.config.lock().unwrap().clone();
    let response = put_boot_color(&router, &app, Some(boot_colour(0x1b, 0x2c, 0x3d))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0x1b, 0x2c, 0x3d))).await,
        "the boot colour never reached the fan service; it was sent: {:?}",
        service.sent.lock().unwrap()
    );
    let mut want = before;
    want.boot_color = Some(boot_colour(0x1b, 0x2c, 0x3d));
    assert_eq!(
        *service.config.lock().unwrap(),
        want,
        "the sync changed something besides the boot colour"
    );
}

#[tokio::test]
async fn issue847_a_changed_and_cleared_boot_color_reach_the_fan_service() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);

    let response = put_boot_color(&router, &app, Some(boot_colour(0x10, 0x20, 0x30))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0x10, 0x20, 0x30))).await,
        "the first boot colour never reached the fan service"
    );

    let response = put_boot_color(&router, &app, Some(boot_colour(0xaa, 0xbb, 0xcc))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0xaa, 0xbb, 0xcc))).await,
        "the changed boot colour never reached the fan service"
    );

    // Clearing goes through the whole config too: `SetBootColor` cannot say "none".
    let response = put_boot_color(&router, &app, None).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color.is_none()).await,
        "the cleared boot colour never reached the fan service"
    );
    assert_eq!(
        count_since(&service, 0, |r| matches!(r, canvas_proto::pipe::PipeRequest::SetBootColor { .. })),
        0,
        "the sync used SetBootColor, which cannot clear"
    );
    assert_eq!(cpu_fan_mode(&service), Some(curve_mode()), "the syncs reset cpu_fan");
}

#[tokio::test]
async fn issue847_an_unchanged_boot_color_setting_sends_nothing_to_the_fan_service() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let response = put_boot_color(&router, &app, Some(boot_colour(0x1b, 0x2c, 0x3d))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0x1b, 0x2c, 0x3d))).await,
        "the boot colour never reached the fan service"
    );

    let from = service.sent.lock().unwrap().len();
    let response = put_boot_color(&router, &app, Some(boot_colour(0x1b, 0x2c, 0x3d))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        pushes_since(&service, from),
        0,
        "an unchanged boot colour sent a whole config: {:?}",
        service.sent.lock().unwrap()[from..].to_vec()
    );
}

#[tokio::test]
async fn issue847_a_connection_with_the_same_boot_color_sends_nothing_to_the_fan_service() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let response = put_boot_color(&router, &app, Some(boot_colour(0x1b, 0x2c, 0x3d))).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0x1b, 0x2c, 0x3d))).await,
        "the boot colour never reached the fan service"
    );

    // A reconnect with the colours already equal asks for the config and sends nothing back.
    let from = service.sent.lock().unwrap().len();
    canvas_daemon::pipe_client::apply_hello(
        &app,
        canvas_proto::api::SafeStartMode::Normal,
        canvas_proto::api::LastExit::Unknown,
        None,
    )
    .await;
    assert!(
        wait_until(|| count_since(&service, from, |r| matches!(r, canvas_proto::pipe::PipeRequest::GetFanConfig)) >= 1).await,
        "the connection sync never asked for the service config"
    );
    assert_eq!(pushes_since(&service, from), 0, "an equal boot colour sent a whole config");
}

#[tokio::test]
async fn issue847_a_boot_color_saved_while_the_fan_service_is_down_reaches_it_on_the_next_connection() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Refuse);
    let response = put_boot_color(&router, &app, Some(boot_colour(0x1b, 0x2c, 0x3d))).await;
    assert_eq!(response.status(), StatusCode::OK, "the save answers even with the service down");
    assert_eq!(
        app.store.read().await.config.settings.boot_color,
        Some(boot_colour(0x1b, 0x2c, 0x3d)),
        "the setting itself is saved"
    );
    // The save's sync ran and was refused; nothing reached the service.
    assert!(
        wait_until(|| count_since(&service, 0, |r| matches!(r, canvas_proto::pipe::PipeRequest::GetFanConfig)) >= 1).await,
        "the save never tried to sync"
    );
    assert_eq!(service.config.lock().unwrap().boot_color, None);

    // The service is back and the daemon reconnects (an answered Hello): the colour goes now.
    service.set_answer(ConfigAnswer::Config);
    canvas_daemon::pipe_client::apply_hello(
        &app,
        canvas_proto::api::SafeStartMode::Normal,
        canvas_proto::api::LastExit::Unknown,
        None,
    )
    .await;
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0x1b, 0x2c, 0x3d))).await,
        "the boot colour never reached the fan service on the next connection"
    );
}

#[tokio::test]
async fn issue847_a_boot_color_saved_before_start_reaches_the_fan_service_on_the_first_connection() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    // The colour is already in the daemon's saved settings, as a restart finds it, and the
    // service has none. Nothing has been sent yet.
    app.store.write().await.config.settings.boot_color = Some(boot_colour(0x1b, 0x2c, 0x3d));
    assert_eq!(pushes_since(&service, 0), 0);
    let _ = router;

    canvas_daemon::pipe_client::apply_hello(
        &app,
        canvas_proto::api::SafeStartMode::Normal,
        canvas_proto::api::LastExit::Unknown,
        None,
    )
    .await;
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0x1b, 0x2c, 0x3d))).await,
        "the saved boot colour never reached the fan service on the first connection"
    );
}

#[tokio::test]
async fn issue847_an_imported_boot_color_setting_reaches_the_fan_service() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let mut bundle: serde_json::Value = serde_json::from_str(&exported_bundle(&router).await).unwrap();
    // The imported setting wins over the bundle's fans copy: they disagree on purpose.
    bundle["settings"]["boot_color"] = serde_json::json!("#aabbcc");
    bundle["fans"]["boot_color"] = serde_json::json!("#112233");
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle.to_string()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        app.store.read().await.config.settings.boot_color,
        Some(boot_colour(0xaa, 0xbb, 0xcc)),
        "the import saved the bundle's setting"
    );
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0xaa, 0xbb, 0xcc))).await,
        "the imported boot colour never reached the fan service: {:?}",
        service.config.lock().unwrap()
    );
}

// ---- Issue #862: a config import restores the fan profiles ----

/// Imports `bundle` and returns the answer, which must be a 200.
async fn import_answer(router: &axum::Router, bundle: &serde_json::Value) -> serde_json::Value {
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle.to_string()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    json(response).await
}

/// A bundle whose fans differ from the service's in every part an import restores: `quiet` is new
/// and active, `Default` runs cpu_fan at 60 %, `Quiet` is gone, and the CPU has a hot limit.
async fn bundle_with_other_fans(router: &axum::Router) -> serde_json::Value {
    let mut bundle: serde_json::Value = serde_json::from_str(&exported_bundle(router).await).unwrap();
    bundle["fans"]["active_profile"] = serde_json::json!("quiet");
    bundle["fans"]["profiles"] = serde_json::json!([
        { "name": "Default", "headers": { "cpu_fan": { "mode": "fixed", "percent": 60 } } },
        { "name": "quiet", "headers": { "cpu_fan": { "mode": "fixed", "percent": 40 } } },
    ]);
    bundle["fans"]["hot_limits"]["cpu_c"] = serde_json::json!(70.0);
    bundle
}

fn fans_copy(home: &TempHome) -> canvas_proto::config::FansFile {
    canvas_daemon::storage::load_fans_last(&home.path).expect("the copy reads").expect("there is a copy")
}

#[tokio::test]
async fn issue862_an_import_restores_the_fan_profiles_and_backs_up_the_ones_it_replaces() {
    let (router, app, home, service) = build_with_model_service(ConfigAnswer::Config);
    let bundle = bundle_with_other_fans(&router).await;
    service.config.lock().unwrap().profiles[0].rev = 7;
    let before = service.config.lock().unwrap().clone();

    let answer = import_answer(&router, &bundle).await;
    assert_eq!(answer, serde_json::json!({ "ok": true, "fans": { "restored": true } }));

    let held = service.config.lock().unwrap().clone();
    assert_eq!(held.active_profile, "quiet");
    let names: Vec<_> = held.profiles.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Default", "quiet"], "the bundle's profiles replace the service's");
    assert_eq!(cpu_fan_mode(&service), Some(canvas_proto::fans::FanMode::Fixed { percent: 60 }));
    assert_eq!(held.hot_limits.cpu_c, Some(70.0));
    assert_eq!(held.profiles[0].rev, 8, "a window that read rev 7 is refused on its next save");
    assert_eq!(app.fans_last.read().await.as_ref(), Some(&held), "the daemon's copy is what the service holds");
    assert_eq!(fans_copy(&home), held, "and so is its file");

    // The curve existed only in the service: the pre-import snapshot has to hold it.
    let backups = canvas_daemon::paths::backups_dir_in(&home.path);
    let saved = std::fs::read_dir(&backups)
        .expect("the backups folder is there")
        .filter_map(|e| canvas_daemon::storage::load_fans_last(&e.ok()?.path()).ok()?)
        .any(|fans| fans == before);
    assert!(saved, "no snapshot holds the fans the import replaced");
}

/// Every export made before 0.23.0 lists the profiles with no headers (#835). Restoring one would
/// put every header on BIOS.
#[tokio::test]
async fn issue862_a_bundle_with_no_fan_settings_leaves_the_fans_alone() {
    let (router, _app, home, service) = build_with_model_service(ConfigAnswer::Config);
    // A fan write gives the daemon a copy, which the import must not empty either.
    let put = request_with_body("PUT", routes::FAN_HOT, HOT_BODY);
    assert_eq!(router.clone().oneshot(put).await.unwrap().status(), StatusCode::OK);
    let mut bundle = bundle_with_other_fans(&router).await;
    for profile in bundle["fans"]["profiles"].as_array_mut().unwrap() {
        profile["headers"] = serde_json::json!({});
    }
    let before = service.config.lock().unwrap().clone();
    let sent = service.sent.lock().unwrap().len();

    let answer = import_answer(&router, &bundle).await;
    assert_eq!(answer["fans"]["restored"], false);
    assert!(answer["fans"]["reason"].as_str().unwrap().contains("no fan settings"), "{answer}");
    assert_eq!(pushes_since(&service, sent), 0);
    assert_eq!(*service.config.lock().unwrap(), before);
    assert_eq!(cpu_fan_mode(&service), Some(curve_mode()));
    assert_eq!(fans_copy(&home).profiles[0].headers, before.profiles[0].headers, "the daemon's copy kept its settings");
}

/// The bundle passes against the floor it names itself; the service's is higher and stays.
#[tokio::test]
async fn issue862_a_bundle_below_the_services_floor_leaves_the_fans_alone() {
    let (router, _app, home, service) = build_with_model_service(ConfigAnswer::Config);
    let bundle = bundle_with_other_fans(&router).await;
    service.config.lock().unwrap().floor_percent = 50;
    let before = service.config.lock().unwrap().clone();

    let answer = import_answer(&router, &bundle).await;
    assert_eq!(answer["fans"]["restored"], false, "{answer}");
    assert_eq!(*service.config.lock().unwrap(), before);
    assert_eq!(fans_copy(&home), before);
}

#[tokio::test]
async fn issue862_a_bundle_with_unusable_profiles_leaves_the_fans_alone() {
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let good = bundle_with_other_fans(&router).await;
    let before = service.config.lock().unwrap().clone();

    let mut no_active = good.clone();
    no_active["fans"]["active_profile"] = serde_json::json!("gone");
    let answer = import_answer(&router, &no_active).await;
    assert!(answer["fans"]["reason"].as_str().unwrap().contains("gone"), "{answer}");

    let mut twice = good.clone();
    twice["fans"]["profiles"][0]["name"] = serde_json::json!("quiet");
    let answer = import_answer(&router, &twice).await;
    assert!(answer["fans"]["reason"].as_str().unwrap().contains("two fan profiles"), "{answer}");
    assert_eq!(*service.config.lock().unwrap(), before);
}

/// A bundle from a PC with another board: the service refuses its headers and the rest lands.
#[tokio::test]
async fn issue862_a_refused_fan_restore_keeps_the_rest_of_the_import() {
    let (router, app, home, service) = build_with_model_service(ConfigAnswer::Config);
    let mut bundle = bundle_with_other_fans(&router).await;
    bundle["settings"]["brightness"] = serde_json::json!(42);
    let before = service.config.lock().unwrap().clone();
    *service.refuse_push.lock().unwrap() = Some("unknown header sys_fan_9".into());

    let answer = import_answer(&router, &bundle).await;
    let expected = serde_json::json!({ "restored": false, "reason": "unknown header sys_fan_9" });
    assert_eq!(answer["fans"], expected);
    assert_eq!(app.store.read().await.config.settings.brightness, 42, "the rest was imported");
    assert_eq!(fans_copy(&home), before, "the daemon's copy is what the service still holds");
}

/// The service took the push and gave no answer in time. It is asked again, and what it holds
/// decides what the import says.
#[tokio::test]
async fn issue862_a_push_that_landed_without_an_answer_counts_as_restored() {
    let (router, _app, home, service) = build_with_model_service(ConfigAnswer::Config);
    let bundle = bundle_with_other_fans(&router).await;
    *service.lose_push_answer.lock().unwrap() = true;
    let answer = import_answer(&router, &bundle).await;
    assert_eq!(answer["fans"], serde_json::json!({ "restored": true }));
    let held = service.config.lock().unwrap().clone();
    assert_eq!(held.active_profile, "quiet");
    assert_eq!(fans_copy(&home), held);
}

/// With no way to read the fans in use there is no copy to go back to, so nothing is sent.
#[tokio::test]
async fn issue862_a_service_that_cannot_give_its_config_keeps_its_fans() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let bundle = bundle_with_other_fans(&router).await;
    service.set_answer(ConfigAnswer::Refuse);
    let sent = service.sent.lock().unwrap().len();

    let answer = import_answer(&router, &bundle).await;
    assert_eq!(answer["fans"]["restored"], false, "{answer}");
    assert_eq!(pushes_since(&service, sent), 0);
    // An export made while the service is down carries what was imported.
    assert_eq!(app.fans_last.read().await.as_ref().map(|f| f.active_profile.as_str()), Some("quiet"));
}

#[tokio::test]
async fn issue847_a_slow_fan_service_does_not_delay_the_settings_answer() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    // The service holds the boot-colour push in flight, as a slow service would.
    let (entered, release) = service.gate();
    let put = tokio::spawn({
        let router = router.clone();
        let app = app.clone();
        async move {
            let mut settings = app.store.read().await.config.settings.clone();
            settings.boot_color = Some(boot_colour(0x1b, 0x2c, 0x3d));
            let body = serde_json::to_string(&settings).unwrap();
            router
                .oneshot(request_with_body("PUT", routes::SETTINGS, &body))
                .await
                .expect("the router answers")
        }
    });
    entered.await.expect("the boot colour push reached the held service");
    // The settings answer is already there: it did not wait for the held push. (A hang
    // guard, not a judgement on speed: the gate is held by construction, no clock is read.)
    let mut put = put;
    let response = tokio::time::timeout(std::time::Duration::from_secs(10), &mut put)
        .await
        .expect("the settings answer waited for the slow service")
        .expect("the settings task joins");
    assert_eq!(response.status(), StatusCode::OK);

    release.send(()).expect("the push is waiting");
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0x1b, 0x2c, 0x3d))).await,
        "the held boot colour never landed"
    );
}

/// Two saves in quick succession: the first one's push is still on its way when the setting
/// changes. The service has to end on the last colour, whichever sync runs last.
#[tokio::test]
async fn issue847_a_boot_color_changed_while_the_first_push_is_in_flight_wins() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let (entered, release) = service.gate();
    let response = put_boot_color(&router, &app, Some(boot_colour(0xff, 0, 0))).await;
    assert_eq!(response.status(), StatusCode::OK);
    entered.await.expect("the first push is on its way");
    // Changed in the store alone, so no second sync hides what this one does.
    app.store.write().await.config.settings.boot_color = Some(boot_colour(0, 0, 0xff));
    release.send(()).expect("the first push lands");
    assert!(
        wait_until(|| service.config.lock().unwrap().boot_color == Some(boot_colour(0, 0, 0xff))).await,
        "the service kept the older colour: {:?}",
        service.config.lock().unwrap().boot_color
    );
}

#[tokio::test]
async fn issue847_a_fan_write_during_the_boot_color_sync_is_not_lost() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    // The sync's push is held at the service, inside its read-modify-send window.
    let (entered, release) = service.gate();
    let response = put_boot_color(&router, &app, Some(boot_colour(0x1b, 0x2c, 0x3d))).await;
    assert_eq!(response.status(), StatusCode::OK);
    entered.await.expect("the boot colour push reached the service");

    // A hot-limit PUT in that window waits for the sync (the `fans_last` lock), so neither
    // write puts the other back.
    let before = service.sent.lock().unwrap().len();
    let hot = tokio::spawn({
        let router = router.clone();
        async move { router.oneshot(request_with_body("PUT", routes::FAN_HOT, HOT_BODY)).await.expect("the router answers") }
    });
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        count_since(&service, before, |r| matches!(r, canvas_proto::pipe::PipeRequest::GetFanConfig)),
        0,
        "the hot-limit PUT read its base inside the sync's window"
    );

    release.send(()).expect("the push is waiting");
    assert_eq!(hot.await.expect("the hot-limit task joins").status(), StatusCode::OK);
    let held = service.config.lock().unwrap().clone();
    assert_eq!(held.boot_color, Some(boot_colour(0x1b, 0x2c, 0x3d)), "the boot colour landed: {held:?}");
    assert_eq!(held.hot_limits.cpu_c, Some(70.0), "and the hot limit survived it: {held:?}");
    assert_eq!(cpu_fan_mode(&service), Some(curve_mode()), "cpu_fan kept its curve");
}

#[tokio::test]
async fn issue295_a_hot_limit_put_starts_from_the_config_the_service_holds() {
    // A fresh daemon: `fans_last` is empty and there is no file to read. The service already has
    // cpu_fan on a curve; a whole-config push must carry it, which only `GetFanConfig` can say.
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    assert!(app.fans_last.read().await.is_none());
    let response = router.oneshot(request_with_body("PUT", routes::FAN_HOT, HOT_BODY)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(cpu_fan_mode(&service), Some(curve_mode()), "the hot limit reset cpu_fan: {:?}", service.config.lock().unwrap());
    assert_eq!(service.config.lock().unwrap().hot_limits.cpu_c, Some(70.0), "the hot limit itself arrived");
    let sent = service.sent.lock().unwrap();
    assert!(
        matches!(sent.first(), Some(canvas_proto::pipe::PipeRequest::GetFanConfig)),
        "the push starts from the config the service holds: {sent:?}"
    );
    assert!(
        matches!(
            sent.as_slice(),
            [.., canvas_proto::pipe::PipeRequest::PutFanConfig { .. }, canvas_proto::pipe::PipeRequest::FanStatus]
        ),
        "pushes the whole config after it, then reads the status again: {sent:?}"
    );
}

#[tokio::test]
async fn issue295_a_hot_limit_put_after_a_mode_change_keeps_that_mode() {
    // Then the editor sets cpu_fan to fixed 55 through PATCH, which the service stores in its
    // profile. The next hot-limit PUT must carry that mode, never the one before the PATCH.
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let patch = router
        .clone()
        .oneshot(request_with_body("PATCH", "/api/v1/fans/headers/cpu_fan", FIXED_55_BODY))
        .await
        .expect("the router answers");
    assert_eq!(patch.status(), StatusCode::OK);
    let response = router.oneshot(request_with_body("PUT", routes::FAN_HOT, HOT_BODY)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        cpu_fan_mode(&service),
        Some(canvas_proto::fans::FanMode::Fixed { percent: 55 }),
        "the hot limit put cpu_fan back: {:?}",
        service.config.lock().unwrap()
    );
}

#[tokio::test]
async fn issue295_a_service_that_refuses_its_config_is_a_503_and_sends_nothing() {
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Refuse);
    let before = service.sent.lock().unwrap().len();
    let response = router.oneshot(request_with_body("PUT", routes::FAN_HOT, HOT_BODY)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(pushes_since(&service, before), 0, "a config the daemon could not base on the service's own was pushed");
    assert_eq!(cpu_fan_mode(&service), Some(curve_mode()));
}

#[tokio::test(start_paused = true)]
async fn issue295_a_service_that_does_not_answer_its_config_is_a_503_and_sends_nothing() {
    // The paused clock turns the route's bound into an instant: the service never answers, and the
    // write is refused instead of holding `fans_last` for good.
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Hang);
    let before = service.sent.lock().unwrap().len();
    let response = router.oneshot(request_with_body("PUT", routes::FAN_HOT, HOT_BODY)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(pushes_since(&service, before), 0, "nothing is pushed when the base never arrives");
    assert_eq!(cpu_fan_mode(&service), Some(curve_mode()));
}

#[tokio::test]
async fn issue295_a_header_mode_patch_waits_for_a_push_in_flight() {
    // The push has read its base and its whole config is at the service, held there. A PATCH
    // started in that window must wait for the push: otherwise the push's older copy puts the old
    // mode back.
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let (entered, release) = service.gate();
    let hot = tokio::spawn({
        let router = router.clone();
        async move { router.oneshot(request_with_body("PUT", routes::FAN_HOT, HOT_BODY)).await.expect("the router answers") }
    });
    entered.await.expect("the push reached the service");
    // Everything the service has seen so far is the push's; the PATCH comes after this point.
    let before = service.sent.lock().unwrap().len();
    let patch = tokio::spawn({
        let router = router.clone();
        async move {
            router
                .oneshot(request_with_body("PATCH", "/api/v1/fans/headers/cpu_fan", FIXED_55_BODY))
                .await
                .expect("the router answers")
        }
    });
    // Let the PATCH run while the push is held: with the lock it can send nothing yet (more yields
    // only give a lockless PATCH more chances, so this never fails on the fixed code).
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        count_since(&service, before, |r| matches!(r, canvas_proto::pipe::PipeRequest::SetHeaderMode { .. })),
        0,
        "the PATCH sent a mode inside the push's window"
    );
    release.send(()).expect("the push is waiting");
    assert_eq!(hot.await.expect("the push task joins").status(), StatusCode::OK);
    assert_eq!(patch.await.expect("the patch task joins").status(), StatusCode::OK);
    assert_eq!(
        cpu_fan_mode(&service),
        Some(canvas_proto::fans::FanMode::Fixed { percent: 55 }),
        "the push put cpu_fan back: {:?}",
        service.config.lock().unwrap()
    );
    assert_eq!(service.config.lock().unwrap().hot_limits.cpu_c, Some(70.0), "and the hot limit arrived");
}

#[tokio::test]
async fn issue295_a_profile_patch_waits_for_a_push_in_flight() {
    // Same window, the other PATCH: the profile lives in the config the push replaces.
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let (entered, release) = service.gate();
    let hot = tokio::spawn({
        let router = router.clone();
        async move { router.oneshot(request_with_body("PUT", routes::FAN_HOT, HOT_BODY)).await.expect("the router answers") }
    });
    entered.await.expect("the push reached the service");
    let before = service.sent.lock().unwrap().len();
    let switch = tokio::spawn({
        let router = router.clone();
        let body = r#"{"name":"Quiet"}"#.to_string();
        async move {
            router
                .oneshot(request_with_body("PATCH", "/api/v1/fans/profile", &body))
                .await
                .expect("the router answers")
        }
    });
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        count_since(&service, before, |r| matches!(r, canvas_proto::pipe::PipeRequest::SetProfile { .. })),
        0,
        "the PATCH switched the profile inside the push's window"
    );
    release.send(()).expect("the push is waiting");
    assert_eq!(hot.await.expect("the push task joins").status(), StatusCode::OK);
    assert_eq!(switch.await.expect("the switch task joins").status(), StatusCode::OK);
    let profile = service.config.lock().unwrap().active_profile.clone();
    assert_eq!(profile, "Quiet", "the push put the old profile back");
}

#[tokio::test]
async fn about_reports_the_build_and_the_service_version() {
    let (router, app, _home) = build();
    app.set_service_version("0.9.1".to_string());
    let response = router.oneshot(request("GET", routes::ABOUT)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["version"], "0.1.0-test");
    assert_eq!(body["service_version"], "0.9.1");
    assert_eq!(body["last_exit"], "unknown");
    assert!(body.as_object().unwrap().contains_key("commit"));
    assert!(body.as_object().unwrap().contains_key("build_date"));
    assert!(body.as_object().unwrap().contains_key("os"));
}

#[tokio::test]
async fn about_report_is_an_allow_list_and_scrubs_last() {
    let (router, app, _home) = build();
    app.set_scrubber(canvas_daemon::scrub::Scrubber::new(
        Some(concat!("C:\\", "Use", "rs\\Alice").to_string()),
        Some("Alice".to_string()),
        Some("ALICE-PC".to_string()),
    ));
    let mut good = common::device("ALICE-PC strip", canvas_proto::device::DeviceKind::LedStrip, 12);
    good.vendor = concat!("C:/", "Use", "rs/alice/Vendor").to_string();
    good.serial = "SER-ALICE-123".to_string();
    good.location = "hid:1d57:fa60:unit-98765".to_string();
    let mut odd = common::device("Desk", canvas_proto::device::DeviceKind::Other, 1);
    odd.location = "smbus:unit-222".to_string();
    *app.devices.write().await = vec![good, odd];

    let response = router
        .oneshot(request("GET", routes::ABOUT_REPORT))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    let markdown = body["markdown"].as_str().expect("markdown is text").to_string();
    assert!(markdown.contains("1d57:fa60"), "{markdown}");
    assert!(markdown.contains("hid"), "{markdown}");
    // A location that is not hid:/ble: gets no connection or VID:PID cells at all.
    assert!(markdown.contains("- Desk | fake | other"), "{markdown}");
    assert!(!markdown.contains("not parsed"), "{markdown}");
    assert!(markdown.contains("<machine>"), "{markdown}");
    assert!(markdown.contains("<profile>"), "{markdown}");
    let lower = markdown.to_ascii_lowercase();
    assert!(!lower.contains("alice"), "{markdown}");
    assert!(!lower.contains("ser-alice"), "{markdown}");
    assert!(!markdown.contains("unit-98765"), "{markdown}");
    assert!(!markdown.contains("smbus:unit-222"), "{markdown}");
    assert_eq!(body["version"], "0.1.0-test");
    assert!(body["hardware"].as_str().unwrap().contains("1d57:fa60"));
    // #1079: the board and card lines come first; other RGB apps are checked from a fixed list
    // (the answer depends on the PC the test runs on, so only its shape is pinned).
    let hardware = body["hardware"].as_str().unwrap();
    assert!(hardware.contains("- Motherboard: ") && hardware.contains("- Graphics card: "), "{hardware}");
    let other = body["other_rgb_apps"].as_str().unwrap();
    assert!(!other.contains("not checked"), "{other}");
    assert!(markdown.contains("## Other RGB apps"), "{markdown}");
}

#[tokio::test]
async fn issue295_a_profile_put_that_cannot_read_the_base_saves_nothing() {
    // The base is read BEFORE the first send (issue #295 review): a write that cannot start is
    // refused with 503, instead of saving the profile and then saying nothing was changed.
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Refuse);
    let before = service.sent.lock().unwrap().len();
    let response = router
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", QUIET_BODY))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        count_since(&service, before, |r| matches!(r, canvas_proto::pipe::PipeRequest::PutProfile { .. })),
        0,
        "the profile was saved before the base was read"
    );
    assert!(
        !service.config.lock().unwrap().profiles.iter().any(|p| p.name == "quiet"),
        "the service took a profile from a write that claimed nothing was changed"
    );
}

// ---------------------------------------------------------------- #473: the save carries a rev

/// Two editor windows read the same fan profile, then both save. The second is refused with
/// `stale` and the profile it missed, and its own change never reaches the service (#473).
#[tokio::test]
async fn a_fan_profile_save_from_an_older_rev_is_stale_and_carries_the_saved_profile() {
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    // Both windows read the Default profile at rev 0.
    let first_body = r#"{"name":"Default","headers":{"cpu_fan":{"mode":"fixed","percent":40}}}"#;
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            "/api/v1/fans/profiles/Default?expected_rev=0",
            first_body,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json(response).await;
    assert_eq!(saved["rev"], 1, "the save lands at rev 1: {saved}");

    let second_body = r#"{"name":"Default","headers":{"cpu_fan":{"mode":"fixed","percent":70}}}"#;
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            "/api/v1/fans/profiles/Default?expected_rev=0",
            second_body,
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let answer = json(response).await;
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["current"]["rev"], 1, "the body carries the saved profile: {answer}");
    assert_eq!(answer["current"]["headers"]["cpu_fan"]["percent"], 40);
    assert_eq!(
        cpu_fan_mode(&service),
        Some(canvas_proto::fans::FanMode::Fixed { percent: 40 }),
        "the stale save never reached the service"
    );

    // The CLI sends no expected_rev: the write wins, and the rev still goes up.
    let response = router
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Default", second_body))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["rev"], 2);
}

/// #473 row 4: renaming a fan profile is one call. The service gets exactly one whole-config
/// push, no profile is written, switched or deleted beside it, the active profile follows the
/// rename, and a curve for a header the chip does not report now stays in the renamed profile.
#[tokio::test]
async fn a_fan_profile_rename_pushes_one_config_and_keeps_the_active_profile_and_absent_curves() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    {
        let mut config = service.config.lock().unwrap();
        let default = config.profiles.iter_mut().find(|p| p.name == "Default").expect("Default is in the fake service");
        default.headers.insert("old_fan".into(), canvas_proto::fans::FanMode::Fixed { percent: 55 });
    }
    let from = service.sent.lock().unwrap().len();
    // A profile that is not active keeps the active one where it was.
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Quiet/rename?expected_rev=0", r#"{"name":"Calm"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["name"], "Calm");
    {
        let held = service.config.lock().unwrap();
        assert_eq!(held.active_profile, "Default", "renaming a quiet profile does not switch: {held:?}");
        assert!(!held.profiles.iter().any(|p| p.name == "Quiet"));
    }
    // The active profile's rename takes the active name with it.
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Default/rename?expected_rev=0", r#"{"name":"Gaming"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json(response).await;
    assert_eq!(saved["name"], "Gaming", "{saved}");
    assert_eq!(saved["rev"], 1, "the rename saves one rev up: {saved}");
    assert_eq!(saved["headers"]["cpu_fan"], serde_json::to_value(curve_mode()).unwrap(), "the curve travelled: {saved}");
    assert_eq!(saved["headers"]["old_fan"]["percent"], 55, "the absent header's curve travelled: {saved}");

    let held = service.config.lock().unwrap().clone();
    assert_eq!(held.active_profile, "Gaming", "the active profile stayed active under its new name");
    assert_eq!(held.profiles.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Gaming", "Calm"]);
    assert_eq!(pushes_since(&service, from), 2, "one whole-config push per rename");
    assert_eq!(
        count_since(&service, from, |r| matches!(
            r,
            canvas_proto::pipe::PipeRequest::PutProfile { .. }
                | canvas_proto::pipe::PipeRequest::SetProfile { .. }
                | canvas_proto::pipe::PipeRequest::DeleteProfile { .. }
        )),
        0,
        "a rename writes no profile, switches none and deletes none"
    );
    let copy = app.fans_last.read().await.clone().expect("the daemon's copy is saved");
    assert_eq!(copy, held, "the daemon's copy is what the service holds");
}

/// #473 row 4: the service refuses the one push, so the rename changes nothing anywhere: the
/// old profile is still there and active in the service, and the daemon's copy is untouched.
#[tokio::test]
async fn a_fan_profile_rename_is_atomic_when_the_service_refuses_the_config_push() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let before = service.config.lock().unwrap().clone();
    *service.refuse_push.lock().unwrap() = Some("a header on this config is not on this board".into());
    let from = service.sent.lock().unwrap().len();
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Default/rename", r#"{"name":"Gaming"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "the service's refusal is the answer");
    assert_eq!(pushes_since(&service, from), 1, "the one push was refused");
    assert_eq!(*service.config.lock().unwrap(), before, "the service still holds the old profile");
    assert!(app.fans_last.read().await.is_none(), "the daemon's copy was not touched");
}

/// #473 row 4: the service is gone before the rename starts, so nothing is sent and nothing
/// changes: 503, the old profile where it was.
#[tokio::test]
async fn a_fan_profile_rename_with_the_service_gone_changes_nothing() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let before = service.config.lock().unwrap().clone();
    service.set_answer(ConfigAnswer::Refuse);
    let from = service.sent.lock().unwrap().len();
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Default/rename", r#"{"name":"Gaming"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(pushes_since(&service, from), 0, "nothing was sent to a service that is gone");
    assert_eq!(*service.config.lock().unwrap(), before);
    assert!(app.fans_last.read().await.is_none(), "the daemon's copy was not touched");
}

/// #473 row 4: the push landed but its answer was lost. The read-back shows the rename whole in
/// the service, so the rename answers with the saved profile instead of saying nothing changed.
#[tokio::test]
async fn a_fan_profile_rename_whose_answer_is_lost_still_lands_whole() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    *service.lose_push_answer.lock().unwrap() = true;
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Default/rename", r#"{"name":"Gaming"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the rename landed whole, so it is answered as saved");
    let held = service.config.lock().unwrap().clone();
    assert_eq!(held.active_profile, "Gaming");
    assert!(!held.profiles.iter().any(|p| p.name == "Default"));
    let copy = app.fans_last.read().await.clone().expect("the daemon's copy is saved");
    assert_eq!(copy, held, "the daemon's copy is what the service holds");
}

/// #473 row 4: a taken name is refused before anything is sent, and a rename made from an older
/// rev is stale with the profile as it is now (the #473 Conflicts flow).
#[tokio::test]
async fn a_fan_profile_rename_to_a_taken_name_or_from_an_older_rev_refuses_before_any_push() {
    let (router, _app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let before = service.config.lock().unwrap().clone();
    let from = service.sent.lock().unwrap().len();

    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Default/rename", r#"{"name":"Quiet"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT, "a taken name is a conflict, not a stale write");
    let answer = json(response).await;
    assert_eq!(answer["error"], "conflict", "{answer}");

    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Default/rename?expected_rev=9", r#"{"name":"Gaming"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let answer = json(response).await;
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["current"]["name"], "Default", "the stale body carries the profile as it is now: {answer}");
    assert_eq!(answer["current"]["rev"], 0);

    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Gone/rename?expected_rev=0", r#"{"name":"Gaming"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let answer = json(response).await;
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["current"], serde_json::Value::Null, "a removed profile carries no current: {answer}");

    let response = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Gone/rename", r#"{"name":"Gaming"}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND, "an unknown profile with no rev named is a 404");

    assert_eq!(pushes_since(&service, from), 0, "each refusal happened before any push");
    assert_eq!(*service.config.lock().unwrap(), before, "nothing changed");
}

/// Issue #910: the service keeps the stored entries of headers it does not report now. The
/// daemon's answer, its copy and its whole-config push must keep what the service saved rather
/// than overwrite it with the headers the page sent.
#[tokio::test]
async fn issue910_a_profile_save_keeps_the_unreported_headers_the_service_kept() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    let absent_mode = canvas_proto::fans::FanMode::Curve {
        source: canvas_proto::fans::TempSource::Gpu,
        points: vec![
            canvas_proto::fans::CurvePoint { temp_c: 30.0, percent: 30 },
            canvas_proto::fans::CurvePoint { temp_c: 70.0, percent: 80 },
        ],
    };
    {
        let mut config = service.config.lock().unwrap();
        let quiet = config.profiles.iter_mut().find(|p| p.name == "Quiet").expect("Quiet is in the fake service");
        quiet.rev = 3;
        quiet.headers = std::collections::BTreeMap::from([("gpu_fan1".into(), absent_mode.clone())]);
    }
    *service.absent.lock().unwrap() = vec!["gpu_fan1".into()];

    let body = r#"{"name":"Quiet","headers":{"cpu_fan":{"mode":"fixed","percent":40}}}"#;
    let response = router
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/Quiet", body))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json(response).await;
    assert_eq!(saved["rev"], 4, "{saved}");
    assert_eq!(saved["headers"]["cpu_fan"]["percent"], 40, "{saved}");
    assert_eq!(saved["headers"]["gpu_fan1"], serde_json::to_value(&absent_mode).unwrap(), "{saved}");
    let held = app.fans_last.read().await.clone().expect("the daemon's copy is saved");
    let copy = held.profiles.iter().find(|p| p.name == "Quiet").expect("Quiet is in the copy");
    assert_eq!(copy.headers.get("gpu_fan1"), Some(&absent_mode), "the daemon's copy keeps the unreported header");
    let service_held = service.config.lock().unwrap().clone();
    let held_profile = service_held.profiles.iter().find(|p| p.name == "Quiet").expect("Quiet is in the service");
    assert_eq!(held_profile.headers.get("gpu_fan1"), Some(&absent_mode), "the whole-config push kept it too");
}

/// Two editor windows read the settings, then both save. The second is refused with `stale` and
/// the settings it missed; the shell's own output PATCH raises the rev too (#473).
#[tokio::test]
async fn a_settings_save_from_an_older_rev_is_stale_and_the_shell_bumps_the_rev() {
    let (router, app, _home) = build();
    let read = app.store.read().await.config.settings.clone();
    assert_eq!(read.rev, 0);
    let settings_path = format!("{}?expected_rev=0", routes::SETTINGS);

    let mut window_a = read.clone();
    window_a.brightness = 40;
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &settings_path, &serde_json::to_string(&window_a).unwrap()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["rev"], 1, "the save lands at rev 1");

    let mut window_b = read.clone();
    window_b.brightness = 90;
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &settings_path, &serde_json::to_string(&window_b).unwrap()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let answer = json(response).await;
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["current"]["rev"], 1);
    assert_eq!(answer["current"]["brightness"], 40, "the body carries the saved settings");
    assert_eq!(app.store.read().await.config.settings.brightness, 40, "the stale save wrote nothing");

    // The shell's brightness PATCH is a saved change, so another window's Settings page must see
    // it: the rev goes up, and a save from rev 1 is stale.
    let response = router
        .clone()
        .oneshot(request_with_body("PATCH", routes::OUTPUT, r#"{"brightness":70}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(app.store.read().await.config.settings.rev, 2, "the shell raised the settings rev");
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            &format!("{}?expected_rev=1", routes::SETTINGS),
            &serde_json::to_string(&window_b).unwrap(),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(json(response).await["error"], "stale");

    // A save with no expected_rev is the CLI's: it wins.
    let response = router
        .oneshot(request_with_body("PUT", routes::SETTINGS, &serde_json::to_string(&window_b).unwrap()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
}

/// Two editor windows read a display, then both save. The first save creates it at rev 1; the
/// second window, still on rev 1, is refused `stale` with the saved config; no `expected_rev`
/// (the CLI) still wins (#473).
#[tokio::test]
async fn a_display_save_from_an_older_rev_is_stale_and_carries_the_saved_config() {
    let (router, app, _home, _log) = build_with_display(true);
    let first = config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 1, None);
    let response = put_config(&router, &first).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["rev"], 1, "the first save lands at rev 1");

    let mut window_a = first.clone();
    window_a.decimals = 0;
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            &format!("{}?expected_rev=1", display_path()),
            &serde_json::to_string(&window_a).unwrap(),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["rev"], 2, "window A's save lands at rev 2");

    let mut window_b = first.clone();
    window_b.unit = DisplayUnit::Fahrenheit;
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            &format!("{}?expected_rev=1", display_path()),
            &serde_json::to_string(&window_b).unwrap(),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let answer = json(response).await;
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["current"]["rev"], 2, "the body carries the saved config: {answer}");
    assert_eq!(answer["current"]["decimals"], 0, "window A's save is the one held: {answer}");
    let saved = app.store.read().await.displays.displays.clone();
    assert_eq!(saved.len(), 1, "the stale save wrote nothing");
    assert_eq!(saved[0].unit, DisplayUnit::Celsius, "window B's unit was not saved");

    // A save with no expected_rev is the CLI's: it wins, at the next rev.
    let response = put_config(&router, &window_b).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["rev"], 3, "the unchecked save still bumps the rev");
}

/// #473: an import saves over the display that was there, so a page that read it before the import
/// is refused on its next save instead of putting the old setup back over the imported one.
#[tokio::test]
async fn an_import_over_a_saved_display_makes_the_page_that_read_it_stale() {
    let (router, app, _home, _log) = build_with_display(true);
    let before = config(DisplaySource::CpuTemp, DisplayUnit::Celsius, 1, None);
    assert_eq!(put_config(&router, &before).await.status(), StatusCode::OK);
    let mut bundle: serde_json::Value = serde_json::from_str(&exported_bundle(&router).await).unwrap();
    assert_eq!(bundle["displays"][0]["rev"], 1, "{}", bundle["displays"]);
    bundle["displays"][0]["decimals"] = serde_json::json!(0);
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &bundle.to_string()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let mut page = before.clone();
    page.unit = DisplayUnit::Fahrenheit;
    let response = router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            &format!("{}?expected_rev=1", display_path()),
            &serde_json::to_string(&page).unwrap(),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT, "the page read the setup before the import");
    let saved = app.store.read().await.displays.displays.clone();
    assert_eq!(saved[0].decimals, 0, "the imported setup is the one held");
    assert_eq!(saved[0].unit, DisplayUnit::Celsius);
}

/// Two editor windows read the fans status, then both save the hot limits. The second is refused
/// `stale` with the saved limits and sends nothing to the service; no `expected_rev` goes ahead
/// (#473).
#[tokio::test]
async fn a_fan_hot_limit_save_from_an_older_rev_is_stale_and_carries_the_saved_limits() {
    let (router, app, _home, service) = build_with_model_service(ConfigAnswer::Config);
    *app.fans.write().await = Some(fans_with_hot());
    let first = format!("{}?expected_rev=0", routes::FAN_HOT);
    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &first, r#"{"cpu_c":70.0,"gpu_c":null,"board_c":60.0}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let saved = json(response).await;
    assert_eq!(saved["hot_limits_rev"], 1, "the first save lands at rev 1: {saved}");
    let pushes = pushes_since(&service, 0);
    assert_eq!(pushes, 1, "one whole-config push for the first save");

    let response = router
        .clone()
        .oneshot(request_with_body("PUT", &first, r#"{"cpu_c":65.0,"gpu_c":null,"board_c":null}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let answer = json(response).await;
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["current"]["cpu_c"], 70.0, "the body carries the saved limits: {answer}");
    assert_eq!(answer["current"]["board_c"], 60.0, "{answer}");
    assert_eq!(pushes_since(&service, 0), pushes, "the stale save sent no config to the service");
    assert_eq!(
        service.config.lock().unwrap().hot_limits.cpu_c,
        Some(70.0),
        "the service still holds the first save"
    );

    // A save with no expected_rev is the CLI's: it wins.
    let response = router
        .oneshot(request_with_body("PUT", routes::FAN_HOT, r#"{"cpu_c":65.0,"gpu_c":null,"board_c":null}"#))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(json(response).await["hot_limits_rev"], 2, "the unchecked save still bumps the rev");
}

/// #473 review: the service saved the profile and only the follow-up whole-config push failed.
/// The answer says what the service holds, so the next save is not refused as stale.
#[tokio::test]
async fn a_profile_the_service_saved_is_answered_as_saved_when_the_push_fails() {
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.pipe = Arc::new(PushFailsPipe(Default::default()));
    let router = api::router(Arc::new(app));
    let response = router
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", &profile_body_quiet()))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "{:?}", json(response).await);
}

/// A-178: the service saves the profile but its answer arrives after the daemon's pipe limit.
/// The first `PutProfile` gets no answer in time, so the daemon reads back what the service
/// holds and answers as saved, as the later whole-config push already does.
#[tokio::test]
async fn a_profile_saved_before_its_answer_timed_out_is_answered_as_saved() {
    let (router, _app, _home, service) =
        build_with_model_service_timed(ConfigAnswer::Config, std::time::Duration::from_millis(100));
    let (_entered, _release) = service.gate_put();
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        router.oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", &profile_body_quiet())),
    )
    .await
    .expect("the route answered within 5 s: the read-back must not wait for the held answer")
    .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "{:?}", json(response).await);
    let held = service.config.lock().unwrap().profiles.iter().find(|p| p.name == "quiet").cloned();
    assert!(held.is_some(), "the service holds the saved profile");
}

/// A-178: the same for a delete. The service deletes the profile but its answer is held past
/// the pipe limit; the read-back finds the profile gone and the delete answers as done.
#[tokio::test]
async fn a_profile_deleted_before_its_answer_timed_out_is_answered_as_deleted() {
    let (router, _app, _home, service) =
        build_with_model_service_timed(ConfigAnswer::Config, std::time::Duration::from_millis(100));
    // A first, ordinary save and delete cycle puts "quiet" in the service: save it now.
    let saved = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", &profile_body_quiet()))
        .await
        .expect("the router answers");
    assert_eq!(saved.status(), StatusCode::OK, "{:?}", json(saved).await);

    let (_entered, _release) = service.gate_delete();
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        router.oneshot(request("DELETE", "/api/v1/fans/profiles/quiet")),
    )
    .await
    .expect("the route answered within 5 s: the read-back must not wait for the held answer")
    .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "{:?}", json(response).await);
    assert!(
        !service.config.lock().unwrap().profiles.iter().any(|p| p.name == "quiet"),
        "the service no longer holds the profile"
    );
}

/// A-178's other side: the answer is held and the delete never landed. The read-back still
/// finds the profile, so the route keeps the 503 instead of reporting a delete that did not happen.
#[tokio::test]
async fn a_delete_whose_answer_timed_out_and_never_landed_stays_a_503() {
    let (router, _app, _home, service) =
        build_with_model_service_timed(ConfigAnswer::Config, std::time::Duration::from_millis(100));
    let saved = router
        .clone()
        .oneshot(request_with_body("PUT", "/api/v1/fans/profiles/quiet", &profile_body_quiet()))
        .await
        .expect("the router answers");
    assert_eq!(saved.status(), StatusCode::OK, "{:?}", json(saved).await);

    *service.delete_applies.lock().unwrap() = false;
    let (_entered, _release) = service.gate_delete();
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        router.oneshot(request("DELETE", "/api/v1/fans/profiles/quiet")),
    )
    .await
    .expect("the route answered within 5 s")
    .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{:?}", json(response).await);
    assert!(
        service.config.lock().unwrap().profiles.iter().any(|p| p.name == "quiet"),
        "the profile is still there, and the answer said so"
    );
}

/// F5 (#926 review): a delete whose answer timed out reads back as "gone" for a profile that
/// was never there just as it does for one quietly deleted. Only a profile that was there
/// before the delete was sent may be recovered from the read-back; otherwise the 503 stands,
/// because the service's own answer (a 404 for an unknown name) may still be on its way.
#[tokio::test]
async fn a_timed_out_delete_of_a_profile_that_was_never_there_stays_a_503() {
    let (router, _app, _home, service) =
        build_with_model_service_timed(ConfigAnswer::Config, std::time::Duration::from_millis(100));
    let (_entered, _release) = service.gate_delete();
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        router.oneshot(request("DELETE", "/api/v1/fans/profiles/ghost")),
    )
    .await
    .expect("the route answered within 5 s")
    .expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{:?}", json(response).await);
}

/// A service that saves a `PutProfile` and refuses every whole-config push.
struct PushFailsPipe(std::sync::Mutex<canvas_proto::config::FansFile>);

#[async_trait::async_trait]
impl canvas_daemon::pipe_client::PipeLink for PushFailsPipe {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, canvas_daemon::pipe_client::PipeError> {
        use canvas_proto::pipe::{PipeRequest, PipeResponse};
        Ok(match request {
            PipeRequest::GetFanConfig => PipeResponse::FanConfig { config: self.0.lock().unwrap().clone() },
            PipeRequest::PutProfile { profile } => {
                let mut config = self.0.lock().unwrap();
                config.profiles.retain(|p| p.name != profile.name);
                config.profiles.push(profile.clone());
                PipeResponse::Ok
            }
            PipeRequest::PutFanConfig { .. } => {
                PipeResponse::Error { code: "service_unavailable".into(), message: "no".into() }
            }
            _ => PipeResponse::Ok,
        })
    }
}

/// #878: a pick saved while devices were named by their raw id takes the device's name the next
/// time the device is listed, in memory and on disk. A name the person's pick already had stays.
#[tokio::test]
async fn a_saved_raw_id_takes_the_device_name_when_the_device_is_listed() {
    use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow, AudioSource};
    for (saved_hint, healed_hint) in [("{raw}.{id}", "Speakers (Some Audio)"), ("Old name", "Old name")] {
        let home = TempHome::new();
        let mut store = canvas_daemon::storage::Store::at(&home.path);
        let pick = |name_hint: &str| AudioSource::Endpoint {
            id: "{raw}.{id}".to_string(),
            flow: AudioFlow::Render,
            name_hint: name_hint.to_string(),
        };
        store.config.audio_source = pick(saved_hint);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            store,
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
        );
        let backend = canvas_daemon::capture::audio::FakeBackend::with_endpoints(vec![AudioEndpoint {
            id: "{raw}.{id}".to_string(),
            flow: AudioFlow::Render,
            name: "Speakers (Some Audio)".to_string(),
            is_default: true,
            state: AudioEndpointState::Active,
        }]);
        app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::with_backend(Arc::new(backend)));
        app.inputs.set_requested(pick(saved_hint));
        let app = Arc::new(app);

        let response = api::router(app.clone())
            .oneshot(request("GET", routes::AUDIO_SOURCES))
            .await
            .expect("the router answers");
        assert_eq!(response.status(), StatusCode::OK);
        let answer = json(response).await;
        assert_eq!(answer["current"]["requested"]["name_hint"], healed_hint);
        assert_eq!(app.store.read().await.config.audio_source, pick(healed_hint));
        let saved = std::fs::read_to_string(home.path.join("config.toml")).unwrap_or_default();
        assert_eq!(saved.contains("Speakers (Some Audio)"), saved_hint != healed_hint, "{saved}");
    }
}

/// #880: a saved device that is unplugged stays in the list as not connected, under its saved
/// name or in plain words, and becomes the live entry when it is plugged in again.
#[tokio::test]
async fn an_unplugged_saved_device_is_listed_as_not_connected_until_it_returns() {
    use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow, AudioSource};
    let endpoint = |id: &str, name: &str, is_default: bool| AudioEndpoint {
        id: id.to_string(),
        flow: AudioFlow::Render,
        name: name.to_string(),
        is_default,
        state: AudioEndpointState::Active,
    };
    let speakers = endpoint("spk", "Speakers", true);
    for (hint, shown) in [("Headphones", "Headphones"), ("gone-id", "Saved device"), ("", "Saved device")] {
        let home = TempHome::new();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut app = App::new(
            canvas_daemon::storage::Store::at(&home.path),
            Arc::new(FakeEngine::default()),
            Box::new(FakeAdapter::default()),
            TOKEN.to_string(),
            "0.1.0-test".to_string(),
            tx,
        );
        let backend = Arc::new(canvas_daemon::capture::audio::FakeBackend::with_endpoints(vec![speakers.clone()]));
        app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::with_backend(backend.clone()));
        app.inputs.set_requested(AudioSource::Endpoint {
            id: "gone-id".to_string(),
            flow: AudioFlow::Render,
            name_hint: hint.to_string(),
        });
        let app = Arc::new(app);
        let list = || async {
            let response = api::router(app.clone())
                .oneshot(request("GET", routes::AUDIO_SOURCES))
                .await
                .expect("the router answers");
            assert_eq!(response.status(), StatusCode::OK);
            json(response).await
        };

        let away = list().await;
        assert_eq!(
            away["endpoints"],
            serde_json::json!([
                { "id": "spk", "flow": "render", "name": "Speakers", "is_default": true, "state": "active" },
                { "id": "gone-id", "flow": "render", "name": shown, "is_default": false, "state": "not_connected" },
            ])
        );
        assert_eq!(away["current"]["name"], "Speakers", "the default is used meanwhile");
        assert_eq!(away["current"]["fallback"]["reason"], "picked_missing");

        backend.set_endpoints(vec![speakers.clone(), endpoint("gone-id", "Headphones", false)]);
        let back = list().await;
        assert_eq!(back["endpoints"].as_array().unwrap().len(), 2);
        assert_eq!(back["endpoints"][1]["state"], "active");
        assert_eq!(back["current"]["endpoint_id"], "gone-id");
        assert_eq!(back["current"]["fallback"], serde_json::Value::Null);
    }
}

// ---- Issue #912 (A-085): PUT /api/v1/effects/{id} ----

/// The detail document `effects show --json` returns, which `effects edit --from` sends back.
async fn detail_body(router: &axum::Router, path: &str) -> serde_json::Value {
    let (status, body) = send(router, "GET", path, serde_json::json!({})).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body
}

/// One user preset as the API writes it.
fn preset_doc(name: &str, props: serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "name": name, "props": props })
}

/// The presets of one effect in memory and on disk.
async fn presets_in_memory_and_disk(
    app: &Arc<App>,
    home: &TempHome,
    id: &str,
) -> (Option<Vec<canvas_proto::props::Preset>>, Option<Vec<canvas_proto::props::Preset>>) {
    let memory = app.store.read().await.effects.presets.get(id).cloned();
    let disk = canvas_daemon::storage::Store::load_from(&home.path)
        .effects
        .presets
        .get(id)
        .cloned();
    (memory, disk)
}

/// #912 (A-085): a whole-detail edit refuses names and preset props with the same status and
/// sentence as `POST /effects/{id}/presets`, and changes nothing when it refuses.
#[tokio::test]
async fn effects_edit_refuses_names_and_values_the_preset_route_refuses() {
    let (router, app, home) = build();
    let path = "/api/v1/effects/aurora";
    let many_keys: serde_json::Map<String, serde_json::Value> =
        (0..65).map(|i| (format!("k{i}"), num(1.0))).collect();
    let cases: Vec<(&str, serde_json::Value, StatusCode, &str)> = vec![
        ("blank name", preset_doc("   ", serde_json::json!({})), StatusCode::UNPROCESSABLE_ENTITY, "a preset needs a name"),
        ("41 characters", preset_doc(&"x".repeat(41), serde_json::json!({})), StatusCode::UNPROCESSABLE_ENTITY, "a preset name is at most 40 characters"),
        ("bidi control", preset_doc("Evil\u{202E}txt", serde_json::json!({})), StatusCode::UNPROCESSABLE_ENTITY, "a preset name has no control, bidirectional or invisible characters"),
        ("tab", preset_doc("Tab\tname", serde_json::json!({})), StatusCode::UNPROCESSABLE_ENTITY, "a preset name has no control, bidirectional or invisible characters"),
        ("built-in clash", preset_doc("ember", serde_json::json!({})), StatusCode::CONFLICT, "ember is already a preset of this effect"),
        ("65 keys", preset_doc("Many", serde_json::Value::Object(many_keys)), StatusCode::UNPROCESSABLE_ENTITY, "a preset holds at most 64 properties"),
        ("9 KB of values", preset_doc("Big", serde_json::json!({ "speed": { "type": "choice", "value": "x".repeat(9000) } })), StatusCode::UNPROCESSABLE_ENTITY, "a preset's values take at most 8192 bytes"),
    ];
    for (label, preset, status, message) in cases {
        let mut body = detail_body(&router, path).await;
        body["user_presets"] = serde_json::json!([preset.clone()]);
        let (got, answer) = send(&router, "PUT", path, body).await;
        assert_eq!(got, status, "{label}: edit: {answer}");
        assert_eq!(answer["message"], message, "{label}: edit sentence");

        let (preset_status, preset_answer) = send(
            &router,
            "POST",
            &format!("{path}/presets"),
            serde_json::json!({ "name": preset["name"], "props": preset["props"] }),
        )
        .await;
        assert_eq!(preset_status, got, "{label}: the preset route agrees on status");
        assert_eq!(preset_answer["message"], answer["message"], "{label}: the preset route agrees on the sentence");

        let (memory, disk) = presets_in_memory_and_disk(&app, &home, "aurora").await;
        assert_eq!(memory, None, "{label}: no preset in memory");
        assert_eq!(disk, None, "{label}: nothing on disk");
    }
}

/// #912 (A-085): a whole-detail edit refuses two names that differ only in case, and more than
/// 100 presets, with the same status and sentence as the preset route.
#[tokio::test]
async fn effects_edit_refuses_case_clashes_and_too_many_presets() {
    let (router, app, home) = build();
    let path = "/api/v1/effects/aurora";
    let make = |name: &str| preset_doc(name, serde_json::json!({ "speed": num(10.0) }));

    let mut body = detail_body(&router, path).await;
    body["user_presets"] = serde_json::json!([make("Storm"), make("storm")]);
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["message"], "storm is already a preset of this effect");
    let (memory, disk) = presets_in_memory_and_disk(&app, &home, "aurora").await;
    assert_eq!(memory, None, "no preset in memory");
    assert_eq!(disk, None, "nothing on disk");

    // The same clash through the preset route: create Storm, then try storm.
    let (status, _) = send(&router, "POST", &format!("{path}/presets"), make("Storm")).await;
    assert_eq!(status, StatusCode::OK);
    let (status, clash) = send(&router, "POST", &format!("{path}/presets"), make("storm")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(clash["message"], answer["message"], "the same sentence as the preset route");

    // A second entry under a name the file already holds, with different values, is refused too.
    let mut body = detail_body(&router, path).await;
    body["user_presets"]
        .as_array_mut()
        .unwrap()
        .push(preset_doc("Storm", serde_json::json!({ "speed": num(20.0) })));
    let (status, dup) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{dup}");
    assert_eq!(dup["message"], "Storm is already a preset of this effect");

    // A new case variant listed before an edit of the stored name.
    let mut body = detail_body(&router, path).await;
    body["user_presets"] =
        serde_json::json!([make("STORM"), preset_doc("Storm", serde_json::json!({ "speed": num(11.0) }))]);
    let (status, variant) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{variant}");
    assert_eq!(variant["message"], "STORM is already a preset of this effect");

    // Fill the list to the cap through the preset route: Storm plus P0..P98 is 100 presets.
    for i in 0..99 {
        let (status, _) = send(&router, "POST", &format!("{path}/presets"), make(&format!("P{i}"))).await;
        assert_eq!(status, StatusCode::OK, "preset {i}");
    }

    // A whole-detail edit with 101 presets is refused with the same sentence as the 101st create.
    let mut list: Vec<serde_json::Value> = (0..100).map(|i| make(&format!("P{i}"))).collect();
    list.push(make("One too many"));
    let mut body = detail_body(&router, path).await;
    body["user_presets"] = serde_json::Value::Array(list);
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["message"], "an effect has at most 100 presets");
    let (status, preset_answer) = send(&router, "POST", &format!("{path}/presets"), make("One too many")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(preset_answer["message"], answer["message"], "the same sentence as the preset route");

    let (memory, disk) = presets_in_memory_and_disk(&app, &home, "aurora").await;
    assert_eq!(memory.as_ref().map(Vec::len), Some(100), "the 100 stored presets stay in memory");
    assert_eq!(disk, memory, "memory and disk agree");
}

/// #912 (A-085): saved starting values and preset values are fitted to the schema, and caps on
/// starting values are refused, just as on `PATCH /effects/{id}/defaults`.
#[tokio::test]
async fn effects_edit_fits_values_and_caps_starting_values() {
    let (router, app, home) = build();
    let path = "/api/v1/effects/aurora";
    let mut body = detail_body(&router, path).await;
    body["props"] = serde_json::json!({ "speed": num(9999.0), "ghost": num(1.0), "bands": { "type": "bool", "value": true } });
    body["user_presets"] = serde_json::json!([preset_doc("Wild", serde_json::json!({ "speed": num(9999.0), "ghost": num(1.0) }))]);
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let detail = detail_body(&router, path).await;
    assert_eq!(detail["props"]["speed"]["value"], 100.0, "starting values are clamped");
    assert!(detail["props"].get("ghost").is_none(), "an unknown key is dropped from starting values");
    assert_eq!(detail["props"]["bands"]["value"], 3.0, "a value of the wrong type is dropped, so the default fills back in");
    let saved = app.store.read().await.effects.saved.get("aurora").cloned().expect("saved values");
    assert!(!saved.contains_key("bands"), "the wrong-typed value is not saved");
    let on_disk = canvas_daemon::storage::Store::load_from(&home.path).effects.saved.get("aurora").cloned();
    assert_eq!(on_disk, Some(saved), "memory and disk agree");
    let props = &detail["user_presets"][0]["props"];
    assert_eq!(props["speed"]["value"], 100.0, "the preset number is clamped");
    assert!(props.get("ghost").is_none(), "an unknown key is dropped from the preset");

    // Starting values over the cap are refused, with the same sentence as the defaults route.
    let many: serde_json::Map<String, serde_json::Value> =
        (0..65).map(|i| (format!("k{i}"), num(1.0))).collect();
    let mut body = detail_body(&router, path).await;
    body["props"] = serde_json::Value::Object(many.clone());
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["message"], "a preset holds at most 64 properties");
    let (status, defaults_answer) = send(&router, "PATCH", &format!("{path}/defaults"), serde_json::Value::Object(many)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(defaults_answer["message"], answer["message"]);
    let after = detail_body(&router, path).await;
    assert_eq!(after["props"]["speed"]["value"], 100.0, "the refusal changed nothing");
    assert_eq!(preset_names(&after), ["Wild"], "the preset is untouched");
}

/// #912 (A-085): the whole-detail edit refuses patterns and stacks like `PATCH /defaults` does.
#[tokio::test]
async fn effects_edit_refuses_patterns_and_stacks() {
    use canvas_proto::color::Rgb8;
    use canvas_proto::pattern::{BuiltOn, Frame, Motion, Pattern};
    use canvas_proto::scene::Arrangement;
    use canvas_proto::stack::{BlendMode, LayerArea, Stack, StackLayer};

    let (router, app, home) = build();
    let pattern = Pattern {
        rev: 0,
        id: "pattern:Probe".into(),
        built_on: BuiltOn { led_count: 1, arrangement: Arrangement::Strip, grid: None, extra: Default::default() },
        frames: vec![Frame { colors: vec![Rgb8::new(1, 2, 3)], hold: 100, transition: None, extra: serde_json::Map::new() }],
        motion: Motion::none(),
        playback: None,
        extra: serde_json::Map::new(),
    };
    app.patterns.put_checked(pattern, None).expect("the pattern saves");
    let stack = Stack {
        rev: 0,
        id: "stack:Probe".into(),
        layers: vec![StackLayer {
            id: "l1".into(),
            name: "Layer 1".into(),
            effect: "solid".into(),
            props: canvas_proto::props::Props::new(),
            area: LayerArea::Canvas,
            blend: BlendMode::Normal,
            opacity: 100,
            visible: true,
            mask: None,
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    app.stacks.put(stack, &canvas_daemon::stacks::KnownEffects::from_user(&app.user_effects))
        .expect("the stack saves");

    for id in ["pattern:Probe", "stack:Probe"] {
        let path = format!("/api/v1/effects/{id}");
        let body = detail_body(&router, &path).await;
        let (status, answer) = send(&router, "PUT", &path, body.clone()).await;
        let (defaults_status, defaults) = send(&router, "PATCH", &format!("{path}/defaults"), serde_json::json!({})).await;
        assert_eq!(status, defaults_status, "{id}: the same status as the defaults route");
        assert_eq!(answer["message"], defaults["message"], "{id}: the same sentence as the defaults route");
        let before = detail_body(&router, &path).await;
        let after = detail_body(&router, &path).await;
        assert_eq!(after, before, "{id}: nothing changed");
    }
    assert_eq!(presets_in_memory_and_disk(&app, &home, "aurora").await, (None, None));
}

/// #912 (A-085): a saved list that already breaks a rule stays editable: only what the request
/// adds or changes is checked, so `effects show --json` followed by `effects edit --from` works.
#[tokio::test]
async fn effects_edit_keeps_saved_rule_breaking_presets_editable() {
    let (router, app, home) = build();
    let path = "/api/v1/effects/aurora";
    let make = |name: &str, speed: f64| canvas_proto::props::Preset {
        name: name.to_string(),
        props: serde_json::from_value(serde_json::json!({ "speed": num(speed) })).expect("props"),
        extra: Default::default(),
    };
    let long = "L".repeat(41);
    let mut legacy: Vec<canvas_proto::props::Preset> =
        (0..100).map(|i| make(&format!("P{i}"), i as f64)).collect();
    legacy.push(make("Night", 10.0));
    legacy.push(make("night", 20.0));
    legacy.push(make(&long, 30.0));
    {
        let mut store = app.store.write().await;
        store.effects.presets.insert("aurora".into(), legacy);
        std::fs::write(home.path.join("effects.json"), serde_json::to_vec(&store.effects.clone()).expect("json"))
            .expect("the legacy file is written");
    }

    // A plain round trip of the saved detail is accepted, with every legacy entry intact.
    let body = detail_body(&router, path).await;
    assert_eq!(body["user_presets"].as_array().unwrap().len(), 103);
    let (status, answer) = send(&router, "PUT", path, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "round trip of the legacy file: {answer}");
    let (in_memory, on_disk) = presets_in_memory_and_disk(&app, &home, "aurora").await;
    assert_eq!(in_memory.as_ref().map(Vec::len), Some(103));
    assert_eq!(on_disk, in_memory, "memory and disk agree");

    // Editing the values of a case-variant, the long name or an over-limit entry is still allowed.
    let mut edited = body.clone();
    let list = edited["user_presets"].as_array_mut().unwrap();
    list[100]["props"]["speed"]["value"] = serde_json::json!(11.0);
    list[101]["props"]["speed"]["value"] = serde_json::json!(21.0);
    list[102]["props"]["speed"]["value"] = serde_json::json!(31.0);
    let (status, answer) = send(&router, "PUT", path, edited).await;
    assert_eq!(status, StatusCode::OK, "editing legacy entries' values: {answer}");
    let after = detail_body(&router, path).await;
    assert_eq!(after["user_presets"][100]["name"], "Night");
    assert_eq!(after["user_presets"][100]["props"]["speed"]["value"], 11.0);
    assert_eq!(after["user_presets"][101]["name"], "night");
    assert_eq!(after["user_presets"][101]["props"]["speed"]["value"], 21.0);
    assert_eq!(after["user_presets"][102]["name"], long);
    assert_eq!(after["user_presets"][102]["props"]["speed"]["value"], 31.0);
    let (in_memory, on_disk) = presets_in_memory_and_disk(&app, &home, "aurora").await;
    assert_eq!(in_memory.as_ref().map(Vec::len), Some(103));
    assert_eq!(on_disk, in_memory, "memory and disk agree");

    // What this request adds is still checked: a third case variant and a 104th preset are refused.
    let mut extra_case = body.clone();
    extra_case["user_presets"][0] = preset_doc("NIGHT", serde_json::json!({}));
    let (status, answer) = send(&router, "PUT", path, extra_case).await;
    assert_eq!(status, StatusCode::CONFLICT, "a new case variant: {answer}");
    assert_eq!(answer["message"], "NIGHT is already a preset of this effect");
    let mut extra_count = body.clone();
    extra_count["user_presets"].as_array_mut().unwrap().push(preset_doc("Fresh", serde_json::json!({})));
    let (status, answer) = send(&router, "PUT", path, extra_count).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "104 presets: {answer}");
    assert_eq!(answer["message"], "an effect has at most 100 presets");
    let (in_memory, on_disk) = presets_in_memory_and_disk(&app, &home, "aurora").await;
    assert_eq!(in_memory.as_ref().map(Vec::len), Some(103), "the refusals changed nothing");
    assert_eq!(on_disk, in_memory, "memory and disk agree");
}

/// #912 round 2 (A-085): deleting one member of a stored three-entry case group while
/// editing another is allowed: nothing is added, so nothing takes the clash check.
#[tokio::test]
async fn effects_edit_deleting_one_case_variant_while_editing_another() {
    let (router, app, home) = build();
    let path = "/api/v1/effects/aurora";
    let make = |name: &str, speed: f64| canvas_proto::props::Preset {
        name: name.to_string(),
        props: serde_json::from_value(serde_json::json!({ "speed": num(speed) })).expect("props"),
        extra: Default::default(),
    };
    {
        let mut store = app.store.write().await;
        store.effects.presets.insert(
            "aurora".into(),
            vec![make("Mine", 10.0), make("mine", 20.0), make("MINE", 30.0)],
        );
        std::fs::write(home.path.join("effects.json"), serde_json::to_vec(&store.effects.clone()).expect("json"))
            .expect("the legacy file is written");
    }

    let mut body = detail_body(&router, path).await;
    let list = body["user_presets"].as_array_mut().unwrap();
    list.remove(2);
    list[0]["props"]["speed"]["value"] = serde_json::json!(11.0);
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::OK, "delete one variant and edit another: {answer}");

    let after = detail_body(&router, path).await;
    assert_eq!(preset_names(&after), ["Mine", "mine"]);
    assert_eq!(after["user_presets"][0]["props"]["speed"]["value"], 11.0);
    assert_eq!(after["user_presets"][1]["props"]["speed"]["value"], 20.0);
    let (in_memory, on_disk) = presets_in_memory_and_disk(&app, &home, "aurora").await;
    assert_eq!(on_disk, in_memory, "memory and disk agree");
}

/// An app whose user effect `html:fancy` has either 65 number properties or one choice
/// property whose default is over 8 KB, so a test can round-trip a document `GET` prints
/// for a schema wider than the preset caps.
fn build_with_wide_effect(big_default: bool) -> (axum::Router, Arc<App>, TempHome) {
    use canvas_proto::props::{PropKind, PropertyDef};
    let home = TempHome::new();
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    let fake: canvas_daemon::user_effects::Builder = Arc::new(move |id: &str, _source: &str| {
        let mut effect = common::FakeEffect::new(id);
        effect.schema.properties = if big_default {
            let big = "x".repeat(9000);
            vec![PropertyDef {
                key: "label".to_string(),
                label: "Label".to_string(),
                kind: PropKind::Choice { options: vec![big.clone()], default: big },
            }]
        } else {
            (0..65)
                .map(|i| PropertyDef {
                    key: format!("k{i}"),
                    label: format!("K{i}"),
                    kind: PropKind::Number { min: 0.0, max: 10.0, step: 1.0, default: 1.0 },
                })
                .collect()
        };
        Ok(Box::new(effect) as Box<dyn canvas_proto::traits::Effect>)
    });
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::new(fake));
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    std::fs::write(folder.join("fancy.html"), "wide").expect("the effect file is written");
    app.user_effects.rescan(&folder);
    app.effects_dir = folder;
    let app = Arc::new(app);
    (api::router(app.clone()), app, home)
}

/// #912 round 2 (A-085): the unchanged document of an effect with 65 properties saves
/// back. `GET` fills every default in, so the caps must not count what the caller
/// never set.
#[tokio::test]
async fn effects_edit_round_trips_a_document_with_65_properties() {
    let (router, app, home) = build_with_wide_effect(false);
    let path = "/api/v1/effects/html:fancy";
    let body = detail_body(&router, path).await;
    assert_eq!(body["props"].as_object().unwrap().len(), 65);
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::OK, "round trip of the 65-property document: {answer}");
    let saved = app.store.read().await.effects.saved.get("html:fancy").cloned().expect("saved values");
    assert_eq!(saved.len(), 65);
    let on_disk = canvas_daemon::storage::Store::load_from(&home.path).effects.saved.get("html:fancy").cloned();
    assert_eq!(on_disk, Some(saved), "memory and disk agree");
}

/// #912 round 2 (A-085): the unchanged document of an effect whose one default is over
/// 8 KB saves back, for the same reason.
#[tokio::test]
async fn effects_edit_round_trips_a_default_over_the_byte_cap() {
    let (router, _app, _home) = build_with_wide_effect(true);
    let path = "/api/v1/effects/html:fancy";
    let body = detail_body(&router, path).await;
    assert_eq!(body["props"]["label"]["value"].as_str().unwrap().len(), 9000);
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::OK, "round trip of the over-cap default: {answer}");
    let after = detail_body(&router, path).await;
    assert_eq!(after["props"]["label"]["value"].as_str().unwrap().len(), 9000);
}

/// #912 round 2 (A-085): a saved starting value the schema no longer knows survives an
/// unchanged round trip, as it did on main.
#[tokio::test]
async fn effects_edit_keeps_a_saved_value_the_schema_no_longer_knows() {
    let (router, app, home) = build();
    let path = "/api/v1/effects/aurora";
    {
        let mut store = app.store.write().await;
        store
            .effects
            .saved
            .insert("aurora".into(), serde_json::from_value(serde_json::json!({ "retired": num(7.0) })).expect("props"));
        std::fs::write(home.path.join("effects.json"), serde_json::to_vec(&store.effects.clone()).expect("json"))
            .expect("the legacy file is written");
    }
    let body = detail_body(&router, path).await;
    assert_eq!(body["props"]["retired"]["value"], 7.0);
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::OK, "round trip with a retired key: {answer}");
    let saved = app.store.read().await.effects.saved.get("aurora").cloned().expect("saved values");
    assert_eq!(saved.get("retired"), Some(&serde_json::from_value(num(7.0)).expect("value")), "the retired key stays saved");
    let on_disk = canvas_daemon::storage::Store::load_from(&home.path).effects.saved.get("aurora").cloned();
    assert_eq!(on_disk, Some(saved), "memory and disk agree");
}

/// #912 round 2 (A-085): hand-adding 65 properties the document did not print is still
/// refused with the caps sentence, and changes nothing.
#[tokio::test]
async fn effects_edit_still_refuses_65_hand_added_properties() {
    let (router, app, home) = build();
    let path = "/api/v1/effects/aurora";
    let mut body = detail_body(&router, path).await;
    let props = body["props"].as_object_mut().unwrap();
    for i in 0..65 {
        props.insert(format!("k{i}"), num(1.0));
    }
    let (status, answer) = send(&router, "PUT", path, body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["message"], "a preset holds at most 64 properties");
    assert!(!app.store.read().await.effects.saved.contains_key("aurora"), "nothing saved in memory");
    assert!(!canvas_daemon::storage::Store::load_from(&home.path).effects.saved.contains_key("aurora"), "nothing saved on disk");
}


// ---- Issue #1103: a config.toml from a newer version ----

fn home_with_newer_config() -> (TempHome, canvas_daemon::storage::Store) {
    let home = TempHome::new();
    std::fs::write(home.path.join(canvas_proto::config::CONFIG_FILE), "schema_version = 99\n").unwrap();
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    (home, store)
}

#[tokio::test]
async fn an_export_refused_for_a_newer_file_says_to_update_not_to_restart() {
    let (home, store) = home_with_newer_config();
    let (router, _app, _home, _service) =
        build_with_model_service_in(home, store, ConfigAnswer::Config, std::time::Duration::from_secs(5));
    let response = router.oneshot(request("GET", routes::CONFIG_EXPORT)).await.expect("the router answers");
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let message = json(response).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("Update canvas-rgb"), "{message}");
    assert!(!message.contains("estart"), "{message}");
}

#[tokio::test]
async fn a_newer_config_file_leaves_the_services_boot_color_alone() {
    let (home, store) = home_with_newer_config();
    let (_router, app, _home, service) =
        build_with_model_service_in(home, store, ConfigAnswer::Config, std::time::Duration::from_secs(5));
    let color = Some(boot_colour(0x1b, 0x2c, 0x3d));
    service.config.lock().unwrap().boot_color = color;
    canvas_daemon::pipe_client::apply_hello(
        &app,
        canvas_proto::api::SafeStartMode::Normal,
        canvas_proto::api::LastExit::Unknown,
        None,
    )
    .await;
    assert!(!wait_until(|| pushes_since(&service, 0) > 0).await, "the fan config was pushed");
    assert_eq!(service.config.lock().unwrap().boot_color, color);
}

#[test]
fn a_newer_fans_file_is_told_as_a_note_that_returns_when_the_file_changes() {
    let notes = |name: &str, stamp: &str| {
        let mut value = serde_json::to_value(fans_with_hot()).unwrap();
        value["newer_files"] = serde_json::json!({ name: stamp });
        let status: canvas_proto::fans::FansStatus = serde_json::from_value(value).unwrap();
        canvas_daemon::faults::build(canvas_proto::api::LinkState::Connected, Some(&status), &[])
    };
    for name in ["fans.toml", "chip.toml"] {
        let first = notes(name, "1");
        let note = first.iter().find(|n| n.affected.contains(name)).unwrap_or_else(|| panic!("{name}: {first:?}"));
        assert!(notes(name, "2").iter().all(|n| n.key != note.key), "{name}: a dismissed note must not hide a later one");
    }
}
