//! #1150: a call that does not come back is waited for only so long, then the effect is off.
//!
//! Every script here ends by itself after some seconds, with or without the fix.

use canvas_html::{HtmlEffect, HtmlError, GIVEN_UP_REASON};
use canvas_proto::{Canvas, Effect, Inputs, Props};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const DT: f32 = 1.0 / 60.0;
/// The longest a caller may wait here: the 2 s load budget, then ten margins for a thread that a
/// busy PC gives no time, and slack.
const WAITED: Duration = Duration::from_secs(45);

/// The count of files with a thread left behind is the process's, so one test runs at a time, and each ends
/// with none.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Alone(#[allow(dead_code)] MutexGuard<'static, ()>);

impl Drop for Alone {
    fn drop(&mut self) {
        let started = Instant::now();
        while canvas_html::stuck_files() > 0 && started.elapsed() < Duration::from_secs(300) {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn alone() -> Alone {
    Alone(ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Long work in one go, about twenty seconds of it, then over.
fn long_work(tag: &str) -> String {
    format!("var s = 'x'.repeat(15e5); for (var i = 0; i < 800; i++) {{ s.indexOf('xy'); }} /* {tag} */")
}

fn page(script: &str) -> String {
    format!(
        r##"<canvas id="c" width="8" height="8"></canvas>
<script>var ctx = document.getElementById("c").getContext("2d"); {script}</script>"##
    )
}

fn load(html: &str) -> Result<HtmlEffect, HtmlError> {
    HtmlEffect::from_source_seeded("t", html, &Props::new(), 1)
}

/// A file whose second frame does not come back; the first paints red.
fn stuck_frame(tag: &str) -> String {
    page(&format!(
        "var n = 0; function f() {{ requestAnimationFrame(f); if (n++ === 0) {{ ctx.fillStyle = '#f00'; \
         ctx.fillRect(0, 0, 8, 8); }} else {{ {} }} }} requestAnimationFrame(f);",
        long_work(tag)
    ))
}

#[test]
fn a_load_that_does_not_come_back_is_given_up_and_not_started_again() {
    let _alone = alone();
    let html = page(&long_work("load"));
    let started = Instant::now();
    let result = load(&html);
    assert!(started.elapsed() < WAITED, "waited {:?}", started.elapsed());
    assert!(matches!(result, Err(HtmlError::GivenUp(_))), "{:?}", result.map(|_| "loaded"));
    let again = Instant::now();
    assert!(matches!(load(&html), Err(HtmlError::GivenUp(_))));
    assert!(again.elapsed() < Duration::from_millis(500), "it was not started again");
    assert!(canvas_html::given_up(&html));
}

#[test]
fn a_frame_that_does_not_come_back_turns_the_effect_off_and_keeps_its_picture() {
    let _alone = alone();
    let html = stuck_frame("frame");
    let mut effect = load(&html).expect("loads");
    let mut other = load(&html).expect("loads");
    let mut canvas = Canvas::new(8, 8);
    effect.update(DT, &mut canvas, &Inputs::default());
    let started = Instant::now();
    effect.update(DT, &mut canvas, &Inputs::default());
    assert!(started.elapsed() < WAITED, "waited {:?}", started.elapsed());
    assert_eq!(effect.failure().as_deref(), Some(GIVEN_UP_REASON));
    assert!(effect.errors().iter().any(|e| e == GIVEN_UP_REASON), "{:?}", effect.errors());
    assert!(canvas.get(0, 0)[0] > 0.9, "the last picture stays");
    let after = Instant::now();
    for _ in 0..60 {
        effect.update(DT, &mut canvas, &Inputs::default());
        other.update(DT, &mut canvas, &Inputs::default());
    }
    assert!(after.elapsed() < Duration::from_millis(500), "nothing waits any more: {:?}", after.elapsed());
    assert_eq!(other.failure().as_deref(), Some(GIVEN_UP_REASON), "the same file is off everywhere");
}

/// Two copies of one file that hang at once leave two threads, and take one of the two places.
#[test]
fn one_stuck_file_takes_one_place_however_many_copies_hang() {
    let _alone = alone();
    let html = stuck_frame("two copies");
    let copies: Vec<_> = (0..2)
        .map(|_| {
            let mut effect = load(&html).expect("loads");
            effect.update(DT, &mut Canvas::new(8, 8), &Inputs::default());
            effect
        })
        .collect();
    let hung: Vec<_> = copies
        .into_iter()
        .map(|mut effect| {
            std::thread::spawn(move || effect.update(DT, &mut Canvas::new(8, 8), &Inputs::default()))
        })
        .collect();
    for copy in hung {
        copy.join().expect("returns");
    }
    assert_eq!(canvas_html::stuck_files(), 1);
    load(&page("var fine = 2;")).expect("another effect still starts");
}

/// A shipped effect cannot be changed or imported, so its message asks only for a restart.
#[test]
fn a_shipped_effect_that_is_turned_off_says_to_restart_the_app() {
    let _alone = alone();
    let (frame, at_load) = (stuck_frame("shipped frame"), page(&long_work("shipped load")));
    canvas_html::trust(&frame);
    canvas_html::trust(&at_load);
    let mut effect = load(&frame).expect("loads");
    let mut canvas = Canvas::new(8, 8);
    effect.update(DT, &mut canvas, &Inputs::default());
    effect.update(DT, &mut canvas, &Inputs::default());
    let load_error = load(&at_load).map(|_| ()).expect_err("given up").to_string();
    for why in [effect.failure().expect("off"), load_error] {
        assert!(why.ends_with("Restart the app to retry"), "{why}");
        assert!(!why.contains("import"), "{why}");
    }
}

#[test]
fn with_two_threads_left_behind_no_other_effect_starts() {
    let _alone = alone();
    let fine = page("var fine = 1;");
    let shipped = page("var shipped = 1;");
    canvas_html::trust(&shipped);
    assert!(load(&page(&long_work("first"))).is_err());
    assert!(load(&page(&long_work("second"))).is_err());
    assert_eq!(canvas_html::stuck_files(), 2);
    assert!(matches!(load(&page(&long_work("third"))), Err(HtmlError::Stuck)));
    assert!(matches!(load(&fine), Err(HtmlError::Stuck)));
    load(&shipped).expect("a shipped effect still starts");
    let started = Instant::now();
    while canvas_html::stuck_files() > 1 {
        assert!(started.elapsed() < Duration::from_secs(120), "the threads never ended");
        std::thread::sleep(Duration::from_millis(100));
    }
    load(&fine).expect("starts once one has ended");
}
