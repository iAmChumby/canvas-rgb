//! Integration tests for #1153: SignalRGB-compatible `engine.audio` for HTML effects.

use canvas_html::HtmlEffect;
use canvas_proto::{AudioSpectrum, Canvas, Effect, Inputs, Props};
use std::sync::Arc;
use std::time::Instant;

const DT: f32 = 1.0 / 60.0;
const LUMEN: &str = include_str!("fixtures/lumen.html");
const GENERIC: &str = include_str!("fixtures/generic.html");

fn load(html: &str) -> HtmlEffect {
    HtmlEffect::from_source_seeded("sound-test", html, &Props::new(), 42)
        .unwrap_or_else(|e| panic!("effect should load, got: {e}"))
}

fn px(canvas: &Canvas, x: u32, y: u32) -> [u8; 3] {
    let p = canvas.pixels[(y * canvas.width + x) as usize];
    [
        (p[0] * 255.0).round() as u8,
        (p[1] * 255.0).round() as u8,
        (p[2] * 255.0).round() as u8,
    ]
}

fn band_centers_32() -> Vec<f32> {
    let lo = 30.0f32.ln();
    let hi = 16_000.0f32.ln();
    (0..32)
        .map(|i| (lo + (hi - lo) * i as f32 / 31.0).exp())
        .collect()
}

fn tone_spectrum_1khz() -> Arc<AudioSpectrum> {
    let centers = band_centers_32();
    let nearest = centers
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - 1000.0).abs().total_cmp(&(b.1 - 1000.0).abs()))
        .map(|(i, _)| i)
        .unwrap();
    let mut magnitudes = vec![0.0f32; 32];
    magnitudes[nearest] = 2.0 / 3.0; // -20 dBFS
    Arc::new(AudioSpectrum {
        centers_hz: centers,
        magnitudes,
    })
}

fn noise_spectrum() -> Arc<AudioSpectrum> {
    Arc::new(AudioSpectrum {
        centers_hz: band_centers_32(),
        magnitudes: vec![2.0 / 3.0; 32],
    })
}

fn non_finite_spectrum() -> Arc<AudioSpectrum> {
    let mut magnitudes = vec![0.0f32; 32];
    magnitudes[0] = f32::NAN;
    magnitudes[1] = f32::INFINITY;
    magnitudes[2] = f32::NEG_INFINITY;
    magnitudes[3] = -5.0;
    magnitudes[4] = 99.0;
    magnitudes[10] = 0.5;
    Arc::new(AudioSpectrum {
        centers_hz: band_centers_32(),
        magnitudes,
    })
}

fn run_one(effect: &mut HtmlEffect, inputs: &Inputs) -> Canvas {
    let mut canvas = Canvas::new(40, 20);
    effect.update(DT, &mut canvas, inputs);
    canvas
}

fn wrap(head_extra: &str, body_js: &str) -> String {
    format!(
        r##"<head><title>SoundTest</title>{head_extra}</head>
<body><canvas id="c" width="40" height="20"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  {body_js}
</script>"##
    )
}

#[test]
fn effect_referencing_engine_audio_sets_needs_audio() {
    let cases = [
        ("direct", "", "var v = engine.audio.freq[0];"),
        ("spaced", "", "var v = engine . audio . level;"),
        ("optional chain", "", "var v = engine?.audio?.density;"),
        ("window prefix", "", "var v = window.engine.audio.level;"),
        ("globalThis prefix", "", "var v = globalThis.engine.audio.freq;"),
        (
            "after division",
            "",
            "var a = 10, b = 2; var x = a / b; var v = engine.audio.level;",
        ),
        (
            "template expression",
            "",
            "var s = `level=${engine.audio.level}`;",
        ),
        (
            "after block comment",
            "",
            "var v = engine /* ok */ . audio.density;",
        ),
        (
            "meta opt-in",
            r#"<meta needs="audio" />"#,
            "ctx.fillRect(0, 0, 1, 1);",
        ),
        (
            "meta multi opt-in",
            r#"<meta needs="screen, AUDIO" />"#,
            "ctx.fillRect(0, 0, 1, 1);",
        ),
    ];
    for (name, head, js) in cases {
        let effect = load(&wrap(head, js));
        assert!(
            effect.schema().needs.audio,
            "case {name:?} should set needs.audio = true"
        );
    }
}

#[test]
fn effect_without_engine_audio_never_sets_needs_audio() {
    let lumen = load(LUMEN);
    assert!(!lumen.schema().needs.audio, "lumen does not use audio");

    let generic = load(GENERIC);
    assert!(!generic.schema().needs.audio, "generic does not use audio");

    let cases = [
        ("plain", "ctx.fillRect(0, 0, 1, 1);"),
        ("myengine", "var myengine = { audio: 1 }; var x = myengine.audio;"),
        ("audioLevel", "var engine = { audioLevel: 1 }; var x = engine.audioLevel;"),
        ("nested obj", "var foo = { engine: { audio: 1 } }; var x = foo.engine.audio;"),
        ("bare engine", "var x = engine;"),
        ("meta screen only", ""),
    ];
    for (name, js) in cases {
        let head = if name == "meta screen only" {
            r#"<meta needs="screen" />"#
        } else {
            ""
        };
        let effect = load(&wrap(head, js));
        assert!(
            !effect.schema().needs.audio,
            "case {name:?} must not set needs.audio"
        );
    }
}

#[test]
fn comment_string_template_and_regex_mentions_do_not_set_needs_audio() {
    let cases = [
        ("line comment", "", "// engine.audio.level\nctx.fillRect(0, 0, 1, 1);"),
        ("block comment", "", "/* engine.audio.freq */ ctx.fillRect(0, 0, 1, 1);"),
        ("double string", "", r#"var s = "engine.audio.level";"#),
        ("single string", "", "var s = 'engine.audio.freq';"),
        ("escaped quote", "", r#"var s = "a\" engine.audio.level";"#),
        ("template literal", "", "var s = `engine.audio.density`;"),
        ("regex literal", "", "var r = /engine.audio/;"),
        (
            "html comment meta",
            r#"<!-- <meta needs="audio" /> -->"#,
            "ctx.fillRect(0, 0, 1, 1);",
        ),
        (
            "html comment js",
            "<!-- engine.audio.level -->",
            "ctx.fillRect(0, 0, 1, 1);",
        ),
    ];
    for (name, head, js) in cases {
        let effect = load(&wrap(head, js));
        assert!(
            !effect.schema().needs.audio,
            "case {name:?} must not set needs.audio"
        );
    }
}

#[test]
fn missed_spellings_do_not_open_capture_and_see_silence() {
    let cases = [
        ("bracket double", r#"var a = engine["audio"];"#),
        ("bracket single", "var a = engine['audio'];"),
        ("destructure", "var { audio: a } = engine;"),
        ("alias", "var e = engine; var a = e.audio;"),
    ];
    let live = Inputs {
        time: 0.0,
        screen: None,
        audio: Some(tone_spectrum_1khz()),
    };
    for (name, bind) in cases {
        let html = wrap(
            "",
            &format!(
                r##"
  function draw() {{
    {bind}
    var ok = a && a.level === -100 && a.density === 0 && a.freq.length === 200;
    if (ok) {{
      for (var i = 0; i < 200; i++) {{
        if (a.freq[i] !== 0) {{ ok = false; break; }}
      }}
    }}
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 40, 20);
    window.requestAnimationFrame(draw);
  }}
  window.requestAnimationFrame(draw);
"##
            ),
        );
        let mut effect = load(&html);
        assert!(
            !effect.schema().needs.audio,
            "{name}: must not open audio capture"
        );
        let canvas = run_one(&mut effect, &live);
        assert!(effect.errors().is_empty(), "{name}: errors {:?}", effect.errors());
        assert_eq!(
            px(&canvas, 20, 10),
            [0, 255, 0],
            "{name}: missed spelling must see silence, never leak live audio"
        );
    }
}

#[test]
fn html_effect_receives_silence_when_no_audio_device() {
    let html = wrap(
        "",
        r##"
  function draw() {
    var a = engine.audio;
    var ok =
      Number.isFinite(a.level) && a.level === -100 &&
      Number.isFinite(a.density) && a.density === 0 &&
      a.freq.length === 200;
    if (ok) {
      for (var i = 0; i < 200; i++) {
        if (!Number.isFinite(a.freq[i]) || a.freq[i] !== 0) {
          ok = false;
          break;
        }
      }
    }
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 40, 20);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
"##,
    );
    let mut effect = load(&html);
    assert!(effect.schema().needs.audio);
    let canvas = run_one(&mut effect, &Inputs::default());
    assert!(effect.errors().is_empty(), "errors: {:?}", effect.errors());
    assert_eq!(px(&canvas, 20, 10), [0, 255, 0]);
}

#[test]
fn html_effect_reflects_live_spectrum() {
    let html = wrap(
        "",
        r#"
  function draw() {
    var a = engine.audio;
    var maxFreq = 0;
    for (var i = 0; i < a.freq.length; i++) {
      if (a.freq[i] > maxFreq) maxFreq = a.freq[i];
    }
    // Encode level (-100..0 -> 0..100), density (0..1 -> 0..255), maxFreq (0..100) into RGB.
    var r = Math.round(Math.max(0, Math.min(255, a.level + 100)));
    var g = Math.round(Math.max(0, Math.min(255, a.density * 255)));
    var b = Math.round(Math.max(0, Math.min(255, maxFreq)));
    ctx.fillStyle = "rgb(" + r + "," + g + "," + b + ")";
    ctx.fillRect(0, 0, 40, 20);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
"#,
    );
    let mut effect = load(&html);
    assert!(effect.schema().needs.audio);

    let tone_canvas = run_one(
        &mut effect,
        &Inputs {
            time: 0.0,
            screen: None,
            audio: Some(tone_spectrum_1khz()),
        },
    );
    let tone = px(&tone_canvas, 20, 10);
    assert!(tone[0] > 50, "tone level should be > -50 dB, got r={}", tone[0]);
    assert!(tone[2] >= 60, "tone peak freq should be >= 60, got b={}", tone[2]);

    let noise_canvas = run_one(
        &mut effect,
        &Inputs {
            time: DT as f64,
            screen: None,
            audio: Some(noise_spectrum()),
        },
    );
    let noise = px(&noise_canvas, 20, 10);
    assert!(
        noise[1] > tone[1],
        "white noise density ({}) must exceed pure tone density ({})",
        noise[1],
        tone[1]
    );

    // Dropping back to no audio returns to exact silence.
    let silent_canvas = run_one(
        &mut effect,
        &Inputs {
            time: (DT * 2.0) as f64,
            screen: None,
            audio: None,
        },
    );
    assert_eq!(px(&silent_canvas, 20, 10), [0, 0, 0], "silence must reset to -100, 0, 0");
    assert!(effect.errors().is_empty(), "errors: {:?}", effect.errors());
}

#[test]
fn freq_survives_int8array() {
    let html = wrap(
        "",
        r##"
  function draw() {
    var f = engine.audio.freq;
    var ok = f.length === 200;
    var int8 = new Int8Array(f);
    var maxAbs = 0;
    for (var i = 0; i < 200; i++) {
      var v = f[i];
      if (!Number.isInteger(v) || v < 0 || v > 100) { ok = false; }
      var a = Math.abs(int8[i]);
      if (a > maxAbs) maxAbs = a;
    }
    ctx.fillStyle = (ok && maxAbs >= 60) ? "rgb(0,255," + maxAbs + ")" : "#ff0000";
    ctx.fillRect(0, 0, 40, 20);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
"##,
    );
    let mut effect = load(&html);
    let canvas = run_one(
        &mut effect,
        &Inputs {
            time: 0.0,
            screen: None,
            audio: Some(tone_spectrum_1khz()),
        },
    );
    assert!(effect.errors().is_empty(), "errors: {:?}", effect.errors());
    let c = px(&canvas, 20, 10);
    assert_eq!(c[0], 0, "expected green/blue pass, got {c:?}");
    assert_eq!(c[1], 255, "expected green/blue pass, got {c:?}");
    assert!(c[2] >= 60, "Int8Array must keep peak >= 60, got {c:?}");
}

#[test]
fn non_finite_spectrum_values_never_reach_script() {
    let html = wrap(
        "",
        r##"
  function draw() {
    var a = engine.audio;
    var ok =
      Number.isFinite(a.level) && a.level >= -100 && a.level <= 0 &&
      Number.isFinite(a.density) && a.density >= 0 && a.density <= 1 &&
      a.freq.length === 200;
    if (ok) {
      for (var i = 0; i < 200; i++) {
        var v = a.freq[i];
        if (!Number.isFinite(v) || !Number.isInteger(v) || v < 0 || v > 100) {
          ok = false;
          break;
        }
      }
    }
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 40, 20);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
"##,
    );
    let mut effect = load(&html);
    let canvas = run_one(
        &mut effect,
        &Inputs {
            time: 0.0,
            screen: None,
            audio: Some(non_finite_spectrum()),
        },
    );
    assert!(effect.errors().is_empty(), "errors: {:?}", effect.errors());
    assert_eq!(px(&canvas, 20, 10), [0, 255, 0]);
}

#[test]
fn effect_cannot_change_numbers_for_another_effect_or_break_host() {
    let tamper_html = wrap(
        "",
        r##"
  var step = 0;
  function draw() {
    step++;
    if (step === 1) {
      engine.audio.freq[0] = 99;
      engine.audio.level = 123;
      engine.audio.density = 999;
    } else if (step === 2) {
      engine.audio.freq = [];
    } else if (step === 3) {
      engine.audio = null;
    } else {
      engine = 42;
    }
    ctx.fillStyle = "#0000ff";
    ctx.fillRect(0, 0, 40, 20);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
"##,
    );
    let reader_html = wrap(
        "",
        r##"
  function draw() {
    var a = engine.audio;
    var ok = a.freq[0] === 0 && a.level > -50 && a.level <= 0 && a.density < 0.5;
    ctx.fillStyle = ok ? "#00ff00" : "#ff0000";
    ctx.fillRect(0, 0, 40, 20);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
"##,
    );
    let mut tamper = load(&tamper_html);
    let mut reader = load(&reader_html);
    let inputs = Inputs {
        time: 0.0,
        screen: None,
        audio: Some(tone_spectrum_1khz()),
    };
    for _ in 0..5 {
        let mut c1 = Canvas::new(40, 20);
        let mut c2 = Canvas::new(40, 20);
        tamper.update(DT, &mut c1, &inputs);
        reader.update(DT, &mut c2, &inputs);
        assert_eq!(px(&c2, 20, 10), [0, 255, 0], "reader must stay isolated");
    }
    assert!(tamper.errors().is_empty(), "tampering broke host: {:?}", tamper.errors());
    assert!(reader.errors().is_empty(), "reader errors: {:?}", reader.errors());
}

#[test]
fn bench_effect_without_sound_320x200() {
    for (name, html) in [("lumen", LUMEN), ("generic", GENERIC)] {
        let mut effect = HtmlEffect::from_source_seeded(name, html, &Props::new(), 42).unwrap();
        let mut canvas = Canvas::new(320, 200);
        let inputs = Inputs::default();
        // Warm up.
        for _ in 0..20 {
            effect.update(DT, &mut canvas, &inputs);
        }
        let frames = 120usize;
        let start = Instant::now();
        for _ in 0..frames {
            effect.update(DT, &mut canvas, &inputs);
        }
        let elapsed = start.elapsed();
        let per_frame_ms = elapsed.as_secs_f64() * 1000.0 / frames as f64;
        println!("BENCH {name} 320x200: {per_frame_ms:.3} ms/frame ({frames} frames in {elapsed:?})");
        assert!(effect.errors().is_empty(), "{name}: {:?}", effect.errors());
    }
}
