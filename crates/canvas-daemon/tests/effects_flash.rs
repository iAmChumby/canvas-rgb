//! The flashing warning of `effects check` (#1182): quiet for every effect in the repository,
//! said for a strobe.

use std::path::Path;

fn warns(source: &str) -> bool {
    canvas_daemon::cli::check_source(source, None)
        .expect("the effect checks")
        .warnings
        .iter()
        .any(|w| w.contains("flashes quickly"))
}

#[test]
fn a_strobe_is_warned_about() {
    let strobe = "<head><title>Strobe</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar ctx = document.getElementById('c').getContext('2d');\nvar n = 0;\nfunction draw() {\n  ctx.fillStyle = (n++ % 10) < 5 ? '#ffffff' : '#000000';\n  ctx.fillRect(0, 0, 320, 200);\n  requestAnimationFrame(draw);\n}\nrequestAnimationFrame(draw);\n</script>";
    assert!(warns(strobe));
}

#[test]
fn no_effect_in_the_repository_is_warned_about() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut checked = 0;
    for folder in [
        "crates/canvas-daemon/stock-effects",
        "crates/canvas-html/tests/fixtures",
        "app/web/src/views/effects/starters",
    ] {
        for entry in std::fs::read_dir(repo.join(folder)).expect(folder) {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|e| e == "html") {
                let source = std::fs::read_to_string(&path).expect("read the effect");
                assert!(!warns(&source), "{} is warned about", path.display());
                checked += 1;
            }
        }
    }
    assert!(checked >= 9, "only {checked} effects");
}
