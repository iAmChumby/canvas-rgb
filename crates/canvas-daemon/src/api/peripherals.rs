//! The peripheral routes: `GET /peripherals`, `GET /peripherals/{id}`, `PATCH /peripherals/{id}`
//! `PUT /peripherals/{id}/access` and `GET /peripherals/{id}/read` (the stage of a read that is open).
//!
//! The rule that shapes every route: the daemon never opens a peripheral it was not told to.
//! The enumeration opens nothing, a read happens only while reads are on for that device id,
//! and a write only while writes are on. What the daemon may do with a device is saved in
//! `peripherals.json` (see `crate::peripherals`).

use axum::extract::{Path, RawQuery, State};
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::device::DeviceId;
use canvas_proto::peripheral::{
    CreateProfileRequest, CreateProfileResponse, PeripheralAccess, PeripheralDetail,
    PeripheralInfo, PeripheralsResponse, ReadProgress,
};
use canvas_proto::props::Props;
use canvas_proto::traits::AdapterError;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::peripherals::{no_longer_there, user_words, NOT_READ_YET, READS_OFF};
use crate::state::App;

/// A link failure during a write may have left the device only partly changed. A plain
/// "stopped answering" is not enough then: the person has to know to press Read again (#572).
const PARTIAL_WRITE: &str =
    "The device stopped answering during the change. The change may be incomplete. Press Read again to see what the device holds.";

/// The most devices whose access may be saved: `peripherals.json` never grows past this. The
/// white balance map keeps the same cap (`api/devices.rs`).
pub const PERIPHERAL_ACCESS_MAX_DEVICES: usize = 128;
/// The longest device id an access is saved for. The white balance map keeps the same cap
/// (`api/devices.rs`).
pub const PERIPHERAL_ACCESS_MAX_ID_LEN: usize = 256;

/// The name a person knows a device by, for a refusal that names it (#572).
fn name_of(info: Option<&PeripheralInfo>) -> String {
    info.map(|info| info.name.clone()).unwrap_or_else(|| "this device".to_string())
}

/// `GET /api/v1/peripherals`. Every peripheral the adapters see.
///
/// The enumeration opens nothing: a listed peripheral is not one the daemon may touch. An open
/// pad's battery comes from its own input reports, read passively (#566).
pub async fn list_peripherals(State(app): State<Arc<App>>) -> Json<PeripheralsResponse> {
    let found = app.peripherals.discover().await;
    let peripherals = app.peripherals.with_batteries(found).await;
    Json(PeripheralsResponse { peripherals })
}

/// Reads `?fresh=` from the raw query: `true` or `1` reads the device even when the daemon keeps
/// its values; `false`, `0` or no `fresh` is the plain read. Any other value, or `fresh` given
/// twice, is a validation error in the API's JSON shape (a typed extractor would answer with
/// axum's plain-text 400).
fn parse_fresh(query: Option<&str>) -> Result<bool, ApiFailure> {
    crate::api::parse_flag(query, "fresh")
}

/// `GET /api/v1/peripherals/{id}`: what the device is, what it has and what it holds now.
///
/// A plain GET never reads the device (#127): the values are the ones the daemon kept from the
/// last read, with the writes since merged in, loaded from `peripheral-values.json` at start so
/// also the first open after a restart reads nothing. With nothing kept the values are empty
/// and `problem` says they have not been read yet; the idle background refresh reads them when
/// the person is away. `?fresh=true` is the person's **Read again** and does read now.
///
/// The schema is always there. The values are served only while reads are on for this id;
/// otherwise they are empty and `problem` says why. A fresh read that fails leaves the values
/// empty too, and `problem` says in plain words what happened ([`user_words`]).
///
/// A connection that carries no settings (a pad over Bluetooth) answers a schema with no
/// sections, no values and the reason in `problem`, and the device is not read. A pad with no
/// saved profile answers the same way, but `?fresh=true` does read it again (#1089).
pub async fn get_peripheral(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> ApiResult<Json<PeripheralDetail>> {
    let fresh = parse_fresh(query.as_deref())?;
    let device = DeviceId(id.clone());
    let access = app.store.read().await.peripherals.access(&device);
    let info = find_info(&app, &device)
        .await
        .ok_or_else(|| ApiFailure::not_found(no_longer_there("The device")))?;
    let (mut schema, mut full_schema, mut unavailable, recheckable) =
        app.peripherals.describe_reach_with_kept(&device).await.map_err(adapter_failure)?;
    let read = if fresh && access.reads && (unavailable.is_none() || recheckable) {
        let read = app.peripherals.read_fresh_stamped(&device).await;
        // Described again: the read may have found, or ended, a reason for no settings.
        (schema, full_schema, unavailable, _) =
            app.peripherals.describe_reach_with_kept(&device).await.map_err(adapter_failure)?;
        Some(read)
    } else {
        None
    };
    let (schema, values, problem, read_at_ms, read_from) = if let Some(why) = unavailable {
        // Nothing to write on this connection. If values were read earlier over a working
        // connection (and reads are still on), keep showing them disabled with their original
        // read time and connection (#1155).
        if !recheckable && access.reads {
            if let Some((values, read_at_ms, read_from)) = app.peripherals.kept_record(&device) {
                (full_schema, values, Some(why.to_string()), Some(read_at_ms), read_from)
            } else {
                (schema, Props::new(), Some(why.to_string()), None, None)
            }
        } else {
            (schema, Props::new(), Some(why.to_string()), None, None)
        }
    } else if access.reads {
        match read {
            Some(Ok((values, read_at_ms))) => {
                let read_from = app
                    .peripherals
                    .kept_record(&device)
                    .and_then(|(_, _, from)| from)
                    .or(info.connection);
                (schema, values, None, Some(read_at_ms), read_from)
            }
            Some(Err(error)) => {
                tracing::warn!(device = %id, error = %error, "the peripheral did not answer the read");
                if let Some((values, read_at_ms, read_from)) = app.peripherals.kept_record(&device) {
                    (full_schema, values, Some(user_words(&error)), Some(read_at_ms), read_from)
                } else {
                    (schema, Props::new(), Some(user_words(&error)), None, None)
                }
            }
            None => match app.peripherals.kept_record(&device) {
                Some((values, read_at_ms, read_from)) => {
                    (full_schema, values, None, Some(read_at_ms), read_from)
                }
                None => (schema, Props::new(), Some(NOT_READ_YET.to_string()), None, None),
            },
        }
    } else {
        (schema, Props::new(), Some(READS_OFF.to_string()), None, None)
    };
    // Values that are shown but cannot be changed are marked so and say why (#1205), also values
    // kept from before this connection read the device. A problem of the read itself comes first.
    // While the device is away the sentence that asks for a read is not shown, since a read cannot
    // be done then.
    let shown = access.reads && unavailable.is_none();
    let blocked = if shown { app.peripherals.changes_blocked(&device).await } else { None };
    let (schema, problem) = match blocked {
        Some(why) => {
            let mut schema = schema;
            schema.read_only =
                schema.sections.iter().flat_map(|s| &s.properties).map(|p| p.key.clone()).collect();
            (schema, problem.or_else(|| info.connected.then(|| why.to_string())))
        }
        None => (schema, problem),
    };
    // A note about a change the controller did not keep (#1205) stands beside any problem: on a
    // blank pad the no-profile sentence stays the reason and the note is shown separately. It
    // lasts until the app restarts.
    let change_note = if access.reads {
        app.peripherals.change_note(&device).await.map(str::to_string)
    } else {
        None
    };
    Ok(Json(PeripheralDetail {
        info,
        schema,
        values,
        access,
        problem,
        change_note,
        read_at_ms,
        read_from,
    }))
}

/// `PATCH /api/v1/peripherals/{id}`: writes the given keys to the device.
///
/// Refused with 422 `validation` while config writes are off for this device, and nothing is
/// sent. The adapter's own validation refuses an unknown key, a read-only key and a value out
/// of range, and nothing is sent then either.
pub async fn patch_peripheral(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(props): ObjectJson<Props>,
) -> ApiResult<Json<Props>> {
    let device = DeviceId(id.clone());
    let access = app.store.read().await.peripherals.access(&device);
    // The name comes from the enumeration, so a refusal names the device a person can see rather
    // than the id in the URL (#572).
    let info = find_info(&app, &device).await;
    let name = name_of(info.as_ref());
    if !access.writes {
        return Err(ApiFailure::validation(format!(
            "Changes are off for {name}. Turn on Change first."
        )));
    }
    if !access.reads {
        // A saved access that says otherwise is broken: a write needs the device open.
        return Err(ApiFailure::validation(format!(
            "Changes need reads for {name}. Turn on Read first."
        )));
    }
    let Some(info) = info else {
        return Err(ApiFailure::not_found(no_longer_there("The device")));
    };
    // Refuse writes over a connection that cannot change settings before reaching the adapter (#1155).
    if let Some(conn) = info.connection {
        if info
            .connections
            .iter()
            .any(|c| c.kind == conn && !c.change_settings)
        {
            let (_, unavailable, _) =
                app.peripherals.describe_reach(&device).await.map_err(adapter_failure)?;
            let message = unavailable
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!(
                        "{name} cannot change settings over {}.",
                        conn.label()
                    )
                });
            return Err(ApiFailure::validation(message));
        }
    }
    // A write failure is told in the adapter's own words when it has them, and with the
    // partial-change warning when the link failed mid-write (#572). The write and the bookkeeping
    // that follows it run on a task of their own, so a client that leaves while the reports go out
    // still leaves the remembered values matching the device, and a second write waits its turn.
    let write_app = Arc::clone(&app);
    let write_device = device.clone();
    let write_props = props.clone();
    crate::unit::on_its_own("writing the peripheral settings", async move {
        write_app
            .peripherals
            .write(&write_device, &write_props)
            .await
            .map_err(write_failure)
    })
    .await?;
    tracing::info!(
        device = %id,
        keys = ?props.keys().collect::<Vec<_>>(),
        "the peripheral settings were written"
    );
    Ok(Json(props))
}

/// `PUT /api/v1/peripherals/{id}/access`: what the daemon may do with this device.
///
/// The access is saved per device id in `peripherals.json`. `writes` without `reads` is a
/// validation error: a write patches what the device last reported, so the device has to be
/// read first. Turning reads off closes the device, so the vendor app can take it back.
///
/// The caps apply to a NEW id only (#684): a device id is 1..=[`PERIPHERAL_ACCESS_MAX_ID_LEN`]
/// bytes, and the map holds at most [`PERIPHERAL_ACCESS_MAX_DEVICES`] devices. A file that
/// already holds longer ids or more entries still loads, and each entry in it can still be
/// changed and switched off; only a new id is refused, so a script with the API token cannot
/// grow `peripherals.json` past the daemon's read cap. An access of both off removes the entry:
/// a missing id already means both off.
pub async fn put_peripheral_access(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(mut body): Json<serde_json::Value>,
) -> ApiResult<Json<PeripheralAccess>> {
    // `PeripheralAccess` is also the shape saved in `peripherals.json`, so it stays
    // lenient for files; the route refuses an unknown field by name (#913 A-256). A
    // field the saved entry holds in `extra` may be echoed back whole:
    // stripped here, merged back by `PeripheralsFile::set`'s call below.
    let saved_extra = app
        .store
        .read()
        .await
        .peripherals
        .access(&DeviceId(id.clone()))
        .extra
        .clone();
    crate::api::strict_object_keys_saved(
        &mut body,
        "peripheral access",
        &["reads", "writes"],
        &saved_extra,
    )?;
    let access: PeripheralAccess = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the peripheral access does not parse: {e}")))?;
    if access.writes && !access.reads {
        return Err(ApiFailure::validation(
            "Changes need reads as well. Turn on Read first.",
        ));
    }
    let device = DeviceId(id.clone());
    crate::unit::on_its_own("saving the peripheral access", async move {
        // The access is saved first: it is what the daemon may do from now on, whether or not the
        // device answers right now.
        // Published to memory only after the file is written: an access that failed to save never
        // takes effect, which is the fail-closed direction.
        let key = device.clone();
        // The answer is the access as stored (#913), kept fields included, not the stripped body.
        let stored = crate::store_io::store_publish(
            &app,
            |store| {
                // The decision runs under the writer mutex, so two PUTs cannot both find the map
                // below the cap and then both store a new id. The caps are for a new id: an entry
                // already in the file may hold a longer id or sit over the cap and still be changed.
                let is_new = !store.peripherals.peripherals.contains_key(&key.0);
                if is_new && (key.0.is_empty() || key.0.len() > PERIPHERAL_ACCESS_MAX_ID_LEN) {
                    return Err(ApiFailure::validation(format!(
                        "a device id is 1..={PERIPHERAL_ACCESS_MAX_ID_LEN} bytes"
                    )));
                }
                let stores_an_entry = access.reads || access.writes;
                if is_new
                    && stores_an_entry
                    && store.peripherals.peripherals.len() >= PERIPHERAL_ACCESS_MAX_DEVICES
                {
                    return Err(ApiFailure::validation(format!(
                        "at most {PERIPHERAL_ACCESS_MAX_DEVICES} devices can carry an access"
                    )));
                }
                store.peripherals.set(&key, access.clone());
                Ok(store.peripherals.access(&key))
            },
            |store, _stored| {
                store.save_peripherals().map_err(|e| {
                    ApiFailure::internal(
                        "The change could not be saved. Save diagnostics in Help and About to report why.",
                    )
                    .logged(e)
                })
            },
        )
        .await?;
        // Then the hardware follows it.
        match app.peripherals.apply(&device, access.clone()).await {
            Ok(()) => {
                // An explicit switch off drops kept values even when the device is offline after a restart (#1155).
                if !access.reads {
                    app.peripherals.forget_read(&device).await;
                }
            }
            Err(AdapterError::UnknownDevice(_)) => {
                if !access.reads {
                    app.peripherals.forget_read(&device).await;
                }
                // The device is not here. The access is saved and applies when it comes back.
                tracing::info!(device = %id, "the peripheral is not here; the access is saved for later");
            }
            Err(error) => {
                tracing::warn!(device = %id, error = %error, "the peripheral could not be opened");
                return Err(ApiFailure::internal(format!(
                    "The access is saved, but the device could not be opened. {}",
                    user_words(&error)
                )));
            }
        }
        tracing::info!(device = %id, reads = access.reads, writes = access.writes, "the peripheral access was saved");
        Ok(Json(stored))
    })
    .await
}

/// `GET /api/v1/peripherals/{id}/read`: the stage of the read of this device that is open now.
///
/// It answers at once and never waits on the device or on the adapters' lock, so it can be asked
/// while `GET /peripherals/{id}` is still waiting for a sleeping mouse. An id that is not reading
/// (or not a device) is `idle`.
pub async fn get_peripheral_read(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> Json<ReadProgress> {
    Json(app.peripherals.read_progress(&DeviceId(id)))
}

/// What a created profile is reported as (#1205). The read-back after the write sees the
/// controller's memory, so only a restart of the controller shows that it kept the profile.
const CREATED: &str = "Saved. Turn the controller off and on to check that it kept it.";

/// `POST /api/v1/peripherals/{id}/profile`: creates a first saved profile on a controller whose
/// fresh read shows a blank image (#1172).
///
/// Refused with 422 while reads or writes are off, or on a connection that cannot change settings.
/// Refused with 409 if another create is already running. Saves and reads back a copy of what was
/// on the controller before writing anything.
pub async fn post_peripheral_create_profile(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> ApiResult<Json<CreateProfileResponse>> {
    let req: CreateProfileRequest = if body.iter().all(|b| b.is_ascii_whitespace()) {
        CreateProfileRequest::default()
    } else {
        let value: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| ApiFailure::validation(format!("the request body does not parse: {e}")))?;
        crate::api::strict_object_keys(&value, "create profile", &["dry_run"])?;
        serde_json::from_value(value)
            .map_err(|e| ApiFailure::validation(format!("the request body does not parse: {e}")))?
    };
    let device = DeviceId(id.clone());
    let access = app.store.read().await.peripherals.access(&device);
    let info = find_info(&app, &device).await;
    let name = name_of(info.as_ref());
    if !access.writes {
        return Err(ApiFailure::validation(format!(
            "Changes are off for {name}. Turn on Change first."
        )));
    }
    if !access.reads {
        return Err(ApiFailure::validation(format!(
            "Changes need reads for {name}. Turn on Read first."
        )));
    }
    let Some(info) = info else {
        return Err(ApiFailure::not_found(no_longer_there("The device")));
    };
    if let Some(conn) = info.connection {
        if info
            .connections
            .iter()
            .any(|c| c.kind == conn && !c.change_settings)
        {
            let (_, unavailable, _) =
                app.peripherals.describe_reach(&device).await.map_err(adapter_failure)?;
            let message = unavailable.map(str::to_string).unwrap_or_else(|| {
                format!("{name} cannot create a profile over {}.", conn.label())
            });
            return Err(ApiFailure::validation(message));
        }
    }
    let create_app = Arc::clone(&app);
    let create_device = device.clone();
    let dry_run = req.dry_run;
    let (mode, backup) = crate::unit::on_its_own("creating the first controller profile", async move {
        create_app
            .peripherals
            .create_profile(&create_device, dry_run)
            .await
            .map_err(|error| match &error {
                AdapterError::Unsupported(msg)
                    if *msg == canvas_adapters::eightbitdo_ultimate2::CREATE_IN_PROGRESS =>
                {
                    ApiFailure::conflict((*msg).to_string())
                }
                _ => write_failure(error),
            })
    })
    .await?;
    let message = if dry_run {
        format!(
            "Ready to save a default profile for the mode the controller is in ({mode}). Nothing was written."
        )
    } else if let Some(ref backup_name) = backup {
        format!(
            "{CREATED} The old image was saved to peripheral-backups/{backup_name}."
        )
    } else {
        CREATED.to_string()
    };
    Ok(Json(CreateProfileResponse {
        created: !dry_run,
        mode,
        backup,
        message,
    }))
}

/// The peripheral with this id, as the last enumeration found it.
///
/// The enumeration is refreshed when the id is not in it, so a device that was plugged in
/// after the last one is still found.
async fn find_info(app: &App, device: &DeviceId) -> Option<PeripheralInfo> {
    let found = app.peripherals.discover().await;
    if let Some(info) = found.iter().find(|i| &i.id == device) {
        return Some(info.clone());
    }
    app.peripherals
        .discover_now()
        .await
        .into_iter()
        .find(|i| &i.id == device)
}

/// The API error for an adapter error.
///
/// A refusal (a key the device does not have, a read-only key, a value out of range) is the
/// caller's mistake, so it is a 422. A device that is not there is a 404. Anything else is the
/// device's fault, so it is a 500.
fn adapter_failure(error: AdapterError) -> ApiFailure {
    // One function turns an adapter error into the words a person reads, on the write path as on
    // the read path. The id, the zone and the link error belong in the log, not in the answer
    // (#572).
    let message = user_words(&error);
    failure_with(error, message)
}

/// The words for an adapter error from a write. An adapter that wrote a sentence for the person
/// keeps it; a bare `Io` may have left the device partly changed, so it also says to press Read
/// again (#572).
fn write_failure(error: AdapterError) -> ApiFailure {
    let message = match &error {
        AdapterError::Io(_) if canvas_adapters::write_failure::write_words(&error).is_none() => {
            PARTIAL_WRITE.to_string()
        }
        _ => user_words(&error),
    };
    failure_with(error, message)
}

/// The status of an adapter failure, with the message already written for the person.
fn failure_with(error: AdapterError, message: String) -> ApiFailure {
    match error {
        AdapterError::UnknownDevice(id) => {
            tracing::warn!(device = %id.0, "the peripheral is not here");
            ApiFailure::not_found(message)
        }
        AdapterError::Protocol(_) | AdapterError::Unsupported(_) | AdapterError::NotConnected => {
            ApiFailure::validation(message)
        }
        AdapterError::Zone { device, zone, reason } => {
            tracing::warn!(device = %device.0, zone, reason, "the peripheral zone failed");
            ApiFailure::internal(message)
        }
        AdapterError::Io(cause) => {
            tracing::warn!(error = %cause, "the peripheral link failed");
            ApiFailure::internal(message)
        }
    }
}
