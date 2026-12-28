//! #1150: an effect cannot use up the memory or outrun its time limit.
//!
//! Every test runs under its own hard limit, so a stop that does not happen fails the test
//! instead of holding the run up.

use canvas_html::HtmlEffect;
use canvas_proto::{Canvas, Effect, Inputs, Props};
use std::time::Duration;

const DT: f32 = 1.0 / 60.0;

fn limited<T: Send + 'static>(seconds: u64, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    match rx.recv_timeout(Duration::from_secs(seconds)) {
        Ok(out) => out,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("not over in {seconds} s"),
        Err(_) => std::panic::resume_unwind(worker.join().expect_err("the work ended without a result")),
    }
}

fn page(width: u32, height: u32, script: &str) -> String {
    format!(
        r#"<title>t</title><canvas id="c" width="{width}" height="{height}"></canvas>
<script>var c = document.getElementById("c"); var ctx = c.getContext("2d"); {script}</script>"#
    )
}

/// Runs `frames` frames with no frame dropped for being slow, and gives the errors and the
/// last picture.
fn frames_of(html: &str, width: u32, height: u32, frames: usize) -> (Vec<String>, Canvas) {
    let mut effect = HtmlEffect::from_source_seeded("t", html, &Props::new(), 1)
        .unwrap_or_else(|e| panic!("loads: {e}"))
        .tile_mode();
    let mut canvas = Canvas::new(width, height);
    for _ in 0..frames {
        effect.update(DT, &mut canvas, &Inputs::default());
    }
    (effect.errors().to_vec(), canvas)
}

fn pixel(canvas: &Canvas, x: u32, y: u32) -> [u8; 3] {
    canvas.pixels[(y * canvas.width + x) as usize].map(|v| (v * 255.0).round() as u8)
}

fn assert_error(errors: &[String], words: &str) {
    assert!(errors.iter().any(|e| e.contains(words)), "no {words:?} in {errors:?}");
}

#[test]
fn paths_on_many_canvases_stop_at_one_total() {
    let errors = limited(20, || {
        let script = "var keep = []; function f() { \
             var o = document.createElement('canvas'); o.width = 1; o.height = 1; var x = o.getContext('2d'); keep.push(o); \
             for (var i = 0; i < 40000; i++) { x.arc(1, 1, 1, 0, 7); } \
             if (keep.length < 14) { requestAnimationFrame(f); } } requestAnimationFrame(f);";
        frames_of(&page(8, 8, script), 8, 8, 14).0
    });
    assert_error(&errors, "holds too much");
}

#[test]
fn saved_states_on_many_canvases_stop_at_one_total() {
    let errors = limited(10, || {
        let script = "var dash = []; for (var i = 0; i < 1024; i++) { dash.push(1); } var keep = []; \
             requestAnimationFrame(function () { for (var n = 0; n < 40; n++) { \
               var o = document.createElement('canvas'); o.width = 1; o.height = 1; var x = o.getContext('2d'); keep.push(o); \
               x.setLineDash(dash); for (var i = 0; i < 256; i++) { x.save(); } } });";
        frames_of(&page(8, 8, script), 8, 8, 1).0
    });
    assert_error(&errors, "holds too much");
}

#[test]
fn the_dash_pattern_and_the_saved_states_are_not_the_scripts_to_replace() {
    let errors = limited(5, || {
        let script = "ctx.__lineDash = [1, 2, 3]; if (ctx.getLineDash().length !== 0) { throw new Error('replaced'); } \
             ctx.setLineDash([3]); ctx.save(); ctx.setLineDash([]); ctx.__stateStack = []; ctx.restore(); \
             if (ctx.getLineDash().join() !== '3,3') { throw new Error('lost ' + ctx.getLineDash()); }";
        frames_of(&page(8, 8, script), 8, 8, 1).0
    });
    assert!(errors.is_empty(), "{errors:?}");
}

/// What the load says for a script that never stops asking for long work.
fn load_stops(script: &'static str) {
    // The watchdog is the bound: it fails a load that the deadline does not stop.
    let result = limited(10, move || {
        HtmlEffect::from_source_with_load_budget("t", &page(8, 8, script), &Props::new(), 200)
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    let error = result.expect_err("the script is stopped");
    assert!(error.contains("longer than"), "{error}");
}

#[test]
fn a_loop_of_canvas_resizes_is_stopped() {
    load_stops("c.height = 4096; for (;;) { try { c.width = 4096; } catch (e) {} }");
}

#[test]
fn a_canvas_refused_again_and_again_collects_garbage_once_a_frame() {
    let errors = limited(4, || {
        let script = "var keep = []; for (var i = 0; i < 300000; i++) { keep.push({ a: i }); } \
             var big = document.createElement('canvas'); big.width = 4096; big.height = 2048; \
             requestAnimationFrame(function () { for (var i = 0; i < 2000; i++) { try { document.createElement('canvas'); } catch (e) {} } });";
        frames_of(&page(8, 8, script), 8, 8, 1).0
    });
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn a_conic_gradient_over_the_largest_canvas_is_refused() {
    let errors = limited(8, || {
        let script = "requestAnimationFrame(function () { c.width = 4096; c.height = 4096; \
             var g = ctx.createConicGradient(0, 0, 0); g.addColorStop(0, '#f00'); g.addColorStop(1, '#00f'); \
             ctx.fillStyle = g; ctx.fillRect(0, 0, 4096, 4096); });";
        frames_of(&page(8, 8, script), 8, 8, 1).0
    });
    assert_error(&errors, "conic gradient");
}

#[test]
fn a_gradient_of_very_many_stops_over_the_largest_canvas_is_refused() {
    for make in ["createLinearGradient(0, 0, 4096, 4096)", "createRadialGradient(0, 0, 0, 0, 0, 5000)"] {
        let errors = limited(10, move || {
            let script = format!(
                "requestAnimationFrame(function () {{ c.width = 4096; c.height = 4096; var g = ctx.{make}; \
                 for (var i = 0; i < 4000; i++) {{ g.addColorStop(i / 3999, '#f00'); }} ctx.fillStyle = g; ctx.fillRect(0, 0, 4096, 4096); }});"
            );
            frames_of(&page(8, 8, &script), 8, 8, 1).0
        });
        assert_error(&errors, "color stops");
    }
}

#[test]
fn a_shadow_of_a_gradient_shape_off_the_canvas_counts_toward_the_same_limit() {
    let errors = limited(10, || {
        let script = "requestAnimationFrame(function () { c.width = 4096; c.height = 4096; \
             var g = ctx.createLinearGradient(0, 0, 4096, 4096); for (var i = 0; i < 4000; i++) { g.addColorStop(i / 3999, '#f00'); } \
             ctx.fillStyle = g; ctx.shadowColor = '#000'; ctx.shadowOffsetX = 5000; ctx.fillRect(-4000, 0, 2000, 2000); });";
        frames_of(&page(8, 8, script), 8, 8, 1).0
    });
    assert_error(&errors, "color stops");
}

#[test]
fn a_canvas_kept_by_its_context_alone_still_counts_its_pixels() {
    let errors = limited(10, || {
        let script = "var keep = []; requestAnimationFrame(function () { for (var n = 0; n < 40; n++) { \
             var o = document.createElement('canvas'); o.width = 1024; o.height = 1024; keep.push(o.getContext('2d')); \
             delete o.__canvasData; o.__canvasData = null; } });";
        frames_of(&page(8, 8, script), 8, 8, 1).0
    });
    assert_error(&errors, "offscreen canvas limit");
}

#[test]
fn a_canvas_that_fails_to_be_wired_gives_its_pixels_back_once() {
    let errors = limited(10, || {
        let script = "var keep = []; var wire = window.__wireCanvas || __wireCanvas; requestAnimationFrame(function () { \
             for (var n = 0; n < 7; n++) { var o = document.createElement('canvas'); o.width = 1024; o.height = 1024; keep.push(o); } \
             __wireCanvas = function () { throw new Error('no'); }; \
             for (var i = 0; i < 50; i++) { try { document.createElement('canvas'); } catch (e) {} } \
             __wireCanvas = wire; \
             var made = 0; try { for (; made < 3; made++) { var p = document.createElement('canvas'); p.width = 1024; p.height = 1024; keep.push(p); } } catch (e) {} \
             if (made !== 1) { throw new Error('room for ' + made + ' more, not 1'); } });";
        frames_of(&page(8, 8, script), 8, 8, 1).0
    });
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn an_ordinary_gradient_over_a_large_canvas_is_still_painted() {
    let (errors, canvas) = limited(10, || {
        let script = "var g = ctx.createLinearGradient(0, 0, 2048, 0); \
             for (var i = 0; i < 12; i++) { g.addColorStop(i / 11, '#0f0'); } ctx.fillStyle = g; ctx.fillRect(0, 0, 2048, 2048);";
        frames_of(&page(2048, 2048, script), 64, 64, 1)
    });
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(pixel(&canvas, 32, 32), [0, 255, 0]);
}

#[test]
fn a_stroke_of_very_many_dashes_is_refused_before_it_is_dashed() {
    let (errors, canvas) = limited(8, || {
        let script = "ctx.strokeStyle = '#f00'; ctx.lineWidth = 100; ctx.setLineDash([1, 1]); ctx.beginPath(); ctx.moveTo(0, 100); \
             for (var i = 0; i < 100; i++) { ctx.lineTo(i % 2 ? 0 : 2000, 100 + (i % 7) * 0.1); } \
             requestAnimationFrame(function () { ctx.stroke(); });";
        frames_of(&page(2000, 200, script), 2000, 200, 1)
    });
    assert_error(&errors, "dashes");
    assert_eq!(pixel(&canvas, 1000, 100), [0, 0, 0], "nothing was drawn");
}

#[test]
fn an_ordinary_dashed_line_is_still_drawn() {
    let (errors, canvas) = limited(5, || {
        let script = "ctx.strokeStyle = '#f00'; ctx.lineWidth = 4; ctx.setLineDash([10, 10]); ctx.beginPath(); \
             ctx.moveTo(0, 50); ctx.lineTo(320, 50); ctx.stroke();";
        frames_of(&page(320, 200, script), 320, 200, 1)
    });
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(pixel(&canvas, 5, 50), [255, 0, 0]);
    assert_eq!(pixel(&canvas, 15, 50), [0, 0, 0]);
}

#[test]
fn a_shadow_placed_out_of_reach_is_left_out_and_the_drawing_goes_on() {
    for offset in ["-1e30", "1e30", "-3e9"] {
        let (errors, canvas) = limited(5, move || {
            let script = format!(
                "requestAnimationFrame(function () {{ ctx.shadowColor = 'red'; ctx.shadowBlur = 10; \
                 ctx.shadowOffsetX = {offset}; ctx.shadowOffsetY = {offset}; ctx.fillStyle = '#fff'; ctx.fillRect(0, 0, 10, 10); \
                 ctx.fillStyle = '#0f0'; ctx.fillRect(20, 20, 10, 10); }});"
            );
            frames_of(&page(64, 64, &script), 64, 64, 1)
        });
        assert!(errors.is_empty(), "{offset}: {errors:?}");
        assert_eq!(pixel(&canvas, 25, 25), [0, 255, 0], "{offset}");
    }
}

#[test]
fn a_color_text_of_millions_of_parts_is_not_a_color() {
    let (errors, canvas) = limited(5, || {
        let script = "ctx.fillStyle = '#0f0'; ctx.fillStyle = 'rgb(' + ' '.repeat(300) + '255, 0, 0)'; ctx.fillRect(0, 0, 8, 8);";
        frames_of(&page(8, 8, script), 8, 8, 1)
    });
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(pixel(&canvas, 4, 4), [0, 255, 0], "the color before it stays");
}

#[test]
fn callbacks_written_straight_into_the_queues_run_no_more_than_the_cap() {
    let (errors, canvas) = limited(5, || {
        // `seen` asks for its own next frame from the first queued callback, so it runs after
        // one whole frame of the stuffed queues.
        let script = "var timers = 0, ticks = 0, drawn = 0; \
             function seen() { ctx.fillStyle = (timers <= 128 && ticks <= 128 && drawn <= 64) ? '#0f0' : '#00f'; ctx.fillRect(0, 0, 8, 8); } \
             requestAnimationFrame(function () { requestAnimationFrame(seen); }); \
             for (var i = 0; i < 5000; i++) { \
               window.__timeouts.push([i, 0, function () { timers++; }]); \
               window.__intervals.push([i, 0, 100000, function () { ticks++; }]); \
               window.__rafCbs.push([1000 + i, function () { drawn++; }]); }";
        frames_of(&page(8, 8, script), 8, 8, 2)
    });
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(pixel(&canvas, 4, 4), [0, 255, 0]);
}
