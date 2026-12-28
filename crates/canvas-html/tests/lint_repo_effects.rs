//! Ensures every real HTML effect shipped or tested in the repository passes the static
//! import scanner with zero findings (#1182).

use std::path::Path;

#[test]
fn stock_sample_and_repo_effects_have_no_lint_findings() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = manifest.parent().and_then(Path::parent).expect("repo root");

    let mut checked = 0usize;

    // 1. All stock effects.
    let stock_dir = repo.join("crates/canvas-daemon/stock-effects");
    for entry in std::fs::read_dir(&stock_dir).expect("read stock-effects") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|s| s.to_str()) == Some("html") {
            let html = std::fs::read_to_string(&path).expect("read stock html");
            let report = canvas_html::lint::inspect(&html);
            assert!(
                report.findings.is_empty(),
                "{} produced findings: {:?}",
                path.display(),
                report.findings
            );
            checked += 1;
        }
    }

    // 2. All fixture HTML effects in canvas-html.
    let fixtures_dir = manifest.join("tests/fixtures");
    for entry in std::fs::read_dir(&fixtures_dir).expect("read fixtures") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|s| s.to_str()) == Some("html") {
            let html = std::fs::read_to_string(&path).expect("read fixture html");
            let report = canvas_html::lint::inspect(&html);
            assert!(
                report.findings.is_empty(),
                "{} produced findings: {:?}",
                path.display(),
                report.findings
            );
            checked += 1;
        }
    }

    // The starting points of the editor.
    let starters = repo.join("app/web/src/views/effects/starters");
    for entry in std::fs::read_dir(&starters).expect("read starters") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|s| s.to_str()) == Some("html") {
            let html = std::fs::read_to_string(&path).expect("read starter html");
            let report = canvas_html::lint::inspect(&html);
            assert!(
                report.findings.is_empty(),
                "{} produced findings: {:?}",
                path.display(),
                report.findings
            );
            checked += 1;
        }
    }

    // 3. The complete sample effect documented in docs/effects.md.
    let effects_doc = std::fs::read_to_string(repo.join("docs/effects.md")).expect("read docs/effects.md");
    let section = effects_doc
        .split("## A complete example")
        .nth(1)
        .expect("complete example section");
    let start = section.find("```html").expect("html code fence") + "```html".len();
    let rest = &section[start..];
    let end = rest.find("```").expect("closing fence");
    let sample = rest[..end].trim();
    let report = canvas_html::lint::inspect(sample);
    assert!(
        report.findings.is_empty(),
        "docs/effects.md sample effect produced findings: {:?}",
        report.findings
    );
    checked += 1;

    // 4. The blank starter effect in app/web/src/views/effects/blankEffect.ts.
    let blank_ts = std::fs::read_to_string(repo.join("app/web/src/views/effects/blankEffect.ts"))
        .expect("read blankEffect.ts");
    let marker = "export const BLANK_EFFECT = `";
    let b_start = blank_ts.find(marker).expect("BLANK_EFFECT") + marker.len();
    let b_rest = &blank_ts[b_start..];
    let b_end = b_rest.find("`;").expect("closing backtick");
    let blank = &b_rest[..b_end];
    let report = canvas_html::lint::inspect(blank);
    assert!(
        report.findings.is_empty(),
        "BLANK_EFFECT produced findings: {:?}",
        report.findings
    );
    checked += 1;

    assert!(checked >= 7, "expected at least 7 repo effects checked, got {checked}");
}
