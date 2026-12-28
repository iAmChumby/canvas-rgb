//! End-to-end tests for `canvas-rgb effects check` (#1154).
//!
//! Runs the built `canvas-rgb-cli` binary with no daemon involved and checks the exit code,
//! stdout/stderr wording, and `--json` fields that a person or script actually sees.

use canvas_proto::Effect;
use std::path::PathBuf;
use std::process::Command;

struct TempHtml {
    path: PathBuf,
}

impl TempHtml {
    fn new(name: &str, contents: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-check-cli-{}-{name}-{nanos}.html",
            std::process::id()
        ));
        std::fs::write(&path, contents).expect("write temp html");
        Self { path }
    }

    fn path(&self) -> &str {
        self.path.to_str().expect("utf8 path")
    }
}

impl Drop for TempHtml {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn run_check(args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_canvas-rgb-cli"))
        .args(["effects", "check"])
        .args(args)
        .output()
        .expect("run canvas-rgb-cli");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn assert_no_internal_tile_jargon(text: &str) {
    let lower = text.to_ascii_lowercase();
    for word in ["recipe", "bar", "seam", "dark_on_purpose", "loop_jump_on_purpose"] {
        assert!(!lower.contains(word), "found forbidden word {word:?} in:\n{text}");
    }
}

const SOLID_BLUE: &str = r##"<head><title>Solid Blue</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {
    ctx.fillStyle = "#3366ff";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const BREATHING_BLUE: &str = r##"<head><title>Breathing Blue</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var t = 0;
  function draw() {
    t++;
    var v = Math.round(90 + 70 * Math.sin(t * Math.PI * 2 / 60));
    ctx.fillStyle = "rgb(20, 80, " + v + ")";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const DARK_PULSE: &str = r##"<head><title>Dark Pulse</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var t = 0;
  function draw() {
    t++;
    var v = 4 + (t % 6);
    ctx.fillStyle = "rgb(" + v + "," + v + "," + v + ")";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const ALWAYS_BLACK: &str = r##"<head><title>Always Black</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {
    ctx.fillStyle = "#000000";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const SCRIPT_ERROR: &str = r##"<head><title>Script Error</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {
    ctx.fillStyle = "#3366ff";
    ctx.fillRect(0, 0, 320, 200);
    noSuchFunction();
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const BAD_THUMB_TAG: &str = r##"<head>
  <title>Bad Thumb Tag</title>
  <meta thumbnail warm_up="0" loop="1s" />
</head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var t = 0;
  function draw() {
    t++;
    var v = Math.round(170 + 60 * Math.sin(t * Math.PI * 2 / 60));
    var g = ctx.createLinearGradient(0, 0, 320, 0);
    g.addColorStop(0, "rgb(" + v + "," + (255 - v) + ",200)");
    g.addColorStop(1, "rgb(100,180,220)");
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

#[test]
fn solid_color_passes_with_plain_notes_and_strict_fails() {
    let file = TempHtml::new("solid", SOLID_BLUE);
    let (code, stdout, stderr) = run_check(&[file.path()]);
    assert_eq!(code, Some(0), "solid color must exit 0\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(!stderr.contains("likely broken"), "stderr:\n{stderr}");
    assert!(stdout.contains("note "), "expected note lines:\n{stdout}");
    assert!(!stdout.contains("problem "), "unexpected problem lines:\n{stdout}");
    assert_no_internal_tile_jargon(&stdout);

    let (strict_code, strict_out, strict_err) = run_check(&["--strict", file.path()]);
    assert_eq!(strict_code, Some(1), "strict mode must exit 1 for solid color\nstdout:\n{strict_out}");
    assert!(strict_err.contains("likely broken"), "strict stderr:\n{strict_err}");
}

#[test]
fn breathing_effect_passes_with_plain_notes_and_strict_fails() {
    let file = TempHtml::new("breathing", BREATHING_BLUE);
    let (code, stdout, stderr) = run_check(&[file.path()]);
    assert_eq!(code, Some(0), "breathing effect must exit 0\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(!stderr.contains("likely broken"), "stderr:\n{stderr}");
    assert!(!stdout.contains("problem "), "unexpected problem lines:\n{stdout}");
    assert_no_internal_tile_jargon(&stdout);

    let (strict_code, strict_out, strict_err) = run_check(&["--strict", file.path()]);
    assert_eq!(strict_code, Some(1), "strict mode must exit 1 for flat breathing\nstdout:\n{strict_out}");
    assert!(strict_err.contains("likely broken"), "strict stderr:\n{strict_err}");
}

#[test]
fn dark_effect_passes_with_plain_library_note_and_strict_fails() {
    let file = TempHtml::new("dark", DARK_PULSE);
    let (code, stdout, stderr) = run_check(&[file.path()]);
    assert_eq!(code, Some(0), "dark effect must exit 0\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(!stderr.contains("likely broken"), "stderr:\n{stderr}");
    assert!(
        stdout.contains("note") && stdout.contains("The picture in the library is dark:"),
        "expected plain dark library note:\n{stdout}"
    );
    assert_no_internal_tile_jargon(&stdout);

    let (strict_code, strict_out, strict_err) = run_check(&["--strict", file.path()]);
    assert_eq!(strict_code, Some(1), "strict mode must exit 1 for dark effect\nstdout:\n{strict_out}");
    assert!(strict_err.contains("likely broken"), "strict stderr:\n{strict_err}");
}

#[test]
fn fully_black_effect_fails_as_likely_broken() {
    let file = TempHtml::new("black", ALWAYS_BLACK);
    let (code, stdout, stderr) = run_check(&["--json", file.path()]);
    assert_eq!(code, Some(1), "fully black effect must exit 1\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stderr.contains("likely broken"), "stderr:\n{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    assert_eq!(json["black"], true);
    let problems = json["problems"].as_array().expect("problems array");
    assert!(
        problems.iter().any(|p| p.as_str().unwrap_or("").contains("black")),
        "expected black problem in {problems:?}"
    );
}

#[test]
fn script_error_fails_as_likely_broken() {
    let file = TempHtml::new("err", SCRIPT_ERROR);
    let (code, stdout, stderr) = run_check(&["--json", file.path()]);
    assert_eq!(code, Some(1), "script error must exit 1\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stderr.contains("likely broken"), "stderr:\n{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    assert!(!json["problems"].as_array().expect("problems").is_empty());
}

#[test]
fn bad_thumbnail_tag_is_note_by_default_and_problem_in_strict() {
    let file = TempHtml::new("bad-thumb", BAD_THUMB_TAG);
    let (code, stdout, stderr) = run_check(&["--json", file.path()]);
    assert_eq!(code, Some(0), "bad thumbnail tag must exit 0 by default\nstdout:\n{stdout}\nstderr:\n{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    assert!(json["problems"].as_array().expect("problems").is_empty());
    let notes = json["notes"].as_array().expect("notes array");
    assert!(
        notes.iter().any(|n| n.as_str().unwrap_or("").contains("<meta thumbnail>")),
        "expected thumbnail tag note in {notes:?}"
    );

    let (strict_code, strict_out, _) = run_check(&["--json", "--strict", file.path()]);
    assert_eq!(strict_code, Some(1), "strict mode must exit 1 for bad thumbnail tag\nstdout:\n{strict_out}");
    let strict_json: serde_json::Value = serde_json::from_str(&strict_out).expect("valid json");
    assert!(
        strict_json["problems"]
            .as_array()
            .expect("problems")
            .iter()
            .any(|p| p.as_str().unwrap_or("").contains("<meta thumbnail>")),
        "expected thumbnail tag problem in {strict_json:?}"
    );
}

#[test]
fn json_keeps_existing_fields_and_separates_problems_and_notes() {
    let file = TempHtml::new("json-shape", SOLID_BLUE);
    let (code, stdout, stderr) = run_check(&["--json", file.path()]);
    assert_eq!(code, Some(0), "stdout:\n{stdout}\nstderr:\n{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    for key in [
        "name",
        "description",
        "properties",
        "frames",
        "mean_frame_ms",
        "max_frame_ms",
        "moves",
        "flat",
        "black",
        "png",
        "tile",
        "errors",
        "warnings",
        "diagnostics",
        "problems",
        "notes",
    ] {
        assert!(json.get(key).is_some(), "missing json key {key:?} in {json}");
    }
    assert_eq!(json["moves"], false);
    assert_eq!(json["flat"], true);
    assert_eq!(json["black"], false);
    assert!(json["problems"].as_array().expect("problems").is_empty());
    assert!(!json["notes"].as_array().expect("notes").is_empty());
}

const SOUND_ONLY_WHEN_LOUD: &str = r##"<head><title>Sound Only</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {
    var f = engine.audio.freq[0];
    ctx.fillStyle = f > 0 ? "rgb(" + Math.min(255, Math.round(f * 2.5)) + ", 80, 180)" : "#000000";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const SOUND_THROWS_ON_REAL_FREQ: &str = r##"<head><title>Sound Crash</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {
    if (engine.audio.freq[0] > 0) {
      throw new Error("boom on real freq");
    }
    ctx.fillStyle = "#3366ff";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

const SOUND_ALWAYS_BLACK: &str = r##"<head><title>Sound Black</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {
    var _unused = engine.audio.freq[0];
    ctx.fillStyle = "#000000";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

#[test]
fn sound_effect_black_in_silence_passes_with_synthetic_sound() {
    let file = TempHtml::new("sound-ok", SOUND_ONLY_WHEN_LOUD);
    let (code, stdout, stderr) = run_check(&[file.path()]);
    assert_eq!(code, Some(0), "sound effect must exit 0\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(!stderr.contains("likely broken"), "stderr:\n{stderr}");
    assert!(stdout.contains("made-up"), "text output must say made-up sound:\n{stdout}");

    let (jcode, jout, jerr) = run_check(&["--json", file.path()]);
    assert_eq!(jcode, Some(0), "stdout:\n{jout}\nstderr:\n{jerr}");
    let json: serde_json::Value = serde_json::from_str(&jout).expect("valid json");
    assert_eq!(json["black"], false);
    assert_eq!(json["moves"], true);
    assert!(json["problems"].as_array().expect("problems").is_empty());
}

#[test]
fn sound_effect_that_throws_on_real_freq_fails() {
    let file = TempHtml::new("sound-crash", SOUND_THROWS_ON_REAL_FREQ);
    let (code, stdout, stderr) = run_check(&["--json", file.path()]);
    assert_eq!(code, Some(1), "sound crash must exit 1\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stderr.contains("likely broken"), "stderr:\n{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    let errs = json["errors"].as_array().expect("errors");
    assert!(
        errs.iter().any(|e| e.as_str().unwrap_or("").contains("boom on real freq")),
        "expected sound error in {errs:?}"
    );
}

#[test]
fn sound_effect_black_even_with_made_up_sound_fails() {
    let file = TempHtml::new("sound-black", SOUND_ALWAYS_BLACK);
    let (code, stdout, stderr) = run_check(&["--json", file.path()]);
    assert_eq!(code, Some(1), "always-black sound effect must exit 1\nstdout:\n{stdout}\nstderr:\n{stderr}");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
    assert_eq!(json["black"], true);
}

#[test]
fn non_sound_effect_renders_byte_for_byte_identically() {
    let source = BREATHING_BLUE;
    let out = std::env::temp_dir().join(format!("canvas-rgb-check-nosound-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let report = canvas_daemon::cli::check_source(source, Some(out.to_str().unwrap())).expect("check_source");
    let got_png = std::fs::read(&out).expect("png");
    let _ = std::fs::remove_file(&out);

    // Reference: direct HtmlEffect render with Inputs::default() on frame 60.
    let mut effect = canvas_html::HtmlEffect::from_source("check", source, &canvas_proto::props::Props::new())
        .expect("build");
    let schema = effect.schema();
    assert!(!schema.needs.audio);
    effect.init(&schema.defaults());
    let mut canvas = canvas_proto::Canvas::new(320, 200);
    let inputs = canvas_proto::Inputs::default();
    for frame in 0..=60 {
        effect.update(1.0 / 60.0, &mut canvas, &inputs);
        if frame == 60 {
            let mut rgb = Vec::with_capacity(320 * 200 * 3);
            for pixel in &canvas.pixels {
                for value in pixel {
                    rgb.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            }
            let ref_path = std::env::temp_dir().join(format!("canvas-rgb-check-nosound-ref-{}.png", std::process::id()));
            let file = std::fs::File::create(&ref_path).expect("create ref");
            let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 320, 200);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("hdr");
            writer.write_image_data(&rgb).expect("img");
            drop(writer);
            let ref_png = std::fs::read(&ref_path).expect("read ref");
            let _ = std::fs::remove_file(&ref_path);
            assert_eq!(got_png, ref_png, "non-sound effect PNG drifted");
            assert!(report.moves);
        }
    }
}

/// #1150: control characters in an effect file never reach the terminal.
#[test]
fn text_from_the_file_is_printed_without_control_characters() {
    let file = TempHtml::new(
        "controls",
        "<head><title>Red\u{1b}]0;owned\u{7}\nproblem     fake</title>\
         <meta name=\"description\" content=\"a\u{1b}[2Jb\">\
         <meta property=\"k\" label=\"l\u{9b}31m\" type=\"number\" min=\"5\" max=\"1\"></head>\
         <body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\
         <script>requestAnimationFrame(function () { throw 'x\\u001b[31m\\rhidden'; });</script>",
    );
    for args in [vec![file.path()], vec![file.path(), "--strict"], vec![file.path(), "--json"]] {
        let (_, stdout, stderr) = run_check(&args);
        let text = format!("{stdout}{stderr}").replace("\r\n", "\n");
        let bad: Vec<char> = text.chars().filter(|c| c.is_control() && !matches!(c, '\n' | '\t')).collect();
        assert!(bad.is_empty(), "{args:?}: {bad:?} in {text:?}");
        assert!(!text.lines().any(|line| line.starts_with("problem     fake")), "{text}");
    }
}

/// #1182: `--strict` shows everything the default shows. The picture has a second color, because
/// a picture of one color is said in other words by `--strict`.
#[test]
fn strict_shows_everything_the_default_shows() {
    let file = TempHtml::new(
        "strict-more",
        "<head><title>Strobe</title></head><body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\
         <script>var ctx = document.getElementById('c').getContext('2d'); var n = 0;\n\
         if (n) { new WebSocket('a'); }\n\
         function draw() { ctx.fillStyle = (n++ % 10) < 5 ? '#ffffff' : '#000000'; ctx.fillRect(0, 0, 320, 200);\
         ctx.fillStyle = '#0000ff'; ctx.fillRect(0, 0, 160, 50);\
         requestAnimationFrame(draw); } requestAnimationFrame(draw);</script>",
    );
    let (_, plain, _) = run_check(&[file.path()]);
    let (_, strict, _) = run_check(&["--strict", file.path()]);
    let said: Vec<&str> = plain
        .lines()
        .filter_map(|l| l.strip_prefix("note        ").or_else(|| l.strip_prefix("problem     ")))
        .collect();
    assert!(said.iter().any(|l| l.contains("flashes quickly")), "{plain}");
    assert!(said.iter().any(|l| l.contains("WebSocket")), "{plain}");
    for line in said {
        assert!(strict.contains(line.trim_start_matches("tile: ")), "--strict lost {line:?}:\n{strict}");
    }
}

/// #1182: every word of the file is cut and cleaned, in the text and in `--json`, and one
/// warning is listed once.
#[test]
fn every_word_of_the_file_is_cut_and_one_warning_is_listed_once() {
    let long = "x".repeat(4000);
    let hidden = '\u{202e}';
    let file = TempHtml::new(
        "long-words",
        &format!(
            "<head><title>T{long}</title><meta name=\"description\" content=\"d{long}\">\
             <meta property=\"k{long}\" type=\"number\" min=\"inf\">\
             <meta property=\"q{long}\" type=\"nope\">\
             <meta property=\"s\" label=\"s\" type=\"textfield\" default=\"v{hidden}{long}\">\
             <meta thumbnail dark_on_purpose=\"r{long}\" loop_jump_on_purpose=\"j{long}\"></head>\
             <body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body><script></script>"
        ),
    );
    for args in [vec![], vec!["--strict"], vec!["--json"], vec!["--strict", "--json"]] {
        let mut all = args.clone();
        all.push(file.path());
        let (_, stdout, stderr) = run_check(&all);
        let out = format!("{stdout}{stderr}");
        assert!(!out.contains(&"x".repeat(200)), "{args:?} shows a long word uncut:\n{out}");
        assert!(!out.contains('\u{202e}'), "{args:?}: {out}");
        if args.contains(&"--json") {
            let json: serde_json::Value = serde_json::from_str(&stdout).expect("valid json");
            let said: Vec<&str> = ["problems", "notes"]
                .iter()
                .flat_map(|k| json[*k].as_array().expect("a list"))
                .filter_map(|v| v.as_str())
                .filter(|v| v.contains("<meta property=\"k"))
                .collect();
            assert_eq!(said.len(), 1, "{args:?}: {said:?}");
        } else {
            let listed = stdout.lines().filter(|l| l.contains("<meta property=\"k")).count();
            assert_eq!(listed, 1, "{args:?}:\n{stdout}");
        }
    }
}
