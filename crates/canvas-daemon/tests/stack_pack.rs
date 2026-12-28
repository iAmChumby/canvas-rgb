//! Tests for one-file Stack Pack (`.canvas-stack.json`) export and import (#1165).
//!
//! Every test runs against a temporary home folder and effects folder with fakes only.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::stack::{LayerArea, LayerMask, Stack, StackLayer};
use common::{FakeAdapter, FakeEngine};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const VALID_SKY: &str = r##"<head>
  <title>My Sky</title>
  <meta description="Test sky layer." />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="25" />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("stage");
  var ctx = c.getContext("2d");
  var t = 0;
  function draw() {
    ctx.fillStyle = "#102050";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#50aaff";
    ctx.fillRect(t, 20, 40, 40);
    t = (t + 2) % 280;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const VALID_SKY_V2: &str = r##"<head>
  <title>My Sky</title>
  <meta description="Different sky layer." />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="60" />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("stage");
  var ctx = c.getContext("2d");
  var t = 0;
  function draw() {
    ctx.fillStyle = "#301040";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#ff8030";
    ctx.fillRect(t, 60, 40, 40);
    t = (t + 3) % 280;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const VALID_MASK: &str = r##"<head>
  <title>My Mask</title>
  <meta description="Test mask layer." />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("stage");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#000000";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#ffffff";
    ctx.fillRect(x, 0, 120, 200);
    x = (x + 1) % 200;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const BROKEN_NO_SCRIPT: &str = "<head><title>Broken</title></head><body></body>";

const RUNAWAY_JS: &str = r##"<head><title>Runaway</title></head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>while (true) {}</script>"##;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-stackpack-{}-{n}",
            std::process::id(),
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp home");
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn build() -> (axum::Router, Arc<App>, TempHome, PathBuf, Arc<FakeEngine>) {
    let home = TempHome::new();
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("create effects dir");
    let store = canvas_daemon::storage::Store::at(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.25.2-test".to_string(),
        tx,
    );
    app.effects_dir = folder.clone();
    let app = Arc::new(app);
    (api::router(app.clone()), app, home, folder, engine)
}

fn req_get(path: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap()
}

fn req_post(path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn read_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 8 * 1024 * 1024)
        .await
        .expect("read body");
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

fn snapshot_dir(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else if path.is_file() {
                let rel = path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                out.insert(rel, std::fs::read(&path).unwrap_or_default());
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn snapshot_effects_dir(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    snapshot_dir(dir)
}

fn seed_user_effect(app: &App, dir: &Path, file_name: &str, html: &str) {
    std::fs::write(dir.join(file_name), html).expect("write seed effect");
    app.user_effects.rescan(dir);
}

fn seed_stack(app: &App, stack: Stack) -> Stack {
    let known = canvas_daemon::stacks::KnownEffects::from_user(&app.user_effects);
    app.stacks.put(stack, &known).expect("seed stack")
}

fn basic_pack(stack_name: &str, layer_effect: &str, effects: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "format": "canvas-rgb-stack",
        "format_version": 1,
        "stack": {
            "id": format!("stack:{stack_name}"),
            "layers": [
                {
                    "id": "l1",
                    "name": "Layer One",
                    "effect": layer_effect,
                    "props": {},
                    "area": { "kind": "canvas" },
                    "blend": "normal",
                    "opacity": 100,
                    "visible": true
                }
            ]
        },
        "effects": effects,
        "presets": {}
    })
}

fn fake_keyboard(serial: &str, name: &str) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(format!("openrgb:{serial}")),
        name: name.to_string(),
        vendor: "SecretVendor".to_string(),
        kind: DeviceKind::Keyboard,
        adapter: "openrgb".to_string(),
        adapter_index: 0,
        serial: serial.to_string(),
        location: "HID\\\\VID_1234\\\\SECRET_LOC".to_string(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "Main".to_string(),
            kind: ZoneKind::Linear,
            led_count: 10,
            min_leds: 1,
            max_leds: 10,
            resizable: false,
        }],
        connected: true,
    }
}

#[tokio::test]
async fn export_packs_user_html_layer_and_mask_but_omits_builtins_and_stock() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "my-sky.html", VALID_SKY);
    seed_user_effect(&app, &folder, "my-mask.html", VALID_MASK);
    seed_user_effect(&app, &folder, "unused.html", VALID_SKY);
    seed_stack(
        &app,
        Stack {
            id: "stack:Sunset".into(),
            rev: 0,
            layers: vec![
                StackLayer {
                    id: "l1".into(),
                    name: "Sky".into(),
                    effect: "html:my-sky".into(),
                    props: Default::default(),
                    area: LayerArea::Canvas,
                    blend: Default::default(),
                    opacity: 100,
                    visible: true,
                    mask: Some(LayerMask {
                        effect: "html:my-mask".into(),
                        props: Default::default(),
                        source: Default::default(),
                        invert: false,
                        amount: 80,
                        extra: Default::default(),
                    }),
                    extra: Default::default(),
                },
                StackLayer {
                    id: "l2".into(),
                    name: "Fire".into(),
                    effect: "fire".into(),
                    props: Default::default(),
                    area: LayerArea::Canvas,
                    blend: Default::default(),
                    opacity: 60,
                    visible: true,
                    mask: None,
                    extra: Default::default(),
                },
            ],
            extra: Default::default(),
        },
    );
    seed_stack(
        &app,
        Stack {
            id: "stack:WithStock".into(),
            rev: 0,
            layers: vec![
                StackLayer {
                    id: "l1".into(),
                    name: "Stock".into(),
                    effect: "html:ink-drop".into(),
                    props: Default::default(),
                    area: LayerArea::Canvas,
                    blend: Default::default(),
                    opacity: 50,
                    visible: true,
                    mask: None,
                    extra: Default::default(),
                },
                StackLayer {
                    id: "l2".into(),
                    name: "Fire".into(),
                    effect: "fire".into(),
                    props: Default::default(),
                    area: LayerArea::Canvas,
                    blend: Default::default(),
                    opacity: 60,
                    visible: true,
                    mask: None,
                    extra: Default::default(),
                },
            ],
            extra: Default::default(),
        },
    );

    let resp = router
        .clone()
        .oneshot(req_get("/api/v1/stacks/stack%3ASunset/export"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_json(resp).await;
    assert_eq!(body["format"], "canvas-rgb-stack");
    assert_eq!(body["format_version"], 1);
    let mut files: Vec<String> = body["effects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["file_name"].as_str().unwrap().to_string())
        .collect();
    files.sort();
    assert_eq!(files, vec!["my-mask.html", "my-sky.html"]);

    let stock_resp = router
        .oneshot(req_get("/api/v1/stacks/stack%3AWithStock/export"))
        .await
        .unwrap();
    assert_eq!(stock_resp.status(), StatusCode::OK);
    let stock_body = read_json(stock_resp).await;
    assert_eq!(stock_body["effects"], serde_json::json!([]));
}

#[tokio::test]
async fn export_omits_device_ids_serials_locations_names_and_paths() {
    let (router, app, home, folder, _engine) = build();
    let secret_serial = "SN-9988776655";
    let secret_name = "LukePrivateKeyboard";
    *app.devices.write().await = vec![fake_keyboard(secret_serial, secret_name)];
    seed_user_effect(&app, &folder, "my-sky.html", VALID_SKY);
    seed_stack(
        &app,
        Stack {
            id: "stack:Private".into(),
            rev: 0,
            layers: vec![StackLayer {
                id: "l1".into(),
                name: "Keys".into(),
                effect: "html:my-sky".into(),
                props: Default::default(),
                area: LayerArea::Device { device: DeviceId(format!("openrgb:{secret_serial}")) },
                blend: Default::default(),
                opacity: 100,
                visible: true,
                mask: None,
                extra: Default::default(),
            }],
            extra: Default::default(),
        },
    );

    let resp = router
        .oneshot(req_get("/api/v1/stacks/stack%3APrivate/export"))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = read_json(resp).await;
    let raw = serde_json::to_string(&body).unwrap();
    assert!(!raw.contains(secret_serial), "export leaked serial: {raw}");
    assert!(!raw.contains(secret_name), "export leaked device name: {raw}");
    assert!(!raw.contains("SECRET_LOC"), "export leaked USB location: {raw}");
    assert!(!raw.contains("SecretVendor"), "export leaked vendor: {raw}");
    assert!(!raw.contains(&home.path.to_string_lossy().to_string()), "export leaked path: {raw}");
    assert_eq!(body["stack"]["layers"][0]["area"]["kind"], "device");
    assert_eq!(body["stack"]["layers"][0]["area"]["device_kind"], "keyboard");
    assert!(body["stack"]["layers"][0]["area"].get("device").is_none());
}

#[tokio::test]
async fn round_trip_exports_stack_with_effect_and_mask_into_empty_install() {
    let (router_a, app_a, _home_a, folder_a, _eng_a) = build();
    seed_user_effect(&app_a, &folder_a, "my-sky.html", VALID_SKY);
    seed_user_effect(&app_a, &folder_a, "my-mask.html", VALID_MASK);
    seed_stack(
        &app_a,
        Stack {
            id: "stack:Shared".into(),
            rev: 0,
            layers: vec![StackLayer {
                id: "l1".into(),
                name: "Sky".into(),
                effect: "html:my-sky".into(),
                props: Default::default(),
                area: LayerArea::Canvas,
                blend: Default::default(),
                opacity: 90,
                visible: true,
                mask: Some(LayerMask {
                    effect: "html:my-mask".into(),
                    props: Default::default(),
                    source: Default::default(),
                    invert: true,
                    amount: 75,
                    extra: Default::default(),
                }),
                extra: Default::default(),
            }],
            extra: Default::default(),
        },
    );

    let export_resp = router_a
        .oneshot(req_get("/api/v1/stacks/stack%3AShared/export"))
        .await
        .unwrap();
    assert_eq!(export_resp.status(), StatusCode::OK);
    let pack = read_json(export_resp).await;

    let (router_b, app_b, _home_b, folder_b, _eng_b) = build();
    let req_body = serde_json::json!({ "pack": pack }).to_string();
    let import_resp = router_b
        .oneshot(req_post("/api/v1/stacks/import", &req_body))
        .await
        .unwrap();
    assert_eq!(import_resp.status(), StatusCode::OK);
    let imported = read_json(import_resp).await;
    assert_eq!(imported["saved"], true);
    assert_eq!(imported["stack_id"], "stack:Shared");
    assert!(folder_b.join("my-sky.html").exists());
    assert!(folder_b.join("my-mask.html").exists());
    let saved_stack = app_b.stacks.get("stack:Shared").expect("stack saved");
    assert_eq!(saved_stack.layers.len(), 1);
    assert_eq!(saved_stack.layers[0].effect, "html:my-sky");
    assert_eq!(saved_stack.layers[0].opacity, 90);
    assert_eq!(saved_stack.layers[0].mask.as_ref().unwrap().effect, "html:my-mask");
    assert!(saved_stack.layers[0].mask.as_ref().unwrap().invert);
}

#[tokio::test]
async fn import_rejects_wrong_format_and_newer_format_version() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    let mut wrong_fmt = basic_pack("Test", "solid", serde_json::json!([]));
    wrong_fmt["format"] = serde_json::json!("other-format");
    let r1 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": wrong_fmt }).to_string()))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let mut newer = basic_pack("Test", "solid", serde_json::json!([]));
    newer["format_version"] = serde_json::json!(2);
    newer["future_field"] = serde_json::json!("ignored-until-upgrade");
    let r2 = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": newer }).to_string()))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = read_json(r2).await;
    assert!(
        body["message"].as_str().unwrap_or("").contains("newer version"),
        "expected newer version message, got {body}"
    );

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_unreferenced_smuggled_effect_and_unreferenced_preset() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    let pack_smuggled = basic_pack(
        "Clean",
        "solid",
        serde_json::json!([{ "file_name": "evil.html", "html": VALID_SKY }]),
    );
    let r1 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_smuggled }).to_string()))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let mut pack_preset = basic_pack("Clean", "solid", serde_json::json!([]));
    pack_preset["presets"] = serde_json::json!({
        "solid": [{ "name": "Hijack", "props": {} }]
    });
    let r2 = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_preset }).to_string()))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::UNPROCESSABLE_ENTITY);

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_missing_effect_neither_bundled_nor_installed() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    let pack = basic_pack("NeedsMissing", "html:does-not-exist", serde_json::json!([]));
    let resp = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = read_json(resp).await;
    assert!(
        body["message"].as_str().unwrap_or("").contains("does-not-exist"),
        "must name missing effect: {body}"
    );
    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_path_traversal_reserved_windows_names_trailing_dots_and_spaces() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    for bad_name in [
        "../evil.html",
        "sub/evil.html",
        "C:\\evil.html",
        "nul.html",
        "CON.x.html",
        "foo..bar.html",
        "bad .html",
        "bad..html",
        "leading.html ",
        " leading.html",
    ] {
        let stem = bad_name.trim_end_matches(".html");
        let pack = basic_pack(
            "SafeName",
            &format!("html:{stem}"),
            serde_json::json!([{ "file_name": bad_name, "html": VALID_SKY }]),
        );
        let resp = router
            .clone()
            .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "should reject bad file name {bad_name:?}"
        );
    }

    // Trailing dot or space on stack name
    for bad_stack in ["BadDot.", "BadSpace ", "NUL", "a..b"] {
        let pack = basic_pack(bad_stack, "solid", serde_json::json!([]));
        let resp = router
            .clone()
            .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "should reject bad stack name {bad_stack:?}"
        );
    }

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_builtin_and_stock_effect_names_and_titles() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    let titled_stock = VALID_SKY.replace("<title>My Sky</title>", "<title>Ink Drop</title>");
    for (file_name, html) in [
        ("fire.html", VALID_SKY.to_string()),
        ("ink-drop.html", VALID_SKY.to_string()),
        ("WET-SMEAR.html", VALID_SKY.to_string()),
        ("sneaky.html", titled_stock),
    ] {
        let stem = file_name.trim_end_matches(".html");
        let pack = basic_pack(
            "StockTry",
            &format!("html:{stem}"),
            serde_json::json!([{ "file_name": file_name, "html": html }]),
        );
        let resp = router
            .clone()
            .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::CONFLICT,
            "expected 409 name_taken for {file_name}"
        );
        let body = read_json(resp).await;
        assert_eq!(body["error"], "name_taken");
    }

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_oversized_pack_too_many_effects_huge_html_and_deep_nesting() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    // 17 bundled effects (> 16 max)
    let effects: Vec<serde_json::Value> = (0..17)
        .map(|i| serde_json::json!({ "file_name": format!("e{i}.html"), "html": VALID_SKY }))
        .collect();
    let pack = basic_pack("TooMany", "html:e0", serde_json::Value::Array(effects));
    let r1 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Single effect HTML over 1 MiB
    let huge_html = format!("{VALID_SKY}<!-- {} -->", "a".repeat(1024 * 1024 + 10));
    let pack_huge = basic_pack(
        "Huge",
        "html:huge",
        serde_json::json!([{ "file_name": "huge.html", "html": huge_html }]),
    );
    let r2 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_huge }).to_string()))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Deeply nested JSON (> 32)
    let nested = format!("{}{}{}", "{\"a\":".repeat(50), "1", "}".repeat(50));
    let r3 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &nested))
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Whole body > 4 MiB + 4096
    let huge_body = " ".repeat(4 * 1024 * 1024 + 8192);
    let r4 = router
        .oneshot(req_post("/api/v1/stacks/import", &huge_body))
        .await
        .unwrap();
    assert_eq!(r4.status(), StatusCode::PAYLOAD_TOO_LARGE);

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_duplicate_json_keys_and_duplicate_effect_entries() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    let dup_json = r#"{"pack":{"format":"canvas-rgb-stack","format":"canvas-rgb-stack","format_version":1,"stack":{"id":"stack:Dup","layers":[{"id":"l1","effect":"solid"}]},"effects":[],"presets":{}}}"#;
    let r1 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", dup_json))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Duplicate effect entries differing only in case
    let pack_dup_eff = basic_pack(
        "DupEff",
        "html:my-sky",
        serde_json::json!([
            { "file_name": "my-sky.html", "html": VALID_SKY },
            { "file_name": "MY-SKY.html", "html": VALID_SKY_V2 }
        ]),
    );
    let r2 = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_dup_eff }).to_string()))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::UNPROCESSABLE_ENTITY);

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_unicode_and_truncated_json() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    // Non-ASCII / Unicode NFD vs NFC file name rejected
    for name in ["caf\u{00e9}.html", "cafe\u{0301}.html"] {
        let stem = name.trim_end_matches(".html");
        let pack = basic_pack(
            "Uni",
            &format!("html:{stem}"),
            serde_json::json!([{ "file_name": name, "html": VALID_SKY }]),
        );
        let r = router
            .clone()
            .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    // Truncated JSON cut in the middle
    let cut = r#"{"pack":{"format":"canvas-rgb-stack","format_version":1,"stack":{"id":"stack:Cut"#;
    let r_cut = router
        .oneshot(req_post("/api/v1/stacks/import", cut))
        .await
        .unwrap();
    assert_eq!(r_cut.status(), StatusCode::UNPROCESSABLE_ENTITY);

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_broken_and_runaway_js_before_writing_anything() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    let pack_broken = basic_pack(
        "BrokenPack",
        "html:my-sky",
        serde_json::json!([
            { "file_name": "my-sky.html", "html": VALID_SKY },
            { "file_name": "my-mask.html", "html": BROKEN_NO_SCRIPT }
        ]),
    );
    let mut pack_broken = pack_broken;
    pack_broken["stack"]["layers"][0]["mask"] = serde_json::json!({ "effect": "html:my-mask" });

    let r1 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_broken }).to_string()))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let pack_runaway = basic_pack(
        "RunawayPack",
        "html:runaway",
        serde_json::json!([{ "file_name": "runaway.html", "html": RUNAWAY_JS }]),
    );
    let r2 = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_runaway }).to_string()))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::UNPROCESSABLE_ENTITY);

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_rejects_nested_stack_pattern_and_smuggled_fields() {
    let (router, app, home, folder, _engine) = build();
    let before = snapshot_dir(&home.path);

    for bad_eff in ["stack:Other", "pattern:Dots"] {
        let pack = basic_pack("Inject", bad_eff, serde_json::json!([]));
        let r = router
            .clone()
            .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
    }

    // Smuggled settings / fans / scenes / lights / rev / device id
    let mut p_settings = basic_pack("Smug1", "solid", serde_json::json!([]));
    p_settings["settings"] = serde_json::json!({ "fps": 10 });
    let r1 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": p_settings }).to_string()))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let mut p_rev = basic_pack("Smug2", "solid", serde_json::json!([]));
    p_rev["stack"]["rev"] = serde_json::json!(99);
    let r2 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": p_rev }).to_string()))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let mut p_dev = basic_pack("Smug3", "solid", serde_json::json!([]));
    p_dev["stack"]["layers"][0]["area"] = serde_json::json!({ "kind": "device", "device": "openrgb:evil-serial" });
    let r3 = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": p_dev }).to_string()))
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::UNPROCESSABLE_ENTITY);

    assert_eq!(snapshot_dir(&home.path), before);
    assert!(snapshot_effects_dir(&folder).is_empty());
    assert!(app.stacks.all().is_empty());
}

#[tokio::test]
async fn import_reuses_identical_effect_and_refuses_differing_clash_until_renamed() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "my-sky.html", VALID_SKY);

    // Identical bytes -> reused automatically, no prompt needed
    let pack_same = basic_pack(
        "SameSky",
        "html:my-sky",
        serde_json::json!([{ "file_name": "my-sky.html", "html": VALID_SKY }]),
    );
    let r1 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_same }).to_string()))
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let b1 = read_json(r1).await;
    assert_eq!(b1["reused_effects"], serde_json::json!(["my-sky.html"]));
    assert_eq!(std::fs::read_to_string(folder.join("my-sky.html")).unwrap(), VALID_SKY);

    // Differing bytes -> refused with 409 name_taken (never silently renamed or overwritten!)
    let pack_diff = basic_pack(
        "DiffSky",
        "html:my-sky",
        serde_json::json!([{ "file_name": "my-sky.html", "html": VALID_SKY_V2 }]),
    );
    let r2 = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack_diff }).to_string()))
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::CONFLICT);
    let b2 = read_json(r2).await;
    assert_eq!(b2["error"], "name_taken");
    assert_eq!(std::fs::read_to_string(folder.join("my-sky.html")).unwrap(), VALID_SKY);
    assert!(app.stacks.get("stack:DiffSky").is_none());

    // Explicit rename succeeds and rewrites layer ref while leaving original untouched
    let req_rename = serde_json::json!({
        "pack": pack_diff,
        "rename_effects": { "my-sky.html": "My Sky Alt" }
    });
    let r3 = router
        .oneshot(req_post("/api/v1/stacks/import", &req_rename.to_string()))
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);
    let saved = app.stacks.get("stack:DiffSky").expect("stack saved");
    assert_eq!(saved.layers[0].effect, "html:my-sky-alt");
    assert_eq!(std::fs::read_to_string(folder.join("my-sky.html")).unwrap(), VALID_SKY);
    assert!(folder.join("my-sky-alt.html").exists());
}

#[tokio::test]
async fn import_handles_stack_name_clash_and_missing_device_area() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "my-sky.html", VALID_SKY);
    seed_stack(
        &app,
        Stack {
            id: "stack:Sunset".into(),
            rev: 0,
            layers: vec![StackLayer {
                id: "l1".into(),
                name: "Existing".into(),
                effect: "solid".into(),
                props: Default::default(),
                area: LayerArea::Canvas,
                blend: Default::default(),
                opacity: 100,
                visible: true,
                mask: None,
                extra: Default::default(),
            }],
            extra: Default::default(),
        },
    );

    let mut pack = basic_pack("Sunset", "html:my-sky", serde_json::json!([{ "file_name": "my-sky.html", "html": VALID_SKY }]));
    pack["stack"]["layers"][0]["area"] = serde_json::json!({ "kind": "device", "device_kind": "keyboard" });

    // Dry-run reports clash + missing area and writes nothing
    let r_dry = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import?dry_run=true", &serde_json::json!({ "pack": pack }).to_string()))
        .await
        .unwrap();
    assert_eq!(r_dry.status(), StatusCode::OK);
    let dry = read_json(r_dry).await;
    assert_eq!(dry["saved"], false);
    assert_eq!(dry["stack_clash"], true);
    assert_eq!(dry["missing_areas"].as_array().unwrap().len(), 1);
    assert_eq!(app.stacks.get("stack:Sunset").unwrap().layers[0].effect, "solid");

    // Actual import without rename_to/replace_stack is refused (409 name_taken)
    let r_clash = router
        .clone()
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
        .await
        .unwrap();
    assert_eq!(r_clash.status(), StatusCode::CONFLICT);
    assert_eq!(read_json(r_clash).await["error"], "name_taken");

    // Rename + remap missing area to canvas succeeds
    let req_ok = serde_json::json!({
        "pack": pack,
        "rename_to": "Sunset 2",
        "remap_missing_areas": true
    });
    let r_ok = router
        .oneshot(req_post("/api/v1/stacks/import", &req_ok.to_string()))
        .await
        .unwrap();
    assert_eq!(r_ok.status(), StatusCode::OK);
    let saved = app.stacks.get("stack:Sunset 2").expect("renamed stack saved");
    assert_eq!(saved.layers[0].area, LayerArea::Canvas);
}

#[tokio::test]
async fn import_does_not_play_or_touch_lights_scenes_fans_or_settings() {
    let (router, app, home, _folder, engine) = build();
    let (scenes_before, config_before, effects_before, lights_before, patterns_before) = {
        let store = app.store.read().await;
        (
            store.scenes.clone(),
            store.config.clone(),
            store.effects.clone(),
            store.lights.clone(),
            app.patterns.all(),
        )
    };
    let engine_before = (
        engine.effect_id.lock().unwrap().clone(),
        engine.scene.lock().unwrap().clone(),
        engine.brightness.load(Ordering::SeqCst),
        engine.warmth.load(Ordering::SeqCst),
        engine.fps.load(Ordering::SeqCst),
        *engine.power.lock().unwrap(),
    );
    let scenes_file_before = std::fs::read(home.path.join("scenes.json")).ok();
    let config_file_before = std::fs::read(home.path.join("config.toml")).ok();
    let effects_file_before = std::fs::read(home.path.join("effects.json")).ok();

    let pack = basic_pack(
        "NeverPlays",
        "html:my-sky",
        serde_json::json!([{ "file_name": "my-sky.html", "html": VALID_SKY }]),
    );
    let resp = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let (scenes_after, config_after, effects_after, lights_after, patterns_after) = {
        let store = app.store.read().await;
        (
            store.scenes.clone(),
            store.config.clone(),
            store.effects.clone(),
            store.lights.clone(),
            app.patterns.all(),
        )
    };
    let engine_after = (
        engine.effect_id.lock().unwrap().clone(),
        engine.scene.lock().unwrap().clone(),
        engine.brightness.load(Ordering::SeqCst),
        engine.warmth.load(Ordering::SeqCst),
        engine.fps.load(Ordering::SeqCst),
        *engine.power.lock().unwrap(),
    );
    assert_eq!(scenes_after, scenes_before);
    assert_eq!(config_after, config_before);
    assert_eq!(effects_after, effects_before);
    assert_eq!(lights_after, lights_before);
    assert_eq!(patterns_after, patterns_before);
    assert_eq!(engine_after, engine_before);
    assert_eq!(std::fs::read(home.path.join("scenes.json")).ok(), scenes_file_before);
    assert_eq!(std::fs::read(home.path.join("config.toml")).ok(), config_file_before);
    assert_eq!(std::fs::read(home.path.join("effects.json")).ok(), effects_file_before);
}

#[tokio::test]
async fn import_serializes_concurrent_imports_safely() {
    let (router, app, _home, folder, _engine) = build();
    let pack = basic_pack(
        "Race",
        "html:my-sky",
        serde_json::json!([{ "file_name": "my-sky.html", "html": VALID_SKY }]),
    );
    let body = serde_json::json!({ "pack": pack }).to_string();

    let (r1, r2) = tokio::join!(
        router.clone().oneshot(req_post("/api/v1/stacks/import", &body)),
        router.oneshot(req_post("/api/v1/stacks/import", &body)),
    );
    let s1 = r1.unwrap().status();
    let s2 = r2.unwrap().status();
    let statuses = [s1, s2];
    assert!(statuses.contains(&StatusCode::OK), "one import should succeed: {statuses:?}");
    assert!(statuses.contains(&StatusCode::CONFLICT), "second concurrent import should get 409: {statuses:?}");
    assert!(folder.join("my-sky.html").exists());
    assert!(app.stacks.get("stack:Race").is_some());
}

#[tokio::test]
async fn import_rejects_replace_that_overflows_active_scene_html_limit() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "my-sky.html", VALID_SKY);
    seed_user_effect(&app, &folder, "my-mask.html", VALID_MASK);
    seed_stack(
        &app,
        Stack {
            id: "stack:Played".into(),
            rev: 0,
            layers: vec![StackLayer {
                id: "l1".into(),
                name: "Base".into(),
                effect: "solid".into(),
                props: Default::default(),
                area: LayerArea::Canvas,
                blend: Default::default(),
                opacity: 100,
                visible: true,
                mask: None,
                extra: Default::default(),
            }],
            extra: Default::default(),
        },
    );
    // Scene plays `stack:Played` plus enough HTML groups to hit SCENE_HTML_MAX.
    {
        let mut store = app.store.write().await;
        let scene = store.scenes.scenes.first_mut().expect("default scene");
        let mut groups = Vec::new();
        groups.push(canvas_proto::scene::Group {
            id: "g0".into(),
            name: "Played".into(),
            members: Vec::new(),
            mode: canvas_proto::scene::GroupMode::EachItsOwn,
            brightness: 100,
            sequence: None,
            plays: canvas_proto::scene::Plays::Effect {
                effect: "stack:Played".into(),
                props: Default::default(),
            },
            extra: Default::default(),
        });
        // Fill remaining HTML runtime slots with stock HTML effects so adding 2 slots overflows.
        for i in 1..=canvas_proto::scene::SCENE_HTML_MAX {
            groups.push(canvas_proto::scene::Group {
                id: format!("g{i}"),
                name: format!("Html{i}"),
                members: Vec::new(),
                mode: canvas_proto::scene::GroupMode::EachItsOwn,
                brightness: 100,
                sequence: None,
                plays: canvas_proto::scene::Plays::Effect {
                    effect: "html:ink-drop".into(),
                    props: Default::default(),
                },
                extra: Default::default(),
            });
        }
        scene.groups = groups;
    }

    let mut pack = basic_pack(
        "Played",
        "html:new-sky",
        serde_json::json!([
            { "file_name": "new-sky.html", "html": VALID_SKY },
            { "file_name": "new-mask.html", "html": VALID_MASK }
        ]),
    );
    pack["stack"]["layers"][0]["mask"] = serde_json::json!({ "effect": "html:new-mask" });

    let body = serde_json::json!({
        "pack": pack,
        "replace_stack": true
    })
    .to_string();
    let resp = router
        .oneshot(req_post("/api/v1/stacks/import", &body))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Neither new effect file was written, and the existing stack is unchanged.
    assert!(!folder.join("new-sky.html").exists());
    assert!(!folder.join("new-mask.html").exists());
    assert_eq!(app.stacks.get("stack:Played").unwrap().layers[0].effect, "solid");
}

#[tokio::test]
async fn import_rolls_back_created_files_when_stack_save_fails() {
    let (router, _app, home, folder, _engine) = build();
    // Make `stacks.json` a directory so saving `stacks.json` fails at the write step.
    let _ = std::fs::remove_file(home.path.join("stacks.json"));
    std::fs::create_dir_all(home.path.join("stacks.json")).expect("create blocking dir");

    let pack = basic_pack(
        "RollbackStack",
        "html:rb-sky",
        serde_json::json!([{ "file_name": "rb-sky.html", "html": VALID_SKY }]),
    );
    let resp = router
        .oneshot(req_post("/api/v1/stacks/import", &serde_json::json!({ "pack": pack }).to_string()))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        !folder.join("rb-sky.html").exists(),
        "newly written effect file must be removed when stack save fails"
    );
    let _ = std::fs::remove_dir_all(home.path.join("stacks.json"));
}

#[tokio::test]
async fn import_rolls_back_only_new_files_on_mid_write_failure() {
    let (_router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "keep.html", VALID_SKY);

    let mut pack = basic_pack(
        "TwoEffects",
        "html:sky",
        serde_json::json!([
            { "file_name": "sky.html", "html": VALID_SKY },
            { "file_name": "mask.html", "html": VALID_MASK }
        ]),
    );
    pack["stack"]["layers"][0]["mask"] = serde_json::json!({ "effect": "html:mask" });
    let body = serde_json::json!({ "pack": pack }).to_string();

    // Simulate a crash/failed write right after writing the first effect file.
    let res = api::stack_pack::import_stack_pack_bytes(
        app.clone(),
        body.as_bytes(),
        false,
        Some(1),
    )
    .await;
    assert!(res.is_err(), "expected mid-write failure");

    // Only the newly created file is removed; the pre-existing file stays intact.
    assert!(!folder.join("sky.html").exists(), "newly created file must be rolled back");
    assert!(!folder.join("mask.html").exists());
    assert_eq!(std::fs::read_to_string(folder.join("keep.html")).unwrap(), VALID_SKY);
    assert!(app.stacks.get("stack:TwoEffects").is_none());
}

// ---------------------------------------------------------------- the security review (#1165)

fn one_layer_stack(name: &str, effect: &str) -> Stack {
    Stack {
        id: format!("stack:{name}"),
        rev: 0,
        layers: vec![StackLayer {
            id: "l1".into(),
            name: "Mine".into(),
            effect: effect.into(),
            props: Default::default(),
            area: LayerArea::Canvas,
            blend: Default::default(),
            opacity: 100,
            visible: true,
            mask: None,
            extra: Default::default(),
        }],
        extra: Default::default(),
    }
}

async fn post_import(router: axum::Router, path: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let resp = router.oneshot(req_post(path, &body.to_string())).await.unwrap();
    (resp.status(), read_json(resp).await)
}

fn sky_pack_with_preset(stack: &str, html: &str, speed: f64) -> serde_json::Value {
    let mut pack = basic_pack(stack, "html:sky", serde_json::json!([{ "file_name": "sky.html", "html": html }]));
    pack["presets"] = serde_json::json!({ "html:sky": [{ "name": "Bright", "props": number_props(speed) }] });
    pack
}

fn number_props(speed: f64) -> canvas_proto::props::Props {
    [("speed".to_string(), canvas_proto::props::PropValue::Number(speed))].into_iter().collect()
}

async fn speeds(app: &App) -> Vec<(String, canvas_proto::props::PropValue)> {
    let store = app.store.read().await;
    store
        .effects
        .presets
        .iter()
        .filter(|(id, _)| id.eq_ignore_ascii_case("html:sky"))
        .flat_map(|(_, list)| list.iter())
        .map(|p| (p.name.clone(), p.props["speed"].clone()))
        .collect()
}

#[tokio::test]
async fn a_replaced_stack_comes_back_when_the_preset_save_fails() {
    let (router, app, home, folder, _engine) = build();
    seed_stack(&app, one_layer_stack("Sunset", "solid"));
    // A folder where `effects.json` goes: the preset save, which comes after the stack, fails.
    std::fs::create_dir_all(home.path.join("effects.json")).unwrap();
    let body = serde_json::json!({ "pack": sky_pack_with_preset("Sunset", VALID_SKY, 10.0), "replace_stack": true });
    let (status, answer) = post_import(router, "/api/v1/stacks/import", body).await;
    assert!(!status.is_success(), "the preset save must fail: {answer}");
    let stack = app.stacks.get("stack:Sunset").expect("the person's stack is still there");
    assert_eq!(stack.layers[0].effect, "solid");
    assert_eq!(stack.layers[0].name, "Mine");
    assert!(!folder.join("sky.html").exists());
    let _ = std::fs::remove_dir_all(home.path.join("effects.json"));
}

#[tokio::test]
async fn replacing_an_effect_keeps_the_persons_presets() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "sky.html", VALID_SKY);
    app.store.write().await.effects.presets.insert(
        "html:sky".into(),
        vec![canvas_proto::props::Preset {
            name: "Bright".into(),
            props: number_props(90.0),
            extra: Default::default(),
        }],
    );
    let body = serde_json::json!({
        "pack": sky_pack_with_preset("Shared", VALID_SKY_V2, 10.0),
        "replace_effects": true
    });
    let (status, preview) = post_import(router.clone(), "/api/v1/stacks/import?dry_run=true", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["added_presets"][0]["saved_as"], "Bright 2", "the preview says what comes in: {preview}");
    let (status, answer) = post_import(router.clone(), "/api/v1/stacks/import", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    use canvas_proto::props::PropValue::Number;
    let expected = vec![("Bright".to_string(), Number(90.0)), ("Bright 2".to_string(), Number(10.0))];
    assert_eq!(speeds(&app).await, expected);
    // The same file again adds nothing.
    let mut again = body;
    again["rename_to"] = serde_json::json!("Shared again");
    let (status, answer) = post_import(router, "/api/v1/stacks/import", again).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(speeds(&app).await, expected);
}

/// Waits until the import has saved its stack and its preset, or gives up after ten seconds.
async fn saved_with_its_preset(app: &App, stack: &str) {
    for _ in 0..200 {
        if app.stacks.get(stack).is_some() && !speeds(app).await.is_empty() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn an_import_finishes_after_the_request_is_gone() {
    let (router, app, _home, folder, _engine) = build();
    let body = serde_json::json!({ "pack": sky_pack_with_preset("Left", VALID_SKY, 10.0) }).to_string();
    let held = app.scene.lock().await;
    let request = router.oneshot(req_post("/api/v1/stacks/import", &body));
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(5), request).await.is_err(),
        "the import waits for the scene lock"
    );
    drop(held);
    saved_with_its_preset(&app, "stack:Left").await;
    assert!(app.stacks.get("stack:Left").is_some(), "the stack was saved");
    assert_eq!(speeds(&app).await.len(), 1);
    assert!(folder.join("sky.html").exists());
}

#[tokio::test]
async fn an_effect_id_takes_the_name_of_the_file_on_disk() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "Sky.html", VALID_SKY);
    for (stack, html, replace) in [("Reused", VALID_SKY, false), ("Replaced", VALID_SKY_V2, true)] {
        let pack = basic_pack(stack, "html:sky", serde_json::json!([{ "file_name": "sky.html", "html": html }]));
        let body = serde_json::json!({ "pack": pack, "replace_effects": replace });
        let (status, answer) = post_import(router.clone(), "/api/v1/stacks/import", body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(app.stacks.get(&format!("stack:{stack}")).unwrap().layers[0].effect, "html:Sky", "{stack}");
    }
}

#[tokio::test]
async fn an_edited_copy_of_a_built_in_effect_travels_under_its_own_name() {
    let (router, app, _home, folder, _engine) = build();
    let edited = VALID_SKY.replace("<title>My Sky</title>", "<title>Ink Drop</title>");
    seed_user_effect(&app, &folder, "ink-drop.html", &edited);
    seed_stack(&app, one_layer_stack("Inky", "html:ink-drop"));
    let resp = router.oneshot(req_get("/api/v1/stacks/stack%3AInky/export")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let pack = read_json(resp).await;
    assert_eq!(pack["effects"][0]["file_name"], "my-ink-drop.html", "{pack}");
    assert_eq!(pack["stack"]["layers"][0]["effect"], "html:my-ink-drop");

    let (router, app, _home, folder, _engine) = build();
    let (status, answer) = post_import(router, "/api/v1/stacks/import", serde_json::json!({ "pack": pack })).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(std::fs::read_to_string(folder.join("my-ink-drop.html")).unwrap().contains("#50aaff"));
    assert_eq!(app.stacks.get("stack:Inky").unwrap().layers[0].effect, "html:my-ink-drop");
}

#[tokio::test]
async fn export_refuses_a_file_that_import_would_refuse() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "Rain (v2).html", VALID_SKY);
    seed_stack(&app, one_layer_stack("Wet", "html:Rain (v2)"));
    let resp = router.oneshot(req_get("/api/v1/stacks/stack%3AWet/export")).await.unwrap();
    let status = resp.status();
    let answer = read_json(resp).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer["message"].as_str().unwrap_or_default().contains("Rain (v2).html"), "{answer}");
}

#[tokio::test]
async fn the_preview_of_a_taken_name_shows_the_errors_import_would_give() {
    let (router, app, _home, _folder, _engine) = build();
    seed_stack(&app, one_layer_stack("Sunset", "solid"));
    let mut pack = basic_pack("Sunset", "solid", serde_json::json!([]));
    let layer = pack["stack"]["layers"][0].clone();
    pack["stack"]["layers"] = (1..=20)
        .map(|n| {
            let mut l = layer.clone();
            l["id"] = serde_json::json!(format!("l{n}"));
            l["area"] = serde_json::json!({ "kind": "device", "device_kind": "keyboard" });
            l
        })
        .collect();
    let (status, answer) =
        post_import(router, "/api/v1/stacks/import?dry_run=true", serde_json::json!({ "pack": pack })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer.to_string().contains("at most 8 layers"), "{answer}");
}

// ---------------------------------------------------------------- the stack is saved last (#1165)

use canvas_daemon::storage::write_gate_in;

/// The file names in the effects folder, set-aside and temp files included.
fn folder_names(folder: &Path) -> Vec<String> {
    snapshot_effects_dir(folder).into_keys().collect()
}

#[tokio::test]
async fn a_failed_preset_save_never_touches_the_stack() {
    let (router, app, home, folder, _engine) = build();
    let mine = seed_stack(&app, one_layer_stack("Sunset", "solid"));
    seed_user_effect(&app, &folder, "sky.html", VALID_SKY);
    write_gate_in(&home.path).fail_write_of(home.path.join("effects.json"));
    let body = serde_json::json!({
        "pack": sky_pack_with_preset("Sunset", VALID_SKY_V2, 10.0),
        "replace_stack": true, "replace_effects": true
    });
    let (status, answer) = post_import(router, "/api/v1/stacks/import", body).await;
    assert!(!status.is_success(), "{answer}");
    assert_eq!(app.stacks.get("stack:Sunset").unwrap(), mine, "not written, so the rev is the same");
    assert_eq!(std::fs::read_to_string(folder.join("sky.html")).unwrap(), VALID_SKY);
    assert_eq!(folder_names(&folder), ["sky.html"]);
}

#[tokio::test]
async fn the_stack_survives_when_both_saves_fail() {
    let (router, app, home, _folder, _engine) = build();
    seed_stack(&app, one_layer_stack("Sunset", "solid"));
    let gate = write_gate_in(&home.path);
    // The third write is the one that would put a replaced stack back.
    gate.fail_write_at(3);
    gate.fail_write_of(home.path.join("effects.json"));
    let body = serde_json::json!({ "pack": sky_pack_with_preset("Sunset", VALID_SKY, 10.0), "replace_stack": true });
    let (status, answer) = post_import(router, "/api/v1/stacks/import", body).await;
    assert!(!status.is_success(), "{answer}");
    assert_eq!(app.stacks.get("stack:Sunset").unwrap().layers[0].effect, "solid");
}

#[tokio::test]
async fn a_failed_stack_save_keeps_additions_to_your_effects_and_drops_the_rest() {
    let (router, app, home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "sky.html", VALID_SKY);
    write_gate_in(&home.path).fail_write_of(home.path.join("stacks.json"));
    let mut pack = sky_pack_with_preset("Night", VALID_SKY, 10.0);
    pack["effects"] = serde_json::json!([
        { "file_name": "sky.html", "html": VALID_SKY },
        { "file_name": "new-sky.html", "html": VALID_SKY_V2.replace("My Sky", "New Sky") }
    ]);
    pack["stack"]["layers"][0]["mask"] = serde_json::json!({ "effect": "html:new-sky" });
    pack["presets"]["html:new-sky"] = serde_json::json!([{ "name": "Dim", "props": number_props(5.0) }]);
    let (status, answer) = post_import(router, "/api/v1/stacks/import", serde_json::json!({ "pack": pack })).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
    assert!(app.stacks.get("stack:Night").is_none());
    assert_eq!(folder_names(&folder), ["sky.html"]);
    assert_eq!(speeds(&app).await.len(), 1, "the preset added to your effect stays");
    let store = app.store.read().await;
    assert!(!store.effects.presets.contains_key("html:new-sky"), "{:?}", store.effects.presets);
    let on_disk = std::fs::read_to_string(home.path.join("effects.json")).unwrap();
    assert!(on_disk.contains("Bright") && !on_disk.contains("Dim"), "{on_disk}");
}

#[tokio::test]
async fn an_effect_that_cannot_be_put_back_is_named_in_the_answer() {
    let (router, app, home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "sky.html", VALID_SKY);
    let gate = write_gate_in(&home.path);
    gate.fail_write_of(home.path.join("stacks.json"));
    gate.fail_rename_of(folder.join("sky.html"));
    let pack = basic_pack("Night", "html:sky", serde_json::json!([{ "file_name": "sky.html", "html": VALID_SKY_V2 }]));
    let body = serde_json::json!({ "pack": pack, "replace_effects": true });
    let (status, answer) = post_import(router, "/api/v1/stacks/import", body).await;
    assert!(!status.is_success(), "{answer}");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("sky.html.before-import"), "{answer}");
    assert_eq!(std::fs::read_to_string(folder.join("sky.html.before-import")).unwrap(), VALID_SKY);
    app.user_effects.rescan(&folder);
    let ids: Vec<String> = app.user_effects.schemas().into_iter().map(|s| s.id).collect();
    assert_eq!(ids.iter().filter(|id| id.to_ascii_lowercase().contains("sky")).count(), 1, "{ids:?}");
}

#[tokio::test]
async fn a_replaced_effect_leaves_no_second_file_behind() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "sky.html", VALID_SKY);
    let pack = basic_pack("Night", "html:sky", serde_json::json!([{ "file_name": "sky.html", "html": VALID_SKY_V2 }]));
    let body = serde_json::json!({ "pack": pack, "replace_effects": true });
    let (status, answer) = post_import(router, "/api/v1/stacks/import", body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(std::fs::read_to_string(folder.join("sky.html")).unwrap(), VALID_SKY_V2);
    assert_eq!(folder_names(&folder), ["sky.html"]);
}

#[tokio::test]
async fn a_stack_saved_while_the_import_runs_wins() {
    for replace in [false, true] {
        let (router, app, _home, folder, _engine) = build();
        if replace {
            seed_stack(&app, one_layer_stack("Sunset", "solid"));
        }
        let body = serde_json::json!({
            "pack": sky_pack_with_preset("Sunset", VALID_SKY, 10.0),
            "replace_stack": replace
        })
        .to_string();
        let held = app.scene.lock().await;
        let mut request = tokio::spawn(router.oneshot(req_post("/api/v1/stacks/import", &body)));
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(5), &mut request).await.is_err(),
            "the import waits for the scene lock"
        );
        let mut theirs = one_layer_stack("Sunset", "solid");
        theirs.layers[0].name = "Saved meanwhile".into();
        let theirs = seed_stack(&app, theirs);
        drop(held);
        let response = request.await.unwrap().unwrap();
        let status = response.status();
        let answer = read_json(response).await;
        assert_eq!(status, StatusCode::CONFLICT, "replace={replace}: {answer}");
        assert!(answer["message"].as_str().unwrap_or_default().contains("saved while"), "{answer}");
        assert_eq!(app.stacks.get("stack:Sunset").unwrap(), theirs);
        assert!(!folder.join("sky.html").exists());
        assert!(speeds(&app).await.is_empty());
    }
}

#[tokio::test]
async fn a_preview_shows_a_replacement_only_once_it_is_chosen() {
    let (router, app, _home, folder, _engine) = build();
    seed_user_effect(&app, &folder, "sky.html", VALID_SKY);
    let mut body = serde_json::json!({ "pack": sky_pack_with_preset("Night", VALID_SKY_V2, 10.0) });
    let (status, preview) = post_import(router.clone(), "/api/v1/stacks/import?dry_run=true", body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["effect_clashes"].as_array().unwrap().len(), 1, "{preview}");
    assert_eq!(preview["replaced_effects"], serde_json::json!([]), "{preview}");
    assert_eq!(preview["added_presets"], serde_json::json!([]), "{preview}");
    body["replace_effects"] = serde_json::json!(true);
    let (_, preview) = post_import(router, "/api/v1/stacks/import?dry_run=true", body).await;
    assert_eq!(preview["replaced_effects"], serde_json::json!(["sky.html"]), "{preview}");
    assert_eq!(preview["added_presets"][0]["name"], "Bright", "{preview}");
}
