//! The effects CLI commands against the real daemon router on the in-test fakes.

use crate::common;

use axum::body::Body;
use axum::http::Request;
use canvas_daemon::api;
use canvas_daemon::cli::{
    self, Api, CliError, DraftSetArgs, EffectDefaultsArgs, EffectEditArgs, EffectFavoriteArgs,
    EffectPreviewArgs, EffectShowArgs, EffectThumbnailArgs, Output, Switch,
};
use canvas_daemon::state::App;
use common::{FakeAdapter, FakeEngine};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A moving effect with one number property.
const MOVING: &str = r##"<head>
  <title>Ink</title>
  <meta property="speed" label="Speed" type="number" min="0" max="10" step="1" default="5" />
</head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#101020";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#ff6600";
    ctx.fillRect(x, 40, 40, 40);
    x = (x + 4) % 280;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// A temporary folder removed when it is dropped.
struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-effects-cli-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp folder is created");
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// The CLI's [`Api`] over the real router: every call is one request the router handles, so
/// nothing listens on a port and no token file is read.
struct RouterApi {
    router: axum::Router,
}

impl RouterApi {
    fn send(&self, method: &str, path: &str, body: Option<&str>) -> Result<(u16, Vec<u8>), CliError> {
        let router = self.router.clone();
        let builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:9430")
            .header("authorization", format!("Bearer {TOKEN}"));
        let request = match body {
            Some(text) => builder
                .header("content-type", "application/json")
                .body(Body::from(text.to_string()))
                .expect("the request builds"),
            None => builder.body(Body::empty()).expect("the request builds"),
        };
        let (status, bytes) = tokio::task::block_in_place(|| {
            let handle = tokio::runtime::Handle::current();
            handle.block_on(async move {
                let response = router.oneshot(request).await.expect("the router answers");
                let status = response.status().as_u16();
                let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024)
                    .await
                    .expect("the body is bounded")
                    .to_vec();
                (status, bytes)
            })
        });
        Ok((status, bytes))
    }
}

impl Api for RouterApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        let (status, bytes) = self.send(method, path, body)?;
        if status >= 400 {
            let body = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
            let message = body
                .as_ref()
                .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_string))
                .unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned());
            return Err(CliError::Api { status, message, body });
        }
        if bytes.is_empty() {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_slice(&bytes).or_else(|_| {
            Ok(serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        })
    }

    fn bytes(&self, path: &str) -> Result<Vec<u8>, CliError> {
        let (status, bytes) = self.send("GET", path, None)?;
        if status >= 400 {
            let body = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
            let message = body
                .as_ref()
                .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_string))
                .unwrap_or_else(|| String::from_utf8_lossy(&bytes).into_owned());
            return Err(CliError::Api { status, message, body });
        }
        Ok(bytes)
    }
}

fn text_of(output: Output) -> String {
    match output {
        Output::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

/// Builds the real daemon state and router from the fakes and a temporary home, with one user
/// effect and one scene on the lights.
async fn build() -> (axum::Router, TempHome, PathBuf, PathBuf) {
    let home = TempHome::new();
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    let html = folder.join("Ink.html");
    std::fs::write(&html, MOVING).expect("the effect file is written");
    let store = canvas_daemon::storage::Store::at(&home.path);
    let mut store = store;
    let (lights, scenes) = common::a_scene("solid", &canvas_proto::props::Props::new());
    store.lights = lights;
    store.scenes = scenes;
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
    app.effects_dir = folder.clone();
    app.user_effects.rescan(&folder);
    let app = Arc::new(app);
    canvas_daemon::scenes::apply_active(&app, false).await;
    (api::router(app), home, folder, html)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_effects_commands_work_against_the_real_router() {
    let (router, home, _folder, html_file) = build().await;
    let api = RouterApi { router };

    // Show: the user effect is there with its default values.
    let show = cli::effects_show(&api, &EffectShowArgs { effect: "html:Ink".into() }, false)
        .expect("show answers");
    let text = text_of(show);
    assert!(text.contains("id          html:Ink"), "{text}");
    assert!(text.contains("name        Ink"), "{text}");
    assert!(text.contains("favorite    no"), "{text}");
    assert!(text.contains("props       speed=5"), "{text}");

    // Defaults and favorite change what the daemon answers next.
    let output = cli::effects_defaults(
        &api,
        &EffectDefaultsArgs { effect: "html:Ink".into(), props: vec!["speed=7".into()] },
        false,
    )
    .expect("defaults are saved");
    assert_eq!(text_of(output), "set starting values of html:Ink\n");
    let output = cli::effects_favorite(
        &api,
        &EffectFavoriteArgs { effect: "html:Ink".into(), state: Switch::On },
        false,
    )
    .expect("favorite is saved");
    assert_eq!(text_of(output), "marked html:Ink as a favorite\n");
    let output = cli::effects_show(&api, &EffectShowArgs { effect: "html:Ink".into() }, false).unwrap();
    let text = text_of(output);
    assert!(text.contains("favorite    yes"), "{text}");
    assert!(text.contains("props       speed=7"), "{text}");

    // Edit replaces the saved values, presets and favourite from the show --json document.
    let mut document = match cli::effects_show(&api, &EffectShowArgs { effect: "html:Ink".into() }, true).unwrap() {
        Output::Json(value) => value,
        other => panic!("{other:?}"),
    };
    document["props"]["speed"] = serde_json::json!({ "type": "number", "value": 2.0 });
    document["favorite"] = serde_json::json!(false);
    let edit_file = home.path.join("edit.json");
    std::fs::write(&edit_file, document.to_string()).unwrap();
    let output = cli::effects_edit(
        &api,
        &EffectEditArgs { effect: "html:Ink".into(), from: edit_file.to_string_lossy().into_owned() },
        false,
    )
    .expect("edit saves");
    assert_eq!(text_of(output), "saved html:Ink\n");
    let text = text_of(cli::effects_show(&api, &EffectShowArgs { effect: "html:Ink".into() }, false).unwrap());
    assert!(text.contains("favorite    no"), "{text}");
    assert!(text.contains("props       speed=2"), "{text}");

    // Thumbnail: the daemon's binary tile is written as a GIF.
    let gif = home.path.join("ink.gif");
    let output = cli::effects_thumbnail(
        &api,
        &EffectThumbnailArgs { effect: "html:Ink".into(), out: gif.to_string_lossy().into_owned() },
        false,
    )
    .expect("thumbnail writes");
    assert!(text_of(output).contains("(GIF)"));
    assert!(std::fs::read(&gif).expect("the GIF exists").starts_with(b"GIF8"));

    // Preview: headless render with a prop, written as a contact sheet PNG.
    let png = home.path.join("ink.png");
    let output = cli::effects_preview(
        &api,
        &EffectPreviewArgs {
            file: html_file.to_string_lossy().into_owned(),
            props: vec!["speed=3".into()],
            out: Some(png.to_string_lossy().into_owned()),
        },
        false,
    )
    .expect("preview writes");
    let text = text_of(output);
    assert!(text.contains("name        Ink"), "{text}");
    assert!(text.contains("thumbnail   "), "{text}");
    assert!(std::fs::read(&png).expect("the PNG exists").starts_with(b"\x89PNG\r\n\x1a\n"));

    // Draft: set plays on the lights, show sees it, clear ends it.
    let output = cli::draft_set(
        &api,
        &DraftSetArgs {
            html: Some(html_file.to_string_lossy().into_owned()),
            stack: None,
            pattern: None,
            props: vec!["speed=8".into()],
        },
        false,
    )
    .expect("draft set answers");
    let text = text_of(output);
    assert!(text.contains("on the lights for up to 15 s"), "{text}");
    assert!(text.contains("draft clear"), "{text}");
    let text = text_of(cli::draft_show(&api, false).expect("draft show answers"));
    assert!(text.contains("id          draft:"), "{text}");
    assert!(text.contains("props       speed=8"), "{text}");
    let output = cli::draft_clear(&api, None, false).expect("draft clear answers");
    assert_eq!(text_of(output), "draft cleared\n");
    let text = text_of(cli::draft_show(&api, false).expect("draft show answers"));
    assert_eq!(text, "no draft on the lights\n");
}
