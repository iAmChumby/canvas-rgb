//! Integration tests for #1157: `window.onload`, `document.body.onload`, `<body onload>`,
//! `onReady()`, canvas DOM queries, `createConicGradient`, and hostile-input safety.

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
        (p[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (p[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (p[2].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn assert_no_errors(effect: &HtmlEffect) {
    assert!(
        effect.errors().is_empty(),
        "unexpected script errors: {:?}",
        effect.errors()
    );
}

fn assert_near(got: [u8; 3], want: [u8; 3], tol: i32, label: &str) {
    for c in 0..3 {
        let diff = (got[c] as i32 - want[c] as i32).abs();
        assert!(
            diff <= tol,
            "{label}: got {got:?}, want {want:?} (channel {c} diff {diff} > {tol})"
        );
    }
}

#[test]
fn window_onload_runs_once_in_browser_order_and_later_assignment_does_not_run() {
    let html = r##"
<head><title>Order</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var log = [];
  var ctx = document.getElementById("c").getContext("2d");
  window.addEventListener("DOMContentLoaded", function () { log.push("dcl"); });
  window.addEventListener("load", function (e) { log.push("ev:" + e.type); });
  window.onload = function (e) {
    log.push("ol:" + e.type);
    window.onload = function () { log.push("again"); };
  };
  function onReady() {
    log.push("ready");
    var ok = log.join(",") === "top,dcl,ev:load,ol:load,ready";
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 16, 16);
  }
  log.push("top");
  requestAnimationFrame(function () {
    window.onload = function () { log.push("late"); };
    var ok = log.join(",") === "top,dcl,ev:load,ol:load,ready";
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 16, 16);
  });
</script>"##;
    let (effect, canvas) = run_effect(html, 16, 16, 2);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0]);
}

#[test]
fn document_body_onload_aliases_window_onload_and_runs_once() {
    let html = r##"
<head><title>BodyOnload</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var hits = 0;
  function first() { hits += 100; }
  function second() {
    hits += 1;
    var aliased = window.onload === second && document.body.onload === second;
    ctx.fillStyle = (aliased && hits === 1) ? "#00ff80" : "#ff0000";
    ctx.fillRect(0, 0, 16, 16);
  }
  window.onload = first;
  document.body.onload = second;
</script>"##;
    let (effect, canvas) = run_effect(html, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 128]);
}

#[test]
fn body_onload_attribute_runs_once_unless_overwritten_by_script() {
    let runs_attr = r##"
<head><title>BodyAttr</title></head>
<body onload="boot()"><canvas id="c" width="16" height="16"></canvas></body>
<script>
  function boot() {
    var ctx = document.getElementById("c").getContext("2d");
    ctx.fillStyle = "#1080ff";
    ctx.fillRect(0, 0, 16, 16);
  }
</script>"##;
    let (effect, canvas) = run_effect(runs_attr, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [16, 128, 255]);

    let overwritten = r##"
<head><title>BodyAttrOverwrite</title></head>
<body onload="throw new Error('should not run')"><canvas id="c" width="16" height="16"></canvas></body>
<script>
  window.onload = function () {
    var ctx = document.getElementById("c").getContext("2d");
    ctx.fillStyle = "#00ff00";
    ctx.fillRect(0, 0, 16, 16);
  };
</script>"##;
    let (effect, canvas) = run_effect(overwritten, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0]);
}

#[test]
fn on_ready_runs_once_only_when_page_did_not_call_it() {
    // 1. Not called by page -> runs once.
    let auto = r##"
<head><title>AutoReady</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var n = 0;
  function onReady() {
    n++;
    var ctx = document.getElementById("c").getContext("2d");
    ctx.fillStyle = n === 1 ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 16, 16);
  }
</script>"##;
    let (effect, canvas) = run_effect(auto, 16, 16, 2);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0]);

    // 2. Called directly by script -> not called twice.
    let direct = r##"
<head><title>DirectReady</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var n = 0;
  function onReady() {
    n++;
    var ctx = document.getElementById("c").getContext("2d");
    ctx.fillStyle = n === 1 ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 16, 16);
  }
  onReady();
</script>"##;
    let (effect, canvas) = run_effect(direct, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0]);

    // 3. Registered as window.onload -> not called twice.
    let via_onload = r##"
<head><title>OnloadReady</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var n = 0;
  function onReady() {
    n++;
    var ctx = document.getElementById("c").getContext("2d");
    ctx.fillStyle = n === 1 ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 16, 16);
  }
  window.onload = onReady;
</script>"##;
    let (effect, canvas) = run_effect(via_onload, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0]);
}

#[test]
fn dom_canvas_queries_return_same_canvas_or_empty_without_throwing() {
    let html = r##"
<head><title>Queries</title></head>
<body><canvas id="myStage" width="16" height="16"></canvas></body>
<script>
  var c = document.getElementById("myStage");
  var ctx = c.getContext("2d");
  var byTag = document.getElementsByTagName("canvas");
  var byTagUpper = document.getElementsByTagName("CANVAS");
  var byDiv = document.getElementsByTagName("div");
  var qCanvas = document.querySelector("canvas");
  var qId = document.querySelector("#myStage");
  var qBoth = document.querySelector("canvas#myStage");
  var qaAll = document.querySelectorAll("canvas#myStage");
  var qaMiss = document.querySelectorAll(".missing");
  var eachOk = 0;
  qaAll.forEach(function (el) { if (el === c) eachOk++; });
  var tagEach = 0;
  byTag.forEach(function (el) { if (el === c) tagEach++; });

  var ok =
    byTag.length === 1 && byTag[0] === c &&
    byTagUpper.length === 1 && byTagUpper[0] === c &&
    byDiv.length === 0 &&
    qCanvas === c &&
    qId === c &&
    qBoth === c &&
    qaAll.length === 1 && qaAll[0] === c &&
    qaMiss.length === 0 &&
    document.querySelector("div") === null &&
    document.querySelector(".foo") === null &&
    document.querySelector("#other") === null &&
    document.querySelector("canvas#other") === null &&
    document.querySelector("") === null &&
    document.querySelector(":not(invalid") === null &&
    eachOk === 1 &&
    tagEach === 1;

  ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
  ctx.fillRect(0, 0, 16, 16);
</script>"##;
    let (effect, canvas) = run_effect(html, 16, 16, 1);
    assert_no_errors(&effect);
    assert_eq!(px(&canvas, 8, 8), [0, 255, 0]);
}

#[test]
fn conic_gradient_matches_exact_pixels_at_eight_angles_and_stroke_and_transform() {
    let html = r##"
<head><title>Conic</title></head>
<body><canvas id="c" width="101" height="101"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var g = ctx.createConicGradient(0, 50.5, 50.5);
  g.addColorStop(0.0, "#ff0000");
  g.addColorStop(0.25, "#00ff00");
  g.addColorStop(0.5, "#0000ff");
  g.addColorStop(0.75, "#ffff00");
  g.addColorStop(1.0, "#ff0000");
  ctx.fillStyle = g;
  ctx.fillRect(0, 0, 101, 101);
</script>"##;
    let (effect, canvas) = run_effect(html, 101, 101, 1);
    assert_no_errors(&effect);
    // 0 points right (+x), clockwise (+y is down).
    let samples = [
        (90, 50, [255, 0, 0], "0 deg right"),
        (78, 78, [128, 128, 0], "45 deg down-right"),
        (50, 90, [0, 255, 0], "90 deg down"),
        (22, 78, [0, 128, 128], "135 deg down-left"),
        (10, 50, [0, 0, 255], "180 deg left"),
        (22, 22, [128, 128, 128], "225 deg up-left"),
        (50, 10, [255, 255, 0], "270 deg up"),
        (78, 22, [255, 128, 0], "315 deg up-right"),
    ];
    for (x, y, want, label) in samples {
        assert_near(px(&canvas, x, y), want, 4, label);
    }

    // Stroke style + transform (translate + rotate by pi/2 moves 0 deg to point down).
    let stroked = r##"
<head><title>ConicStroke</title></head>
<body><canvas id="c" width="101" height="101"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  // Exact translate(50.5, 50.5) * rotate(+PI/2) matrix (avoids existing ctx.rotate degrees bug).
  ctx.setTransform(0, 1, -1, 0, 50.5, 50.5);
  var g = ctx.createConicGradient(0, 0, 0);
  g.addColorStop(0.0, "#ff0000");
  g.addColorStop(0.5, "#0000ff");
  g.addColorStop(1.0, "#ff0000");
  ctx.strokeStyle = g;
  ctx.lineWidth = 10;
  ctx.beginPath();
  ctx.arc(0, 0, 35, 0, Math.PI * 2);
  ctx.stroke();
</script>"##;
    let (effect, canvas) = run_effect(stroked, 101, 101, 1);
    assert_no_errors(&effect);
    // After rotate(+PI/2), user +x points down (50, 85) -> red; user -x points up (50, 15) -> blue.
    assert_near(px(&canvas, 50, 85), [255, 0, 0], 4, "rotated stroke 0 deg down");
    assert_near(px(&canvas, 50, 15), [0, 0, 255], 4, "rotated stroke 180 deg up");
}

#[test]
fn hostile_inputs_and_limits_hold() {
    // Endless loop in window.onload times out.
    let loop_onload = r##"<head><title>LoopOnload</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>window.onload = function () { while (true) {} };</script>"##;
    let err = HtmlEffect::from_source_with_load_budget("t", loop_onload, &Props::new(), 200)
        .err()
        .expect("must time out");
    assert!(matches!(err, HtmlError::Timeout(_)), "expected timeout, got {err:?}");

    // Endless loop in onReady times out.
    let loop_ready = r##"<head><title>LoopReady</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>function onReady() { while (true) {} }</script>"##;
    let err = HtmlEffect::from_source_with_load_budget("t", loop_ready, &Props::new(), 200)
        .err()
        .expect("must time out");
    assert!(matches!(err, HtmlError::Timeout(_)), "expected timeout, got {err:?}");

    // Thrown error in window.onload is reported as Script error.
    let err_onload = r##"<head><title>ErrOnload</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>window.onload = function () { throw new Error("boom in onload"); };</script>"##;
    let err = HtmlEffect::from_source("t", err_onload, &Props::new())
        .err()
        .expect("must report script error");
    assert!(err.to_string().contains("boom in onload"), "got {err}");

    // Hostile getter/proxy args, NaN, huge numbers, and thousands of conic gradients.
    let hostile = r##"<head><title>Hostile</title></head>
<body><canvas id="c" width="32" height="32"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var g1 = ctx.createConicGradient(NaN, Infinity, -Infinity);
  g1.addColorStop(0, "#ff0000");
  ctx.fillStyle = g1;
  ctx.fillRect(0, 0, 32, 32);

  var g2 = ctx.createConicGradient(1e12, 1e9, -1e9);
  g2.addColorStop(0, "#00ff00");
  g2.addColorStop(1, "#0000ff");
  ctx.fillStyle = g2;
  ctx.fillRect(0, 0, 32, 32);

  var proxyNum = new Proxy({ valueOf: function () { return 0.5; } }, {});
  var g3 = ctx.createConicGradient(proxyNum, 16, 16);
  g3.addColorStop(0, "#112233");
  ctx.fillStyle = g3;
  ctx.fillRect(0, 0, 32, 32);

  for (var i = 0; i < 3000; i++) {
    var gi = ctx.createConicGradient(i * 0.01, 16, 16);
    gi.addColorStop(0, "#ff0000");
    gi.addColorStop(1, "#0000ff");
  }
  var q = document.querySelector({ toString: function () { return "canvas"; } });
  if (q !== document.getElementById("c")) throw new Error("proxy selector failed");
  var badGetter = {};
  Object.defineProperty(badGetter, "toString", { get: function () { return function () { return "div"; }; } });
  if (document.querySelector(badGetter) !== null) throw new Error("getter selector failed");
  if (document.querySelectorAll(badGetter).length !== 0) throw new Error("getter queryAll failed");
</script>"##;
    let (effect, _canvas) = run_effect(hostile, 32, 32, 1);
    assert_no_errors(&effect);
}
