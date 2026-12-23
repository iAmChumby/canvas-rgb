//! #875: with "black on lock and monitors off" on, a lock or monitors-off holds the lights black
//! until it ends. Its own binary: it sends a resume, which every live OpenRGB adapter sees.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::power::{self, PowerEvent, PowerWatcher};
use canvas_daemon::state::{App, DeviceSink};
use canvas_daemon::storage::Store;
use canvas_proto::api::{routes, LastExit, Power};
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::props::{PropertySchema, Props};
use canvas_proto::scene::{GroupMode, Light};
use canvas_proto::traits::{Canvas, Effect, Engine, EngineSettings, FrameSink, Inputs};
use canvas_proto::{EngineGroup, Rgb8};
use common::{FakeAdapter, FakeEngine};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tower::ServiceExt;

mod common;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const RED: Rgb8 = Rgb8 { r: 255, g: 0, b: 0 };

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn app_on(engine: Arc<dyn Engine>, number: usize) -> (Arc<App>, Home) {
    let home = std::env::temp_dir().join(format!("canvas-rgb-screen-hold-{number}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home");
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = App::new(Store::at(&home), engine, Box::new(FakeAdapter::default()), TOKEN.into(), "0.0.0-test".into(), tx);
    (Arc::new(app), Home(home))
}

struct Rig {
    app: Arc<App>,
    engine: Arc<FakeEngine>,
    watcher: PowerWatcher,
    _home: Home,
}

/// A daemon on the fake engine, running, with the setting as given.
async fn rig(number: usize, black_on_lock: bool) -> Rig {
    let engine = Arc::new(FakeEngine::default());
    let (app, home) = app_on(engine.clone(), number);
    app.store.write().await.config.settings.black_on_lock = black_on_lock;
    Rig { app, engine, watcher: PowerWatcher::new(), _home: home }
}

impl Rig {
    async fn event(&mut self, event: PowerEvent) {
        power::handle(&self.app, &mut self.watcher, event).await;
    }

    /// Paused is what keeps the black frame: a running engine paints over it.
    fn held(&self) -> bool {
        *self.engine.power.lock().unwrap() == Power::Paused
    }

    async fn send(&self, method: &str, uri: &str, body: String) -> (StatusCode, serde_json::Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("Host", "127.0.0.1:9430")
            .header("Authorization", format!("Bearer {TOKEN}"))
            .header("Content-Type", "application/json")
            .body(Body::from(body))
            .expect("the request builds");
        let response = api::router(self.app.clone()).oneshot(request).await.expect("the router answers");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 22).await.expect("a body");
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }
}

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

#[derive(Default)]
struct Strip(Mutex<Vec<Rgb8>>, AtomicUsize);

impl FrameSink for Strip {
    fn submit(&self, colors: Vec<Rgb8>) {
        if colors.iter().all(|c| *c == Rgb8::BLACK) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
        *self.0.lock().unwrap() = colors;
    }
}

impl Strip {
    fn is(&self, color: Rgb8) -> bool {
        let frame = self.0.lock().unwrap();
        !frame.is_empty() && frame.iter().all(|c| *c == color)
    }

    fn blacks(&self) -> usize {
        self.1.load(Ordering::SeqCst)
    }
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn strip_device(id: &str) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.into()),
        name: id.into(),
        vendor: "test".into(),
        kind: DeviceKind::Other,
        adapter: "fake".into(),
        adapter_index: 0,
        serial: String::new(),
        location: String::new(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "z0".into(),
            kind: ZoneKind::Linear,
            led_count: 8,
            min_leds: 8,
            max_leds: 8,
            resizable: false,
        }],
        connected: true,
    }
}

const RING: &str = "ring:8bitdo-ultimate-2";

/// The real render engine playing red on a strip and a stick ring, the ring behind the daemon's
/// own `DeviceSink` and gate.
struct Running {
    app: Arc<App>,
    engine: Arc<dyn Engine>,
    strip: Arc<Strip>,
    ring: watch::Receiver<Vec<Rgb8>>,
    _home: Home,
}

async fn running(number: usize) -> Running {
    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 60,
        power: Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (app, home) = app_on(engine.clone(), number);
    app.store.write().await.config.settings.black_on_lock = true;
    let ids = ["openrgb:strip", RING];
    let lights: Vec<Light> = ids
        .iter()
        .map(|id| {
            serde_json::from_value(serde_json::json!({ "id": id, "device_id": id, "zone_index": 0, "arrangement": "strip" }))
                .expect("a light")
        })
        .collect();
    let group = EngineGroup {
        id: "g".into(),
        members: lights.iter().map(|light| light.id.clone()).collect(),
        mode: GroupMode::default(),
        brightness: 100,
        effect: Some(Box::new(Red)),
        props: Props::new(),
        sequence: None,
    };
    let strip = Arc::new(Strip::default());
    let (tx, ring) = watch::channel(Vec::new());
    engine.set_scene(lights, ids.map(strip_device).to_vec(), vec![group], false);
    engine.add_sink(DeviceId(RING.into()), Arc::new(DeviceSink::with_gate(DeviceId(RING.into()), tx, app.identify.clone())));
    engine.add_sink(DeviceId("openrgb:strip".into()), strip.clone());
    let rig = Running { app, engine, strip, ring, _home: home };
    // The frame rate reads 0 until it has been measured: from here on, 0 means the loop stopped.
    until("the effect is on both", || rig.strip.is(RED) && rig.ring_is(RED) && rig.engine.stats().fps_measured > 0.0).await;
    rig
}

impl Running {
    fn ring_is(&self, color: Rgb8) -> bool {
        let frame = self.ring.borrow();
        !frame.is_empty() && frame.iter().all(|c| *c == color)
    }
}

/// The colours a device receives from the real render engine, through a lock or monitors-off.
async fn the_engine_cannot_paint_over(number: usize, off: PowerEvent, on: PowerEvent) {
    let rig = running(number).await;
    let (app, engine, strip) = (rig.app.clone(), rig.engine.clone(), rig.strip.clone());
    let mut watcher = PowerWatcher::new();
    let before = engine.stats().frames_rendered;
    power::handle(&app, &mut watcher, off).await;
    // Either the engine renders on (and the strip is lit again), or it has stopped on black.
    until("the engine renders on, or stops on black", || {
        let stats = engine.stats();
        stats.frames_rendered >= before + 5 || (stats.fps_measured == 0.0 && strip.is(Rgb8::BLACK))
    })
    .await;
    assert!(strip.is(Rgb8::BLACK), "{off:?}: the lights are lit again");

    power::handle(&app, &mut watcher, on).await;
    until("the effect is back", || strip.is(RED)).await;
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_keeps_the_lights_black_until_the_unlock() {
    the_engine_cannot_paint_over(1, PowerEvent::Lock, PowerEvent::Unlock).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn monitors_off_keeps_the_lights_black_until_they_are_on() {
    the_engine_cannot_paint_over(2, PowerEvent::MonitorsOff, PowerEvent::MonitorsOn).await;
}

/// The stick rings keep their colour in the pad's flash (#376): no black reaches them for as
/// long as anything holds the lights, the engine's own pause frame included.
async fn the_ring_keeps_its_colour(number: usize, holds: &[PowerEvent], ends: &[PowerEvent]) {
    let mut rig = running(number).await;
    let mut watcher = PowerWatcher::new();
    power::handle(&rig.app, &mut watcher, holds[0]).await;
    // The paint's black, then the pause frame the render thread writes. `stats` then takes the
    // engine's lock, which that frame is written under, so it has reached every sink.
    until("the engine wrote its pause frame", || rig.strip.blacks() >= 2).await;
    rig.engine.stats();
    assert!(rig.ring_is(RED), "{holds:?}: the ring was sent black");
    for hold in &holds[1..] {
        power::handle(&rig.app, &mut watcher, *hold).await;
    }
    assert!(rig.ring_is(RED), "{holds:?}: the ring was sent black");

    rig.ring.borrow_and_update();
    for end in ends {
        power::handle(&rig.app, &mut watcher, *end).await;
    }
    if ends.is_empty() {
        canvas_daemon::api::output::apply_power(&rig.app, Power::Running);
    }
    until("the effect is back", || rig.strip.is(RED) && rig.ring.has_changed().unwrap()).await;
    assert!(rig.ring_is(RED), "{holds:?}: the ring's next frame is not the scene's");
    rig.engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_leaves_the_rings_alone() {
    the_ring_keeps_its_colour(3, &[PowerEvent::Lock], &[PowerEvent::Unlock]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn monitors_off_leaves_the_rings_alone() {
    the_ring_keeps_its_colour(4, &[PowerEvent::MonitorsOff], &[PowerEvent::MonitorsOn]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspend_leaves_the_rings_alone() {
    the_ring_keeps_its_colour(5, &[PowerEvent::Suspend], &[PowerEvent::Resume]).await;
}

/// A shutdown sends no resume; a cancelled one ends with the next power request.
#[tokio::test(flavor = "multi_thread")]
async fn a_shutdown_leaves_the_rings_alone() {
    the_ring_keeps_its_colour(6, &[PowerEvent::Shutdown], &[]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn overlapping_holds_leave_the_rings_alone() {
    use PowerEvent::{Lock, Resume, Suspend, Unlock};
    the_ring_keeps_its_colour(7, &[Lock, Suspend, Resume], &[Unlock]).await;
}

/// Unchanged: a pause someone asks for turns the rings black with everything else.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_still_reaches_the_rings() {
    let rig = running(8).await;
    canvas_daemon::api::output::apply_power(&rig.app, Power::Paused);
    until("the ring is black", || rig.ring_is(Rgb8::BLACK)).await;
    rig.engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_connects_during_a_hold_is_sent_black() {
    let engine = Arc::new(FakeEngine::default());
    let home = std::env::temp_dir().join(format!("canvas-rgb-screen-hold-9-{}", std::process::id()));
    let _home = Home(home.clone());
    std::fs::create_dir_all(&home).expect("the temp home");
    let adapter = FakeAdapter::default();
    let frames = adapter.frames.clone();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(Store::at(&home), engine, Box::new(adapter), TOKEN.into(), "0.0.0-test".into(), tx));
    app.store.write().await.config.settings.black_on_lock = true;
    power::handle(&app, &mut PowerWatcher::new(), PowerEvent::Lock).await;

    canvas_daemon::device_sync::sync_device_sinks(&app, &[strip_device("openrgb:strip")]).await;
    until("the new device is sent black", || {
        frames.lock().unwrap().iter().any(|(_, frame)| frame.iter().all(|c| *c == Rgb8::BLACK))
    })
    .await;
}

#[tokio::test]
async fn only_the_end_of_the_last_hold_brings_the_lights_back() {
    use PowerEvent::{Lock, MonitorsOff, MonitorsOn, Resume, Suspend, Unlock};
    let orders = [
        [Lock, MonitorsOff, Unlock, MonitorsOn],
        [Lock, MonitorsOff, MonitorsOn, Unlock],
        [MonitorsOff, Lock, Unlock, MonitorsOn],
        [MonitorsOff, Lock, MonitorsOn, Unlock],
        [Lock, Suspend, Resume, Unlock],
        [Lock, Suspend, Unlock, Resume],
        [Suspend, MonitorsOff, Resume, MonitorsOn],
    ];
    for (n, order) in orders.into_iter().enumerate() {
        let mut rig = rig(10 + n, true).await;
        for (step, event) in order.into_iter().enumerate() {
            rig.event(event).await;
            assert_eq!(rig.held(), step < 3, "{order:?} after {event:?}");
        }
    }
}

#[tokio::test]
async fn a_resume_under_a_lock_writes_black_again() {
    let mut rig = rig(20, true).await;
    rig.event(PowerEvent::Lock).await;
    rig.event(PowerEvent::Suspend).await;
    let before = rig.engine.solid_writes.lock().unwrap().len();
    rig.event(PowerEvent::Resume).await;
    // The controllers lost their colours over the sleep, and a paused engine sends nothing.
    assert!(rig.engine.solid_writes.lock().unwrap().len() > before);
    assert!(rig.held());
}

#[tokio::test]
async fn lights_the_user_paused_stay_paused() {
    let mut rig = rig(21, true).await;
    let (status, body) = rig.send("PATCH", routes::OUTPUT, r#"{"power":"paused"}"#.into()).await;
    assert!(status.is_success(), "{body}");
    for event in [PowerEvent::Lock, PowerEvent::MonitorsOff, PowerEvent::MonitorsOn, PowerEvent::Unlock] {
        rig.event(event).await;
        assert!(rig.held(), "{event:?}");
    }
}

#[tokio::test]
async fn asking_for_a_power_state_ends_the_hold() {
    let mut rig = rig(22, true).await;
    rig.event(PowerEvent::Lock).await;
    let (status, body) = rig.send("PATCH", routes::OUTPUT, r#"{"power":"running"}"#.into()).await;
    assert!(status.is_success(), "{body}");
    assert!(!rig.held());
}

#[tokio::test]
async fn turning_the_setting_off_brings_the_lights_back() {
    let mut rig = rig(23, true).await;
    rig.event(PowerEvent::Lock).await;
    rig.event(PowerEvent::MonitorsOff).await;
    let mut settings = rig.app.store.read().await.config.settings.clone();
    settings.black_on_lock = false;
    let (status, body) = rig.send("PUT", routes::SETTINGS, serde_json::to_string(&settings).unwrap()).await;
    assert!(status.is_success(), "{body}");
    assert!(!rig.held());
}

#[tokio::test]
async fn an_end_without_a_start_and_a_second_start_leave_nothing_behind() {
    let mut rig = rig(24, true).await;
    rig.event(PowerEvent::Unlock).await;
    rig.event(PowerEvent::MonitorsOn).await;
    assert!(!rig.held());
    rig.event(PowerEvent::Lock).await;
    rig.event(PowerEvent::Lock).await;
    rig.event(PowerEvent::Unlock).await;
    assert!(!rig.held());
}

#[tokio::test]
async fn with_the_setting_off_a_lock_and_monitors_off_change_nothing() {
    let mut rig = rig(25, false).await;
    for event in [PowerEvent::Lock, PowerEvent::MonitorsOff, PowerEvent::MonitorsOn, PowerEvent::Unlock] {
        rig.event(event).await;
        assert!(!rig.held(), "{event:?}");
    }
    assert!(rig.engine.solid_writes.lock().unwrap().is_empty());
}

#[tokio::test]
async fn safe_start_does_not_light_a_locked_pc() {
    let mut rig = rig(26, true).await;
    rig.event(PowerEvent::Lock).await;
    canvas_daemon::scenes::enter_safe(&rig.app, LastExit::Unclean, None).await;
    assert!(rig.held());
    rig.event(PowerEvent::Unlock).await;
    assert!(!rig.held());
}

#[tokio::test]
async fn an_import_does_not_light_a_locked_pc() {
    let mut rig = rig(27, true).await;
    let (status, bundle) = rig.send("GET", routes::CONFIG_EXPORT, String::new()).await;
    assert!(status.is_success(), "{bundle}");
    rig.event(PowerEvent::Lock).await;
    let (status, body) = rig.send("POST", routes::CONFIG_IMPORT, bundle.to_string()).await;
    assert!(status.is_success(), "{body}");
    assert!(rig.held());
}

#[tokio::test]
async fn an_identify_that_ends_under_a_lock_leaves_black() {
    let mut rig = rig(28, true).await;
    rig.event(PowerEvent::Lock).await;
    let before = rig.engine.solid_writes.lock().unwrap().len();
    canvas_daemon::identify::restore(&rig.app).await;
    assert!(rig.engine.solid_writes.lock().unwrap().len() > before);
}
