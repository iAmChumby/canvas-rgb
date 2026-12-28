//! #1150: an effect file whose script does not come back holds nothing up: its tile fails,
//! `effects check` answers, and after a restart it is not loaded again until it changes.
//!
//! Its own test binary: a thread left behind is counted for the whole process. Every script here
//! ends by itself after some seconds, with or without the fix.

mod common;

use canvas_daemon::user_effects::{html_builder, html_builder_seeded, ImportCheck, UserEffects, GIVEN_UP_FILE};
use canvas_proto::Props;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Alone(#[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

impl Drop for Alone {
    fn drop(&mut self) {
        wait_until_none_is_stuck();
    }
}

fn wait_until_none_is_stuck() {
    let started = Instant::now();
    while canvas_html::stuck_files() > 0 && started.elapsed() < Duration::from_secs(300) {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn alone() -> Alone {
    Alone(ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

fn long_work(tag: &str) -> String {
    format!("var s = 'x'.repeat(15e5); for (var i = 0; i < 800; i++) {{ s.indexOf('xy'); }} /* {tag} */")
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

/// A shipped effect cannot be changed or imported, so nothing about it is kept: the next start
/// loads it again.
#[test]
fn a_shipped_effect_given_up_at_load_is_tried_again_at_the_next_start() {
    let _alone = alone();
    let home = folder("shipped");
    let html = page(&long_work("shipped"));
    let first = UserEffects::with_stock(html_builder(), &[("hang", &html)]);
    first.remember_given_up_in(&home);
    first.rescan(&home.join("effects"));
    assert!(canvas_html::given_up(&html), "it was given up at its load");
    assert!(first.schemas().is_empty());
    assert!(!home.join(GIVEN_UP_FILE).exists(), "a shipped effect was written down");

    // The next start is a new process: nothing is given up in memory. This builder stands for a
    // load that goes well, and says whether it was asked.
    canvas_html::forget_given_up(&html);
    let asked = Arc::new(AtomicUsize::new(0));
    let (seen, inner) = (asked.clone(), html_builder());
    let next = UserEffects::with_stock(
        Arc::new(move |id: &str, _: &str| {
            seen.fetch_add(1, Ordering::SeqCst);
            inner(id, &page("var fine = 1;"))
        }),
        &[("hang", &html)],
    );
    next.remember_given_up_in(&home);
    next.rescan(&home.join("effects"));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(next.schemas().len(), 1);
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

/// The check before an import answers for a file that does not come back, lets the next check in,
/// and runs the same file again when the person picks it again, as its message says.
#[test]
fn the_check_before_an_import_ends_and_runs_the_same_file_again() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    let _alone = alone();
    let home = folder("inspect");
    let token = "0123456789abcdef".repeat(4);
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = canvas_daemon::state::App::new(
        canvas_daemon::storage::Store::at(&home),
        Arc::new(common::FakeEngine::default()),
        Box::new(common::FakeAdapter::default()),
        token.clone(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.effects_dir = home.join("effects");
    let app = Arc::new(app);
    let router = canvas_daemon::api::router(app.clone());
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let inspect = |html: &str| -> serde_json::Value {
        let request = Request::builder()
            .method("POST")
            .uri(canvas_proto::api::routes::EFFECTS_INSPECT)
            .header("host", "127.0.0.1:9430")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(serde_json::json!({ "file_name": "hang.html", "html": html }).to_string()))
            .expect("the request builds");
        runtime.block_on(async {
            let response = router.clone().oneshot(request).await.expect("the router answers");
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await.expect("bounded");
            serde_json::from_slice(&bytes).expect("json")
        })
    };

    let html = page(&long_work("inspect"));
    let answer = inspect(&html);
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(answer.to_string().contains("stopped answering"), "{answer}");
    assert_eq!(app.inspect_slot.available_permits(), 1, "the next check may start");
    assert_eq!(inspect(&page("var fine = 1;"))["ok"], true);

    // Refused from memory, no thread would be left behind this time.
    wait_until_none_is_stuck();
    assert_eq!(inspect(&html)["ok"], false);
    assert_eq!(canvas_html::stuck_files(), 1, "the file was not run again");
}
