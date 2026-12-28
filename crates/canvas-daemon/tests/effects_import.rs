//! The effect import and delete routes.
//!
//! Every test runs against a temporary effects folder, so nothing is written to the
//! owner's real one.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_proto::api::routes;
use canvas_proto::props::Props;
use common::{FakeAdapter, FakeEngine};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

/// The token the tests use.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A valid effect: it parses, it draws, and it moves.
const VALID: &str = r##"<head>
  <title>Spark</title>
  <meta description="A test effect." />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="10" />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("stage");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#101020";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#ffcc00";
    ctx.fillRect(x, 40, 30, 30);
    x = (x + 3) % 300;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// A file with no script: the parser refuses it.
const NO_SCRIPT: &str = "<head><title>Empty</title></head><body></body>";

/// A temporary directory that is removed when it is dropped.
struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-import-{}-{:?}",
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
fn build() -> (axum::Router, Arc<App>, TempHome, PathBuf) {
    build_with(None)
}

/// Like [`build`], with the library's builder replaced: the seam that lets a test say which
/// of the builder's calls run out of time.
fn build_with(
    builder: Option<canvas_daemon::user_effects::Builder>,
) -> (axum::Router, Arc<App>, TempHome, PathBuf) {
    let home = TempHome::new();
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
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
    // The import writes into this folder, never into the owner's.
    app.effects_dir = folder.clone();
    if let Some(builder) = builder {
        app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock(builder, &[]));
    }
    let app = Arc::new(app);
    (api::router(app.clone()), app, home, folder)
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

/// The import body.
fn import_body(file_name: &str, html: &str, replace: bool) -> String {
    serde_json::json!({ "file_name": file_name, "html": html, "replace": replace }).to_string()
}

/// The ids in the effects list.
async fn effect_ids(router: &axum::Router) -> Vec<String> {
    let response = router
        .clone()
        .oneshot(request("GET", routes::EFFECTS))
        .await
        .expect("the router answers");
    let body = json(response).await;
    body.get("effects")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|e| e.get("id").and_then(|v| v.as_str()).map(str::to_string))
        .collect()
}

/// The files that did not load, with the reason.
async fn failed_effects(router: &axum::Router) -> Vec<(String, String)> {
    let response = router
        .clone()
        .oneshot(request("GET", routes::EFFECTS))
        .await
        .expect("the router answers");
    let body = json(response).await;
    body.get("failed")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            let file = e.get("file")?.as_str()?.to_string();
            let error = e.get("error")?.as_str()?.to_string();
            Some((file, error))
        })
        .collect()
}

#[tokio::test]
async fn an_imported_effect_lands_in_the_folder_and_in_the_library() {
    let (router, app, _home, folder) = build();

    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("spark.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    let effect = body.get("effect").expect("the effect");
    assert_eq!(effect.get("id").and_then(|v| v.as_str()), Some("html:spark"));
    assert_eq!(effect.get("name").and_then(|v| v.as_str()), Some("Spark"));
    assert_eq!(body.get("replaced").and_then(|v| v.as_bool()), Some(false));

    // The file is in the folder, with the contents that were sent.
    let written = std::fs::read_to_string(folder.join("spark.html")).expect("the file is there");
    assert_eq!(written, VALID);

    // And the effect is in the library.
    assert!(effect_ids(&router).await.contains(&"html:spark".to_string()));

    // And it runs: the library builds it from the file it wrote, and its setup runs without
    // a load timeout.
    let mut built = canvas_daemon::create_effect(
        &app.user_effects,
        &app.stacks,
        &app.patterns,
        "html:spark",
        None,
    )
    .expect("the imported effect builds");
    built.init(&Props::new());
    assert_eq!(built.schema().id, "html:spark");
}

/// #681: the import route writes one file, the effect, and never `effects.json`. There is no
/// file-then-favourite pair on this path to make a set. This pins that: if an import ever starts
/// writing the favourite, it meets this test as a failed request and has to write both as one
/// set.
#[tokio::test]
async fn an_import_writes_only_the_effect_file_and_never_effects_json() {
    let (router, _app, home, folder) = build();
    let effects_path = home.path.join(canvas_proto::config::EFFECTS_FILE);
    assert!(!effects_path.exists(), "the store starts with no effects.json on disk");
    let gate = canvas_daemon::storage::write_gate_in(&home.path);
    gate.fail_write_of(effects_path.clone());

    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("spark.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(folder.join("spark.html").exists(), "the effect file is written");
    assert!(
        !effects_path.exists(),
        "the import wrote effects.json; a favourite must land with the file as one set"
    );
    // The armed failure is still there: spend it here so it cannot meet a later write in a test
    // that reuses this folder.
    let _ = canvas_daemon::storage::write_atomic(&effects_path, b"{}");
}

#[tokio::test]
async fn a_file_name_with_a_separator_is_refused() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("sub/spark.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!folder.join("sub").exists(), "nothing is written");
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_file_name_without_the_html_suffix_is_refused() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("spark.txt", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_file_name_with_two_dots_is_refused() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("..spark.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_reserved_windows_name_is_refused() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("con.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_file_name_that_would_carry_a_built_in_id_is_refused() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("solid.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_file_that_is_too_big_is_refused() {
    let (router, _app, _home, folder) = build();
    let big = "x".repeat(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES + 1);
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("big.html", &big, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_file_that_does_not_parse_is_refused_and_nothing_is_written() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("broken.html", NO_SCRIPT, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    assert!(message.contains("parse:"), "the parser's message is kept: {message}");
    // Nothing was written.
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
    assert!(!effect_ids(&router).await.contains(&"html:broken".to_string()));
}

#[tokio::test]
async fn a_clash_without_replace_is_a_conflict() {
    let (router, _app, _home, folder) = build();
    let body = import_body("spark.html", VALID, false);
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::EFFECTS_IMPORT, &body))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::EFFECTS_IMPORT, &body))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    // The file that is there is the first one.
    let written = std::fs::read_to_string(folder.join("spark.html")).expect("the file is there");
    assert_eq!(written, VALID);
}

#[tokio::test]
async fn a_clash_with_replace_overwrites_the_file() {
    let (router, _app, _home, folder) = build();
    let body = import_body("spark.html", VALID, false);
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::EFFECTS_IMPORT, &body))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let other = VALID.replace("Spark", "Spark Two");
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("spark.html", &other, true),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body.get("replaced").and_then(|v| v.as_bool()), Some(true));
    let written = std::fs::read_to_string(folder.join("spark.html")).expect("the file is there");
    assert_eq!(written, other);
    // The library has the new name.
    let ids = effect_ids(&router).await;
    assert!(ids.contains(&"html:spark".to_string()));
}

#[tokio::test]
async fn a_broken_file_in_the_folder_is_reported_in_the_failed_list() {
    let (router, app, _home, folder) = build();
    std::fs::write(folder.join("broken.html"), NO_SCRIPT).expect("the file is written");
    app.user_effects.rescan(&folder);

    let response = router
        .clone()
        .oneshot(request("GET", routes::EFFECTS))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    let failed = body.get("failed").and_then(|v| v.as_array()).expect("the failed list");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].get("file").and_then(|v| v.as_str()), Some("broken.html"));
    let error = failed[0].get("error").and_then(|v| v.as_str()).unwrap_or("");
    assert!(error.contains("parse:"), "the parser's message is kept: {error}");
}

#[tokio::test]
async fn a_user_effect_can_be_deleted() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("spark.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    let response = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/html:spark"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    // The file is gone and the effect has left the library.
    assert!(!folder.join("spark.html").exists());
    assert!(!effect_ids(&router).await.contains(&"html:spark".to_string()));
}

#[tokio::test]
async fn a_built_in_effect_cannot_be_deleted() {
    let (router, _app, _home, _folder) = build();
    let response = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/solid"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // The built-in is still there.
    assert!(effect_ids(&router).await.contains(&"solid".to_string()));
}

#[tokio::test]
async fn deleting_an_effect_that_is_not_there_is_not_found() {
    let (router, _app, _home, _folder) = build();
    let response = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/html:missing"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_reserved_name_is_refused_whatever_comes_after_the_first_dot() {
    let (router, _app, _home, folder) = build();
    // Windows reserves the name with any extension, so the part before the first dot
    // is what counts.
    for name in ["con.x.html", "nul.a.html", "COM1.foo.html"] {
        let response = router
            .clone()
            .oneshot(request_with_body(
                "POST",
                routes::EFFECTS_IMPORT,
                &import_body(name, VALID, false),
            ))
            .await
            .expect("the router answers");
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name} must be refused"
        );
    }
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

/// A file whose script never ends. It does not fit the normal load budget or the import's
/// longer one.
const RUNAWAY: &str =
    "<html><head><title>Loop</title></head><body></body><script>while (true) {}</script></html>";

/// A script that does not finish loading inside the import's longer load is refused, and
/// nothing is written: saving it would only buy the same load again on every retry (#75).
#[tokio::test]
async fn an_effect_whose_script_never_ends_is_refused_and_nothing_is_saved() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("loop.html", RUNAWAY, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    assert!(
        message.contains("did not finish loading within 10 s")
            && message.contains("nothing was saved")
            && !message.contains("timeout:"),
        "the answer says what happened in plain words: {message}"
    );
    // Nothing was written, and the file is not waiting to be retried.
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
    assert!(!effect_ids(&router).await.contains(&"html:loop".to_string()));
    assert!(
        failed_effects(&router).await.is_empty(),
        "a refused import leaves nothing to retry: {:?}",
        failed_effects(&router).await
    );
}

#[tokio::test]
async fn an_oversized_effect_is_refused_with_the_api_error_shape() {
    let (router, _app, _home, folder) = build();
    let big = "x".repeat(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES + 1);
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("big.html", &big, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // The answer is the API's own error shape.
    let body = json(response).await;
    assert_eq!(
        body.get("error").and_then(|v| v.as_str()),
        Some(canvas_proto::api::error_codes::VALIDATION)
    );
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    assert!(message.contains("the limit is"), "the message names the limit: {message}");
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_body_over_the_limit_is_refused_with_the_api_error_shape() {
    let (router, _app, _home, folder) = build();
    // The body is over the route's limit, so it is refused before it is read.
    let huge = "x".repeat(canvas_daemon::api::effects::IMPORT_BODY_LIMIT + 1024);
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("huge.html", &huge, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    // The answer is the API's own error shape, not axum's plain text.
    let body = json(response).await;
    assert!(
        body.get("error").and_then(|v| v.as_str()).is_some(),
        "the answer has the API's error shape: {body}"
    );
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    assert!(
        message.contains("over the limit"),
        "the message says the body is too big: {message}"
    );
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 0);
}

#[tokio::test]
async fn a_clash_is_found_without_regard_to_case() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("Foo.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body.get("effect").and_then(|e| e.get("id")).and_then(|v| v.as_str()), Some("html:Foo"));

    // The same file in another case is a clash, not a second file.
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("foo.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 1);

    // A replace overwrites the file that is there, and it keeps its name.
    let other = VALID.replace("Spark", "Spark Two");
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("foo.html", &other, true),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body.get("replaced").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(body.get("effect").and_then(|e| e.get("id")).and_then(|v| v.as_str()), Some("html:Foo"));
    // There is still one file, and it holds the new text.
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 1);
    let written = std::fs::read_to_string(folder.join("Foo.html")).expect("the file is there");
    assert_eq!(written, other);
}

#[tokio::test]
async fn deleting_an_effect_finds_it_without_regard_to_case() {
    let (router, _app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("Foo.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    // The id is in another case than the file's name.
    let response = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/html:foo"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(!folder.join("Foo.html").exists());
}

#[tokio::test]
async fn deleting_the_active_effect_falls_back_like_a_missing_file() {
    let (router, app, _home, folder) = build();
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("spark.html", VALID, false),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    // The effect is the one the active scene's group plays.
    {
        let mut store = app.store.write().await;
        let active = store.scenes.active.clone();
        if let Some(scene) = store.scenes.scenes.iter_mut().find(|s| s.id == active) {
            if let Some(group) = scene.groups.first_mut() {
                group.plays = canvas_proto::scene::Plays::Effect {
                    effect: "html:spark".to_string(),
                    props: Props::new(),
                };
            }
        }
        store.save_scenes().expect("the scenes are saved");
    }

    // The scene plays it, so the delete needs the force flag to go ahead.
    let response = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/html:spark?force=true"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);

    // The effect has left the library, and the file is gone.
    assert!(!folder.join("spark.html").exists());
    assert!(!effect_ids(&router).await.contains(&"html:spark".to_string()));

    // The daemon is still answering, and the effect can no longer be built: the same
    // answer the daemon gives when the file went missing by hand.
    let made = canvas_daemon::create_effect(&app.user_effects, &app.stacks, &app.patterns, "html:spark", None);
    assert!(made.is_err(), "the deleted effect cannot be built any more");
}

/// A builder whose calls, counted from zero, run out of time when their number is in
/// `times_out`; the others build the real effect.
///
/// An import makes its normal load first (call 0 for a file that is not there yet) and, only
/// because that ran out of time, one longer load (call 1). The rescan that follows the write
/// parses the file again at the normal budget (call 2).
fn timing_out_on(times_out: &'static [usize]) -> canvas_daemon::user_effects::Builder {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let real = canvas_daemon::user_effects::html_builder();
    Arc::new(move |id: &str, html: &str| {
        let call = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if times_out.contains(&call) {
            return Err("timeout: the effect's script ran longer than 2000 ms".to_string());
        }
        real(id, html)
    })
}

async fn import(router: &axum::Router, file: &str, html: &str, replace: bool) -> serde_json::Value {
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::EFFECTS_IMPORT, &import_body(file, html, replace)))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    json(response).await
}

/// A new version whose normal load runs out of time and whose longer one does too: the
/// replace is refused before anything is written, so the version that loads keeps running
/// and the file is untouched.
#[tokio::test]
async fn a_replace_whose_new_version_never_loads_is_refused_and_the_old_one_stays() {
    // Calls: 0 v1's import load, 1 v1's rescan; 2 v2's normal load, 3 v2's longer load. A
    // replace whose new version does not finish inside the longer load is refused.
    let (router, _app, _home, folder) = build_with(Some(timing_out_on(&[2, 3])));
    import(&router, "spark.html", VALID, false).await;
    let v2 = VALID.replace("<title>Spark</title>", "<title>Spark Two</title>");
    let response = router
        .clone()
        .oneshot(request_with_body(
            "POST",
            routes::EFFECTS_IMPORT,
            &import_body("spark.html", &v2, true),
        ))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(response).await;
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    assert!(message.contains("did not finish loading within 10 s"), "{message}");
    // The file that was there is the version that loads, and it is still in the library.
    let written = std::fs::read_to_string(folder.join("spark.html")).expect("the file is there");
    assert_eq!(written, VALID);
    assert!(effect_ids(&router).await.contains(&"html:spark".to_string()), "v1 keeps running");
}

/// The normal load runs out of time but the import's one longer load succeeds: the file is
/// saved and the rescan loads it, so the reply is the normal one, not "will be tried again".
#[tokio::test]
async fn an_import_whose_normal_load_timed_out_but_the_longer_one_loaded_is_a_normal_reply() {
    let (router, _app, _home, _folder) = build_with(Some(timing_out_on(&[0])));
    let body = import(&router, "spark.html", VALID, false).await;
    assert_eq!(body["effect"]["name"], "Spark");
    assert_eq!(body["effect"]["description"], "A test effect.");
    assert!(effect_ids(&router).await.contains(&"html:spark".to_string()));
}

/// A sparse file of `len` bytes, held with every share mode off, so any open fails: a test
/// that reads it says "sharing violation" instead of the reason the code meant to give.
#[cfg(windows)]
fn held_sparse_file(path: &std::path::Path, len: u64) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    let file = std::fs::File::create(path).expect("the sparse file is created");
    file.set_len(len).expect("the length is set without the bytes");
    drop(file);
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .expect("the file is held with every share mode off")
}

/// #656: a file placed straight in the effects folder over the read cap is listed as unusable,
/// with its size and the limit, and every other effect still lists. The file is held with
/// every share mode off, so an open would fail: the sized reason proves it was never read.
#[cfg(windows)]
#[tokio::test]
async fn an_effect_file_over_the_read_cap_is_listed_as_too_large() {
    let (router, app, _home, folder) = build();
    std::fs::write(folder.join("good.html"), VALID).expect("the good effect is written");
    let held = held_sparse_file(&folder.join("big.html"), 1024 * 1024 * 1024);
    app.user_effects.rescan(&folder);

    let failed = failed_effects(&router).await;
    drop(held);
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0].0, "big.html", "the failed entry names the file");
    assert!(
        failed[0].1.contains("1.0 GiB"),
        "the reason states the file's size: {failed:?}"
    );
    assert!(
        failed[0].1.contains("the limit is 8 MiB"),
        "the reason states the limit: {failed:?}"
    );
    assert!(
        !failed[0].1.contains("could not read"),
        "the file was opened and read: {failed:?}"
    );
    // The other effect is listed and playable, and the oversized one is not in the library.
    let ids = effect_ids(&router).await;
    assert!(ids.contains(&"html:good".to_string()), "the good effect still lists: {ids:?}");
    assert!(!ids.contains(&"html:big".to_string()), "the oversized file is not listed: {ids:?}");
    assert!(app.user_effects.create("html:good").is_some(), "the good effect still plays");
}

/// #652's rule: a file over the read cap already in the folder is still deletable through the
/// API, and deleting it leaves every other effect alone (#656).
#[cfg(windows)]
#[tokio::test]
async fn an_effect_file_over_the_read_cap_can_still_be_deleted() {
    let (router, app, _home, folder) = build();
    std::fs::write(folder.join("good.html"), VALID).expect("the good effect is written");
    let big = folder.join("big.html");
    let held = held_sparse_file(&big, 1024 * 1024 * 1024);
    app.user_effects.rescan(&folder);
    drop(held);
    assert_eq!(app.user_effects.failures().len(), 1, "the oversized file is the one failure");

    let response = router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/html:big"))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the oversized file is deleted");
    assert!(!big.exists(), "the file is gone from the folder");
    assert!(app.user_effects.failures().is_empty(), "its failed entry is gone");
    let ids = effect_ids(&router).await;
    assert!(ids.contains(&"html:good".to_string()), "the other effect is untouched: {ids:?}");
    assert!(!ids.contains(&"html:big".to_string()), "the deleted effect is gone: {ids:?}");
}

/// A script that needs longer than the normal load budget, but less than the import's longer
/// one, is saved exactly as it was before this change: the rescan at the normal budget puts it
/// in the failed list, in today's words, and the retry picks it up. It is not installed as
/// loaded, because the lights and the tiles run every effect at the normal budget (#75).
///
/// The old test calibrated a real CPU-burning script against the machine's clock (warm-up,
/// fixed cost off, budget as yardstick). Under load a probe or the import could cross the 10 s
/// cap and change the verdict (#519). The builder's own calls are the event now: call 0 (the
/// import's normal load) and call 2 (the rescan's normal load) run out of time, call 1 (the one
/// longer load) builds the real effect. Nothing reads a clock.
#[tokio::test]
async fn an_effect_a_little_slower_than_the_normal_budget_is_saved_and_waiting_to_be_retried() {
    let (router, _app, _home, folder) = build_with(Some(timing_out_on(&[0, 2])));
    let html = VALID;
    let body = import(&router, "slow.html", html, false).await;

    // The answer says what today's does: saved, took too long just now, tried again.
    let description = body["effect"]["description"].as_str().unwrap_or_default();
    assert!(
        description.contains("was saved")
            && description.contains("took too long to load just now")
            && description.contains("will be tried again"),
        "the answer says what is known: {description}"
    );
    assert_eq!(body["effect"]["name"], "slow");
    // The save was not lost: the file is in the folder.
    assert_eq!(std::fs::read_dir(&folder).expect("the folder").count(), 1);
    assert_eq!(
        std::fs::read_to_string(folder.join("slow.html")).expect("the file is there"),
        html
    );
    // The rescan runs at the normal budget, so the file is in the failed list, not the library.
    assert!(
        !effect_ids(&router).await.contains(&"html:slow".to_string()),
        "a file the lights cannot load is not installed as loaded"
    );
    let failed = failed_effects(&router).await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert!(failed[0].0.ends_with("slow.html"), "{failed:?}");
    assert!(
        failed[0].1.contains("took too long to load just now") && failed[0].1.contains("will be tried again"),
        "the failed list says why, in today's words: {failed:?}"
    );
}

// ---- #1137: a name an effect already has --------------------------------------------------------

/// The status, the error code and the message of one import.
async fn import_raw(router: &axum::Router, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let response = router
        .clone()
        .oneshot(request_with_body("POST", routes::EFFECTS_IMPORT, &body.to_string()))
        .await
        .expect("the router answers");
    (response.status(), json(response).await)
}

fn files_in(folder: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("the folder")
        .map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A shipped effect's name is refused with and without `replace`, so nothing takes its place.
/// So is a built-in effect's.
#[tokio::test]
async fn an_import_under_a_taken_name_is_refused_and_writes_nothing() {
    let (router, _app, _home, folder) = build();
    for (file, replace) in
        [("ink-drop.html", false), ("WET-SMEAR.html", false), ("palette-knife.html", true), ("solid.html", false)]
    {
        let (status, body) =
            import_raw(&router, serde_json::json!({ "file_name": file, "html": VALID, "replace": replace })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{file}: {body}");
        assert_eq!(body["error"], "name_taken", "{file}: {body}");
        assert!(body["message"].as_str().unwrap_or("").starts_with("An effect is already called "), "{body}");
    }
    assert!(files_in(&folder).is_empty(), "{:?}", files_in(&folder));
}

/// The person gives theirs another name: it becomes the title and the file's name, and the
/// file they chose is not touched.
#[tokio::test]
async fn a_name_sent_with_the_import_names_the_effect_and_its_file() {
    let (router, _app, _home, folder) = build();
    let (status, body) = import_raw(
        &router,
        serde_json::json!({ "file_name": "ink-drop.html", "html": VALID, "replace": false, "name": "My Ink & Co" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["effect"]["id"], "html:my-ink-co");
    assert_eq!(body["effect"]["name"], "My Ink & Co");
    assert_eq!(files_in(&folder), ["my-ink-co.html"]);
    let written = std::fs::read_to_string(folder.join("my-ink-co.html")).expect("the file");
    assert_eq!(written, VALID.replace("<title>Spark</title>", "<title>My Ink &amp; Co</title>"));

    // The same name again is taken, and `replace` does not get past a new name.
    for name in ["My Ink & Co", "Ink Drop", "Solid"] {
        let (status, body) = import_raw(
            &router,
            serde_json::json!({ "file_name": "x.html", "html": VALID, "replace": true, "name": name }),
        )
        .await;
        assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("name_taken")), "{name}: {body}");
    }
    assert_eq!(files_in(&folder), ["my-ink-co.html"]);
}

/// The editor saving changes to a shipped effect says so, and a file that is already there keeps
/// being replaced and deleted as before.
#[tokio::test]
async fn saving_over_a_shipped_effect_still_works_and_its_file_can_be_replaced_and_deleted() {
    let (router, _app, _home, folder) = build();
    let (status, body) = import_raw(
        &router,
        serde_json::json!({ "file_name": "ink-drop.html", "html": VALID, "replace": true, "over_shipped": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // With the file there, a plain replace is the person's own file again.
    import(&router, "ink-drop.html", VALID, true).await;
    let (status, body) =
        import_raw(&router, serde_json::json!({ "file_name": "ink-drop.html", "html": VALID, "replace": false })).await;
    assert_eq!((status, body["error"].as_str()), (StatusCode::CONFLICT, Some("conflict")), "{body}");
    let response = router
        .clone()
        .oneshot(request("DELETE", &routes::EFFECT.replace("{id}", "html:ink-drop")))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    assert!(files_in(&folder).is_empty());
}

/// One effect file cannot fill the folder without end: a new one past the cap is refused.
#[tokio::test]
async fn a_new_effect_past_the_folder_s_cap_is_refused() {
    let (router, _app, _home, folder) = build();
    for n in 0..500 {
        std::fs::write(folder.join(format!("e{n:03}.html")), NO_SCRIPT).expect("written");
    }
    let (status, body) =
        import_raw(&router, serde_json::json!({ "file_name": "one-more.html", "html": VALID, "replace": false })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(!folder.join("one-more.html").exists());
    // A file that is there can still be saved over.
    import(&router, "e000.html", VALID, true).await;
}

/// #1137: an import whose shown name or file stem matches a built-in or shipped effect (ignoring
/// case, spaces, dashes and underscores) is refused, while files already in the folder keep
/// playing and keep their name.
#[tokio::test]
async fn a_shown_name_matching_ours_is_refused_on_import_only() {
    let (router, app, _home, folder) = build();
    // Existing legacy copy in the folder with a matching stem and title.
    let legacy = VALID.replace("<title>Spark</title>", "<title>Wet Smear</title>");
    std::fs::write(folder.join("wet smear.html"), &legacy).expect("legacy written");
    app.user_effects.rescan(&folder);
    assert!(
        app.user_effects.schemas().iter().any(|s| s.id == "html:wet smear" && s.name == "Wet Smear"),
        "existing file must keep playing and keep its name"
    );
    // Replacing the legacy file in place still works.
    import(&router, "wet smear.html", &legacy, true).await;

    let cases = [
        ("ink drop.html", VALID, None, false),
        ("ink drop.html", VALID, None, true),
        ("custom-a.html", &VALID.replace("<title>Spark</title>", "<title>Ink Drop</title>"), None, false),
        ("custom-b.html", &VALID.replace("<title>Spark</title>", "<title>ink_drop</title>"), None, false),
        ("custom-c.html", &VALID.replace("<title>Spark</title>", "<title>Rainbow-Wave</title>"), None, false),
        ("custom-d.html", &VALID.replace("<title>Spark</title>", "<title>SOLID</title>"), None, false),
        ("custom-e.html", VALID, Some("Ink_Drop"), false),
        ("custom-f.html", VALID, Some("Rainbow Wave"), false),
    ];
    for (file, html, name, over_shipped) in cases {
        let mut payload = serde_json::json!({ "file_name": file, "html": html, "replace": false });
        if let Some(n) = name {
            payload["name"] = serde_json::json!(n);
        }
        if over_shipped {
            payload["over_shipped"] = serde_json::json!(true);
        }
        let (status, body) = import_raw(&router, payload).await;
        assert_eq!(
            (status, body["error"].as_str()),
            (StatusCode::CONFLICT, Some("name_taken")),
            "file={file:?} name={name:?} over_shipped={over_shipped}: {body}"
        );
    }
    assert_eq!(files_in(&folder), ["wet smear.html"]);
}

/// #1137: folders ending in `.html` are not counted as effect files.
#[tokio::test]
async fn folders_ending_in_html_are_not_counted_against_the_cap() {
    let (router, _app, _home, folder) = build();
    for n in 0..499 {
        std::fs::write(folder.join(format!("e{n:03}.html")), NO_SCRIPT).expect("written");
    }
    std::fs::create_dir(folder.join("not-a-file.html")).expect("dir created");
    let (status, body) =
        import_raw(&router, serde_json::json!({ "file_name": "five-hundredth.html", "html": VALID, "replace": false })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(folder.join("five-hundredth.html").is_file());
}

/// #1137: a personal copy of a shipped effect whose name sorts past the 500-file cap is still
/// loaded instead of reverting to the shipped effect.
#[tokio::test]
async fn a_stock_named_file_past_the_folder_cap_is_still_loaded() {
    let (_router, app, _home, folder) = build();
    for n in 0..500 {
        std::fs::write(folder.join(format!("a{n:03}.html")), NO_SCRIPT).expect("written");
    }
    let personal = VALID.replace("<title>Spark</title>", "<title>My Personal Ink Drop</title>");
    std::fs::write(folder.join("ink-drop.html"), &personal).expect("written");
    app.user_effects.rescan(&folder);
    let schema = app
        .user_effects
        .schemas()
        .into_iter()
        .find(|s| s.id == "html:ink-drop")
        .expect("html:ink-drop is listed");
    assert_eq!(schema.name, "My Personal Ink Drop");
}

async fn inspect_raw(router: &axum::Router, payload: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method("POST")
        .uri(routes::EFFECTS_INSPECT)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .expect("the request builds");
    let response = router.clone().oneshot(request).await.expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("bounded");
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

/// #1182: inspecting never writes anything to the effects folder.
#[tokio::test]
async fn inspect_never_writes_to_effects_dir() {
    let (router, _app, _home, folder) = build();
    let (status, body) = inspect_raw(
        &router,
        serde_json::json!({ "file_name": "fresh.html", "html": VALID }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert!(files_in(&folder).is_empty(), "inspect wrote files: {:?}", files_in(&folder));
}

/// #1182: an effect that loads fine but throws on frame 1 is reported by inspect, and `ok`
/// stays true so the person may still import.
#[tokio::test]
async fn import_smoke_runs_first_frames_and_reports_frame_1_error() {
    let (router, _app, _home, folder) = build();
    let html = r##"<head><title>Boom</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
var ctx = document.getElementById("c").getContext("2d");
function draw() {
  missingHelper();
  window.requestAnimationFrame(draw);
}
window.requestAnimationFrame(draw);
</script>"##;
    let (status, body) = inspect_raw(
        &router,
        serde_json::json!({ "file_name": "boom.html", "html": html }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "frame 1 error must not block import: {body}");
    let diags = body["diagnostics"].as_array().expect("diagnostics array");
    let err = diags
        .iter()
        .find(|d| d["code"] == "runtime_error")
        .expect("runtime_error reported");
    assert_eq!(err["lines"], serde_json::json!([6]), "line 6 calls missingHelper(): {err}");
    assert!(files_in(&folder).is_empty());
}

/// #1182: inspect reports a built-in name clash alongside static findings in one response.
#[tokio::test]
async fn inspect_reports_clash_and_findings_together() {
    let (router, _app, _home, _folder) = build();
    let html = r##"<head><title>Ink Drop</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
var ctx = document.getElementById("c").getContext("2d");
ctx.fillText("hi", 10, 10);
</script>"##;
    let (status, body) = inspect_raw(
        &router,
        serde_json::json!({ "file_name": "ink-drop.html", "html": html }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["clash"]["kind"], "name_taken", "{body}");
    assert!(
        body["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == "text"),
        "{body}"
    );
}

fn page(script: &str) -> String {
    format!(
        "<head><title>Probe</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\n{script}\n</script>"
    )
}

async fn inspect_page(router: &axum::Router, html: &str) -> (StatusCode, serde_json::Value) {
    inspect_raw(router, serde_json::json!({ "file_name": "probe.html", "html": html })).await
}

/// #1182: when only the check's own time ran out, it warns and leaves the import to decide.
#[tokio::test]
async fn inspect_warns_about_a_load_that_outlasts_the_check() {
    let (router, _app, _home, _folder) = build();
    let (status, body) = inspect_page(&router, &page("while (true) {}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["diagnostics"][0]["severity"], "warning", "{body}");
    assert_eq!(body["diagnostics"][0]["message"], "This effect takes long to load.", "{body}");
}

/// #1182: a frame cut off for running too long is no error of the file. Time stands still inside
/// a frame, so the only slow frame there is never ends.
#[tokio::test]
async fn inspect_leaves_a_slow_frame_out() {
    use canvas_proto::Effect as _;
    let (router, _app, _home, _folder) = build();
    let html = page("function draw() { while (true) {} }\nrequestAnimationFrame(draw);");
    // The frame really is cut off: the runtime says so.
    let mut effect = canvas_html::HtmlEffect::from_source("probe", &html, &canvas_proto::Props::new()).expect("loads");
    effect.init(&canvas_proto::Props::new());
    effect.update(1.0 / 60.0, &mut canvas_proto::Canvas::new(320, 200), &canvas_proto::Inputs::default());
    assert!(!effect.errors().is_empty(), "the frame was not cut off");
    let (status, body) = inspect_page(&router, &html).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["diagnostics"], serde_json::json!([]), "{body}");
}

/// #1182: what the file says is shown short, on one line, with nothing invisible in it.
#[tokio::test]
async fn inspect_cuts_and_cleans_the_words_of_the_file() {
    let (router, _app, _home, _folder) = build();
    let thrown = r#"throw new Error("a\u202Eb\u200Bc\u001b[2J\nImport me " + "x".repeat(4000));"#;
    let in_frame = format!("requestAnimationFrame(function () {{ {thrown} }});");
    for script in [thrown, in_frame.as_str()] {
        let (status, body) = inspect_page(&router, &page(script)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let diagnostics = body["diagnostics"].as_array().expect("diagnostics");
        assert!(!diagnostics.is_empty(), "{body}");
        for d in diagnostics {
            let message = d["message"].as_str().expect("a message");
            assert!(message.chars().count() <= 200, "{} characters", message.chars().count());
            assert!(
                !message.chars().any(|c| c.is_control() || canvas_proto::text::is_format_char(c)),
                "{message:?}"
            );
        }
    }
}

/// #1182: one inspection at a time; a second one is told to come back.
#[tokio::test]
async fn a_second_inspection_is_told_to_come_back() {
    let (router, app, _home, _folder) = build();
    // A load that never ends holds the slot until the check gives up on it.
    let slow = page("while (true) {}");
    let first_router = router.clone();
    let first = tokio::spawn(async move { inspect_page(&first_router, &slow).await });
    while app.inspect_slot.available_permits() > 0 {
        tokio::task::yield_now().await;
    }
    let (status, body) = inspect_page(&router, &page("var a = 1;")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(first.await.expect("the first inspection").0, StatusCode::OK);
    let (status, body) = inspect_page(&router, &page("var a = 1;")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// #1182: `effects check` cuts the same words the same way.
#[test]
fn check_cuts_and_cleans_the_words_of_the_file() {
    let thrown = r#"requestAnimationFrame(function () { throw new Error("a\u202Eb\u001b[2J\n" + "x".repeat(4000)); });"#;
    let report = canvas_daemon::cli::check_source(&page(thrown), None).expect("the effect checks");
    assert!(!report.errors.is_empty());
    for message in report.errors.iter().chain(&report.warnings) {
        assert!(message.chars().count() <= 200, "{} characters", message.chars().count());
        assert!(!message.chars().any(char::is_control), "{message:?}");
    }
}
