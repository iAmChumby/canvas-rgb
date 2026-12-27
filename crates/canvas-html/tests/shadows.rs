//! Integration tests for #1151: Canvas 2D shadows and `setInterval` / `clearInterval` / `clearTimeout`.

use canvas_html::HtmlEffect;
use canvas_proto::{Canvas, Effect, Inputs, Props};

const DT: f32 = 1.0 / 60.0;

fn run_effect(html: &str, w: u32, h: u32, frames: usize) -> (HtmlEffect, Canvas) {
    let mut effect = HtmlEffect::from_source_seeded("test", html, &Props::new(), 42)
        .unwrap_or_else(|e| panic!("effect should load, got: {e}"));
    let mut canvas = Canvas::new(w, h);
    let inputs = Inputs::default();
    for _ in 0..frames {
        effect.update(DT, &mut canvas, &inputs);
    }
    (effect, canvas)
}

fn px(canvas: &Canvas, x: u32, y: u32) -> [u8; 3] {
    let p = canvas.pixels[(y * canvas.width + x) as usize];
    [
        (p[0] * 255.0).round() as u8,
        (p[1] * 255.0).round() as u8,
        (p[2] * 255.0).round() as u8,
    ]
}

fn assert_no_errors(effect: &HtmlEffect) {
    assert!(
        effect.errors().is_empty(),
        "unexpected script errors: {:?}",
        effect.errors()
    );
}

#[test]
fn shadow_draws_soft_halo_and_respects_offset() {
    let html = r##"
<head><title>ShadowHalo</title></head>
<body><canvas id="c" width="80" height="60"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 80, 60);

  ctx.shadowColor = "#ff0000";
  ctx.shadowBlur = 8;
  ctx.shadowOffsetX = 6;
  ctx.shadowOffsetY = 0;
  ctx.fillStyle = "#ffffff";
  ctx.fillRect(20, 20, 20, 20);
</script>"##;
    let (effect, canvas) = run_effect(html, 80, 60, 1);
    assert_no_errors(&effect);
    // Inside the white rect itself.
    assert_eq!(px(&canvas, 30, 30), [255, 255, 255], "rect center must be white");
    // Just to the right of the rect (shifted shadow center around x=42..46): red glow decays outward.
    let near = px(&canvas, 44, 30);
    let far = px(&canvas, 50, 30);
    let left_far = px(&canvas, 10, 30);
    assert!(near[0] > 80 && near[1] < 20 && near[2] < 20, "near right shadow should be red: {near:?}");
    assert!(far[0] > 0 && far[0] < near[0], "shadow should decay with distance: near={near:?} far={far:?}");
    assert!(left_far[0] < near[0], "shadow offset right should be stronger on the right: left={left_far:?} near={near:?}");
}

#[test]
fn shadow_state_saves_and_restores_and_validates_values() {
    let html = r##"
<head><title>ShadowState</title></head>
<body><canvas id="c" width="20" height="20"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var initOk =
    ctx.shadowBlur === 0 &&
    ctx.shadowOffsetX === 0 &&
    ctx.shadowOffsetY === 0 &&
    ctx.shadowColor === "rgba(0, 0, 0, 0)";

  ctx.save();
  ctx.shadowBlur = 12;
  ctx.shadowOffsetX = 4;
  ctx.shadowOffsetY = -3;
  ctx.shadowColor = "#ff0000";
  // Invalid values leave previous state intact; > 64 clamps to 64.
  ctx.shadowBlur = -5;
  ctx.shadowBlur = NaN;
  ctx.shadowBlur = 200;
  ctx.shadowOffsetX = Infinity;
  ctx.shadowColor = "not-a-color";
  var midOk =
    ctx.shadowBlur === 64 &&
    ctx.shadowOffsetX === 4 &&
    ctx.shadowOffsetY === -3 &&
    ctx.shadowColor === "#ff0000";
  ctx.restore();

  var restoredOk =
    ctx.shadowBlur === 0 &&
    ctx.shadowOffsetX === 0 &&
    ctx.shadowOffsetY === 0 &&
    ctx.shadowColor === "rgba(0, 0, 0, 0)";

  ctx.fillStyle = (initOk && midOk && restoredOk) ? "#00ff00" : "#ff0000";
  ctx.fillRect(0, 0, 20, 20);
</script>"##;
    let (effect, canvas) = run_effect(html, 20, 20, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 10, 10), [0, 255, 0], "shadow state save/restore/validation failed");
}

#[test]
fn shadow_zero_alpha_or_zero_blur_and_offset_matches_unshadowed() {
    let html_none = r##"
<head><title>NoShadow</title></head>
<body><canvas id="c" width="60" height="40"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 60, 40);
  ctx.fillStyle = "#3388ff";
  ctx.fillRect(15, 10, 30, 20);
</script>"##;
    let html_zero_alpha = r##"
<head><title>ZeroAlphaShadow</title></head>
<body><canvas id="c" width="60" height="40"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 60, 40);
  ctx.shadowColor = "rgba(255, 0, 0, 0)";
  ctx.shadowBlur = 20;
  ctx.shadowOffsetX = 10;
  ctx.fillStyle = "#3388ff";
  ctx.fillRect(15, 10, 30, 20);
</script>"##;
    let (e1, c1) = run_effect(html_none, 60, 40, 1);
    let (e2, c2) = run_effect(html_zero_alpha, 60, 40, 1);
    assert_no_errors(&e1);
    assert_no_errors(&e2);
    assert_eq!(c1.pixels, c2.pixels, "transparent shadow must produce identical pixels");
}

#[test]
fn clear_rect_does_not_cast_shadow() {
    let html = r##"
<head><title>ClearNoShadow</title></head>
<body><canvas id="c" width="40" height="40"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 40, 40);
  ctx.shadowColor = "#ff0000";
  ctx.shadowBlur = 10;
  ctx.shadowOffsetX = 5;
  ctx.clearRect(10, 10, 10, 10);
</script>"##;
    let (effect, canvas) = run_effect(html, 40, 40, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 25, 15), [0, 0, 0], "clearRect must never cast a shadow");
}

#[test]
fn set_timeout_returns_id_and_clear_timeout_cancels() {
    let html = r##"
<head><title>ClearTimeout</title></head>
<body><canvas id="c" width="20" height="20"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 20, 20);
  var firstRan = false;
  var secondRan = false;
  var id1 = setTimeout(function () { firstRan = true; }, 16);
  var id2 = setTimeout(function () { secondRan = true; }, 16);
  clearTimeout(id1);
  function draw() {
    var ok = (typeof id1 === "number") && (typeof id2 === "number") && id1 !== id2 && !firstRan && secondRan;
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 20, 20);
    requestAnimationFrame(draw);
  }
  setTimeout(draw, 40);
</script>"##;
    let (effect, canvas) = run_effect(html, 20, 20, 10);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 10, 10), [0, 255, 0], "cleared timeout must not run");
}

#[test]
fn set_interval_repeats_and_clear_interval_stops() {
    let html = r##"
<head><title>Interval</title></head>
<body><canvas id="c" width="20" height="20"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var ticks = 0;
  var id = setInterval(function () {
    ticks++;
    ctx.fillStyle = ticks === 3 ? "#00ff00" : "#0000ff";
    ctx.fillRect(0, 0, 20, 20);
    if (ticks === 3) {
      clearInterval(id);
    }
  }, 50);
</script>"##;
    // 12 frames = 200 ms: interval at 50 ms fires at ~50, ~100, ~150 ms, then stops.
    let (effect, canvas) = run_effect(html, 20, 20, 20);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 10, 10), [0, 255, 0], "interval must fire 3 times then stop on clearInterval");
}

#[test]
fn timer_queue_cap_stops_runaway_timers() {
    let html = r##"
<head><title>TimerCap</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  for (var i = 0; i < 129; i++) {
    setTimeout(function () {}, 1000);
  }
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", html, &Props::new(), 1)
        .err()
        .expect("129 active timers must fail");
    assert!(
        err.to_string().contains("timer limit reached (128 active timers)"),
        "unexpected error: {err}"
    );
}

#[test]
fn interval_only_effect_does_not_end_early_after_error() {
    let html = r##"
<head><title>IntervalLives</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  setInterval(function () {
    n++;
    if (n === 1) {
      throw new Error("one-time glitch");
    }
    ctx.fillStyle = "#00ff00";
    ctx.fillRect(0, 0, 16, 16);
  }, 30);
</script>"##;
    let (effect, canvas) = run_effect(html, 16, 16, 10);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0], "interval must keep firing after one error");
    assert!(effect.failure().is_none(), "recovering interval must not stay failed");
}

#[test]
fn shadow_works_on_stroke_and_draw_image() {
    let html = r##"
<head><title>ShadowStrokeImage</title></head>
<body><canvas id="c" width="80" height="40"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 80, 40);

  var off = document.createElement("canvas");
  off.width = 10;
  off.height = 10;
  var octx = off.getContext("2d");
  octx.fillStyle = "#ffffff";
  octx.fillRect(0, 0, 10, 10);

  ctx.shadowColor = "#00ff00";
  ctx.shadowBlur = 6;
  ctx.shadowOffsetX = 4;
  ctx.shadowOffsetY = 0;
  ctx.strokeStyle = "#ffffff";
  ctx.lineWidth = 4;
  ctx.beginPath();
  ctx.moveTo(10, 10);
  ctx.lineTo(10, 30);
  ctx.stroke();

  ctx.shadowColor = "#0000ff";
  ctx.drawImage(off, 45, 15);
</script>"##;
    let (effect, canvas) = run_effect(html, 80, 40, 1);
    assert_no_errors(&effect);
    let s = px(&canvas, 16, 20);
    let img = px(&canvas, 61, 20);
    assert!(s[1] > 40 && s[0] < 20, "stroke shadow should glow green: {s:?}");
    assert!(img[2] > 40 && img[0] < 20, "drawImage shadow should glow blue: {img:?}");
}

#[test]
#[ignore = "timing benchmark; run explicitly with --release -- --ignored --nocapture"]
fn measure_shadow_frame_time_320x200() {
    let scene = |shadow_js: &str| {
        format!(
            r##"<head><title>Bench</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var x = 40;
  function draw() {{
    ctx.shadowBlur = 0;
    ctx.shadowColor = "rgba(0, 0, 0, 0)";
    ctx.shadowOffsetX = 0;
    ctx.shadowOffsetY = 0;
    ctx.fillStyle = "#101830";
    ctx.fillRect(0, 0, 320, 200);
    {shadow_js}
    ctx.fillStyle = "#ffffff";
    for (var i = 0; i < 6; i++) {{
      ctx.fillRect((x + i * 45) % 280, 60, 28, 28);
    }}
    x = (x + 2) % 320;
    requestAnimationFrame(draw);
  }}
  requestAnimationFrame(draw);
</script>"##
        )
    };
    let measure = |label: &str, shadow_js: &str| -> f64 {
        let html = scene(shadow_js);
        let mut effect = HtmlEffect::from_source_seeded("bench", &html, &Props::new(), 1).expect("loads");
        let mut canvas = Canvas::new(320, 200);
        let inputs = Inputs::default();
        // Warm up.
        for _ in 0..10 {
            effect.update(DT, &mut canvas, &inputs);
        }
        let frames = 120;
        let start = std::time::Instant::now();
        for _ in 0..frames {
            effect.update(DT, &mut canvas, &inputs);
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / frames as f64;
        assert_no_errors(&effect);
        println!("{label}: {ms:.3} ms/frame");
        ms
    };
    let without = measure("320x200 without shadows", "");
    let with = measure(
        "320x200 with shadows (6 rects, blur=8, offset=4)",
        "ctx.shadowColor = '#ff4080'; ctx.shadowBlur = 8; ctx.shadowOffsetX = 4; ctx.shadowOffsetY = 2;",
    );
    assert!(without >= 0.0 && with >= 0.0);
}
