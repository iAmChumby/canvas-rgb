//! #1150: an effect file whose script does not come back holds nothing up: its tile fails,
//! `effects check` answers, and after a restart it is not loaded again until it changes.
//!
//! Its own test binary: a thread left behind is counted for the whole process. Every script here
//! ends by itself after some seconds, with or without the fix.

use canvas_daemon::user_effects::{html_builder, html_builder_seeded, ImportCheck, UserEffects};
use canvas_proto::Props;
use std::path::PathBuf;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Alone(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

impl Drop for Alone {
    fn drop(&mut self) {
        let started = Instant::now();
        while canvas_html::stuck_threads() > 0 && started.elapsed() < Duration::from_secs(300) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn alone() -> Alone {
    Alone(ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

fn long_work(tag: &str) -> String {
    format!("var s = 'x'.repeat(6e7); for (var i = 0; i < 2500; i++) {{ s.indexOf('y'); }} /* {tag} */")
}

fn page(script: &str) -> String {
    format!(r#"<canvas id="c" width="8" height="8"></canvas><script>{script}</script>"#)
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("canvas-stuck-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("effects")).expect("a folder");
    dir
}

fn effects_in(home: &std::path::Path) -> UserEffects {
    let effects = UserEffects::new(html_builder());
    effects.remember_given_up_in(home);
    effects
}

#[test]
fn a_file_given_up_at_load_is_not_loaded_at_the_next_start_until_it_changes() {
    let _alone = alone();
    let home = folder("start");
    let file = home.join("effects").join("hang.html");
    let html = page(&long_work("start"));
    std::fs::write(&file, &html).expect("written");

    let started = Instant::now();
    effects_in(&home).rescan(&home.join("effects"));
    assert!(started.elapsed() < Duration::from_secs(45), "{:?}", started.elapsed());

    // The next start is a new process: nothing is given up in memory.
    canvas_html::forget_given_up(&html);
    let next = effects_in(&home);
    let started = Instant::now();
    next.rescan(&home.join("effects"));
    assert!(started.elapsed() < Duration::from_secs(1), "it was loaded again: {:?}", started.elapsed());
    let failures = next.failures();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].1, canvas_html::GIVEN_UP_REASON);

    std::fs::write(&file, page("var fine = 1;")).expect("written");
    next.rescan(&home.join("effects"));
    assert_eq!(next.schemas().len(), 1, "the changed file loads: {:?}", next.failures());
}

#[test]
fn the_tile_render_of_a_file_whose_frame_does_not_come_back_fails() {
    let _alone = alone();
    let html = page(&format!("requestAnimationFrame(function () {{ {} }});", long_work("tile")));
    let mut effect = html_builder_seeded(1)("html:tile", &html).expect("loads");
    let started = Instant::now();
    let outcome = canvas_daemon::thumbnail::render_within(&mut *effect, &Props::new(), Duration::from_secs(1));
    assert!(outcome.is_err(), "the tile was drawn");
    assert!(started.elapsed() < Duration::from_secs(45), "{:?}", started.elapsed());
}

#[test]
fn effects_check_and_the_import_check_of_a_file_that_does_not_come_back_answer() {
    let _alone = alone();
    let html = page(&long_work("check"));
    let started = Instant::now();
    let refused = canvas_daemon::cli::check_source(&html, None).map(|_| ()).expect_err("it was accepted");
    assert!(started.elapsed() < Duration::from_secs(45), "{:?}", started.elapsed());
    assert!(refused.contains("stopped answering"), "{refused}");

    let effects = UserEffects::new(html_builder());
    let started = Instant::now();
    let check = effects.check_import("html:check", &page(&long_work("import")));
    assert!(started.elapsed() < Duration::from_secs(45), "{:?}", started.elapsed());
    assert!(matches!(check, ImportCheck::Failed(why) if why == canvas_html::GIVEN_UP_REASON));
}
