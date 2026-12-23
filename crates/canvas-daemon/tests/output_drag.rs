//! #473: PATCHes of a drag over a slow disk, one of which fails: the lights end on the newest
//! accepted value. Its own binary: a parked write holds the save lock of the whole process.

use axum::body::Body;
use axum::http::Request;
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_daemon::storage::{write_gate_in, Store};
use canvas_proto::api::routes;
use common::{FakeAdapter, FakeEngine};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tower::ServiceExt;

mod common;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

struct Rig {
    router: axum::Router,
    app: Arc<App>,
    engine: Arc<FakeEngine>,
    home: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

async fn rig(number: usize) -> Rig {
    let home = std::env::temp_dir().join(format!("canvas-rgb-output-drag-{number}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("the temp home");
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        Store::at(&home),
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.into(),
        "0.0.0-test".into(),
        tx,
    ));
    Rig { router: api::router(app.clone()), app, engine, home }
}

/// What an output PATCH asks for, and what the lights then hold.
type Output = (u32, u32, canvas_proto::api::Power);

fn lights_hold(rig: &Rig) -> Output {
    (
        rig.engine.brightness.load(Ordering::SeqCst),
        rig.engine.warmth.load(Ordering::SeqCst),
        *rig.engine.power.lock().unwrap(),
    )
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        while !ready() {
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never happened: {what}"));
}

struct OpenGate(canvas_daemon::storage::WriteGate);

impl Drop for OpenGate {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// Three PATCHes of a drag over a slow disk, A, B and C; `fails` names the one whose write fails.
/// `late_c` sends C only after A has settled. Each write is let through on its own.
async fn drag(number: usize, fails: usize, late_c: bool) {
    use canvas_proto::api::Power;
    let rig = rig(number).await;
    let asked: [Output; 3] =
        [(50, 3000, Power::Paused), (30, 4000, Power::Running), (80, 5000, Power::Paused)];
    let gate = write_gate_in(&rig.home);
    gate.hold();
    // A failed assert must not leave a write parked: the runtime would wait for it for ever.
    let _open = OpenGate(gate.clone());
    let patch = |(brightness, warmth, power): Output| {
        let router = rig.router.clone();
        let body = serde_json::json!({ "brightness": brightness, "warmth": warmth, "power": power });
        tokio::spawn(async move {
            let request = Request::builder()
                .method("PATCH")
                .uri(routes::OUTPUT)
                .header("Host", "127.0.0.1:9430")
                .header("Authorization", format!("Bearer {TOKEN}"))
                .header("Content-Type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("the request builds");
            router.oneshot(request).await.expect("the router answers").status()
        })
    };
    let mut sent = Vec::new();
    for (index, output) in asked.into_iter().enumerate().take(if late_c { 2 } else { 3 }) {
        sent.push(patch(output));
        // The lights change at once, while the writes wait.
        until("the lights take the drag", || lights_hold(&rig) == output).await;
        if index == 0 {
            until("the first write is parked", || gate.parked() > 0).await;
        }
    }
    let mut accepted = Vec::new();
    for index in 0..3 {
        // The late drag arrives once A has settled, while B's write waits.
        if late_c && index == 1 {
            sent.push(patch(asked[2]));
            until("the lights take the late drag", || lights_hold(&rig) == asked[2]).await;
        }
        until("the write is parked", || gate.parked() > 0).await;
        if index == fails {
            gate.fail_next();
        }
        gate.step();
        let status = sent.remove(0).await.expect("the request ends");
        assert_eq!(status.is_server_error(), index == fails, "PATCH {index}: {status}");
        if index != fails {
            accepted.push(asked[index]);
        }
        // With a newer change still waiting, the lights keep it: a drag never jumps back.
        if index < 2 {
            let newest = if late_c && index == 0 { asked[1] } else { asked[2] };
            assert_eq!(lights_hold(&rig), newest, "the lights jumped back after PATCH {index}");
        }
    }
    gate.release();
    let last = *accepted.last().expect("two were accepted");
    let settings = rig.app.store.read().await.config.settings.clone();
    assert_eq!((u32::from(settings.brightness), u32::from(settings.warmth), settings.power), last);
    assert_eq!(lights_hold(&rig), last, "PATCH {fails} failed: the lights are behind the store");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_output_patch_with_a_later_one_queued_after_it_leaves_the_newest_on_the_lights() {
    drag(100, 0, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_output_patch_in_the_middle_leaves_the_newest_on_the_lights() {
    drag(101, 1, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_last_output_patch_leaves_the_last_accepted_on_the_lights() {
    drag(102, 2, false).await;
}

/// One output PATCH, sent and not awaited.
fn send(rig: &Rig, body: serde_json::Value) -> tokio::task::JoinHandle<axum::http::StatusCode> {
    let router = rig.router.clone();
    tokio::spawn(async move {
        let request = Request::builder()
            .method("PATCH")
            .uri(routes::OUTPUT)
            .header("Host", "127.0.0.1:9430")
            .header("Authorization", format!("Bearer {TOKEN}"))
            .header("Content-Type", "application/json")
            .body(Body::from(body.to_string()))
            .expect("the request builds");
        router.oneshot(request).await.expect("the router answers").status()
    })
}

/// A power PATCH from `stored` to the other state, whose write is out while the machine
/// suspends and then fails or lands. The blackout stays, and the resume gives what is stored.
async fn suspend_over_a_power_write(number: usize, stored: canvas_proto::api::Power, fails: bool) {
    use canvas_daemon::power::{self, PowerEvent, PowerWatcher};
    use canvas_proto::api::Power;
    let other = if stored == Power::Running { Power::Paused } else { Power::Running };
    let rig = rig(number).await;
    if stored == Power::Paused {
        let first = send(&rig, serde_json::json!({ "power": stored }));
        assert!(first.await.expect("the request ends").is_success());
    }
    let gate = write_gate_in(&rig.home);
    gate.hold();
    let _open = OpenGate(gate.clone());
    let patch = send(&rig, serde_json::json!({ "power": other }));
    until("the write is parked", || gate.parked() > 0).await;

    let mut watcher = PowerWatcher::new();
    power::handle(&rig.app, &mut watcher, PowerEvent::Suspend).await;
    if fails {
        gate.fail_next();
    }
    gate.step();
    assert_eq!(patch.await.expect("the request ends").is_server_error(), fails);
    assert_eq!(*rig.engine.power.lock().unwrap(), Power::Paused, "the settle turned the lights on over the suspend");

    gate.release();
    power::handle(&rig.app, &mut watcher, PowerEvent::Resume).await;
    let now = rig.app.store.read().await.config.settings.power;
    assert_eq!(now, if fails { stored } else { other });
    assert_eq!(*rig.engine.power.lock().unwrap(), now, "the resume does not give what is stored");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_power_patch_that_lands_during_a_suspend_leaves_the_blackout() {
    suspend_over_a_power_write(103, canvas_proto::api::Power::Paused, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_that_lands_during_a_suspend_is_still_paused_after_the_resume() {
    suspend_over_a_power_write(104, canvas_proto::api::Power::Running, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_pause_during_a_suspend_resumes_running() {
    suspend_over_a_power_write(105, canvas_proto::api::Power::Running, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_start_during_a_suspend_resumes_paused() {
    suspend_over_a_power_write(106, canvas_proto::api::Power::Paused, true).await;
}

/// A save that fails under a lock hold leaves the hold, and the unlock gives what is stored.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_pause_under_a_lock_stays_black_and_unlocks_running() {
    use canvas_daemon::power::{self, PowerEvent, PowerWatcher};
    use canvas_proto::api::Power;
    let rig = rig(108).await;
    rig.app.store.write().await.config.settings.black_on_lock = true;
    let gate = write_gate_in(&rig.home);
    gate.hold();
    let _open = OpenGate(gate.clone());
    let patch = send(&rig, serde_json::json!({ "power": "paused" }));
    until("the write is parked", || gate.parked() > 0).await;

    let mut watcher = PowerWatcher::new();
    power::handle(&rig.app, &mut watcher, PowerEvent::Lock).await;
    gate.fail_next();
    gate.step();
    assert!(patch.await.expect("the request ends").is_server_error());
    assert_eq!(*rig.engine.power.lock().unwrap(), Power::Paused, "the settle turned the lights on over the lock");

    gate.release();
    power::handle(&rig.app, &mut watcher, PowerEvent::Unlock).await;
    assert_eq!(*rig.engine.power.lock().unwrap(), Power::Running);
}

/// A pause writes black once: the settle of a saved PATCH does not pause a second time.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_power_patch_applies_the_power_once() {
    let rig = rig(107).await;
    let patch = send(&rig, serde_json::json!({ "power": "paused" }));
    assert!(patch.await.expect("the request ends").is_success());
    assert_eq!(rig.engine.solid_writes.lock().unwrap().len(), 1);
}
