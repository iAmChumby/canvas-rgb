//! What the daemon does with a device list: the one path every list takes (#233).
//!
//! The OpenRGB supervisor reads the devices, at connect, every 5 s while the list changes, and
//! when the owner asks for a rescan. Each list goes through [`apply_devices`], which keeps the
//! list, marks the link connected, places the zones a new device brought, hands the engine the new
//! layout, and gives each driven device a frame writer. The supervisor awaits it, so the lists
//! are applied one at a time and in the order they were read: a rescan never races a refresh, and
//! an answer to a rescan means the state already changed.
//!
//! It lives in the library, and not in the daemon's binary, so a test can run the real path.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use canvas_proto::api::LinkState;
use canvas_proto::device::DeviceInfo;
use canvas_proto::DeviceId;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::state::App;

/// The frame writer of every device that has a sink in the engine.
pub type DeviceSinks = tokio::sync::Mutex<HashMap<DeviceId, JoinHandle<()>>>;

/// Keeps `devices` as the device list and brings everything that depends on it up to date.
pub async fn apply_devices(app: &Arc<App>, devices: Vec<DeviceInfo>) {
    let mut devices = devices;
    // A running untested driver's device is taken out before anything can drive it (#1168).
    app.untested.screen(app, &mut devices).await;
    *app.devices.write().await = devices.clone();
    app.set_openrgb_link(LinkState::Connected).await;
    // #580 R4: this is an observed healthy OpenRGB state, so a dismissed down note can come
    // back if OpenRGB later goes down. A Connecting state never reaches this path.
    crate::faults::clear_openrgb_if_healthy(app, LinkState::Connected).await;
    // After the first run, a zone that appears (a late device, a header that got its LEDs) is a
    // light of its own; no group holds it until the owner adds it.
    // Scenes: every zone with LEDs is a light. A new one joins no group; one whose device
    // went away stays, so it keeps its place when the device returns (the id is built from
    // the device id, never the adapter index). The first list settles a held migration:
    // arrangements and zero-LED zones come from the real devices, not from a guess at load.
    // Both writes go through the shared snapshot path so a slow disk cannot hold the store
    // lock while the API answers (#241).
    let for_store = devices.clone();
    let deadline: Arc<std::sync::Mutex<Option<std::time::Duration>>> = Arc::new(std::sync::Mutex::new(None));
    let slot = Arc::clone(&deadline);
    let written = crate::store_io::store_save(
        app,
        |_store| Ok(()),
        move |store| {
            if store.finish_scenes(&for_store) {
                tracing::info!("scenes.json and lights.json were written from the first device list");
            }
            let when = store.scenes_deadline_to_arm(crate::storage::clock());
            store.sync_lights_from(&for_store);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = when;
            Ok(())
        },
    )
    .await;
    if let Err(e) = written {
        tracing::error!(error = %e.message, "the first device list could not be written to the store");
    }
    let scenes_deadline = *deadline.lock().unwrap_or_else(|e| e.into_inner());
    // Once, on the first non-empty list: a crash mid-setup left a restore record and a raised
    // header (#338). The replay puts the length back and reads the list again, so the rest of
    // this path works from the restored lengths.
    if !devices.is_empty() && !app.leftovers_replayed.swap(true, Ordering::SeqCst) {
        // One chain setup step at a time. A step that holds the lock (a start finishes the
        // records itself) is waited for off this path, so the device list never waits on it.
        match app.chain_setup.try_lock() {
            Ok(_step) => {
                crate::api::chains::replay_leftovers(app).await;
                devices = app.devices.read().await.clone();
            }
            Err(_) => {
                let app = Arc::clone(app);
                tokio::spawn(async move {
                    let _step = app.chain_setup.lock().await;
                    crate::api::chains::replay_leftovers(&app).await;
                });
            }
        }
    }
    // A placed device that never arrives sends no new list, so the wait is settled by a timer,
    // with the devices known when it ends.
    if let Some(wait) = scenes_deadline {
        let app = Arc::clone(app);
        tokio::spawn(settle_scenes_wait(app, wait));
    }
    sync_device_sinks(app, &devices).await;
    // A saved untested driver waits for this list, so it is checked against it first (#1168).
    app.untested.restore_if_due(app).await;
    // The scene follows the devices: a zone that came or went, a count that changed. A list that
    // changes nothing the engine was handed rebuilds nothing.
    crate::scenes::apply_for_devices(app).await;
    // The first run waits for the devices. It can take a while, so it runs on its own task and
    // the supervisor goes on reading.
    let first_run = Arc::clone(app);
    tokio::spawn(async move { crate::first_run::maybe_run(&first_run).await });
}

/// What a device that no OpenRGB list brought needs (an untested driver's, #1168): a light for
/// each of its zones, and the scene on it.
pub(crate) async fn light_new_devices(app: &Arc<App>, devices: Vec<DeviceInfo>) {
    let written = crate::store_io::store_save(
        app,
        |_store| Ok(()),
        move |store| {
            store.sync_lights_from(&devices);
            Ok(())
        },
    )
    .await;
    if let Err(e) = written {
        tracing::error!(error = %e.message, "the new device's lights could not be written to the store");
    }
    crate::scenes::apply_for_devices(app).await;
}

/// How long the timer waits between tries when the scenes could not be written at the deadline.
const SCENES_RETRY: std::time::Duration = std::time::Duration::from_secs(30);

/// Ends the wait for the devices the layouts place: at the deadline, and every [`SCENES_RETRY`]
/// after a write that failed, it runs the migration with the device list known at that moment
/// (read under the store lock, so a list that just arrived is never missed). It stops when the
/// scenes are written, when nothing is pending, or when a scenes file is blocked (that waits for
/// Luke, not for time).
async fn settle_scenes_wait(app: Arc<App>, wait: std::time::Duration) {
    tokio::time::sleep(wait + std::time::Duration::from_millis(50)).await;
    loop {
        let devices = {
            let store = app.store.read().await;
            if store.scenes_pending.is_none() || store.lights_blocked || store.scenes_blocked {
                return;
            }
            // Read under the store lock, so a list that just arrived is never missed.
            app.devices.read().await.clone()
        };
        let keep: Arc<std::sync::Mutex<bool>> = Arc::new(std::sync::Mutex::new(true));
        let slot = Arc::clone(&keep);
        let written = crate::store_io::store_save(
            &app,
            |_store| Ok(()),
            move |store| {
                let mut continue_waiting = true;
                if store.scenes_pending.is_none() || store.lights_blocked || store.scenes_blocked {
                    continue_waiting = false;
                } else if store.finish_scenes(&devices) {
                    tracing::info!("scenes.json and lights.json were written when the wait for the devices ended");
                    continue_waiting = false;
                }
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = continue_waiting;
                Ok(())
            },
        )
        .await;
        if let Err(e) = written {
            tracing::error!(error = %e.message, "the scenes migration write did not finish; retrying");
        }
        if !*keep.lock().unwrap_or_else(|e| e.into_inner()) {
            return;
        }
        tokio::time::sleep(SCENES_RETRY).await;
    }
}

/// Gives every connected device a frame sink in the engine: a bounded(1) channel into a writer
/// task that sends each frame to the adapter. Devices that went away lose theirs. Without this the
/// engine has no sinks, stays parked, and nothing reaches the lights.
pub async fn sync_device_sinks(app: &Arc<App>, devices: &[DeviceInfo]) {
    let stored = app.effective_output(&app.store.read().await.config.settings).0;
    let mut sinks = app.device_sinks.lock().await;
    let live: std::collections::HashSet<_> = devices
        .iter()
        .filter(|d| d.connected)
        .filter(|d| {
            let driven = app.untested.is_driven(&d.id);
            if !driven && !sinks.contains_key(&d.id) {
                tracing::info!(target: crate::logging::LOG_TARGET, device = %d.id, "this device is never driven; it gets no frames");
            }
            driven
        })
        .map(|d| d.id.clone())
        .collect();
    sinks.retain(|id, writer| {
        if live.contains(id) {
            return true;
        }
        app.engine.remove_sink(id);
        writer.abort();
        app.last_frame.forget(id);
        tracing::info!(target: crate::logging::LOG_TARGET, device = %id, "device gone; its frame sink is removed");
        false
    });
    // A paused engine sends nothing, and a controller that came back (a replug, a reconnect, a
    // start while paused) shows its own lighting: dark is written again (#875, #947).
    let dark = crate::api::output::is_dark(app, stored);
    if dark {
        app.identify.paint_solid(app.engine.as_ref(), canvas_proto::Rgb8::BLACK);
    }
    for id in live {
        if sinks.contains_key(&id) {
            continue;
        }
        // The newest frame, and the writer that takes it. A watch channel and not a queue:
        // the device is often slower than the render loop, and the frame that matters is
        // the newest one (#308).
        let (tx, rx) = tokio::sync::watch::channel::<Vec<canvas_proto::Rgb8>>(Vec::new());
        // The writer task records the time of every frame that went out (#81). It lives in the
        // library, so a test can run it and prove that it records.
        let writer = tokio::spawn(crate::writer::writer_loop_with_lane(
            app.adapter.clone(),
            app.frame_lane.clone(),
            id.clone(),
            rx,
            Arc::clone(&app.last_frame),
        ));
        let sink = crate::state::DeviceSink::with_gate(id.clone(), tx, app.identify.clone());
        let sink = Arc::new(sink.tracking(Arc::clone(&app.last_frame)));
        app.engine.add_sink(id.clone(), sink.clone());
        // The paint above knows no sink added after it. No black goes to the rings (#376).
        if dark && !id.0.starts_with(canvas_adapters::eightbitdo_ultimate2::ring::RING_PREFIX) {
            let leds = devices.iter().find(|d| d.id == id).map_or(0, |d| d.led_count() as usize);
            canvas_proto::traits::FrameSink::submit(sink.as_ref(), vec![canvas_proto::Rgb8::BLACK; leds]);
        }
        tracing::info!(target: crate::logging::LOG_TARGET, device = %id, "device frame sink added");
        sinks.insert(id, writer);
    }
}

/// Removes frame sinks matching `predicate`, aborts their writer tasks, and waits for each task
/// to stop before returning so no frame write can still be in flight (#1168).
pub async fn stop_sinks_matching(app: &Arc<App>, predicate: impl Fn(&DeviceId) -> bool) {
    let mut stopped = Vec::new();
    {
        let mut sinks = app.device_sinks.lock().await;
        let ids: Vec<DeviceId> = sinks.keys().filter(|id| predicate(id)).cloned().collect();
        for id in ids {
            app.engine.remove_sink(&id);
            app.last_frame.forget(&id);
            if let Some(handle) = sinks.remove(&id) {
                handle.abort();
                stopped.push(handle);
            }
        }
    }
    for handle in stopped {
        let _ = handle.await;
    }
}

/// Runs the OpenRGB supervisor for `app` until `stop` is signalled: the daemon's own wiring, and
/// the one a test runs. It serves the rescans the API sends (see [`App::rescan_requests`]).
pub async fn supervise_app(app: Arc<App>, stop: watch::Receiver<bool>) {
    let inbox = app.take_rescan_inbox();
    let zones = Arc::clone(&app.zones);
    let adapter = Arc::clone(&app.adapter);
    let for_devices = Arc::clone(&app);
    let for_link = Arc::clone(&app);
    crate::openrgb_supervisor::supervise_with_lane(
        adapter,
        // A rescan waits for OpenRGB's detection on the frame lane, with no adapter lock (#290).
        app.frame_lane.clone(),
        // The zone sizes are shared with the app, so a resize shows up here.
        zones,
        // The zones a setup holds raised (#338): the refresh leaves them alone.
        Arc::clone(&app.zone_holds),
        move |devices| {
            let app = Arc::clone(&for_devices);
            async move { apply_devices(&app, devices).await }
        },
        // The link state follows every attempt. `Connected` is set with the devices. A failed
        // link marks the devices OpenRGB serves as not connected; `Connecting` leaves them as
        // they were, so a normal reconnect never flashes them off, and a failed one stays false
        // through its retries until the next device list is applied.
        move |link| {
            let app = Arc::clone(&for_link);
            async move {
                match link {
                    LinkState::Down => {
                        {
                            let mut devices = app.devices.write().await;
                            for device in devices.iter_mut() {
                                if crate::composite::CompositeAdapter::is_openrgb_device(&device.id) {
                                    device.connected = false;
                                }
                            }
                        }
                        app.set_openrgb_link(LinkState::Down).await;
                        app.untested.on_openrgb_down(&app).await;
                    }
                    LinkState::Connecting => app.set_openrgb_link(LinkState::Connecting).await,
                    LinkState::Connected => {}
                }
            }
        },
        inbox,
        stop,
    )
    .await;
}
