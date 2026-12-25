//! The editor's routes: an effect's source, a draft's preview, and the draft on the lights.
//!
//! These are the daemon half of the effect editor (#2). The editor itself is a later PR; what
//! lives here is everything it needs to open a file, render a draft, and try one on the lights
//! without saving anything.

use axum::extract::{Path, Query, State};
use axum::Json;
use canvas_proto::api::{
    DraftRequest, DraftStatus, EffectPreviewRequest, EffectPreviewResponse, EffectSource,
};
use canvas_proto::props::Props;
use canvas_proto::traits::Effect as _;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::state::App;

/// `GET /api/v1/effects/{id}/source`.
///
/// The HTML of an `html:` effect, user or stock, and the file name its Save would write.
/// A Rust built-in has no source: it is part of the app, so the route says so with a 404.
pub async fn effect_source(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<EffectSource>> {
    if let Some((source, file_name)) = app.user_effects.source_and_file_name(&id) {
        return Ok(Json(EffectSource { source: source.to_string(), file_name }));
    }
    // A file that does not parse is in the folder but not in the library. Its source is
    // exactly what the editor needs to fix it, so a valid html: id falls back to the file.
    if let Some(stem) = id.strip_prefix(crate::user_effects::USER_EFFECT_PREFIX) {
        let file_name = format!("{stem}.html");
        // The stem comes out of the URL: it is checked like any other file name, so no
        // folder and no `..` reaches the read.
        if crate::user_effects::check_file_name(&file_name).is_ok() {
            if let Some(path) = crate::user_effects::existing_file(&app.effects_dir, &file_name) {
                // The read is a disk read: on a blocking thread, not a runtime worker.
                let read_from = path.clone();
                let source = tokio::task::spawn_blocking(move || read_effect_source(&read_from))
                    .await
                    .map_err(|e| ApiFailure::internal(format!("the effect read did not finish: {e}")))??;
                let file_name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or(file_name);
                return Ok(Json(EffectSource { source, file_name }));
            }
        }
    }
    // An id that is not an html: effect is a Rust built-in (or one the daemon does not know).
    match crate::api::effects::find_schema(&app.user_effects, &app.stacks, &app.patterns, &id) {
        Some(schema) if !schema.id.starts_with(crate::user_effects::USER_EFFECT_PREFIX) => {
            Err(ApiFailure::not_found(format!(
                "{} is a built-in effect written in Rust; it has no HTML source to edit",
                schema.id
            )))
        }
        _ => Err(ApiFailure::not_found(format!("no effect with the id or name {id}"))),
    }
}

/// Reads an effect file for the source route, through the library's one capped reader.
///
/// A file that does not parse is still a file the editor has to open, so the fallback reads
/// it. The read is capped like every other read of an effect file: a file over
/// [`crate::user_effects::EFFECT_READ_MAX_BYTES`] is refused with a validation error that
/// names its size and the limit, before it is opened (#656).
fn read_effect_source(path: &std::path::Path) -> ApiResult<String> {
    let bytes = match crate::user_effects::read_effect_file(path) {
        Ok(bytes) => bytes,
        Err(error @ crate::user_effects::EffectReadError::TooLarge { .. }) => {
            return Err(ApiFailure::validation(error.to_string()))
        }
        Err(crate::user_effects::EffectReadError::Io(error)) => {
            let name = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "this effect".to_string());
            return Err(ApiFailure::internal(format!(
                "The file for {name} could not be read: another program may be using it, or this \
                 app is not allowed to open it. Close any program that has the file open, then \
                 try again."
            ))
            .logged(format!("{}: {}", path.display(), error)));
        }
    };
    String::from_utf8(bytes).map_err(|error| {
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "this effect".to_string());
        ApiFailure::internal(format!(
            "The file for {name} is not text, so the effect editor cannot open it. Open it in \
             another editor and save it as plain text, then try again."
        ))
        .logged(format!("{}: {}", path.display(), error.utf8_error()))
    })
}

/// How many previews may render at once. Each one can hold a blocking thread for up to the
/// render budget (30 s), so the rest answer 503 with `Retry-After` instead of queueing behind a
/// slow draft until the editor gives up.
pub const PREVIEW_CONCURRENT: usize = 2;

/// `POST /api/v1/effects/preview`.
///
/// The draft's HTML and the editor's props, rendered headless: the schema, the runtime's
/// errors, the check warnings, a source hash, and the 64x40 24-frame loop. No device is
/// touched and nothing is written. At most [`PREVIEW_CONCURRENT`] previews render at once; a
/// request that finds them all busy answers 503 with `Retry-After: 1`.
///
/// The parse and the render run on a blocking thread, so a draft that runs a script past its
/// deadline never holds the API: the runtime stops it at its load or frame budget and the
/// answer says what happened. A draft whose top-level script runs over is refused (422);
/// one whose frame callback runs over still answers with its loop and lists the error, so the
/// editor can keep the last good picture.
pub async fn preview_effect(
    State(app): State<Arc<App>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> ApiResult<Json<EffectPreviewResponse>> {
    let bytes = crate::api::limited_body(body, crate::api::effects::IMPORT_BODY_LIMIT)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiFailure::validation(format!("the body is not a preview request: {e}")))?;
    if !value.is_object() {
        return Err(ApiFailure::validation("the body must be a JSON object"));
    }
    let request: EffectPreviewRequest = serde_json::from_value(value)
        .map_err(|e| ApiFailure::validation(format!("the body is not a preview request: {e}")))?;
    if request.html.len() > canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES {
        return Err(ApiFailure::validation(format!(
            "the draft is {} bytes; the limit is {}",
            request.html.len(),
            canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES
        )));
    }
    // The slot is held until the render is over. A busy answer is a 503 with a retry hint, not
    // a queue: the editor sends a new preview 400 ms after the next keystroke anyway.
    let Ok(slot) = app.preview_slots.clone().try_acquire_owned() else {
        return Err(ApiFailure::service_unavailable(format!(
            "the daemon is already rendering {PREVIEW_CONCURRENT} previews; try again shortly"
        ))
        .with_retry_after(1));
    };
    let scrubber = app.scrubber.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(Json(preview(&request.html, &request.props, slot, &scrubber).await?))
}

/// Renders a draft for [`preview_effect`], off the async workers. The slot stays with the
/// render: a client that goes away does not free it while the render still runs.
async fn preview(
    html: &str,
    props: &Props,
    slot: tokio::sync::OwnedSemaphorePermit,
    scrubber: &canvas_diag::scrub::Scrubber,
) -> Result<EffectPreviewResponse, ApiFailure> {
    let source_hash = crate::user_effects::source_hash(html);
    let id = format!("{}{source_hash}", canvas_proto::consts::DRAFT_ID_PREFIX);
    let html = html.to_string();
    let props = props.clone();
    let scrubber = scrubber.clone();
    tokio::task::spawn_blocking(move || -> Result<EffectPreviewResponse, ApiFailure> {
        let _slot = slot;
        // The same build the lights use, so the preview is judged by the runtime that will
        // run it.
        let mut effect = crate::user_effects::html_effect(&id, &html).map_err(|error| {
            let (line, column) = crate::user_effects::error_position(&error);
            ApiFailure::validation(crate::user_effects::load_error_sentence(&error)).at(line, column)
        })?;
        let schema = effect.schema();
        let thumbnail = crate::thumbnail::render(&mut effect, &props).map_err(|e| {
            ApiFailure::service_unavailable(format!("the preview was given up: {}", e.reason()))
        })?;
        let mut warnings: Vec<String> = effect
            .warnings()
            .iter()
            .map(|warning| format!("the file was read with a part ignored: {warning}"))
            .collect();
        if !crate::thumbnail::body_moves(&thumbnail) {
            warnings.push(crate::thumbnail::NO_MOVEMENT.to_string());
        }
        if crate::thumbnail::body_is_flat(&thumbnail) {
            warnings.push(crate::thumbnail::FLAT_COLOUR.to_string());
        }
        let errors = effect
            .errors()
            .iter()
            .map(|message| {
                let (line, column) = crate::user_effects::error_position(message);
                canvas_proto::api::EffectError {
                    // A 200 body is not touched by the response layer: scrub here (G4).
                    message: crate::api::scrub_errors::scrub_error_text(&scrubber, message),
                    line,
                    column,
                }
            })
            .collect();
        Ok(EffectPreviewResponse {
            schema,
            source_hash,
            errors,
            warnings,
            thumbnail: preview_base64(&thumbnail),
        })
    })
    .await
    .map_err(|e| ApiFailure::internal(format!("the preview task stopped: {e}")))?
}

/// The loop's bytes as base64, for the JSON answer.
fn preview_base64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `GET /api/v1/effects/draft`.
///
/// The draft on the lights, for the editor's banner after a reload. A lease that ran out is
/// ended here first, so the answer never reports a draft that is already over; when ending it
/// could not put the prior effect back, `note` says so.
pub async fn get_draft(State(app): State<Arc<App>>) -> Json<DraftStatus> {
    crate::draft::expire_if_due(&app).await;
    Json(crate::draft::status(&app))
}

/// `PUT /api/v1/effects/draft`.
///
/// Starts the draft, or renews its lease (and updates its props). A draft that does not parse
/// is refused and a running draft is left alone, so a bad keystroke mid-edit never takes the
/// lights off the last good draft. Exactly one of `html`, `stack` and `pattern` is set: #2's
/// editor sends the HTML, the stack builder sends the stack with its epoch and sequence
/// (D95.4.5), and the pattern editor sends the pattern with the same epoch and sequence
/// (0.16.0). An HTML draft may send the same epoch and sequence (#917): both or neither, so an
/// older editor keeps working. A PUT whose build would be the third at once answers 503 with `Retry-After`, like
/// the preview routes: the heartbeat beats survive a missed answer and try again.
pub async fn put_draft(
    State(app): State<Arc<App>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> ApiResult<Json<DraftStatus>> {
    let bytes = crate::api::limited_body(body, crate::api::effects::IMPORT_BODY_LIMIT)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiFailure::validation(format!("the body is not a draft request: {e}")))?;
    if !value.is_object() {
        return Err(ApiFailure::validation("the body must be a JSON object"));
    }
    let mut request: DraftRequest = serde_json::from_value(value)
        .map_err(|e| ApiFailure::validation(format!("the body is not a draft request: {e}")))?;
    // A stack echoed whole from a GET: a field the saved stack holds in `extra` takes
    // the saved value, any other unknown field is refused by name.
    if let Some(stack) = &mut request.stack {
        let saved_stack = app.stacks.get(&stack.id);
        let saved_extra = saved_stack.as_ref().map(|saved| saved.extra.clone()).unwrap_or_default();
        crate::api::reconcile_saved_extra(&mut stack.extra, &saved_extra, "stack")?;
        crate::api::reconcile_stack_layers(stack, saved_stack.as_ref())?;
    }
    if let Some(pattern) = &mut request.pattern {
        let saved_pattern = app.patterns.get(&pattern.id);
        crate::api::reconcile_pattern_nested(pattern, saved_pattern.as_ref())?;
    }
    let set = usize::from(!request.html.is_empty())
        + usize::from(request.stack.is_some())
        + usize::from(request.pattern.is_some());
    if set == 0 {
        return Err(ApiFailure::validation("a draft needs html, stack or pattern"));
    }
    if set > 1 {
        return Err(ApiFailure::validation(
            "send one of html, stack and pattern, not more than one",
        ));
    }
    let applied = if let Some(pattern) = &request.pattern {
        let epoch = request
            .epoch
            .as_deref()
            .ok_or_else(|| ApiFailure::validation("a pattern draft needs an epoch"))?;
        if !crate::epoch::valid_epoch(epoch) {
            return Err(ApiFailure::validation(format!(
                "the epoch {epoch:?} is not 16 hexadecimal characters, as a page makes it"
            )));
        }
        let seq = request
            .seq
            .ok_or_else(|| ApiFailure::validation("a pattern draft needs a seq"))?;
        crate::draft::put_pattern(&app, pattern, epoch, seq).await
    } else if let Some(stack) = &request.stack {
        let epoch = request
            .epoch
            .as_deref()
            .ok_or_else(|| ApiFailure::validation("a stack draft needs an epoch"))?;
        if !crate::epoch::valid_epoch(epoch) {
            return Err(ApiFailure::validation(format!(
                "the epoch {epoch:?} is not 16 hexadecimal characters, as a page makes it"
            )));
        }
        let seq = request
            .seq
            .ok_or_else(|| ApiFailure::validation("a stack draft needs a seq"))?;
        crate::draft::put_stack(&app, stack, &request.props, epoch, seq).await
    } else {
        if request.html.len() > canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES {
            return Err(ApiFailure::validation(format!(
                "the draft is {} bytes; the limit is {}",
                request.html.len(),
                canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES
            )));
        }
        // An HTML draft may carry the page's epoch and sequence, as a stack draft does
        // (#917): both or neither, so an older editor that sends neither keeps working while
        // no epoch owns the slot, and a newer one is ordered against every other window.
        match (&request.epoch, request.seq) {
            (Some(epoch), Some(seq)) => {
                if !crate::epoch::valid_epoch(epoch) {
                    return Err(ApiFailure::validation(format!(
                        "the epoch {epoch:?} is not 16 hexadecimal characters, as a page makes it"
                    )));
                }
                crate::draft::put(&app, &request.html, &request.props, Some(epoch), Some(seq)).await
            }
            (None, None) => crate::draft::put(&app, &request.html, &request.props, None, None).await,
            _ => {
                return Err(ApiFailure::validation(
                    "an HTML draft's epoch and seq must be sent together",
                ))
            }
        }
    }
    .map_err(|error| match error {
        crate::draft::PutError::Build(message) => {
            let (line, column) = crate::user_effects::error_position(&message);
            ApiFailure::validation(crate::user_effects::load_error_sentence(&message))
                .at(line, column)
        }
        crate::draft::PutError::Validation(message) => ApiFailure::validation(message),
        crate::draft::PutError::Conflict(message) => ApiFailure::conflict(message),
        crate::draft::PutError::Internal(message) => ApiFailure::internal(message),
        crate::draft::PutError::Busy => ApiFailure::service_unavailable(format!(
            "the daemon is already rendering {} previews; try again shortly",
            PREVIEW_CONCURRENT
        ))
        .with_retry_after(1),
    })?;
    let mut status = crate::draft::status(&app);
    status.applied = Some(applied);
    Ok(Json(status))
}

/// The query `DELETE /effects/draft` takes: the page's session epoch, when it sends one.
///
/// The field is optional and the route has no request type in `canvas-proto`, so it stays here:
/// a caller that sends no epoch (an earlier editor, the delete-an-effect route) keeps the old
/// behaviour, and one that sends its epoch is answered `applied: false` when it does not own the
/// draft.
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct DeleteDraftQuery {
    #[serde(default)]
    pub epoch: Option<String>,
}

/// `DELETE /api/v1/effects/draft`.
///
/// Stops the draft and puts the prior effect back. Without a draft it is a no-op, so a banner's
/// Stop after a lease already ran out is not an error. The slot always goes: when the prior
/// effect cannot be built, black goes on the lights and `note` says why, with a 200.
///
/// A page that sends its epoch and does not own the draft ends nothing: the answer is
/// `applied: false` and the draft that does own the lights keeps running (D95.4.4, item 4).
pub async fn delete_draft(
    State(app): State<Arc<App>>,
    Query(query): Query<DeleteDraftQuery>,
) -> ApiResult<Json<DraftStatus>> {
    if let Some(epoch) = &query.epoch {
        if !crate::epoch::valid_epoch(epoch) {
            return Err(ApiFailure::validation(format!(
                "the epoch {epoch:?} is not 16 hexadecimal characters, as a page makes it"
            )));
        }
    }
    let outcome = crate::draft::stop(&app, query.epoch.as_deref()).await;
    let mut status = crate::draft::status(&app);
    if query.epoch.is_some() {
        status.applied = Some(outcome.applied);
    }
    Ok(Json(status))
}
