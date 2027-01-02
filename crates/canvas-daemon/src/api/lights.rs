//! The lights routes (Scenes plan, Task 6): `GET /api/v1/lights`,
//! `PATCH /api/v1/lights/{id}` and `DELETE /api/v1/lights/{id}` (#414).
//!
//! A light is the spine's name for a run of LEDs the owner treats as one thing; the hardware map
//! is `lights.json` ([`canvas_proto::scene::LightsFile`]). The list answers every light the file
//! holds with what the editor shows beside it: the LEDs it has now and whether its device is
//! here. A change to a light is saved at once, like every write in the scene model.

use axum::extract::{Path, State};
use axum::Json;
use canvas_proto::api::{EmptiedGroup, LightDeleted, LightPatch, LightView, LightsResponse};
use canvas_adapters::untested::parse_vid_pids;
use canvas_proto::device::{DeviceId, DeviceInfo, ZoneInfo};
use canvas_proto::scene::{Light, GROUP_NAME_MAX};
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::state::App;

/// The biggest light patch the route reads. A patch carries a name of at most [`GROUP_NAME_MAX`]
/// characters, an arrangement and a flag, so this is far more than it needs.
const PATCH_BODY_LIMIT: usize = 16 * 1024;

/// `GET /api/v1/lights`.
///
/// Every light of `lights.json`, in file order, with the LED count it has now and whether its
/// device is connected. A light whose device is absent is listed (it keeps its place in the
/// scenes) with no LEDs.
pub async fn list_lights(State(app): State<Arc<App>>) -> Json<LightsResponse> {
    let devices = app.devices.read().await.clone();
    let lights = app.store.read().await.lights.lights.clone();
    Json(LightsResponse { lights: lights.iter().map(|light| view(light, &devices)).collect() })
}

/// What the editor shows beside a light.
///
/// The LED count is the engine's own (`canvas_core::arrangement::light_led_count`): the run
/// clamped to the zone, capped at `MAX_ZONE_LEDS`, and none for a light whose device or zone is
/// gone. One function instead of a copy, so the count the editor's fit marks read cannot drift
/// from the count the engine plans (#504).
pub fn view(light: &Light, devices: &[DeviceInfo]) -> LightView {
    let device = devices.iter().find(|device| device.id == light.device_id);
    let zone = device.and_then(|device| {
        device.zones.iter().find(|zone| zone.index == light.zone_index)
    });
    let leds = canvas_core::arrangement::light_led_count(light, devices);
    // A zone that shrank below the owner's first LED drops it: there is no notch to show and the
    // light plays from LED 0. The stored value is left alone (a resize back restores it); the
    // engine's own helper applies the same rule at play time (#468).
    let mut shown = light.clone();
    if shown.first_led.is_some_and(|first| first >= leds) {
        shown.first_led = None;
    }
    LightView {
        light: shown,
        led_count: leds,
        connected: device.is_some_and(|device| device.connected),
        label: label(light, device, zone, devices),
    }
}

/// The owner's name, else the device and zone name. A device that is here but has no such zone
/// still names the light, by the device's own name. A device that is not in the list is named by
/// [`gone_device_name`].
fn label(
    light: &Light,
    device: Option<&DeviceInfo>,
    zone: Option<&ZoneInfo>,
    devices: &[DeviceInfo],
) -> String {
    if let Some(name) = light.name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        return name.to_string();
    }
    match (device, zone) {
        (Some(device), Some(zone)) => format!("{} {}", device.name, zone.name),
        (Some(device), None) => device.name.clone(),
        _ => gone_device_name(&light.device_id, devices),
    }
}

/// What a device that is not in the list is called: its id is a system path, which tells a person
/// nothing. A device moved to another USB port comes back under a new id, so one of the same model
/// that is here lends its name; else the USB numbers, which is what a search or a report needs.
fn gone_device_name(id: &DeviceId, devices: &[DeviceInfo]) -> String {
    let usb_ids = |id: &DeviceId| parse_vid_pids(&id.0.to_ascii_uppercase()).first().copied();
    let Some((vid, pid)) = usb_ids(id) else {
        return "Unknown device".to_string();
    };
    match devices.iter().find(|device| usb_ids(&device.id) == Some((vid, pid))) {
        Some(same_model) => same_model.name.clone(),
        None => format!("USB device {vid:04X}:{pid:04X}"),
    }
}

/// `PATCH /api/v1/lights/{id}`.
///
/// `name` left out is unchanged, `name: null` clears it, a string renames the light (trimmed; an
/// empty or over-long one is a 422). `arrangement` and `reversed` are set when given.
/// `kind` is set when given and brings its arrangement with it (a fan is a ring, the others a
/// strip), unless the patch names an arrangement too. `first_led`
/// is set when given: `0` clears it (LED 0 starts the run, as before #468) unless the light runs
/// back, where a stored 0 keeps LED 0 first and a missing one means the old flip; a value at or past
/// the light's current LED count is a 422. The change is saved before it is answered, so a refused
/// save changes nothing and answers 503. A patch that changes nothing is answered without writing
/// the file.
pub async fn patch_light(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> ApiResult<Json<LightView>> {
    // The body is read as bytes, so a body that is not a patch is answered with the API's own
    // error shape (an unknown arrangement, say), not axum's plain text.
    let bytes = crate::api::limited_body(body, PATCH_BODY_LIMIT)?;
    let mut value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiFailure::validation(format!("the body is not a light patch: {e}")))?;
    // A field the saved light holds in `extra` may ride along in a patch that echoes the
    // light whole: accepted and stripped here, so its body value is never
    // trusted as new data; the saved light keeps it. An unknown light has no saved entry,
    // so its patches name only patch fields, and a valid one still answers 404 below.
    let saved_extra = {
        let store = app.store.read().await;
        store
            .lights
            .lights
            .iter()
            .find(|light| light.id == id)
            .map(|light| light.extra.clone())
            .unwrap_or_default()
    };
    crate::api::strict_object_keys_saved(
        &mut value,
        "light patch",
        &["name", "arrangement", "reversed", "kind", "first_led"],
        &saved_extra,
    )?;
    let patch: LightPatch = serde_json::from_value(value)
        .map_err(|e| ApiFailure::validation(format!("the body is not a light patch: {e}")))?;
    crate::unit::on_its_own("changing the light", patch_the_light(app, id, patch)).await
}

/// The change and its replan, on their own task: the apply finishes after the request leaves.
async fn patch_the_light(
    app: Arc<App>,
    id: String,
    patch: LightPatch,
) -> ApiResult<Json<LightView>> {
    // Taken apart field by field: a field added to the patch and used nowhere here is a compiler
    // warning, which clippy refuses (#845).
    let LightPatch { name, arrangement, reversed, kind, first_led } = patch;
    // A kind brings its own shape, unless the patch names one too.
    let arrangement = arrangement.or(kind.map(|kind| kind.arrangement()));

    let devices = app.devices.read().await.clone();
    // A rename changes nothing the engine plays; an arrangement, a direction or a first LED does.
    let replan = arrangement.is_some() || reversed.is_some() || first_led.is_some();
    // The light is found, validated and changed inside the writer-serialised section, on a copy of
    // the store that is published only after lights.json is written. A delete of another light
    // cannot shift an index under the patch, and a refused save changes nothing.
    let (light, saved) = crate::store_io::store_publish(
        &app,
        |store| {
            let Some(index) = store.lights.lights.iter().position(|light| light.id == id) else {
                return Err(ApiFailure::not_found(format!("no light with the id {id}")));
            };
            // A first LED is a physical LED of this light, so it must fit the count the device has
            // now. 0 resets it to None. Validate before any field is changed so a refused patch
            // leaves memory and lights.json as they were (#468).
            // A first LED of 0 clears it, unless the light runs back: a reversed light with no first
            // LED plays the old full flip (position 0 on its last LED), so LED 0 as the first LED of a
            // reversed run has to be stored (#468).
            let reversed_after = reversed.unwrap_or(store.lights.lights[index].reversed);
            let first_led = match first_led {
                None => None,
                Some(0) if !reversed_after => Some(None),
                Some(first) => {
                    let current = &store.lights.lights[index];
                    // The count the light has now, as the engine plans it: the slice, capped.
                    let count = canvas_core::arrangement::light_led_count(current, &devices);
                    if first >= count {
                        return Err(ApiFailure::validation(format!(
                            "a light's first LED must be below its {count} LEDs"
                        )));
                    }
                    Some(Some(first))
                }
            };
            let name = match name {
                None => None,
                Some(None) => Some(None),
                Some(Some(raw)) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        return Err(ApiFailure::validation(
                            "a light's name cannot be empty; clear it with null instead",
                        ));
                    }
                    if trimmed.chars().count() > GROUP_NAME_MAX {
                        return Err(ApiFailure::validation(format!(
                            "a light's name is at most {GROUP_NAME_MAX} characters"
                        )));
                    }
                    Some(Some(trimmed.to_string()))
                }
            };
            let before = store.lights.lights[index].clone();
            let mut changed = before.clone();
            if let Some(name) = name {
                changed.name = name;
            }
            if let Some(arrangement) = arrangement {
                changed.arrangement = arrangement;
            }
            if let Some(kind) = kind {
                changed.kind = Some(kind);
            }
            if let Some(reversed) = reversed {
                changed.reversed = reversed;
            }
            if let Some(first_led) = first_led {
                changed.first_led = first_led;
            }
            // A patch that changes nothing leaves the file alone: the light on disk is still right.
            let saved = changed != before;
            store.lights.lights[index] = changed.clone();
            Ok((changed, saved))
        },
        |store, (_, saved)| {
            if *saved {
                store
                    .save_lights()
                    .map_err(|e| {
                        ApiFailure::service_unavailable(format!(
                            "Couldn't change the light. lights.json could not be written. {}",
                            crate::api::WRITE_NEXT_STEP
                        ))
                        .logged(e)
                    })
            } else {
                Ok(())
            }
        },
    )
    .await?;

    // The engine follows: a new arrangement or direction is a new plan for the light's group.
    if replan && saved {
        // The scene order, then the draft gate: the order every route takes.
        let lock = app.scene.lock().await;
        let _gate = app.draft.gate().lock().await;
        // A takeover (a draft, the onboarding greeting) holds the lights: the scene is not put
        // over it. The change is saved, and it lands when the takeover ends, because its restore
        // applies the active scene.
        if !app.scene.is_taken_over() {
            crate::scenes::apply_with(&app, &lock, false).await;
        }
    } else {
        app.scene.notify();
    }

    if saved {
        tracing::info!(light = %light.id, "a light was changed");
    }
    Ok(Json(view(&light, &devices)))
}

/// `DELETE /api/v1/lights/{id}` (#414).
///
/// Removes a light the daemon never drives — a leftover of an old `lights.json` a device's owner
/// cannot otherwise remove. A light on a driven device is a 409: those go through chain setup.
/// Before anything is written a snapshot of `lights.json` and `scenes.json` is taken; a failure
/// there answers 503 and changes nothing. Then the light leaves `lights.json` and every group, the
/// scenes repair drops a group it left empty, and both files are saved as one set (#681), so a
/// failed save leaves the pair agreeing. The answer names every group that went with it. A failed
/// save restores the in-memory files and answers 503. As with a patch that changes the
/// arrangement, the scene is replanned and published so the editor sees it.
pub async fn delete_light(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<LightDeleted>> {
    crate::unit::on_its_own("removing the light", delete_the_light(app, id)).await
}

/// The delete, snapshot and apply on its own task so they finish after the request leaves.
async fn delete_the_light(app: Arc<App>, id: String) -> ApiResult<Json<LightDeleted>> {
    // The scene order, then the draft gate, then the store: the order every route that writes a
    // scene takes (api/scenes.rs, api/chains.rs). The scene order is held across the whole write
    // below, so a scene PUT that validated against this light cannot write it back after it is
    // gone (#497). This is the same lock the apply at the end uses, so it is taken once here.
    let lock = app.scene.lock().await;
    let _gate = app.draft.gate().lock().await;

    // The cheap refusals first, from a read of the store: a light that is not there, or one on a
    // driven device, answers before any file is touched. The light is found again inside the
    // writer-serialised section below, so this read decides nothing about what is written.
    let home = {
        let store = app.store.read().await;
        let Some(light) = store.lights.lights.iter().find(|light| light.id == id) else {
            return Err(ApiFailure::not_found(format!("no light with the id {id}")));
        };
        // A light on a device the daemon drives is removed through chain setup, never here.
        if !crate::is_never_driven(&light.device_id) {
            return Err(ApiFailure::conflict(format!(
                "the light {id} is on a device the daemon drives; remove it through chain setup"
            )));
        }
        store.home.clone()
    };
    // The snapshot is taken BEFORE any write: the folder holds the owner's files exactly as
    // they were, so this removal can be undone by hand. Without it, nothing is removed. It copies
    // files, so it runs on a blocking thread with no store guard held.
    let snapshot = tokio::task::spawn_blocking(move || {
        crate::storage::snapshot_required(
            &home,
            "before-removing-a-light",
            &[canvas_proto::scene::LIGHTS_FILE, canvas_proto::scene::SCENES_FILE],
        )
    })
    .await
    .map_err(|e| ApiFailure::service_unavailable(format!("the light was not removed: {e}")))?;
    if let Err(e) = snapshot {
        return Err(ApiFailure::service_unavailable(crate::api::unwritten(
            "back up your files, so the light was not removed",
        ))
        .logged(e));
    }
    let target = id.clone();
    let (removed, emptied) = crate::store_io::store_save_rolled(
        &app,
        move |store| {
            // Found by id here, under the writer mutex: an index from before a concurrent delete
            // or patch would name a different light.
            let Some(index) = store.lights.lights.iter().position(|light| light.id == target) else {
                return Err(ApiFailure::not_found(format!("no light with the id {target}")));
            };
            let mut lights = store.lights.clone();
            let mut scenes = store.scenes.clone();
            let removed = lights.lights.remove(index);
            // The light leaves every group. A group it leaves empty is named in the answer; the
            // repair below drops it, as it drops any other empty group.
            let mut emptied: Vec<EmptiedGroup> = Vec::new();
            for scene in &mut scenes.scenes {
                let mut changed = false;
                for group in &mut scene.groups {
                    if group.members.iter().any(|member| member == &target) {
                        group.members.retain(|member| member != &target);
                        changed = true;
                        if group.members.is_empty() {
                            emptied.push(EmptiedGroup {
                                scene_id: scene.id.clone(),
                                group_id: group.id.clone(),
                                name: group.name.clone(),
                            });
                        }
                    }
                }
                // Every server-side scene write moves the rev, so a PUT still holding the old one
                // is refused as stale (409) instead of writing over this change (#497).
                if changed {
                    scene.rev += 1;
                }
            }
            // The light was taken out by its id above. Any other member that names no light stays:
            // it can be one that a damaged `lights.json` lost, which the owner may restore (#1113).
            let _changes = crate::scenes::repair_keeping_unknown(&mut scenes, &lights, true);
            // Kept so a failed save leaves memory as it was: never ahead of the disk and the engine.
            let before_lights = std::mem::replace(&mut store.lights, lights);
            let before_scenes = std::mem::replace(&mut store.scenes, scenes);
            Ok(((removed, emptied), (before_lights, before_scenes)))
        },
        // Both files are one set: a reported error leaves the pair as it was, with no best-effort
        // rewrite of `lights.json` that can fail too (#681).
        |store| store.save_lights_and_scenes(),
        |(before_lights, before_scenes), store, e, _| {
            store.lights = before_lights;
            store.scenes = before_scenes;
            ApiFailure::service_unavailable(crate::api::unwritten("remove the light")).logged(e)
        },
    )
    .await?;

    // The scene changed, so it is replanned and published the way a patch that changes the
    // arrangement is: the editor sees the light gone and its groups repaired. The scene order is
    // already held from before the store write; it is reused here, not taken again (#497).
    if !app.scene.is_taken_over() {
        crate::scenes::apply_with(&app, &lock, false).await;
    }
    app.scene.notify();

    tracing::info!(light = %removed.id, "a light was removed");
    Ok(Json(LightDeleted { ok: true, id: removed.id, emptied_groups: emptied }))
}
