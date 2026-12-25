//! #947: one wanted state (running, paused, held) and every event brings the lights back to it.
//! The real engine and writers against the fake OpenRGB server. Its own binary: it sends a
//! resume, which every live OpenRGB adapter sees.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_adapters::fake::FakeOpenRgbServer;
use canvas_adapters::openrgb::OpenRgbAdapter;
use canvas_daemon::api;
use canvas_daemon::device_sync::sync_device_sinks;
use canvas_daemon::power::{self, PowerEvent, PowerWatcher};
use canvas_daemon::state::App;
use canvas_daemon::storage::{write_gate_in, Store, WriteGate};
use canvas_proto::api::{routes, Power};
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::props::{PropertySchema, Props};
use canvas_proto::scene::{GroupMode, Light};
use canvas_proto::traits::{Canvas, Effect, Engine, EngineSettings, Inputs};
use canvas_proto::{DeviceAdapter, EngineGroup, Rgb8};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const RED: Rgb8 = Rgb8 { r: 255, g: 0, b: 0 };
const GREEN: Rgb8 = Rgb8 { r: 0, g: 255, b: 0 };

struct Red;

impl Effect for Red {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "test:red".into(),
            name: "Red".into(),
            description: String::new(),
            needs: Default::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }
    fn init(&mut self, _props: &Props) {}
    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        canvas.fill([1.0, 0.0, 0.0]);
    }
}

fn stick() -> DeviceInfo {
    DeviceInfo {
        id: DeviceId("openrgb:dram".into()),
        name: "DDR5".into(),
        vendor: "fake".into(),
        kind: DeviceKind::Dram,
        adapter: "openrgb".into(),
        adapter_index: 0,
        serial: "dram".into(),
        location: "smbus".into(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "RGB".into(),
            kind: ZoneKind::Linear,
            led_count: 8,
            min_leds: 8,
            max_leds: 8,
            resizable: false,
        }],
        connected: true,
    }
}

struct Rig {
    app: Arc<App>,
    engine: Arc<dyn Engine>,
    server: FakeOpenRgbServer,
    /// A second client: the controller losing its frame (a sleep, a replug) goes through it.
    other: OpenRgbAdapter,
    devices: Vec<DeviceInfo>,
    watcher: PowerWatcher,
    home: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.engine.shutdown();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// A daemon that started with `stored` as its saved power, its device connected and black on lock
/// and monitors off on. Running, it plays red.
async fn rig(tag: &str, stored: Power) -> Rig {
    rig_on(tag, stored, true).await
}

/// Without the frame lane every write goes through the adapter's lock, as a native device's does.
async fn rig_on(tag: &str, stored: Power, lane: bool) -> Rig {
    let server = FakeOpenRgbServer::start(vec![stick()]).await.expect("fake server");
    let mut adapter = OpenRgbAdapter::new("127.0.0.1", server.port());
    adapter.connect().await.expect("connect");
    let devices = adapter.discover().await.expect("discover");
    let mut other = OpenRgbAdapter::new("127.0.0.1", server.port());
    other.connect().await.expect("connect");
    other.discover().await.expect("discover");

    let home = std::env::temp_dir().join(format!("canvas-rgb-power-state-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home");
    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 60,
        power: stored,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(Store::at(&home), engine.clone(), Box::new(adapter), TOKEN.into(), "0.0.0-test".into(), tx);
    if !lane {
        app.frame_lane = None;
    }
    let app = Arc::new(app);
    {
        let mut store = app.store.write().await;
        store.config.settings.black_on_lock = true;
        store.config.settings.power = stored;
    }
    let id = devices[0].id.0.clone();
    let light: Light = serde_json::from_value(serde_json::json!({ "id": id, "device_id": id, "zone_index": 0, "arrangement": "strip" }))
        .expect("a light");
    let group = EngineGroup {
        id: "g".into(),
        members: vec![light.id.clone()],
        mode: GroupMode::default(),
        brightness: 100,
        effect: Some(Box::new(Red)),
        props: Props::new(),
        sequence: None,
    };
    engine.set_scene(vec![light], devices.clone(), vec![group], false);
    sync_device_sinks(&app, &devices).await;
    Rig { app, engine, server, other, devices, watcher: PowerWatcher::new(), home }
}

impl Rig {
    async fn event(&mut self, event: PowerEvent) {
        power::handle(&self.app, &mut self.watcher, event).await;
    }

    async fn patch(&self, power: &str) -> StatusCode {
        let request = Request::builder()
            .method("PATCH")
            .uri(routes::OUTPUT)
            .header("Host", "127.0.0.1:9430")
            .header("Authorization", format!("Bearer {TOKEN}"))
            .header("Content-Type", "application/json")
            .body(Body::from(format!(r#"{{"power":"{power}"}}"#)))
            .expect("the request builds");
        api::router(self.app.clone()).oneshot(request).await.expect("the router answers").status()
    }

    fn is(&self, color: Rgb8) -> bool {
        let colors = self.server.colors(0);
        !colors.is_empty() && colors.iter().all(|c| *c == color)
    }

    /// Whether the lights reach `color` and stay there.
    async fn settles_on(&self, color: Rgb8) -> bool {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if self.is(color) {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if self.is(color) {
                    return true;
                }
            }
            if Instant::now() > deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// The controller shows its own lighting.
    async fn lose(&mut self) {
        let id = self.devices[0].id.clone();
        self.other.write_frame(&id, &[GREEN; 8]).await.expect("the other client writes");
        let _ = self.other.read_back(&id).await;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Playing,
    Paused,
    Locked,
    ScreenOff,
}

#[derive(Debug, Clone, Copy)]
enum Happens {
    SleepWake,
    Replug,
    Reconnect,
    FailedSave,
    CanceledShutdown,
}

async fn case(state: State, happens: Happens) -> Vec<String> {
    let tag = format!("{state:?}-{happens:?}");
    let mut rig = rig(&tag, Power::Running).await;
    assert!(rig.settles_on(RED).await, "{tag}: the effect never showed");
    match state {
        State::Playing => {}
        State::Paused => assert_eq!(rig.patch("paused").await, StatusCode::OK),
        State::Locked => rig.event(PowerEvent::Lock).await,
        State::ScreenOff => rig.event(PowerEvent::MonitorsOff).await,
    }
    let wanted = if state == State::Playing { RED } else { Rgb8::BLACK };
    assert!(rig.settles_on(wanted).await, "{tag}: the state never showed");

    let mut wrong = Vec::new();
    match happens {
        Happens::SleepWake => {
            rig.event(PowerEvent::Suspend).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            rig.lose().await;
            rig.event(PowerEvent::Resume).await;
        }
        Happens::Replug => {
            sync_device_sinks(&rig.app, &[]).await;
            rig.lose().await;
            sync_device_sinks(&rig.app, &rig.devices.clone()).await;
        }
        // The link came back with the same list: the sinks stay.
        Happens::Reconnect => {
            rig.lose().await;
            sync_device_sinks(&rig.app, &rig.devices.clone()).await;
        }
        Happens::FailedSave => {
            write_gate_in(&rig.home).fail_next();
            let asked = if state == State::Playing { "paused" } else { "running" };
            assert_eq!(rig.patch(asked).await, StatusCode::INTERNAL_SERVER_ERROR, "{tag}");
        }
        Happens::CanceledShutdown => {
            use windows::Win32::UI::WindowsAndMessaging::{WM_ENDSESSION, WM_QUERYENDSESSION};
            for (message, wparam) in [(WM_QUERYENDSESSION, 0), (WM_ENDSESSION, 0)] {
                if let Some(event) = power::session_event(message, wparam, 0) {
                    rig.event(event).await;
                }
            }
        }
    }
    if !rig.settles_on(wanted).await {
        wrong.push(format!("{tag}: the lights show {:?}", rig.server.colors(0).first()));
        return wrong;
    }
    // The state still ends the way it always does.
    match state {
        State::Playing => {}
        State::Paused => assert_eq!(rig.patch("running").await, StatusCode::OK),
        State::Locked => rig.event(PowerEvent::Unlock).await,
        State::ScreenOff => rig.event(PowerEvent::MonitorsOn).await,
    }
    if !rig.settles_on(RED).await {
        wrong.push(format!("{tag}: the effect did not come back: {:?}", rig.server.colors(0).first()));
    }
    wrong
}

async fn all(happens: Happens) {
    let mut wrong = Vec::new();
    for state in [State::Playing, State::Paused, State::Locked, State::ScreenOff] {
        wrong.extend(case(state, happens).await);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sleep_and_wake_keep_the_wanted_state() {
    all(Happens::SleepWake).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replugged_device_takes_the_wanted_state() {
    all(Happens::Replug).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_keeps_the_wanted_state() {
    all(Happens::Reconnect).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_save_keeps_the_wanted_state() {
    all(Happens::FailedSave).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_canceled_shutdown_keeps_the_wanted_state() {
    all(Happens::CanceledShutdown).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_that_starts_paused_darkens_its_devices() {
    // The controller shows its own lighting from before the daemon came.
    let mut rig = rig("start-paused", Power::Paused).await;
    rig.lose().await;
    sync_device_sinks(&rig.app, &rig.devices.clone()).await;
    assert!(rig.settles_on(Rgb8::BLACK).await, "{:?}", rig.server.colors(0).first());
}

/// The suspend notice returns once the black frame has gone out, and never much later.
#[tokio::test(flavor = "multi_thread")]
async fn the_sleep_notice_waits_for_the_black_frame() {
    let mut rig = rig_on("notice", Power::Running, false).await;
    assert!(rig.settles_on(RED).await);
    let (tx, rx) = std::sync::mpsc::channel();
    let (app, handle) = (rig.app.clone(), tokio::runtime::Handle::current());
    let served = tokio::task::spawn_blocking(move || power::serve(app, rx, handle));

    // A device that is slow to take the frame: the writer waits on the adapter.
    let adapter = rig.app.adapter.clone();
    let slow = adapter.lock_owned().await;
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        drop(slow);
    });
    let sender = tx.clone();
    let started = Instant::now();
    tokio::task::spawn_blocking(move || power::notify(&sender, PowerEvent::Suspend)).await.unwrap();
    let took = started.elapsed();
    assert!(took >= Duration::from_millis(280), "returned after {took:?}, with the black frame still waiting");
    release.await.unwrap();

    // A device that never takes it does not hold up the sleep.
    let adapter = rig.app.adapter.clone();
    let stuck = adapter.lock_owned().await;
    rig.event(PowerEvent::Resume).await;
    let sender = tx.clone();
    let held = tokio::task::spawn_blocking(move || power::notify(&sender, PowerEvent::Suspend));
    // The frame cannot go out while `stuck` is held, so returning at all shows the wait is bounded.
    tokio::time::timeout(Duration::from_secs(30), held)
        .await
        .expect("the sleep was held by a device that never takes the frame")
        .unwrap();
    drop(stuck);
    drop(tx);
    served.await.unwrap();
}

/// #947: a request's save that lands does not forget the holds a newer request lifted. A power
/// request waits on a slow disk, the session locks, a second one lifts the lock and fails to save.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_save_puts_back_a_lock_lifted_while_an_earlier_save_was_slow() {
    let mut rig = rig("slow-save", Power::Running).await;
    assert!(rig.settles_on(RED).await);
    let gate = write_gate_in(&rig.home);
    gate.hold();
    let patch = |app: Arc<App>| {
        tokio::spawn(async move {
            let request = Request::builder()
                .method("PATCH")
                .uri(routes::OUTPUT)
                .header("Host", "127.0.0.1:9430")
                .header("Authorization", format!("Bearer {TOKEN}"))
                .header("Content-Type", "application/json")
                .body(Body::from(r#"{"power":"running"}"#))
                .expect("the request builds");
            api::router(app).oneshot(request).await.expect("the router answers").status()
        })
    };
    let slow = patch(rig.app.clone());
    parked(&gate).await;
    rig.event(PowerEvent::Lock).await;
    assert!(rig.settles_on(Rgb8::BLACK).await, "the lock never showed");
    let failing = patch(rig.app.clone());
    assert!(rig.settles_on(RED).await, "the second request never lifted the lock");

    gate.step();
    assert_eq!(slow.await.unwrap(), StatusCode::OK);
    parked(&gate).await;
    gate.fail_next();
    gate.step();
    assert_eq!(failing.await.unwrap(), StatusCode::INTERNAL_SERVER_ERROR);
    gate.release();
    assert!(rig.settles_on(Rgb8::BLACK).await, "the lights are on during the lock");
    rig.event(PowerEvent::Unlock).await;
    assert!(rig.settles_on(RED).await, "the effect did not come back");
}

async fn parked(gate: &WriteGate) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while gate.parked() == 0 {
        assert!(Instant::now() < deadline, "no write reached the gate");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
