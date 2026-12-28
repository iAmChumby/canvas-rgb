//! Integration tests for the HTML effect runtime.
//!
//! The fixtures are written for this repo: `lumen.html` is an effect in the SignalRGB
//! file format that exercises every engine feature the format needs (see
//! `fixtures/README.md` for the list), and `generic.html` is a small effect with a
//! gradient, a rectangle and an arc.

use canvas_html::{HtmlEffect, HtmlError};
use canvas_proto::{Canvas, Effect, Inputs, PropKind, PropValue, Props};

const LUMEN: &str = include_str!("fixtures/lumen.html");
const GENERIC: &str = include_str!("fixtures/generic.html");

/// One frame at 60 fps.
const DT: f32 = 1.0 / 60.0;

/// Lumen's declared defaults, as its file states them.
const LUMEN_BG: &str = "#0b1b3a";
const LUMEN_TINTS: [&str; 3] = ["#19e6ff", "#7a5cff", "#ff5cc8"];
const LUMEN_SPEED: f64 = 12.0;

/// The background the fixture is compared with: the file's own default is overridden,
/// the tints are not.
const COMPARE_BG: &str = "#141a3d";
/// The speed the fixture is compared with.
const COMPARE_SPEED: f64 = 35.0;

/// The property values the comparison runs with.
fn compare_props() -> Props {
    let mut props = Props::new();
    props.insert(
        "background".to_string(),
        PropValue::Color(COMPARE_BG.parse().expect("a hex color")),
    );
    for (key, hex) in [
        ("tint1", LUMEN_TINTS[0]),
        ("tint2", LUMEN_TINTS[1]),
        ("tint3", LUMEN_TINTS[2]),
    ] {
        props.insert(
            key.to_string(),
            PropValue::Color(hex.parse().expect("a hex color")),
        );
    }
    props.insert("speed".to_string(), PropValue::Number(COMPARE_SPEED));
    props
}

/// The seed the thresholded tests run with, so their numbers reproduce.
const LUMEN_SEED: u32 = 0x9e37_79b9;

fn lumen() -> HtmlEffect {
    HtmlEffect::from_source_seeded("lumen", LUMEN, &Props::new(), LUMEN_SEED).expect("lumen loads")
}

#[test]
fn two_production_instances_of_lumen_draw_different_pictures() {
    // `from_source` seeds from entropy, so each activation gets its own sequence.
    let mut first = HtmlEffect::from_source("lumen", LUMEN, &Props::new()).expect("loads");
    let mut second = HtmlEffect::from_source("lumen", LUMEN, &Props::new()).expect("loads");
    let a = run(&mut first, 120);
    let b = run(&mut second, 120);
    assert!(a.pixels != b.pixels, "two instances drew the same random sequence");
}

#[test]
fn two_instances_with_the_same_seed_draw_identical_pictures() {
    let mut first = HtmlEffect::from_source_seeded("lumen", LUMEN, &Props::new(), 7).expect("loads");
    let mut second = HtmlEffect::from_source_seeded("lumen", LUMEN, &Props::new(), 7).expect("loads");
    let a = run(&mut first, 120);
    let b = run(&mut second, 120);
    assert!(a.pixels == b.pixels, "the same seed must reproduce the picture");
}

/// Runs the effect for `frames` frames on a fresh canvas and returns the canvas.
fn run(effect: &mut HtmlEffect, frames: usize) -> Canvas {
    let mut canvas = Canvas::new(320, 200);
    let inputs = Inputs::default();
    for _ in 0..frames {
        effect.update(DT, &mut canvas, &inputs);
    }
    canvas
}

/// The count of pixels that differ from the first pixel.
fn distinct_pixel_count(canvas: &Canvas) -> usize {
    let mut seen = std::collections::HashSet::new();
    for px in &canvas.pixels {
        seen.insert((
            (px[0] * 255.0).round() as u8,
            (px[1] * 255.0).round() as u8,
            (px[2] * 255.0).round() as u8,
        ));
    }
    seen.len()
}

/// The count of pixels within a small distance of a color.
fn pixels_near(canvas: &Canvas, target: [u8; 3], tolerance: i32) -> usize {
    canvas
        .pixels
        .iter()
        .filter(|px| {
            let r = (px[0] * 255.0).round() as i32;
            let g = (px[1] * 255.0).round() as i32;
            let b = (px[2] * 255.0).round() as i32;
            (r - target[0] as i32).abs() <= tolerance
                && (g - target[1] as i32).abs() <= tolerance
                && (b - target[2] as i32).abs() <= tolerance
        })
        .count()
}

// ---------------------------------------------------------------- schema

#[test]
fn lumen_schema_has_five_properties_with_the_declared_defaults() {
    let effect = lumen();
    let schema = effect.schema();

    assert_eq!(schema.id, "lumen");
    assert_eq!(schema.name, "Lumen");
    assert_eq!(schema.description, "Slow rings of light drifting across a dark canvas.");
    assert_eq!(schema.properties.len(), 5, "lumen declares five properties");

    let keys: Vec<&str> = schema.properties.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, vec!["background", "tint1", "tint2", "tint3", "speed"]);

    // The labels come from the file.
    assert_eq!(schema.properties[0].label, "Background");
    assert_eq!(schema.properties[4].label, "Speed");

    // The defaults come from the file too.
    let defaults = schema.defaults();
    assert_eq!(
        defaults.get("background"),
        Some(&PropValue::Color(LUMEN_BG.parse().expect("a hex color")))
    );
    for (key, hex) in [
        ("tint1", LUMEN_TINTS[0]),
        ("tint2", LUMEN_TINTS[1]),
        ("tint3", LUMEN_TINTS[2]),
    ] {
        assert_eq!(
            defaults.get(key),
            Some(&PropValue::Color(hex.parse().expect("a hex color"))),
            "{key} default"
        );
    }
    assert_eq!(defaults.get("speed"), Some(&PropValue::Number(LUMEN_SPEED)));

    // Every color property is a color; the speed is a number.
    assert!(matches!(
        schema.properties[0].kind,
        PropKind::Color { .. }
    ));
    assert!(matches!(
        schema.properties[4].kind,
        PropKind::Number { min, max, step, .. } if min == 0.0 && max == 100.0 && step == 1.0
    ));

    // HTML effects consume no screen or audio input in v1.
    assert!(!schema.needs.screen);
    assert!(!schema.needs.audio);
}

#[test]
fn default_overrides_replace_the_declared_defaults() {
    let effect = HtmlEffect::from_source("lumen", LUMEN, &compare_props()).expect("lumen loads");
    let defaults = effect.schema().defaults();
    assert_eq!(
        defaults.get("background"),
        Some(&PropValue::Color(COMPARE_BG.parse().expect("a hex color")))
    );
    assert_eq!(defaults.get("speed"), Some(&PropValue::Number(COMPARE_SPEED)));
    // The colors that were not overridden keep the file's defaults.
    assert_eq!(
        defaults.get("tint1"),
        Some(&PropValue::Color(LUMEN_TINTS[0].parse().expect("a hex color")))
    );
}

#[test]
fn a_file_without_a_script_is_a_parse_error() {
    let html = "<head><title>Empty</title></head><body></body>";
    match HtmlEffect::from_source("empty", html, &Props::new()) {
        Err(canvas_html::HtmlError::Parse(_)) => {}
        Err(other) => panic!("expected a parse error, got {other}"),
        Ok(_) => panic!("a file without a script must not load"),
    }
}

#[test]
fn a_script_that_throws_is_a_script_error() {
    let html = r#"<canvas id="c" width="10" height="10"></canvas><script>throw new Error("boom");</script>"#;
    match HtmlEffect::from_source("bad", html, &Props::new()) {
        Err(canvas_html::HtmlError::Script(_)) => {}
        Err(other) => panic!("expected a script error, got {other}"),
        Ok(_) => panic!("a script that throws must not load"),
    }
}

// ---------------------------------------------------------------- the deadline

/// An effect whose top-level script never ends.
const RUNAWAY_LOAD: &str = r##"<head><title>Loop</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  while (true) {}
</script>"##;

/// An effect that draws one good frame and then loops for ever.
const RUNAWAY_FRAME: &str = r##"<head><title>Loop</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#00ff00";
  var frame = 0;
  function draw() {
    frame++;
    if (frame === 1) { ctx.fillRect(0, 0, 16, 16); }
    while (true) {}
  }
  window.requestAnimationFrame(draw);
</script>"##;

#[test]
fn a_runaway_script_at_the_top_level_is_stopped_at_the_budget() {
    let started = std::time::Instant::now();
    let result = HtmlEffect::from_source("loop", RUNAWAY_LOAD, &Props::new());
    let elapsed = started.elapsed();

    match result {
        Err(canvas_html::HtmlError::Timeout(message)) => {
            assert!(
                message.contains("ran longer than"),
                "the message names the budget: {message}"
            );
            assert!(
                message.contains(&canvas_html::FRAME_BUDGET_MS.to_string())
                    || message.contains(&canvas_html::LOAD_BUDGET_MS.to_string()),
                "the message names the budget that was hit: {message}"
            );
        }
        Err(other) => panic!("expected a timeout, got {other}"),
        Ok(_) => panic!("a runaway script must not load"),
    }

    // It was stopped at the budget: not before it, and not long after it.
    let millis = elapsed.as_millis() as u64;
    assert!(
        millis >= canvas_html::LOAD_BUDGET_MS - 200,
        "it ran for {elapsed:?}, the budget is {} ms",
        canvas_html::LOAD_BUDGET_MS
    );
    assert!(
        millis <= canvas_html::LOAD_BUDGET_MS + 3_000,
        "it ran for {elapsed:?}, the budget is {} ms",
        canvas_html::LOAD_BUDGET_MS
    );
}

/// When the whole render's deadline (not the frame's own budget) is what ran out, the reason
/// says so in plain words (#58).
const SIMPLE: &str = r##"<head><title>Simple</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() { ctx.fillRect(0, 0, 16, 16); window.requestAnimationFrame(draw); }
  window.requestAnimationFrame(draw);
</script>"##;

#[test]
fn a_render_that_runs_out_of_time_says_the_deadline_passed() {
    let mut effect = HtmlEffect::from_source("deadline", SIMPLE, &Props::new()).expect("loads");
    // The render's deadline is already in the past, so the first frame cannot start.
    effect.set_give_up_at(Some(std::time::Instant::now() - std::time::Duration::from_secs(1)));
    let mut canvas = Canvas::new(320, 200);
    effect.update(DT * 60.0, &mut canvas, &Inputs::default());

    let errors = effect.errors();
    assert!(!errors.is_empty(), "no error was reported when the deadline had passed");
    let message = &errors[0];
    assert!(
        message.contains("the render's deadline passed before this frame could finish"),
        "the reason does not say the deadline passed plainly: {message}"
    );
    assert!(
        !message.contains("frame budget was not the limit"),
        "the awkward wording is still there: {message}"
    );
}

#[test]
fn a_runaway_frame_callback_is_stopped_and_the_effect_keeps_running() {
    let mut effect = HtmlEffect::from_source("loop", RUNAWAY_FRAME, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(320, 200);

    let started = std::time::Instant::now();
    effect.update(DT, &mut canvas, &Inputs::default());
    let elapsed = started.elapsed();

    // The frame was cut off at the budget, not later.
    let millis = elapsed.as_millis() as u64;
    assert!(
        millis >= canvas_html::FRAME_BUDGET_MS - 20,
        "the frame ran for {elapsed:?}, the budget is {} ms",
        canvas_html::FRAME_BUDGET_MS
    );
    assert!(
        millis <= canvas_html::FRAME_BUDGET_MS + 2_000,
        "the frame ran for {elapsed:?}, the budget is {} ms",
        canvas_html::FRAME_BUDGET_MS
    );

    // The error is reported once, and it says what happened.
    assert_eq!(effect.errors().len(), 1, "one distinct error: {:?}", effect.errors());
    assert!(
        effect.errors()[0].contains("ran longer than"),
        "the message names the budget: {:?}",
        effect.errors()
    );

    // The update returned, so the engine's loop is not stuck: the next frame runs too.
    let started = std::time::Instant::now();
    effect.update(DT, &mut canvas, &Inputs::default());
    assert!(
        started.elapsed().as_millis() <= 2_000,
        "the next frame was stuck too"
    );
    // The good frame from before the loop is still on the canvas.
    assert_eq!(pixels_near(&canvas, [0, 255, 0], 2), 320 * 200, "the good frame was lost");
}

/// #921: a frame cut off by one busy moment runs again on the next frame, instead of
/// the effect staying frozen on its last picture until it is reloaded.
#[test]
fn a_frame_stopped_once_by_the_budget_runs_again_on_the_next_frame() {
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function draw() { calls++; if (calls === 1) { while (true) {} } \
           ctx.fillStyle = '#00ff00'; ctx.fillRect(0, 0, 100, 100); \
           window.requestAnimationFrame(draw); } \
         window.requestAnimationFrame(draw);",
        2,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert!(errors[0].contains("ran longer than"), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [0, 255, 0], "the retried frame never painted");
}

/// #921: a callback that re-registered itself before stalling is not queued twice by
/// the retry: it runs once per frame, as it did before the stall.
#[test]
fn a_callback_that_reregistered_before_stalling_is_not_retried_twice() {
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function draw() { calls++; window.requestAnimationFrame(draw); \
           if (calls === 1) { while (true) {} } \
           ctx.fillStyle = 'rgb(' + calls + ',0,0)'; ctx.fillRect(0, 0, 100, 100); } \
         window.requestAnimationFrame(draw);",
        3,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [3, 0, 0], "the callback ran more than once per frame");
}

/// #921: a timer callback stopped by the deadline runs again on the next frame, the
/// same as an animation-frame callback, instead of the `setTimeout` loop freezing.
#[test]
fn a_timer_stopped_once_by_the_budget_runs_again_on_the_next_frame() {
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function draw() { calls++; if (calls === 1) { while (true) {} } \
           ctx.fillStyle = '#00ff00'; ctx.fillRect(0, 0, 100, 100); \
           setTimeout(draw, 0); } \
         setTimeout(draw, 0);",
        2,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert!(errors[0].contains("ran longer than"), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [0, 255, 0], "the retried timer never painted");
}

/// #921: a timer that re-registered itself before stalling is not queued twice by
/// the retry: it runs once per frame, as it did before the stall.
#[test]
fn a_timer_that_reregistered_before_stalling_is_not_retried_twice() {
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function draw() { calls++; setTimeout(draw, 0); \
           if (calls === 1) { while (true) {} } \
           ctx.fillStyle = 'rgb(' + calls + ',0,0)'; ctx.fillRect(0, 0, 100, 100); } \
         setTimeout(draw, 0);",
        3,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [3, 0, 0], "the timer ran more than once per frame");
}

/// #921: an effect that queues its next run through a new function each time, or a frame
/// through a timer, has queued it already when it stalls: a retry beside it would run the
/// effect twice a frame from then on.
#[test]
fn a_stalled_callback_that_queued_its_next_run_another_way_is_not_retried_beside_it() {
    for (name, queue) in [
        ("a new function on a timer", "setTimeout(function () { draw(); }, 0);"),
        ("a new function on a frame", "window.requestAnimationFrame(function () { draw(); });"),
        (
            "a frame behind a timer",
            "setTimeout(function () { window.requestAnimationFrame(draw); }, 0);",
        ),
    ] {
        let frames = if name == "a frame behind a timer" { 5 } else { 4 };
        let script = |stall: &str| {
            format!(
                "var calls = 0; function draw() {{ calls++; {queue} {stall} \
                   ctx.fillStyle = 'rgb(' + calls + ',0,0)'; ctx.fillRect(0, 0, 100, 100); }} \
                 window.requestAnimationFrame(draw);"
            )
        };
        let (smooth, _) = run_frames(&script(""), frames);
        let (interrupted, errors) = run_frames(&script("if (calls === 1) { while (true) {} }"), frames);
        assert_eq!(errors.len(), 1, "{name}: {errors:?}");
        let (smooth, interrupted) = (px8(&smooth, 50, 50)[0], px8(&interrupted, 50, 50)[0]);
        assert!(interrupted <= smooth, "{name}: {interrupted} calls after a stall, {smooth} without one");
    }
}

/// #921: a timer callback that loops for ever is retried ten times and then dropped,
/// so later frames return at once instead of the render thread stalling on it.
#[test]
fn a_timer_that_loops_for_ever_stops_being_retried() {
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function draw() { calls++; ctx.fillStyle = 'rgb(' + calls + ',0,0)'; \
           ctx.fillRect(0, 0, 100, 100); while (true) {} } \
         setTimeout(draw, 0);",
        25,
    );
    assert_eq!(px8(&canvas, 50, 50), [11, 0, 0], "the timer was not attempted 11 times and dropped");
    assert_eq!(errors.len(), 1, "one distinct error: {errors:?}");
}

/// #921: a callback that loops for ever is retried ten times and then dropped, so
/// later frames return at once instead of the render thread stalling on it every frame.
#[test]
fn a_callback_that_loops_for_ever_stops_being_retried() {
    let html = "<head><title>Loop</title></head>\
        <body><canvas id=\"c\" width=\"16\" height=\"16\"></canvas></body>\
        <script>var ctx = document.getElementById(\"c\").getContext(\"2d\");\
        var calls = 0;\
        function draw() { calls++; ctx.fillStyle = 'rgb(' + calls + ',0,0)';\
          ctx.fillRect(0, 0, 16, 16); while (true) {} }\
        window.requestAnimationFrame(draw);</script>";
    let mut effect = HtmlEffect::from_source("loop", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(16, 16);
    let inputs = Inputs::default();
    for _ in 0..15 {
        effect.update(DT, &mut canvas, &inputs);
    }
    // One first attempt and ten retries paint the attempt count 1 through 11.
    let attempts = (canvas.pixels[0][0] * 255.0).round() as u32;
    assert_eq!(attempts, 11, "the callback was attempted {attempts} times in 15 frames");
    assert_eq!(effect.errors().len(), 1, "one distinct error: {:?}", effect.errors());
    // Ten more frames attempt the dropped callback no further: the painted
    // attempt count stays at 11, so later frames never stall on it again.
    for _ in 0..10 {
        effect.update(DT, &mut canvas, &inputs);
    }
    let attempts_after_more_frames = (canvas.pixels[0][0] * 255.0).round() as u32;
    assert_eq!(
        attempts_after_more_frames, 11,
        "a later frame ran the dropped callback again: {attempts_after_more_frames} attempts"
    );
    assert_eq!(effect.errors().len(), 1, "still one distinct error: {:?}", effect.errors());
}

// ---------------------------------------------------------------- the memory limit

/// The memory tests each fill their runtime's heap to `JS_MEMORY_LIMIT`. Cargo runs the tests
/// in one binary on several threads, so they take this lock: the binary's peak is one limit
/// plus its baseline (under about 400 MB) instead of one limit per thread.
static MEMORY_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_memory_test_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    MEMORY_TEST.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Asserts the script was stopped by the memory limit: a `Script` error that names memory,
/// never the `Timeout` the deadline produces. The runtime only makes a `Timeout` when its
/// deadline fired, so this is the check that the limit, and not the clock, did the stopping.
fn assert_out_of_memory(result: Result<HtmlEffect, HtmlError>) {
    match result {
        Err(HtmlError::Script(message)) => {
            assert!(message.contains("out of memory"), "the error must name memory: {message}");
        }
        Err(HtmlError::Timeout(message)) => {
            panic!("the time budget stopped it, not the memory limit: {message}")
        }
        Err(other) => panic!("expected an out-of-memory script error, got {other}"),
        Ok(_) => panic!("a script that allocates past the memory limit must not load"),
    }
}

/// After a memory stop the engine still works: a second effect loads and draws a frame.
fn assert_the_engine_still_works() {
    let html = r##"<head><title>Fine</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#00ff00";
  function draw() { ctx.fillRect(0, 0, 16, 16); window.requestAnimationFrame(draw); }
  window.requestAnimationFrame(draw);
</script>"##;
    let mut effect = HtmlEffect::from_source("fine", html, &Props::new()).expect("the next effect loads");
    let canvas = run(&mut effect, 1);
    assert!(effect.errors().is_empty(), "the next effect reported: {:?}", effect.errors());
    assert_eq!(pixels_near(&canvas, [0, 255, 0], 2), 320 * 200, "the next effect drew nothing");
}

/// An effect whose top-level script fills most of the heap in bulk, then grows plain arrays
/// without end.
///
/// The buffers take 192 MB in no measurable time (their bytes are not scanned). The plain-array
/// loop that follows reaches the 256 MB limit in about 0.2 s; started from an empty heap it
/// spends about 1.1 s in the collector first, which leaves too little of the 2 s load budget to
/// show that memory, not the clock, is what stops it.
const RUNAWAY_MEMORY_LOAD: &str = r##"<head><title>Hog</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  const held = [];
  for (let i = 0; i < 6; i++) held.push(new ArrayBuffer(32 << 20));
  const a = [];
  for (;;) a.push(new Array(1e5).fill(1));
</script>"##;

/// An effect that draws one good frame, re-registers, and then allocates past the limit in
/// every frame. The 8 MB typed chunks reach the limit in a few milliseconds; plain arrays in a
/// frame would spend about a second in the collector and the 100 ms frame budget would fire
/// first (measured for #709).
const RUNAWAY_MEMORY_FRAME: &str = r##"<head><title>Hog</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#00ff00";
  var frame = 0;
  function draw() {
    frame++;
    if (frame === 1) { ctx.fillRect(0, 0, 16, 16); }
    window.requestAnimationFrame(draw);
    const a = [];
    for (;;) a.push(new Float64Array(1e6));
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// An effect that doubles one string for ever. `replace` materialises each doubled string, so
/// the heap grows to the limit. A bare `s = s + s` loop builds a rope in this engine: it holds
/// no bytes and stops at the 1 GB string-length cap with `string too long`, before the memory
/// limit matters (#709).
const RUNAWAY_MEMORY_STRINGS: &str = r##"<head><title>Hog</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  let s = 'x';
  for (;;) s = (s + s).replace('x', 'y');
</script>"##;

#[test]
fn a_runaway_script_at_the_top_level_is_stopped_at_the_memory_limit() {
    let _one_at_a_time = one_memory_test_at_a_time();
    let started = std::time::Instant::now();
    let result = HtmlEffect::from_source("hog", RUNAWAY_MEMORY_LOAD, &Props::new());
    let elapsed = started.elapsed();

    assert_out_of_memory(result);
    // It was the memory limit and not the load deadline: the error is a `Script`, and the stop
    // landed well inside the budget.
    assert!(
        elapsed.as_millis() < canvas_html::LOAD_BUDGET_MS as u128,
        "the memory stop took {elapsed:?}, past the {} ms load budget",
        canvas_html::LOAD_BUDGET_MS
    );
    assert_the_engine_still_works();
}

#[test]
fn a_runaway_frame_callback_is_stopped_at_the_memory_limit_and_the_effect_keeps_running() {
    let _one_at_a_time = one_memory_test_at_a_time();
    let mut effect = HtmlEffect::from_source("hog", RUNAWAY_MEMORY_FRAME, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(320, 200);

    let started = std::time::Instant::now();
    effect.update(DT, &mut canvas, &Inputs::default());
    let elapsed = started.elapsed();

    // The frame was stopped by the memory limit inside its 100 ms budget; a `Timeout` would
    // have been the deadline's doing.
    assert!(
        elapsed.as_millis() < canvas_html::FRAME_BUDGET_MS as u128,
        "the memory stop took {elapsed:?}, past the {} ms frame budget",
        canvas_html::FRAME_BUDGET_MS
    );
    assert_eq!(effect.errors().len(), 1, "one distinct error: {:?}", effect.errors());
    assert!(
        effect.errors()[0].contains("out of memory"),
        "the error must name memory: {:?}",
        effect.errors()
    );

    // The engine's loop is not stuck: the next frame runs, fails cleanly with the same message
    // and keeps the last good picture. This is what the time-runaway frame test asserts too.
    effect.update(DT, &mut canvas, &Inputs::default());
    assert_eq!(
        effect.errors().len(),
        1,
        "the same error, not a new one every frame: {:?}",
        effect.errors()
    );
    assert_eq!(pixels_near(&canvas, [0, 255, 0], 2), 320 * 200, "the good frame was lost");
}

#[test]
fn single_allocations_past_the_memory_limit_are_refused() {
    let _one_at_a_time = one_memory_test_at_a_time();
    for (what, body) in [
        ("an ArrayBuffer", "const b = new ArrayBuffer(1 << 30);"),
        ("a flat string", "const s = 'x'.repeat(1 << 29);"),
        ("a typed array", "const f = new Float64Array(1e8); f[0] = 1;"),
    ] {
        let html = format!(
            r##"<head><title>Hog</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  {body}
</script>"##
        );
        let started = std::time::Instant::now();
        let result = HtmlEffect::from_source("hog", &html, &Props::new());
        let elapsed = started.elapsed();
        assert_out_of_memory(result);
        assert!(
            elapsed.as_millis() < canvas_html::LOAD_BUDGET_MS as u128,
            "{what} was stopped after {elapsed:?}, past the {} ms load budget",
            canvas_html::LOAD_BUDGET_MS
        );
    }
    assert_the_engine_still_works();
}

#[test]
fn a_runaway_string_build_is_stopped_at_the_memory_limit() {
    let _one_at_a_time = one_memory_test_at_a_time();
    let started = std::time::Instant::now();
    let result = HtmlEffect::from_source("hog", RUNAWAY_MEMORY_STRINGS, &Props::new());
    let elapsed = started.elapsed();

    assert_out_of_memory(result);
    assert!(
        elapsed.as_millis() < canvas_html::LOAD_BUDGET_MS as u128,
        "the memory stop took {elapsed:?}, past the {} ms load budget",
        canvas_html::LOAD_BUDGET_MS
    );
    assert_the_engine_still_works();
}

#[test]
fn the_fixtures_still_run_inside_the_budget() {
    // Lumen draws 26 stroked rings over 320x200; generic.html fills the canvas with a
    // gradient. Neither may come near the frame budget.
    for (name, html) in [("lumen", LUMEN), ("generic", GENERIC)] {
        let mut effect = HtmlEffect::from_source(name, html, &Props::new()).expect("loads");
        let mut canvas = Canvas::new(320, 200);
        let started = std::time::Instant::now();
        for _ in 0..30 {
            effect.update(DT, &mut canvas, &Inputs::default());
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed.as_millis() < 30 * canvas_html::FRAME_BUDGET_MS as u128,
            "{name} took {elapsed:?} for 30 frames"
        );
        assert!(effect.errors().is_empty(), "{name} reported: {:?}", effect.errors());
    }
}

// ---------------------------------------------------------------- running

#[test]
fn lumen_runs_600_frames_without_a_js_error() {
    let mut effect = lumen();
    let canvas = run(&mut effect, 600);

    // No script error was reported in 600 frames.
    assert!(
        effect.errors().is_empty(),
        "lumen reported errors: {:?}",
        effect.errors()
    );
    // The canvas is not empty: the effect drew something.
    assert!(
        canvas.pixels.iter().any(|px| px.iter().any(|c| *c > 0.0)),
        "lumen drew nothing"
    );
}

#[test]
fn a_runtime_error_is_reported_and_the_last_good_frame_is_kept() {
    // The callback throws on its second frame; the first frame's picture must survive.
    let html = r##"<head><title>T</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var frame = 0;
  ctx.fillStyle = "#00ff00";
  function draw() {
    frame++;
    if (frame === 1) { ctx.fillRect(0, 0, 16, 16); }
    if (frame >= 2) { throw new Error("late failure"); }
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;
    let mut effect = HtmlEffect::from_source("t", html, &Props::new()).expect("loads");
    let canvas = run(&mut effect, 30);
    assert_eq!(effect.errors().len(), 1, "one distinct error: {:?}", effect.errors());
    assert!(effect.errors()[0].contains("late failure"));
    // The effect's 16x16 picture is a full green fill, so every one of the 320x200 canvas
    // pixels (nearest-sampled from it) is green.
    assert_eq!(pixels_near(&canvas, [0, 255, 0], 2), 320 * 200, "the good frame was lost");
}

#[test]
fn a_timer_queued_by_a_timer_runs_on_the_next_frame() {
    let html = r##"<head><title>T</title></head>
<body><canvas id="c" width="4" height="4"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#ff0000";
  setTimeout(function () {
    setTimeout(function () { ctx.fillRect(0, 0, 4, 4); }, 0);
  }, 0);
</script>"##;
    let mut effect = HtmlEffect::from_source("t", html, &Props::new()).expect("loads");
    // The first frame runs the first timer, which queues the second.
    let after_one = run(&mut effect, 1);
    assert_eq!(pixels_near(&after_one, [255, 0, 0], 2), 0, "the second timer ran too early");
    // The second frame runs the queued timer, which fills the 4x4 picture: every canvas
    // pixel is red.
    let after_two = run(&mut effect, 1);
    assert_eq!(pixels_near(&after_two, [255, 0, 0], 2), 320 * 200, "the queued timer was dropped");
}

#[test]
fn a_bad_canvas_size_is_a_parse_error() {
    let html = r#"<canvas id="c" width="99999" height="10"></canvas><script>var x = 1;</script>"#;
    match HtmlEffect::from_source("big", html, &Props::new()) {
        Err(canvas_html::HtmlError::Parse(_)) => {}
        Err(other) => panic!("expected a parse error, got {other}"),
        Ok(_) => panic!("a canvas over the size cap must not load"),
    }
}

#[test]
fn lumen_canvas_is_not_uniform_and_holds_the_palette_colors() {
    let mut effect = lumen();
    let canvas = run(&mut effect, 600);

    // Not uniform: many different colors on the canvas.
    let distinct = distinct_pixel_count(&canvas);
    assert!(distinct > 10, "the canvas has only {distinct} distinct colors");

    // The palette colors show up. Lumen strokes with the tints at 80% alpha over a
    // translucent background, so the exact colors are blended; a tolerance of 40 per
    // channel covers the blend.
    for hex in LUMEN_TINTS {
        let target: [u8; 3] = {
            let c: canvas_proto::Rgb8 = hex.parse().expect("a hex color");
            [c.r, c.g, c.b]
        };
        let near = pixels_near(&canvas, target, 40);
        assert!(near > 100, "the color {hex} appears on only {near} pixels");
    }
}

#[test]
fn lumen_with_speed_zero_draws_the_same_frame_every_time() {
    let mut effect = lumen();
    // Speed 0 freezes the animation: the rings stop moving and stop growing.
    let mut props = effect.schema().defaults();
    props.insert("speed".to_string(), PropValue::Number(0.0));
    effect.init(&props);

    // Lumen never moves at speed 0, but each frame strokes the same rings again, and the
    // anti-aliased edge pixels take a few hundred frames to saturate (the rings are
    // re-stroked, so the picture settles). The test waits for the picture to settle.
    let mut canvas = run(&mut effect, 500);
    let first = canvas.pixels.clone();

    // The next 60 frames must not change the picture.
    for _ in 0..60 {
        effect.update(DT, &mut canvas, &Inputs::default());
    }

    assert_eq!(
        first.len(),
        canvas.pixels.len(),
        "the canvas changed size"
    );
    assert!(
        first == canvas.pixels,
        "a speed-0 effect must draw identical frames"
    );
}

#[test]
fn a_props_change_on_a_live_instance_updates_the_globals() {
    let mut effect = lumen();
    // Lumen paints its background every frame, so a new background color shows up in
    // the picture once the frames have replaced the old one.
    let mut props = effect.schema().defaults();
    props.insert(
        "background".to_string(),
        PropValue::Color("#00ff00".parse().expect("a hex color")),
    );
    effect.init(&props);
    let canvas = run(&mut effect, 120);

    let green = pixels_near(&canvas, [0, 255, 0], 12);
    assert!(green > 1000, "the new background color did not take effect ({green} green pixels)");
}

// ---------------------------------------------------------------- generic

#[test]
fn a_generic_html_effect_works() {
    let effect = HtmlEffect::from_source("generic", GENERIC, &Props::new()).expect("generic loads");
    let schema = effect.schema();

    assert_eq!(schema.name, "Generic Test Effect");
    assert_eq!(schema.properties.len(), 4);
    assert_eq!(
        schema.defaults().get("speed"),
        Some(&PropValue::Number(20.0))
    );
    assert_eq!(
        schema.defaults().get("showArc"),
        Some(&PropValue::Bool(true))
    );
    assert!(matches!(
        schema.properties[1].kind,
        PropKind::Bool { default: true }
    ));

    let mut effect = effect;
    let canvas = run(&mut effect, 120);
    assert!(distinct_pixel_count(&canvas) > 10, "the generic effect drew nothing");
}

#[test]
fn a_boolean_property_hides_the_arc_when_it_is_false() {
    let mut effect = HtmlEffect::from_source("generic", GENERIC, &Props::new()).expect("loads");
    let mut props = effect.schema().defaults();
    props.insert("showArc".to_string(), PropValue::Bool(false));
    effect.init(&props);

    let without_arc = run(&mut effect, 60);

    // With the arc on, the picture differs.
    let mut effect = HtmlEffect::from_source("generic", GENERIC, &Props::new()).expect("loads");
    let mut props = effect.schema().defaults();
    props.insert("showArc".to_string(), PropValue::Bool(true));
    effect.init(&props);
    let with_arc = run(&mut effect, 60);

    assert!(
        without_arc.pixels != with_arc.pixels,
        "the boolean property had no effect on the drawing"
    );
}

// ---------------------------------------------------------------- properties and stepping

#[test]
fn every_property_type_parses_from_its_meta_tag() {
    let html = r##"<head><title>K</title>
<meta property="mode" label="Mode" type="combobox" values="a,b,c" default="b" />
<meta property="tint" label="Tint" type="hue" default="120" />
<meta property="label" label="Label" type="textfield" default="hi" />
<meta property="flag" label="Flag" type="boolean" default="1" />
</head><script>var x = 1;</script>"##;
    let effect = HtmlEffect::from_source("k", html, &Props::new()).expect("loads");
    let schema = effect.schema();
    assert_eq!(schema.properties.len(), 4);
    assert!(matches!(
        &schema.properties[0].kind,
        PropKind::Choice { options, default } if options.len() == 3 && default.as_str() == "b"
    ));
    assert!(matches!(
        &schema.properties[1].kind,
        PropKind::Hue { default } if *default == 120.0
    ));
    assert!(matches!(
        &schema.properties[2].kind,
        PropKind::Choice { options, default } if options.len() == 1 && default.as_str() == "hi"
    ));
    assert!(matches!(
        &schema.properties[3].kind,
        PropKind::Bool { default: true }
    ));
    // No canvas element: the default 320x200 applies.
    assert_eq!(effect.size(), (320, 200));
}

#[test]
fn an_update_runs_whole_60hz_frames_capped_at_four() {
    // Each frame paints the frame count into the red channel.
    let html = r##"<head><title>F</title></head><body><canvas id="c" width="4" height="4"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  function tick() {
    n++;
    ctx.fillStyle = "rgb(" + n + ",0,0)";
    ctx.fillRect(0, 0, 4, 4);
    window.requestAnimationFrame(tick);
  }
  window.requestAnimationFrame(tick);
</script>"##;
    let mut effect = HtmlEffect::from_source("f", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(4, 4);
    let inputs = Inputs::default();

    // One whole frame at 60 Hz.
    effect.update(0.0167, &mut canvas, &inputs);
    assert_eq!((canvas.pixels[0][0] * 255.0).round() as u32, 1);

    // A 0.1 s step asks for six frames; at most four run, so the counter reaches 5.
    effect.update(0.1, &mut canvas, &inputs);
    assert_eq!((canvas.pixels[0][0] * 255.0).round() as u32, 5);
}

#[test]
fn every_canvas_method_the_brief_lists_runs_without_error() {
    let html = r##"<head><title>M</title></head><body><canvas id="c" width="8" height="8"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.globalAlpha = 0.5;
  ctx.lineWidth = 2;
  ctx.strokeStyle = "rgb(255, 0, 0)";
  ctx.fillStyle = "hsl(120, 100%, 50%)";
  ctx.globalCompositeOperation = "lighter";
  ctx.clearRect(0, 0, 8, 8);
  ctx.fillRect(0, 0, 8, 8);
  ctx.strokeRect(1, 1, 6, 6);
  ctx.beginPath();
  ctx.moveTo(0, 0);
  ctx.lineTo(8, 0);
  ctx.quadraticCurveTo(4, 4, 0, 8);
  ctx.bezierCurveTo(1, 1, 2, 2, 3, 3);
  ctx.closePath();
  ctx.fill();
  ctx.stroke();
  ctx.beginPath();
  ctx.arc(4, 4, 2, 0, Math.PI, false);
  ctx.ellipse(4, 4, 3, 2, 0, 0, Math.PI * 2, false);
  ctx.rect(1, 1, 2, 2);
  ctx.stroke();
  ctx.save();
  ctx.translate(1, 1);
  ctx.rotate(0.1);
  ctx.scale(1, 1);
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.resetTransform();
  ctx.restore();
  var g = ctx.createLinearGradient(0, 0, 8, 8);
  g.addColorStop(0, "#ff0000");
  g.addColorStop(1, "#0000ff");
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 8, 8);
  var r = ctx.createRadialGradient(4, 4, 1, 4, 4, 4);
  r.addColorStop(0, "#ffffff");
  r.addColorStop(1, "#000000");
  ctx.fillStyle = r;
  ctx.fillRect(0, 0, 8, 8);
  var img = ctx.getImageData(0, 0, 8, 8);
  ctx.putImageData(img, 0, 0);
  ctx.putImageData(ctx.createImageData(2, 2), 0, 0);
  ctx.fillText("hello", 1, 1);
  console.log("done");
</script>"##;
    let mut effect = HtmlEffect::from_source("m", html, &Props::new()).expect("loads");
    let canvas = run(&mut effect, 2);
    assert!(effect.errors().is_empty(), "canvas methods reported: {:?}", effect.errors());
    assert!(
        canvas.pixels.iter().any(|px| px.iter().any(|c| *c > 0.0)),
        "the canvas methods drew nothing"
    );
}

/// The box (left, top, right, bottom) of the pixels an effect lights with `draw`, on a 100x100 canvas.
fn lit_box(draw: &str) -> (usize, usize, usize, usize) {
    let html = format!(
        r##"<head><title>T</title></head><body><canvas id="c" width="100" height="100"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#ffffff";
  {draw}
</script>"##
    );
    let mut effect = HtmlEffect::from_source("t", &html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    effect.update(1.0 / 60.0, &mut canvas, &Inputs::default());
    assert!(effect.errors().is_empty(), "{:?}", effect.errors());
    let lit = |i: usize| canvas.pixels[i][0] > 0.5;
    let at = |f: fn(usize) -> usize| (0..100 * 100).filter(|i| lit(*i)).map(f).collect::<Vec<_>>();
    let (xs, ys) = (at(|i| i % 100), at(|i| i / 100));
    match (xs.iter().min(), ys.iter().min(), xs.iter().max(), ys.iter().max()) {
        (Some(l), Some(t), Some(r), Some(b)) => (*l, *t, r + 1, b + 1),
        _ => panic!("nothing was drawn by: {draw}"),
    }
}

/// `rotate` takes radians, and each call works in the space the calls before it made, as in a
/// browser: move, then turn, turns around the point moved to. The boxes are what Edge draws.
#[test]
fn moving_turning_and_scaling_stack_as_in_a_browser_1158() {
    let quarter = "ctx.translate(50, 50); ctx.rotate(Math.PI / 2); ctx.fillRect(0, -5, 40, 10);";
    assert_eq!(lit_box(quarter), (45, 50, 55, 90), "a quarter turn around the point moved to");
    assert_eq!(lit_box("ctx.scale(2, 2); ctx.translate(20, 0); ctx.fillRect(0, 0, 10, 10);"), (40, 0, 60, 20), "a move is scaled by the scale before it");
    assert_eq!(lit_box("ctx.translate(20, 10); ctx.scale(2, 3); ctx.fillRect(0, 0, 10, 10);"), (20, 10, 40, 40), "a scale keeps the point moved to");
    assert_eq!(lit_box("ctx.rotate(Math.PI / 2); ctx.translate(10, -40); ctx.fillRect(0, 0, 20, 10);"), (30, 10, 40, 30), "a move goes the way the turn points");
    let nested = "ctx.translate(50, 50); ctx.save(); ctx.rotate(Math.PI); ctx.scale(9, 9); ctx.restore(); ctx.fillRect(0, 0, 10, 10);";
    assert_eq!(lit_box(nested), (50, 50, 60, 60), "restore brings the old space back");
    let nothing = "ctx.translate(50, 50); ctx.rotate(NaN); ctx.scale(Infinity, 1); ctx.translate(NaN, 0); ctx.fillRect(0, 0, 10, 10);";
    assert_eq!(lit_box(nothing), (50, 50, 60, 60), "a number that is none is ignored");
}

/// A point stays where the transform put it when the script added it; moving, turning or scaling
/// afterward changes only what comes next, and the pen of a stroke. The boxes are what Edge draws.
#[test]
fn a_path_stays_where_it_was_built_1150() {
    let white = |draw: &str| lit_box(&format!("ctx.strokeStyle = '#ffffff'; {draw}"));
    let cases = [
        ("ctx.beginPath(); ctx.rect(0, 0, 10, 10); ctx.translate(40, 20); ctx.fill();", (0, 0, 10, 10)),
        ("ctx.beginPath(); ctx.moveTo(50, 50); ctx.translate(50, 50); ctx.lineTo(20, 0); ctx.lineTo(20, 20); ctx.fill();", (51, 50, 70, 69)),
        ("ctx.translate(50, 50); ctx.beginPath(); for (var i = 0; i < 4; i++) { ctx.rotate(Math.PI / 2); ctx.lineTo(30, 0); } ctx.fill();", (21, 21, 79, 79)),
        ("ctx.beginPath(); ctx.arc(20, 20, 10, 0, Math.PI * 2); ctx.translate(40, 40); ctx.lineWidth = 4; ctx.stroke();", (8, 8, 32, 32)),
        ("ctx.beginPath(); ctx.arc(20, 20, 10, 0, Math.PI * 2); ctx.scale(2, 1); ctx.lineWidth = 4; ctx.stroke();", (6, 8, 34, 32)),
        ("ctx.save(); ctx.scale(4, 4); ctx.beginPath(); ctx.rect(5, 5, 10, 10); ctx.restore(); ctx.lineWidth = 2; ctx.stroke();", (19, 19, 61, 61)),
        ("ctx.beginPath(); ctx.rect(0, 0, 20, 20); ctx.translate(10, 10); ctx.clip(); ctx.fillRect(0, 0, 50, 50);", (10, 10, 20, 20)),
        ("ctx.beginPath(); ctx.rect(10, 10, 10, 10); ctx.save(); ctx.scale(0, 0); ctx.lineTo(90, 90); ctx.fill(); ctx.restore(); ctx.fill();", (10, 10, 20, 20)),
        ("ctx.beginPath(); ctx.rect(10, 10, 10, 10); ctx.closePath(); ctx.setTransform(2, 0, 0, 2, 0, 0); ctx.rect(30, 30, 10, 10); ctx.setTransform(1, 0, 0, 1, 0, 0); ctx.fill();", (10, 10, 80, 80)),
    ];
    // Edge and tiny-skia round the last pixel of a slanted edge differently, so one pixel is allowed.
    let near = |a: usize, b: usize| a.abs_diff(b) <= 1;
    let same = |a: (usize, usize, usize, usize), b: (usize, usize, usize, usize)| near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2) && near(a.3, b.3);
    let wrong: Vec<_> = cases.iter().filter(|(draw, edge)| !same(white(draw), *edge)).map(|(draw, edge)| (white(draw), *edge, *draw)).collect();
    assert!(wrong.is_empty(), "(drawn, Edge, code): {wrong:#?}");
}

// ---------------------------------------------------------------- compute

/// Times Lumen at a canvas of `width` x `height` (the script still sees 320x200; the
/// canvas size is the render scale), and returns the mean microseconds per 60 Hz frame.
fn lumen_us_per_frame(width: u32, height: u32) -> f64 {
    let mut effect = lumen();
    let mut canvas = Canvas::new(width, height);
    let inputs = Inputs::default();

    // Warm up: the first frames fill the caches and the first strokes size the pixmap.
    for _ in 0..60 {
        effect.update(DT, &mut canvas, &inputs);
    }

    let frames = 1800;
    let start = std::time::Instant::now();
    for _ in 0..frames {
        effect.update(DT, &mut canvas, &inputs);
    }
    let elapsed = start.elapsed();
    let per_frame = elapsed.as_secs_f64() * 1e6 / frames as f64;
    println!("lumen at {width}x{height}: {frames} frames in {elapsed:?}");
    println!("lumen at {width}x{height}: mean {per_frame:.1} us/frame");
    assert!(effect.errors().is_empty(), "lumen reported errors: {:?}", effect.errors());
    per_frame
}

/// The compute budget: Lumen at 50% render scale (160x100) must cost at most 1 ms per
/// 60 Hz frame in release. Run with
/// `cargo test -p canvas-html --release --test effects -- --ignored --nocapture`.
#[test]
#[ignore = "a release-mode benchmark; run it explicitly"]
fn lumen_frame_cost_at_50_percent() {
    let per_frame = lumen_us_per_frame(160, 100);
    assert!(
        per_frame <= 1000.0,
        "lumen costs {per_frame:.1} us/frame at 50%, the budget is 1000 us/frame"
    );
}

/// Reference timings: Lumen at 100% (320x200) and 25% (80x50). Printed, not asserted.
#[test]
#[ignore = "a release-mode benchmark; run it explicitly"]
fn lumen_frame_cost_reference_scales() {
    lumen_us_per_frame(320, 200);
    lumen_us_per_frame(80, 50);
}

/// The CIE L*a*b* colour of an sRGB pixel, for ΔE comparisons.
fn lab(rgb: [f32; 3]) -> [f32; 3] {
    let lin = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(rgb[0]), lin(rgb[1]), lin(rgb[2]));
    let x = (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047;
    let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let z = (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883;
    let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn delta_e76(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The share of pixels within ΔE 15 of each palette colour.
fn palette_shares(pixels: &[[f32; 3]], palette: &[[f32; 3]]) -> Vec<f32> {
    let labs: Vec<[f32; 3]> = palette.iter().map(|&p| lab(p)).collect();
    palette
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let hits = pixels
                .iter()
                .filter(|&&px| delta_e76(lab(px), labs[i]) <= 15.0)
                .count();
            hits as f32 / pixels.len() as f32
        })
        .collect()
}

/// Lumen at 100% (320x200) against Lumen at 50% (160x100), both seeded the same and run
/// for 600 frames. The 100% picture is box-downsampled to 160x100. Mean RGB per channel
/// must agree within 3 levels, and the palette shares within 3 percentage points.
#[test]
fn lumen_at_half_scale_matches_full_scale_statistically() {
    let props = compare_props();
    let mut full = HtmlEffect::from_source_seeded("lumen", LUMEN, &props, LUMEN_SEED).expect("loads");
    let mut half = HtmlEffect::from_source_seeded("lumen", LUMEN, &props, LUMEN_SEED).expect("loads");

    let mut full_canvas = Canvas::new(320, 200);
    let mut half_canvas = Canvas::new(160, 100);
    let inputs = Inputs::default();
    for _ in 0..600 {
        full.update(DT, &mut full_canvas, &inputs);
        half.update(DT, &mut half_canvas, &inputs);
    }
    assert!(full.errors().is_empty() && half.errors().is_empty());

    // Box-downsample the 100% picture to 160x100 (2x2 mean).
    let mut down: Vec<[f32; 3]> = Vec::with_capacity(160 * 100);
    for y in 0..100u32 {
        for x in 0..160u32 {
            let mut acc = [0.0f32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = full_canvas.get(x * 2 + dx, y * 2 + dy);
                for k in 0..3 {
                    acc[k] += p[k] * 0.25;
                }
            }
            down.push(acc);
        }
    }

    let mean = |px: &[[f32; 3]]| {
        let mut m = [0.0f64; 3];
        for p in px {
            for k in 0..3 {
                m[k] += p[k] as f64 * 255.0;
            }
        }
        m.map(|v| v / px.len() as f64)
    };
    let (mean_full, mean_half) = (mean(&down), mean(&half_canvas.pixels));
    for k in 0..3 {
        let diff = (mean_full[k] - mean_half[k]).abs();
        println!("mean channel {k}: 100% {:.2}, 50% {:.2}, diff {diff:.2}", mean_full[k], mean_half[k]);
        assert!(diff <= 3.0, "mean channel {k} differs by {diff:.2} levels");
    }

    let palette: Vec<[f32; 3]> = [
        props.get("background"),
        props.get("tint1"),
        props.get("tint2"),
        props.get("tint3"),
    ]
    .iter()
    .map(|v| match v {
        Some(PropValue::Color(c)) => [c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0],
        _ => panic!("the compare props hold four colours"),
    })
    .collect();
    let shares_full = palette_shares(&down, &palette);
    let shares_half = palette_shares(&half_canvas.pixels, &palette);
    for i in 0..palette.len() {
        let diff = (shares_full[i] - shares_half[i]).abs() * 100.0;
        println!(
            "palette {i}: 100% {:.1}%, 50% {:.1}%, diff {diff:.2} pp",
            shares_full[i] * 100.0,
            shares_half[i] * 100.0
        );
        assert!(diff <= 3.0, "palette colour {i} share differs by {diff:.2} pp");
    }
}

/// Writes Lumen's picture after `LUMEN_DUMP_FRAMES` frames (default 600), seed 1000 (the
/// seed `tools/poison-compare/js/render.mjs` gives its first run), as raw RGB bytes to the
/// path in `LUMEN_DUMP`. The Chromium-comparison dump; ignored by default.
#[test]
#[ignore = "writes a comparison dump; set LUMEN_DUMP"]
fn dump_lumen_seed_1000() {
    let path = std::env::var("LUMEN_DUMP").expect("set LUMEN_DUMP");
    let frames: usize = std::env::var("LUMEN_DUMP_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600);
    let mut effect =
        HtmlEffect::from_source_seeded("lumen", LUMEN, &compare_props(), 1000).expect("loads");
    let canvas = run(&mut effect, frames);
    let mut bytes = Vec::with_capacity(canvas.pixels.len() * 3);
    for px in &canvas.pixels {
        let c = canvas_proto::Rgb8::from_f32(*px);
        bytes.extend_from_slice(&[c.r, c.g, c.b]);
    }
    std::fs::write(&path, bytes).expect("write the dump");
}

#[test]
fn set_timeout_honours_its_delay() {
    // A browser-style loop: step() re-arms itself every 1000 ms. After one second of frames
    // it has run once or twice, never once per frame. The canvas turns red once it has run
    // three times.
    let html = r##"<head><title>T</title></head>
<body><canvas id="c" width="4" height="4"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  function step() { n++; setTimeout(step, 1000); }
  step();
  function draw() {
    ctx.fillStyle = n >= 3 ? "#ff0000" : "#00ff00";
    ctx.fillRect(0, 0, 4, 4);
    requestAnimationFrame(draw);
  }
  requestAnimationFrame(draw);
</script>"##;
    let mut effect = HtmlEffect::from_source("t", html, &Props::new()).expect("loads");
    let canvas = run(&mut effect, 60);
    assert_eq!(pixels_near(&canvas, [255, 0, 0], 2), 0, "step() ran about once per frame");
}

/// A page whose scripts each burn `iterations` loop iterations.
fn page(iterations: u64, scripts: usize) -> String {
    let one = format!("<script>for (var i = 0; i < {iterations}; i++) {{}}</script>");
    format!(
        "<head><title>T</title></head><body><canvas id=\"c\" width=\"4\" height=\"4\"></canvas></body>{}",
        one.repeat(scripts)
    )
}

/// Turn one probe load into a sample for the calibration loop: `None` means the scripts did
/// not fit the load budget. Only a `Timeout` means that. Any other load error is a fault in
/// the probe or the library, and silently reading it as a budget overrun hides the real
/// failure (PR #69 review, follow-up #72); it must surface instead.
fn load_outcome(result: &Result<canvas_html::HtmlEffect, canvas_html::HtmlError>, took: f64) -> Option<f64> {
    match result {
        Ok(_) => Some(took),
        Err(canvas_html::HtmlError::Timeout(_)) => None,
        Err(other) => panic!("the probe page failed to load with a reason that is not a timeout: {other}"),
    }
}

/// How long the page takes to load, in seconds. `None` when the load ran out of time, which
/// means the scripts did not fit in the load budget.
fn load_seconds(iterations: u64, scripts: usize) -> Option<f64> {
    let start = std::time::Instant::now();
    let result = HtmlEffect::from_source("t", &page(iterations, scripts), &Props::new());
    let took = start.elapsed().as_secs_f64();
    load_outcome(&result, took)
}

#[test]
#[should_panic(expected = "reason that is not a timeout")]
fn a_non_timeout_load_error_is_not_read_as_a_budget_overrun() {
    // A script that throws fails to load with `HtmlError::Script`, not `Timeout`. The
    // calibration loop reads `None` as "the scripts did not fit the budget", so mapping this
    // error to `None` would report a load fault as a measurement. The probe must panic on it.
    let html = r##"<head><title>T</title></head>
<body><canvas id="c" width="4" height="4"></canvas></body>
<script>throw new Error("a plain script fault");</script>"##;
    let start = std::time::Instant::now();
    let result = HtmlEffect::from_source("t", html, &Props::new());
    let took = start.elapsed().as_secs_f64();
    let _ = load_outcome(&result, took);
}

#[test]
fn the_load_budget_covers_all_scripts_together() {
    // The load budget is one for the whole load, not one per script: a page with several
    // scripts, each of them inside the budget on its own, must still fail to load.
    //
    // The scripts cost what the calibration says they cost on this machine, so the test does
    // not depend on how fast the machine is: the calibration is a warm-up, the fixed cost of
    // a load is taken off, and the budget itself is the yardstick (class `cause:timing-test`,
    // #51).
    let budget_seconds = canvas_html::LOAD_BUDGET_MS as f64 / 1000.0;
    // What a page costs before any script runs: the context, the parse, the first run.
    let overhead = load_seconds(0, 1).expect("a page with an empty script loads");
    // A warm-up: the first load on a machine pays for the caches.
    let _ = load_seconds(1, 1);

    // The cost of one iteration, measured over a probe long enough that the fixed cost of a
    // load is a small share of it.
    let mut probe = 100u64;
    let per_iter = loop {
        match load_seconds(probe, 1) {
            Some(took) => {
                let script = (took - overhead).max(0.0);
                if script >= 0.3 {
                    break script / probe as f64;
                }
                probe *= 2;
            }
            None => {
                // The probe did not fit in the load budget: this machine is slow, so one
                // iteration costs at least (the budget / the iterations that did not fit).
                break budget_seconds / probe as f64;
            }
        }
    };

    // Two fifths of the budget for one script: it is well inside the budget on its own, and
    // several of them together are not. The cost of an iteration is floored, so a probe that
    // read as free cannot divide by zero or ask for more iterations than a script can hold.
    let mut iterations = ((budget_seconds * 0.4 / per_iter.max(1e-12)).round() as u64).clamp(1, 2_000_000_000);
    // The cost of one script: the best of three loads, so one preempted sample cannot make a
    // script look dearer (the page would then get too few scripts to pass the budget). One
    // script of this size must fit inside the budget: that is what makes the failure below
    // proof that the budget is shared and not one budget per script.
    let one_script = loop {
        let samples: Vec<f64> = (0..3).filter_map(|_| load_seconds(iterations, 1)).collect();
        if samples.len() == 3 {
            let best = samples.iter().copied().fold(f64::MAX, f64::min);
            break (best - overhead).max(1e-3);
        }
        assert!(iterations > 1, "even a one-iteration script does not fit in the budget");
        iterations /= 2;
    };

    // Enough scripts to be over the budget together, whatever the machine's speed: each of
    // them fits inside the budget on its own, as measured above. The count is computed in
    // floating point and capped before it becomes a `usize`.
    let scripts = (budget_seconds / one_script).ceil().min(62.0) as usize + 2;
    // The measurements, printed so a repeated run (#72) can read their spread off `--nocapture`.
    eprintln!(
        "load-budget per_iter={per_iter:.6e} s one_script={one_script:.4} s iterations={iterations} scripts={scripts} budget={budget_seconds:.3} s"
    );
    let result = HtmlEffect::from_source("t", &page(iterations, scripts), &Props::new());
    assert!(
        matches!(result, Err(canvas_html::HtmlError::Timeout(_))),
        "{scripts} scripts of {iterations} iterations ({one_script:.2} s each) should not fit in one {} ms budget",
        canvas_html::LOAD_BUDGET_MS
    );
}

#[test]
fn the_budget_left_for_a_script_is_the_whole_budget_less_the_scripts_before_it() {
    // Four scripts of 900 ms each: the third has 200 ms left and the fourth has none. The
    // budget is one for the whole load.
    assert_eq!(canvas_html::remaining_budget(2_000, 0), Some(2_000));
    assert_eq!(canvas_html::remaining_budget(2_000, 900), Some(1_100));
    assert_eq!(canvas_html::remaining_budget(2_000, 1_800), Some(200));
    assert_eq!(canvas_html::remaining_budget(2_000, 2_000), None);
    assert_eq!(canvas_html::remaining_budget(2_000, 2_001), None);
    // A limit shorter than a second is a limit, not nothing.
    assert_eq!(canvas_html::remaining_budget(40, 39), Some(1));
    assert_eq!(canvas_html::remaining_budget(40, 40), None);
}

#[test]
fn the_largest_allowed_canvas_can_be_read_back() {
    // 4096 x 4096 is the biggest canvas the loader accepts; its getImageData buffer is 64 MB
    // and must fit under the JS heap cap with headroom.
    let html = r##"<head><title>T</title></head>
<body><canvas id="c" width="4096" height="4096"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var img = ctx.getImageData(0, 0, 4096, 4096);
  if (img.data.length !== 4096 * 4096 * 4) { throw new Error("short read " + img.data.length); }
</script>"##;
    let result = HtmlEffect::from_source("t", html, &Props::new());
    assert!(result.is_ok(), "a max-size getImageData failed: {:?}", result.err());
}

#[test]
fn an_impossible_image_size_is_an_error_in_the_effect() {
    // Each call throws a RangeError the script can catch. 65,536 x 65,536 is 0 in 32 bits.
    let html = r##"<head><title>T</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var calls = [
    function () { ctx.getImageData(0, 0, 1000000, 1000000); },
    function () { ctx.getImageData(0, 0, Infinity, Infinity); },
    function () { ctx.getImageData(0, 0, 65536, 65536); },
    function () { ctx.createImageData(1000000, 1000000); },
    function () { ctx.createImageData(65536, 65536); },
    function () { ctx.createImageData(1, 4294967295); }
  ];
  for (var i = 0; i < calls.length; i++) {
    var threw = false;
    try { calls[i](); } catch (e) { threw = e instanceof RangeError; }
    if (!threw) { throw new Error("call " + i + " was not refused"); }
  }
  if (ctx.getImageData(0, 0, 8, 1000).data.length !== 32000) { throw new Error("a tall read is allowed"); }
</script>"##;
    let result = HtmlEffect::from_source("t", html, &Props::new());
    assert!(result.is_ok(), "{:?}", result.err());

    // Uncaught, at load and in a frame: the effect fails, the process goes on.
    let at_load = html.replace("var calls", "ctx.getImageData(0, 0, 1000000, 1000000); var calls");
    assert!(HtmlEffect::from_source("t", &at_load, &Props::new()).is_err());
    let in_frame = r##"<head><title>T</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  requestAnimationFrame(function () { ctx.getImageData(0, 0, 1000000, 1000000); });
</script>"##;
    let mut effect = HtmlEffect::from_source("t", in_frame, &Props::new()).expect("loads");
    run(&mut effect, 2);
    assert!(!effect.errors().is_empty(), "the frame's error is reported");
}

/// Loads an effect on its own thread, so a script nothing stops fails the test instead of
/// holding it up forever.
fn load_or_give_up(name: &str, script: &str) -> Result<(), String> {
    let html = format!(
        r##"<head><title>T</title><meta property="speed" label="Speed" type="number" min="0" max="10" default="5" /></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>var ctx = document.getElementById("c").getContext("2d"); {script}</script>"##
    );
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(HtmlEffect::from_source("t", &html, &Props::new()).map(|_| ()).map_err(|e| e.to_string())));
    rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap_or_else(|_| panic!("{name}: nothing stopped the script"))
}

#[test]
fn an_endless_loop_is_stopped_wherever_the_stop_lands() {
    // Each loop spends its time in script code that the host calls, so that is where the stop
    // lands. The host must pass it on.
    for (name, script) in [
        ("a state property", "Object.defineProperty(ctx, 'globalAlpha', { get: function () { for (;;) {} } }); for (;;) ctx.fillRect(0, 0, 1, 1);"),
        ("a style", "Object.defineProperty(ctx, 'fillStyle', { get: function () { for (;;) {} } }); for (;;) ctx.save();"),
        ("an image's width", "var image = { get width() { for (;;) {} } }; for (;;) ctx.putImageData(image, 0, 0);"),
        ("a gradient", "var g = { get __gradientData() { for (;;) {} } }; for (;;) ctx.fillStyle = g;"),
        ("a saved property", "Object.defineProperty(Object.prototype, '__fillStyle', { configurable: true, get: function () { return '#000'; }, set: function () { for (;;) {} } }); delete ctx.__fillStyle; ctx.__fillStyle = 1; for (;;) ctx.save();"),
        ("the saved list", "Object.defineProperty(Array.prototype, '0', { configurable: true, get: function () {}, set: function () { for (;;) {} } }); for (;;) ctx.save();"),
        ("a promise", "for (;;) new Promise(function () { for (;;) {} });"),
        ("a promise in a try", "for (;;) { try { new Promise(function () { for (;;) {} }); } catch (e) {} }"),
        ("a large read in a try", "for (;;) { try { ctx.getImageData(0, 0, 4096, 4096); } catch (e) {} }"),
        ("a large write", "var image = ctx.createImageData(1, 16000000); for (;;) ctx.putImageData(image, 0, 0);"),
    ] {
        let error = load_or_give_up(name, script).expect_err(name);
        assert!(error.contains("longer than"), "{name}: {error}");
    }
    let error = load_or_give_up("a setting", "Object.defineProperty(window, 'speed', { set: function () { for (;;) {} } });");
    assert!(error.is_err(), "a setting's setter is stopped");
}

#[test]
fn the_saved_states_cannot_be_replaced_by_the_script() {
    // The stack is out of the script's reach: nothing it writes under the old names changes it.
    load_or_give_up("the stack", "window.__ctxStateStack = 5; ctx.__stateStack = 5; ctx.fillStyle = '#ff0000'; ctx.save(); ctx.fillStyle = '#00ff00'; ctx.restore(); if (ctx.fillStyle !== '#ff0000') { throw new Error(ctx.fillStyle); }").expect("loads");
}

/// The state stack, gradient stops and the path are kept in Rust, where the script's memory limit
/// does not count. Each script would take gigabytes without its own bound.
#[test]
fn what_an_effect_keeps_in_rust_is_bounded() {
    for (name, script) in [
        ("saved gradients", "var g = ctx.createLinearGradient(0, 0, 8, 8); for (var i = 0; i < 100000; i++) { g.addColorStop(i / 100000, '#fff'); } ctx.fillStyle = g; for (var j = 0; j < 20000; j++) { ctx.save(); }"),
        ("a path", "for (var i = 0; i < 3000000; i++) { ctx.lineTo(i % 8, 1); }"),
    ] {
        // Both either finish or run out of time; neither may take the process down.
        let _ = load_or_give_up(name, script);
    }
}

#[test]
fn an_effect_that_saves_every_frame_and_never_restores_keeps_running() {
    let script = "for (var i = 0; i < 1000; i++) { ctx.lineWidth = i + 1; ctx.save(); } \
         ctx.lineWidth = 5000; ctx.restore(); if (ctx.lineWidth !== 1000) { throw new Error('width ' + ctx.lineWidth); } \
         for (var j = 0; j < 400; j++) { ctx.restore(); } \
         if (ctx.lineWidth !== 745) { throw new Error('oldest ' + ctx.lineWidth); }";
    load_or_give_up("unbalanced saves", script).expect("loads");
}

#[test]
fn a_shape_far_outside_any_canvas_paints_nothing_and_does_not_panic() {
    let script = "ctx.beginPath(); ctx.ellipse(0, 0, 1e30, 1e30, 0, 0, -1e30); ctx.fill(); ctx.lineWidth = 1e30; ctx.stroke(); \
         ctx.beginPath(); ctx.moveTo(1, 1); ctx.lineTo(7, 7); ctx.stroke(); \
         ctx.beginPath(); ctx.moveTo(0, -6e8); ctx.lineTo(8, 8); ctx.lineTo(0, 8); ctx.fill(); \
         ctx.putImageData(ctx.createImageData(2, 2), 2147483647, 2147483647); ctx.getImageData(0, 0, 0, Infinity); \
         if (ctx.getImageData(0, 0, 8, 8).data.some(function (v) { return v !== 0; })) { throw new Error('painted'); }";
    load_or_give_up("far shapes", script).expect("loads");
    // Shapes that are only much larger than the canvas still cover it.
    for (name, shape) in [
        ("a circle", "ctx.beginPath(); ctx.arc(0, 0, 5e5, 0, 7); ctx.fill();"),
        ("a rectangle", "ctx.fillRect(-1e9, -1e9, 2e9, 2e9);"),
        ("a blended rectangle", "ctx.scale(-3, 2); ctx.globalCompositeOperation = 'lighter'; ctx.fillRect(-1e9, -1e9, 2e9, 2e9); ctx.resetTransform();"),
    ] {
        let script = format!(
            "ctx.fillStyle = '#ff0000'; {shape} var d = ctx.getImageData(4, 4, 1, 1).data; if (d[0] !== 255) {{ throw new Error('red ' + d[0]); }} \
             ctx.clearRect(-1e9, -1e9, 2e9, 2e9); if (ctx.getImageData(4, 4, 1, 1).data[3] !== 0) {{ throw new Error('not cleared'); }}"
        );
        load_or_give_up(name, &script).expect(name);
    }
}

/// One paint cannot be stopped midway, so one that would take minutes is not started.
#[test]
fn one_paint_of_a_huge_path_is_left_out() {
    let script = "function path(n) { ctx.beginPath(); for (var i = 0; i < n; i++) { ctx.lineTo(i % 8, (i * 5) % 8); } } \
         ctx.setTransform(1, 0, 0, 1000, 0, -3000); path(20000); ctx.lineWidth = 50; ctx.fill(); ctx.stroke(); \
         if (ctx.getImageData(0, 0, 8, 8).data.some(function (v) { return v !== 0; })) { throw new Error('painted'); } \
         ctx.resetTransform(); path(20000); ctx.lineWidth = 1; ctx.stroke(); \
         if (ctx.getImageData(4, 4, 1, 1).data[3] === 0) { throw new Error('a long path of short lines is painted'); }";
    load_or_give_up("a huge path", script).expect("loads");
}

/// Turning the canvas between the points of a long path makes each point a long call in Rust, which
/// the script engine's own clock does not see. Every path call checks the time itself (#1150).
#[test]
fn a_long_path_on_a_turning_canvas_is_stopped_at_the_budget() {
    let calls = [
        "ctx.moveTo(1, 1)",
        "ctx.lineTo(1, 1)",
        "ctx.quadraticCurveTo(1, 1, 2, 2)",
        "ctx.bezierCurveTo(1, 1, 2, 2, 3, 3)",
        "ctx.arc(1, 1, 1, 0, 1)",
        "ctx.ellipse(1, 1, 1, 1, 0, 0, 1)",
        "ctx.rect(1, 1, 1, 1)",
        "ctx.closePath()",
    ];
    std::thread::scope(|scope| {
        for call in calls {
            scope.spawn(move || {
                let html = format!(
                    r##"<head><title>T</title></head><body><canvas id="c" width="8" height="8"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  for (var i = 0; i < 60000; i++) {{ ctx.lineTo(i % 8, i % 5); }}
  while (true) {{ ctx.rotate(0.001); {call}; }}
</script>"##
                );
                let started = std::time::Instant::now();
                let result = HtmlEffect::from_source("t", &html, &Props::new());
                let elapsed = started.elapsed();
                assert!(matches!(result, Err(canvas_html::HtmlError::Timeout(_))), "{call}: not stopped by the clock");
                assert!(elapsed.as_millis() as u64 <= canvas_html::LOAD_BUDGET_MS + 3_000, "{call}: ran for {elapsed:?}");
            });
        }
    });
}

#[test]
fn a_state_property_whose_getter_draws_does_not_lock_the_host() {
    let script = "Object.defineProperty(ctx, 'globalAlpha', { get: function () { ctx.beginPath(); return 1; } }); \
         ctx.fillRect(0, 0, 1, 1); ctx.save(); ctx.restore(); ctx.stroke();";
    load_or_give_up("a getter that draws", script).expect("loads");
}

#[test]
fn a_throwing_timer_does_not_drop_the_timers_queued_behind_it() {
    let html = r##"<head><title>T</title></head>
<body><canvas id="c" width="4" height="4"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#ff0000";
  setTimeout(function () { throw new Error("first timer fails"); }, 0);
  setTimeout(function () { ctx.fillRect(0, 0, 4, 4); }, 0);
</script>"##;
    let mut effect = HtmlEffect::from_source("t", html, &Props::new()).expect("loads");
    let canvas = run(&mut effect, 4);
    assert_eq!(effect.errors().len(), 1, "{:?}", effect.errors());
    assert_eq!(pixels_near(&canvas, [255, 0, 0], 2), 320 * 200, "the second timer was dropped");
}

// ---------------------------------------------------------------- stock effects
//
// The effects that ship inside the daemon (`crates/canvas-daemon/stock-effects/`). Each one
// is a seamless loop: the picture a full period later is the same picture.

const INK_DROP: &str = include_str!("../../canvas-daemon/stock-effects/ink-drop.html");
const WET_SMEAR: &str = include_str!("../../canvas-daemon/stock-effects/wet-smear.html");
const PALETTE_KNIFE: &str = include_str!("../../canvas-daemon/stock-effects/palette-knife.html");

/// (id, source, period in seconds at the default Speed).
const STOCK: [(&str, &str, usize); 3] = [
    ("ink-drop", INK_DROP, 12),
    ("wet-smear", WET_SMEAR, 16),
    ("palette-knife", PALETTE_KNIFE, 24),
];

fn stock(id: &str, source: &str) -> HtmlEffect {
    let mut effect =
        HtmlEffect::from_source_seeded(id, source, &Props::new(), LUMEN_SEED).expect("loads");
    let defaults = effect.schema().defaults();
    effect.init(&defaults);
    effect
}

fn rgb8(canvas: &Canvas) -> Vec<u8> {
    canvas
        .pixels
        .iter()
        .flat_map(|p| p.iter().map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8))
        .collect()
}

fn mean_abs_diff(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).abs() as f64).sum::<f64>() / a.len() as f64
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the paint effects fit the 100 ms frame budget in release; CI runs these with --release")]
fn the_stock_effects_load_move_and_report_no_errors() {
    for (id, source, _) in STOCK {
        let mut effect = stock(id, source);
        let schema = effect.schema();
        assert!(!schema.name.is_empty(), "{id} has a name");
        assert!(!schema.description.is_empty(), "{id} has a description");
        assert!(schema.properties.iter().any(|p| p.key == "speed"), "{id} has a speed property");
        let mut canvas = Canvas::new(320, 200);
        let inputs = Inputs::default();
        let mut first = None;
        let mut moved = false;
        for frame in 0..120 {
            effect.update(DT, &mut canvas, &inputs);
            let now = rgb8(&canvas);
            if frame == 0 {
                first = Some(now);
            } else if first.as_ref() != Some(&now) {
                moved = true;
            }
        }
        assert!(effect.errors().is_empty(), "{id} reported errors: {:?}", effect.errors());
        assert!(moved, "{id} does not move");
        assert!(distinct_pixel_count(&canvas) > 16, "{id} is nearly flat");
    }
}

/// Runs `period` seconds of 60 Hz frames twice and compares the picture at the end of the
/// first period with the end of the second, and one mid-period pair.
///
/// The effect's frame budget is the product's 100 ms live deadline; a shared CI runner can make
/// one frame miss it and report a timeout, which says how busy the runner was and nothing about
/// whether the loop closes. These tests judge the picture, so they use the tile frame budget
/// (30 s): no frame is dropped for being slow, while the product's 100 ms budget is unchanged
/// (#519). All three paint-effect loop tests go through this one helper.
fn assert_loop_closes(id: &str, source: &str, period: usize) {
    let n = period * 60;
    let mut effect = stock(id, source).tile_mode();
    let mut canvas = Canvas::new(320, 200);
    let inputs = Inputs::default();
    let (mut at_half, mut at_t, mut at_t_half, mut at_2t) = (vec![], vec![], vec![], vec![]);
    for k in 1..=2 * n {
        effect.update(DT, &mut canvas, &inputs);
        if k == n / 2 {
            at_half = rgb8(&canvas);
        } else if k == n {
            at_t = rgb8(&canvas);
        } else if k == n + n / 2 {
            at_t_half = rgb8(&canvas);
        } else if k == 2 * n {
            at_2t = rgb8(&canvas);
        }
    }
    assert!(effect.errors().is_empty(), "{id} reported errors: {:?}", effect.errors());
    let closed = mean_abs_diff(&at_t, &at_2t);
    let closed_half = mean_abs_diff(&at_half, &at_t_half);
    let control = mean_abs_diff(&at_t, &at_t_half);
    assert!(closed < 0.05, "{id}: t=T and t=2T differ by {closed:.4} levels");
    assert!(closed_half < 0.05, "{id}: T/2 and 3T/2 differ by {closed_half:.4} levels");
    assert!(control > 5.0, "{id}: the control pair differs by only {control:.4} levels");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the paint effects fit the 100 ms frame budget in release; CI runs these with --release")]
fn ink_drop_loops_every_12_seconds() {
    assert_loop_closes("ink-drop", INK_DROP, 12);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the paint effects fit the 100 ms frame budget in release; CI runs these with --release")]
fn wet_smear_loops_every_16_seconds() {
    assert_loop_closes("wet-smear", WET_SMEAR, 16);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the paint effects fit the 100 ms frame budget in release; CI runs these with --release")]
fn palette_knife_loops_every_24_seconds() {
    assert_loop_closes("palette-knife", PALETTE_KNIFE, 24);
}


/// A small effect with a `<meta thumbnail ...>` tag. The script paints a colour, so a test
/// can tell a picture from a blank canvas.
fn with_recipe(tag: &str) -> String {
    format!(
        r##"<head><title>T</title>{tag}
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="30" />
  <meta property="tint" label="Tint" type="color" default="#ff0000" />
  <meta property="style" label="Style" type="combobox" values="a,b" default="a" />
  <meta property="glow" label="Glow" type="boolean" default="true" />
</head><body><canvas id="c" width="8" height="8"></canvas></body>
<script>var ctx = document.getElementById("c").getContext("2d");
function draw() {{ ctx.fillStyle = "#ff8800"; ctx.fillRect(0, 0, 8, 8); window.requestAnimationFrame(draw); }}
window.requestAnimationFrame(draw);</script>"##
    )
}

#[test]
fn a_thumbnail_meta_becomes_the_effects_recipe() {
    let html = with_recipe(
        r##"<meta thumbnail warm_up="3" loop="4.5" crossfade="6" props="speed=90; tint=#00ff80; style=b" dark_on_purpose="a spark on black" />"##,
    );
    let effect = HtmlEffect::from_source("html:t", &html, &Props::new()).expect("the file loads");
    assert!(effect.warnings().is_empty());
    let recipe = effect.schema().thumbnail.expect("a recipe");
    assert_eq!((recipe.warm_up_s, recipe.loop_s, recipe.crossfade_frames), (3.0, 4.5, 6));
    assert_eq!(recipe.dark_on_purpose.as_deref(), Some("a spark on black"));
    assert_eq!(recipe.props.get("speed"), Some(&PropValue::Number(90.0)));
    assert_eq!(recipe.props.get("style"), Some(&PropValue::Choice("b".into())));
    assert_eq!(
        recipe.props.get("tint"),
        Some(&PropValue::Color("#00ff80".parse().expect("a hex color")))
    );
}

#[test]
fn a_file_without_a_thumbnail_meta_has_no_recipe_and_a_bare_one_takes_the_defaults() {
    let none = HtmlEffect::from_source("html:t", &with_recipe(""), &Props::new()).expect("loads");
    assert!(none.schema().thumbnail.is_none());
    let bare = HtmlEffect::from_source("html:t", &with_recipe(r#"<meta thumbnail />"#), &Props::new()).expect("loads");
    assert_eq!(bare.schema().thumbnail, Some(canvas_proto::props::ThumbnailRecipe::default()));
}

#[test]
fn a_bad_thumbnail_meta_is_ignored_with_a_warning_and_the_effect_still_runs() {
    for (tag, wants) in [
        (r#"<meta thumbnail loop="4.5s" />"#, "loop"),
        (r#"<meta thumbnail props="nope=1" />"#, "no property"),
        (r#"<meta thumbnail props="speed=fast" />"#, "not a valid speed"),
        (r#"<meta thumbnail props="speed=inf" />"#, "not a valid speed"),
        (r#"<meta thumbnail props="speed=NaN" />"#, "not a valid speed"),
        (r#"<meta thumbnail props="speed" />"#, "key=value"),
        (r#"<meta thumbnail props="glow=yes" />"#, "not a valid glow"),
        (r#"<meta thumbnail props="style=z" />"#, "not a valid style"),
    ] {
        let mut effect = HtmlEffect::from_source("html:t", &with_recipe(tag), &Props::new())
            .unwrap_or_else(|e| panic!("{tag} must not stop the effect loading: {e}"));
        assert!(effect.schema().thumbnail.is_none(), "{tag}: no recipe");
        let warnings = effect.warnings().join(" ");
        assert!(warnings.contains(wants), "{tag}: {warnings}");
        // The effect runs, and it paints.
        let mut canvas = Canvas::new(8, 8);
        effect.init(&effect.schema().defaults());
        effect.update(DT, &mut canvas, &Inputs::default());
        assert!(effect.errors().is_empty(), "{tag}: {:?}", effect.errors());
        assert!(
            canvas.pixels.iter().any(|p| p.iter().any(|v| *v > 0.1)),
            "{tag}: the effect ran but painted nothing"
        );
    }
}

#[test]
fn a_bad_property_meta_is_ignored_with_a_warning_and_the_effect_still_runs() {
    // A property the file describes badly is one property the editor does not show: the
    // effect loads, runs and keeps every other property. A bad property never takes the
    // whole effect away (bug class `cause:bad-file-part`).
    for (tag, key, wants) in [
        (r#"<meta property="extra1" label="Extra 1" type="color" />"#, "extra1", "bad color default"),
        (
            r#"<meta property="extra2" label="Extra 2" type="color" default="not-a-colour" />"#,
            "extra2",
            "bad color default",
        ),
        (
            r#"<meta property="extra3" label="Extra 3" type="combobox" />"#,
            "extra3",
            "no values",
        ),
        // A range `f64::clamp` panics on: the minimum above the maximum, and a NaN or an
        // infinite bound or default.
        (
            r#"<meta property="extra4" label="Extra 4" type="number" min="10" max="2" default="5" />"#,
            "extra4",
            "is above the maximum",
        ),
        (
            r#"<meta property="extra5" label="Extra 5" type="number" min="NaN" max="10" default="5" />"#,
            "extra5",
            "must be finite",
        ),
        (
            r#"<meta property="extra6" label="Extra 6" type="number" min="0" max="inf" default="5" />"#,
            "extra6",
            "must be finite",
        ),
        (
            r#"<meta property="extra7" label="Extra 7" type="number" min="0" max="10" default="NaN" />"#,
            "extra7",
            "must be finite",
        ),
        // A hue's default and a number's step are numeric attributes too (#668); a non-finite
        // one drops the property. A step of zero or below is kept with the default step, in
        // `a_step_at_or_below_zero_keeps_the_property_with_the_default_step_and_a_warning`.
        (
            r#"<meta property="extra8" label="Extra 8" type="hue" default="NaN" />"#,
            "extra8",
            "must be finite",
        ),
        (
            r#"<meta property="extra9" label="Extra 9" type="number" min="0" max="10" step="inf" default="5" />"#,
            "extra9",
            "must be finite",
        ),
    ] {
        let effect = HtmlEffect::from_source("html:t", &with_recipe(tag), &Props::new())
            .unwrap_or_else(|e| panic!("{tag} must not stop the effect loading: {e}"));
        // The property is not in the schema.
        assert!(
            !effect.schema().properties.iter().any(|p| p.key == key),
            "{tag}: the property {key} is still in the schema"
        );
        // The other properties are still there.
        for keep in ["speed", "glow", "tint", "style"] {
            assert!(
                effect.schema().properties.iter().any(|p| p.key == keep),
                "{tag}: the property {keep} is gone"
            );
        }
        let warnings = effect.warnings().join(" ");
        assert!(warnings.contains(wants), "{tag}: {warnings}");
        assert!(warnings.contains(key), "{tag}: the warning does not name the property: {warnings}");
        // The effect runs.
        let mut effect = effect;
        let mut canvas = Canvas::new(8, 8);
        effect.init(&effect.schema().defaults());
        effect.update(DT, &mut canvas, &Inputs::default());
        assert!(effect.errors().is_empty(), "{tag}: {:?}", effect.errors());
        assert!(
            canvas.pixels.iter().any(|p| p.iter().any(|v| *v > 0.1)),
            "{tag}: the effect ran but painted nothing"
        );
    }
}

#[test]
fn a_step_at_or_below_zero_keeps_the_property_with_the_default_step_and_a_warning() {
    // The editor's slider divides by the step and multiplies by it: zero gives NaN and a
    // negative step moves the cap backwards. The property is kept with the same step a missing
    // attribute gets, so a third-party file that ships `step="0"` keeps its control (#668).
    for step in ["0", "-1"] {
        let tag = format!(
            r#"<meta property="n" label="N" type="number" min="2" max="9" step="{step}" default="4" />"#
        );
        let effect = HtmlEffect::from_source("html:t", &with_recipe(&tag), &Props::new())
            .unwrap_or_else(|e| panic!("step={step}: the effect must load: {e}"));
        let schema = effect.schema();
        let def = schema
            .properties
            .iter()
            .find(|property| property.key == "n")
            .unwrap_or_else(|| panic!("step={step}: the property was dropped"));
        match &def.kind {
            PropKind::Number { min, max, step: used, default } => {
                assert_eq!(
                    (*min, *max, *used, *default),
                    (2.0, 9.0, 1.0, 4.0),
                    "step={step}: the range, the fallback step or the default changed"
                );
            }
            other => panic!("step={step}: unexpected {other:?}"),
        }
        let warnings = effect.warnings();
        assert_eq!(warnings.len(), 1, "step={step}: {warnings:?}");
        let warning = &warnings[0];
        for wants in ["n", "step", "not above zero", "1 was used"] {
            assert!(
                warning.contains(wants),
                "step={step}: {wants:?} is not in {warning:?}"
            );
        }
    }
}

#[test]
fn a_boolean_in_a_recipe_takes_true_false_1_or_0_and_a_number_is_held_to_its_range() {
    let html = with_recipe(r#"<meta thumbnail props="glow=0;speed=500" loop_jump_on_purpose="a strobe" />"#);
    let effect = HtmlEffect::from_source("html:t", &html, &Props::new()).expect("loads");
    let recipe = effect.schema().thumbnail.expect("a recipe");
    assert_eq!(recipe.props.get("glow"), Some(&PropValue::Bool(false)));
    assert_eq!(recipe.props.get("speed"), Some(&PropValue::Number(100.0)));
    assert_eq!(recipe.loop_jump_on_purpose.as_deref(), Some("a strobe"));
}

#[test]
fn a_number_prop_that_is_not_finite_or_out_of_range_never_reaches_the_script() {
    let mut effect = HtmlEffect::from_source("html:t", &with_recipe(""), &Props::new()).expect("loads");
    let mut props = Props::new();
    props.insert("speed".into(), PropValue::Number(f64::NAN));
    effect.init(&props);
    assert_eq!(effect.values().get("speed"), Some(&PropValue::Number(30.0)));
    props.insert("speed".into(), PropValue::Number(1e9));
    effect.init(&props);
    assert_eq!(effect.values().get("speed"), Some(&PropValue::Number(100.0)));
}

/// An effect whose second frame takes longer than the live frame budget, and paints green when it
/// finishes. The first frame paints red.
const SLOW_SECOND_FRAME: &str = r##"<head><title>Slow</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>
var ctx = document.getElementById("c").getContext("2d");
var frames = 0;
function draw() {
  frames++;
  if (frames === 2) {
    // Date.now() is the effect's clock, not the wall clock, so the slow frame is a long
    // loop: far longer than the 100 ms live budget on any machine.
    var sum = 0;
    for (var i = 0; i < 20000000; i++) { sum += i % 7; }
  }
  ctx.fillStyle = frames >= 2 ? "#00ff00" : "#ff0000";
  ctx.fillRect(0, 0, 8, 8);
  window.requestAnimationFrame(draw);
}
window.requestAnimationFrame(draw);
</script>"##;

#[test]
fn a_tile_frame_is_never_dropped_for_being_slow_and_a_live_frame_is() {
    let run = |tile: bool| {
        let mut effect = HtmlEffect::from_source_seeded("html:slow", SLOW_SECOND_FRAME, &Props::new(), 1)
            .expect("loads");
        if tile {
            effect = effect.tile_mode();
        }
        let mut canvas = Canvas::new(8, 8);
        effect.update(DT, &mut canvas, &Inputs::default());
        effect.update(DT, &mut canvas, &Inputs::default());
        (canvas.get(0, 0), effect.errors().to_vec())
    };

    // On the lights the slow frame overruns its budget and is dropped: the red frame stays.
    let (live_pixel, live_errors) = run(false);
    assert_eq!(live_errors.len(), 1, "the live frame is reported as dropped: {live_errors:?}");
    assert!(live_pixel[0] > 0.9 && live_pixel[1] < 0.1, "the live frame stays red: {live_pixel:?}");

    // For a library tile the same frame runs to its end, however slow the machine is: green.
    let (tile_pixel, tile_errors) = run(true);
    assert!(tile_errors.is_empty(), "a slow tile frame is not an error: {tile_errors:?}");
    assert!(tile_pixel[1] > 0.9 && tile_pixel[0] < 0.1, "the slow tile frame completed: {tile_pixel:?}");
}

#[test]
fn wet_smear_keeps_its_properties_and_has_no_unused_noise_code() {
    for dead in ["seedNoise", "noise1", "noise2", "var NT", "var N1", "b.seed"] {
        assert!(
            !WET_SMEAR.contains(dead),
            "wet-smear.html still contains unused texture code: {dead}"
        );
    }
    let effect = stock("wet-smear", WET_SMEAR);
    let keys: Vec<String> = effect.schema().properties.into_iter().map(|p| p.key).collect();
    assert_eq!(keys, ["ground", "paint1", "paint2", "paint3", "speed", "smear", "seed"]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the paint effects run fast in release; CI runs these with --release")]
fn wet_smear_matches_pre_cleanup_frames_exactly() {
    let cases: [(f64, f64, f64, u64); 4] = [
        (7.0, 40.0, 45.0, 0x773f_c842_ab5b_def9),
        (0.0, 100.0, 0.0, 0xe65b_2ec0_3246_fe90),
        (42.0, 20.0, 100.0, 0xa7aa_3661_d89a_5805),
        (999.0, 80.0, 75.0, 0x1929_f081_3893_fda6),
    ];
    for (seed, speed, smear, expected) in cases {
        let mut effect = HtmlEffect::from_source_seeded("wet-smear", WET_SMEAR, &Props::new(), LUMEN_SEED)
            .expect("loads")
            .tile_mode();
        let mut props = effect.schema().defaults();
        props.insert("seed".into(), canvas_proto::PropValue::Number(seed));
        props.insert("speed".into(), canvas_proto::PropValue::Number(speed));
        props.insert("smear".into(), canvas_proto::PropValue::Number(smear));
        effect.init(&props);

        let mut canvas = Canvas::new(80, 50);
        let inputs = Inputs::default();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for _ in 0..300 {
            effect.update(DT, &mut canvas, &inputs);
            for px in &canvas.pixels {
                for ch in px {
                    for b in ch.to_bits().to_le_bytes() {
                        hash ^= u64::from(b);
                        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
                    }
                }
            }
        }
        assert!(effect.errors().is_empty(), "reported errors: {:?}", effect.errors());
        assert_eq!(
            hash, expected,
            "seed={seed} speed={speed} smear={smear}: got 0x{hash:016x}, expected 0x{expected:016x}"
        );
    }
}

// ---------------------------------------------------------------- #940 canvas state
//
// Each test runs one small script on a 100x100 canvas and compares pixels with the
// values headless Chromium reports for the same script (re-take them by running the script on a
// page through the Playwright in `tools/poison-compare/js`). The values are recorded in each test.

/// Runs `body` once, inside a requestAnimationFrame callback, on a 100x100 canvas.
fn run_body(body: &str) -> Canvas {
    let html = format!(
        r##"<head><title>T</title></head><body><canvas id="c" width="100" height="100"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {{ {body} }}
  window.requestAnimationFrame(draw);
</script>"##
    );
    let mut effect = HtmlEffect::from_source("t", &html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    effect.update(DT, &mut canvas, &Inputs::default());
    assert!(effect.errors().is_empty(), "the probe reported: {:?}", effect.errors());
    canvas
}

/// One pixel as 0..255 channels.
fn px8(canvas: &Canvas, x: u32, y: u32) -> [i32; 3] {
    canvas.get(x, y).map(|v| (v * 255.0).round() as i32)
}

#[test]
fn save_and_restore_restore_fill_style() {
    // A-014 / #940: Chromium paints the rect after restore() red again ([255, 0, 0]
    // at 75,25), the rect inside save/restore green.
    let canvas = run_body(
        "ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 50, 50); \
         ctx.save(); ctx.fillStyle = '#00ff00'; ctx.fillRect(0, 50, 50, 50); \
         ctx.restore(); ctx.fillRect(50, 0, 50, 50);",
    );
    assert_eq!(px8(&canvas, 75, 25), [255, 0, 0], "second rect is not red again");
    assert_eq!(px8(&canvas, 25, 75), [0, 255, 0], "the saved rect is not green");
    assert_eq!(px8(&canvas, 25, 25), [255, 0, 0], "the first rect is not red");
}

#[test]
fn save_and_restore_restore_the_js_visible_state() {
    // A-014 / #940: Chromium reads globalAlpha 0.25 after restore(), and 0.5 after a
    // restore() on an empty stack. Each read picks the paint colour, so the pixels
    // carry the values the script saw.
    let canvas = run_body(
        "ctx.globalAlpha = 0.25; ctx.save(); ctx.globalAlpha = 1.0; ctx.restore(); \
         var a_ok = ctx.globalAlpha === 0.25; \
         ctx.globalAlpha = 1.0; \
         ctx.fillStyle = a_ok ? '#ff0000' : '#0000ff'; ctx.fillRect(0, 0, 50, 100); \
         ctx.globalAlpha = 0.5; ctx.restore(); \
         var b_ok = ctx.globalAlpha === 0.5; \
         ctx.fillStyle = b_ok ? '#ff0000' : '#0000ff'; ctx.globalAlpha = 1.0; ctx.fillRect(50, 0, 50, 100);",
    );
    assert_eq!(px8(&canvas, 25, 50), [255, 0, 0], "save/restore did not restore the JS-visible state");
    assert_eq!(px8(&canvas, 75, 50), [255, 0, 0], "an empty restore changed the JS-visible state");
}

#[test]
fn transparent_fill_paints_nothing() {
    // A-101 / #940: Chromium leaves the red under a `transparent` fill untouched
    // ([255, 0, 0, 255] at 25,50), and a gradient fading to transparent ends at red
    // (x=99 reads about [254, 0, 0]).
    let canvas = run_body(
        "ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 100, 100); \
         ctx.fillStyle = 'transparent'; ctx.fillRect(0, 0, 50, 100); \
         var g = ctx.createLinearGradient(50, 0, 100, 0); \
         g.addColorStop(0, '#0000ff'); g.addColorStop(1, 'transparent'); \
         ctx.fillStyle = g; ctx.fillRect(50, 0, 50, 100);",
    );
    assert_eq!(px8(&canvas, 25, 50), [255, 0, 0], "transparent drew over the red");
    let end = px8(&canvas, 99, 50);
    assert!(end[0] >= 240 && end[1] <= 15 && end[2] <= 15, "the gradient to transparent ends at {end:?}, not red");
}

#[test]
fn a_colour_with_a_non_finite_number_keeps_the_previous_colour() {
    // A-274 / #940: Chromium ignores each of these assignments and keeps the red
    // ([255, 0, 0] at the center of every strip).
    let canvas = run_body(
        "ctx.fillStyle = '#ff0000'; \
         ctx.fillStyle = 'rgb(NaN, 0, 0)'; ctx.fillRect(0, 0, 25, 100); \
         ctx.fillStyle = '#ff0000'; ctx.fillStyle = 'rgba(0, 255, 0, NaN)'; ctx.fillRect(25, 0, 25, 100); \
         ctx.fillStyle = '#ff0000'; ctx.fillStyle = 'hsl(NaN, 50%, 50%)'; ctx.fillRect(50, 0, 25, 100); \
         ctx.fillStyle = '#ff0000'; ctx.fillStyle = 'hsl(inf, 50%, 50%)'; ctx.fillRect(75, 0, 25, 100);",
    );
    for x in [12, 37, 62, 87] {
        assert_eq!(px8(&canvas, x, 50), [255, 0, 0], "an invalid colour replaced the previous one at x={x}");
    }
}

#[test]
fn an_invalid_global_alpha_keeps_the_previous_alpha() {
    // A-275 / #940: Chromium keeps alpha 0.5 through NaN, 1.5 and -1 assignments.
    // Over black that is about [128, 0, 0] in every strip.
    let canvas = run_body(
        "ctx.fillStyle = '#000000'; ctx.fillRect(0, 0, 100, 100); \
         ctx.fillStyle = '#ff0000'; ctx.globalAlpha = 0.5; \
         ctx.fillRect(0, 0, 25, 100); \
         ctx.globalAlpha = NaN; ctx.fillRect(25, 0, 25, 100); \
         ctx.globalAlpha = 1.5; ctx.fillRect(50, 0, 25, 100); \
         ctx.globalAlpha = -1; ctx.fillRect(75, 0, 25, 100);",
    );
    for x in [12, 37, 62, 87] {
        let p = px8(&canvas, x, 50);
        assert!(
            (p[0] - 128).abs() <= 3 && p[1] <= 3 && p[2] <= 3,
            "an invalid alpha replaced the previous one at x={x}: {p:?}"
        );
    }
}

#[test]
fn gradient_stops_listed_out_of_order_are_sorted_by_offset() {
    // A-099 / #940: Chromium sorts the stops, so the midpoint is mid-grey
    // ([128, 128, 128] at 50,50) and both ends are present.
    let canvas = run_body(
        "var g = ctx.createLinearGradient(0, 0, 100, 0); \
         g.addColorStop(1, '#ffffff'); g.addColorStop(0, '#000000'); \
         ctx.fillStyle = g; ctx.fillRect(0, 0, 100, 100);",
    );
    let near_black = pixels_near(&canvas, [0, 0, 0], 12);
    let mid = px8(&canvas, 50, 50);
    assert!(near_black >= 400, "the black end of the gradient is missing ({near_black} pixels)");
    assert!(
        (mid[0] - 128).abs() <= 6 && (mid[1] - 128).abs() <= 6 && (mid[2] - 128).abs() <= 6,
        "the midpoint is not mid-grey: {mid:?}"
    );
}

#[test]
fn a_radial_gradient_keeps_its_solid_inner_disc() {
    // A-098 / #940: with r0=30, Chromium keeps the first stop solid inside r0
    // ([255, 0, 0] at the centre and at 65,50) and blends past it
    // (95,50 reads about [124, 0, 132]).
    let canvas = run_body(
        "var g = ctx.createRadialGradient(50, 50, 30, 50, 50, 60); \
         g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); \
         ctx.fillStyle = g; ctx.fillRect(0, 0, 100, 100);",
    );
    assert_eq!(px8(&canvas, 50, 50), [255, 0, 0], "inside r0 at (50,50): {:?}", canvas.get(50, 50));
    assert_eq!(px8(&canvas, 65, 50), [255, 0, 0], "inside r0 at (65,50): {:?}", canvas.get(65, 50));
    let outer = px8(&canvas, 95, 50);
    assert!(
        (95..=155).contains(&outer[0]) && outer[1] <= 20 && (105..=160).contains(&outer[2]),
        "past r0 at (95,50) is not a red-blue blend: {outer:?}"
    );
}

/// Two equal circles paint nothing, in Chromium too: the red below stays.
#[test]
fn a_radial_gradient_between_equal_circles_paints_nothing() {
    let canvas = run_body(
        "ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 100, 100); \
         var g = ctx.createRadialGradient(50, 50, 30, 50, 50, 30); \
         g.addColorStop(0, '#00ff00'); g.addColorStop(1, '#0000ff'); \
         ctx.fillStyle = g; ctx.fillRect(0, 0, 100, 100);",
    );
    for (x, y) in [(50, 50), (5, 5)] {
        let pixel = canvas.get(x, y);
        assert!(pixel[0] > 0.99 && pixel[1] < 0.01 && pixel[2] < 0.01, "({x}, {y}) is {pixel:?}");
    }
}

// ---------------------------------------------------------------- #940 paths, RAF, parse
//
// Same rule as the state tests above: the values come from headless Chromium.

#[test]
fn an_ellipse_added_to_a_path_joins_the_previous_point_with_a_straight_line() {
    // A-276 / #940: Chromium strokes the straight segment from (0, 0) to the arc
    // start (70, 50), through (35, 25).
    let canvas = run_body(
        "ctx.strokeStyle = '#ff0000'; ctx.lineWidth = 1; ctx.beginPath(); \
         ctx.moveTo(0, 0); ctx.ellipse(50, 50, 20, 10, 0, 0, Math.PI, false); ctx.stroke();",
    );
    assert_eq!(px8(&canvas, 35, 25), [255, 0, 0], "the straight join from (0,0) to the arc start is missing");
}

#[test]
fn a_full_ellipse_sweep_paints_the_whole_ellipse() {
    // A-276 / #940: a sweep of 8*PI is clamped to one full turn, as in Chromium,
    // whose center (50, 50) is inside the filled ellipse.
    let canvas = run_body(
        "ctx.fillStyle = '#ff0000'; ctx.beginPath(); \
         ctx.ellipse(50, 50, 20, 10, 0, 0, Math.PI * 8, false); ctx.fill();",
    );
    assert_eq!(px8(&canvas, 50, 50), [255, 0, 0], "the center of a full-turn ellipse is not filled");
    assert_eq!(px8(&canvas, 65, 50), [255, 0, 0], "a point inside a full-turn ellipse is not filled");
}

#[test]
fn two_rectangles_in_one_path_have_no_line_between_them() {
    // A-323 / #940: Chromium starts the second rectangle fresh; the diagonal
    // points (40,40), (45,45) and (55,55) stay unpainted.
    let canvas = run_body(
        "ctx.strokeStyle = '#ff0000'; ctx.lineWidth = 1; ctx.beginPath(); \
         ctx.rect(10, 10, 20, 20); ctx.rect(60, 60, 20, 20); ctx.stroke();",
    );
    for (x, y) in [(40, 40), (45, 45), (55, 55)] {
        assert_eq!(px8(&canvas, x, y), [0, 0, 0], "a stray diagonal joins the rectangles at ({x},{y})");
    }
    assert_eq!(px8(&canvas, 10, 20), [255, 0, 0], "the first rectangle's edge is not stroked");
    assert_eq!(px8(&canvas, 60, 70), [255, 0, 0], "the second rectangle's edge is not stroked");
}

#[test]
fn two_animation_callbacks_registered_in_one_frame_both_run() {
    // A-277 / #940: Chromium runs both callbacks, in registration order.
    let html = r##"<head><title>T</title></head><body><canvas id="c" width="100" height="100"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  requestAnimationFrame(function () { ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 50, 100); });
  requestAnimationFrame(function () { ctx.fillStyle = '#00ff00'; ctx.fillRect(50, 0, 50, 100); });
</script>"##;
    let mut effect = HtmlEffect::from_source("t", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    effect.update(DT, &mut canvas, &Inputs::default());
    assert!(effect.errors().is_empty(), "reported: {:?}", effect.errors());
    assert_eq!(px8(&canvas, 25, 50), [255, 0, 0], "the first animation callback never ran");
    assert_eq!(px8(&canvas, 75, 50), [0, 255, 0], "the second animation callback never ran");
}

#[test]
fn canceling_one_animation_callback_keeps_the_other() {
    // A-277 / #940: cancelAnimationFrame removes only the callback it names,
    // as in Chromium.
    let html = r##"<head><title>T</title></head><body><canvas id="c" width="100" height="100"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var first = requestAnimationFrame(function () { ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 50, 100); });
  requestAnimationFrame(function () { ctx.fillStyle = '#00ff00'; ctx.fillRect(50, 0, 50, 100); });
  cancelAnimationFrame(first);
</script>"##;
    let mut effect = HtmlEffect::from_source("t", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    effect.update(DT, &mut canvas, &Inputs::default());
    assert!(effect.errors().is_empty(), "reported: {:?}", effect.errors());
    assert_eq!(px8(&canvas, 25, 50), [0, 0, 0], "the canceled callback ran");
    assert_eq!(px8(&canvas, 75, 50), [0, 255, 0], "canceling one callback dropped the other");
}

/// Runs `script` against a 100x100 canvas for `frames` frames; returns the canvas and the errors.
fn run_frames(script: &str, frames: u32) -> (Canvas, Vec<String>) {
    let html = format!(
        "<head><title>T</title></head><body><canvas id=\"c\" width=\"100\" height=\"100\"></canvas></body>\
         <script>var ctx = document.getElementById('c').getContext('2d'); {script}</script>"
    );
    let mut effect = HtmlEffect::from_source("t", &html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    for _ in 0..frames {
        effect.update(DT, &mut canvas, &Inputs::default());
    }
    (canvas, effect.errors().to_vec())
}

#[test]
fn a_callback_canceled_earlier_in_the_same_frame_does_not_run() {
    // Chromium: left red, right black.
    let (canvas, errors) = run_frames(
        "var second; \
         requestAnimationFrame(function () { ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 50, 100); \
           cancelAnimationFrame(second); }); \
         second = requestAnimationFrame(function () { ctx.fillStyle = '#00ff00'; ctx.fillRect(50, 0, 50, 100); });",
        1,
    );
    assert!(errors.is_empty(), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 25, 50), [255, 0, 0]);
    assert_eq!(px8(&canvas, 75, 50), [0, 0, 0], "the canceled callback ran");
}

#[test]
fn canceling_nothing_leaves_the_queue_alone() {
    // Chromium: `cancelAnimationFrame()` with an id that names nothing does nothing, and the
    // first id is above zero, so `if (id)` works.
    let (canvas, errors) = run_frames(
        "var id = requestAnimationFrame(function () { ctx.fillStyle = id ? '#00ff00' : '#ff0000'; \
           ctx.fillRect(0, 0, 100, 100); }); \
         cancelAnimationFrame(undefined); cancelAnimationFrame(0); cancelAnimationFrame(null);",
        1,
    );
    assert!(errors.is_empty(), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [0, 255, 0]);
}

#[test]
fn a_failing_callback_does_not_stop_the_others() {
    // Chromium reports the error and still runs the second callback and the timer.
    let (canvas, errors) = run_frames(
        "requestAnimationFrame(function () { throw new Error('first broke'); }); \
         requestAnimationFrame(function () { ctx.fillStyle = '#00ff00'; ctx.fillRect(0, 0, 50, 100); }); \
         setTimeout(function () { ctx.fillStyle = '#0000ff'; ctx.fillRect(50, 0, 50, 100); }, 0);",
        1,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert!(errors[0].contains("first broke"), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 25, 50), [0, 255, 0], "the second callback was dropped");
    assert_eq!(px8(&canvas, 75, 50), [0, 0, 255], "the timer was dropped");
}

#[test]
fn callbacks_behind_one_that_runs_too_long_run_in_the_next_frame() {
    let (canvas, errors) = run_frames(
        "requestAnimationFrame(function () { while (true) {} }); \
         requestAnimationFrame(function () { ctx.fillStyle = '#00ff00'; ctx.fillRect(0, 0, 100, 100); });",
        2,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert!(errors[0].contains("ran longer than"), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [0, 255, 0], "the waiting callback was dropped");
}

#[test]
fn an_error_whose_message_never_returns_is_stopped_like_any_other_script() {
    // `at` throws in an animation callback, in a timer and while the file loads.
    let endless = "function fail() { var e = new Error('x'); \
        Object.defineProperty(e, 'message', { get: function () { while (true) {} } }); throw e; }";
    for at in ["requestAnimationFrame(fail);", "setTimeout(fail, 0);"] {
        let (_, errors) = run_frames(&format!("{endless} {at}"), 1);
        assert_eq!(errors.len(), 1, "{at} reported: {errors:?}");
        assert!(errors[0].contains("ran longer than"), "{at} reported: {errors:?}");
    }
    let html = format!("<canvas id=\"c\" width=\"8\" height=\"8\"></canvas><script>{endless} fail();</script>");
    let loaded = HtmlEffect::from_source("t", &html, &Props::new());
    assert!(matches!(loaded, Err(HtmlError::Timeout(_))), "a load that never ends must be a timeout");
}

#[test]
fn callbacks_kept_after_a_timeout_stay_within_the_queue_limit() {
    // 63 wait behind the endless one, and it queues 64 more: 64 run in the next frame.
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function queue() { requestAnimationFrame(function () { calls++; ctx.fillStyle = 'rgb(' + calls + ',0,0)'; \
           ctx.fillRect(0, 0, 100, 100); }); } \
         requestAnimationFrame(function () { for (var i = 0; i < 64; i++) { queue(); } while (true) {} }); \
         for (var i = 0; i < 63; i++) { queue(); }",
        3,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [64, 0, 0]);
}

#[test]
fn a_thrown_string_is_reported_and_a_failing_timer_does_not_hide_it() {
    let (_, errors) = run_frames(
        "requestAnimationFrame(function () { throw 'no canvas'; }); \
         setTimeout(function () { throw new Error('timer'); }, 0);",
        1,
    );
    assert_eq!(errors.len(), 1, "reported: {errors:?}");
    assert!(errors[0].contains("no canvas"), "reported: {errors:?}");
}

#[test]
fn asking_twice_for_the_next_frame_does_not_double_the_work() {
    // The one deliberate difference from a browser: after 12 frames a browser has called this
    // draw function 4095 times. Red counts the calls.
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function draw() { calls++; ctx.fillStyle = 'rgb(' + calls + ',0,0)'; ctx.fillRect(0, 0, 100, 100); \
           requestAnimationFrame(draw); requestAnimationFrame(draw); } \
         requestAnimationFrame(draw);",
        12,
    );
    assert!(errors.is_empty(), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [12, 0, 0]);

    // New functions each time cannot be told apart, so the queue has a limit.
    let (canvas, errors) = run_frames(
        "var calls = 0; \
         function draw() { calls++; ctx.fillStyle = 'rgb(' + calls + ',0,0)'; ctx.fillRect(0, 0, 100, 100); } \
         for (var i = 0; i < 200; i++) { requestAnimationFrame(function () { draw(); }); }",
        2,
    );
    assert!(errors.is_empty(), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [64, 0, 0]);
}

#[test]
fn a_full_circle_that_continues_a_path_has_no_line_back_to_the_start() {
    // Chromium: the path goes (10,10) -> (90,10) -> the circle's start (70,50); nothing joins
    // the circle back to (10,10). (30,23) is on that line, outside the circle.
    for shape in ["ctx.arc(50, 50, 20, 0, Math.PI * 2);", "ctx.ellipse(50, 50, 20, 20, 0, 0, Math.PI * 2);"] {
        let canvas = run_body(&format!(
            "ctx.strokeStyle = '#ff0000'; ctx.lineWidth = 3; ctx.beginPath(); \
             ctx.moveTo(10, 10); ctx.lineTo(90, 10); {shape} ctx.stroke();"
        ));
        assert_eq!(px8(&canvas, 30, 23), [0, 0, 0], "{shape} drew a line back to the path's start");
        assert_eq!(px8(&canvas, 80, 30), [255, 0, 0], "{shape} lost the line that joins it");
        assert_eq!(px8(&canvas, 30, 50), [255, 0, 0], "{shape} lost its outline");
    }
}

#[test]
fn a_stray_closing_tag_does_not_swallow_the_next_tag() {
    // A-100 / #940: a closing tag is not an opening tag. Chromium (and an HTML
    // parser) reads the title as "Real", the canvas as 80x50, and runs the
    // script after the stray </script>.
    let titled = HtmlEffect::from_source(
        "t",
        "</title><title>Real</title><script>var x = 1;</script>",
        &Props::new(),
    )
    .expect("loads");
    assert_eq!(titled.schema().name, "Real", "a stray </title> swallowed the real title");

    let sized = HtmlEffect::from_source(
        "t",
        "</canvas><canvas id=\"stage\" width=\"80\" height=\"50\"></canvas><script>var x = 1;</script>",
        &Props::new(),
    )
    .expect("loads");
    assert_eq!(sized.size(), (80, 50), "a stray </canvas> locked in an empty canvas");

    let html = "</script><script>\
        var ctx = document.getElementById(\"c\").getContext(\"2d\"); \
        function draw() { ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 100, 100); } \
        requestAnimationFrame(draw);</script>";
    let html = format!(
        "<head><title>T</title></head><body><canvas id=\"c\" width=\"100\" height=\"100\"></canvas></body>{html}"
    );
    let mut effect = HtmlEffect::from_source("t", &html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    effect.update(DT, &mut canvas, &Inputs::default());
    assert!(effect.errors().is_empty(), "reported: {:?}", effect.errors());
    assert_eq!(px8(&canvas, 50, 50), [255, 0, 0], "a stray </script> swallowed the real script");
}

#[test]
fn an_error_hook_that_never_returns_does_not_hold_the_effect() {
    let html = "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas><script>Error.prepareStackTrace = function () { for (;;) {} }; \
        for (;;) { try { null.x } catch (e) {} }</script>";
    assert!(matches!(HtmlEffect::from_source("t", html, &Props::new()), Err(HtmlError::Timeout(_))));
    let html = "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas><script>\
        Error.stackTraceLimit = { valueOf: function () { for (;;) {} } }; Error.stackTraceLimit = {}; \
        for (;;) { try { null.x } catch (e) {} }</script>";
    assert!(matches!(HtmlEffect::from_source("t", html, &Props::new()), Err(HtmlError::Timeout(_))));
    // Setting it is no error, as in a browser that has no such hook.
    let (_, errors) = run_frames(
        "'use strict'; Error.prepareStackTrace = function () { return 'mine'; }; \
         requestAnimationFrame(function () { throw new Error('plain'); });",
        1,
    );
    assert!(errors.len() == 1 && errors[0].contains("plain"), "reported: {errors:?}");
}

#[test]
fn an_effect_that_used_all_its_memory_is_still_stopped() {
    let html = "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas><script>var keep = null; \
        try { for (;;) { keep = { n: keep }; } } catch (e) {} \
        for (;;) { try { for (;;) {} } catch (e) {} }</script>";
    assert!(matches!(HtmlEffect::from_source("t", html, &Props::new()), Err(HtmlError::Timeout(_))));
}

#[test]
fn an_effect_that_fills_its_memory_again_after_a_stop_is_still_stopped() {
    // The promise swallows the first stop; the memory given for it is used up before the next.
    let html = "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas><script>var keep = null; \
        try { for (;;) { keep = { n: keep, a: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], b: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], c: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], d: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }; } } catch (e) {} \
        try { for (;;) { keep = { n: keep }; } } catch (e) {} \
        for (var i = 0; i < 100; i++) { keep = keep.n; } \
        new Promise(function () { for (;;) {} }); \
        try { for (;;) { keep = { n: keep, a: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], b: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], c: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], d: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }; } } catch (e) {} \
        try { for (;;) { keep = { n: keep }; } } catch (e) {} \
        for (;;) { try { for (;;) {} } catch (e) {} }</script>";
    let loaded = HtmlEffect::from_source("t", html, &Props::new()).map(|_| ());
    assert!(matches!(loaded, Err(HtmlError::Timeout(_))), "{loaded:?}");
}

#[test]
fn a_long_message_from_a_script_is_cut() {
    let (_, errors) = run_frames(
        "var s = 'x'.repeat(1 << 20); console.log.apply(null, Array(200).fill(s)); \
         requestAnimationFrame(function () { throw s; }); \
         setTimeout(function () { throw new Error(s); }, 0);",
        1,
    );
    assert_eq!(errors.len(), 1, "reported: {} errors", errors.len());
    assert!(errors[0].len() < 5000 && errors[0].contains("xxxx"), "kept {} bytes", errors[0].len());
}

#[test]
fn a_shape_with_too_many_edges_on_the_same_rows_is_left_out() {
    // The green square is drawn after it, so the frame went on.
    let (canvas, errors) = run_frames(
        "ctx.beginPath(); for (var i = 0; i < 40000; i++) { ctx.moveTo((i * 7919) % 100, 0); \
           ctx.lineTo((i * 104729) % 100, 100); ctx.lineTo((i * 1299709) % 100, 0); } \
         ctx.fillStyle = '#ff0000'; requestAnimationFrame(function () { ctx.fill(); ctx.fillStyle = '#00ff00'; \
           ctx.fillRect(0, 0, 50, 100); });",
        1,
    );
    assert!(errors.is_empty(), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 25, 50), [0, 255, 0]);
    assert_eq!(px8(&canvas, 75, 50), [0, 0, 0], "the shape was drawn");
    // Curves that turn twice are three edges each, and a contour left open is closed.
    let (canvas, errors) = run_frames(
        "ctx.beginPath(); for (var i = 0; i < 20000; i++) { ctx.moveTo((i * 7919) % 100, 0); \
           ctx.bezierCurveTo((i * 104729) % 100, 200, (i * 1299709) % 100, -100, (i * 15485863) % 100, 100); } \
         ctx.fillStyle = '#ff0000'; ctx.fill();",
        1,
    );
    assert!(errors.is_empty(), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [0, 0, 0], "the curves were drawn");
    // One that a PC draws in time still is.
    let (canvas, errors) = run_frames(
        "ctx.beginPath(); for (var i = 0; i < 2000; i++) { ctx.moveTo((i * 7919) % 100, 0); \
           ctx.lineTo((i * 104729) % 100, 100); ctx.lineTo((i * 1299709) % 100, 0); } \
         ctx.fillStyle = '#ff0000'; ctx.fill();",
        1,
    );
    assert!(errors.is_empty(), "reported: {errors:?}");
    assert_eq!(px8(&canvas, 50, 20), [255, 0, 0]);
}

#[test]
fn a_single_failed_frame_is_not_a_failure_and_a_good_frame_clears_the_report() {
    let html = r##"<head><title>T</title></head><body><canvas id="c" width="100" height="100"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  function draw() {
    window.requestAnimationFrame(draw);
    n++;
    ctx.fillStyle = "#00ff00";
    ctx.fillRect(0, 0, 100, 100);
    if (n === 1) { throw new Error("one bad frame"); }
  }
  window.requestAnimationFrame(draw);
</script>"##;
    let mut effect = HtmlEffect::from_source("one-bad", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    let inputs = Inputs::default();

    effect.update(DT, &mut canvas, &inputs);
    assert_eq!(effect.errors().len(), 1, "the bad frame is still logged: {:?}", effect.errors());
    assert_eq!(effect.failure(), None, "one failed frame is not a failed effect");

    effect.update(DT, &mut canvas, &inputs);
    assert_eq!(effect.failure(), None, "the next good frame leaves it running");
    assert_eq!(px8(&canvas, 50, 50), [0, 255, 0], "the good frame painted");
}

#[test]
fn an_effect_that_fails_every_frame_reports_it_and_recovers_after_a_good_frame() {
    let html = r##"<head><title>T</title></head><body><canvas id="c" width="100" height="100"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  function draw() {
    window.requestAnimationFrame(draw);
    n++;
    if (n <= 90) { throw new Error("oops is not defined"); }
    ctx.fillStyle = "#00ff00";
    ctx.fillRect(0, 0, 100, 100);
  }
  window.requestAnimationFrame(draw);
</script>"##;
    let mut effect = HtmlEffect::from_source("keeps-failing", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    let inputs = Inputs::default();

    // A short burst is a hiccup, not a failed effect.
    for _ in 0..10 {
        effect.update(DT, &mut canvas, &inputs);
    }
    assert_eq!(effect.failure(), None, "a hiccup of ten frames is not a failed effect");

    // About a second of failed frames in a row reports the script error.
    let mut updates = 10;
    while effect.failure().is_none() {
        effect.update(DT, &mut canvas, &inputs);
        updates += 1;
        assert!(updates < 120, "about a second of failed frames never reported the effect failed");
    }
    assert!(updates >= 30, "reported after only {updates} updates, before about a second at 60 Hz");
    let why = effect.failure().expect("frames keep failing");
    assert!(why.contains("oops is not defined"), "the reason is the script error: {why}");

    // It stops throwing: a good frame clears the report and paints again.
    while updates < 100 {
        effect.update(DT, &mut canvas, &inputs);
        updates += 1;
    }
    assert_eq!(effect.failure(), None, "a good frame means the effect is running again");
    assert_eq!(px8(&canvas, 50, 50), [0, 255, 0], "the recovered frame painted");
}

#[test]
fn a_frame_dropped_for_running_slow_is_not_a_failure() {
    let html = r##"<head><title>T</title></head><body><canvas id="c" width="100" height="100"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  function draw() {
    window.requestAnimationFrame(draw);
    n++;
    if (n === 1) { while (true) {} }
    ctx.fillStyle = "#00ff00";
    ctx.fillRect(0, 0, 100, 100);
  }
  window.requestAnimationFrame(draw);
</script>"##;
    let mut effect = HtmlEffect::from_source("slow-frame", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(100, 100);
    let inputs = Inputs::default();

    effect.update(DT, &mut canvas, &inputs);
    assert!(effect.errors().iter().any(|e| e.contains("ran longer than")), "the slow frame is logged: {:?}", effect.errors());
    assert_eq!(effect.failure(), None, "a dropped slow frame is not a failed effect");
    effect.update(DT, &mut canvas, &inputs);
    assert_eq!(effect.failure(), None, "the next frame finishes and it keeps running");
    assert_eq!(px8(&canvas, 50, 50), [0, 255, 0], "the next frame painted");
}

#[test]
fn a_script_that_an_error_ended_for_good_is_reported_failed() {
    // Each asks for its next frame only after the line that fails, so nothing runs again.
    for draw in [
        "oops.nothing(); requestAnimationFrame(draw);",
        "while (true) {} requestAnimationFrame(draw);",
    ] {
        let html = format!(
            "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas>\
             <script>function draw() {{ {draw} }} requestAnimationFrame(draw);</script>"
        );
        let mut effect = HtmlEffect::from_source("ended", &html, &Props::new()).expect("loads");
        let mut canvas = Canvas::new(8, 8);
        let mut updates = 0;
        while effect.failure().is_none() {
            effect.update(DT, &mut canvas, &Inputs::default());
            updates += 1;
            assert!(updates < 240, "{draw}: never reported failed");
        }
        assert!(updates >= 30, "{draw}: reported after only {updates} updates");
    }
    // One that finished its only frame is well.
    let html = "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas><script>requestAnimationFrame(function () {});</script>";
    let mut effect = HtmlEffect::from_source("once", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(8, 8);
    for _ in 0..120 {
        effect.update(DT, &mut canvas, &Inputs::default());
    }
    assert_eq!(effect.failure(), None);
}

/// #1150: a callback that never finishes, and queues itself first, is over its time every frame:
/// the effect is stopped and reported failed with a plain reason.
#[test]
fn an_effect_over_its_time_every_frame_is_stopped() {
    let html = "<canvas id=\"c\" width=\"8\" height=\"8\"></canvas>\
        <script>function draw() { requestAnimationFrame(draw); while (true) {} } requestAnimationFrame(draw);</script>";
    let mut effect = HtmlEffect::from_source("always-slow", html, &Props::new()).expect("loads");
    let mut canvas = Canvas::new(8, 8);
    // Six seconds of processor time: some sixty frames, and more on a PC that gives them less.
    for _ in 0..3000 {
        if effect.failure().is_some_and(|why| why.contains("too slow")) {
            return;
        }
        effect.update(DT, &mut canvas, &Inputs::default());
    }
    panic!("not stopped: {:?}", effect.failure());
}

// ---- #1137: what one effect file can ask for ----------------------------------------------------

#[test]
fn an_image_larger_than_the_largest_canvas_is_refused() {
    let (_canvas, errors) = run_frames(
        "ctx.createImageData(4096, 4096); requestAnimationFrame(function () { ctx.createImageData(4096, 4097); });",
        1,
    );
    assert!(errors.iter().any(|e| e.contains("is too large")), "{errors:?}");
}

#[test]
fn gradient_stops_past_the_total_are_left_out() {
    // Seven gradients hold 112,000 stops between them; the next one gets none and paints nothing.
    let (canvas, errors) = run_frames(
        "var held = []; for (var g = 0; g < 7; g++) { var h = ctx.createLinearGradient(0, 0, 100, 0); \
           for (var i = 0; i < 16000; i++) h.addColorStop(0, '#000'); held.push(h); } \
         var last = ctx.createLinearGradient(0, 0, 100, 0); last.addColorStop(0, '#0000ff'); \
         requestAnimationFrame(function () { ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 100, 100); \
           ctx.fillStyle = last; ctx.fillRect(0, 0, 100, 100); });",
        1,
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(px8(&canvas, 50, 50), [255, 0, 0]);
}

#[test]
fn a_path_past_two_hundred_thousand_segments_takes_no_more() {
    let (canvas, errors) = run_frames(
        "ctx.beginPath(); ctx.moveTo(0, 0); for (var i = 0; i < 200000; i++) ctx.lineTo(0, 0); \
         ctx.rect(10, 10, 50, 50); \
         requestAnimationFrame(function () { ctx.fillStyle = '#ff0000'; ctx.fill(); });",
        1,
    );
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(px8(&canvas, 30, 30), [0, 0, 0]);
}
