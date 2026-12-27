//! Verifies every editable HTML starter template (#1161) parses cleanly, moves, is not flat or
//! black, produces no warnings, avoids ctx.rotate/scale/translate, and handles silence for audio.

use canvas_daemon::cli::{check_source, CHECK_FRAMES, CHECK_HEIGHT, CHECK_WIDTH};
use canvas_proto::props::Props;
use canvas_proto::traits::Effect;
use canvas_proto::{Canvas, Inputs};

const STARTERS: &[(&str, &str)] = &[
    (
        "gradient.html",
        include_str!("../../../app/web/src/views/effects/starters/gradient.html"),
    ),
    (
        "particles.html",
        include_str!("../../../app/web/src/views/effects/starters/particles.html"),
    ),
    (
        "fire.html",
        include_str!("../../../app/web/src/views/effects/starters/fire.html"),
    ),
    (
        "sound-reactive.html",
        include_str!("../../../app/web/src/views/effects/starters/sound-reactive.html"),
    ),
];

fn frame_hash(canvas: &Canvas) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for pixel in &canvas.pixels {
        for value in pixel {
            hash ^= (value.clamp(0.0, 1.0) * 255.0).round() as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn is_all_black(canvas: &Canvas) -> bool {
    canvas
        .pixels
        .iter()
        .all(|p| p.iter().all(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8 == 0))
}

fn is_flat(canvas: &Canvas) -> bool {
    let Some(first) = canvas.pixels.first() else {
        return true;
    };
    let ref_rgb = first.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    canvas
        .pixels
        .iter()
        .all(|p| p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8) == ref_rgb)
}

#[test]
fn starter_templates_pass_check_with_no_errors_warnings_or_transforms() {
    for (name, source) in STARTERS {
        // Fire paints 72 glows a frame: over the 100 ms limit in a debug build, about 7 ms in a
        // release one. `tile_quality.rs` checks it there, with the other heavy effects.
        if cfg!(debug_assertions) && *name == "fire.html" {
            continue;
        }
        assert!(
            source.contains("SPDX-License-Identifier: Apache-2.0"),
            "{name} must carry Apache-2.0 header"
        );
        for banned in ["ctx.rotate(", "ctx.scale(", "ctx.translate("] {
            assert!(
                !source.contains(banned),
                "{name} must not call {banned} before #1160 lands"
            );
        }
        let report = check_source(source, None).unwrap_or_else(|e| panic!("{name} failed to check: {e}"));
        assert!(
            report.errors.is_empty(),
            "{name} reported script errors: {:?}",
            report.errors
        );
        assert!(
            report.warnings.is_empty(),
            "{name} reported warnings: {:?}",
            report.warnings
        );
        assert!(report.moves, "{name} did not move across {} frames", report.frames);
        assert!(!report.flat, "{name} rendered one flat color");
        assert!(!report.black, "{name} stayed fully black");
        if *name == "sound-reactive.html" {
            assert!(report.synthetic_audio, "{name} should be checked with made-up sound");
        }
    }
}

#[test]
fn sound_reactive_template_glows_and_moves_when_silent() {
    let (_, source) = STARTERS
        .iter()
        .find(|(name, _)| *name == "sound-reactive.html")
        .expect("sound-reactive.html exists");
    let mut effect =
        canvas_html::HtmlEffect::from_source("sound-silent", source, &Props::new()).expect("loads");
    let schema = effect.schema();
    assert!(schema.needs.audio, "sound-reactive.html must declare or use audio");
    assert!(effect.warnings().is_empty(), "warnings: {:?}", effect.warnings());
    Effect::init(&mut effect, &schema.defaults());

    let mut canvas = Canvas::new(CHECK_WIDTH, CHECK_HEIGHT);
    let silent = Inputs::default();
    assert!(silent.audio.is_none());

    let mut hashes = Vec::with_capacity(CHECK_FRAMES as usize);
    let mut all_black = true;
    for _ in 0..CHECK_FRAMES {
        effect.update(1.0 / 60.0, &mut canvas, &silent);
        hashes.push(frame_hash(&canvas));
        if all_black && !is_all_black(&canvas) {
            all_black = false;
        }
    }
    assert!(effect.errors().is_empty(), "errors when silent: {:?}", effect.errors());
    assert!(!all_black, "sound-reactive.html must glow softly when silent");
    assert!(!is_flat(&canvas), "sound-reactive.html must not be flat when silent");
    assert!(
        hashes.iter().any(|h| *h != hashes[0]),
        "sound-reactive.html must breathe gently when silent"
    );
}
