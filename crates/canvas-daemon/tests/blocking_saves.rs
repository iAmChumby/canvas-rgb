//! #241: a slow config write must not hold the store lock or a runtime worker.
//!
//! The daemon's two-worker runtime serves the API and its timers. A handler that used to take
//! `app.store.write()`, change the config and call the synchronous `save_config()` while holding
//! the guard parked a worker on the disk and made every reader wait for the write, including
//! `GET /api/v1/settings`. The editor then showed "Daemon connecting" while the port still
//! listened.
//!
//! This test injects a slow writer with the writer gate in `storage::write_atomic`, holds a PUT
//! there, and asks for settings while it is parked. The user-visible verdict is the answer the
//! GET gets: it must come back 200 while the disk is busy, not time out. The wait is on a test
//! thread with a deadline, so a hung worker cannot hide the hang from the test.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::fakes::FakePipeLink;
use canvas_daemon::state::App;
use canvas_daemon::storage::{write_gate_in, WriteGate};
use canvas_proto::config::Settings;
use common::{FakeAdapter, FakeEngine};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// How long the GET may take while the write is parked. A settings read is a lock and a clone;
/// three seconds is far beyond a slow runner and only a held store lock can reach it.
const GET_DEADLINE: Duration = Duration::from_secs(3);

/// A temporary test home, removed when the test ends.
struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-blocking-saves-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp home is created");
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Releases the writer gate even if an assertion panics. Each test holds the gate of its own
/// home: with one gate for all, a test that ends lets the parked write of another one through.
struct GateRelease(WriteGate);

impl Drop for GateRelease {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn build(home: &TempHome) -> (Arc<App>, axum::Router) {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::at(&home.path),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.fakes = true;
    app.pipe = Arc::new(FakePipeLink::default());
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    let app = Arc::new(app);
    let router = api::router(app.clone());
    (app, router)
}

fn request(method: &str, uri: &str, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(body)
        .expect("the request builds")
}

/// `GET /settings` answers while a concurrent config save is stalled on the disk.
#[test]
fn settings_answers_while_the_config_write_is_stalled() {
    let home = TempHome::new();
    let (app, router) = build(&home);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("the runtime is built");

    let gate = write_gate_in(&home.path);
    gate.hold();
    let _release = GateRelease(gate.clone());

    let settings = Settings { fps: 45, ..Default::default() };
    let body = serde_json::to_vec(&settings).expect("the settings serialise");

    let put_router = router.clone();
    let put = runtime.spawn(async move {
        put_router
            .oneshot(request("PUT", "/api/v1/settings", Body::from(body)))
            .await
            .expect("the PUT route answers")
            .status()
    });

    assert!(
        gate.wait_until_entered(Duration::from_secs(10)),
        "the PUT never reached the writer gate"
    );

    // The GET runs on a test thread with its own deadline. A parked worker cannot stop the test
    // from seeing that no answer came.
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = runtime.handle().clone();
    let get_router = router.clone();
    let getter = std::thread::spawn(move || {
        let status = handle.block_on(async {
            get_router
                .oneshot(request("GET", "/api/v1/settings", Body::empty()))
                .await
                .expect("the GET route answers")
                .status()
        });
        let _ = tx.send(status);
    });

    let verdict = rx.recv_timeout(GET_DEADLINE);
    gate.release();

    match verdict {
        Ok(StatusCode::OK) => {}
        Ok(other) => panic!("settings answered {other} while the write was parked"),
        Err(e) => panic!("settings did not answer while the config write was stalled: {e}"),
    }

    let put_status = runtime.block_on(put).expect("the PUT task finished");
    assert_eq!(put_status, StatusCode::OK, "the stalled save still succeeded");
    getter.join().expect("the getter thread finished");

    // The change the PUT made is the one that landed, even though readers were not blocked.
    let stored = runtime.block_on(async { app.store.read().await.config.settings.clone() });
    assert_eq!(stored.fps, 45);
}

/// #943 (A-325): a fan profile save must not park a runtime worker on the disk either.
///
/// `PUT /fans/profiles/{name}` used to call the synchronous `save_fans_last` on the handler task.
/// The write syncs to disk, and on a stalled disk that parks the worker for the whole write: the
/// daemon's two-worker runtime then has one worker left, and a one-worker runtime (a test, or a
/// loaded machine) has none, so even `GET /fans` — a cache read — waits for the disk. The save
/// belongs on the blocking pool, as the config saves already are (#241); sites that already went
/// through `write_fans_copy` show the shape this test pins for the profile save.
///
/// The runtime gets one worker on purpose: with two, the GET could pass on the second worker
/// while the first stayed parked and the test would prove nothing. The GET is spawned onto the
/// runtime (not driven on the waiting thread), so it needs that worker to answer at all.
#[test]
fn fans_answers_while_a_profile_save_is_stalled_on_disk() {
    let home = TempHome::new();
    let (app, router) = build(&home);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("the runtime is built");

    // The cached status `GET /fans` answers from, primed as a service poll would prime it.
    runtime.block_on(async {
        *app.fans.write().await = Some(canvas_daemon::fakes::fake_fans_status());
    });

    let gate = write_gate_in(&home.path);
    gate.hold();
    let _release = GateRelease(gate.clone());

    let body = r#"{"name":"quiet","headers":{"cpu_fan":{"mode":"fixed","percent":40}}}"#;
    let put_router = router.clone();
    let put = runtime.spawn(async move {
        put_router
            .oneshot(request("PUT", "/api/v1/fans/profiles/quiet", Body::from(body)))
            .await
            .expect("the PUT route answers")
            .status()
    });

    assert!(
        gate.wait_until_entered(Duration::from_secs(10)),
        "the PUT never reached the writer gate"
    );

    // The GET is a task on the runtime, so it can only answer if the worker is free while the
    // write is parked. The wait is on this thread with a deadline, so a parked worker cannot
    // hide the hang from the test.
    let (tx, rx) = std::sync::mpsc::channel();
    let get_router = router.clone();
    let get = runtime.spawn(async move {
        let status = get_router
            .oneshot(request("GET", "/api/v1/fans", Body::empty()))
            .await
            .expect("the GET route answers")
            .status();
        let _ = tx.send(status);
    });

    let verdict = rx.recv_timeout(GET_DEADLINE);
    gate.release();

    // Let both tasks finish whatever the verdict was, so a failure reports cleanly.
    let put_status = runtime.block_on(put).expect("the PUT task finished");
    let _ = runtime.block_on(get);

    match verdict {
        Ok(StatusCode::OK) => {}
        Ok(other) => panic!("fans answered {other} while the profile save was parked"),
        Err(e) => panic!("fans did not answer while the profile save was stalled on disk: {e} (#943)"),
    }
    assert_eq!(put_status, StatusCode::OK, "the stalled save still succeeded");
}

/// F7 (#943 review): a client that goes away while the daemon's copy of the fans file is being
/// written must not split the write from the memory update or let go of `fans_last` early.
///
/// The first PUT is parked on the writer gate and its task is aborted, as a dropped request
/// drops the handler. The write and the memory assignment must still finish as one unit on
/// their own task: the memory ends holding the first profile. A second save then runs to
/// completion, and both the file and the memory end at the second save.
#[test]
fn a_dropped_profile_save_still_lands_its_write_and_memory_update() {
    let home = TempHome::new();
    let (app, router) = build(&home);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("the runtime is built");

    let gate = write_gate_in(&home.path);
    gate.hold();
    let _release = GateRelease(gate.clone());

    let body = r#"{"name":"quiet","headers":{"cpu_fan":{"mode":"fixed","percent":40}}}"#;
    let put_router = router.clone();
    let put = runtime.spawn(async move {
        put_router
            .oneshot(request("PUT", "/api/v1/fans/profiles/quiet", Body::from(body)))
            .await
            .expect("the PUT route answers")
            .status()
    });

    assert!(
        gate.wait_until_entered(Duration::from_secs(10)),
        "the PUT never reached the writer gate"
    );

    // The client goes away: aborting drops the handler future while the write is parked.
    put.abort();
    let _ = runtime.block_on(put);
    gate.release();

    // The unit on its own task finishes the write and the assignment after the drop: the
    // memory ends holding the first save even though nobody waited for its answer.
    let landed = runtime.block_on(async {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok(held) = app.fans_last.try_read() {
                if held.as_ref().is_some_and(|fans| {
                    fans.profiles.iter().any(|p| p.name == "quiet")
                }) {
                    break true;
                }
            }
            if std::time::Instant::now() > deadline {
                break false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    assert!(
        landed,
        "the dropped save never landed its memory update: the write was split from the assignment"
    );

    // A second save then runs to completion, and file and memory both end at the second.
    let body = r#"{"name":"night","headers":{"cpu_fan":{"mode":"fixed","percent":55}}}"#;
    let second_router = router.clone();
    let second = runtime.spawn(async move {
        second_router
            .oneshot(request("PUT", "/api/v1/fans/profiles/night", Body::from(body)))
            .await
            .expect("the second PUT route answers")
            .status()
    });
    let second_status = runtime.block_on(second).expect("the second PUT task finished");
    assert_eq!(second_status, StatusCode::OK, "the second save succeeded");

    let held = runtime.block_on(async { app.fans_last.read().await.clone() });
    let held = held.expect("the daemon holds a fans copy");
    assert!(
        held.profiles.iter().any(|p| p.name == "night"),
        "the memory ends at the second save: {:?}",
        held.profiles.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
    let on_disk = std::fs::read_to_string(home.path.join("fans.last.toml"))
        .expect("the daemon's fans copy is on disk");
    assert!(on_disk.contains("night"), "the file ends at the second save:\n{on_disk}");
}
