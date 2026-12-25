//! The stack routes: list, read, save and delete a saved effect stack (D95.4.1).
//!
//! A stack is written whole and read whole: the editor holds the draft and saves once, so a
//! reorder is one write and one undo step. The file is written atomically through
//! [`crate::storage::write_json`], like every other saved file.

use axum::extract::{Path, Query, State};
use axum::Json;
use canvas_proto::api::{
    DeleteStackQuery, DeleteStackResponse, StackDetail, StackLayerState, StackLayerStatus,
    StackSummary, StacksResponse,
};
use canvas_proto::config::EFFECTS_FILE;
use canvas_proto::rev::WriteQuery;
use canvas_proto::stack::{Stack, STACK_ID_PREFIX};
use std::sync::Arc;

use crate::api::{effects, ApiFailure, ApiResult, WriteFailure};
use crate::state::App;
use crate::stacks::{KnownEffects, StacksError};

/// `GET /api/v1/stacks`.
pub async fn list_stacks(State(app): State<Arc<App>>) -> Json<StacksResponse> {
    let stacks = app.stacks.all();
    let known = KnownEffects::from_user(&app.user_effects);
    Json(StacksResponse {
        stacks: stacks.iter().map(|stack| summary(&known, stack)).collect(),
    })
}

/// A stack as the library lists it.
fn summary(known: &KnownEffects, stack: &Stack) -> StackSummary {
    let missing = stack
        .layers
        .iter()
        .filter(|layer| {
            crate::stacks::layer_effect_id(known, &layer.effect).is_none()
                || layer.mask.as_ref().is_some_and(|mask| {
                    crate::stacks::layer_effect_id(known, &mask.effect).is_none()
                })
        })
        .map(|layer| layer.id.clone())
        .collect();
    StackSummary {
        id: stack.id.clone(),
        name: stack.name().to_string(),
        layers: stack.layers.len() as u32,
        // The number the scene's HTML limit counts for a group playing this stack: one slot for a
        // layer's HTML effect and one for an HTML mask that resolves, not one per layer
        // ([`crate::stacks::html_slots`]). The field keeps the spine's name.
        html_layers: stack
            .layers
            .iter()
            .map(|layer| crate::stacks::html_slots(layer, known) as u32)
            .sum(),
        missing,
    }
}

/// `GET /api/v1/stacks/{id}`: the whole stack and what each layer is doing.
pub async fn get_stack(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<StackDetail>> {
    let stack = app
        .stacks
        .get(&id)
        .ok_or_else(|| ApiFailure::not_found(format!("no stack with the id or name {id}")))?;
    // The group of the active scene that plays the stack: its layers resolve in that group's
    // canvas. A stack no group plays resolves in the legacy layout's, until the layout is gone.
    let group = crate::scenes::groups_playing(&app, &stack.id).await.into_iter().next();
    let layers = layer_statuses(&app, &stack, group.as_deref());
    Ok(Json(StackDetail { stack, layers }))
}

/// What each layer is doing: its effect missing, the area empty, or the runtime's own report.
///
/// `group` is the group of the active scene that plays the stack: an area that matches no light
/// of that group paints nothing.
fn layer_statuses(app: &Arc<App>, stack: &Stack, group: Option<&str>) -> Vec<StackLayerStatus> {
    let runtime = if app.stacks.running_id().as_deref() == Some(stack.id.as_str()) {
        app.stacks.runtime_statuses()
    } else {
        Vec::new()
    };
    let book = app.stacks.areas();
    let areas = crate::stack::read_recovering(&book);
    let known = KnownEffects::from_user(&app.user_effects);
    stack
        .layers
        .iter()
        .map(|layer| {
            let (status, last_ms) = if layer.effect.starts_with(STACK_ID_PREFIX) {
                (StackLayerState::NestedStack, None)
            } else if crate::stacks::layer_effect_id(&known, &layer.effect).is_none() {
                (StackLayerState::MissingEffect, None)
            } else if layer.mask.as_ref().is_some_and(|mask| {
                crate::stacks::layer_effect_id(&known, &mask.effect).is_none()
            }) {
                // The layer runs; its mask does not, so it draws unmasked (#256).
                (StackLayerState::MissingEffect, None)
            } else if areas.is_empty_area(group, &layer.area) {
                (StackLayerState::NoArea, None)
            } else if let Some(reported) = runtime.iter().find(|status| status.id == layer.id) {
                (reported.status, reported.last_ms)
            } else {
                (StackLayerState::Ok, None)
            };
            StackLayerStatus { id: layer.id.clone(), status, last_ms }
        })
        .collect()
}

/// `PUT /api/v1/stacks/{id}`.
///
/// The whole document in, the saved stack out. `?expected_rev=N` names the `rev` the body was
/// made from: a save from an older one is `409` with `error` `stale` and the stack as it is now in
/// `current` (this is the Conflicts flow, #473). 409 `conflict` when the name is another stack's,
/// ignoring case; 422 for a name, a layer id, a cap or a value that breaks the rules; 404 is not
/// used: a PUT of a new stack creates it. The answer carries the `rev` the stack was saved at.
pub async fn put_stack(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<WriteQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Json<Stack>, WriteFailure> {
    // The body is read as bytes, so a body that is not a stack is answered with the API's own
    // error shape and its reason (an unknown blend mode, say), not axum's plain text.
    let bytes = crate::api::limited_body(body, effects::IMPORT_BODY_LIMIT)?;
    // `Stack` is also the shape saved in `stacks.json`, so it stays lenient for files;
    // the route refuses an unknown top-level field by name (#913 A-256). Fields inside
    // a layer stay lenient: they are the saved document's, kept for a newer build.
    let mut value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiFailure::validation(format!("the body is not a stack: {e}")))?;
    // The id is the path: `stack:<name>`, or the bare name the builder uses. A save never
    // renames, so a body that names a different stack is refused. A field the saved stack
    // holds in `extra` may be echoed back whole: stripped here, merged back
    // by `Stacks::put_checked`.
    let canonical = if id.starts_with(STACK_ID_PREFIX) {
        id.clone()
    } else {
        format!("{STACK_ID_PREFIX}{id}")
    };
    let saved_stack = app.stacks.get(&canonical);
    let saved_extra = saved_stack.as_ref().map(|saved| saved.extra.clone()).unwrap_or_default();
    crate::api::strict_object_keys_saved(&mut value, "stack", &["id", "rev", "layers"], &saved_extra)?;
    let mut stack: Stack = serde_json::from_value(value)
        .map_err(|e| ApiFailure::validation(format!("the body is not a stack: {e}")))?;
    if stack.id != canonical {
        return Err(ApiFailure::validation(format!(
            "the stack's id in the body ({}) does not match the path ({canonical})",
            stack.id
        ))
        .into());
    }

    let known = KnownEffects::from_user(&app.user_effects);
    // A layer names an effect by the id the builder takes. A body that used the display name
    // is stored with the id, so the layer paints and its status is never an ok that draws
    // nothing; a name nothing builds is left as it is and reported missing. The same helper
    // checks the rules, so a Save, a preview and a draft refuse the same stacks.
    crate::stacks::canonicalise_and_validate(&mut stack, &app.stacks, &known).map_err(
        |refusal| match refusal {
            crate::stacks::StackRefusal::Conflict(message) => ApiFailure::conflict(message),
            crate::stacks::StackRefusal::Invalid(message) => ApiFailure::validation(message),
        },
    )?;
    // The nested rule for the layers and their masks (#913): an echoed kept field takes
    // the saved value, any other unknown field inside a layer or a mask is refused by
    // name; what the body left out is merged back by `Stacks::put_checked`.
    crate::api::reconcile_stack_layers(&mut stack, saved_stack.as_ref())?;
    crate::unit::on_its_own(
        "saving the stack",
        put_the_stack(app, stack, known, query.expected_rev),
    )
    .await
}

/// The save and the live update, on their own task: the update finishes after the request leaves.
async fn put_the_stack(
    app: Arc<App>,
    stack: Stack,
    known: KnownEffects,
    expected_rev: Option<u64>,
) -> Result<Json<Stack>, WriteFailure> {
    // The scene must not start more HTML runtimes than a scene may: a save is refused only when
    // it puts a scene that plays this stack over the limit (crate::scenes::check_stack_html_limit).
    // The scene lock is held from the check to the end of the save, as every scene write holds
    // it, so a scene save cannot land between the two and leave a scene over the limit on file.
    let _scene_lock = app.scene.lock().await;
    crate::scenes::check_stack_html_limit(&app, &stack)
        .await
        .map_err(ApiFailure::validation)?;
    // The file is written on a blocking thread: the write syncs to disk (#241).
    let stacks = Arc::clone(&app.stacks);
    let saved = tokio::task::spawn_blocking(move || stacks.put_checked(stack, &known, expected_rev))
        .await
        .map_err(|e| ApiFailure::internal(format!("the stack save did not finish: {e}")))?
        .map_err(stack_failure)?;

    // A save of the stack that is on the engine updates its live values, so a blend or an
    // opacity shows at once; a changed structure waits for the activation that Save also does.
    let structure = crate::stack::structure_hash(&crate::stack::structure(&saved, &|id| {
        app.user_effects
            .source_and_file_name(id)
            .map(|(source, _)| source.to_string())
    }));
    if app.stacks.running_is(&saved.id, &structure) {
        app.stacks.update_live(&saved);
    }
    tracing::info!(stack = %saved.id, layers = saved.layers.len(), "a stack was saved");
    Ok(Json(saved))
}

/// Why a stack save failed, as the route answers it: a stale `rev` carries the stack as it is now.
fn stack_failure(error: StacksError) -> WriteFailure {
    match error {
        StacksError::Invalid(message) => ApiFailure::validation(message).into(),
        StacksError::Conflict(message) => ApiFailure::conflict(message).into(),
        StacksError::Stale(Some(current)) => WriteFailure::changed("stack", &*current),
        StacksError::Stale(None) => WriteFailure::removed("stack"),
        StacksError::Io(message) => {
            ApiFailure::internal(crate::api::unwritten("save the stack")).logged(message).into()
        }
    }
}

/// `DELETE /api/v1/stacks/{id}`.
///
/// A stack a group plays is only deleted with `?force=true`: a group of some scene names it,
/// and that group would go dark. The refusal names the scenes, so the owner knows where it is
/// used. A forced delete removes the stack, its presets and its favourite, and the group that
/// played it goes dark with a note (D95.1.6, D95.4.7).
///
/// The whole delete runs on a task of its own, as a chain commit does: `effects.json` and
/// `stacks.json` are one set write (#681), so a client that goes away or a failed write never
/// leaves the presets and favourite gone and the stack standing.
pub async fn delete_stack(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<DeleteStackQuery>,
) -> ApiResult<Json<DeleteStackResponse>> {
    tokio::spawn(async move { delete_the_stack(app, id, query).await })
        .await
        .unwrap_or_else(|e| {
            Err(ApiFailure::internal(format!("the stack delete did not finish: {e}")))
        })
}

/// The delete itself, on the detached task [`delete_stack`] starts.
async fn delete_the_stack(
    app: Arc<App>,
    id: String,
    query: DeleteStackQuery,
) -> ApiResult<Json<DeleteStackResponse>> {
    let stack = app
        .stacks
        .get(&id)
        .ok_or_else(|| ApiFailure::not_found(format!("no stack with the id or name {id}")))?;

    // The delete replaces what is on the lights: the draft gate is held across it, so a draft
    // is not put over by accident.
    let _gate = app.draft.gate().lock().await;

    // Every group of every scene: a stack in a scene that is not active is still in use.
    let named_by = crate::scenes::scenes_playing(&app, &stack.id).await;
    if !named_by.is_empty() && !query.force {
        let names: Vec<String> = named_by.iter().map(|(_, name)| name.clone()).collect();
        return Err(ApiFailure::conflict(format!(
            "{} plays in {}. Delete it anyway and the groups that play it go dark.",
            stack.id.strip_prefix(STACK_ID_PREFIX).unwrap_or(&stack.id),
            names.join(", ")
        )));
    }

    // Its presets and its favourite are keyed by the id and would be unreachable with it gone.
    // They leave in the same set write as the stack: a failed write puts both files back, so a
    // preset or favourite never points at a stack that is gone (#681).
    finish_stack_delete(Arc::clone(&app), id, stack, named_by).await
}

/// The write and the rest of a stack delete, for a stack the route read a moment ago.
///
/// Public so a test can drive the delete with a stack another request removed before the set
/// write: that is a 404, as the two-write delete answered, never a 500 (#681).
pub async fn finish_stack_delete(
    app: Arc<App>,
    requested: String,
    stack: Stack,
    named_by: Vec<(String, String)>,
) -> ApiResult<Json<DeleteStackResponse>> {
    let sid = stack.id.clone();
    let stacks = Arc::clone(&app.stacks);
    let save_sid = sid.clone();
    let missing_id = requested.clone();
    let (taken_presets, favorite_removed) = crate::store_io::store_save_rolled(
        &app,
        |store| {
            let effects_before = store.effects.clone();
            let taken_presets = store.effects.presets.remove(&sid);
            let before = store.effects.favorites.len();
            store.effects.favorites.retain(|favorite| favorite != &sid);
            let favorite_removed = store.effects.favorites.len() != before;
            Ok(((taken_presets, favorite_removed), effects_before))
        },
        move |store| {
            let files = vec![(store.home.join(EFFECTS_FILE), store.effects_set_bytes()?)];
            match stacks.delete_with_files(&save_sid, files) {
                Ok(true) => Ok(()),
                // The stack vanished between the read above and the set write: nothing was
                // written, and the rollback below puts the memory back.
                Ok(false) => Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "the stack is gone",
                )),
                Err(e) => Err(std::io::Error::other(e.to_string())),
            }
        },
        move |before, store, e, _| {
            store.effects = before;
            if e.kind() == std::io::ErrorKind::NotFound {
                return ApiFailure::not_found(format!("no stack with the id or name {missing_id}"));
            }
            ApiFailure::internal(crate::api::unwritten("delete the stack")).logged(e)
        },
    )
    .await?;
    let presets_removed = taken_presets.as_ref().map_or(0, Vec::len);
    let removed = stack;

    // A stack a group plays ends with that group dark and a note, the ending a deleted prior
    // effect gets.
    let running = app.stacks.running_id().as_deref() == Some(removed.id.as_str());
    app.stacks.clear_running();
    let mut note = None;
    if running || !named_by.is_empty() {
        // A draft of this stack holds the lights: it ends here, before the stack is gone, or it
        // would put a stack that cannot be built any more back on the lights.
        let drafted = app.draft.snapshot().is_some_and(|slot| slot.id == removed.id);
        if drafted {
            let ended = crate::draft::stop_locked(&app, None).await;
            if let Some(ended) = ended.ended {
                if let Some(note) = ended.note {
                    tracing::warn!(%note, "the draft ended when the stack it played was deleted");
                }
            }
        }
        // The active scene goes on again: the group that played the stack cannot build it any
        // more, so that group is dark and the others run. A draft that holds the lights keeps
        // them: the scene waits for it.
        if !app.draft.is_active() {
            crate::scenes::apply_active_ungated(&app, false).await;
        }
        note = Some(crate::api::scrub_errors::scrub_error_text(
            &app.scrubber.lock().unwrap_or_else(|e| e.into_inner()),
            &format!(
                "{} was deleted, so the groups that played it are dark",
                removed.id.strip_prefix(STACK_ID_PREFIX).unwrap_or(&removed.id)
            ),
        ));
        tracing::warn!(stack = %removed.id, "a stack a group played was deleted");
    }
    tracing::info!(stack = %removed.id, presets_removed, favorite_removed, "a stack was deleted");

    Ok(Json(DeleteStackResponse {
        ok: true,
        id: removed.id,
        presets_removed,
        favorite_removed,
        note,
    }))
}
