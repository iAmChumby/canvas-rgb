//! Integration tests for untested drivers (#1168) using a fake driver that never ships.

use crate::common;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_adapters::inventory::{FakeHidListing, HidSeen};
use canvas_adapters::untested::{
    driver_device_id, DriverOpener, Guarded, PacketShape, RawTransport, UntestedDriver,
};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_daemon::untested::UntestedManager;
use canvas_proto::device::{DeviceBus, DeviceId, DeviceInfo, DeviceKind, DriversResponse, UntestedDriverInfo, ZoneInfo, ZoneKind};
use canvas_proto::traits::{AdapterError, DeviceAdapter};
use canvas_proto::Rgb8;
use common::{FakeAdapter, FakeEngine};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const FAKE_SHAPES: &[PacketShape] = &[PacketShape {
    report_id: 0x00,
    prefix: &[0x0E],
    len: 5,
    source: "Test fixture: volatile color command, forgotten when unplugged",
}];

struct FakeRaw {
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
    closed: Arc<AtomicBool>,
}

impl RawTransport for FakeRaw {
    fn send_feature(&mut self, data: &[u8]) -> Result<(), String> {
        self.sent.lock().unwrap().push(data.to_vec());
        Ok(())
    }
    fn send_output(&mut self, data: &[u8]) -> Result<(), String> {
        self.sent.lock().unwrap().push(data.to_vec());
        Ok(())
    }
    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        self.sent.lock().unwrap().push(data.to_vec());
        Ok(())
    }
    fn get_feature(&mut self, _buf: &mut [u8]) -> Result<usize, String> { Ok(0) }
    fn read_timeout(&mut self, _buf: &mut [u8], _timeout_ms: i32) -> Result<usize, String> { Ok(0) }
}

impl Drop for FakeRaw {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

struct TestOpener {
    opens: Arc<AtomicUsize>,
    fail_open: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<String>>>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
    closed: Arc<AtomicBool>,
}

impl DriverOpener for TestOpener {
    fn open(&self, _driver: &UntestedDriver) -> Result<Box<dyn RawTransport>, String> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        self.events.lock().unwrap().push("driver_open".into());
        if self.fail_open.load(Ordering::SeqCst) {
            return Err("simulated open failure".into());
        }
        Ok(Box::new(FakeRaw {
            sent: Arc::clone(&self.sent),
            closed: Arc::clone(&self.closed),
        }))
    }
}

struct FakeUntestedAdapter {
    guarded: Guarded,
    connected: bool,
}

#[async_trait]
impl DeviceAdapter for FakeUntestedAdapter {
    fn name(&self) -> &'static str { "fake-untested" }
    fn capabilities(&self) -> canvas_proto::device::AdapterCapabilities {
        canvas_proto::device::AdapterCapabilities::default()
    }
    async fn connect(&mut self) -> Result<(), AdapterError> {
        self.connected = true;
        Ok(())
    }
    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        self.connected = false;
        Ok(())
    }
    fn is_connected(&self) -> bool { self.connected }
    async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError> {
        Ok(vec![DeviceInfo {
            id: driver_device_id("fake-kb"),
            name: "Fake Keyboard".into(),
            vendor: "FakeCorp".into(),
            kind: DeviceKind::Keyboard,
            adapter: "untested".into(),
            adapter_index: 0,
            serial: String::new(),
            location: String::new(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "Keys".into(),
                kind: ZoneKind::Single,
                led_count: 1,
                min_leds: 1,
                max_leds: 1,
                resizable: false,
            }],
            connected: self.connected,
        }])
    }
    async fn write_frame(&mut self, _device: &DeviceId, colors: &[Rgb8]) -> Result<(), AdapterError> {
        let c = colors.first().copied().unwrap_or(Rgb8::BLACK);
        self.guarded
            .send_feature(&[0x00, 0x0E, c.r, c.g, c.b])
            .map_err(|e| AdapterError::Io(std::io::Error::other(e)))
    }
    async fn set_zone_size(&mut self, _d: &DeviceId, _z: u32, _l: u32) -> Result<(), AdapterError> {
        Err(AdapterError::Unsupported("not supported"))
    }
    async fn identify(&mut self, _d: &DeviceId, _z: u32, _l: u32) -> Result<(), AdapterError> {
        Err(AdapterError::Unsupported("not supported"))
    }
    async fn read_back(&mut self, _d: &DeviceId) -> Result<Vec<Rgb8>, AdapterError> { Ok(vec![]) }
}

fn build_fake(guarded: Guarded) -> Box<dyn DeviceAdapter> {
    Box::new(FakeUntestedAdapter { guarded, connected: false })
}

const FAKE_DRIVERS: &[UntestedDriver] = &[UntestedDriver {
    id: "fake-kb",
    name: "Fake Keyboard",
    vendor: "FakeCorp",
    vid: 0xCAFE,
    pid: 0x1234,
    usage_page: 0xFF00,
    shapes: FAKE_SHAPES,
    tested_releases: &[],
    build: build_fake,
}];

fn hid_entry(release: u16) -> HidSeen {
    HidSeen {
        vid: 0xCAFE,
        pid: 0x1234,
        release,
        interface: 2,
        usage_page: 0xFF00,
        usage: 0x0001,
        product: "Fake Keyboard".into(),
        bus: DeviceBus::Usb,
    }
}

fn openrgb_copy() -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(r"openrgb:HID: \\?\HID#VID_CAFE&PID_1234&MI_02#9&fake".into()),
        name: "Fake Keyboard".into(),
        vendor: "FakeCorp".into(),
        kind: DeviceKind::Keyboard,
        adapter: "openrgb".into(),
        adapter_index: 0,
        serial: String::new(),
        location: r"HID: \\?\HID#VID_CAFE&PID_1234&MI_02#9&fake".into(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "Keys".into(),
            kind: ZoneKind::Single,
            led_count: 1,
            min_leds: 1,
            max_leds: 1,
            resizable: false,
        }],
        connected: true,
    }
}

fn temp_home(label: &str) -> std::path::PathBuf {
    let home = std::env::temp_dir().join(format!(
        "canvas-rgb-untested-{label}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("temp home");
    home
}

struct Rig {
    app: Arc<App>,
    opens: Arc<AtomicUsize>,
    fail_open: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
}

async fn make_rig(
    home: std::path::PathBuf,
    listed: Vec<HidSeen>,
    devices: Vec<DeviceInfo>,
) -> Rig {
    let opens = Arc::new(AtomicUsize::new(0));
    let fail_open = Arc::new(AtomicBool::new(false));
    let events = Arc::new(Mutex::new(Vec::new()));
    let sent = Arc::new(Mutex::new(Vec::new()));
    let closed = Arc::new(AtomicBool::new(false));
    let opener = Arc::new(TestOpener {
        opens: Arc::clone(&opens),
        fail_open: Arc::clone(&fail_open),
        events,
        sent,
        closed: Arc::clone(&closed),
    });
    let state_path = home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE);
    let manager = Arc::new(UntestedManager::with_table(FAKE_DRIVERS, opener, state_path, false));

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
    app.untested = manager;
    let app = Arc::new(app);
    if !devices.is_empty() {
        *app.devices.write().await = devices.clone();
        canvas_daemon::device_sync::sync_device_sinks(&app, &devices).await;
    }
    Rig { app, opens, fail_open, closed }
}

async fn get_drivers(app: Arc<App>) -> DriversResponse {
    let req = Request::builder()
        .uri("/api/v1/drivers")
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = api::router(app).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn put_driver(app: Arc<App>, id: &str, on: bool) -> (StatusCode, String) {
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/api/v1/drivers/{id}"))
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(format!(r#"{{"on":{on}}}"#)))
        .unwrap();
    let resp = api::router(app).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn absent_device_is_not_listed_and_off_never_opens() {
    let home = temp_home("absent-off");
    let rig = make_rig(home.clone(), vec![], vec![]).await;
    assert!(get_drivers(Arc::clone(&rig.app)).await.drivers.is_empty());
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0);

    let rig2 = make_rig(home, vec![hid_entry(0x0100)], vec![]).await;
    let listed = get_drivers(Arc::clone(&rig2.app)).await;
    assert_eq!(listed.drivers.len(), 1);
    assert!(!listed.drivers[0].on);
    assert_eq!(rig2.opens.load(Ordering::SeqCst), 0, "listing while off must never open");
}

#[tokio::test]
async fn corrupt_state_file_means_everything_off() {
    let home = temp_home("corrupt");
    std::fs::write(home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE), b"{broken").unwrap();
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![]).await;
    rig.app.untested.apply_saved(&rig.app).await;
    let listed = get_drivers(Arc::clone(&rig.app)).await;
    assert!(!listed.drivers[0].on);
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn turn_on_stops_openrgb_first_persists_and_turn_off_restores_openrgb() {
    let home = temp_home("handoff");
    let copy = openrgb_copy();
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![copy.clone()]).await;
    assert!(rig.app.untested.is_driven(&copy.id));

    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let info: UntestedDriverInfo = serde_json::from_str(&body).unwrap();
    assert!(info.on);
    assert!(!rig.app.untested.is_driven(&copy.id), "OpenRGB copy must be suppressed while on");
    assert!(!rig.app.device_sinks.lock().await.contains_key(&copy.id));
    assert!(rig.app.device_sinks.lock().await.contains_key(&driver_device_id("fake-kb")));

    // Saved on disk with id and release.
    let saved_text =
        std::fs::read_to_string(home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE)).unwrap();
    assert!(saved_text.contains("\"format\": 1"));
    assert!(saved_text.contains("\"id\": \"fake-kb\""));
    assert!(saved_text.contains("\"release\": 256"));

    // Turning off closes the handle and restores OpenRGB.
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", false).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let info: UntestedDriverInfo = serde_json::from_str(&body).unwrap();
    assert!(!info.on);
    assert!(rig.closed.load(Ordering::SeqCst), "driver handle must be dropped on off");
    assert!(rig.app.untested.is_driven(&copy.id), "OpenRGB copy must be driven again");
    assert!(rig.app.device_sinks.lock().await.contains_key(&copy.id));
}

#[tokio::test]
async fn failed_open_rolls_back_to_off_with_openrgb_playing_again() {
    let home = temp_home("rollback");
    let copy = openrgb_copy();
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![copy.clone()]).await;
    rig.fail_open.store(true, Ordering::SeqCst);

    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "body: {body}");
    assert!(rig.app.untested.is_driven(&copy.id), "rollback must re-allow OpenRGB");
    assert!(rig.app.device_sinks.lock().await.contains_key(&copy.id), "rollback must restore OpenRGB sink");
    assert!(!home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE).exists());
}

#[tokio::test]
async fn new_firmware_release_turns_driver_off_until_enabled_again() {
    let home = temp_home("release");
    std::fs::write(
        home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE),
        br#"{"format":1,"on":[{"id":"fake-kb","release":256}]}"#,
    )
    .unwrap();
    let rig = make_rig(home, vec![hid_entry(0x0200)], vec![]).await;
    rig.app.untested.apply_saved(&rig.app).await;
    let listed = get_drivers(Arc::clone(&rig.app)).await;
    assert!(!listed.drivers[0].on);
    assert_eq!(listed.drivers[0].changed_from_release, Some(0x0100));
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0, "changed release must never open");
}

#[tokio::test]
async fn same_maker_unmatched_openrgb_device_refuses_turn_on() {
    let home = temp_home("clash");
    let unmatched = DeviceInfo {
        id: DeviceId("openrgb:SERIAL-999".into()),
        name: "Fake Board".into(),
        vendor: "FakeCorp".into(),
        kind: DeviceKind::Motherboard,
        adapter: "openrgb".into(),
        adapter_index: 0,
        serial: String::new(),
        location: String::new(),
        zones: vec![],
        connected: true,
    };
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![unmatched]).await;
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert!(body.contains("FakeCorp"), "must explain why: {body}");
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0, "refused turn-on must never open");
}

#[tokio::test]
async fn drivers_route_requires_auth_token() {
    let home = temp_home("auth");
    let rig = make_rig(home, vec![], vec![]).await;
    let req = Request::builder()
        .uri("/api/v1/drivers")
        .header("host", "127.0.0.1:9430")
        .body(Body::empty())
        .unwrap();
    let resp = api::router(rig.app).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}
