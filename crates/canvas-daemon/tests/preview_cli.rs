//! `canvas-rgb preview ...` against the daemon's own router on its fakes (#831).
//!
//! The router listens on a loopback port 0 and the engine is the recording fake, which this test
//! feeds pictures. No device, and no port 9430: the `Host` header is rewritten to the daemon's
//! own on the way in, so the guard sees what it sees in the app.

use crate::common;

use axum::body::Body;
use axum::http::{header, HeaderValue, Request};
use canvas_daemon::api;
use canvas_daemon::cli::{
    preview_effect, preview_group, preview_lights, Api, CliError, Output, PreviewEffectArgs, PreviewEndpoint,
    PreviewGroupArgs, PreviewLightsArgs,
};
use canvas_daemon::state::App;
use canvas_proto::scene::{Group, GroupMode, Plays, Scene, ScenesFile, SCENES_SCHEMA};
use common::{FakeAdapter, FakeEngine};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const HOST: &str = "127.0.0.1:9430";

struct Endpoint {
    base: String,
    token: &'static str,
    limit: Duration,
    router: axum::Router,
    runtime: tokio::runtime::Handle,
}

impl Api for Endpoint {
    fn call(&self, method: &str, path: &str, _body: Option<&str>) -> Result<serde_json::Value, CliError> {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .body(Body::empty())
            .unwrap();
        self.runtime.block_on(async {
            let response = self.router.clone().oneshot(request).await.unwrap();
            assert!(response.status().is_success(), "{method} {path}: {}", response.status());
            let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
            Ok(serde_json::from_slice(&body).unwrap())
        })
    }
}

impl PreviewEndpoint for Endpoint {
    fn endpoint(&self) -> Result<(&str, &str), CliError> {
        Ok((&self.base, self.token))
    }

    fn frame_limit(&self) -> Duration {
        self.limit
    }
}

struct Rig {
    engine: Arc<FakeEngine>,
    base: String,
    router: axum::Router,
    home: std::path::PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

impl Rig {
    fn endpoint(&self, token: &'static str, limit: Duration) -> Endpoint {
        Endpoint {
            base: self.base.clone(),
            token,
            limit,
            router: self.router.clone(),
            runtime: tokio::runtime::Handle::current(),
        }
    }
}

/// The daemon around the recording engine, with an active scene of one group, `left`, named Desk.
async fn rig(name: &str) -> Rig {
    let home = std::env::temp_dir().join(format!("canvas-rgb-preview-route-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        canvas_daemon::storage::Store::at(&home),
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    app.store.write().await.scenes = ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "main".into(),
        scenes: vec![Scene {
            id: "main".into(),
            name: "Main".into(),
            rev: 1,
            groups: vec![Group {
                id: "left".into(),
                name: "Desk".into(),
                members: Vec::new(),
                plays: Plays::Off,
                mode: GroupMode::FlowAcross,
                brightness: 100,
                sequence: None,
                extra: Default::default(),
            }],
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    let router = api::router(app);
    let served = router.clone().layer(axum::middleware::map_request(|mut request: axum::extract::Request| async {
        request.headers_mut().insert(header::HOST, HeaderValue::from_static(HOST));
        request
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, served).await });
    Rig { engine, base, router, home }
}

/// Runs a command on a blocking thread, submitting a picture to whichever sink the route set,
/// until the command ends.
async fn fed(
    engine: Arc<FakeEngine>,
    command: impl FnOnce() -> Result<Output, CliError> + Send + 'static,
) -> Result<Output, CliError> {
    let running = tokio::task::spawn_blocking(command);
    while !running.is_finished() {
        let sinks = [engine.preview.lock().unwrap().clone(), engine.group_preview_sink.lock().unwrap().clone()];
        for sink in sinks.into_iter().flatten() {
            sink.submit(2, 2, vec![5; 12]);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    running.await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn effect_and_group_read_the_routes_pictures() {
    let rig = rig("pictures").await;
    for group in [false, true] {
        let out = rig.home.join(if group { "group" } else { "effect" }).to_string_lossy().into_owned();
        let endpoint = rig.endpoint(TOKEN, Duration::from_secs(20));
        let output = fed(rig.engine.clone(), move || {
            if group {
                preview_group(&endpoint, &PreviewGroupArgs { group: "desk".into(), frames: 2, out }, true)
            } else {
                preview_effect(&endpoint, &PreviewEffectArgs { frames: 2, out, stack: false }, true)
            }
        })
        .await
        .unwrap();
        let Output::Json(json) = output else { panic!("JSON") };
        assert_eq!(json["files"].as_array().map(Vec::len), Some(2), "{json}");
        assert_eq!((json["files"][1]["width"].as_u64(), json["files"][1]["height"].as_u64()), (Some(2), Some(2)));
    }
    let calls = rig.engine.group_preview_calls();
    assert_eq!(calls.first(), Some(&(Some("left".to_string()), true)), "{calls:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_routes_refusals_and_index_reach_the_command() {
    let rig = rig("refusals").await;
    let wrong = rig.endpoint("not-the-token", Duration::from_secs(20));
    let unknown = rig.endpoint(TOKEN, Duration::from_secs(20));
    let quiet = rig.endpoint(TOKEN, Duration::from_secs(1));
    let out = rig.home.join("none").to_string_lossy().into_owned();
    tokio::task::spawn_blocking(move || {
        let lights = PreviewLightsArgs { frames: 1 };
        let error = preview_lights(&wrong, &lights, false).unwrap_err();
        assert_eq!(error.to_string(), "the API returned 401: the API token is not valid");
        assert_eq!(error.json_body().and_then(|b| b["error"].as_str()), Some("unauthorized"));

        let args = PreviewGroupArgs { group: "nowhere".into(), frames: 1, out };
        let error = preview_group(&unknown, &args, false).unwrap_err();
        assert_eq!(error.to_string(), "the API returned 404: the active scene has no group \"nowhere\"");

        // The index arrives, and the fake engine sends no frame.
        let error = preview_lights(&quiet, &lights, false).unwrap_err();
        assert!(error.to_string().contains("sent nothing within 1 s (after 0 of 1 frames)"), "{error}");
        assert_eq!(error.exit_code(), 2);
    })
    .await
    .unwrap();
}
