//! Integration tests for untested drivers (#1168) using a fake driver that never ships.

use crate::common;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_adapters::inventory::{HidListing, HidSeen};
use canvas_adapters::untested::{
    driver_device_id, DriverOpener, Guarded, PacketKind, PacketShape, RawTransport, UntestedDriver,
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
    kind: PacketKind::Feature,
    report_id: 0x00,
    prefix: &[0x0E],
    len: 5,
    source: "Test fixture: volatile color command, forgotten when unplugged",
}];

/// The test's hand on the fake device and the daemon around it.
#[derive(Default)]
struct Probe {
    /// Sends fail, as they do on the handle of an unplugged device.
    dead: AtomicBool,
    /// The device sinks that existed each time the driver opened the device.
    sinks_at_open: Mutex<Vec<Vec<DeviceId>>>,
    app: std::sync::OnceLock<std::sync::Weak<App>>,
}

struct FakeRaw {
    probe: Arc<Probe>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
    closed: Arc<AtomicBool>,
}

impl RawTransport for FakeRaw {
    fn send_feature(&mut self, data: &[u8]) -> Result<(), String> {
        if self.probe.dead.load(Ordering::SeqCst) {
            return Err("the device is gone".into());
        }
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
    probe: Arc<Probe>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
    closed: Arc<AtomicBool>,
}

impl DriverOpener for TestOpener {
    fn open(&self, _driver: &UntestedDriver, _release: u16) -> Result<Box<dyn RawTransport>, String> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        if let Some(app) = self.probe.app.get().and_then(std::sync::Weak::upgrade) {
            let sinks = app.device_sinks.blocking_lock().keys().cloned().collect();
            self.probe.sinks_at_open.lock().unwrap().push(sinks);
        }
        if self.fail_open.load(Ordering::SeqCst) {
            return Err("simulated open failure".into());
        }
        Ok(Box::new(FakeRaw {
            probe: Arc::clone(&self.probe),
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
    probe: Arc<Probe>,
    hid: Arc<SwapListing>,
    engine: Arc<FakeEngine>,
}

/// A HID listing the test can change, as plugging and unplugging does.
#[derive(Default)]
struct SwapListing(Mutex<Vec<HidSeen>>);

impl HidListing for SwapListing {
    fn list(&self) -> Result<Vec<HidSeen>, String> {
        Ok(self.0.lock().unwrap().clone())
    }
}

/// The fake driver with its device plugged in, for a test that needs one that works.
pub(crate) fn plugged_in_driver(home: &std::path::Path) -> (Arc<UntestedManager>, Arc<dyn HidListing>) {
    let opener = Arc::new(TestOpener {
        opens: Arc::default(),
        fail_open: Arc::default(),
        probe: Arc::default(),
        sent: Arc::default(),
        closed: Arc::default(),
    });
    let state_path = home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE);
    let manager = UntestedManager::with_table(FAKE_DRIVERS, opener, state_path, false);
    (Arc::new(manager), Arc::new(SwapListing(Mutex::new(vec![hid_entry(0x0100)]))))
}

async fn make_rig(
    home: std::path::PathBuf,
    listed: Vec<HidSeen>,
    devices: Vec<DeviceInfo>,
) -> Rig {
    make_rig_on(home, listed, devices, Box::new(FakeAdapter::default())).await
}

/// Makes an adapter one the app can be handed: no mode to set again, no OpenRGB lane.
macro_rules! app_adapter {
    ($name:ty) => {
        impl canvas_adapters::resume::ResumeBehavior for $name {
            fn on_resume(&self) -> canvas_adapters::resume::OnResume {
                canvas_adapters::resume::OnResume::NothingToRestore
            }
        }
        impl canvas_adapters::frame_lane::FrameLane for $name {
            fn frame_lane(&self) -> Option<canvas_adapters::openrgb::OpenRgbAdapter> {
                None
            }
        }
    };
}

async fn make_rig_on<A>(
    home: std::path::PathBuf,
    listed: Vec<HidSeen>,
    devices: Vec<DeviceInfo>,
    adapter: Box<A>,
) -> Rig
where
    A: DeviceAdapter
        + canvas_adapters::resume::ResumeBehavior
        + canvas_adapters::frame_lane::FrameLane
        + 'static,
{
    let opens = Arc::new(AtomicUsize::new(0));
    let fail_open = Arc::new(AtomicBool::new(false));
    let probe = Arc::new(Probe::default());
    let sent = Arc::new(Mutex::new(Vec::new()));
    let closed = Arc::new(AtomicBool::new(false));
    let opener = Arc::new(TestOpener {
        opens: Arc::clone(&opens),
        fail_open: Arc::clone(&fail_open),
        probe: Arc::clone(&probe),
        sent,
        closed: Arc::clone(&closed),
    });
    let state_path = home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE);
    let manager = Arc::new(UntestedManager::with_table(FAKE_DRIVERS, opener, state_path, false));

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let engine = Arc::new(FakeEngine::default());
    let mut app = App::new(
        canvas_daemon::storage::Store::at(&home),
        engine.clone(),
        adapter,
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    let hid = Arc::new(SwapListing(Mutex::new(listed)));
    app.hid_listing = hid.clone();
    app.untested = manager;
    let app = Arc::new(app);
    if !devices.is_empty() {
        *app.devices.write().await = devices.clone();
        canvas_daemon::device_sync::sync_device_sinks(&app, &devices).await;
    }
    let _ = probe.app.set(Arc::downgrade(&app));
    Rig { app, opens, fail_open, closed, probe, hid, engine }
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
    canvas_daemon::device_sync::apply_devices(&rig.app, vec![]).await;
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
    let at_open = rig.probe.sinks_at_open.lock().unwrap().clone();
    assert!(
        !at_open[0].contains(&copy.id),
        "OpenRGB must be stopped before the driver opens: {at_open:?}"
    );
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
    canvas_daemon::device_sync::apply_devices(&rig.app, vec![]).await;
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

const SAVED_ON: &[u8] = br#"{"format":1,"on":[{"id":"fake-kb","release":256}]}"#;

fn saved_on(label: &str) -> std::path::PathBuf {
    let home = temp_home(label);
    std::fs::write(home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE), SAVED_ON).unwrap();
    home
}

fn saved_text(home: &std::path::Path) -> String {
    std::fs::read_to_string(home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE)).unwrap()
}

/// OpenRGB's entry for the same keyboard when it has a serial number: the id holds the serial.
fn openrgb_serial_copy() -> DeviceInfo {
    DeviceInfo {
        id: DeviceId("openrgb:SN-0001".into()),
        serial: "SN-0001".into(),
        ..openrgb_copy()
    }
}

/// A device of the same maker with no VID:PID anywhere.
fn openrgb_unmatched() -> DeviceInfo {
    DeviceInfo {
        id: DeviceId("openrgb:SERIAL-999".into()),
        location: String::new(),
        name: "Fake Board".into(),
        ..openrgb_copy()
    }
}

async fn driver_runs(app: &App) -> bool {
    app.device_sinks.lock().await.contains_key(&driver_device_id("fake-kb"))
}

/// Waits for `id`'s frame sink, up to a hang guard of 30 s.
async fn sink_appears(app: &App, id: &DeviceId) -> bool {
    for _ in 0..3000 {
        if app.device_sinks.lock().await.contains_key(id) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    false
}

async fn rows_of_driver(app: &App) -> usize {
    let key = driver_device_id("fake-kb");
    app.devices.read().await.iter().filter(|d| d.id == key).count()
}

#[tokio::test]
async fn a_device_whose_openrgb_id_is_its_serial_is_taken_from_openrgb_too() {
    let home = temp_home("serial");
    let copy = openrgb_serial_copy();
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![copy.clone()]).await;
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(!rig.app.untested.is_driven(&copy.id));
    assert!(!rig.app.device_sinks.lock().await.contains_key(&copy.id), "two programs drive it");
    assert!(!rig.app.devices.read().await.iter().any(|d| d.id == copy.id));

    // OpenRGB lists it again, as a refresh does.
    canvas_daemon::device_sync::apply_devices(&rig.app, vec![copy.clone()]).await;
    assert!(!rig.app.device_sinks.lock().await.contains_key(&copy.id), "two programs drive it");
    assert!(!rig.app.devices.read().await.iter().any(|d| d.id == copy.id));
    assert_eq!(rows_of_driver(&rig.app).await, 1);

    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", false).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(rig.app.untested.is_driven(&copy.id), "OpenRGB gets it back");
}

#[tokio::test]
async fn a_saved_driver_waits_for_openrgbs_list_and_a_clash_in_it_keeps_it_off() {
    let home = saved_on("restart-clash");
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![]).await;
    rig.app.untested.apply_saved(&rig.app).await;
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0, "opened before OpenRGB said what it drives");
    canvas_daemon::device_sync::apply_devices(&rig.app, vec![openrgb_unmatched()]).await;
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0);
    assert!(!driver_runs(&rig.app).await);
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert!(!row.on && row.blocked_reason.is_some_and(|r| r.contains("cannot tell apart")));
}

#[tokio::test]
async fn a_saved_driver_comes_on_with_openrgbs_first_list() {
    let home = saved_on("restart-list");
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![]).await;
    rig.app.untested.apply_saved(&rig.app).await;
    canvas_daemon::device_sync::apply_devices(&rig.app, vec![openrgb_serial_copy()]).await;
    assert!(driver_runs(&rig.app).await);
    assert!(!rig.app.device_sinks.lock().await.contains_key(&openrgb_serial_copy().id));
}

#[tokio::test]
async fn a_later_list_with_a_clash_switches_the_driver_off_and_saves_that() {
    let home = temp_home("late-clash");
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![]).await;
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    canvas_daemon::device_sync::apply_devices(&rig.app, vec![openrgb_unmatched()]).await;
    assert!(rig.closed.load(Ordering::SeqCst), "the handle stayed open beside OpenRGB");
    assert!(!driver_runs(&rig.app).await);
    assert_eq!(rows_of_driver(&rig.app).await, 0);
    assert!(!saved_text(&home).contains("fake-kb"));
}

/// OpenRGB that never answers.
struct NoOpenRgb;
app_adapter!(NoOpenRgb);

#[async_trait]
impl DeviceAdapter for NoOpenRgb {
    fn name(&self) -> &'static str { "no-openrgb" }
    fn capabilities(&self) -> canvas_proto::device::AdapterCapabilities {
        canvas_proto::device::AdapterCapabilities::default()
    }
    async fn connect(&mut self) -> Result<(), AdapterError> { Err(AdapterError::NotConnected) }
    async fn disconnect(&mut self) -> Result<(), AdapterError> { Ok(()) }
    fn is_connected(&self) -> bool { false }
    async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError> { Err(AdapterError::NotConnected) }
    async fn write_frame(&mut self, _d: &DeviceId, _c: &[Rgb8]) -> Result<(), AdapterError> { Err(AdapterError::NotConnected) }
    async fn set_zone_size(&mut self, _d: &DeviceId, _z: u32, _l: u32) -> Result<(), AdapterError> { Err(AdapterError::NotConnected) }
    async fn identify(&mut self, _d: &DeviceId, _z: u32, _l: u32) -> Result<(), AdapterError> { Err(AdapterError::NotConnected) }
    async fn read_back(&mut self, _d: &DeviceId) -> Result<Vec<Rgb8>, AdapterError> { Ok(vec![]) }
}

#[tokio::test(start_paused = true)]
async fn with_openrgb_absent_a_saved_driver_comes_on_once_it_is_known_to_be_down() {
    let home = saved_on("no-openrgb");
    let rig =
        make_rig_on(home, vec![hid_entry(0x0100)], vec![], Box::new(NoOpenRgb)).await;
    rig.app.untested.apply_saved(&rig.app).await;
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0, "one look is not enough to call OpenRGB down");
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let supervisor =
        tokio::spawn(canvas_daemon::device_sync::supervise_app(rig.app.clone(), stop_rx));
    let runs = sink_appears(&rig.app, &driver_device_id("fake-kb")).await;
    let _ = stop_tx.send(true);
    supervisor.abort();
    assert!(runs, "the driver never came on");
}

#[tokio::test]
async fn two_of_the_same_device_are_refused_with_a_plain_reason() {
    let home = temp_home("two");
    let rig = make_rig(home, vec![hid_entry(0x0100), hid_entry(0x0100)], vec![]).await;
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert!(body.contains("More than one Fake Keyboard"), "body: {body}");
    assert_eq!(rig.opens.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unplug_drops_the_handle_and_replug_brings_the_driver_back() {
    let home = temp_home("replug");
    let copy = openrgb_serial_copy();
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![copy.clone()]).await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;

    rig.hid.0.lock().unwrap().clear();
    rig.app.untested.poll(&rig.app).await;
    assert!(rig.closed.load(Ordering::SeqCst), "the dead handle is kept");
    assert!(!driver_runs(&rig.app).await);
    assert_eq!(rows_of_driver(&rig.app).await, 0);
    assert!(rig.app.untested.is_driven(&copy.id), "OpenRGB stayed suppressed");
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert!(!row.on && row.waiting && row.blocked_reason.is_some_and(|r| r.contains("unplugged")));
    assert!(saved_text(&home).contains("fake-kb"), "unplugging erased the choice");

    *rig.hid.0.lock().unwrap() = vec![hid_entry(0x0100)];
    rig.app.untested.poll(&rig.app).await;
    rig.app.untested.poll(&rig.app).await;
    assert!(driver_runs(&rig.app).await, "it did not come back by itself");
    assert_eq!(rows_of_driver(&rig.app).await, 1);
    assert_eq!(rig.opens.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_driver_turned_off_while_unplugged_stays_off_after_the_replug() {
    let home = temp_home("off-unplugged");
    let copy = openrgb_serial_copy();
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![copy.clone()]).await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    rig.hid.0.lock().unwrap().clear();
    rig.app.untested.poll(&rig.app).await;

    put_driver(Arc::clone(&rig.app), "fake-kb", false).await;
    assert!(!saved_text(&home).contains("fake-kb"), "the choice is still saved");
    *rig.hid.0.lock().unwrap() = vec![hid_entry(0x0100)];
    rig.app.untested.poll(&rig.app).await;
    rig.app.untested.poll(&rig.app).await;
    assert!(!driver_runs(&rig.app).await, "it came back after it was turned off");
    assert_eq!(rig.opens.load(Ordering::SeqCst), 1);
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert!(!row.on && !row.waiting);
}

#[tokio::test]
async fn a_dead_handle_is_reopened_even_when_the_listing_never_saw_the_unplug() {
    let home = temp_home("quick-replug");
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![]).await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    rig.probe.dead.store(true, Ordering::SeqCst);
    let key = driver_device_id("fake-kb");
    let sent = rig.app.untested.adapters_slot().lock().await.get_mut(&key).unwrap()
        .write_frame(&key, &[Rgb8::BLACK])
        .await;
    assert!(sent.is_err());
    rig.probe.dead.store(false, Ordering::SeqCst);
    rig.app.untested.poll(&rig.app).await;
    assert_eq!(rig.opens.load(Ordering::SeqCst), 2);
    assert_eq!(rows_of_driver(&rig.app).await, 1);
}

#[tokio::test]
async fn another_release_after_a_replug_stays_off_until_confirmed() {
    let home = temp_home("replug-release");
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![]).await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    rig.hid.0.lock().unwrap().clear();
    rig.app.untested.poll(&rig.app).await;
    *rig.hid.0.lock().unwrap() = vec![hid_entry(0x0200)];
    rig.app.untested.poll(&rig.app).await;
    assert_eq!(rig.opens.load(Ordering::SeqCst), 1);
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert_eq!((row.on, row.changed_from_release), (false, Some(0x0100)));
    // The row offers "Try it": nothing brings this release on by itself.
    assert!(!row.waiting);
    rig.hid.0.lock().unwrap().clear();
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert!(row.waiting, "an unplugged driver keeps its Turn off");
    *rig.hid.0.lock().unwrap() = vec![hid_entry(0x0200)];
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert!(driver_runs(&rig.app).await);
    assert_eq!(rows_of_driver(&rig.app).await, 1);
}

/// OpenRGB whose list does not answer until the test lets it.
struct SlowOpenRgb(Arc<tokio::sync::Semaphore>);
app_adapter!(SlowOpenRgb);

#[async_trait]
impl DeviceAdapter for SlowOpenRgb {
    fn name(&self) -> &'static str { "slow-openrgb" }
    fn capabilities(&self) -> canvas_proto::device::AdapterCapabilities {
        canvas_proto::device::AdapterCapabilities::default()
    }
    async fn connect(&mut self) -> Result<(), AdapterError> { Ok(()) }
    async fn disconnect(&mut self) -> Result<(), AdapterError> { Ok(()) }
    fn is_connected(&self) -> bool { true }
    async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError> {
        let _go = self.0.acquire().await.map_err(|_| AdapterError::NotConnected)?;
        Ok(vec![])
    }
    async fn write_frame(&mut self, _d: &DeviceId, _c: &[Rgb8]) -> Result<(), AdapterError> { Ok(()) }
    async fn set_zone_size(&mut self, _d: &DeviceId, _z: u32, _l: u32) -> Result<(), AdapterError> { Ok(()) }
    async fn identify(&mut self, _d: &DeviceId, _z: u32, _l: u32) -> Result<(), AdapterError> { Ok(()) }
    async fn read_back(&mut self, _d: &DeviceId) -> Result<Vec<Rgb8>, AdapterError> { Ok(vec![]) }
}

#[tokio::test]
async fn off_is_saved_even_when_the_client_gives_up_during_the_openrgb_reread() {
    let home = temp_home("off-cancel");
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let copy = openrgb_copy();
    let rig = make_rig_on(
        home.clone(),
        vec![hid_entry(0x0100)],
        vec![copy.clone()],
        Box::new(SlowOpenRgb(Arc::clone(&gate))),
    )
    .await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    // The client gives up once the choice is on disk, or after 5 s.
    let off = put_driver(Arc::clone(&rig.app), "fake-kb", false);
    let gives_up = async {
        for _ in 0..500 {
            if !saved_text(&home).contains("fake-kb") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        _ = off => panic!("off answered while OpenRGB did not"),
        _ = gives_up => {}
    }
    assert!(!saved_text(&home).contains("fake-kb"), "it opens again at the next start");

    // The switch is finished all the same: OpenRGB plays the device again.
    gate.add_permits(1);
    assert!(sink_appears(&rig.app, &copy.id).await);
}

/// One frame that the device refuses, then one look of the watcher.
async fn fail_a_send(rig: &Rig) {
    let key = driver_device_id("fake-kb");
    rig.probe.dead.store(true, Ordering::SeqCst);
    let sent = rig.app.untested.adapters_slot().lock().await.get_mut(&key).expect("driver runs")
        .write_frame(&key, &[Rgb8::BLACK])
        .await;
    assert!(sent.is_err());
    rig.probe.dead.store(false, Ordering::SeqCst);
    rig.app.untested.poll(&rig.app).await;
}

#[tokio::test]
async fn sends_that_keep_failing_turn_the_driver_off() {
    let home = temp_home("send-fail");
    let copy = openrgb_serial_copy();
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![copy.clone()]).await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    for _ in 0..5 {
        fail_a_send(&rig).await;
    }
    assert_eq!(rig.opens.load(Ordering::SeqCst), 5, "it was reopened without end");
    assert!(!driver_runs(&rig.app).await);
    assert!(rig.app.untested.is_driven(&copy.id));
    assert!(rig.app.device_sinks.lock().await.contains_key(&copy.id), "OpenRGB has it back");
    assert!(!saved_text(&home).contains("fake-kb"));
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert!(!row.on && !row.waiting);
    assert!(row.last_error.is_some_and(|e| e.contains("turned it off")));
    rig.app.untested.poll(&rig.app).await;
    assert_eq!(rig.opens.load(Ordering::SeqCst), 5);
}

#[tokio::test]
async fn a_minute_of_working_forgets_the_earlier_failures() {
    let home = temp_home("steady");
    let rig = make_rig(home, vec![hid_entry(0x0100)], vec![]).await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    for _ in 0..4 {
        fail_a_send(&rig).await;
    }
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(61)).await;
    tokio::time::resume();
    rig.app.untested.poll(&rig.app).await;
    for _ in 0..4 {
        fail_a_send(&rig).await;
    }
    assert!(driver_runs(&rig.app).await);
}

#[tokio::test]
async fn after_the_last_failed_open_the_driver_is_off_saved_and_can_be_tried_again() {
    let home = saved_on("open-tries");
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![]).await;
    rig.fail_open.store(true, Ordering::SeqCst);
    rig.app.untested.apply_saved(&rig.app).await;
    canvas_daemon::device_sync::apply_devices(&rig.app, vec![]).await;
    for _ in 0..6 {
        rig.app.untested.poll(&rig.app).await;
    }
    assert_eq!(rig.opens.load(Ordering::SeqCst), 5);
    assert!(!saved_text(&home).contains("fake-kb"), "the next start would open it");
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert!(!row.on && !row.waiting);
    assert!(row.last_error.is_some_and(|e| e.contains("turned it off")));

    rig.fail_open.store(false, Ordering::SeqCst);
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(driver_runs(&rig.app).await);
}

#[tokio::test]
async fn an_off_that_could_not_be_saved_is_saved_by_the_next_one() {
    let home = temp_home("off-unsaved");
    let rig = make_rig(home.clone(), vec![hid_entry(0x0100)], vec![]).await;
    put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    // A folder where the file belongs: it cannot be written.
    let path = home.join(canvas_daemon::paths::UNTESTED_DRIVERS_FILE);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    for _ in 0..2 {
        let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", false).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(!driver_runs(&rig.app).await, "the driver stops either way");
    }
    let row = get_drivers(Arc::clone(&rig.app)).await.drivers.remove(0);
    assert!(!row.on && row.waiting, "the file says on, so the row keeps its Turn off");

    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, SAVED_ON).unwrap();
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", false).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(!saved_text(&home).contains("fake-kb"));
}

#[tokio::test]
async fn try_it_lights_the_device_at_once_with_openrgb_down() {
    let home = temp_home("light-now");
    let rig = make_rig_on(home, vec![hid_entry(0x0100)], vec![], Box::new(NoOpenRgb)).await;
    let (status, body) = put_driver(Arc::clone(&rig.app), "fake-kb", true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let key = driver_device_id("fake-kb");
    assert!(rig.app.store.read().await.lights.lights.iter().any(|l| l.device_id == key));
    assert!(rig.engine.scene_lights.lock().unwrap().iter().any(|l| l.device_id == key));
}

/// The hold on OpenRGB's copy is process-wide, so this test uses a VID:PID no other test has.
#[tokio::test]
async fn a_load_or_a_removal_while_a_driver_holds_a_device_keeps_its_light() {
    let home = temp_home("held-light");
    let copy = DeviceInfo {
        id: DeviceId(r"openrgb:HID: \\?\HID#VID_F00D&PID_0001#held".into()),
        ..openrgb_copy()
    };
    let mut store = canvas_daemon::storage::Store::at(&home);
    store.sync_lights_from(std::slice::from_ref(&copy));
    let id = store.lights.lights[0].id.clone();

    canvas_adapters::drive::suppress_vid_pid(0xF00D, 0x0001);
    let loaded = canvas_daemon::storage::Store::load_from(&home);
    let kept = loaded.lights.lights.iter().any(|l| l.id == id);
    let rig = make_rig(home, vec![], vec![]).await;
    rig.app.store.write().await.lights = store.lights.clone();
    let req = Request::builder()
        .method("DELETE")
        .uri(canvas_proto::api::routes::LIGHT.replace("{id}", &urlencode(&id)))
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let status = api::router(rig.app).oneshot(req).await.unwrap().status();
    canvas_adapters::drive::allow_vid_pid(0xF00D, 0x0001);

    assert!(kept, "the load deleted the person's light");
    assert_eq!(status, StatusCode::CONFLICT);
}

fn urlencode(id: &str) -> String {
    id.bytes()
        .map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}
