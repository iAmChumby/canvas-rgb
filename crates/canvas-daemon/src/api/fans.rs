//! The fan routes. The daemon validates; the service does the work.
//!
//! Every write is validated with `canvas_proto::fans::validate_mode` or
//! `validate_profile` FIRST, so a value below the floor is refused with 422
//! `validation` before the daemon says anything to the service.

use axum::extract::{Path, Query, State};
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::api::{FanProfileName, PutFanHot, PutGpuFansWithoutBoard};
use canvas_proto::config::FansFile;
use canvas_proto::fans::{
    hot_limit_status, validate_hot_limits, validate_mode, validate_profile, FanMode, FanProfile, FansStatus,
    HotKind, HotLimitStatus,
};
use canvas_proto::rev::WriteQuery;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult, WriteFailure};
use crate::state::App;

/// The store's home and whether `fans.last.toml` could not be read at start (#626). Taken before
/// the `fans_last` lock, the order every fans route keeps: the store's home first, then
/// `fans_last` (issue #225).
async fn home_and_fans_copy(app: &Arc<App>) -> (std::path::PathBuf, bool) {
    let store = app.store.read().await;
    (store.home.clone(), store.blocked.contains(crate::storage::FANS_LAST_FILE))
}

/// The floor the daemon validates against. The service may report its own.
async fn configured_floor(app: &Arc<App>) -> u8 {
    app.fans
        .read()
        .await
        .as_ref()
        .map(|s| s.floor_percent)
        .unwrap_or(canvas_proto::fans::DEFAULT_FLOOR_PERCENT)
}

/// `GET /api/v1/fans`.
///
/// 503 `service_unavailable` when the service is down (even when a status is kept for writes) or
/// when none has been read yet.
pub async fn get_fans(State(app): State<Arc<App>>) -> ApiResult<Json<FansStatus>> {
    if app.service_down_ms.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        return Err(ApiFailure::service_unavailable("the fan service is not reachable"));
    }
    let status = app
        .fans
        .read()
        .await
        .clone()
        .ok_or_else(|| {
            ApiFailure::service_unavailable("the fan service is not reachable")
        })?;
    Ok(Json(status))
}

/// `PATCH /api/v1/fans/headers/{h}`.
///
/// The body is a [`FanMode`]. The value is validated first: a percent below the floor
/// is refused with 422 and never reaches the service.
pub async fn patch_header(
    State(app): State<Arc<App>>,
    Path(header): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    // `FanMode` is also the shape saved in a fan profile, so it stays lenient for
    // files; the route refuses an unknown field by name, by mode (#913 A-256).
    let allowed: &[&str] = match body.get("mode").and_then(|mode| mode.as_str()) {
        Some("fixed") => &["mode", "percent"],
        Some("curve") => &["mode", "source", "points"],
        _ => &["mode"],
    };
    crate::api::strict_object_keys(&body, "fan header mode", allowed)?;
    let mode: FanMode = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the fan header mode does not parse: {e}")))?;
    let floor = configured_floor(&app).await;
    validate_mode(&header, &mode, floor)
        .map_err(|e| ApiFailure::validation(e.to_string()))?;

    // Issue #295 review: the same lock the whole-config pushes hold. A push reads the service's
    // config, then replaces it, so a mode set inside that window would be overwritten by the
    // push's older copy. Held across the send only: nothing here reads the daemon's own copy.
    // The send is bounded (#225), so a hung service never holds the lock for good.
    {
        let _fans = app.fans_last.write().await;
        let response = send_under_fans_lock(&app, &canvas_proto::pipe::PipeRequest::SetHeaderMode {
            header: header.clone(),
            mode: mode.clone(),
        })
        .await?;
        // Issue #225: the service's refusal is the answer (a pipe `Error` maps through
        // `service_failure`); only an `Ok` means the mode changed.
        expect_ok(response)?;
        refresh_fan_status(&app, |status| {
            if let Some(h) = status.headers.iter_mut().find(|h| h.id == header) {
                h.mode = mode.clone();
            }
        })
        .await;
    }

    tracing::info!(header = %header, mode = ?mode, "the fan header mode changed");
    Ok(Json(serde_json::json!({ "ok": true, "header": header, "mode": mode })))
}

/// `PUT /api/v1/fans/headers/{h}/availability` (issue #146).
///
/// The owner's word on whether a header is on this board: `false` is "Not on my board",
/// `true` is "Show anyway" and `null` takes the word off, so the board table decides again.
/// The service knows the headers, so it refuses an unknown one; that refusal is a 422 here,
/// mapped through the same `service_failure` the other fan routes use.
///
/// The answer is the new fan status: the word changes which headers the page shows, and the
/// daemon's cached status is refreshed so the next read says the same. When the service
/// took the word but the follow-up FanStatus fails, the daemon does not claim failure: it
/// answers 200 with the cached status patched for that header, or 200 `{"ok":true}` when
/// nothing is cached (issue #146 review S2).
pub async fn put_header_availability(
    State(app): State<Arc<App>>,
    Path(header): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    // Validate the header id in the daemon, as the other fans write route does: a
    // non-empty, bounded id, and a known one when the cached status has headers.
    if header.is_empty() || header.len() > 64 {
        return Err(ApiFailure::validation(format!("unknown header {header}")));
    }
    {
        let cached = app.fans.read().await.clone();
        if let Some(status) = cached.as_ref() {
            if !status.headers.is_empty() && !status.headers.iter().any(|h| h.id == header) {
                return Err(ApiFailure::validation(format!("unknown header {header}")));
            }
        }
    }
    // The body is strict: exactly `available`, a bool or null. A missing field, an
    // unknown field, or any other shape is a 422 before anything reaches the service.
    crate::api::strict_object_keys(&body, "fan header availability", &["available"])?;
    let available = match body {
        serde_json::Value::Object(ref map) if map.len() == 1 => match map.get("available") {
            Some(serde_json::Value::Bool(v)) => Some(*v),
            Some(serde_json::Value::Null) => None,
            _ => return Err(ApiFailure::validation("the body must be {\"available\": true, false, or null}".to_string())),
        },
        _ => return Err(ApiFailure::validation("the body must be {\"available\": true, false, or null}".to_string())),
    };
    let response = crate::pipe_client::send(
        &app,
        &canvas_proto::pipe::PipeRequest::SetHeaderAvailability {
            header: header.clone(),
            available,
        },
    )
    .await
    .map_err(service_unreachable)?;

    match response {
        canvas_proto::pipe::PipeResponse::Ok => {}
        canvas_proto::pipe::PipeResponse::Error { code, message } => {
            return Err(service_failure(&code, message));
        }
        _ => {
            return Err(ApiFailure::internal("the fan service gave an unexpected answer"));
        }
    }

    // The word changed what the service reports, so ask it again and keep that copy.
    match crate::pipe_client::send(&app, &canvas_proto::pipe::PipeRequest::FanStatus).await {
        Ok(canvas_proto::pipe::PipeResponse::FanStatus { status }) => {
            *app.fans.write().await = Some(status.clone());
            tracing::info!(header = %header, available = ?available, "the header availability changed");
            Ok(Json(serde_json::to_value(&status).unwrap_or(serde_json::json!({ "ok": true }))))
        }
        _ => {
            // The word is already taken and saved in the service: do not answer 503.
            tracing::warn!(header = %header, available = ?available, "the fan status could not be read after the header availability changed; answering with the cached status patched for this header");
            let cached = app.fans.read().await.clone();
            match cached {
                Some(mut status) => {
                    if let Some(h) = status.headers.iter_mut().find(|h| h.id == header) {
                        if let Some(v) = available {
                            h.available = v;
                        }
                        h.override_available = available;
                    }
                    *app.fans.write().await = Some(status.clone());
                    Ok(Json(serde_json::to_value(&status).unwrap_or(serde_json::json!({ "ok": true }))))
                }
                None => Ok(Json(serde_json::json!({ "ok": true }))),
            }
        }
    }
}

/// `PUT /api/v1/fans/gpu-without-board` (issue #925).
///
/// The advanced setting that lets the graphics fans be controlled with no motherboard fan chip.
/// The service saves it and decides what it allows. Answers the fan status read after it.
pub async fn put_gpu_without_board(
    State(app): State<Arc<App>>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<FansStatus>> {
    // A value first, as the other fans owner-word route does: the body is strict, and an
    // unknown field is refused by name (#913 A-256).
    crate::api::strict_object_keys(&body, "gpu fans without board", &["enabled"])?;
    let body: PutGpuFansWithoutBoard = serde_json::from_value(body)
        .map_err(|_| ApiFailure::validation("the body must be {\"enabled\": true or false}".to_string()))?;
    let request = canvas_proto::pipe::PipeRequest::SetGpuFansWithoutBoard { enabled: body.enabled };
    let _guard = app.fans_last.write().await;
    let written = expect_ok(send_under_fans_lock(&app, &request).await?);
    // Also after a refusal: turning it off can be saved while a fan has not confirmed yet.
    let status = refresh_fan_status(&app, |_| {}).await;
    written?;
    tracing::info!(enabled = body.enabled, "graphics fan control without a motherboard fan chip changed");
    status.map(Json).ok_or_else(|| ApiFailure::service_unavailable("the fan service is not reachable"))
}

/// `POST /api/v1/fans/test` (#1173).
///
/// Forwards a fan test action to the service. `start` requires the single-use administrator
/// ticket written by `canvas-rgb-svc.exe --allow-fan-test`; the service checks it. Progress is
/// reported in `GET /api/v1/fans` under `test`.
pub async fn post_fan_test(
    State(app): State<Arc<App>>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let allowed: &[&str] = match body.get("action").and_then(|v| v.as_str()) {
        Some("answer") => &["action", "answer"],
        _ => &["action"],
    };
    crate::api::strict_object_keys(&body, "fan test action", allowed)?;
    let action: canvas_proto::fans::FanTestAction = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the fan test action does not parse: {e}")))?;
    let request = canvas_proto::pipe::PipeRequest::FanTest { action: action.clone() };
    let _guard = app.fans_last.write().await;
    expect_ok(send_under_fans_lock(&app, &request).await?)?;
    tracing::info!(action = ?action, "fan test action sent");
    match refresh_fan_status(&app, |_| {}).await {
        Some(status) => Ok(Json(serde_json::to_value(&status).unwrap_or(serde_json::json!({ "ok": true })))),
        None => Ok(Json(serde_json::json!({ "ok": true }))),
    }
}

/// `GET /api/v1/fans/profile`.
///
/// 503 `service_unavailable` when the service is down or no status has been read yet.
pub async fn get_profile(State(app): State<Arc<App>>) -> ApiResult<Json<FanProfileName>> {
    if app.service_down_ms.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        return Err(ApiFailure::service_unavailable("the fan service is not reachable"));
    }
    let status = app
        .fans
        .read()
        .await
        .as_ref()
        .map(|s| s.active_profile.clone())
        .ok_or_else(|| ApiFailure::service_unavailable("the fan service is not reachable"))?;
    Ok(Json(FanProfileName { name: status }))
}

/// `PATCH /api/v1/fans/profile`.
///
/// Switches to another profile. This is what `agentmode on` and `off` use.
pub async fn patch_profile(
    State(app): State<Arc<App>>,
    ObjectJson(request): ObjectJson<FanProfileName>,
) -> ApiResult<Json<FanProfileName>> {
    // The switch runs on its own task (F7): a client that goes away while the copy is written
    // drops only the wait, and the write and the memory update still finish together.
    crate::unit::on_its_own("switching the fan profile", switch_the_profile(app, request)).await
}

/// The switch itself, on its own task: the lock, the send, the copy and the status refresh.
async fn switch_the_profile(app: Arc<App>, request: FanProfileName) -> ApiResult<Json<FanProfileName>> {
    // Issue #295 review: the profile lives in the service's config, and this is the lock the
    // whole-config pushes hold across their read-modify-push. Held from before the send, so a
    // push that started first cannot put the old profile back over this one. Bounded (#225).
    let (home, fans_last_blocked) = home_and_fans_copy(&app).await;
    let mut guard = app.fans_last.write().await;
    let response = send_under_fans_lock(&app, &canvas_proto::pipe::PipeRequest::SetProfile {
        name: request.name.clone(),
    })
    .await?;
    // Issue #225: a refusal (`not_found` for a profile the service does not have) is the
    // answer, and the daemon's copy changes only after the service said `Ok`.
    expect_ok(response)?;

    // Keep the daemon's copy of the fans file in step, so an export while the service is
    // down still shows the right profile.
    if let Some(fans) = guard.as_mut() {
        fans.active_profile = request.name.clone();
        crate::logging::warn_if_err("could not save the daemon's copy of the fans file", write_fans_copy(&home, fans, fans_last_blocked).await);
    }
    refresh_fan_status(&app, |status| status.active_profile = request.name.clone()).await;
    drop(guard);

    tracing::info!(profile = %request.name, "the fan profile changed");
    Ok(Json(request))
}

/// `GET /api/v1/fans/profiles/{name}`.
///
/// The saved profile, with its `rev`, from the service's own config. 404 when there is no such
/// profile and 503 when the service's config cannot be read.
pub async fn get_saved_profile(State(app): State<Arc<App>>, Path(name): Path<String>) -> ApiResult<Json<FanProfile>> {
    base_fans_config(&app)
        .await?
        .profiles
        .into_iter()
        .find(|p| p.name == name)
        .map(Json)
        .ok_or_else(|| ApiFailure::not_found(format!("no fan profile named {name:?}")))
}

/// `DELETE /api/v1/fans/profiles/{name}`.
///
/// The service refuses the active profile and the last remaining one with `conflict`, which
/// is 409 here. An unknown name is 404 and a service that is down is 503.
pub async fn delete_profile(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    // The delete runs on its own task (F7): a client that goes away while the copy is written
    // drops only the wait, and the write and the memory update still finish together.
    crate::unit::on_its_own("deleting the fan profile", delete_the_profile(app, name.clone())).await?;
    tracing::info!(profile = %name, "the fan profile was deleted");
    Ok(Json(serde_json::json!({ "ok": true, "name": name })))
}

/// The delete itself, on its own task: the lock, the send (and its read-back), the copy and
/// the status refresh.
async fn delete_the_profile(app: Arc<App>, name: String) -> ApiResult<()> {
    // The fans lock is held from before the send (#295 review): a whole-config push that read its
    // base before this delete would otherwise put the deleted profile back. Bounded (#225).
    {
        let (home, fans_last_blocked) = home_and_fans_copy(&app).await;
        let mut guard = app.fans_last.write().await;
        // Whether the daemon's copy holds the profile before the delete is sent (#926 review,
        // F5): a timed-out delete reads back as "gone" for a profile that was never there just
        // as it does for one quietly deleted, so only a profile that was there may be recovered
        // from the read-back. Without it the failure stands, and the service's own answer (a
        // 404 for an unknown name) or the 503 is what the caller gets.
        let was_there = guard
            .as_ref()
            .is_some_and(|fans| fans.profiles.iter().any(|p| p.name == name));
        let sent = send_under_fans_lock(
            &app,
            &canvas_proto::pipe::PipeRequest::DeleteProfile { name: name.clone() },
        )
        .await;
        let mut recovered: Option<canvas_proto::config::FansFile> = None;
        match sent {
            Ok(response) => expect_ok(response)?,
            Err(failure) => {
                // Issue #926 (A-178): no answer may mean the delete landed anyway (the written
                // frame is still processed after this side gave up waiting). Read back what the
                // service holds, as the later whole-config push in `put_profile` does: gone is
                // deleted, still there keeps the failure — but only for a profile that was there
                // before the delete was sent (`was_there`, F5).
                match base_fans_config(&app).await {
                    Ok(held) if was_there && !held.profiles.iter().any(|p| p.name == name) => {
                        tracing::warn!(
                            error = %failure.message,
                            profile = %name,
                            "the fan profile was deleted before its answer timed out; the service no longer holds it"
                        );
                        recovered = Some(held);
                    }
                    _ => return Err(failure),
                }
            }
        }
        // Keep the daemon's copy of the fans file in step, as `put_profile` does.
        if let Some(held) = recovered {
            crate::logging::warn_if_err("could not save the daemon's copy of the fans file", write_fans_copy(&home, &held, fans_last_blocked).await);
            *guard = Some(held);
        } else if let Some(fans) = guard.as_mut() {
            fans.profiles.retain(|p| p.name != name);
            crate::logging::warn_if_err("could not save the daemon's copy of the fans file", write_fans_copy(&home, fans, fans_last_blocked).await);
        }
        refresh_fan_status(&app, |status| {
            status.profiles.retain(|p| p != &name);
            status.profile_revs.remove(&name);
        })
        .await;
    }

    Ok(())
}

/// `PUT /api/v1/fans/profiles/{name}/rename` (#473 row 4).
///
/// Renames a profile with one whole-config push to the service, so the rename lands whole or
/// changes nothing: no profile is written, switched or deleted beside the push. The renamed
/// profile keeps every header entry the service holds, including a header the chip does not
/// report now, and the active profile stays active under the new name. A taken name is a
/// `conflict`; `?expected_rev=N` names the old profile's `rev`, refused as `stale` when another
/// window saved first. The rename runs on its own task (F7), as the other profile writes do.
pub async fn rename_profile(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
    Query(query): Query<WriteQuery>,
    ObjectJson(body): ObjectJson<FanProfileName>,
) -> Result<Json<FanProfile>, WriteFailure> {
    crate::unit::on_its_own("renaming the fan profile", rename_the_profile(app, name, query, body)).await
}

/// The rename itself, on its own task: the lock, the one push, the copy and the status refresh.
async fn rename_the_profile(
    app: Arc<App>,
    old: String,
    query: WriteQuery,
    body: FanProfileName,
) -> Result<Json<FanProfile>, WriteFailure> {
    let new_name = body.name.trim().to_string();
    if new_name.is_empty() {
        return Err(ApiFailure::validation("the new fan profile name is empty").into());
    }
    if new_name == old {
        return Err(ApiFailure::validation(format!("the fan profile is already named {old:?}")).into());
    }
    // One fans-config lock is held across the read, the checks and the push, as every other
    // whole-config write holds it: no second write can slip between the base this rename is
    // built from and the push that carries it.
    let (home, fans_last_blocked) = home_and_fans_copy(&app).await;
    let mut guard = app.fans_last.write().await;
    // The base is the config the service holds, read before anything is sent: a service that
    // cannot give it refuses the rename with 503 and nothing is sent.
    let base = base_fans_config(&app).await?;
    let saved = base.profiles.iter().find(|p| p.name == old).cloned();
    let rev = match canvas_proto::rev::check_rev(query.expected_rev, saved.as_ref().map(|p| p.rev)) {
        Ok(rev) => rev,
        Err(canvas_proto::rev::Stale::Changed { .. }) => {
            return Err(WriteFailure::changed(
                "fan profile",
                saved.as_ref().expect("a changed rev means a saved profile"),
            ))
        }
        Err(canvas_proto::rev::Stale::Removed) => return Err(WriteFailure::removed("fan profile")),
    };
    let Some(saved) = saved else {
        // No rev named and no such profile: the rename names nothing that is there.
        return Err(ApiFailure::not_found(format!("no fan profile named {old:?}")).into());
    };
    if base.profiles.iter().any(|p| p.name == new_name) {
        return Err(ApiFailure::new(
            axum::http::StatusCode::CONFLICT,
            canvas_proto::api::error_codes::CONFLICT,
            format!("a fan profile named {new_name:?} already exists"),
        )
        .into());
    }
    let mut renamed = saved;
    renamed.name.clone_from(&new_name);
    renamed.rev = rev;
    let mut next = base;
    for profile in &mut next.profiles {
        if profile.name == old {
            *profile = renamed.clone();
        }
    }
    if next.active_profile == old {
        next.active_profile.clone_from(&new_name);
    }
    // The one push. A refusal the service answered is the answer and nothing changed; a lost
    // answer (503) may still have landed, so the service is read back and the rename counts as
    // saved only when it holds the renamed config whole.
    let pushed = match send_under_fans_lock(
        &app,
        &canvas_proto::pipe::PipeRequest::PutFanConfig { config: next.clone() },
    )
    .await
    {
        Ok(response) => expect_ok(response),
        Err(failure) => Err(failure),
    };
    if let Err(failure) = pushed {
        if failure.status != axum::http::StatusCode::SERVICE_UNAVAILABLE {
            return Err(failure.into());
        }
        match base_fans_config(&app).await {
            Ok(held) if held == next => {
                tracing::warn!(
                    error = %failure.message,
                    profile = %old,
                    "the fan profile was renamed before its answer was lost; the service holds the rename whole"
                );
            }
            _ => return Err(failure.into()),
        }
    }
    crate::logging::warn_if_err(
        "could not save the daemon's copy of the fans file",
        write_fans_copy(&home, &next, fans_last_blocked).await,
    );
    *guard = Some(next);
    refresh_fan_status(&app, |status| {
        for profile in &mut status.profiles {
            if *profile == old {
                *profile = new_name.clone();
            }
        }
        if let Some(rev) = status.profile_revs.remove(&old) {
            status.profile_revs.insert(new_name.clone(), rev);
        }
        status.profile_revs.insert(new_name.clone(), renamed.rev);
        if status.active_profile == old {
            status.active_profile.clone_from(&new_name);
        }
    })
    .await;
    tracing::info!(profile = %old, new_name = %new_name, "the fan profile was renamed");
    Ok(Json(renamed))
}

/// Maps a service error code to the API's status: `conflict` 409, `not_found` 404,
/// `service_unavailable` 503, `validation` 422. Any other code is an internal error.
pub(crate) fn service_failure(code: &str, message: String) -> ApiFailure {
    use canvas_proto::api::error_codes;
    match code {
        error_codes::CONFLICT => ApiFailure::new(
            axum::http::StatusCode::CONFLICT,
            error_codes::CONFLICT,
            message,
        ),
        error_codes::NOT_FOUND => ApiFailure::not_found(message),
        error_codes::VALIDATION => ApiFailure::validation(message),
        error_codes::SERVICE_UNAVAILABLE => ApiFailure::service_unavailable(message),
        _ => ApiFailure::internal(message),
    }
}

/// The config a whole-config push (`PutFanConfig`) starts from (issue #295).
///
/// The push REPLACES the service's config, and the service keeps header modes in its own profile
/// (`SetHeaderMode` never reaches the daemon's copy). So the base is the config the SERVICE holds,
/// asked for over the pipe (`GetFanConfig`): a hot-limit PUT then carries the modes, profiles,
/// boot colour and floor the service has. The daemon never reads `%ProgramData%\canvas-rgb\fans.toml`
/// itself (issue #295 review): that tree's owner and reparse-point checks belong to the service, so
/// a file read there could be a planted one pushed straight to the SYSTEM service.
///
/// A service that does not answer, or answers with something else, refuses the write with 503 and
/// nothing is sent: a default config pushed over the service's own would put every header back on
/// BIOS. The answer's own `floor_percent` is the service's floor, and both push routes keep it: the
/// daemon's cached status floor can be older, and taking it would lower a floor the service raised.
pub(crate) async fn base_fans_config(app: &Arc<App>) -> Result<FansFile, ApiFailure> {
    let answer = tokio::time::timeout(
        app.fans_pipe_limit,
        crate::pipe_client::send(app, &canvas_proto::pipe::PipeRequest::GetFanConfig),
    )
    .await;
    let response = match answer {
        Ok(Ok(response)) => response,
        Ok(Err(e)) => {
            return Err(ApiFailure::service_unavailable(
                "the service's fan config could not be read, so nothing was changed",
            )
            .logged(e));
        }
        Err(_) => {
            tracing::warn!(limit = ?app.fans_pipe_limit, "the service did not answer for its fans config in time; nothing was sent");
            return Err(ApiFailure::service_unavailable(
                "the service's fan config could not be read, so nothing was changed",
            ));
        }
    };
    let config = match response {
        canvas_proto::pipe::PipeResponse::FanConfig { config } => config,
        other => {
            tracing::warn!(answer = ?other, "the service gave no fans config; nothing was sent");
            return Err(ApiFailure::service_unavailable(
                "the service's fan config could not be read, so nothing was changed",
            ));
        }
    };
    if config.schema_version != canvas_proto::config::FANS_SCHEMA {
        tracing::warn!(schema_version = config.schema_version, "the service's fan config is a version this app does not know; nothing was sent");
        return Err(ApiFailure::service_unavailable(
            "the service's fan config is a version this app does not know, so nothing was changed",
        ));
    }
    Ok(config)
}

/// Keeps the service's boot colour equal to the saved setting (issue #847).
///
/// The service paints the boot colour before anyone signs in, from its own
/// `FansFile.boot_color`; the setting the editor edits is the daemon's `Settings.boot_color`,
/// and nothing carried it across (#847). This is the one place the two are reconciled: under
/// the `fans_last` lock it reads the config the service holds ([`base_fans_config`]), and only
/// when the boot colour differs does it send the whole config back with just that field
/// changed, then updates the daemon's copy as the other whole-config writes do. The whole
/// config goes even to clear the colour: `PipeRequest::SetBootColor` cannot say "none".
///
/// Best effort by construction: a service that is down, slow or refuses leaves the setting
/// saved in the daemon (nothing here can lose it) and the next connection retries, because
/// [`crate::pipe_client::apply_hello`] spawns this after every answered `Hello`. The store's
/// lock is never held across a pipe exchange or while waiting for `fans_last`, so the setting can
/// change while a push is on its way: it is read again after each push, until the two agree. The
/// last save wins, whichever of two syncs runs last.
pub(crate) async fn sync_boot_color(app: &Arc<App>) {
    {
        // A config.toml this run could not read holds no boot colour to send: the default
        // would clear the one the service has (#1103).
        let store = app.store.read().await;
        let name = canvas_proto::config::CONFIG_FILE;
        if store.blocked.contains(name) || crate::storage::newer_at_load(&store.home, name) {
            return;
        }
    }
    loop {
        let want = app.store.read().await.config.settings.boot_color;
        if let Err(e) = push_boot_color(app, want).await {
            tracing::warn!(message = %e.message, "the boot color was not synced; it is retried on the next service connection");
            return;
        }
        if app.store.read().await.config.settings.boot_color == want {
            return;
        }
    }
}

/// Puts `want` in the service's config, when it holds another boot colour.
async fn push_boot_color(app: &Arc<App>, want: Option<canvas_proto::Rgb8>) -> Result<(), ApiFailure> {
    // On its own task (F7): a caller that goes away while the copy is written drops only the
    // wait, and the write and the memory update still finish together.
    let app = app.clone();
    crate::unit::on_its_own("pushing the boot color", async move { push_the_boot_color(&app, want).await }).await
}

async fn push_the_boot_color(app: &Arc<App>, want: Option<canvas_proto::Rgb8>) -> Result<(), ApiFailure> {
    let (home, fans_last_blocked) = home_and_fans_copy(app).await;
    let mut guard = app.fans_last.write().await;
    let mut next = base_fans_config(app).await?;
    if next.boot_color == want {
        return Ok(());
    }
    next.boot_color = want;
    let response = send_under_fans_lock(
        app,
        &canvas_proto::pipe::PipeRequest::PutFanConfig { config: next.clone() },
    )
    .await?;
    expect_ok(response)?;
    crate::logging::warn_if_err(
        "could not save the daemon's copy of the fans file",
        write_fans_copy(&home, &next, fans_last_blocked).await,
    );
    *guard = Some(next);
    tracing::info!(boot_color = ?want, "the boot color reached the fan service");
    Ok(())
}

/// Runs [`sync_boot_color`] on its own task, so a caller that must answer at once (a settings
/// save, a config import) or must not wait (a service connection) does not.
pub(crate) fn spawn_boot_color_sync(app: &Arc<App>) {
    let app = app.clone();
    tokio::spawn(async move {
        sync_boot_color(&app).await;
    });
}

/// Puts the config the service holds in the daemon's copy, `fans.last.toml` (#862). A config import
/// calls this before its snapshot, which carries that file: header modes never reach the copy on
/// their own, so without this the snapshot could not bring back the fans the import replaces.
pub(crate) async fn keep_service_fans(app: &Arc<App>) -> Result<(), ApiFailure> {
    // On its own task (F7): a caller that goes away while the copy is written drops only the
    // wait, and the write and the memory update still finish together.
    let app = app.clone();
    crate::unit::on_its_own("backing up the fan settings in use", async move { keep_the_service_fans(&app).await }).await
}

async fn keep_the_service_fans(app: &Arc<App>) -> Result<(), ApiFailure> {
    let (home, fans_last_blocked) = home_and_fans_copy(app).await;
    let mut guard = app.fans_last.write().await;
    let held = base_fans_config(app).await?;
    write_fans_copy(&home, &held, fans_last_blocked)
        .await
        .map_err(|e| ApiFailure::internal(crate::api::unwritten("back up the fan settings in use")).logged(e))?;
    *guard = Some(held);
    Ok(())
}

/// Writes `fans.last.toml` on the blocking pool: the write syncs to disk (#241). Every save of
/// the daemon's copy in this module goes through here, so no handler parks a runtime worker on
/// the disk while it waits (#943).
async fn write_fans_copy(home: &std::path::Path, fans: &FansFile, blocked: bool) -> std::io::Result<()> {
    let (home, fans) = (home.to_path_buf(), fans.clone());
    tokio::task::spawn_blocking(move || crate::storage::save_fans_last(&home, &fans, blocked))
        .await
        .map_err(std::io::Error::other)?
}

/// Puts an imported bundle's profiles, active profile and hot limits in the service (#862).
///
/// The service keeps its own floor, and the profiles are checked against that one: a bundle names
/// a floor of its own, and taking it would let a file lower the machine's. The boot colour stays
/// too, because the imported setting carries it ([`sync_boot_color`]). Each profile's `rev` goes
/// past the one it replaces, so a Fans page that read the old profile is refused on its next save.
///
/// The daemon's copy ends as what the service holds, whichever way this goes.
pub(crate) async fn restore_fans(app: &Arc<App>, bundle: &FansFile) -> Result<(), ApiFailure> {
    // On its own task (F7): a client that goes away while a copy is written drops only the
    // wait, and each write and its memory update still finish together.
    let (app, bundle) = (app.clone(), bundle.clone());
    crate::unit::on_its_own("restoring the fans", async move { restore_the_fans(&app, &bundle).await }).await
}

async fn restore_the_fans(app: &Arc<App>, bundle: &FansFile) -> Result<(), ApiFailure> {
    let (home, fans_last_blocked) = home_and_fans_copy(app).await;
    let mut guard = app.fans_last.write().await;
    let base = match base_fans_config(app).await {
        Ok(base) => base,
        Err(e) => {
            // The import wrote the bundle's fans to the file, and the service still has its own:
            // the copy `keep_service_fans` took goes back.
            if let Some(kept) = guard.as_ref() {
                crate::logging::warn_if_err(
                    "could not save the daemon's copy of the fans file",
                    write_fans_copy(&home, kept, fans_last_blocked).await,
                );
            }
            return Err(e);
        }
    };
    let mut next = FansFile {
        active_profile: bundle.active_profile.clone(),
        profiles: bundle.profiles.clone(),
        hot_limits: bundle.hot_limits,
        ..base.clone()
    };
    for profile in &mut next.profiles {
        let now = base.profiles.iter().find(|p| p.name == profile.name).map(|p| p.rev);
        profile.rev = crate::storage::bumped_rev(now, profile.rev);
    }
    // The hot limits' rev goes past the one it replaces for the same reason (#473), so a Fans
    // page that read the old limits is refused on its next save.
    next.hot_limits_rev = crate::storage::bumped_rev(Some(base.hot_limits_rev), next.hot_limits_rev);

    let sent = push_checked(app, &next).await;
    // A push with no answer may still have landed, so a failure asks the service what it holds. A
    // service that did answer is believed: one that could not save the config also runs it until it
    // restarts, and that is no restore.
    let (held, result) = match sent {
        Ok(()) => (next, Ok(())),
        Err(e) => {
            let no_answer = e.status == axum::http::StatusCode::SERVICE_UNAVAILABLE;
            match base_fans_config(app).await {
                Ok(held) if no_answer && held == next => (held, Ok(())),
                Ok(held) => (held, Err(e)),
                Err(_) if no_answer => (
                    base,
                    Err(ApiFailure::service_unavailable(
                        "the fan service stopped answering, so it may have either set of profiles; check the Fans page",
                    )),
                ),
                Err(_) => (base, Err(e)),
            }
        }
    };
    crate::logging::warn_if_err(
        "could not save the daemon's copy of the fans file",
        write_fans_copy(&home, &held, fans_last_blocked).await,
    );
    *guard = Some(held.clone());
    if result.is_ok() {
        refresh_fan_status(app, |status| {
            status.active_profile = held.active_profile.clone();
            status.profiles = held.profiles.iter().map(|p| p.name.clone()).collect();
            status.profile_revs = held.profiles.iter().map(|p| (p.name.clone(), p.rev)).collect();
            status.hot_limits_rev = held.hot_limits_rev;
        })
        .await;
    }
    result
}

/// Reads the daemon's copy again after an import that did not reach the service (#862): the import
/// writes the file, and an export made while the service is down reads the copy in memory first.
pub(crate) async fn reload_fans_copy(app: &Arc<App>) {
    let (home, _) = home_and_fans_copy(app).await;
    let mut guard = app.fans_last.write().await;
    match tokio::task::spawn_blocking(move || crate::storage::load_fans_last(&home)).await {
        Ok(Ok(copy)) => *guard = copy,
        Ok(Err(e)) => tracing::warn!(error = %e, "the daemon's copy of the fans file could not be read back"),
        Err(e) => tracing::warn!(error = %e, "the daemon's copy of the fans file was not read back"),
    }
}

/// Checks an imported config, then sends it. The caller holds the `fans_last` lock.
async fn push_checked(app: &Arc<App>, next: &FansFile) -> Result<(), ApiFailure> {
    let mut names = std::collections::BTreeSet::new();
    for profile in &next.profiles {
        validate_profile(profile, next.floor_percent).map_err(|e| ApiFailure::validation(e.to_string()))?;
        if !names.insert(profile.name.as_str()) {
            return Err(ApiFailure::validation(format!("the file has two fan profiles named {:?}", profile.name)));
        }
    }
    if !names.contains(next.active_profile.as_str()) {
        return Err(ApiFailure::validation(format!(
            "the file's active fan profile, {:?}, is not one of its profiles",
            next.active_profile
        )));
    }
    let request = canvas_proto::pipe::PipeRequest::PutFanConfig { config: next.clone() };
    expect_ok(send_under_fans_lock(app, &request).await?)
}

/// The answer when the fan service cannot be reached over the pipe. The raw error goes to the log.
pub(crate) fn service_unreachable(error: crate::pipe_client::PipeError) -> ApiFailure {
    ApiFailure::service_unavailable(
        "The fan service is not reachable. Check that it is running, then try again.",
    )
    .logged(error)
}

/// Sends one request to the service while the caller holds the `fans_last` lock, and gives up
/// after `App::fans_pipe_limit` with 503 (issue #225). Every pipe exchange is bounded on its own
/// (issue #628); this tighter bound releases the lock sooner, so a hung service blocks config
/// export and the other fans writers for at most this long. Dropping the future on timeout ends
/// the exchange; the caller's early return then releases the lock.
async fn send_under_fans_lock(
    app: &Arc<App>,
    request: &canvas_proto::pipe::PipeRequest,
) -> Result<canvas_proto::pipe::PipeResponse, ApiFailure> {
    match tokio::time::timeout(app.fans_pipe_limit, crate::pipe_client::send(app, request)).await {
        Ok(Ok(response)) => Ok(response),
        Ok(Err(e)) => Err(service_unreachable(e)),
        Err(_) => {
            tracing::warn!(limit = ?app.fans_pipe_limit, "the fan service did not answer in time; the fans lock is released");
            Err(ApiFailure::service_unavailable("the fan service did not answer in time"))
        }
    }
}

/// Turns the service's answer to a write into `Ok(())` or the matching failure: a pipe
/// `Error` goes through [`service_failure`], and anything other than `Ok` is an internal
/// error. Every fan route that sends a request and needs no payload back reads its answer
/// through this (issue #225).
pub(crate) fn expect_ok(response: canvas_proto::pipe::PipeResponse) -> Result<(), ApiFailure> {
    match response {
        canvas_proto::pipe::PipeResponse::Ok => Ok(()),
        canvas_proto::pipe::PipeResponse::Error { code, message } => Err(service_failure(&code, message)),
        _ => Err(ApiFailure::internal("the fan service gave an unexpected answer")),
    }

}

/// Whether the profile the service holds is the one that was sent (issue #926, A-178): same
/// name, same `rev` (the save raises it to the sent profile's `rev`), and every sent header
/// entry still there with the same mode. Entries the service kept for headers the chip does
/// not report now (#910) may sit beside them; they do not stop it counting as the sent save.
fn profile_matches(held: &canvas_proto::fans::FanProfile, sent: &canvas_proto::fans::FanProfile) -> bool {
    held.name == sent.name
        && held.rev == sent.rev
        && sent.headers.iter().all(|(header, mode)| held.headers.get(header) == Some(mode))
}

/// `PUT /api/v1/fans/profiles/{name}`.
///
/// Creates or replaces a profile. The profile is validated first. `?expected_rev=N` names the
/// `rev` the body was made from: a save from an older one is 409 with `error` `stale` and the
/// profile as it is now in `current` (#473). The answer carries the `rev` it was saved at.
pub async fn put_profile(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
    Query(query): Query<WriteQuery>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<FanProfile>, WriteFailure> {
    // `FanProfile` is also the shape saved for a profile, so it stays lenient for
    // files; the route refuses an unknown top-level field by name (#913 A-256).
    crate::api::strict_object_keys(&body, "fan profile", &["name", "rev", "headers"])?;
    let profile: FanProfile = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the fan profile does not parse: {e}")))?;
    // The save runs on its own task (F7): a client that goes away while the copy is written
    // drops only the wait, and the write and the memory update still finish together.
    crate::unit::on_its_own("saving the fan profile", put_the_profile(app, name, query, profile)).await
}

/// The save itself, on its own task: the lock, the sends, the copy and the status refresh.
async fn put_the_profile(
    app: Arc<App>,
    name: String,
    query: WriteQuery,
    profile: FanProfile,
) -> Result<Json<FanProfile>, WriteFailure> {
    if profile.name != name {
        return Err(ApiFailure::validation(format!(
            "the profile name in the body ({}) does not match the path ({name})",
            profile.name
        ))
        .into());
    }
    let floor = configured_floor(&app).await;
    validate_profile(&profile, floor).map_err(|e| ApiFailure::validation(e.to_string()))?;

    // One fans-config lock (`fans_last`) is held across the whole read-modify-send-send-save:
    // the base, `PutProfile`, the whole-config push that mirrors it, then the daemon's copy. A
    // concurrent hot-limit PUT, profile PUT, profile delete or header/profile PATCH waits, so no
    // push lands between two sends and no two writes lose each other's change (#225, #295). Lock
    // order: the store's home first, then `fans_last` (as the other fans routes do).
    let (home, fans_last_blocked) = home_and_fans_copy(&app).await;
    let mut guard = app.fans_last.write().await;
    // The base comes BEFORE the first send (issue #295 review): when the service cannot give its
    // config the write is refused with 503, instead of saving the profile and then answering that
    // nothing was changed. Its `floor_percent` is the service's own, so it is kept as is.
    let next = base_fans_config(&app).await?;

    // The saved profile's `rev` is the service's own config, read under this same lock, so two
    // windows cannot both start from the same document (#473). A `rev` in the body is ignored.
    let saved = next
        .profiles
        .iter()
        .find(|p| p.name == profile.name)
        .cloned();
    let mut profile = profile;
    match canvas_proto::rev::check_rev(query.expected_rev, saved.as_ref().map(|p| p.rev)) {
        Ok(rev) => profile.rev = rev,
        Err(canvas_proto::rev::Stale::Changed { .. }) => {
            return Err(WriteFailure::changed(
                "fan profile",
                saved.as_ref().expect("a changed rev means a saved profile"),
            ))
        }
        Err(canvas_proto::rev::Stale::Removed) => return Err(WriteFailure::removed("fan profile")),
    }

    let put_response = send_under_fans_lock(&app, &canvas_proto::pipe::PipeRequest::PutProfile {
        profile: profile.clone(),
    })
    .await;
    // Issue #926 (A-178): no answer may mean the save landed anyway (the written frame is still
    // processed after this side gave up waiting, raising the saved `rev`). Read back what the
    // service holds, as the later whole-config push below already does: the saved profile
    // there counts as saved, and the flow continues from that config instead of the read-back
    // under it. An answer the service did give (`expect_ok` failing) is believed and returned.
    let mut recovered: Option<canvas_proto::config::FansFile> = None;
    match put_response {
        Ok(response) => expect_ok(response)?,
        Err(failure) => match base_fans_config(&app).await {
            Ok(held) if held.profiles.iter().any(|p| profile_matches(p, &profile)) => {
                tracing::warn!(
                    error = %failure.message,
                    profile = %profile.name,
                    "the fan profile was saved before its answer timed out; the service holds it"
                );
                recovered = Some(held);
            }
            _ => return Err(failure.into()),
        },
    }

    // Issue #910: the service keeps the stored entries of headers the chip does not report now.
    // Read its config back after `PutProfile` so the daemon's copy, the whole-config push and the
    // answer carry the profile the service actually saved, not the narrower body.
    let mut next = match recovered {
        Some(held) => held,
        None => match base_fans_config(&app).await {
        Ok(held) => held,
        Err(failure) => {
            // `PutProfile` already saved the profile. Telling the editor nothing was saved would
            // make its next save from the old `rev` stale, so the answer is the profile as sent;
            // the daemon's copy is left as it was and the next whole-config push starts from the
            // service's own config.
            tracing::warn!(error = %failure.message, profile = %profile.name, "the fan profile was saved, but the service's config could not be read back");
            refresh_fan_status(&app, |status| {
                if !status.profiles.contains(&profile.name) {
                    status.profiles.push(profile.name.clone());
                }
                status.profile_revs.insert(profile.name.clone(), profile.rev);
            })
            .await;
            tracing::info!(profile = %profile.name, "the fan profile was saved");
            return Ok(Json(profile));
        }
        },
    };
    let profile = match next.profiles.iter().find(|p| p.name == profile.name).cloned() {
        Some(saved) => saved,
        None => {
            // A service that answered Ok without showing the profile in its config: keep the body
            // as sent and mirror it, as before.
            next.profiles.push(profile.clone());
            profile
        }
    };

    // Push the whole config read back from the service, so the service and the daemon's copy
    // agree. The service already holds the saved profile (`PutProfile` above saved it). When only
    // this push fails, the answer is what the service holds: a failure would say the profile was
    // not saved, and the editor's next save, from the old `rev`, would be refused as changed
    // elsewhere (#473). A service that cannot be read back keeps the push's failure.
    let pushed = match send_under_fans_lock(&app, &canvas_proto::pipe::PipeRequest::PutFanConfig { config: next.clone() }).await {
        Ok(response) => expect_ok(response),
        Err(failure) => Err(failure),
    };
    if let Err(failure) = pushed {
        match base_fans_config(&app).await {
            Ok(held) if held.profiles.contains(&profile) => {
                tracing::warn!(error = %failure.message, profile = %profile.name, "the fan config push failed; the service holds the profile");
                next = held;
            }
            _ => return Err(failure.into()),
        }
    }
    crate::logging::warn_if_err("could not save the daemon's copy of the fans file", write_fans_copy(&home, &next, fans_last_blocked).await);
    *guard = Some(next);
    refresh_fan_status(&app, |status| {
        if !status.profiles.contains(&profile.name) {
            status.profiles.push(profile.name.clone());
        }
        status.profile_revs.insert(profile.name.clone(), profile.rev);
    })
    .await;

    tracing::info!(profile = %profile.name, "the fan profile was saved");
    Ok(Json(profile))
}

/// `PUT /api/v1/fans/hot` (issue #130).
///
/// The user's "don't exceed" temperatures, one per kind of source. Validated first
/// against the rated maxima in the last status the service reported, so a value past
/// the ceiling gap is refused with 422 before anything reaches the service. The
/// service validates again on receipt.
///
/// The body is exactly the object the editor and the command line send: all three
/// kinds named, `null` for automatic (#913 A-084). `HotLimits` itself stays lenient
/// (it is the shape saved in the fans file, where a missing kind is automatic), so
/// this route refuses by name anything else — an empty object, a partial object, a
/// misspelled key — instead of reading it as all-automatic and clearing the limits.
/// The all-null object is the way back to automatic, and keeps working.
pub async fn put_fan_hot(
    State(app): State<Arc<App>>,
    Query(query): Query<WriteQuery>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<FansStatus>, WriteFailure> {
    crate::api::strict_object_keys(&body, "fan hot limits", &["cpu_c", "gpu_c", "board_c"])?;
    let limits: PutFanHot = {
        let serde_json::Value::Object(map) = &body else {
            return Err(ApiFailure::validation("the fan hot limits body must be a JSON object").into());
        };
        for kind in ["cpu_c", "gpu_c", "board_c"] {
            if !map.contains_key(kind) {
                return Err(ApiFailure::validation(format!(
                    "the fan hot limits body must name all three limits (`cpu_c`, `gpu_c`, `board_c`); `{kind}` is missing"
                ))
                .into());
            }
        }
        serde_json::from_value(body)
            .map_err(|e| ApiFailure::validation(format!("the fan hot limits do not parse: {e}")))?
    };
    // The save runs on its own task (F7): a client that goes away while the copy is written
    // drops only the wait, and the write and the memory update still finish together.
    crate::unit::on_its_own("saving the fan hot limits", put_the_hot_limits(app, query, limits)).await
}

/// The save itself, on its own task: the validation, the lock, the send, the copy and the
/// status refresh.
async fn put_the_hot_limits(app: Arc<App>, query: WriteQuery, limits: PutFanHot) -> Result<Json<FansStatus>, WriteFailure> {
    let status = app.fans.read().await.clone();
    let rated_of = |s: &FansStatus, kind: HotKind| {
        s.hot.iter().find(|h| h.kind == kind).and_then(|h| h.rated_max_c)
    };
    let (rated_cpu, rated_gpu) = match &status {
        Some(s) => (rated_of(s, HotKind::Cpu), rated_of(s, HotKind::Gpu)),
        None => (None, None),
    };
    validate_hot_limits(&limits, rated_cpu, rated_gpu)
        .map_err(|e| ApiFailure::validation(e.to_string()))?;

    // Mirror the limits into the daemon's copy of the fans file and push the whole
    // config, so the service and the daemon agree (as `put_profile` does). One
    // fans-config lock (`fans_last`) is held across the whole read-modify-send-save,
    // so two PUTs cannot lose each other's change. Send first: the daemon's copy is
    // saved only after the service said Ok; a refusal (a pipe `Error`, like
    // `delete_profile` maps) saves nothing.
    let (refreshed, saved_rev) = {
        let (home, fans_last_blocked) = home_and_fans_copy(&app).await;
        let mut guard = app.fans_last.write().await;
        // The base is the config the service holds (`GetFanConfig`), and its `floor_percent` is the
        // service's own floor: the push keeps it rather than lowering it to the daemon's cached copy.
        let mut next = base_fans_config(&app).await?;
        // Checked under the `fans_last` lock, against the config the service holds: a save made
        // from an older hot-limit rev is `stale` and nothing is sent (#473). No `expected_rev`
        // (the command line, an older editor) goes ahead, and the rev still goes up by one.
        let saved_rev = match canvas_proto::rev::check_rev(query.expected_rev, Some(next.hot_limits_rev)) {
            Ok(rev) => rev,
            Err(canvas_proto::rev::Stale::Changed { .. }) => {
                return Err(WriteFailure::changed("fan hot limits", &next.hot_limits));
            }
            Err(canvas_proto::rev::Stale::Removed) => return Err(WriteFailure::removed("fan hot limits")),
        };
        next.hot_limits_rev = saved_rev;
        next.hot_limits = limits;
        let response = send_under_fans_lock(&app, &canvas_proto::pipe::PipeRequest::PutFanConfig { config: next.clone() }).await?;
        expect_ok(response)?;
        crate::logging::warn_if_err("could not save the daemon's copy of the fans file", write_fans_copy(&home, &next, fans_last_blocked).await);
        *guard = Some(next.clone());
        let refreshed = refresh_fan_status(&app, |status| {
            status.hot = hot_rows(&limits, rated_cpu, rated_gpu);
            status.hot_limits_rev = saved_rev;
        })
        .await;
        (refreshed, saved_rev)
    };

    tracing::info!(?limits, "the fan hot limits changed");

    // Answer the status just read, or the last one the service reported, with its hot rows
    // recomputed for the limits just saved.
    let mut new_status = match refreshed.or(status) {
        Some(status) => status,
        None => return Err(ApiFailure::service_unavailable("the fan service is not reachable").into()),
    };
    new_status.hot = hot_rows(&limits, rated_cpu, rated_gpu);
    new_status.hot_limits_rev = saved_rev;
    Ok(Json(new_status))
}

/// The hot rows of a status for `limits`.
fn hot_rows(limits: &PutFanHot, rated_cpu: Option<f32>, rated_gpu: Option<f32>) -> Vec<HotLimitStatus> {
    [(HotKind::Cpu, rated_cpu), (HotKind::Gpu, rated_gpu), (HotKind::Board, None)]
        .into_iter()
        .map(|(kind, rated)| hot_limit_status(kind, limits, rated))
        .collect()
}

/// Call after the service accepted a fan write, while still holding the `fans_last` lock: asks
/// for the fan status again and caches it, so the next read shows the write and does not wait
/// for the one-second poll. Returns the cached status. When the service does not answer, `patch`
/// puts what the write changed into the cached copy; the write stands either way.
async fn refresh_fan_status(app: &Arc<App>, patch: impl FnOnce(&mut FansStatus)) -> Option<FansStatus> {
    match send_under_fans_lock(app, &canvas_proto::pipe::PipeRequest::FanStatus).await {
        Ok(canvas_proto::pipe::PipeResponse::FanStatus { status }) => {
            *app.fans.write().await = Some(status.clone());
            Some(status)
        }
        _ => {
            tracing::warn!("the fan status could not be read after a write; the cached status is patched");
            let mut cached = app.fans.write().await;
            if let Some(status) = cached.as_mut() {
                patch(status);
            }
            cached.clone()
        }
    }
}
