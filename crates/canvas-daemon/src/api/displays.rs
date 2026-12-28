//! The numeric display routes. A config is validated FIRST, saved to `displays.json`, and then the
//! display task starts writing it. A DELETE removes the config, stops the writes and closes the
//! device. A display with no saved config is never opened (see `crate::displays`).
//!
//! `GET /displays` also lists the displays the adapter finds that have no saved config, with a
//! default config, so the editor can set them up. Listing one is not driving it: it is still
//! never opened or written.

use axum::extract::{Path, Query, State};
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::api::{DisplayStatus, SetDisplayValue};
use canvas_proto::device::DeviceId;
use canvas_proto::display::{DisplayConfig, DisplayInfo, DisplaySource};
use canvas_proto::rev::WriteQuery;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult, WriteFailure};
use crate::displays::{default_config, validate};
use crate::state::App;

/// What a configured display that the enumeration has not found reports.
fn not_found_info(config: &DisplayConfig) -> DisplayInfo {
    DisplayInfo {
        id: config.device.clone(),
        name: "display not found".into(),
        digits: 0,
        max_decimals: config.decimals,
        modes: Vec::new(),
        connected: false,
        blocked_by: None,
    }
}

/// The vendor app holding the display, from the poll loop's own process check (#14). Only a
/// display with a saved config is polled, so only those can report it; the rest say `None`.
fn blocked_by(vendor_blocked: bool) -> Option<String> {
    vendor_blocked.then(|| crate::displays::VENDOR_NAME.to_string())
}

/// `GET /api/v1/displays`. Every saved config, with what the display shows now, and every display
/// the adapter finds that has no saved config, with a default config.
///
/// The enumeration runs on demand and is cached for a few seconds (`crate::displays`), so a page
/// that polls does not enumerate on every request. It opens nothing: a display with no saved
/// config is listed, never driven.
pub async fn list_displays(State(app): State<Arc<App>>) -> Json<Vec<DisplayStatus>> {
    let configs = app.store.read().await.displays.displays.clone();
    let found = app.displays.discover().await;
    let runtime = app.displays.runtime.read().await;
    let mut list: Vec<DisplayStatus> = Vec::with_capacity(configs.len() + found.len());
    for config in configs.iter() {
        // The fresh enumeration first, the task's own second: both are the same adapter.
        let info = found
            .iter()
            .chain(runtime.found.iter())
            .find(|f| f.id == config.device)
            .map(|f| DisplayInfo { connected: runtime.connected, blocked_by: blocked_by(runtime.vendor_blocked), ..f.clone() })
            .unwrap_or_else(|| not_found_info(config));
        // A blank is reported as `shown: None`, not as a value with no number.
        let shown = runtime.shown.get(&config.device).filter(|v| v.value.is_some()).copied();
        list.push(DisplayStatus { info, config: config.clone(), shown, saved: Some(true) });
    }
    // The displays that are here but have no saved config: listed with a default config, so the
    // editor can save one. They are never opened or written (the task drives a display only
    // while it has a saved config).
    for info in found.iter().filter(|i| !configs.iter().any(|c| c.device == i.id)) {
        list.push(DisplayStatus {
            info: DisplayInfo { connected: false, blocked_by: None, ..info.clone() },
            config: default_config(info.id.clone()),
            shown: None,
            saved: Some(false),
        });
    }
    Json(list)
}

/// `PUT /api/v1/displays/{id}`. The body is a [`DisplayConfig`] for that device.
///
/// 422 `validation` for a config that does not match the path, a decimal count other than 0 or 1,
/// or a fan RPM with decimals. Saving is atomic; the task starts writing at its next pass.
/// `?expected_rev=N` names the `rev` the config was made from: a save from an older one is 409
/// with `error` `stale` and the saved config in `current`, and nothing is written (#473). The
/// answer carries the `rev` it was saved at.
pub async fn put_display(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<WriteQuery>,
    Json(mut body): Json<serde_json::Value>,
) -> Result<Json<DisplayConfig>, WriteFailure> {
    // `DisplayConfig` is also the shape saved in `displays.json`, so it stays lenient
    // for files; the route refuses an unknown field by name (#913 A-256). A field the
    // saved config holds in `extra` may be echoed back whole: stripped
    // here, merged back in `put_the_display`.
    let saved_extra = {
        let store = app.store.read().await;
        store
            .displays
            .displays
            .iter()
            .find(|config| config.device.0 == id)
            .map(|config| config.extra.clone())
            .unwrap_or_default()
    };
    crate::api::strict_object_keys_saved(
        &mut body,
        "display",
        &["device", "source", "unit", "decimals", "blink_above", "rev"],
        &saved_extra,
    )?;
    let config: DisplayConfig = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the display config does not parse: {e}")))?;
    validate(&id, &config).map_err(ApiFailure::validation)?;
    crate::unit::on_its_own("saving the display config", put_the_display(app, id, query, config)).await
}

/// The save and its wake, on its own task: the wake happens after the request leaves.
async fn put_the_display(
    app: Arc<App>,
    id: String,
    query: WriteQuery,
    config: DisplayConfig,
) -> Result<Json<DisplayConfig>, WriteFailure> {
    let persisted = config.clone();
    // The config is published to memory only after the file is written: a failed save changes
    // nothing (`GET` and the display task see what they saw before the PUT).
    // The answer is the config as stored (#913), kept fields included, not the stripped body.
    // The `rev` is checked under the store write lock the save holds, so two windows cannot both
    // start from the same config: the one that read the older rev is `stale` and nothing is
    // written (#473). A `rev` in the body is ignored.
    let outcome = crate::store_io::store_publish(
        &app,
        |store| {
            let saved_rev = store
                .displays
                .displays
                .iter()
                .find(|c| c.device == persisted.device)
                .map(|c| c.rev);
            let rev = canvas_proto::rev::check_rev(query.expected_rev, saved_rev).map_err(|_| {
                ApiFailure::new(
                    axum::http::StatusCode::CONFLICT,
                    canvas_proto::api::error_codes::STALE,
                    "the display config is stale",
                )
            })?;
            let outcome = match store.displays.displays.iter_mut().find(|c| c.device == persisted.device) {
                Some(existing) => {
                    // The replacement keeps the saved config's fields this build does not
                    // know (#913); the body's own values win where both name one.
                    let mut next = persisted.clone();
                    for (key, value) in &existing.extra {
                        next.extra.entry(key.clone()).or_insert_with(|| value.clone());
                    }
                    // The same config again (a client that PUTs on a timer) saves at the rev it
                    // already has: nothing changed, so nothing is written or woken.
                    let mut unchanged = next.clone();
                    unchanged.rev = existing.rev;
                    if *existing == unchanged {
                        (false, existing.clone())
                    } else {
                        next.rev = rev;
                        *existing = next;
                        (true, existing.clone())
                    }
                }
                None => {
                    let mut next = persisted.clone();
                    next.rev = rev;
                    store.displays.displays.push(next.clone());
                    (true, next)
                }
            };
            Ok(outcome)
        },
        |store, (changed, _)| {
            if *changed {
                store.save_displays().map_err(|e| {
                    ApiFailure::internal(
                        "Couldn't save this display's settings. Windows would not let canvas-rgb \
                         write its settings file. Press Save to try again. If it keeps failing, \
                         report the problem.",
                    )
                    .logged(e)
                })
            } else {
                Ok(())
            }
        },
    )
    .await;
    let (changed, stored) = match outcome {
        Ok(outcome) => outcome,
        Err(failure) if failure.code == canvas_proto::api::error_codes::STALE => {
            let store = app.store.read().await;
            return Err(match store.displays.displays.iter().find(|c| c.device.0 == id) {
                Some(current) => WriteFailure::changed("display", current),
                None => WriteFailure::removed("display"),
            });
        }
        Err(failure) => return Err(WriteFailure::Api(failure)),
    };
    // Only a real change wakes the task and drops its retry pacing. A repeated PUT of the same
    // config (a client that PUTs on a timer) must not reset a backoff in progress.
    if changed {
        app.displays.changed();
    }
    tracing::info!(device = %id, source = ?config.source, "the display config was saved");
    Ok(Json(stored))
}

/// `DELETE /api/v1/displays/{id}`. Removes the saved config, stops writing and closes the device so
/// the vendor app can take it back. 404 `not_found` when the display has no saved config.
pub async fn delete_display(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let device_id = id.clone();
    crate::unit::on_its_own("removing the display config", delete_the_display(app, id)).await?;
    Ok(Json(serde_json::json!({ "ok": true, "device_id": device_id })))
}

/// The delete and the close, on their own task: the device closes after the request leaves.
async fn delete_the_display(app: Arc<App>, id: String) -> ApiResult<()> {
    let device = DeviceId(id.clone());
    let key = device.clone();
    let label = id.clone();
    crate::store_io::store_publish(
        &app,
        |store| {
            let position = store
                .displays
                .displays
                .iter()
                .position(|c| c.device == key)
                .ok_or_else(|| ApiFailure::not_found(format!("no saved config for display {label}")))?;
            store.displays.displays.remove(position);
            Ok(())
        },
        |store, ()| {
            store.save_displays().map_err(|e| {
                ApiFailure::internal(
                    "Couldn't remove this display's settings. Windows would not let canvas-rgb \
                     write its settings file. Press Stop and forget to try again. If it keeps failing, \
                     report the problem.",
                )
                .logged(e)
            })
        },
    )
    .await?;
    app.displays.changed();

    // The task holds the adapter for each enumerate, connect and write. Taking the lock here waits
    // out any write in flight; the config is already gone, so no later pass writes this display.
    // The runtime is cleaned up only after that wait, so a write that was in flight cannot put
    // `shown` back afterwards.
    let still_saved = app.store.read().await.displays.displays.iter().any(|c| c.device == device);
    let mut adapter = app.displays.adapter.lock().await;
    if !still_saved {
        if let Err(e) = adapter.disconnect().await {
            tracing::warn!(device = %id, error = %e, "the display did not close cleanly");
        }
    }
    {
        let mut runtime = app.displays.runtime.write().await;
        runtime.shown.remove(&device);
        runtime.api.remove(&device);
        runtime.refusing.remove(&device);
        if !still_saved {
            runtime.connected = false;
        }
    }
    drop(adapter);
    tracing::info!(device = %id, "the display config was removed");
    Ok(())
}

/// `PUT /api/v1/displays/{id}/value`. The number a display with `DisplaySource::Api` shows.
///
/// 404 `not_found` when neither a saved config nor an enumerated display has that id. 422
/// `validation` when the display's saved source is not `api`, or the value is not a finite number.
/// `value: null` means "no value": the display keeps what it shows, because no blank packet is
/// sent until blanking is proven on hardware (see `crate::displays`).
pub async fn put_display_value(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(body): ObjectJson<SetDisplayValue>,
) -> ApiResult<Json<SetDisplayValue>> {
    if body.value.is_some_and(|v| !v.is_finite()) {
        return Err(ApiFailure::validation("the value must be a finite number"));
    }
    let device = DeviceId(id.clone());
    let saved_source = app
        .store
        .read()
        .await
        .displays
        .displays
        .iter()
        .find(|c| c.device == device)
        .map(|c| c.source.clone());
    let mut runtime = app.displays.runtime.write().await;
    match saved_source {
        Some(DisplaySource::Api) => {}
        Some(_) => {
            return Err(ApiFailure::validation(format!(
                "display {id} is not set to the api source, so a value does not show"
            )))
        }
        None if runtime.found.iter().any(|f| f.id == device) => {}
        None => return Err(ApiFailure::not_found(format!("no display with the id {id}"))),
    }
    runtime.api.insert(device, body.value);
    Ok(Json(body))
}
