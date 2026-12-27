//! Integration tests for #1150: window/document size, load events, line styles,
//! path clipping, offscreen canvases, `drawImage`, and memory/edge safety limits.

use canvas_html::{HtmlEffect, HtmlError};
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
fn window_and_document_size_match_canvas_and_dom_stubs_do_not_fail() {
    let html = r##"
<head><title>Sizes</title></head>
<body><canvas id="c" width="120" height="80"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  var ok =
    window.innerWidth === 120 &&
    window.innerHeight === 80 &&
    document.body.clientWidth === 120 &&
    document.body.clientHeight === 80 &&
    document.body.offsetWidth === 120 &&
    document.body.offsetHeight === 80 &&
    document.documentElement.clientWidth === 120 &&
    document.documentElement.clientHeight === 80 &&
    document.documentElement.offsetWidth === 120 &&
    document.documentElement.offsetHeight === 80;
  document.body.style.margin = "0px";
  document.documentElement.style.overflow = "hidden";
  c.style.width = "100%";
  var child = document.createElement("canvas");
  child.style.display = "none";
  var appended = document.body.appendChild(child);
  if (appended !== child) { ok = false; }
  function draw() {
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 120, 80);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;
    let (effect, canvas) = run_effect(html, 120, 80, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 60, 40), [0, 255, 0], "size checks and DOM stubs must succeed");
}

#[test]
fn load_and_dom_content_loaded_fire_once_and_other_events_never_fire() {
    let html = r##"
<head><title>Events</title></head>
<body><canvas id="c" width="32" height="16"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  var log = [];
  var removedCalled = false;
  var otherCalled = false;

  function onRemoved() { removedCalled = true; }
  window.addEventListener("DOMContentLoaded", function () { log.push("dcl"); });
  document.addEventListener("load", function () { log.push("doc-load"); });
  c.addEventListener("load", function () { log.push("canvas-load"); });
  window.addEventListener("load", onRemoved);
  window.removeEventListener("load", onRemoved);
  window.addEventListener("resize", function () { otherCalled = true; });
  window.addEventListener("mousemove", function () { otherCalled = true; });
  window.addEventListener("keydown", function () { otherCalled = true; });
  document.addEventListener("click", function () { otherCalled = true; });
  c.addEventListener("pointerdown", function () { otherCalled = true; });

  function draw() {
    var ok =
      log.join(",") === "dcl,doc-load,canvas-load" &&
      !removedCalled &&
      !otherCalled;
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 32, 16);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;
    let (effect, canvas) = run_effect(html, 32, 16, 3);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 16, 8), [0, 255, 0], "load events must fire once in order");
}

#[test]
fn line_cap_round_extends_past_endpoint_while_butt_stops_at_endpoint() {
    let html = r##"
<head><title>LineCap</title></head>
<body><canvas id="c" width="40" height="40"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 40, 40);
  ctx.strokeStyle = "#ffffff";
  ctx.lineWidth = 10;

  // Top line: butt cap ends at x = 20.
  ctx.lineCap = "butt";
  ctx.beginPath();
  ctx.moveTo(5, 10);
  ctx.lineTo(20, 10);
  ctx.stroke();

  // Bottom line: round cap extends 5px past x = 20.
  ctx.lineCap = "round";
  ctx.beginPath();
  ctx.moveTo(5, 30);
  ctx.lineTo(20, 30);
  ctx.stroke();

  // Invalid cap keeps "round".
  ctx.lineCap = "bogus";
  if (ctx.lineCap !== "round") {
    ctx.fillStyle = "#ff0000";
    ctx.fillRect(0, 0, 4, 4);
  }
</script>"##;
    let (effect, canvas) = run_effect(html, 40, 40, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 22, 10), [0, 0, 0], "butt cap must stop at x=20");
    assert!(px(&canvas, 22, 30)[0] > 200, "round cap must extend past x=20");
    assert_eq!(px(&canvas, 1, 1), [0, 0, 0], "invalid lineCap must keep previous value");
}

#[test]
fn line_join_miter_limit_and_dash_save_restore() {
    let html = r##"
<head><title>LineJoinDash</title></head>
<body><canvas id="c" width="60" height="56"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 60, 56);

  // Dashed horizontal line: 10 on, 10 off.
  ctx.strokeStyle = "#ffffff";
  ctx.lineWidth = 4;
  ctx.setLineDash([10]);
  var doubled = ctx.getLineDash();
  var dashOk = doubled.length === 2 && doubled[0] === 10 && doubled[1] === 10;
  // Mutating returned array must not affect context.
  doubled[0] = 999;
  if (ctx.getLineDash()[0] !== 10) { dashOk = false; }

  ctx.save();
  ctx.lineCap = "square";
  ctx.lineJoin = "bevel";
  ctx.miterLimit = 3;
  ctx.setLineDash([4, 6]);
  ctx.lineDashOffset = 2;
  ctx.restore();

  var restoreOk =
    ctx.lineCap === "butt" &&
    ctx.lineJoin === "miter" &&
    ctx.miterLimit === 10 &&
    ctx.lineDashOffset === 0 &&
    ctx.getLineDash().length === 2 &&
    ctx.getLineDash()[0] === 10;

  // Draw dashed line with [10, 10] from x=0 to x=60 at y=8.
  ctx.beginPath();
  ctx.moveTo(0, 8);
  ctx.lineTo(60, 8);
  ctx.stroke();

  // Offset by 10 swaps dash and gap at y=16.
  ctx.lineDashOffset = 10;
  ctx.beginPath();
  ctx.moveTo(0, 16);
  ctx.lineTo(60, 16);
  ctx.stroke();

  // Check miter vs bevel well below the dashed lines.
  // With (2,50)->(20,40)->(2,34), miter ratio is ~2.5 (below 10, above 1.5).
  ctx.setLineDash([]);
  ctx.lineDashOffset = 0;
  ctx.lineWidth = 8;
  ctx.lineJoin = "miter";
  ctx.miterLimit = 10;
  ctx.beginPath();
  ctx.moveTo(2, 50);
  ctx.lineTo(20, 40);
  ctx.lineTo(2, 34);
  ctx.stroke();

  ctx.lineJoin = "bevel";
  ctx.beginPath();
  ctx.moveTo(32, 50);
  ctx.lineTo(50, 40);
  ctx.lineTo(32, 34);
  ctx.stroke();

  // Signal status in corner pixel.
  ctx.fillStyle = (dashOk && restoreOk) ? "#00ff00" : "#ff0000";
  ctx.fillRect(0, 0, 2, 2);
</script>"##;
    let (effect, canvas) = run_effect(html, 60, 56, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 1, 1), [0, 255, 0], "dash copying and save/restore must match");
    assert!(px(&canvas, 5, 8)[0] > 200, "first dash should paint at x=5");
    assert_eq!(px(&canvas, 15, 8), [0, 0, 0], "first gap should stay black at x=15");
    assert_eq!(px(&canvas, 5, 16), [0, 0, 0], "offset 10 should start with gap at x=5");
    assert!(px(&canvas, 15, 16)[0] > 200, "offset 10 should paint dash at x=15");
    // Miter extends sharply right past x=24 at y=40; bevel is cut flat before x=55.
    assert!(px(&canvas, 25, 40)[0] > 100, "miter tip should extend right to x=25");
    assert_eq!(px(&canvas, 55, 40), [0, 0, 0], "bevel tip must be cut flat");
}

#[test]
fn line_dash_rejects_negative_nan_and_infinite_values() {
    let html = r##"
<head><title>BadDash</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.setLineDash([4, 2]);
  ctx.setLineDash([-1, 2]);
  ctx.setLineDash([NaN, 2]);
  ctx.setLineDash([Infinity, 2]);
  ctx.lineDashOffset = NaN;
  ctx.lineDashOffset = Infinity;
  ctx.miterLimit = 0;
  ctx.miterLimit = -5;
  ctx.miterLimit = NaN;
  var d = ctx.getLineDash();
  var ok = d.length === 2 && d[0] === 4 && d[1] === 2 && ctx.lineDashOffset === 0 && ctx.miterLimit === 10;
  ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
  ctx.fillRect(0, 0, 16, 16);
</script>"##;
    let (effect, canvas) = run_effect(html, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0]);
}

#[test]
fn clip_restricts_fill_rect_and_restores_on_restore() {
    let html = r##"
<head><title>Clip</title></head>
<body><canvas id="c" width="40" height="40"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#0000ff";
  ctx.fillRect(0, 0, 40, 40);

  ctx.save();
  ctx.beginPath();
  ctx.rect(10, 10, 20, 20);
  ctx.clip();
  ctx.fillStyle = "#ff0000";
  ctx.fillRect(0, 0, 40, 40);
  ctx.restore();

  // After restore, draw green strip on the top-left corner outside the old clip.
  ctx.fillStyle = "#00ff00";
  ctx.fillRect(0, 0, 5, 5);
</script>"##;
    let (effect, canvas) = run_effect(html, 40, 40, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 20, 20), [255, 0, 0], "inside clip must be red");
    assert_eq!(px(&canvas, 35, 35), [0, 0, 255], "outside clip must remain blue");
    assert_eq!(px(&canvas, 2, 2), [0, 255, 0], "after restore clip must be gone");
}

#[test]
fn nested_clip_intersects_masks() {
    let html = r##"
<head><title>NestedClip</title></head>
<body><canvas id="c" width="40" height="40"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 40, 40);

  ctx.save();
  ctx.beginPath();
  ctx.rect(5, 5, 20, 20);
  ctx.clip();
  ctx.beginPath();
  ctx.rect(15, 15, 20, 20);
  ctx.clip();
  ctx.fillStyle = "#00ff00";
  ctx.fillRect(0, 0, 40, 40);
  ctx.restore();
</script>"##;
    let (effect, canvas) = run_effect(html, 40, 40, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 20, 20), [0, 255, 0], "intersection must be green");
    assert_eq!(px(&canvas, 10, 10), [0, 0, 0], "first rect only must stay black");
    assert_eq!(px(&canvas, 30, 30), [0, 0, 0], "second rect only must stay black");
}

#[test]
fn clip_evenodd_cuts_hole() {
    let html = r##"
<head><title>EvenOddClip</title></head>
<body><canvas id="c" width="40" height="40"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  ctx.fillStyle = "#0000ff";
  ctx.fillRect(0, 0, 40, 40);

  ctx.beginPath();
  ctx.rect(4, 4, 32, 32);
  ctx.rect(14, 14, 12, 12);
  ctx.clip("evenodd");
  ctx.fillStyle = "#ff0000";
  ctx.fillRect(0, 0, 40, 40);
</script>"##;
    let (effect, canvas) = run_effect(html, 40, 40, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [255, 0, 0], "outer ring must be red");
    assert_eq!(px(&canvas, 20, 20), [0, 0, 255], "inner hole must stay blue");
    assert_eq!(px(&canvas, 1, 1), [0, 0, 255], "outside must stay blue");
}

#[test]
fn clip_depth_limit_enforced_before_allocating() {
    let html = r##"
<head><title>ClipDepth</title></head>
<body><canvas id="c" width="32" height="32"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  for (var i = 0; i < 40; i++) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, 0, 32, 32);
    ctx.clip();
  }
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", html, &Props::new(), 1)
        .err()
        .expect("exceeding clip depth must fail");
    let msg = err.to_string().to_lowercase();
    assert!(msg.contains("clip"), "error should mention clip limit: {err}");
}

#[test]
fn offscreen_canvas_draw_image_all_overloads() {
    let html = r##"
<head><title>DrawImage</title></head>
<body><canvas id="c" width="80" height="40"></canvas></body>
<script>
  var stage = document.getElementById("c");
  var ctx = stage.getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 80, 40);

  var off = document.createElement("canvas");
  off.width = 20;
  off.height = 20;
  var octx = off.getContext("2d");
  octx.fillStyle = "#ff0000";
  octx.fillRect(0, 0, 10, 20);
  octx.fillStyle = "#0000ff";
  octx.fillRect(10, 0, 10, 20);

  // 3-arg: copy as-is at (0, 0).
  ctx.drawImage(off, 0, 0);
  // 5-arg: scale 20x20 into 10x10 at (25, 0).
  ctx.drawImage(off, 25, 0, 10, 10);
  // 9-arg: crop right half (blue 10x20) into 20x20 at (45, 10).
  ctx.drawImage(off, 10, 0, 10, 20, 45, 10, 20, 20);
</script>"##;
    let (effect, canvas) = run_effect(html, 80, 40, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 5, 10), [255, 0, 0], "3-arg left half red");
    assert_eq!(px(&canvas, 15, 10), [0, 0, 255], "3-arg right half blue");
    assert_eq!(px(&canvas, 27, 5), [255, 0, 0], "5-arg scaled left red");
    assert_eq!(px(&canvas, 33, 5), [0, 0, 255], "5-arg scaled right blue");
    assert_eq!(px(&canvas, 55, 20), [0, 0, 255], "9-arg cropped blue");
}

#[test]
fn draw_image_self_copy_with_overlap_preserves_pixels() {
    let html = r##"
<head><title>SelfCopy</title></head>
<body><canvas id="c" width="40" height="20"></canvas></body>
<script>
  var stage = document.getElementById("c");
  var ctx = stage.getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 40, 20);
  ctx.fillStyle = "#ff0000";
  ctx.fillRect(0, 0, 10, 20);
  ctx.fillStyle = "#00ff00";
  ctx.fillRect(10, 0, 10, 20);

  // Overlapping rightward shift by 5px.
  ctx.drawImage(stage, 5, 0);
</script>"##;
    let (effect, canvas) = run_effect(html, 40, 20, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 10, 10), [255, 0, 0], "shifted red should land at x=10");
    assert_eq!(px(&canvas, 20, 10), [0, 255, 0], "shifted green should land at x=20");
}

#[test]
fn offscreen_canvas_budget_enforced_on_create_and_resize() {
    let create_html = r##"
<head><title>BudgetCreate</title></head>
<body><canvas id="c" width="32" height="32"></canvas></body>
<script>
  var kept = [];
  for (var i = 0; i < 4; i++) {
    var o = document.createElement("canvas");
    o.width = 2048;
    o.height = 2048;
    kept.push(o);
  }
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", create_html, &Props::new(), 1)
        .err()
        .expect("3x 2048x2048 offscreen canvases exceed 32 MB");
    assert!(
        err.to_string().contains("offscreen canvas limit reached (32 MB per effect)"),
        "unexpected error: {err}"
    );

    // Resizing the single canvas in place from 16 MB to 32 MB frees old buffer before checking cap,
    // so it succeeds, then adding a second small canvas fails.
    let resize_html = r##"
<head><title>BudgetResize</title></head>
<body><canvas id="c" width="32" height="32"></canvas></body>
<script>
  var a = document.createElement("canvas");
  a.width = 2048;
  a.height = 2048; // 16 MB
  a.width = 4096;
  a.height = 2048; // 32 MB — old 16 MB freed before check
  var b = document.createElement("canvas"); // 300x150 pushed over 32 MB
  b.width = 64;
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", resize_html, &Props::new(), 1)
        .err()
        .expect("adding canvas past 32 MB must fail");
    assert!(
        err.to_string().contains("offscreen canvas limit reached (32 MB per effect)"),
        "unexpected error: {err}"
    );
}

#[test]
fn offscreen_canvas_edge_limit_enforced_on_resize() {
    let html = r##"
<head><title>EdgeLimit</title></head>
<body><canvas id="c" width="32" height="32"></canvas></body>
<script>
  var o = document.createElement("canvas");
  o.width = 4097;
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", html, &Props::new(), 1)
        .err()
        .expect("width > 4096 must fail");
    let msg = err.to_string();
    assert!(msg.contains("4096"), "error should name 4096 limit: {msg}");
}

#[test]
fn offscreen_canvas_resizing_clears_and_resets_state() {
    let html = r##"
<head><title>ResizeClear</title></head>
<body><canvas id="c" width="20" height="20"></canvas></body>
<script>
  var stage = document.getElementById("c");
  var ctx = stage.getContext("2d");
  ctx.fillStyle = "#0000ff";
  ctx.fillRect(0, 0, 20, 20);

  var o = document.createElement("canvas");
  o.width = 20;
  o.height = 20;
  var octx = o.getContext("2d");
  octx.fillStyle = "#ff0000";
  octx.globalAlpha = 0.5;
  octx.fillRect(0, 0, 20, 20);

  // Resizing clears pixels and resets context state to defaults.
  o.width = 16;
  var resetOk = o.width === 16 && octx.fillStyle === "#000000" && octx.globalAlpha === 1;
  ctx.drawImage(o, 0, 0);
  if (!resetOk) {
    ctx.fillStyle = "#ffff00";
    ctx.fillRect(0, 0, 5, 5);
  }
</script>"##;
    let (effect, canvas) = run_effect(html, 20, 20, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 10, 10), [0, 0, 255], "resized canvas must be cleared transparent");
    assert_eq!(px(&canvas, 2, 2), [0, 0, 255], "context state must reset on resize");
}

#[test]
fn zero_negative_nan_and_infinite_canvas_and_draw_image_args_are_safe() {
    let html = r##"
<head><title>WeirdArgs</title></head>
<body><canvas id="c" width="32" height="32"></canvas></body>
<script>
  var stage = document.getElementById("c");
  var ctx = stage.getContext("2d");
  ctx.fillStyle = "#00ff00";
  ctx.fillRect(0, 0, 32, 32);

  var z = document.createElement("canvas");
  z.width = 0;
  z.height = 0;
  // Drawing from or onto zero-size canvas is a safe no-op.
  var zctx = z.getContext("2d");
  zctx.fillStyle = "#ff0000";
  zctx.fillRect(0, 0, 10, 10);
  ctx.drawImage(z, 0, 0);
  ctx.drawImage(z, 0, 0, 10, 10);
  ctx.drawImage(z, 0, 0, 1, 1, 0, 0, 10, 10);

  var src = document.createElement("canvas");
  src.width = 10;
  src.height = 10;
  var sctx = src.getContext("2d");
  sctx.fillStyle = "#ff0000";
  sctx.fillRect(0, 0, 10, 10);

  // NaN / Infinity / zero sizes in drawImage must be ignored safely.
  ctx.drawImage(src, NaN, 0);
  ctx.drawImage(src, 0, Infinity);
  ctx.drawImage(src, 0, 0, 0, 10);
  ctx.drawImage(src, 0, 0, 10, 0);
  ctx.drawImage(src, 0, 0, -Infinity, 10);
  ctx.drawImage(src, 0, 0, 10, 10, 0, 0, NaN, 10);

  // Negative/NaN/Infinity resize on offscreen canvas must not allocate or crash.
  z.width = -5;
  z.height = NaN;
  z.width = Infinity;
  z.height = -Infinity;
</script>"##;
    let (effect, canvas) = run_effect(html, 32, 32, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 16, 16), [0, 255, 0], "background must remain intact");
}

#[test]
fn create_element_non_canvas_reports_clear_error() {
    let html = r##"
<head><title>NonCanvas</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  document.createElement("img");
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", html, &Props::new(), 1)
        .err()
        .expect("document.createElement('img') must fail");
    match err {
        HtmlError::Script(msg) => assert!(
            msg.contains(r#"document.createElement("img") is not supported; only "canvas" is available"#),
            "unexpected message: {msg}"
        ),
        other => panic!("expected script error, got: {other}"),
    }
}

#[test]
fn draw_image_non_canvas_throws_clear_error() {
    let html = r##"
<head><title>BadDrawImage</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.drawImage({ src: "https://example.com/a.png" }, 0, 0);
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", html, &Props::new(), 1)
        .err()
        .expect("drawImage with non-canvas must fail");
    assert!(
        err.to_string().to_lowercase().contains("canvas"),
        "error should explain only canvas sources are supported: {err}"
    );
}

#[test]
fn clip_bytes_limit_enforced_before_allocating() {
    // Each 4096x4096 clip mask is 16 MB; the 3rd nested clip would exceed 32 MB.
    let html = r##"
<head><title>ClipBytes</title></head>
<body><canvas id="c" width="4096" height="4096"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  for (var i = 0; i < 4; i++) {
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, 0, 4096, 4096);
    ctx.clip();
  }
</script>"##;
    let err = HtmlEffect::from_source_seeded("test", html, &Props::new(), 1)
        .err()
        .expect("exceeding 32 MB clip mask budget must fail");
    assert!(
        err.to_string().contains("clip mask memory limit reached"),
        "unexpected error: {err}"
    );
}

#[test]
fn offscreen_and_main_contexts_keep_separate_save_restore_stacks() {
    let html = r##"
<head><title>SeparateStacks</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var main = document.getElementById("c");
  var ctx = main.getContext("2d");
  var off = document.createElement("canvas");
  off.width = 16;
  off.height = 16;
  var octx = off.getContext("2d");

  ctx.fillStyle = "#00ff00";
  ctx.save();
  ctx.fillStyle = "#ff0000";

  octx.fillStyle = "#0000ff";
  octx.save();
  octx.fillStyle = "#ffff00";

  ctx.restore();
  // Main must restore green (not blue from offscreen stack).
  ctx.fillRect(0, 0, 16, 16);
</script>"##;
    let (effect, canvas) = run_effect(html, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0], "main context must restore its own stack");
}

#[test]
fn miter_limit_bevels_sharp_corner_when_exceeded() {
    let html = r##"
<head><title>MiterLimit</title></head>
<body><canvas id="c" width="60" height="40"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 60, 40);
  ctx.strokeStyle = "#ffffff";
  ctx.lineWidth = 8;
  ctx.lineJoin = "miter";

  ctx.miterLimit = 10;
  ctx.beginPath();
  ctx.moveTo(2, 30);
  ctx.lineTo(20, 20);
  ctx.lineTo(2, 14);
  ctx.stroke();

  ctx.miterLimit = 1.5;
  ctx.beginPath();
  ctx.moveTo(32, 30);
  ctx.lineTo(50, 20);
  ctx.lineTo(32, 14);
  ctx.stroke();
</script>"##;
    let (effect, canvas) = run_effect(html, 60, 40, 1);
    assert_no_errors(&effect);
    assert!(px(&canvas, 25, 20)[0] > 100, "high miterLimit extends tip");
    assert_eq!(px(&canvas, 55, 20), [0, 0, 0], "low miterLimit bevels tip");
}

#[test]
fn draw_image_negative_dimensions_and_out_of_bounds_crop_safely() {
    let html = r##"
<head><title>DrawImageNeg</title></head>
<body><canvas id="c" width="40" height="20"></canvas></body>
<script>
  var stage = document.getElementById("c");
  var ctx = stage.getContext("2d");
  ctx.fillStyle = "#000000";
  ctx.fillRect(0, 0, 40, 20);

  var off = document.createElement("canvas");
  off.width = 20;
  off.height = 10;
  var octx = off.getContext("2d");
  octx.fillStyle = "#ff0000";
  octx.fillRect(0, 0, 10, 10);
  octx.fillStyle = "#0000ff";
  octx.fillRect(10, 0, 10, 10);

  // Negative sw flips horizontally: blue on left, red on right.
  ctx.drawImage(off, 20, 0, -20, 10, 0, 0, 20, 10);
  // Partially out-of-bounds source crop: only blue right half is in bounds.
  ctx.drawImage(off, 10, 0, 20, 10, 20, 0, 20, 10);
  // Completely out-of-bounds source crop draws nothing.
  ctx.drawImage(off, 100, 100, 10, 10, 0, 10, 10, 10);
</script>"##;
    let (effect, canvas) = run_effect(html, 40, 20, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 5, 5), [0, 0, 255], "flipped drawImage puts blue on left");
    assert_eq!(px(&canvas, 15, 5), [255, 0, 0], "flipped drawImage puts red on right");
    assert_eq!(px(&canvas, 25, 5), [0, 0, 255], "cropped in-bounds blue lands at x=25");
    assert_eq!(px(&canvas, 35, 5), [0, 0, 0], "cropped out-of-bounds stays black");
    assert_eq!(px(&canvas, 5, 15), [0, 0, 0], "fully out-of-bounds draws nothing");
}
