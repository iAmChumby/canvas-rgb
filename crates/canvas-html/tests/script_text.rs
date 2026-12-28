//! #1150: every error text that leaves a script is cut to a fixed length.

use canvas_html::HtmlEffect;
use canvas_proto::{AudioSpectrum, Canvas, Effect, Inputs, Props};

/// The cut length (`MAX_MESSAGE`), with room for the prefixes the runtime adds.
const CAP: usize = 4096 + 64;
const HUGE: &str = "'x'.repeat(1000000)";

fn page(script: &str) -> String {
    format!(r#"<canvas id="c" width="8" height="8"></canvas><script>{script}</script>"#)
}

fn load_error(script: &str) -> String {
    match HtmlEffect::from_source_seeded("t", &page(script), &Props::new(), 1) {
        Ok(_) => panic!("{script}: loaded"),
        Err(e) => e.to_string(),
    }
}

fn frame_errors(script: &str, inputs: &Inputs) -> Vec<String> {
    let mut effect = HtmlEffect::from_source_seeded("t", &page(script), &Props::new(), 1)
        .unwrap_or_else(|e| panic!("{script}: {e}"))
        .tile_mode();
    let mut canvas = Canvas::new(8, 8);
    for _ in 0..3 {
        effect.update(1.0 / 60.0, &mut canvas, inputs);
    }
    effect.errors().to_vec()
}

fn assert_cut(what: &str, message: &str) {
    assert!(message.len() <= CAP, "{what}: {} bytes", message.len());
    assert!(message.contains("xxxx"), "{what}: the message is gone");
}

fn assert_frames_cut(script: &str, inputs: &Inputs) {
    let errors = frame_errors(script, inputs);
    assert!(!errors.is_empty(), "{script}: no error");
    for message in &errors {
        assert_cut(script, message);
    }
}

#[test]
fn a_load_error_is_cut() {
    assert_cut("script", &load_error(&format!("throw {HUGE};")));
    assert_cut("Error", &load_error(&format!("throw new Error({HUGE});")));
    assert_cut("second script", &load_error(&format!("</script><script>throw {HUGE};")));
}

#[test]
fn a_load_handler_error_is_cut() {
    for script in [
        format!("window.onload = function () {{ throw {HUGE}; }};"),
        format!("window.addEventListener('load', function () {{ throw {HUGE}; }});"),
        format!("document.addEventListener('DOMContentLoaded', function () {{ throw new Error({HUGE}); }});"),
        format!("function onReady() {{ throw {HUGE}; }}"),
        format!("window.onload = function () {{ throw {{ toString: function () {{ return {HUGE}; }} }}; }};"),
    ] {
        assert_cut(&script, &load_error(&script));
    }
}

#[test]
fn a_timer_error_is_cut() {
    assert_frames_cut(&format!("setTimeout(function () {{ throw {HUGE}; }}, 0);"), &Inputs::default());
    assert_frames_cut(&format!("setInterval(function () {{ throw new Error({HUGE}); }}, 16);"), &Inputs::default());
}

#[test]
fn a_frame_error_is_cut() {
    assert_frames_cut(&format!("requestAnimationFrame(function () {{ throw {HUGE}; }});"), &Inputs::default());
}

/// An object with its own `toString` gets no text of its own into a frame error.
#[test]
fn a_thrown_object_is_cut() {
    let script = format!(
        "requestAnimationFrame(function () {{ throw {{ toString: function () {{ return {HUGE}; }} }}; }});"
    );
    let errors = frame_errors(&script, &Inputs::default());
    assert!(!errors.is_empty());
    assert!(errors.iter().all(|m| m.len() <= CAP));
}

#[test]
fn an_error_while_sound_plays_is_cut() {
    let script = format!("requestAnimationFrame(function () {{ throw new Error(engine.audio.level + {HUGE}); }});");
    let inputs = Inputs {
        audio: Some(std::sync::Arc::new(AudioSpectrum { centers_hz: vec![100.0], magnitudes: vec![1.0] })),
        ..Inputs::default()
    };
    assert_frames_cut(&script, &inputs);
}
