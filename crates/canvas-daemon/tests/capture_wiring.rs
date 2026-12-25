//! The daemon's capture reaches the engines (#1).
//!
//! The capture threads started, but nothing ever gave the capture to the engines, so
//! Audio Spectrum and Screen Ambience drew black. These tests run on the fakes: no
//! device, no capture thread, and no port.

use crate::common;

use canvas_daemon::state::App;
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::props::Props;
use canvas_proto::traits::{
    AudioSpectrum, Engine, EngineSettings, FrameSink, InputSource, ScreenFrame,
};
use canvas_proto::Rgb8;
use common::{FakeAdapter, FakeEngine};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The token the tests use.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// The source of the daemon's main, the startup wiring included.
///
/// The scan reads the source of the daemon's entry point, so a startup that forgets to
/// wire the capture is caught here and not only on the lights.
const MAIN: &str = include_str!("../src/main.rs");

// ---------------------------------------------------------------- the harness

/// The daemon's state and the two engines it talks to.
struct Harness {
    app: Arc<App>,
    /// The lights' engine.
    engine: Arc<FakeEngine>,
    /// The stack preview's engine.
    preview_engine: Arc<FakeEngine>,
}

/// The daemon on a temporary home, with the two engines as fakes.
fn build(tag: &str) -> Harness {
    let home =
        std::env::temp_dir().join(format!("canvas-rgb-capture-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home is created");
    let store = canvas_daemon::storage::Store::at(&home);
    let engine = Arc::new(FakeEngine::default());
    let preview_engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    // The preview engine is a fake, so a test reads what it was given.
    app.stack_preview.install_engine(preview_engine.clone());
    Harness {
        app: Arc::new(app),
        engine,
        preview_engine,
    }
}

/// The daemon's startup wiring: the engines read the source the app has.
///
/// The daemon does this once, before the saved effect is restored (see `main.rs`).
fn wire_like_the_daemon(app: &Arc<App>) {
    app.set_input_source(Some(app.capture_source()));
}

// ---------------------------------------------------------------- the tests

/// The daemon's startup must give the engines the capture (#1).
///
/// The call lives in the daemon's entry point, so the scan reads it there: a startup
/// that stops wiring the capture fails this test instead of leaving the effects dark.
#[test]
fn the_daemon_wires_the_capture_at_startup() {
    assert!(
        MAIN.contains("set_input_source(Some(app.capture_source()))"),
        "the daemon's startup must give the engines the capture"
    );
}

/// The lights' engine reads the daemon's own capture after the startup wiring.
#[tokio::test]
async fn the_lights_engine_has_the_capture_after_the_startup_wiring() {
    let harness = build("lights");
    wire_like_the_daemon(&harness.app);

    let reached = harness
        .engine
        .input_source
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .expect("the lights' engine was given the capture");
    assert!(
        Arc::ptr_eq(&reached, &harness.app.capture_source()),
        "the lights' engine reads the daemon's own capture"
    );
    assert!(
        harness.app.input_source().is_some(),
        "the app keeps the source it gave the engines"
    );
}

/// The stack preview's engine reads the same capture when it is made.
#[tokio::test]
async fn the_stack_preview_engine_has_the_capture_after_the_startup_wiring() {
    let harness = build("preview");
    wire_like_the_daemon(&harness.app);

    // The preview engine is configured the first time the builder asks for it.
    let preview = harness.app.stack_preview.engine(&harness.app).await;
    let fake: Arc<dyn Engine> = harness.preview_engine.clone();
    assert!(
        Arc::ptr_eq(&preview, &fake),
        "the preview engine is the fake one"
    );

    let reached = harness
        .preview_engine
        .input_source
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .expect("the preview engine was given the capture");
    assert!(
        Arc::ptr_eq(&reached, &harness.app.capture_source()),
        "the preview engine reads the daemon's own capture"
    );
}

/// An effect that needs nothing, so an apply never starts a capture.
fn solid_effect() -> Box<dyn canvas_proto::traits::Effect> {
    canvas_effects::create("solid").expect("the built-in effect exists")
}

/// The capture survives an effect switch: the apply path never takes it away.
#[tokio::test]
async fn the_capture_survives_an_effect_switch() {
    let harness = build("switch");
    wire_like_the_daemon(&harness.app);
    let before = harness
        .engine
        .input_source
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .expect("the lights' engine was given the capture");

    // Two effects in a row, the way the daemon applies them.
    run_on_d0(&harness.app.engine, solid_effect(), &Props::new());
    run_on_d0(&harness.app.engine, solid_effect(), &Props::new());

    let after = harness
        .engine
        .input_source
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .expect("the lights' engine still has the capture");
    assert!(
        Arc::ptr_eq(&before, &after),
        "the effect switch did not take the capture away"
    );
}

// ---------------------------------------------------------------- the frame

/// An input source that publishes a known spectrum: one loud band.
struct SpectrumSource {
    audio: Arc<AudioSpectrum>,
}

impl SpectrumSource {
    fn new() -> Self {
        let centers: Vec<f32> = (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect();
        // A run of loud bands, not one narrow bar: a strip's LED reads a small cell of
        // the picture (#372), so the fake has to publish something the strip's LEDs can
        // read. One band is a two-pixel bar, and it fell between two of the LEDs.
        let magnitudes: Vec<f32> =
            (0..32).map(|i| if (8..24).contains(&i) { 1.0 } else { 0.0 }).collect();
        Self {
            audio: Arc::new(AudioSpectrum {
                centers_hz: centers,
                magnitudes,
            }),
        }
    }
}

impl InputSource for SpectrumSource {
    fn screen(&self) -> Option<Arc<ScreenFrame>> {
        None
    }

    fn audio(&self) -> Option<Arc<AudioSpectrum>> {
        Some(Arc::clone(&self.audio))
    }
}

/// A source that publishes a known spectrum: one loud band.
struct OneBandSource {
    audio: Arc<AudioSpectrum>,
}

impl OneBandSource {
    /// One band at `index` of `bands`, at `magnitude`. The rest are silent.
    fn new(bands: usize, index: usize, magnitude: f32) -> Self {
        let centers: Vec<f32> = (0..bands).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect();
        let magnitudes: Vec<f32> =
            (0..bands).map(|i| if i == index { magnitude } else { 0.0 }).collect();
        Self {
            audio: Arc::new(AudioSpectrum {
                centers_hz: centers,
                magnitudes,
            }),
        }
    }
}

impl InputSource for OneBandSource {
    fn screen(&self) -> Option<Arc<ScreenFrame>> {
        None
    }

    fn audio(&self) -> Option<Arc<AudioSpectrum>> {
        Some(Arc::clone(&self.audio))
    }
}

/// A sink that keeps the frames it is given.
#[derive(Default)]
struct RecordingSink {
    frames: Mutex<Vec<Vec<Rgb8>>>,
}

impl RecordingSink {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Whether any frame carried a colour that is not black.
    fn lit(&self) -> bool {
        self.frames
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|frame| frame.iter().any(|color| *color != Rgb8::BLACK))
    }
}

impl FrameSink for RecordingSink {
    fn submit(&self, colors: Vec<Rgb8>) {
        let mut frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        frames.push(colors);
    }
}

/// Waits until `check` is true, or the timeout expires. Returns whether it became true.
fn wait_until(timeout: Duration, check: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    check()
}

fn zone(index: u32, leds: u32) -> ZoneInfo {
    ZoneInfo {
        index,
        name: format!("zone{index}"),
        kind: ZoneKind::Linear,
        led_count: leds,
        min_leds: leds,
        max_leds: leds,
        resizable: false,
    }
}

fn device(id: &str, leds: u32) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.to_string()),
        name: id.to_string(),
        vendor: "test".into(),
        kind: DeviceKind::Other,
        adapter: "fake".into(),
        adapter_index: 0,
        serial: String::new(),
        location: String::new(),
        zones: vec![zone(0, leds)],
        connected: true,
    }
}


/// Runs `effect` on device `d0`'s one zone, as one light in one group (#310).
fn run_on_d0(engine: &Arc<dyn Engine>, effect: Box<dyn canvas_proto::traits::Effect>, props: &Props) {
    use canvas_proto::scene::{zone_light_id, Arrangement, GroupMode, Light};
    let dev = device("d0", 12);
    let light = Light {
        id: zone_light_id(&dev.id, 0),
        device_id: dev.id.clone(),
        zone_index: 0,
        leds: None,
        name: None,
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    };
    engine.set_scene(
        vec![light.clone()],
        vec![dev],
        vec![canvas_proto::traits::EngineGroup {
            id: "all".into(),
            members: vec![light.id],
            mode: GroupMode::FlowAcross,
            brightness: 100,
            effect: Some(effect),
            props: props.clone(),
            sequence: None,
        }],
        false,
    );
}

/// A mono sine at `amplitude` (0.1 is -20 dBFS) through the real capture
/// maths and then the real effect: the lit bar must reach well past the
/// middle of the canvas, so the lit area is not confined to the bottom rows
/// (where the keyboard sits) on a typical desk layout (#188).
#[test]
fn a_music_level_sine_lights_past_the_middle_of_the_canvas() {
    use canvas_daemon::capture::audio::{nearest_band, spectrum_from_samples, FFT_SIZE, SAMPLE_RATE};
    use canvas_proto::traits::{Canvas, Inputs};

    let amplitude = 0.1f32; // -20 dBFS, typical music.
    let samples: Vec<f32> = (0..FFT_SIZE)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            amplitude * (2.0 * std::f32::consts::PI * 1000.0 * t).sin()
        })
        .collect();
    let spectrum = spectrum_from_samples(&samples);
    let loudest = spectrum
        .magnitudes
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
        .unwrap();
    assert_eq!(loudest, nearest_band(&spectrum.centers_hz, 1000.0));

    let mut effect = canvas_effects::create("audio_spectrum").expect("the built-in effect exists");
    effect.init(&effect.schema().defaults());
    let mut canvas = Canvas::new(160, 100);
    let inputs = Inputs {
        audio: Some(std::sync::Arc::new(spectrum)),
        ..Inputs::default()
    };
    for _ in 0..10 {
        effect.update(1.0 / 30.0, &mut canvas, &inputs);
    }
    // The tallest column: bars grow up from the bottom, so its lit height is
    // the lit pixels at the bottom of the column.
    let mut best_h = 0u32;
    for x in 0..canvas.width {
        let h = (0..canvas.height)
            .rev()
            .take_while(|y| canvas.get(x, *y).iter().any(|v| *v > 0.01))
            .count() as u32;
        best_h = best_h.max(h);
    }
    assert!(
        best_h >= 50,
        "a -20 dBFS line should fill at least half the canvas height, got {best_h} of {}",
        canvas.height
    );
}

/// The effect that needs the audio draws a frame that is not black when the engine
/// reads a spectrum from its input source.
///
/// This is the chain the daemon got wrong: the engine asks the source for the audio, and
/// the effect draws from it. With no source the canvas stays black (#1).
#[tokio::test]
async fn an_audio_effect_reads_the_source_and_lights_the_sink() {
    let home =
        std::env::temp_dir().join(format!("canvas-rgb-capture-frame-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home is created");
    let store = canvas_daemon::storage::Store::at(&home);
    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 30,
        power: canvas_proto::api::Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));

    // The daemon's wiring, with the fake source the test can drive.
    app.set_input_source(Some(Arc::new(SpectrumSource::new())));

    let sink = RecordingSink::new();
    engine.add_sink(DeviceId("d0".into()), sink.clone());

    // The effect that needs the audio.
    let effect = canvas_effects::create("audio_spectrum").expect("the built-in effect exists");
    run_on_d0(&engine, effect, &Props::new());

    assert!(
        wait_until(Duration::from_secs(10), || sink.lit()),
        "the effect drew from the spectrum the source published"
    );
    engine.shutdown();
}

/// The strip's LEDs, as the pixels each one reads, and the pixels a band of the spectrum
/// draws on.
///
/// A strip's LED reads a small square cell at mid-height (#372), and an Audio Spectrum
/// bar is two render pixels wide and grows up from the bottom of the canvas. The engine
/// draws on the scene's render canvas, 80x50.
fn strip_cells_and_band(bands: usize, index: usize) -> (Vec<(u32, u32)>, (u32, u32)) {
    use canvas_proto::scene::{zone_light_id, Arrangement, GroupMode, Light};
    let dev = device("d0", 12);
    let light = Light {
        id: zone_light_id(&dev.id, 0),
        device_id: dev.id.clone(),
        zone_index: 0,
        leds: None,
        name: None,
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    };
    let plan = canvas_core::arrangement::build_group_plan(
        std::slice::from_ref(&light.id),
        GroupMode::FlowAcross,
        std::slice::from_ref(&light),
        std::slice::from_ref(&dev),
    );
    let scale = canvas_core::SCENE_RENDER_SCALE;
    let cells = plan.lights[0]
        .leds
        .iter()
        .map(|led| {
            let [bx0, _by0, bx1, _by1] = led.bounds;
            let x0 = (((bx0 * scale) - 0.5).ceil() as i64).clamp(0, 79) as u32;
            let x1 = ((((bx1 * scale) - 0.5).floor() as i64).clamp(0, 79) as u32).max(x0);
            (x0, x1)
        })
        .collect();
    // The band: the effect spreads the bands across the full 80-pixel canvas.
    let band = (
        (index * 80 / bands) as u32,
        ((index + 1) * 80 / bands) as u32,
    );
    (cells, band)
}

/// One thin bar, on a strip (#372).
///
/// A bar at full scale is the whole height of the canvas, so the LED whose cell stands in
/// it reads the bar's colour: one thin bar is read by that LED and by no other. A bar
/// that falls between two cells is read by neither, because the cell is a point on the
/// picture and not a column through it.
#[tokio::test]
async fn one_thin_bar_is_read_by_the_led_that_stands_in_it() {
    const BANDS: usize = 32;
    let (cells, band) = strip_cells_and_band(BANDS, 11);
    // The LED whose cell the bar stands in.
    let under: Vec<usize> = cells
        .iter()
        .enumerate()
        .filter(|(_, (x0, x1))| *x0 < band.1 && *x1 >= band.0)
        .map(|(index, _)| index)
        .collect();
    assert!(!under.is_empty(), "the band falls between every LED's cell: {cells:?}");

    let home =
        std::env::temp_dir().join(format!("canvas-rgb-capture-one-band-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home is created");
    let store = canvas_daemon::storage::Store::at(&home);
    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 30,
        power: canvas_proto::api::Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    app.set_input_source(Some(Arc::new(OneBandSource::new(BANDS, 11, 1.0))));

    let sink = RecordingSink::new();
    engine.add_sink(DeviceId("d0".into()), sink.clone());
    let effect = canvas_effects::create("audio_spectrum").expect("the built-in effect exists");
    run_on_d0(&engine, effect, &Props::new());

    // The LEDs the newest frame lights. The effect needs a few frames to raise the bar, so the
    // verdict waits for the frame it is about and is never read after a fixed pause.
    let lit_now = || -> Vec<usize> {
        let frames = sink.frames.lock().unwrap_or_else(|e| e.into_inner());
        frames
            .last()
            .map(|last| {
                last.iter()
                    .enumerate()
                    .filter(|(_, colour)| **colour != Rgb8::BLACK)
                    .map(|(index, _)| index)
                    .collect()
            })
            .unwrap_or_default()
    };
    assert!(
        wait_until(Duration::from_secs(10), || lit_now() == under),
        "only the LED that stands in the bar reads it: lit {:?}, under the bar {under:?}",
        lit_now()
    );
    eprintln!(
        "#372 one thin bar: the bar covers the pixels {}..{} and the LED(s) {under:?} read it",
        band.0, band.1
    );
    engine.shutdown();
}
