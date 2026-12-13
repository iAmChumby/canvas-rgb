//! #631: the diagnostics bundle is read and zipped on the blocking pool, not on a runtime worker.
//!
//! The runtime here has one thread (`current_thread`). While the bundle write is held, a second
//! task on the same runtime must still run. If the write ran on the runtime thread, that task
//! could not run until the write ended.
//!
//! The verdict rests on events and thread identity, not on time: the write reports the thread it
//! runs on, and the test releases it through a channel. This file sets `CANVAS_RGB_HOME` for the
//! whole process, so it holds this one test.

use canvas_daemon::api::diag::write_bundle_with;
use canvas_daemon::scrub::Scrubber;
use std::sync::mpsc;

#[tokio::test(flavor = "current_thread")]
async fn the_runtime_stays_free_while_the_bundle_is_written() {
    let home = std::env::temp_dir().join(format!("canvas-rgb-diag-blocking-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home is created");
    std::env::set_var("CANVAS_RGB_HOME", &home);

    let runtime_thread = std::thread::current().id();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<bool>();
    let (release_tx, release_rx) = mpsc::channel::<()>();

    let bundle = tokio::spawn(write_bundle_with(Scrubber::default(), move || {
        // On the runtime thread the write cannot be held without freezing the test, so it reports
        // that and runs on. On the blocking pool it parks here until the test releases it.
        let on_runtime = std::thread::current().id() == runtime_thread;
        let _ = entered_tx.send(on_runtime);
        if !on_runtime {
            let _ = release_rx.recv();
        }
    }));

    let on_runtime = entered_rx.await.expect("the write started");
    assert!(!on_runtime, "the bundle write ran on the runtime thread");

    // The write is parked. Another task on the same single-thread runtime still runs.
    let (progress_tx, progress_rx) = tokio::sync::oneshot::channel::<u32>();
    tokio::spawn(async move {
        let _ = progress_tx.send(7);
    });
    assert_eq!(progress_rx.await.expect("the other task ran"), 7);

    release_tx.send(()).expect("the write is still waiting");
    let answer = bundle
        .await
        .expect("the bundle task finished")
        .unwrap_or_else(|_| panic!("the bundle write answered an error"))
        .0;
    let path = answer.path.expect("the answer names the bundle path");
    assert!(std::path::Path::new(&path).is_file(), "the bundle file exists at {path}");
    assert!(path.starts_with(home.to_string_lossy().as_ref()), "the bundle went to the diagnostics folder");

    let _ = std::fs::remove_dir_all(&home);
}
