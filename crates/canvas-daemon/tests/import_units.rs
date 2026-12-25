//! Config import: the whole import is one unit, and the imported header sizes go live.
//!
//! These tests drive the routes against the in-test fakes, with a temporary home and a held
//! disk write (no clock waits).

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::fakes::FakePipeLink;
use canvas_daemon::state::App;
use canvas_daemon::storage::{write_gate_in, Store, WriteGate};
use canvas_proto::api::routes;
use canvas_proto::config::ZONES_FILE;
use canvas_proto::device::DeviceKind;
use common::{FakeAdapter, FakeEngine};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct TempHome(std::path::PathBuf);

impl TempHome {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-import-units-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp home is created");
        Self(path)
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Rig {
    router: axum::Router,
    app: Arc<App>,
    engine: Arc<FakeEngine>,
    home: TempHome,
}

/// Every `set_zone_size` call the fake adapter saw.
type ZoneCalls = Arc<std::sync::Mutex<Vec<(canvas_proto::device::DeviceId, u32, u32)>>>;

fn build(name: &str, devices: Vec<canvas_proto::device::DeviceInfo>) -> (Rig, ZoneCalls) {
    let home = TempHome::new(name);
    let store = Store::at(&home.0);
    let engine = Arc::new(FakeEngine::default());
    let adapter = FakeAdapter::default();
    *adapter.devices.lock().unwrap() = devices.clone();
    let zone_sizes = Arc::clone(&adapter.zone_sizes);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine.clone(),
        Box::new(adapter),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.fakes = true;
    app.pipe = Arc::new(FakePipeLink::default());
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    *app.devices.try_write().expect("devices") = devices;
    let app = Arc::new(app);
    let router = api::router(app.clone());
    (Rig { router, app, engine, home }, zone_sizes)
}

fn request(method: &str, uri: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("the request builds")
}

async fn send(rig: &Rig, method: &str, uri: &str, body: &str) -> (StatusCode, serde_json::Value) {
    let response = rig
        .router
        .clone()
        .oneshot(request(method, uri, body))
        .await
        .expect("the router answers");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024)
        .await
        .expect("the body reads");
    (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
}

async fn wait_until_parked(gate: &WriteGate) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.wait_until_entered(Duration::ZERO) {
        assert!(Instant::now() < deadline, "no write reached the gate");
        tokio::task::yield_now().await;
    }
}

/// A-201: a client that goes away while the files are written still gets the files taken into
/// memory and applied; the next save cannot write the old setup back over the import.
#[tokio::test]
async fn a_closed_import_still_takes_the_files_into_memory_and_applies_them() {
    let (rig, _zones) = build("closed-import", Vec::new());
    let (status, mut bundle) = send(&rig, "GET", routes::CONFIG_EXPORT, "").await;
    assert_eq!(status, StatusCode::OK);
    bundle["settings"]["brightness"] = serde_json::json!(40);
    let body = bundle.to_string();

    let gate = write_gate_in(&rig.home.0);
    gate.hold();
    let import = {
        let router = rig.router.clone();
        let body = body.clone();
        tokio::spawn(async move {
            router.oneshot(request("POST", routes::CONFIG_IMPORT, &body)).await.expect("the router answers")
        })
    };
    wait_until_parked(&gate).await;
    // The client goes away while the files are being written.
    import.abort();
    assert!(import.await.is_err(), "the request task was cancelled");
    gate.release();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let in_memory = rig.app.store.read().await.config.settings.brightness;
        let lit = rig.engine.brightness.load(Ordering::SeqCst) as u8;
        let on_disk = Store::load_from(&rig.home.0).config.settings.brightness;
        if in_memory == 40 && lit == 40 && on_disk == 40 {
            break;
        }
        if Instant::now() >= deadline {
            panic!(
                "the closed import left memory={in_memory}, lights={lit}, disk={on_disk}; all three must hold 40"
            );
        }
        tokio::task::yield_now().await;
    }

    // An ordinary save after the import keeps the imported value.
    let (status, _) = send(&rig, "POST", routes::ONBOARDING_COMPLETE, "{}").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(Store::load_from(&rig.home.0).config.settings.brightness, 40);
}

/// A-031: the imported header sizes become the live sizes at once, and the devices take them.
#[tokio::test]
async fn imported_header_sizes_go_to_the_live_map_and_the_devices() {
    let devices = vec![
        common::device("a", DeviceKind::LedStrip, 10),
        common::device("b", DeviceKind::LedStrip, 20),
        common::device("c", DeviceKind::LedStrip, 25),
    ];
    let (rig, zone_calls) = build("header-sizes", devices.clone());
    *rig.app.zones.write().await = std::collections::BTreeMap::from([
        ("fake:a".to_string(), std::collections::BTreeMap::from([(0, 10)])),
        ("fake:b".to_string(), std::collections::BTreeMap::from([(0, 20)])),
    ]);
    let (status, mut bundle) = send(&rig, "GET", routes::CONFIG_EXPORT, "").await;
    assert_eq!(status, StatusCode::OK);
    bundle["zones"]["sizes"] = serde_json::json!({
        "fake:a": { "0": 30 },
        "fake:b": { "0": 40 }
    });
    let (status, answer) = send(&rig, "POST", routes::CONFIG_IMPORT, &bundle.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let live = rig.app.zones.read().await.clone();
    assert_eq!(live.get("fake:a").and_then(|z| z.get(&0)), Some(&30), "{live:?}");
    assert_eq!(live.get("fake:b").and_then(|z| z.get(&0)), Some(&40), "{live:?}");
    let calls = zone_calls.lock().unwrap().clone();
    assert!(calls.iter().any(|(d, z, l)| d.0 == "fake:a" && *z == 0 && *l == 30), "{calls:?}");
    assert!(calls.iter().any(|(d, z, l)| d.0 == "fake:b" && *z == 0 && *l == 40), "{calls:?}");
    let live_devices = rig.app.devices.read().await.clone();
    let count = |id: &str| {
        live_devices
            .iter()
            .find(|d| d.id.0 == id)
            .map(|d| d.zones[0].led_count)
    };
    assert_eq!(count("fake:a"), Some(30), "the devices took the imported size: {live_devices:?}");
    assert_eq!(count("fake:b"), Some(40), "the devices took the imported size: {live_devices:?}");

    // The next resize saves from the imported live map, not from the machine's old sizes.
    let (status, answer) = send(&rig, "PATCH", "/api/v1/devices/fake:c/zones/0", r#"{"led_count":35}"#).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let saved: serde_json::Value = serde_json::from_slice(
        &std::fs::read(rig.home.0.join(ZONES_FILE)).expect("zones.json is written"),
    )
    .expect("zones.json parses");
    assert_eq!(saved["sizes"]["fake:a"]["0"], 30, "the imported size: {saved}");
    assert_eq!(saved["sizes"]["fake:b"]["0"], 40, "the imported size survived the next resize: {saved}");
    assert_eq!(saved["sizes"]["fake:c"]["0"], 35, "the new resize: {saved}");
}

/// While the import waits for OpenRGB to take the header sizes, a scene change still goes through.
#[tokio::test]
async fn a_scene_change_does_not_wait_for_openrgb_during_an_import() {
    let (rig, _zones) = build("slow-openrgb", vec![common::device("a", DeviceKind::LedStrip, 10)]);
    let (_, mut bundle) = send(&rig, "GET", routes::CONFIG_EXPORT, "").await;
    let before = rig.app.store.read().await.config.settings.brightness;
    bundle["settings"]["brightness"] = serde_json::json!(41);
    bundle["zones"]["sizes"] = serde_json::json!({ "fake:a": { "0": 30 } });
    let scene = rig.app.store.read().await.scenes.active.clone();

    let busy = rig.app.adapter.lock().await;
    let import = {
        let router = rig.router.clone();
        let body = bundle.to_string();
        tokio::spawn(async move {
            router.oneshot(request("POST", routes::CONFIG_IMPORT, &body)).await.expect("the router answers")
        })
    };
    // The import has the new sizes and now waits for the adapter.
    while rig.app.zones.read().await.is_empty() {
        tokio::task::yield_now().await;
    }
    let body = serde_json::json!({ "id": scene }).to_string();
    let (status, answer) = send(&rig, "PUT", routes::SCENE_ACTIVE, &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        rig.app.store.read().await.config.settings.brightness,
        before,
        "the scene change was answered only after the import had waited for OpenRGB"
    );
    drop(busy);
    assert_eq!(import.await.expect("the import finished").status(), StatusCode::OK);
    assert_eq!(rig.app.store.read().await.config.settings.brightness, 41);
}
