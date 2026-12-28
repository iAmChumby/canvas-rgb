//! #1150: an effect whose frame does not come back holds the other groups up once, and then
//! they keep their frame rate. The script ends by itself after some seconds, with or without
//! the fix.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use canvas_proto::api::Power;
use canvas_proto::color::Rgb8;
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::props::Props;
use canvas_proto::scene::{zone_light_id, Arrangement, GroupMode, Light};
use canvas_proto::traits::{Effect, EngineGroup, EngineSettings, FrameSink};

/// When each frame arrived.
#[derive(Default)]
struct Times(Mutex<Vec<Instant>>);

impl FrameSink for Times {
    fn submit(&self, _colors: Vec<Rgb8>) {
        self.0.lock().expect("the times").push(Instant::now());
    }
}

fn device(id: &str) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.to_string()),
        name: id.to_string(),
        vendor: "test".into(),
        kind: DeviceKind::Other,
        adapter: "fake".into(),
        adapter_index: 0,
        serial: String::new(),
        location: String::new(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "zone0".into(),
            kind: ZoneKind::Linear,
            led_count: 8,
            min_leds: 8,
            max_leds: 8,
            resizable: false,
        }],
        connected: true,
    }
}

fn light(id: &str) -> Light {
    let device_id = DeviceId(id.to_string());
    Light {
        id: zone_light_id(&device_id, 0),
        device_id,
        zone_index: 0,
        leds: None,
        name: None,
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    }
}

fn group(id: &str, device: &str, script: &str) -> EngineGroup {
    let html = format!(r#"<canvas id="c" width="8" height="8"></canvas><script>{script}</script>"#);
    let effect = canvas_html::HtmlEffect::from_source(id, &html, &Props::new()).expect("loads");
    EngineGroup {
        id: id.to_string(),
        members: vec![zone_light_id(&DeviceId(device.to_string()), 0)],
        mode: GroupMode::FlowAcross,
        brightness: 100,
        effect: Some(Box::new(effect) as Box<dyn Effect>),
        props: Props::new(),
        sequence: None,
    }
}

#[test]
fn a_frame_that_does_not_come_back_leaves_the_other_group_at_its_rate() {
    let engine = canvas_core::spawn(EngineSettings {
        fps: 30,
        power: Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let other = Arc::new(Times::default());
    engine.add_sink(DeviceId("d1".into()), Arc::new(Times::default()));
    engine.add_sink(DeviceId("d2".into()), other.clone());
    let hang = "var n = 0; function f() { requestAnimationFrame(f); if (n++ === 30) { \
                var s = 'x'.repeat(15e5); for (var i = 0; i < 400; i++) { s.indexOf('xy'); } } } \
                requestAnimationFrame(f);";
    let fine = "function f() { requestAnimationFrame(f); } requestAnimationFrame(f);";
    let started = Instant::now();
    engine.set_scene(
        vec![light("d1"), light("d2")],
        vec![device("d1"), device("d2")],
        vec![group("stuck", "d1", hang), group("fine", "d2", fine)],
        false,
    );
    let failed = || engine.group_states().iter().any(|g| g.id == "stuck" && g.failed.is_some());
    while !failed() {
        assert!(started.elapsed() < Duration::from_secs(45), "the stuck group was never reported");
        std::thread::sleep(Duration::from_millis(20));
    }
    let after = Instant::now();
    let window = Duration::from_secs(2);
    while after.elapsed() < window {
        std::thread::sleep(Duration::from_millis(20));
    }

    let times = other.0.lock().expect("the times").clone();
    let longest = times.windows(2).map(|w| w[1] - w[0]).max().expect("frames");
    assert!(longest < Duration::from_secs(6), "the other group stood still for {longest:?}");
    let since = times.iter().filter(|at| **at > after).count();
    assert!(since >= 40, "{since} frames in two seconds at 30 a second");
    let states = engine.group_states();
    assert!(states.iter().any(|g| g.id == "fine" && g.failed.is_none()), "{states:?}");
}
