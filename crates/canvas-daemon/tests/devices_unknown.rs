//! `GET /api/v1/devices/unknown` (#1162) through the real router, on fakes.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_adapters::inventory::{FakeHidListing, HidSeen};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_proto::device::{DeviceBus, UnknownDevicesResponse};
use common::{FakeAdapter, FakeEngine};
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

async fn build_app(listed: Vec<HidSeen>, openrgb_devices: Vec<canvas_proto::DeviceInfo>) -> Arc<App> {
    let home = std::env::temp_dir().join(format!(
        "canvas-rgb-devices-unknown-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("temp home");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::at(&home),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.hid_listing = Arc::new(FakeHidListing { devices: listed });
    app.set_scrubber(canvas_diag::scrub::Scrubber::new(
        Some(concat!("C:\\", "Use", "rs\\Alice").to_string()),
        Some("Alice".to_string()),
        Some("ALICE-RIG".to_string()),
    ));
    let app = Arc::new(app);
    if !openrgb_devices.is_empty() {
        *app.devices.write().await = openrgb_devices;
    }
    app
}

#[tokio::test]
async fn unknown_devices_route_requires_the_api_token() {
    let app = build_app(vec![], vec![]).await;
    let request = Request::builder()
        .uri("/api/v1/devices/unknown")
        .header("host", "127.0.0.1:9430")
        .body(Body::empty())
        .unwrap();
    let response = api::router(app).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn unknown_devices_route_scrubs_product_filters_supported_and_omits_identifiers() {
    let listed = vec![
        // Supported built-in (MonsGeek) -> left out
        HidSeen {
            vid: 0x3151,
            pid: 0x4015,
            release: 0x0100,
            interface: 2,
            usage_page: 0xFFFF,
            usage: 0x0002,
            product: "MonsGeek Keyboard".into(),
            bus: DeviceBus::Usb,
        },
        // OpenRGB-controlled -> left out
        HidSeen {
            vid: 0x0B05,
            pid: 0x19AF,
            release: 0x0100,
            interface: 0,
            usage_page: 0xFF72,
            usage: 0x00A1,
            product: "Aura Controller".into(),
            bus: DeviceBus::Usb,
        },
        // Candidate with fake Windows user name and PC name in product string -> scrubbed
        HidSeen {
            vid: 0x1234,
            pid: 0x5678,
            release: 0x0200,
            interface: 0,
            usage_page: 0x0001,
            usage: 0x0006,
            product: "Alice Gaming Keyboard on ALICE-RIG".into(),
            bus: DeviceBus::Usb,
        },
        // Second interface of same device -> merged into one entry
        HidSeen {
            vid: 0x1234,
            pid: 0x5678,
            release: 0x0200,
            interface: 1,
            usage_page: 0xFF00,
            usage: 0x0001,
            product: "Alice Gaming Keyboard on ALICE-RIG".into(),
            bus: DeviceBus::Usb,
        },
        // Ambiguous -> other
        HidSeen {
            vid: 0x4321,
            pid: 0x8765,
            release: 0x0100,
            interface: 0,
            usage_page: 0x000C,
            usage: 0x0001,
            product: "Desk Knob".into(),
            bus: DeviceBus::Bluetooth,
        },
        // Noise -> excluded
        HidSeen {
            vid: 0x046D,
            pid: 0x082D,
            release: 0x0010,
            interface: 0,
            usage_page: 0xFF00,
            usage: 0x0001,
            product: "HD Pro Webcam".into(),
            bus: DeviceBus::Usb,
        },
    ];
    let mut openrgb = common::device("Aura", canvas_proto::DeviceKind::Motherboard, 10);
    openrgb.adapter = "openrgb".into();
    openrgb.serial = "FAKE-SERIAL-9999".into();
    openrgb.location =
        r"HID: \\?\HID#VID_0B05&PID_19AF&MI_00#9&fake-path&{deadbeef-1234-5678-9abc-def012345678}"
            .into();
    let app = build_app(listed, vec![openrgb]).await;

    let request = Request::builder()
        .uri("/api/v1/devices/unknown")
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let response = api::router(app).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(!text.to_ascii_lowercase().contains("alice"), "user name leaked: {text}");
    assert!(!text.to_ascii_lowercase().contains("alice-rig"), "PC name leaked: {text}");
    assert!(!text.contains("FAKE-SERIAL-9999"), "serial leaked: {text}");
    assert!(!text.contains("fake-path"), "device path leaked: {text}");
    assert!(!text.contains("deadbeef-1234-5678-9abc-def012345678"), "container id leaked: {text}");
    assert!(!text.contains("serial"), "serial key leaked: {text}");
    assert!(!text.contains("path"), "path key leaked: {text}");
    assert!(!text.contains("container"), "container key leaked: {text}");

    let parsed: UnknownDevicesResponse = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed.devices.len(), 1);
    assert_eq!(parsed.devices[0].product, "<user> Gaming Keyboard on <machine>");
    assert_eq!(parsed.devices[0].interfaces.len(), 2);
    assert_eq!(parsed.other.len(), 1);
    assert_eq!(parsed.other[0].product, "Desk Knob");
}
