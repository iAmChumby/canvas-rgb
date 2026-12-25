//! The loopback HTTP API on 127.0.0.1:9430.
//!
//! Every route is under `/api/v1`. The G9 guards (bearer token, Origin, Host) run as
//! middleware on the whole router.

pub mod about;
pub mod audio;
pub mod bounds;
pub mod chains;
pub mod diag;
pub mod devices;
pub mod displays;
pub mod editor;
pub mod effects;
pub mod fans;
pub mod lights;
pub mod output;
pub mod patterns;
pub mod peripherals;
pub mod preview;
pub mod safe_start;
pub mod scenes;
pub mod scrub_errors;
pub mod serve;
pub mod settings;
pub mod stack_preview;
pub mod stacks;
pub mod status;
pub mod update;

use axum::routing::{get, patch, post, put};
use axum::Router;
use canvas_proto::api::routes;
use std::sync::Arc;

use crate::state::App;

/// Builds the API router.
pub fn router(app: Arc<App>) -> Router {
    let api = Router::new()
        .route(routes::STATUS, get(status::status))
        .route(routes::ABOUT, get(about::about))
        .route(routes::ABOUT_REPORT, get(about::report))
        .route(routes::SAFE_START, put(safe_start::put_safe_start))
        .route(routes::OUTPUT, get(output::get_output).patch(output::patch_output))
        .route(routes::DEVICES, get(devices::list_devices))
        .route(
            routes::DEVICE_ZONE,
            patch(devices::patch_zone),
        )
        .route(routes::DEVICE_IDENTIFY, post(devices::identify))
        .route(routes::WHITE_BALANCE, get(devices::get_white_balance))
        .route(
            routes::DEVICE_WHITE_BALANCE,
            put(devices::put_white_balance).delete(devices::delete_white_balance),
        )
        .route(routes::EFFECTS, get(effects::list_effects))
        .route(
            routes::EFFECT,
            get(effects::get_effect)
                .put(effects::put_effect)
                .delete(effects::delete_effect),
        )
        .route(
            routes::EFFECTS_IMPORT,
            post(effects::import_effect)
                .layer(axum::extract::DefaultBodyLimit::max(effects::IMPORT_BODY_LIMIT)),
        )
        .route(routes::EFFECT_PRESETS, post(effects::create_preset))
        .route(
            routes::EFFECT_PRESET,
            put(effects::replace_preset).delete(effects::delete_preset),
        )
        .route(routes::EFFECT_ACTIVATE, post(effects::activate))
        .route(routes::EFFECT_DEFAULTS, patch(effects::patch_defaults))
        .route(routes::EFFECT_THUMBNAIL, get(effects::thumbnail))
        .route(routes::EFFECT_FAVORITE, put(effects::put_favorite))
        .route(routes::EFFECT_SOURCE, get(editor::effect_source))
        .route(
            routes::EFFECT_PREVIEW,
            post(editor::preview_effect)
                .layer(axum::extract::DefaultBodyLimit::max(effects::IMPORT_BODY_LIMIT)),
        )
        .route(
            routes::EFFECT_DRAFT,
            get(editor::get_draft)
                .put(editor::put_draft)
                .delete(editor::delete_draft)
                .layer(axum::extract::DefaultBodyLimit::max(effects::IMPORT_BODY_LIMIT)),
        )
        .route(
            routes::SCENES,
            get(scenes::list_scenes).post(scenes::create_scene).put(scenes::put_scenes),
        )
        .route(routes::SCENE_ACTIVE, put(scenes::put_active))
        .route(routes::SCENE, put(scenes::put_scene).delete(scenes::delete_scene))
        .route(routes::GROUP_PROPS, patch(scenes::patch_group_props))
        .route(routes::GROUP_BRIGHTNESS, put(scenes::put_group_brightness))
        .route(routes::GROUP_MOVE, post(scenes::move_group))
        .route(routes::LIGHTS_FLASH, post(scenes::flash_lights))
        .route(routes::LIGHTS, get(lights::list_lights))
        .route(routes::LIGHT, patch(lights::patch_light).delete(lights::delete_light))
        .route(routes::CHAINS, get(chains::list_chains))
        .route(
            routes::CHAIN_SETUP,
            post(chains::start_setup).delete(chains::cancel_setup),
        )
        .route(routes::CHAIN_SETUP_LIGHT, post(chains::light_setup))
        .route(routes::CHAIN_SETUP_COMMIT, post(chains::commit_setup))
        .route(routes::CHAIN_SETUP_EMPTY, post(chains::empty_setup))
        .route(routes::STACKS, get(stacks::list_stacks))
        .route(routes::PATTERNS, get(patterns::list_patterns))
        .route(
            routes::PATTERN,
            get(patterns::get_pattern)
                .put(patterns::put_pattern)
                .delete(patterns::delete_pattern)
                .layer(axum::extract::DefaultBodyLimit::max(effects::IMPORT_BODY_LIMIT)),
        )
        .route(
            routes::STACK_PREVIEW,
            put(stack_preview::put_stack_preview)
                .delete(stack_preview::delete_stack_preview)
                .layer(axum::extract::DefaultBodyLimit::max(effects::IMPORT_BODY_LIMIT)),
        )
        .route(
            routes::STACK,
            get(stacks::get_stack)
                .put(stacks::put_stack)
                .delete(stacks::delete_stack)
                .layer(axum::extract::DefaultBodyLimit::max(effects::IMPORT_BODY_LIMIT)),
        )
        .route(routes::DISPLAYS, get(displays::list_displays))
        .route(
            routes::DISPLAY,
            put(displays::put_display).delete(displays::delete_display),
        )
        .route(routes::DISPLAY_VALUE, put(displays::put_display_value))
        .route(routes::PERIPHERALS, get(peripherals::list_peripherals))
        .route(
            routes::PERIPHERAL,
            get(peripherals::get_peripheral).patch(peripherals::patch_peripheral),
        )
        .route(routes::PERIPHERAL_ACCESS, put(peripherals::put_peripheral_access))
        .route(routes::PERIPHERAL_READ, get(peripherals::get_peripheral_read))
        .route(routes::FANS, get(fans::get_fans))
        .route(routes::FAN_HOT, put(fans::put_fan_hot))
        .route(routes::FAN_GPU_WITHOUT_BOARD, put(fans::put_gpu_without_board))
        .route(routes::FAN_HEADER, patch(fans::patch_header))
        .route(routes::FAN_HEADER_AVAILABILITY, put(fans::put_header_availability))
        .route(routes::FAN_PROFILE, get(fans::get_profile).patch(fans::patch_profile))
        .route(
            routes::FAN_PROFILES,
            get(fans::get_saved_profile).put(fans::put_profile).delete(fans::delete_profile),
        )
        .route(routes::SETTINGS, get(settings::get_settings).put(settings::put_settings))
        .route(routes::AUDIO_SOURCES, get(audio::get_sources))
        .route(routes::AUDIO_SOURCE, put(audio::put_source))
        .route(routes::AUDIO_TEST, put(audio::put_test).get(audio::get_test).delete(audio::delete_test))
        .route(routes::DISMISS_ZONE_PANEL, post(settings::dismiss_zone_panel))
        .route(
            routes::FAULT_DISMISS,
            post(settings::dismiss_fault).delete(settings::show_fault_again),
        )
        .route(routes::ONBOARDING_COMPLETE, post(settings::complete_onboarding))
        .route(routes::CONFIG_EXPORT, get(settings::config_export))
        .route(
            routes::CONFIG_IMPORT,
            post(settings::config_import)
                .layer(axum::extract::DefaultBodyLimit::max(crate::paths::MAX_BUNDLE_BYTES as usize)),
        )
        .route(routes::QUIT, post(status::quit))
        .route(routes::UPDATE_INSTALL, post(update::install))
        .route(routes::DIAG_READBACK, get(diag::readback))
        .route(routes::DIAG_BUNDLE, get(diag::bundle_list).post(diag::bundle_write))
        .route("/api/v1/diag/fail-sensor", post(diag::fail_sensor))
        .route(routes::PREVIEW, get(preview::preview))
        .route(routes::PREVIEW_LIGHTS, get(preview::preview_lights))
        .route(routes::PREVIEW_GROUP, get(preview::preview_group));

    // The layers, in the order they run (the last `.layer` added is the outermost): the
    // scrub layer runs outermost, so it sees the guard's refusals, the bounds' timeout and
    // busy answers, and the routes' own errors and axum's plain-text extractor rejections.
    // The bounds run inside the guard, so a request the guard refuses never holds one of
    // the concurrency cap's slots, and the bounds' answers pass back through the guard,
    // which adds the CORS headers an allowed origin needs to read them (#636).
    api.layer(axum::middleware::from_fn_with_state(
        app.clone(),
        bounds::bounds,
    ))
    .layer(axum::middleware::from_fn_with_state(
        app.clone(),
        crate::auth::guard,
    ))
    .layer(axum::middleware::from_fn_with_state(
        app.clone(),
        scrub_errors::scrub_errors,
    ))
    .with_state(app)
}

/// A JSON request body that must be an object (#913 A-084/A-256), in place of
/// `Json<T>` on the body routes: `Json<Value>`'s own rejections (a missing content
/// type, broken JSON) pass through unchanged, a non-object body is refused with
/// 422, and the value is then read as `T`, answering 422 with serde's own reason
/// (which names an unknown field) when it does not fit. One rule for every body
/// route, with no route list to keep.
pub struct ObjectJson<T>(pub T);

impl<T, S> axum::extract::FromRequest<S> for ObjectJson<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = axum::response::Response;

    async fn from_request(
        req: axum::extract::Request,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        use axum::response::IntoResponse as _;
        let axum::Json(value) =
            <axum::Json<serde_json::Value> as axum::extract::FromRequest<S>>::from_request(
                req, state,
            )
            .await
            .map_err(|rejection| rejection.into_response())?;
        if !value.is_object() {
            return Err(ApiFailure::validation("the body must be a JSON object").into_response());
        }
        serde_json::from_value(value)
            .map(ObjectJson)
            .map_err(|e| {
                ApiFailure::validation(format!("the request body does not parse: {e}")).into_response()
            })
    }
}

/// Refuses a body that is not an object, or names its first field outside `allowed`
/// (#913 A-256). For the routes whose body type is also a saved file type: the type
/// itself stays lenient for files, and the route carries the strictness.
pub fn strict_object_keys(
    body: &serde_json::Value,
    what: &str,
    allowed: &[&str],
) -> ApiResult<()> {
    let serde_json::Value::Object(map) = body else {
        return Err(ApiFailure::validation(format!(
            "the {what} body must be a JSON object"
        )));
    };
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ApiFailure::validation(format!(
                "unknown field `{key}` in the {what} body"
            )));
        }
    }
    Ok(())
}

/// [`strict_object_keys`] for a body that may echo a saved entry whole (#913):
/// a field outside `allowed` is accepted only when the saved entry holds that key in its
/// `extra` — a field a later version wrote and this build kept. Such a key is removed from
/// the body here, so the body's value is never trusted as new data; the save's own merge
/// puts the saved value back. Any other unknown field is refused by name, as before.
pub fn strict_object_keys_saved(
    body: &mut serde_json::Value,
    what: &str,
    allowed: &[&str],
    saved: &serde_json::Map<String, serde_json::Value>,
) -> ApiResult<()> {
    let serde_json::Value::Object(map) = body else {
        return Err(ApiFailure::validation(format!(
            "the {what} body must be a JSON object"
        )));
    };
    let mut echoed: Vec<String> = Vec::new();
    for key in map.keys() {
        if allowed.contains(&key.as_str()) {
            continue;
        }
        if saved.contains_key(key) {
            echoed.push(key.clone());
        } else {
            return Err(ApiFailure::validation(format!(
                "unknown field `{key}` in the {what} body"
            )));
        }
    }
    for key in echoed {
        map.remove(&key);
    }
    Ok(())
}

/// The same rule for a nested saved type already parsed out of a body (a scene inside a
/// scenes write, a preset inside an effect write): a key in `extra` the saved entry does
/// not hold is refused by name, and a key it does hold takes the saved value, whatever the
/// body said. Keys the saved entry holds but the body left out are the save's merge to add.
pub fn reconcile_saved_extra(
    extra: &mut serde_json::Map<String, serde_json::Value>,
    saved: &serde_json::Map<String, serde_json::Value>,
    what: &str,
) -> ApiResult<()> {
    for key in extra.keys() {
        if !saved.contains_key(key) {
            return Err(ApiFailure::validation(format!(
                "unknown field `{key}` in the {what} body"
            )));
        }
    }
    for (key, value) in extra.iter_mut() {
        if saved.contains_key(key) {
            *value = saved[key].clone();
        }
    }
    Ok(())
}

/// The nested rule for a scene's groups (#913): each group is matched to the saved group
/// of the same id; an echoed kept field takes the saved value, one the body left out is
/// merged back from the saved group, and any other unknown field inside a group —
/// including any kept field on a group the saved scene has no match for — is refused by name.
pub fn reconcile_groups(
    scene: &mut canvas_proto::scene::Scene,
    saved: &canvas_proto::scene::Scene,
) -> ApiResult<()> {
    for group in &mut scene.groups {
        match saved.groups.iter().find(|saved_group| saved_group.id == group.id) {
            Some(old) => {
                reconcile_saved_extra(&mut group.extra, &old.extra, "group")?;
                for (key, value) in &old.extra {
                    group.extra.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
            None => reconcile_saved_extra(&mut group.extra, &serde_json::Map::new(), "group")?,
        }
    }
    Ok(())
}

/// The nested rule for a stack already parsed out of a body (#913): each layer is matched
/// to the saved layer of the same id, and a mask to that layer's saved mask. An echoed
/// kept field takes the saved value; any other unknown field inside a layer or a mask is
/// refused by name. What the body left out is the save's merge to add.
pub fn reconcile_stack_layers(
    stack: &mut canvas_proto::stack::Stack,
    saved: Option<&canvas_proto::stack::Stack>,
) -> ApiResult<()> {
    for layer in &mut stack.layers {
        let saved_layer = saved.and_then(|s| s.layers.iter().find(|l| l.id == layer.id));
        match saved_layer {
            Some(old) => reconcile_saved_extra(&mut layer.extra, &old.extra, "layer")?,
            None => reconcile_saved_extra(&mut layer.extra, &serde_json::Map::new(), "layer")?,
        }
        if let Some(mask) = &mut layer.mask {
            let saved_mask = saved_layer.and_then(|l| l.mask.as_ref());
            match saved_mask {
                Some(old) => reconcile_saved_extra(&mut mask.extra, &old.extra, "mask")?,
                None => reconcile_saved_extra(&mut mask.extra, &serde_json::Map::new(), "mask")?,
            }
        }
    }
    Ok(())
}

/// The nested rule for a pattern already parsed out of a body (#913): `built_on` (and its
/// grid), the `playback` and each frame's `transition` (matched by frame order) take the
/// saved pattern's values for echoed kept fields, and any other unknown field inside one
/// of them is refused by name. What the body left out is the save's merge to add.
pub fn reconcile_pattern_nested(
    pattern: &mut canvas_proto::pattern::Pattern,
    saved: Option<&canvas_proto::pattern::Pattern>,
) -> ApiResult<()> {
    let empty = serde_json::Map::new();
    let saved_built = saved.map(|p| &p.built_on.extra).unwrap_or(&empty);
    reconcile_saved_extra(&mut pattern.built_on.extra, saved_built, "built_on")?;
    if let Some(grid) = &mut pattern.built_on.grid {
        let saved_grid =
            saved.and_then(|p| p.built_on.grid.as_ref()).map(|g| &g.extra).unwrap_or(&empty);
        reconcile_saved_extra(&mut grid.extra, saved_grid, "grid")?;
    }
    if let Some(playback) = &mut pattern.playback {
        let saved_playback =
            saved.and_then(|p| p.playback.as_ref()).map(|p| &p.extra).unwrap_or(&empty);
        reconcile_saved_extra(&mut playback.extra, saved_playback, "playback")?;
    }
    for (index, frame) in pattern.frames.iter_mut().enumerate() {
        if let Some(transition) = &mut frame.transition {
            let saved_transition = saved
                .and_then(|p| {
                    if index < p.frames.len() {
                        Some(&p.frames[index])
                    } else {
                        None
                    }
                })
                .and_then(|f| f.transition.as_ref())
                .map(|t| &t.extra)
                .unwrap_or(&empty);
            reconcile_saved_extra(&mut transition.extra, saved_transition, "transition")?;
        }
    }
    Ok(())
}

/// An API error with its HTTP status.
#[derive(Debug)]
pub struct ApiFailure {
    pub status: axum::http::StatusCode,
    pub code: &'static str,
    pub message: String,
    /// A `Retry-After` header, in seconds, when the answer says to try again later.
    pub retry_after: Option<u64>,
    /// The line in a draft's script, when the failure is the runtime refusing it.
    pub line: Option<u32>,
    /// The column, when the runtime gave one.
    pub column: Option<u32>,
    /// A specific next step that overrides [`scrub_errors::hint_for`] when one fits (#927).
    pub hint: Option<&'static str>,
    /// The raw error behind the message, set by [`ApiFailure::logged`] only.
    pub details: Option<String>,
}

impl ApiFailure {
    pub fn new(status: axum::http::StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), retry_after: None, line: None, column: None, hint: None, details: None }
    }

    /// Sets the next step shown with this error, overriding any code-level default.
    pub fn with_hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }

    /// Adds `Retry-After: <seconds>` to the answer.
    pub fn with_retry_after(mut self, seconds: u64) -> Self {
        self.retry_after = Some(seconds);
        self
    }

    /// Adds the runtime's position to the answer, for the editor's error gutter.
    pub fn at(mut self, line: Option<u32>, column: Option<u32>) -> Self {
        self.line = line;
        self.column = column;
        self
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(
            axum::http::StatusCode::NOT_FOUND,
            canvas_proto::api::error_codes::NOT_FOUND,
            message,
        )
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            canvas_proto::api::error_codes::VALIDATION,
            message,
        )
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(
            axum::http::StatusCode::CONFLICT,
            canvas_proto::api::error_codes::CONFLICT,
            message,
        )
    }

    pub fn service_unavailable(message: impl Into<String>) -> Self {
        Self::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            canvas_proto::api::error_codes::SERVICE_UNAVAILABLE,
            message,
        )
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            canvas_proto::api::error_codes::INTERNAL,
            message,
        )
    }
}

impl ApiFailure {
    /// Writes the raw error (an OS code, a path) to the log and puts it in the answer's `details`,
    /// for a problem report (#794). It never goes into the message: the message is a sentence for
    /// the person (#801).
    ///
    /// A file the store could not read at start is never written over until the next start, so
    /// a sentence that ends in [`WRITE_NEXT_STEP`] asks for the restart instead.
    pub(crate) fn logged(mut self, error: impl std::fmt::Display) -> Self {
        let error = error.to_string();
        tracing::warn!(error = %error, "{}", self.message);
        if error.contains("could not be read at start") {
            self.message = self.message.replace(WRITE_NEXT_STEP, RESTART_STEP);
        }
        self.details = Some(error);
        self
    }
}

/// The next step after a file canvas-rgb could not write.
pub(crate) const WRITE_NEXT_STEP: &str = "Close any program that has canvas-rgb's files open, then \
     try again. If it keeps failing, restart canvas-rgb.";

/// The next step when canvas-rgb will not write a file until it has started again.
const RESTART_STEP: &str = "canvas-rgb could not read it when it started, so it will not write over \
     it. Restart canvas-rgb, then try again.";

/// The sentence a failed save answers with. `what` finishes "Couldn't ...".
pub(crate) fn unwritten(what: &str) -> String {
    format!("Couldn't {what}. The file could not be written. {WRITE_NEXT_STEP}")
}

impl axum::response::IntoResponse for ApiFailure {
    fn into_response(self) -> axum::response::Response {
        let body = canvas_proto::api::ApiError {
            error: self.code.to_string(),
            message: self.message,
            line: self.line,
            column: self.column,
            // #576/#927: the next step, in plain words. The response layer scrubs it with the message.
            hint: self.hint.or_else(|| scrub_errors::hint_for(self.code)).map(str::to_string),
            details: self.details,
        };
        let mut response = (self.status, axum::Json(body)).into_response();
        if let Some(seconds) = self.retry_after {
            if let Ok(value) = axum::http::HeaderValue::from_str(&seconds.to_string()) {
                response.headers_mut().insert(axum::http::header::RETRY_AFTER, value);
            }
        }
        response
    }
}

/// The result type every handler returns.
pub type ApiResult<T> = Result<T, ApiFailure>;

/// A whole-document write's failure: the API's usual error, or the `409` that means its `rev` is
/// stale (#473, the Conflicts flow).
///
/// A stale save answers `409` with `error` [`canvas_proto::api::error_codes::STALE`] and a
/// [`canvas_proto::rev::StaleWrite`] body whose `current` is the document as it is now (`null` when
/// it was removed). The other `409`s keep [`canvas_proto::api::error_codes::CONFLICT`], so a client
/// tells them apart by the `error` code, never by the status.
pub enum WriteFailure {
    /// Any other failure, answered as the API always answers it.
    Api(ApiFailure),
    /// The document changed in another window (`current` is it as it is now) or was removed.
    Stale { message: String, current: serde_json::Value },
}

impl WriteFailure {
    /// A save made from an older `rev`: `current` is the document as it is now.
    pub fn changed<T: serde::Serialize>(what: &str, current: &T) -> Self {
        Self::Stale {
            message: format!(
                "this {what} was changed in another window; its current state is in `current`"
            ),
            current: serde_json::to_value(current).unwrap_or(serde_json::Value::Null),
        }
    }

    /// A save made from a `rev` for a document that was removed in another window.
    pub fn removed(what: &str) -> Self {
        Self::Stale {
            message: format!("this {what} was removed in another window"),
            current: serde_json::Value::Null,
        }
    }
}

impl From<ApiFailure> for WriteFailure {
    fn from(failure: ApiFailure) -> Self {
        Self::Api(failure)
    }
}

impl axum::response::IntoResponse for WriteFailure {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Api(failure) => axum::response::IntoResponse::into_response(failure),
            Self::Stale { message, current } => (
                axum::http::StatusCode::CONFLICT,
                axum::Json(canvas_proto::rev::StaleWrite {
                    error: canvas_proto::api::error_codes::STALE.to_string(),
                    message,
                    // `Some(null)` and `None` both write `"current": null`; the document's place
                    // is always there, so a reader's own shape never changes.
                    current: Some(current),
                }),
            )
                .into_response(),
        }
    }
}

/// Reads the boolean query parameter `key` from the raw query: `true` or `1` is on; `false`, `0` or
/// no `key` is off. Any other value, or `key` given twice, is a validation error in the API's JSON
/// shape (a typed extractor would answer with axum's plain-text 400). One rule for every flag
/// (`?fresh=`, `?rescan=`), so a typo is an error and never a silent plain read.
pub fn parse_flag(query: Option<&str>, key: &str) -> Result<bool, ApiFailure> {
    let mut seen: Option<&str> = None;
    for pair in query.unwrap_or("").split('&') {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if name != key {
            continue;
        }
        if seen.is_some() {
            return Err(ApiFailure::validation(format!("{key} is given more than once")));
        }
        seen = Some(value);
    }
    match seen {
        None | Some("false") | Some("0") => Ok(false),
        Some("true") | Some("1") => Ok(true),
        Some(other) => Err(ApiFailure::validation(format!("{key} is {other}; use true, false, 1 or 0"))),
    }
}

/// A request body, within `limit` bytes, or the API's own error shape.
///
/// The body is read as bytes so an oversized one is answered with [`ApiFailure`] and not with
/// axum's plain-text rejection. The import, the preview and the draft all use this, so the
/// three carry the same cap and say the same thing when a body is over it.
pub fn limited_body(
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
    limit: usize,
) -> ApiResult<axum::body::Bytes> {
    body.map_err(|rejection| match rejection {
        axum::extract::rejection::BytesRejection::FailedToBufferBody(
            axum::extract::rejection::FailedToBufferBody::LengthLimitError(_),
        ) => ApiFailure::new(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            canvas_proto::api::error_codes::VALIDATION,
            format!("the request body is over the limit of {limit} bytes"),
        ),
        other => ApiFailure::validation(format!("the request body could not be read: {other}")),
    })
}
