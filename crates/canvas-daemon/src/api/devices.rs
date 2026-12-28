//! `GET /api/v1/devices`, `PATCH /api/v1/devices/{id}/zones/{zone}` and
//! `POST /api/v1/devices/{id}/identify`, and the white balance (#50):
//! `GET /api/v1/white-balance`, `PUT/DELETE /api/v1/devices/{id}/white-balance`.

use axum::extract::{Path, RawQuery, State};
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::api::{DevicesResponse, IdentifyRequest, PatchZone, WhiteBalances};
use canvas_proto::color::WhiteBalance;
use canvas_proto::device::{DeviceId, UnknownDevicesResponse};
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::state::App;

/// `GET /api/v1/devices`.
///
/// Answers with the list the daemon holds. With `?rescan=1` (or `true`) it asks the OpenRGB
/// supervisor to read the devices again, waits until the supervisor applied them (status, zones
/// and frame sinks included, the same path as every refresh) and answers with that list. `0`,
/// `false` or no `rescan` is the plain read; any other value is a 400 (the rule of every flag, see
/// [`parse_flag`](crate::api::parse_flag)). A rescan that fails answers with the failure and leaves
/// the held list alone: it never hands back the old list as if it were new. The supervisor is the
/// only writer of the list, and it holds the adapter for at most the rescan's budget
/// ([`RESCAN_BUDGET`](crate::openrgb_supervisor::RESCAN_BUDGET)); frames do not wait on it.
pub async fn list_devices(
    State(app): State<Arc<App>>,
    RawQuery(query): RawQuery,
) -> ApiResult<Json<DevicesResponse>> {
    if !crate::api::parse_flag(query.as_deref(), "rescan")? {
        let devices = app.devices.read().await.clone();
        return Ok(Json(DevicesResponse { devices }));
    }

    let (reply, answer) = tokio::sync::oneshot::channel();
    let request = crate::openrgb_supervisor::Rescan { budget: app.rescan_budget, reply };
    // A full queue means the supervisor is not taking requests (it is gone, or stuck): say so
    // at once instead of queueing a fifth.
    if app.rescan_requests.try_send(request).is_err() {
        return Err(ApiFailure::service_unavailable("the device watcher is not taking rescans"));
    }
    // The supervisor waits for OpenRGB's list to settle (at most the lane's cap, with no adapter
    // lock) and then re-reads within the budget, unless it is busy with its own refresh first. A
    // detection still running at the cap is answered with the list held: `DevicesResponse` has no
    // field to say so (a spine change), and the daemon's log does (#290).
    let detect_cap = app.frame_lane.as_ref().map_or(std::time::Duration::ZERO, |lane| lane.rescan_timing().cap);
    let wait = detect_cap + app.rescan_budget + crate::openrgb_supervisor::RESCAN_QUEUE_WAIT;
    let mut found = match tokio::time::timeout(wait, answer).await {
        Ok(Ok(Ok(found))) => found,
        Ok(Ok(Err(e))) => {
            let (message, hint) = crate::api::scrub_errors::rescan_error(&e);
            let mut failure = ApiFailure::service_unavailable(message).logged(e);
            if let Some(hint) = hint {
                failure = failure.with_hint(hint);
            }
            return Err(failure);
        }
        // The supervisor is gone, or never took the request: say so.
        Ok(Err(_)) | Err(_) => {
            return Err(ApiFailure::service_unavailable("OpenRGB did not answer the rescan in time"));
        }
    };
    // A running untested driver's device is listed once, as the driver's (#1168).
    found.retain(|d| d.adapter != "openrgb" || app.untested.is_driven(&d.id));
    // Report only what was checked: the supervisor's own line says whether OpenRGB actually
    // re-detected anything (#290, `cause:unchecked-state`).
    tracing::info!(count = found.len(), "answered with the device list the supervisor read");
    Ok(Json(DevicesResponse { devices: found }))
}

/// `GET /api/v1/devices/unknown` (#1162).
///
/// Lists unsupported HID devices through `hidapi` (`windows-native`), which opens each interface
/// with zero desired access (metadata only) to read attributes, caps and strings and closes it.
/// Our code never opens a device for reading or writing, never sends a report, and drops serial
/// numbers, device paths, manufacturer strings and container ids unread. Leaves out devices
/// already supported natively or controlled by OpenRGB, drops noise categories, and scrubs product
/// names before answering.
pub async fn list_unknown_devices(
    State(app): State<Arc<App>>,
) -> ApiResult<Json<UnknownDevicesResponse>> {
    let openrgb_ids: Vec<String> = app
        .devices
        .read()
        .await
        .iter()
        .filter(|d| d.adapter == "openrgb")
        .flat_map(|d| [d.id.0.clone(), d.location.clone()])
        .collect();
    let listing = Arc::clone(&app.hid_listing);
    let scrubber = app.scrubber.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let supported = canvas_adapters::inventory::all_supported();

    let answer = tokio::task::spawn_blocking(move || {
        let listed = listing.list()?;
        Ok::<_, String>(canvas_adapters::inventory::unknown_devices_with(
            &listed,
            &supported,
            &openrgb_ids,
            &|s| scrubber.scrub(s),
        ))
    })
    .await
    .map_err(|e| ApiFailure::internal("could not list unsupported devices").logged(e))?
    .map_err(|e| ApiFailure::service_unavailable("could not list unsupported devices").logged(e))?;

    tracing::info!(
        candidates = answer.devices.len(),
        other = answer.other.len(),
        "listed unsupported HID devices"
    );
    Ok(Json(answer))
}

/// `PATCH /api/v1/devices/{id}/zones/{zone}`.
///
/// Saves the new LED count to `zones.json` (keyed by the device fingerprint) and resizes
/// the zone in OpenRGB. The size is re-applied on every OpenRGB connect.
///
/// The OpenRGB work runs on a task of its own (#308): a client that goes away in the middle
/// of the resize must not cancel a request OpenRGB already answered. A cancelled request
/// breaks the OpenRGB link (the reply may still come, and it would answer the next
/// request), and every light would pause for one reconnect.
pub async fn patch_zone(
    State(app): State<Arc<App>>,
    Path((id, zone)): Path<(String, u32)>,
    ObjectJson(patch): ObjectJson<PatchZone>,
) -> ApiResult<Json<serde_json::Value>> {
    let device_id = DeviceId(id.clone());
    let device = app
        .device(&device_id)
        .await
        .ok_or_else(|| ApiFailure::not_found(format!("no device with the id {id}")))?;

    let Some(zone_info) = device.zones.iter().find(|z| z.index == zone) else {
        return Err(ApiFailure::not_found(format!("{id} has no zone {zone}")));
    };
    if !zone_info.resizable {
        return Err(ApiFailure::validation(format!(
            "{id} zone {zone} cannot be resized"
        )));
    }
    if patch.led_count < zone_info.min_leds || patch.led_count > zone_info.max_leds {
        return Err(ApiFailure::validation(format!(
            "{id} zone {zone} takes {}..={} LEDs, got {}",
            zone_info.min_leds, zone_info.max_leds, patch.led_count
        )));
    }

    // The work runs on its own task: the client may go away while it runs, and the OpenRGB
    // request must not be cancelled with it.
    let (reply, answer) = tokio::sync::oneshot::channel();
    let for_the_work = Arc::clone(&app);
    let work_id = id.clone();
    tokio::spawn(async move {
        let result = resize_the_zone(&for_the_work, work_id.clone(), zone, patch.led_count).await;
        // A client that went away gets no answer; a failed resize must still be on record.
        if let Err(Err(failure)) = reply.send(result) {
            tracing::warn!(device = %work_id, zone, ?failure, "a zone resize failed after the client went away");
        }
    });
    // The task answers, or it is gone.
    answer
        .await
        .map_err(|_| ApiFailure::internal("the zone resize task ended"))??;

    Ok(Json(serde_json::json!({ "ok": true, "device_id": id, "zone": zone, "led_count": patch.led_count })))
}

/// The resize itself: the chain lock, the check, the resize in OpenRGB, the saved size, the
/// device list with the new LED count, and the scenes that follow it.
///
/// It runs on a task of its own, so a client that goes away does not cancel it (#308). The
/// device list is written here and not in the handler: a list that keeps the old LED count
/// sends frames of the wrong size until the next refresh re-applies the saved size.
async fn resize_the_zone(
    app: &Arc<App>,
    id: String,
    zone: u32,
    led_count: u32,
) -> ApiResult<()> {
    // A chain setup owns the header it raised until it ends (#338): a resize here would leave it
    // at neither its earlier length nor the one the setup saves. The step lock keeps a setup from
    // opening on this header while the resize runs.
    let _step = app.chain_setup.lock().await;
    if app.zone_holds.read().await.contains_key(&(id.clone(), zone)) {
        return Err(ApiFailure::conflict(format!(
            "{id} zone {zone} is being set up as a chain; finish or cancel the setup first"
        )));
    }

    // A `zones.json` that exists but could not be read at start is left alone (#626): nothing is
    // resized, because the size could not be saved.
    let (home, writable) = {
        let store = app.store.read().await;
        (store.home.clone(), store.ensure_writable(canvas_proto::config::ZONES_FILE))
    };
    writable.map_err(|e| ApiFailure::internal(crate::api::unwritten("save the zone size")).logged(e))?;
    let key = (id.clone(), zone);
    let saved_before = app.zones.read().await.get(&id).and_then(|sizes| sizes.get(&zone)).copied();
    let before = match saved_before {
        Some(leds) => Some(leds),
        None => app.devices.read().await.iter().find(|d| d.id.0 == id).and_then(|d| {
            d.zones.iter().find(|z| z.index == zone).map(|z| z.led_count)
        }),
    };
    // While the write is slow, a reconnect applies the new size, as the device has it now.
    app.zone_holds.write().await.insert(key.clone(), led_count);

    // Resize in OpenRGB first: if the hardware refuses, the saved size must not change.
    let resized = {
        let mut adapter = app.adapter.lock().await;
        adapter
            .set_zone_size(&DeviceId(id.clone()), zone, led_count)
            .await
            .map_err(|e| ApiFailure::internal(format!("could not resize the zone: {e}")))
    };
    if let Err(failure) = resized {
        app.zone_holds.write().await.remove(&key);
        return Err(failure);
    }

    // Save it off the runtime worker, so a slow disk cannot block a request (#241). The size is
    // published to memory only after the write (#473).
    let mut sizes = app.zones.read().await.clone();
    sizes.entry(id.clone()).or_default().insert(zone, led_count);
    let zones_extra = app.store.read().await.zones.extra.clone();
    let written = tokio::task::spawn_blocking(move || {
        let file = home.join(canvas_proto::config::ZONES_FILE);
        let snapshot = canvas_proto::config::ZonesFile {
            schema_version: canvas_proto::config::ZONES_SCHEMA,
            sizes,
            extra: zones_extra,
        };
        crate::storage::write_json(&file, &snapshot).map(|()| snapshot)
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|written| written);
    let saved = match written {
        Ok(snapshot) => {
            app.zones.write().await.entry(id.clone()).or_default().insert(zone, led_count);
            // The store's copy is what a chain commit and an export write back: keep it in step.
            crate::store_io::store_edit(app, |store| store.zones.sizes = snapshot.sizes).await;
            Ok(())
        }
        Err(e) => {
            // The header goes back to the length that is saved (#473).
            let mut said = crate::api::unwritten("save the zone size");
            if let Some(leds) = before {
                let mut adapter = app.adapter.lock().await;
                if let Err(back) = adapter.set_zone_size(&DeviceId(id.clone()), zone, leds).await {
                    tracing::warn!(device = %id, zone, leds, error = %back, "the zone could not be resized back");
                    said = format!(
                        "{said} The header still has {led_count} LEDs: it could not be put back to {leds}."
                    );
                }
            }
            Err(ApiFailure::internal(said).logged(e))
        }
    };
    app.zone_holds.write().await.remove(&key);

    // Re-discover so the device list carries the new LED count, then re-set the layout.
    let devices = {
        let mut adapter = app.adapter.lock().await;
        adapter
            .discover()
            .await
            .map_err(|e| ApiFailure::internal(format!("could not re-discover the devices: {e}")))?
    };
    {
        let mut list = app.devices.write().await;
        *list = devices.clone();
    }
    // The scene's plans are built from the zone sizes: the groups follow the new count.
    crate::scenes::apply_for_devices(app).await;
    saved?;

    tracing::info!(device = %id, zone, leds = led_count, "the zone size changed");
    Ok(())
}

/// `POST /api/v1/devices/{id}/identify`.
///
/// An engine override (see [`crate::identify`]): while it is active every device is black
/// except `count` LEDs from `led` in `zone` of this device, at full brightness, even with
/// output paused. The flash ignores the warmth stage and the white balance too, by design:
/// it must be found, not matched. `stop: true` ends it; so does silence for [`crate::identify::WATCHDOG`].
pub async fn identify(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(request): ObjectJson<IdentifyRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    crate::transient::touch(&app);
    tracing::info!(
        device = %id, zone = request.zone, led = request.led, count = request.count.unwrap_or(1),
        stop = request.stop, "identify request"
    );
    let device_id = DeviceId(id.clone());
    let Some(device) = app.device(&device_id).await else {
        return Err(ApiFailure::not_found(format!("no device with the id {id}")));
    };
    if request.stop {
        if app.identify.stop() {
            crate::identify::restore(&app).await;
        }
        return Ok(Json(serde_json::json!({ "ok": true })));
    }
    let Some(zone) = device.zones.iter().find(|z| z.index == request.zone) else {
        return Err(ApiFailure::validation(format!("{id} has no zone {}", request.zone)));
    };
    if request.led >= zone.led_count {
        return Err(ApiFailure::validation(format!(
            "LED {} is past the end of zone {} ({} LEDs)",
            request.led, request.zone, zone.led_count
        )));
    }
    if let Some(why) = crate::identify::refusal(&device, app.identify.holds_lights()) {
        return Err(ApiFailure::conflict(why));
    }
    let start = app.identify.start(
        device_id,
        request.zone,
        request.led,
        request.count.unwrap_or(1),
        std::time::Instant::now(),
    );
    // Send the first frames now; the ticker repeats them and runs the watchdog.
    let devices = app.devices.read().await.clone();
    if let crate::identify::Tick::Frames(frames) = app.identify.tick(std::time::Instant::now(), &devices) {
        // The push comes first: the line may only say the frame was sent if the writer took it.
        let pushed = app.identify.push(frames);
        crate::identify::log_sent(&device, &pushed);
    }
    if start {
        crate::identify::spawn_ticker(app.clone());
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ---------------------------------------------------------------- white balance (#50)

/// The most devices that may carry a white balance: the config never grows past this.
pub const WHITE_BALANCE_MAX_DEVICES: usize = 128;
/// The longest device fingerprint a white balance is kept for.
pub const WHITE_BALANCE_MAX_ID_LEN: usize = 256;

/// The entries of the config's white balance the API would have accepted: a hand-edited
/// `config.toml` with a NaN or 1.5 gain, an overlong id or more than the cap is trimmed, so
/// the engine, `GET /white-balance` and the API's rules agree.
fn valid_balances(
    config: &canvas_proto::config::ConfigFile,
) -> impl Iterator<Item = (&DeviceId, &WhiteBalance)> {
    config
        .white_balance
        .iter()
        .filter(|(id, wb)| !id.0.is_empty() && id.0.len() <= WHITE_BALANCE_MAX_ID_LEN && wb.is_valid())
        .take(WHITE_BALANCE_MAX_DEVICES)
}

/// The config's white balances as the engine takes them.
pub fn white_balance_map(
    config: &canvas_proto::config::ConfigFile,
) -> std::collections::HashMap<DeviceId, WhiteBalance> {
    valid_balances(config).map(|(id, wb)| (id.clone(), wb.clone())).collect()
}

async fn white_balances(app: &Arc<App>) -> WhiteBalances {
    let store = app.store.read().await;
    WhiteBalances { devices: valid_balances(&store.config).map(|(id, wb)| (id.clone(), wb.clone())).collect() }
}

/// `GET /api/v1/white-balance`.
pub async fn get_white_balance(State(app): State<Arc<App>>) -> Json<WhiteBalances> {
    Json(white_balances(&app).await)
}

/// `PUT /api/v1/devices/{id}/white-balance`.
///
/// Sets one device's gains, saves them and applies them to the next frame. The device need
/// not be connected. A neutral balance is stored as no entry.
pub async fn put_white_balance(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(mut body): Json<serde_json::Value>,
) -> ApiResult<Json<WhiteBalances>> {
    // `WhiteBalance` is also the shape saved in `config.toml`, so it stays lenient for
    // files; the route refuses an unknown field by name (#913 A-256). A field the saved
    // entry holds may be echoed whole: stripped here, and the save merges the saved
    // value back, so a body's `null` never reaches the TOML file (#913 nested).
    let saved_extra = {
        let store = app.store.read().await;
        store
            .config
            .white_balance
            .get(&DeviceId(id.clone()))
            .map(|saved| saved.extra.clone())
            .unwrap_or_default()
    };
    crate::api::strict_object_keys_saved(
        &mut body,
        "white balance",
        &["red", "green", "blue"],
        &saved_extra,
    )?;
    let balance: WhiteBalance = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the white balance does not parse: {e}")))?;
    if !balance.is_valid() {
        return Err(ApiFailure::validation(
            "every white-balance gain must be a number from 0 to 1",
        ));
    }
    set_white_balance(&app, id, balance).await
}

/// `DELETE /api/v1/devices/{id}/white-balance`: back to neutral.
pub async fn delete_white_balance(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<WhiteBalances>> {
    set_white_balance(&app, id, WhiteBalance::neutral()).await
}

async fn set_white_balance(
    app: &Arc<App>,
    id: String,
    mut balance: WhiteBalance,
) -> ApiResult<Json<WhiteBalances>> {
    if id.is_empty() || id.len() > WHITE_BALANCE_MAX_ID_LEN {
        return Err(ApiFailure::validation(format!(
            "a device id is 1..={WHITE_BALANCE_MAX_ID_LEN} bytes"
        )));
    }
    let device_id = DeviceId(id);
    let key = device_id.clone();
    let engine = Arc::clone(&app.engine);
    crate::store_io::store_save_rolled(
        app,
        |store| {
            // Kept so a failed save leaves memory as it was: never ahead of the disk and the engine.
            let before = store.config.white_balance.clone();
            let map = &mut store.config.white_balance;
            if balance.is_neutral() {
                map.remove(&key);
            } else {
                if !map.contains_key(&key) && map.len() >= WHITE_BALANCE_MAX_DEVICES {
                    return Err(ApiFailure::validation(format!(
                        "at most {WHITE_BALANCE_MAX_DEVICES} devices can carry a white balance"
                    )));
                }
                // The nested merge (#913): kept fields the saved entry holds come back
                // under the writer lock, whatever the body said about them.
                if let Some(existing) = map.get(&key) {
                    for (field, value) in &existing.extra {
                        balance.extra.entry(field.clone()).or_insert_with(|| value.clone());
                    }
                }
                map.insert(key.clone(), balance.clone());
            }
            Ok(((), before))
        },
        move |store| {
            store.save_config()?;
            // Applied with the save, under the writer mutex, so two PUTs reach the engine in the
            // order they reach the disk.
            engine.set_white_balance(white_balance_map(&store.config));
            Ok(())
        },
        |before, store, e, _| {
            store.config.white_balance = before;
            ApiFailure::internal(crate::api::unwritten("save the white balance")).logged(e)
        },
    )
    .await?;
    tracing::info!(
        device = %device_id, red = balance.red, green = balance.green, blue = balance.blue,
        "white balance set"
    );
    Ok(Json(white_balances(app).await))
}
