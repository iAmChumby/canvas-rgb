//! The effect routes: list, detail, activate, props and favourites.

use axum::extract::{Path, Query, State};
use axum::response::IntoResponse;
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::api::{
    ActivateEffect, DeleteEffectQuery, DeleteEffectResponse, DraftEnded, EffectDetail, EffectSummary,
    EffectsResponse, FailedEffect, ImportEffect, ImportEffectResponse, PresetCreate, PresetReplace,
    PresetsResponse, SetFavorite,
};
use canvas_proto::props::{Preset, Props, PropertySchema};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::state::App;
use crate::user_effects::UserEffects;

/// Every effect's schema: the twelve built-ins first, then the user HTML effects sorted by
/// name, then the saved stacks (D95.4.2), then the saved patterns (0.16.0). The registry is read
/// once per call: it is cheap (twelve effects) and always reflects the current build.
///
/// A stack's schema is derived from the effects its layers name (D95.4.3), and never from
/// another stack: a stack cannot contain a stack, so a nested layer contributes no property.
/// A pattern's schema is its id, its name and what it was built on, with no property at all.
pub fn schemas(
    user: &UserEffects,
    stacks: &crate::stacks::Stacks,
    patterns: &crate::patterns::Patterns,
) -> Vec<PropertySchema> {
    let mut all: Vec<PropertySchema> =
        canvas_effects::registry().into_iter().map(|f| f().schema()).collect();
    all.extend(user.schemas());
    let effects = all.clone();
    for stack in stacks.all() {
        // A layer is read by the exact id, as it is built: one that does not build asks for no
        // capture.
        all.push(crate::stack::schema_for(&stack, &|id| effects.iter().find(|s| s.id == id).cloned()));
    }
    for pattern in patterns.all() {
        all.push(crate::pattern_effect::schema(&pattern));
    }
    all
}

/// A schema by id, case-insensitively, or else by display name: the same match `find_schema`
/// makes over the whole list.
fn find_among(all: &[PropertySchema], id: &str) -> Option<PropertySchema> {
    all.iter()
        .find(|s| s.id.eq_ignore_ascii_case(id))
        .or_else(|| all.iter().find(|s| s.name.eq_ignore_ascii_case(id)))
        .cloned()
}

/// Finds a schema by id, case-insensitively (the CLI matches names case-insensitively).
///
/// The hidden onboarding effects are found here (so the activate route runs them) but are
/// not in [`schemas`], so they never reach `GET /effects`.
pub fn find_schema(
    user: &UserEffects,
    stacks: &crate::stacks::Stacks,
    patterns: &crate::patterns::Patterns,
    id: &str,
) -> Option<PropertySchema> {
    let id = id.trim();
    let mut all = schemas(user, stacks, patterns);
    all.extend(canvas_effects::onboard::hidden_schemas());
    find_among(&all, id)
}

/// The schema a stack's layer runs with: a built-in, a user effect or a hidden onboarding one,
/// never a stack (a layer names an effect it can build, and a stack cannot nest, D95.4.8).
fn layer_schema(user: &UserEffects, id: &str) -> Option<PropertySchema> {
    let mut all: Vec<PropertySchema> =
        canvas_effects::registry().into_iter().map(|f| f().schema()).collect();
    all.extend(user.schemas());
    all.extend(canvas_effects::onboard::hidden_schemas());
    find_among(&all, id)
}

/// The user effect files that did not load, with why: a parse error or a load timeout.
fn failed_effects(user: &UserEffects, scrubber: &crate::scrub::Scrubber) -> Vec<FailedEffect> {
    user.failures()
        .into_iter()
        .map(|(path, error)| FailedEffect {
            file: scrubber.scrub(
                &path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.to_string_lossy().into_owned()),
            ),
            // A 200 body never reaches the error layer: scrub it where it is built (P7).
            error: crate::api::scrub_errors::scrub_error_text(scrubber, &error),
        })
        .collect()
}

/// `GET /api/v1/effects`.
///
/// A pattern is listed with the effects, tagged with its kind and the device it was built on
/// (0.16.0): the picker's fit marks and the library's dot tile read that, and the page offers
/// one list rather than a second library.
pub async fn list_effects(State(app): State<Arc<App>>) -> Json<EffectsResponse> {
    let (favorites, scene) = {
        let store = app.store.read().await;
        (
            store.effects.favorites.clone(),
            crate::scenes::active_scene(&store.scenes).clone(),
        )
    };
    let patterns = app.patterns.all();
    let effects: Vec<EffectSummary> = schemas(&app.user_effects, &app.stacks, &app.patterns)
        .into_iter()
        .map(|s| {
            let built = patterns.iter().find(|p| p.id.eq_ignore_ascii_case(&s.id));
            EffectSummary {
                kind: match built {
                    Some(_) => canvas_proto::api::EffectKind::Pattern,
                    None => canvas_proto::api::EffectKind::Canvas,
                },
                built_on: built.map(|p| p.built_on.clone()),
                favorite: favorites.iter().any(|f| f == &s.id),
                id: s.id,
                name: s.name,
                description: s.description,
                needs: s.needs,
            }
        })
        .collect();
    // The first effect the active scene plays, in the scene's order: what the library marks as
    // running. Every group plays its own, so this is a summary and not one engine effect.
    let active = crate::scenes::running_effect(&scene).map(|(id, _)| id);
    let failed = failed_effects(&app.user_effects, &app.scrubber.lock().unwrap_or_else(|e| e.into_inner()));
    let built = app.scene.failures();
    let running = app.engine_group_states().await;
    let failed_effects = crate::scenes::failed_effects(&scene, &built, running.as_deref());
    Json(EffectsResponse { effects, active, failed, failed_effects: Some(failed_effects) })
}

/// `GET /api/v1/effects/{id}`.
pub async fn get_effect(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<EffectDetail>> {
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    let store = app.store.read().await;
    let favorite = store.effects.favorites.iter().any(|f| f == &schema.id);
    let user_presets = store.effects.presets.get(&schema.id).cloned().unwrap_or_default();
    let props = current_props(&store, &schema);
    Ok(Json(EffectDetail { schema, favorite, user_presets, props }))
}

/// The values in force for an effect: the saved ones, with the schema defaults filled in for
/// anything the owner never set.
fn current_props(store: &crate::storage::Store, schema: &PropertySchema) -> Props {
    printed_props(&store.effects.saved.get(&schema.id).cloned().unwrap_or_default(), schema)
}

/// The map `GET /effects/{id}` prints (`current_props`): the saved values, with the schema
/// defaults filled in for anything the owner never set.
fn printed_props(saved: &Props, schema: &PropertySchema) -> Props {
    let mut props = saved.clone();
    for (key, def) in schema.defaults() {
        props.entry(key).or_insert(def);
    }
    props
}

/// `POST /api/v1/effects/{id}/activate`.
///
/// Activates the effect on the active layout. Without a preset the saved values sit on the
/// defaults; with one the preset does. The props in the body override either.
pub async fn activate(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(request): ObjectJson<ActivateEffect>,
) -> ApiResult<Json<serde_json::Value>> {
    let (effect_id, applied_props) =
        crate::unit::on_its_own("activating the effect", activate_the_effect(app, id, request)).await?;
    Ok(Json(serde_json::json!({ "ok": true, "id": effect_id, "props": applied_props })))
}

/// The activation itself, on its own task: its save and apply finish after the request leaves.
async fn activate_the_effect(
    app: Arc<App>,
    id: String,
    request: ActivateEffect,
) -> ApiResult<(String, Props)> {
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;

    // A stack runs its file's layer values, namespaced into one props map (D95.4.3): the file's
    // values on the layer schemas' defaults, then the preset, then the request.
    let stack = app.stacks.get(&schema.id);
    let mut props = match &stack {
        Some(stack) => crate::stack::stack_props(stack, &|id| {
            layer_schema(&app.user_effects, id)
        }),
        None => schema.defaults(),
    };
    if let Some(preset_name) = &request.preset {
        // A built-in preset first, then the user's own; the save routes keep the two
        // namespaces apart, so a name never matches both.
        let user_presets = app
            .store
            .read()
            .await
            .effects
            .presets
            .get(&schema.id)
            .cloned()
            .unwrap_or_default();
        let preset = preset_index(&schema.presets, preset_name)
            .map(|i| &schema.presets[i])
            .or_else(|| preset_index(&user_presets, preset_name).map(|i| &user_presets[i]))
            .ok_or_else(|| ApiFailure::not_found(format!("no preset named {preset_name}")))?;
        // A preset sits on the defaults and never on the saved values, so a key it does not
        // mention is the default, not whatever the last session left behind.
        props.extend(fit_props_to_schema(&schema, preset.props.clone(), &preset.name));
    } else {
        // The saved values win over the defaults.
        let saved = app
            .store
            .read()
            .await
            .effects
            .saved
            .get(&schema.id)
            .cloned()
            .unwrap_or_default();
        props.extend(saved);
    }
    // The request wins over everything.
    props.extend(request.props);

    // The onboarding effects are transient: nothing about them is saved, the layout keeps its
    // own effect, and a timer puts that effect back (see `crate::transient`).
    let transient = canvas_effects::onboard::is_onboard_id(&schema.id);
    // A greeting is a takeover, and safe start puts none on the lights (#577).
    if transient && crate::scenes::safe_mode(&app) {
        return Err(ApiFailure::conflict(crate::scenes::NOT_IN_SAFE_START));
    }

    // Scenes: the effect plays on the groups asked for (every group when none is named), with the
    // values just worked out. Planned first, so a refusal (an unknown group, too many HTML
    // groups) changes nothing, not even the legacy layout below.
    let scene_lock = app.scene.lock().await;
    let planned = if transient {
        None
    } else {
        crate::api::scenes::plan_activation(&app, &schema.id, &props, request.groups.as_deref()).await?
    };

    // Save the props for next time, then apply the effect. A stack is never in `effects.saved`
    // (D95.4.3): its values live in `stacks.json`. Activating only changes groups: an effect's
    // starting values are written by `PATCH /effects/{id}/defaults` and nothing else, so playing
    // it on one group never changes what another group starts from.
    let _is_stack = stack.is_some();

    // Any activation ends an earlier timer; an onboarding effect arms a new one below.
    app.transient.cancel();
    // The owner chose a saved effect: a draft on the lights ends, and the guard keeps a beat
    // from starting a new one until this effect is on the lights.
    let replace = crate::draft::hold_for_replace(&app).await;
    // Everything from here on can fail. If it does, the guard puts the scene back on the
    // lights: a takeover that nothing owns any more must not stay there.
    let answer = async {
        // Activating a stack whose structure is the one already on the engine reuses the running
        // effect: the live map is updated from the file, so pressing Save twice never reloads an
        // HTML layer (D95.4.3, D95.4.6).
        let _reused = match &stack {
            Some(stack) => {
                let structure = crate::stack::structure_hash(&crate::stack::structure(stack, &|id| {
                    app.user_effects
                        .source_and_file_name(id)
                        .map(|(source, _)| source.to_string())
                }));
                if app.stacks.running_is(&stack.id, &structure) {
                    app.stacks.update_live(stack);
                    // While a scene runs, the groups are what play: the values are put on the
                    // groups the activation names by the plan and the apply below. A running
                    // stack is never reloaded, so pressing Save twice keeps its layers.
                    tracing::info!(effect = %schema.id, "the running stack was reused: no layer was rebuilt");
                    true
                } else {
                    false
                }
            }
            None => false,
        };
        // Once the engine runs a scene the layout's single effect is not what plays: the groups are.
        if replace.ended_takeover() {
            // Something held the lights: the whole scene goes on again, so the group it was on
            // plays the scene's effect and not the takeover's.
            if let Some(planned) = planned {
                crate::api::scenes::commit_activation(&app, &scene_lock, planned, true, &replace).await?;
            } else {
                replace.end_takeover(&app, false).await;
            }
        } else if let Some(planned) = planned {
            crate::api::scenes::commit_activation(&app, &scene_lock, planned, false, &replace).await?;
        }
        if transient {
            // The onboarding effect takes over the lights: it plays on the groups of the active
            // scene that play it (none does), so it plays on one temporary flow-across group of
            // every light. The timer puts the active scene back when it ends.
            crate::scenes::apply_takeover(
                &app,
                &schema.id,
                &props,
                None,
                crate::takeover_builder(&app, &schema.id),
            )
            .await
            .map_err(|e| ApiFailure::internal(format!("could not activate the effect: {e}")))?;
        }
        if transient {
            crate::transient::arm(&app, &schema.id);
        }
        tracing::info!(effect = %schema.id, "the effect was activated");
        Ok::<(String, Props), ApiFailure>((schema.id.clone(), props))
    }
    .await;
    if answer.is_err() {
        // The route failed: the takeover must not stay on the lights with nothing owning it.
        replace.fail(&app).await;
    }
    answer
}

/// Refuses patterns and stacks: their settings and presets live elsewhere.
fn check_settings_target(schema: &PropertySchema) -> Result<(), ApiFailure> {
    if schema.id.starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX) {
        return Err(ApiFailure::validation(format!(
            "{} is a pattern; a pattern has no settings, so it has no starting values",
            schema.id
        )));
    }
    if schema.id.starts_with(canvas_proto::stack::STACK_ID_PREFIX) {
        return Err(ApiFailure::conflict(format!(
            "{} is a stack; its values live in the stack builder, not in the starting values",
            schema.id
        )));
    }
    Ok(())
}

/// `PATCH /api/v1/effects/{id}/defaults`.
///
/// An effect's starting values (`EffectsFile.saved`): what the next group to play it starts from.
/// A group that already plays the effect keeps its own values; no scene changes.
pub async fn patch_defaults(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(props): ObjectJson<Props>,
) -> ApiResult<Json<serde_json::Value>> {
    check_preset_caps(&props)?;
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    check_settings_target(&schema)?;
    let fitted = fit_props_to_schema(&schema, props, "the starting values");
    let id = schema.id.clone();
    let merged = crate::store_io::store_save(
        &app,
        move |store| {
            let mut merged = store.effects.saved.get(&id).cloned().unwrap_or_default();
            merged.extend(fitted);
            store.effects.saved.insert(id, merged.clone());
            Ok(merged)
        },
        |store| {
            store
                .save_effects()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("save the effect's starting values")).logged(e))
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true, "id": schema.id, "props": merged })))
}

/// `PUT /api/v1/effects/{id}/favorite`.
pub async fn put_favorite(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(request): ObjectJson<SetFavorite>,
) -> ApiResult<Json<serde_json::Value>> {
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    let id = schema.id.clone();
    let favorite = request.favorite;
    crate::store_io::store_save(
        &app,
        |store| {
            store.effects.favorites.retain(|f| f != &id);
            if favorite {
                store.effects.favorites.push(id.clone());
            }
            store.effects.favorites.sort();
            Ok(())
        },
        |store| {
            store
                .save_effects()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("save the favorite")).logged(e))
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true, "id": schema.id, "favorite": request.favorite })))
}

/// `PUT /api/v1/effects/{id}`.
///
/// Replaces the effect's saved props and presets (`effects edit`). The same checks the preset and
/// defaults routes make run here before anything is written: caps, name cleaning, clash, count and
/// schema fitting. Entries already saved by an older version keep their standing, so the document
/// `effects show --json` returns can always be saved back.
pub async fn put_effect(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    // `EffectDetail` is the GET answer type as well as this PUT's body, so the route
    // refuses an unknown top-level field by name itself (#913 A-256).
    crate::api::strict_object_keys(
        &body,
        "effect",
        &["schema", "favorite", "user_presets", "props"],
    )?;
    let detail: EffectDetail = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the effect does not parse: {e}")))?;
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    check_settings_target(&schema)?;
    let request_props = detail.props;
    let presets = detail.user_presets;
    let favorite = detail.favorite;
    let id = schema.id.clone();
    let checked_schema = schema.clone();
    crate::store_io::store_save(
        &app,
        move |store| {
            let stored_saved = store.effects.saved.get(&id).cloned().unwrap_or_default();
            let props = fit_whole_props(&checked_schema, &stored_saved, request_props)?;
            let stored = store.effects.presets.get(&id).cloned().unwrap_or_default();
            let presets = check_effect_presets(&checked_schema, &stored, presets)?;
            store.effects.saved.insert(id.clone(), props);
            store.effects.presets.insert(id.clone(), presets);
            store.effects.favorites.retain(|f| f != &id);
            if favorite {
                store.effects.favorites.push(id.clone());
            }
            store.effects.favorites.sort();
            Ok(())
        },
        |store| {
            store
                .save_effects()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("save the effect's settings")).logged(e))
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true, "id": schema.id })))
}

/// The longest preset name, in characters.
pub(crate) const PRESET_NAME_MAX: usize = 40;
/// The most properties one preset may hold, and the most bytes its props may take as JSON.
/// Far above any effect's schema; they stop a client from filling `effects.json`.
const PRESET_MAX_KEYS: usize = 64;
const PRESET_MAX_BYTES: usize = 8 * 1024;
/// The most user presets one effect may have.
pub(crate) const PRESETS_PER_EFFECT_MAX: usize = 100;

/// A preset name as it is stored: trimmed, not empty, short, no control or format characters.
pub(crate) fn clean_preset_name(name: &str) -> Result<String, ApiFailure> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiFailure::validation("a preset needs a name"));
    }
    if name.chars().count() > PRESET_NAME_MAX {
        return Err(ApiFailure::validation(format!(
            "a preset name is at most {PRESET_NAME_MAX} characters"
        )));
    }
    if name.chars().any(|c| c.is_control() || canvas_proto::text::is_format_char(c)) {
        return Err(ApiFailure::validation(
            "a preset name has no control, bidirectional or invisible characters",
        ));
    }
    Ok(name.to_string())
}

/// The props of a request, within the caps.
pub fn check_props_caps(props: &Props) -> Result<(), ApiFailure> {
    check_preset_caps(props)
}

/// The props of a request, within the caps.
pub(crate) fn check_preset_caps(props: &Props) -> Result<(), ApiFailure> {
    if props.len() > PRESET_MAX_KEYS {
        return Err(ApiFailure::validation(format!(
            "a preset holds at most {PRESET_MAX_KEYS} properties"
        )));
    }
    let bytes = serde_json::to_vec(props).map(|v| v.len()).unwrap_or(usize::MAX);
    if bytes > PRESET_MAX_BYTES {
        return Err(ApiFailure::validation(format!(
            "a preset's values take at most {PRESET_MAX_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Fits saved props to the effect's schema as it is now: a key the effect no longer has, a value
/// of the wrong type and a choice that is not an option are dropped, and a number is clamped to
/// the schema's range. A preset outlives the file it was made for (an effect can be imported
/// again with other properties), so this runs on every use and every save.
pub fn fit_props_to_schema(schema: &PropertySchema, props: Props, what: &str) -> Props {
    use canvas_proto::props::{PropKind, PropValue};
    let mut fitted = Props::new();
    for (key, value) in props {
        let Some(def) = schema.properties.iter().find(|d| d.key == key) else {
            tracing::warn!(effect = %schema.id, preset = %what, key = %key, "dropped a preset value the effect no longer has");
            continue;
        };
        let kept = match (&def.kind, value) {
            (PropKind::Number { min, max, .. }, PropValue::Number(v)) if v.is_finite() => {
                let clamped = v.clamp(*min, *max);
                if clamped != v {
                    tracing::warn!(effect = %schema.id, preset = %what, key = %key, from = v, to = clamped, "clamped a preset value to the effect's range");
                }
                Some(PropValue::Number(clamped))
            }
            (PropKind::Hue { .. }, v @ PropValue::Hue(h)) if h.is_finite() => Some(v),
            (PropKind::Angle { .. }, v @ PropValue::Angle(a)) if a.is_finite() => Some(v),
            // Effects saved before the angle kind existed stored the angle as a hue: the
            // same number of degrees reads on, so the saved angle survives the kind change.
            (PropKind::Angle { .. }, PropValue::Hue(h)) if h.is_finite() => {
                let angle = h.rem_euclid(360.0);
                tracing::debug!(effect = %schema.id, preset = %what, key = %key, from = h, to = angle, "read a saved hue as the angle it was stored for");
                Some(PropValue::Angle(angle))
            }
            // A number saved for an angle property (Rainbow Wave's direction was a number
            // slider before it became an angle) reads as the degrees the old number reader
            // gave it: clamped to 0..360, then 360 wraps to 0.
            (PropKind::Angle { .. }, PropValue::Number(n)) if n.is_finite() => {
                let angle = n.clamp(0.0, 360.0).rem_euclid(360.0);
                tracing::debug!(effect = %schema.id, preset = %what, key = %key, from = n, to = angle, "read a saved number as the angle it was stored for");
                Some(PropValue::Angle(angle))
            }
            (PropKind::Color { .. }, v @ PropValue::Color(_)) => Some(v),
            (PropKind::Bool { .. }, v @ PropValue::Bool(_)) => Some(v),
            (PropKind::Choice { options, .. }, v @ PropValue::Choice(_)) => match &v {
                PropValue::Choice(c) if options.iter().any(|o| o == c) => Some(v),
                _ => None,
            },
            _ => None,
        };
        match kept {
            Some(v) => {
                fitted.insert(key, v);
            }
            None => {
                tracing::warn!(effect = %schema.id, preset = %what, key = %key, "dropped a preset value that does not fit the effect");
            }
        }
    }
    fitted
}

/// The starting values a whole-document edit saves. An entry the same as the one `GET`
/// prints now (the saved value, or the schema default filling in) passes as it is, caps
/// and all: the printed map can hold more entries or bytes than the caps allow when the
/// schema itself is wider, and a saved key the schema no longer knows stays saved while
/// the request leaves it unchanged. Entries that differ take the defaults route's caps
/// and fitting, counted on their own.
fn fit_whole_props(schema: &PropertySchema, saved: &Props, request: Props) -> Result<Props, ApiFailure> {
    let printed = printed_props(saved, schema);
    let mut kept = Props::new();
    let mut changed = Props::new();
    for (key, value) in request {
        if printed.get(&key) == Some(&value) {
            kept.insert(key, value);
        } else {
            changed.insert(key, value);
        }
    }
    check_preset_caps(&changed)?;
    kept.extend(fit_props_to_schema(schema, changed, "the starting values"));
    Ok(kept)
}

/// Whether a preset is the one `name` asks for, ignoring ASCII case: the one comparison every
/// preset route makes. Create refuses a second case-variant of a name and activate matches
/// ignoring case, so lookup, clash, rename and delete match the same way (#946).
fn preset_named(preset: &Preset, name: &str) -> bool {
    preset.name.eq_ignore_ascii_case(name)
}

/// The place of the preset named `name`: the exact name first, then ignoring ASCII case. A saved
/// list can already hold two names that differ only in case, and each must stay reachable.
fn preset_index(presets: &[Preset], name: &str) -> Option<usize> {
    presets
        .iter()
        .position(|p| p.name == name)
        .or_else(|| presets.iter().position(|p| preset_named(p, name)))
}

/// Whether a name is taken by a built-in or user preset, ignoring ASCII case. `except` is the
/// place of the user preset being renamed, which may keep its own name in another case.
fn clash(schema: &PropertySchema, user: &[Preset], name: &str, except: Option<usize>) -> bool {
    schema.presets.iter().any(|p| preset_named(p, name))
        || user.iter().enumerate().any(|(i, p)| preset_named(p, name) && except != Some(i))
}

/// Applies the preset save rules to a whole preset list, without locking a person out of a file
/// whose saved presets already break a rule (case variants, over the cap, a long name). An entry
/// the same as one already saved passes as it is; a name or values new to the file get the same
/// cleaning, caps, fitting, clash and count checks as `create_preset`.
fn check_effect_presets(
    schema: &PropertySchema,
    stored: &[Preset],
    request: Vec<Preset>,
) -> Result<Vec<Preset>, ApiFailure> {
    let mut remaining = stored.to_vec();
    let mut out = Vec::with_capacity(request.len());
    let mut touched = Vec::with_capacity(request.len());

    for mut preset in request {
        // Echoed whole from a GET: a field the saved preset of this name holds in
        // `extra` takes the saved value, and any other unknown field is refused by
        // name. A preset with no saved namesake holds no kept fields.
        let saved_extra = stored
            .iter()
            .find(|p| p.name == preset.name)
            .map(|p| p.extra.clone())
            .unwrap_or_default();
        crate::api::reconcile_saved_extra(&mut preset.extra, &saved_extra, "preset")?;
        if let Some(pos) = remaining.iter().position(|p| p == &preset) {
            remaining.remove(pos);
            out.push(preset);
            touched.push(false);
            continue;
        }
        // A name the file already holds keeps its standing: editing the values of an old entry
        // does not make its name break a rule it was saved before. Values are checked unless
        // they are the values saved under that same name.
        let name = if stored.iter().any(|p| p.name == preset.name) {
            preset.name.clone()
        } else {
            clean_preset_name(&preset.name)?
        };
        let props = if stored
            .iter()
            .any(|p| p.name == preset.name && p.props == preset.props)
        {
            preset.props.clone()
        } else {
            check_preset_caps(&preset.props)?;
            fit_props_to_schema(schema, preset.props, &name)
        };
        let mut extra = preset.extra;
        if let Some(old) = stored.iter().find(|p| p.name == name) {
            for (key, value) in &old.extra {
                extra.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        out.push(Preset { name, props, extra });
        touched.push(true);
    }

    // The per-effect count applies when this request grows the list; a saved list already over
    // the cap can still be edited without growing.
    if out.len() > PRESETS_PER_EFFECT_MAX && out.len() > stored.len() {
        return Err(ApiFailure::validation(format!(
            "an effect has at most {PRESETS_PER_EFFECT_MAX} presets"
        )));
    }

    // Only what this request adds or changes takes the clash check: a name it holds more often than
    // the file does may match no built-in preset and no other entry. Deleting and editing entries of
    // an old file's clashing group adds no name, so it passes. Backwards, so a refusal names the later
    // of two entries, as creating them one by one would.
    let times = |list: &[Preset], name: &str| list.iter().filter(|p| p.name == name).count();
    for (preset, touched) in out.iter().zip(&touched).rev() {
        let name = &preset.name;
        if *touched
            && times(&out, name) > times(stored, name)
            && (schema.presets.iter().any(|p| preset_named(p, name))
                || out.iter().filter(|p| preset_named(p, name)).count() > 1)
        {
            return Err(ApiFailure::conflict(format!("{name} is already a preset of this effect")));
        }
    }

    Ok(out)
}

/// Puts an effect's preset list back after a failed save, so the answer to the client and the
/// memory agree: nothing half-saved.
fn restore_presets(store: &mut crate::storage::Store, id: &str, before: Option<Vec<Preset>>) {
    match before {
        Some(list) => {
            store.effects.presets.insert(id.to_string(), list);
        }
        None => {
            store.effects.presets.remove(id);
        }
    }
}

/// `POST /api/v1/effects/{id}/presets`.
///
/// Saves the props under a name. A name equal, ignoring case, to a built-in or user preset
/// of the effect is a conflict.
pub async fn create_preset(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(request): ObjectJson<PresetCreate>,
) -> ApiResult<Json<PresetsResponse>> {
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    // A pattern has no settings to save as a preset, so it has no presets in 0.16.0.
    if schema.id.starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX) {
        return Err(ApiFailure::validation(format!(
            "{} is a pattern; a pattern has no settings, so it has no presets",
            schema.id
        )));
    }
    let name = clean_preset_name(&request.name)?;
    check_preset_caps(&request.props)?;
    let props = fit_props_to_schema(&schema, request.props, &name);
    let id = schema.id.clone();
    // Read, checked and replaced inside the writer-serialised section: two creates cannot both
    // start from the same list, so neither is lost.
    let list = crate::store_io::store_save_rolled(
        &app,
        |store| {
            let before = store.effects.presets.get(&id).cloned();
            let mut list = before.clone().unwrap_or_default();
            if clash(&schema, &list, &name, None) {
                return Err(ApiFailure::conflict(format!("{name} is already a preset of this effect")));
            }
            if list.len() >= PRESETS_PER_EFFECT_MAX {
                return Err(ApiFailure::validation(format!(
                    "an effect has at most {PRESETS_PER_EFFECT_MAX} presets"
                )));
            }
            list.push(Preset { name: name.clone(), props, extra: Default::default() });
            store.effects.presets.insert(id.clone(), list.clone());
            Ok((list, (before, id.clone())))
        },
        |store| store.save_effects(),
        |(before, key), store, e, _| {
            restore_presets(store, &key, before);
            ApiFailure::internal(crate::api::unwritten("save the preset")).logged(e)
        },
    )
    .await?;
    Ok(Json(PresetsResponse { user_presets: list }))
}

/// `PUT /api/v1/effects/{id}/presets/{name}`.
///
/// Overwrites and/or renames one user preset. `expected` is what the client last saw: when the
/// stored props differ, another window changed the preset and the answer is a conflict.
pub async fn replace_preset(
    State(app): State<Arc<App>>,
    Path((id, name)): Path<(String, String)>,
    ObjectJson(request): ObjectJson<PresetReplace>,
) -> ApiResult<Json<PresetsResponse>> {
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    let rename_to = request.rename_to.as_deref().map(clean_preset_name).transpose()?;
    check_preset_caps(&request.props)?;
    let props = fit_props_to_schema(&schema, request.props, &name);
    let id = schema.id.clone();
    // The preset is found and the `expected` props are compared inside the writer-serialised
    // section: of two replaces holding the same `expected`, the second sees the first's props and
    // is refused as changed in another window.
    let list = crate::store_io::store_save_rolled(
        &app,
        |store| {
            let before = store.effects.presets.get(&id).cloned();
            let mut list = before.clone().unwrap_or_default();
            let index = preset_index(&list, &name)
                .ok_or_else(|| ApiFailure::not_found(format!("no preset named {name}")))?;
            if list[index].props != request.expected {
                return Err(ApiFailure::conflict(format!("{name} was changed in another window")));
            }
            if let Some(new_name) = &rename_to {
                if *new_name != list[index].name && clash(&schema, &list, new_name, Some(index)) {
                    return Err(ApiFailure::conflict(format!(
                        "{new_name} is already a preset of this effect"
                    )));
                }
            }
            list[index].props = props;
            if let Some(new_name) = rename_to.clone() {
                list[index].name = new_name;
            }
            store.effects.presets.insert(id.clone(), list.clone());
            Ok((list, (before, id.clone())))
        },
        |store| store.save_effects(),
        |(before, key), store, e, _| {
            restore_presets(store, &key, before);
            ApiFailure::internal(crate::api::unwritten("save the preset")).logged(e)
        },
    )
    .await?;
    Ok(Json(PresetsResponse { user_presets: list }))
}

/// `DELETE /api/v1/effects/{id}/presets/{name}`.
pub async fn delete_preset(
    State(app): State<Arc<App>>,
    Path((id, name)): Path<(String, String)>,
) -> ApiResult<Json<PresetsResponse>> {
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    let id = schema.id.clone();
    let list = crate::store_io::store_save_rolled(
        &app,
        |store| {
            let before = store.effects.presets.get(&id).cloned();
            let mut list = before.clone().unwrap_or_default();
            let index = preset_index(&list, &name)
                .ok_or_else(|| ApiFailure::not_found(format!("no preset named {name}")))?;
            list.remove(index);
            store.effects.presets.insert(id.clone(), list.clone());
            Ok((list, (before, id.clone())))
        },
        |store| store.save_effects(),
        |(before, key), store, e, _| {
            restore_presets(store, &key, before);
            ApiFailure::internal(crate::api::unwritten("delete the preset")).logged(e)
        },
    )
    .await?;
    Ok(Json(PresetsResponse { user_presets: list }))
}

/// `GET /api/v1/effects/{id}/thumbnail`.
///
/// The effect is rendered headless at its schema defaults, on a blocking thread, and cached
/// until the user-effects set changes; a finished tile is also kept on disk for the next start
/// ([`crate::tile_store`]). The body is the binary format in
/// [`crate::thumbnail`].
pub async fn thumbnail(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<axum::response::Response> {
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, &id)
        .ok_or_else(|| ApiFailure::not_found(format!("no effect with the id or name {id}")))?;
    // The tile moves with the user effects and with the stacks: a stack edited in the builder is
    // a different picture, even though the effects folder did not change (D95.4.10).
    let generation = (app.user_effects.generation(), app.stacks.generation());

    if let Some(bytes) = app.thumbnails.get(generation, &schema.id) {
        tracing::debug!(effect = %schema.id, cache = "hit", "thumbnail tile");
        return Ok(binary_response(&bytes));
    }
    // A render that was given up is remembered: the library is told the tile was given up
    // instead of asking for it again on every open.
    if let Some(why) = app.thumbnails.failure(generation, &schema.id) {
        tracing::debug!(effect = %schema.id, cache = "failure", "thumbnail tile");
        return Err(ApiFailure::service_unavailable(given_up(&id, &why)));
    }
    // A tile kept from an earlier start needs no render slot.
    let key = tile_key(&app, &schema.id);
    if let (Some(disk), Some(key)) = (app.thumbnails.disk().cloned(), key.clone()) {
        let effect_id = schema.id.clone();
        let loaded = tokio::task::spawn_blocking(move || disk.load(&effect_id, &key)).await;
        if let Ok(Some(bytes)) = loaded {
            tracing::debug!(effect = %schema.id, cache = "disk", "thumbnail tile");
            let bytes = Arc::new(bytes);
            app.thumbnails.put(generation, &schema.id, bytes.clone());
            return Ok(binary_response(&bytes));
        }
    }
    tracing::debug!(effect = %schema.id, cache = "miss", "thumbnail tile");

    let user = Arc::clone(&app.user_effects);
    let stacks = Arc::clone(&app.stacks);
    let effect_id = schema.id.clone();
    // A stack's tile runs the file's own values, so the tile is a small picture of the stack.
    let props = match app.stacks.get(&schema.id) {
        Some(stack) => crate::stack::stack_props(&stack, &|id| {
            layer_schema(&app.user_effects, id)
        }),
        None => schema.defaults(),
    };
    let rendering = Arc::clone(&app);
    let budget = app.thumbnails.render_budget();
    // The permit is taken before the render and handed to the render task, so it is held
    // for as long as the render runs: a request whose client goes away does not let a
    // third render in while this one is still going.
    let slot_wait_started = std::time::Instant::now();
    let slot = app.thumbnails.acquire_slot().await;
    let queue_wait_ms = slot_wait_started.elapsed().as_millis() as u64;
    tracing::debug!(effect = %schema.id, queue_wait_ms, "thumbnail: render slot acquired");
    let joined = tokio::task::spawn_blocking(move || -> TileOutcome {
        let _slot = slot;
        // Another render may have finished while this one waited for the slot.
        if let Some(bytes) = rendering.thumbnails.get(generation, &effect_id) {
            tracing::debug!(effect = %effect_id, cache = "hit_after_wait", "thumbnail tile");
            return TileOutcome::Tile(bytes);
        }
        if let Some(why) = rendering.thumbnails.failure(generation, &effect_id) {
            tracing::debug!(effect = %effect_id, cache = "failure_after_wait", "thumbnail tile");
            return TileOutcome::AlreadyGivenUp(why);
        }
        // A render that panics is caught here, inside the task, so its failure is cached below
        // like any other answer and before the slot is handed back. Caught after the task
        // instead (from the join), the permit has already dropped during the unwind and a
        // request that waited for the slot would find nothing cached and render the tile again.
        // The clock starts before the build: an HTML build runs the file's top-level scripts
        // under LOAD_BUDGET_MS (up to 2 s), and that time is charged to the same budget so the
        // render slot is not held for the build plus the whole budget (#58).
        let render_started = std::time::Instant::now();
        let attempt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            crate::create_effect_for_tile(&user, &stacks, &effect_id)
                .map_err(crate::thumbnail::RenderError::from_build_error)
                .and_then(|mut effect| {
                    crate::thumbnail::render_within_started(effect.as_mut(), &props, budget, render_started)
                })
        }));
        let render_ms = render_started.elapsed().as_millis() as u64;
        match &attempt {
            Ok(Ok(_)) => tracing::debug!(effect = %effect_id, render_ms, "thumbnail: render finished"),
            Ok(Err(error)) => tracing::debug!(effect = %effect_id, render_ms, error = %error, "thumbnail: render given up"),
            Err(_) => tracing::debug!(effect = %effect_id, render_ms, "thumbnail: render panicked"),
        }
        let result = attempt.unwrap_or_else(|payload| {
            Err(crate::thumbnail::RenderError::Failed(format!(
                "the thumbnail render panicked: {}",
                panic_message(payload)
            )))
        });
        // The answer is cached before the slot is handed back (the permit drops when this
        // closure returns). A request that waits for the slot then finds the tile, or the
        // reason it was given up, and does not render the same tile again.
        match result {
            Ok(bytes) => {
                let bytes = Arc::new(bytes);
                rendering.thumbnails.put(generation, &effect_id, bytes.clone());
                // Kept only under the key of the effect that was drawn: one that changed while
                // it rendered is not.
                if let (Some(disk), Some(key)) = (rendering.thumbnails.disk(), &key) {
                    if tile_key(&rendering, &effect_id).as_ref() == Some(key) {
                        disk.save(&effect_id, key, &bytes);
                    }
                }
                TileOutcome::Tile(bytes)
            }
            Err(error) => {
                rendering.thumbnails.put_failure(generation, &effect_id, &error);
                TileOutcome::Failed(error)
            }
        }
    })
    .await;

    match joined {
        Ok(TileOutcome::Tile(bytes)) => Ok(binary_response(&bytes)),
        Ok(TileOutcome::AlreadyGivenUp(why)) => Err(ApiFailure::service_unavailable(given_up(&id, &why))),
        // The render was given up, and the cache already remembers it (a failure of the effect
        // until the effect changes, a timeout for a while), so the next open of the library does
        // not render it again for the whole budget; the answer says what happened instead of
        // being a bare 500.
        Ok(TileOutcome::Failed(error)) => Err(ApiFailure::service_unavailable(given_up(&id, error.reason()))),
        // The task panics only if something outside the render does (the cache write, say), or
        // the runtime dropped it. A render's own panic is caught inside the task and cached
        // there; this is the fallback, and it also remembers the failure.
        Err(error) => {
            let error = crate::thumbnail::RenderError::Failed(render_task_failure(error));
            app.thumbnails.put_failure(generation, &schema.id, &error);
            Err(ApiFailure::service_unavailable(given_up(&id, error.reason())))
        }
    }
}

/// The disk key of an effect's tile as the effect is now; `None` for a tile that is not kept.
///
/// A stack is not kept: its layers are held to a time limit while they draw, so its picture can
/// depend on how busy the machine was. An effect that reads the PC's clock is not kept either.
fn tile_key(app: &App, id: &str) -> Option<String> {
    let disk = app.thumbnails.disk()?;
    if id.starts_with(canvas_proto::stack::STACK_ID_PREFIX) {
        return None;
    }
    let schema = find_schema(&app.user_effects, &app.stacks, &app.patterns, id)?;
    let source = app.user_effects.source_and_file_name(id).map(|(source, _)| source);
    if source.as_deref().is_some_and(crate::tile_store::reads_the_wall_clock) {
        return None;
    }
    let material = serde_json::to_string(&(&schema, source.as_deref())).ok()?;
    Some(disk.key(&material))
}

/// How a tile render ended, inside the blocking task.
enum TileOutcome {
    /// The tile, rendered and cached (or found in the cache after the wait for the slot).
    Tile(Arc<Vec<u8>>),
    /// The render was given up just now, and the reason is cached.
    Failed(crate::thumbnail::RenderError),
    /// Another request gave this tile up while this one waited for the slot; the cache
    /// already holds the reason.
    AlreadyGivenUp(String),
}

/// The answer for a tile that was given up. `why` is the bare reason, so the sentence is
/// built in one place and never carries its own prefix twice.
fn given_up(id: &str, why: &str) -> String {
    format!("the tile for {id} was given up: {why}")
}

/// Why the render task itself ended without an answer: it panicked, or the runtime dropped it.
fn render_task_failure(error: tokio::task::JoinError) -> String {
    match error.try_into_panic() {
        Ok(payload) => format!("the thumbnail render panicked: {}", panic_message(payload)),
        Err(error) => format!("the thumbnail render stopped: {error}"),
    }
}

/// The text of a panic payload.
fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|m| (*m).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic with a payload that is not text".to_string())
}

fn binary_response(bytes: &[u8]) -> axum::response::Response {
    (
        axum::http::StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
        bytes.to_vec(),
    )
        .into_response()
}

/// The saved presets for every effect, for the editor.
pub fn saved_presets(store: &crate::storage::Store) -> BTreeMap<String, Vec<canvas_proto::props::Preset>> {
    store.effects.presets.clone()
}

/// Past this many UTF-16 units, a final path plus `temp_path`'s overhead can pass Windows'
/// 260-unit limit, so an os error 3 or 206 there is the length.
const LONG_PATH_UNITS: usize = 248;

/// The refusal an import's file write gets.
///
/// Windows refuses a path that is too long with `ERROR_FILENAME_EXCED_RANGE` (206) or
/// `ERROR_PATH_NOT_FOUND` (3, what a path over `MAX_PATH` answers when long paths are off),
/// and an illegal name with `ERROR_INVALID_NAME` (123). Those codes are only the length when
/// the name or the path is in fact long; on a short legal name the same code is a real write
/// failure and stays internal. A long path is the person's file name or effects folder, so it
/// becomes a validation error that states both lengths.
fn import_write_failure(path: &std::path::Path, e: std::io::Error) -> ApiFailure {
    let length = path.as_os_str().to_string_lossy().encode_utf16().count();
    let name_length = path
        .file_name()
        .map(|name| name.to_string_lossy().encode_utf16().count())
        .unwrap_or(0);
    let long = length >= LONG_PATH_UNITS || name_length > crate::user_effects::MAX_FILE_NAME_UNITS;
    match e.raw_os_error() {
        Some(123) | Some(206) | Some(3) if long => ApiFailure::validation(format!(
            "the effect's path cannot be written: the name is {name_length} UTF-16 units and the \
             full path is {length}; the file system allows 255 per name and Windows takes under \
             260 per path without long-path support. Give the file a shorter name or move the \
             effects folder."
        ))
        .logged(e),
        _ => ApiFailure::internal(crate::api::unwritten("write the effect file")).logged(e),
    }
}

/// `POST /api/v1/effects/import`.
///
/// Adds a SignalRGB-format HTML effect to the effects folder.
///
/// The file name is checked first, then the file is parsed with the builder the loader
/// uses: a file that does not parse is a validation error and nothing is written. A load
/// that ran out of time is not the file's fault — the machine may have been busy — so the
/// import gets one load at a longer budget
/// ([`crate::user_effects::IMPORT_LOAD_BUDGET_MS`]) before anything is written. If that load
/// succeeds the file is saved exactly as before this change; if it does not finish either,
/// the import is refused and nothing is written. The file lands in the folder atomically (a
/// temp file in the same folder, then a rename), the folder is rescanned at the normal budget,
/// and the effect's summary comes back.
pub async fn import_effect(
    State(app): State<Arc<App>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> ApiResult<Json<ImportEffectResponse>> {
    // The body is read as bytes, so an oversized body is answered with the API's own
    // error shape and not with axum's plain text.
    let bytes = crate::api::limited_body(body, IMPORT_BODY_LIMIT)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiFailure::validation(format!("the body is not an import request: {e}")))?;
    if !value.is_object() {
        return Err(ApiFailure::validation("the body must be a JSON object"));
    }
    let request: ImportEffect = serde_json::from_value(value)
        .map_err(|e| ApiFailure::validation(format!("the body is not an import request: {e}")))?;
    crate::unit::on_its_own("importing the effect", import_the_effect(app, request)).await
}

/// Frames rendered by `POST /api/v1/effects/inspect` to catch effects that load but fail on
/// their first frames. Five 60 Hz frames cover ~83 ms, so the WCAG 2.2 SC 2.3.1 flashing
/// check (> 3 flashes in 1 second) cannot be measured honestly here and runs only in
/// `canvas-rgb effects check` (120 frames = 2 seconds).
const INSPECT_SMOKE_FRAMES: u32 = 5;

/// `POST /api/v1/effects/inspect` (#1182).
///
/// Inspects an HTML effect without writing anything to disk: grouped static scan findings with
/// line numbers, a 5-frame smoke check, and whether the name clashes.
pub async fn inspect_effect(
    State(app): State<Arc<App>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> ApiResult<Json<canvas_proto::api::EffectInspectResponse>> {
    let bytes = crate::api::limited_body(body, IMPORT_BODY_LIMIT)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| ApiFailure::validation(format!("the body is not an inspect request: {e}")))?;
    if !value.is_object() {
        return Err(ApiFailure::validation("the body must be a JSON object"));
    }
    let request: canvas_proto::api::EffectInspectRequest = serde_json::from_value(value)
        .map_err(|e| ApiFailure::validation(format!("the body is not an inspect request: {e}")))?;
    if request.html.len() > canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES {
        return Err(ApiFailure::validation(format!(
            "the effect is {} bytes; the limit is {}",
            request.html.len(),
            canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES
        )));
    }
    // One at a time: an inspection runs the file's script. The slot stays with the run, so a
    // client that goes away does not free it while the script still runs.
    let Ok(slot) = app.inspect_slot.clone().try_acquire_owned() else {
        return Err(ApiFailure::service_unavailable(
            "the background service is already checking another effect; try again shortly",
        )
        .with_retry_after(1));
    };
    let answer = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        inspect_source_blocking(&app, &request)
    })
        .await
        .map_err(|e| ApiFailure::internal(format!("the inspect task stopped: {e}")))?;
    Ok(Json(answer))
}

/// The load an import runs (`UserEffects::check_import`): the normal budget, and after it ran
/// out, one load with the import's longer one.
fn load_as_import<T>(
    mut load: impl FnMut(u64) -> Result<T, canvas_html::HtmlError>,
) -> Result<T, canvas_html::HtmlError> {
    match load(canvas_html::LOAD_BUDGET_MS) {
        Err(canvas_html::HtmlError::Timeout(_)) => load(crate::user_effects::IMPORT_LOAD_BUDGET_MS),
        other => other,
    }
}

fn inspect_source_blocking(
    app: &App,
    request: &canvas_proto::api::EffectInspectRequest,
) -> canvas_proto::api::EffectInspectResponse {
    use canvas_proto::api::{
        EffectDiagnostic, EffectDiagnosticKind, EffectDiagnosticSeverity, EffectImportClash,
        EffectImportClashKind, EffectInspectResponse,
    };
    use canvas_proto::traits::Effect as _;

    let lint = canvas_html::lint::inspect(&request.html);
    let mut diagnostics: Vec<EffectDiagnostic> = Vec::new();
    let mut omitted = lint.omitted as u32;
    let push_diag = |diagnostics: &mut Vec<EffectDiagnostic>, omitted: &mut u32, d: EffectDiagnostic| {
        if diagnostics.len() < canvas_html::lint::MAX_FINDINGS {
            diagnostics.push(d);
        } else {
            *omitted = omitted.saturating_add(1);
        }
    };

    // The person asks for this file again, as in `UserEffects::check_import` (#1150).
    canvas_html::forget_given_up(&request.html);
    let props = canvas_proto::props::Props::new();
    let loaded = load_as_import(|budget_ms| {
        canvas_html::HtmlEffect::from_source_with_load_budget("inspect", &request.html, &props, budget_ms)
    });

    let ok = match loaded {
        // Only this run's time ran out, which says nothing for certain: the import decides.
        Err(canvas_html::HtmlError::Timeout(_)) => {
            push_diag(
                &mut diagnostics,
                &mut omitted,
                EffectDiagnostic {
                    severity: EffectDiagnosticSeverity::Warning,
                    lines: Vec::new(),
                    more_lines: 0,
                    column: None,
                    code: "slow_load".to_string(),
                    kind: EffectDiagnosticKind::Runtime,
                    message: "This effect takes long to load.".to_string(),
                },
            );
            true
        }
        Err(error) => {
            let raw = error.to_string();
            let diag = crate::cli::script_diagnostic(&request.html, &raw);
            let message = if diag.line.is_some() {
                diag.message
            } else {
                crate::cli::load_failure(&request.html, &raw)
            };
            let kind = match diag.kind {
                "missing_api" => EffectDiagnosticKind::MissingApi,
                "syntax" => EffectDiagnosticKind::Syntax,
                "meta" => EffectDiagnosticKind::Meta,
                _ => EffectDiagnosticKind::Runtime,
            };
            let line = diag.line.or_else(|| {
                if raw.contains("per edge") {
                    canvas_html::canvas_line(&request.html)
                } else {
                    None
                }
            });
            push_diag(
                &mut diagnostics,
                &mut omitted,
                EffectDiagnostic {
                    severity: EffectDiagnosticSeverity::Error,
                    lines: line.into_iter().collect(),
                    more_lines: 0,
                    column: diag.column,
                    code: "load_error".to_string(),
                    kind,
                    message,
                },
            );
            false
        }
        Ok(mut effect) => {
            let schema = effect.schema();
            for w in crate::cli::warning_diagnostics(&effect) {
                push_diag(
                    &mut diagnostics,
                    &mut omitted,
                    EffectDiagnostic {
                        severity: EffectDiagnosticSeverity::Warning,
                        lines: w.lines,
                        more_lines: w.more_lines,
                        column: w.column,
                        code: "meta_warning".to_string(),
                        kind: EffectDiagnosticKind::Meta,
                        message: w.message,
                    },
                );
            }
            let props = schema.defaults();
            effect.init(&props);
            let mut canvas = canvas_proto::Canvas::new(crate::cli::CHECK_WIDTH, crate::cli::CHECK_HEIGHT);
            let synthetic_audio = schema.needs.audio;
            let step = 1.0 / 60.0;
            let default_inputs = canvas_proto::Inputs::default();
            for frame in 0..INSPECT_SMOKE_FRAMES {
                let inputs = if synthetic_audio {
                    let time = frame as f64 * step as f64;
                    let phase = (time / 2.0).fract();
                    canvas_proto::Inputs {
                        time,
                        audio: Some(std::sync::Arc::new(crate::thumbnail::moving_spectrum(phase))),
                        ..Default::default()
                    }
                } else {
                    default_inputs.clone()
                };
                effect.update(step, &mut canvas, &inputs);
                if effect.errors().iter().any(|e| !crate::thumbnail::build_error_depends_on_load(e)) {
                    break;
                }
            }
            // A frame that was only slow says how busy the PC is, not what the file does.
            for err in effect.errors().iter().filter(|e| !crate::thumbnail::build_error_depends_on_load(e)) {
                let diag = crate::cli::script_diagnostic(&request.html, err);
                let kind = match diag.kind {
                    "missing_api" => EffectDiagnosticKind::MissingApi,
                    "syntax" => EffectDiagnosticKind::Syntax,
                    _ => EffectDiagnosticKind::Runtime,
                };
                push_diag(
                    &mut diagnostics,
                    &mut omitted,
                    EffectDiagnostic {
                        severity: EffectDiagnosticSeverity::Error,
                        lines: diag.lines,
                        more_lines: diag.more_lines,
                        column: diag.column,
                        code: "runtime_error".to_string(),
                        kind,
                        message: diag.message,
                    },
                );
            }
            true
        }
    };

    for finding in lint.findings {
        let severity = match finding.severity {
            canvas_html::lint::Severity::Error => EffectDiagnosticSeverity::Error,
            canvas_html::lint::Severity::Warning => EffectDiagnosticSeverity::Warning,
        };
        let kind = match finding.kind {
            canvas_html::lint::Kind::MissingApi => EffectDiagnosticKind::MissingApi,
            canvas_html::lint::Kind::Syntax => EffectDiagnosticKind::Syntax,
            canvas_html::lint::Kind::Runtime => EffectDiagnosticKind::Runtime,
            canvas_html::lint::Kind::Meta => EffectDiagnosticKind::Meta,
        };
        push_diag(
            &mut diagnostics,
            &mut omitted,
            EffectDiagnostic {
                severity,
                lines: finding.lines,
                more_lines: finding.more_lines as u32,
                column: finding.column,
                code: finding.code.to_string(),
                kind,
                message: finding.message,
            },
        );
    }

    // Order: errors first, then by first line.
    diagnostics.sort_by_key(|d| {
        let rank = match d.severity {
            EffectDiagnosticSeverity::Error => 0u8,
            EffectDiagnosticSeverity::Warning => 1u8,
        };
        (rank, d.lines.first().copied().unwrap_or(u32::MAX))
    });

    let clash = if crate::user_effects::check_file_name(&request.file_name).is_ok() {
        let existing = crate::user_effects::existing_file(&app.effects_dir, &request.file_name);
        let dummy = ImportEffect {
            file_name: request.file_name.clone(),
            html: request.html.clone(),
            replace: false,
            name: None,
            over_shipped: None,
        };
        if let Some(holder) = holder_of_name(&request.file_name, &request.html, existing.is_some(), &dummy) {
            let name = find_schema(&app.user_effects, &app.stacks, &app.patterns, &holder)
                .map(|schema| schema.name)
                .or_else(|| {
                    app.user_effects
                        .schemas()
                        .into_iter()
                        .find(|s| s.id.eq_ignore_ascii_case(&holder))
                        .map(|s| s.name)
                })
                .unwrap_or_else(|| {
                    holder.trim_start_matches(crate::user_effects::USER_EFFECT_PREFIX).to_string()
                });
            Some(EffectImportClash {
                kind: EffectImportClashKind::NameTaken,
                message: format!("An effect is already called {name}."),
            })
        } else if existing.is_some() {
            Some(EffectImportClash {
                kind: EffectImportClashKind::FileExists,
                message: format!("{} is already installed.", request.file_name),
            })
        } else {
            None
        }
    } else {
        None
    };

    // Every message may hold words of the file.
    for d in &mut diagnostics {
        d.message = canvas_html::shown_text(&d.message);
    }
    let clash = clash.map(|c| EffectImportClash { message: canvas_html::shown_text(&c.message), ..c });

    EffectInspectResponse {
        ok,
        diagnostics,
        omitted,
        clash,
    }
}

/// The effect whose name an import would take, when it may not: a built-in one; a shipped one
/// with no file of its own, unless the caller is saving changes to it; any built-in or shipped
/// effect whose id, stem or shown name matches ignoring case, spaces, dashes and underscores (on
/// import only); and any file at all when the person is giving theirs a name.
pub(crate) fn holder_of_name(file_name: &str, html: &str, on_disk: bool, request: &ImportEffect) -> Option<String> {
    let stem = file_name.len().checked_sub(".html".len()).and_then(|end| file_name.get(..end))?;
    if let Some(id) = canvas_proto::EFFECT_IDS.iter().find(|id| id.eq_ignore_ascii_case(stem)) {
        return Some(id.to_string());
    }
    if on_disk && request.name.is_some() {
        return Some(format!("{}{stem}", crate::user_effects::USER_EFFECT_PREFIX));
    }
    if on_disk && request.name.is_none() {
        return None;
    }
    let saving_shipped =
        crate::user_effects::is_stock_stem(stem) && request.over_shipped == Some(true) && request.name.is_none();
    let self_stock = saving_shipped.then(|| format!("{}{stem}", crate::user_effects::USER_EFFECT_PREFIX));
    for candidate in [Some(stem.to_string()), canvas_html::title(html)].into_iter().flatten() {
        if let Some(holder) = crate::user_effects::our_effect_named(&candidate) {
            if self_stock.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&holder)) {
                continue;
            }
            return Some(holder);
        }
    }
    None
}

/// The refusal for a name another effect has.
pub(crate) fn name_taken(app: &App, id: &str) -> ApiFailure {
    let name = find_schema(&app.user_effects, &app.stacks, &app.patterns, id)
        .map(|schema| schema.name)
        .or_else(|| {
            app.user_effects.schemas().into_iter().find(|s| s.id.eq_ignore_ascii_case(id)).map(|s| s.name)
        })
        .unwrap_or_else(|| id.trim_start_matches(crate::user_effects::USER_EFFECT_PREFIX).to_string());
    ApiFailure::new(
        axum::http::StatusCode::CONFLICT,
        canvas_proto::api::error_codes::NAME_TAKEN,
        format!("An effect is already called {name}."),
    )
    .with_hint("Import yours under another name.")
}

/// The import itself, on its own task: the write and the follow-up stay after the request leaves.
async fn import_the_effect(
    app: Arc<App>,
    request: ImportEffect,
) -> ApiResult<Json<ImportEffectResponse>> {
    // The file name's safety is checked below, once it is known whether the name is new:
    // a new name gets the new-name length rule, an existing one only the safety rules.
    // Neither check joins the request to a path before it passes.

    // A name of the person's own makes the file name and the title, and never replaces.
    let (file_name, html, replace) = match &request.name {
        Some(name) => (
            crate::user_effects::file_name_for_name(name).map_err(ApiFailure::validation)?,
            canvas_html::with_title(&request.html, name.trim()),
            false,
        ),
        None => (request.file_name.clone(), request.html.clone(), request.replace),
    };

    if html.len() > canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES {
        return Err(ApiFailure::validation(format!(
            "the effect is {} bytes; the limit is {}",
            html.len(),
            canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES
        )));
    }

    // One import or one delete at a time, so the two never race each other over the
    // same file.
    let _guard = app.effect_writes.lock().await;

    // The file that is already there, if any. The names are compared without regard to
    // case: on NTFS two names that differ only in case are the same file, and the
    // clash must be found the same way on every file system. The comparison is on the
    // name alone, so no request text reaches a path.
    let existing = crate::user_effects::existing_file(&app.effects_dir, &file_name);
    if let Some(holder) = holder_of_name(&file_name, &html, existing.is_some(), &request) {
        return Err(name_taken(&app, &holder));
    }
    if existing.is_some() && !replace {
        return Err(ApiFailure::conflict(format!(
            "{file_name} is already installed; ask for a replace to overwrite it"
        )));
    }
    if existing.is_none()
        && crate::user_effects::effect_file_count(&app.effects_dir) >= crate::user_effects::MAX_EFFECT_FILES
    {
        return Err(ApiFailure::validation(format!(
            "the effects folder already holds {} effects; delete one first",
            crate::user_effects::MAX_EFFECT_FILES
        )));
    }
    // The length rule is for a NEW name only. A file already in the folder may have a
    // longer name (it imported before the rule), and replacing it must keep working.
    if existing.is_none() {
        crate::user_effects::check_new_file_name(&file_name)
            .map_err(ApiFailure::validation)?;
    } else {
        crate::user_effects::check_file_name(&file_name).map_err(ApiFailure::validation)?;
    }
    // The file that is really written: the one that is there, or the one that is asked
    // for.
    let path = existing
        .clone()
        .unwrap_or_else(|| app.effects_dir.join(&file_name));
    // The id comes from the file's name, so it is the id the loader gives it.
    let id = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .map(|stem| format!("{}{stem}", crate::user_effects::USER_EFFECT_PREFIX))
        .ok_or_else(|| ApiFailure::validation("the file has no name"))?;

    // The file is parsed before anything is written: a broken file is refused and the
    // effects folder stays as it was. The parse runs the effect's script, so it goes
    // on a blocking thread and not on a tokio worker.
    //
    // A load that ran out of time is not the file's fault: the machine may have been busy,
    // so the import runs one longer load before it decides. A script that does not finish
    // even inside that longer load has not loaded; saving it would only buy the same load
    // every retry, so it is refused and nothing is written (#75).
    let parse_id = id.clone();
    let parse_html = html.clone();
    let parse_with = app.user_effects.clone();
    let parsed = tokio::task::spawn_blocking(move || parse_with.check_import(&parse_id, &parse_html))
        .await
        .map_err(|e| ApiFailure::internal(format!("the parse task stopped: {e}")))?;
    match parsed {
        crate::user_effects::ImportCheck::Loads => {}
        crate::user_effects::ImportCheck::NeverLoads(detail) => {
            tracing::warn!(
                effect = %id,
                error = %detail,
                "an import was refused: the effect did not finish loading within the import's load budget"
            );
            return Err(ApiFailure::validation(format!(
                "the effect did not finish loading within {} s, even with the longer load an import allows; nothing was saved",
                crate::user_effects::IMPORT_LOAD_BUDGET_MS / 1_000
            )));
        }
        crate::user_effects::ImportCheck::Failed(e) => {
            return Err(ApiFailure::validation(format!("the effect does not parse: {e}")));
        }
    }

    // The write. A new file is created with a link, so a file that appears between the
    // check and the write is never overwritten.
    // The file write syncs to disk, so it runs on a blocking thread, never on a runtime worker.
    let written_html = html.clone();
    let write_path = path.clone();
    let written = tokio::task::spawn_blocking(move || {
        if replace {
            crate::user_effects::write_atomic(&write_path, written_html.as_bytes())
        } else {
            crate::user_effects::write_atomic_new(&write_path, written_html.as_bytes())
        }
    })
    .await
    .map_err(|e| ApiFailure::internal(format!("the effect file write did not finish: {e}")))?;
    if let Err(e) = written {
        return Err(if !replace && e.kind() == std::io::ErrorKind::AlreadyExists {
            ApiFailure::conflict(format!(
                "{} appeared while the effect was being imported; ask for a replace to overwrite it",
                file_name
            ))
        } else {
            import_write_failure(&path, e)
        });
    }

    // The folder is rescanned, so the effect is in the library at once. The rescan parses the
    // file at the normal budget, like every other load, so a file that only fits the import's
    // longer one is reported as failed and tried again rather than installed and left
    // unrunnable. The rescan parses files, so it goes on a blocking thread too.
    {
        let user = app.user_effects.clone();
        let dir = app.effects_dir.clone();
        tokio::task::spawn_blocking(move || user.rescan(&dir))
            .await
            .map_err(|e| ApiFailure::internal(format!("the rescan task stopped: {e}")))?;
    }

    // A stack on the lights that uses this effect takes the new file.
    {
        let scene_lock = app.scene.lock().await;
        let _gate = app.draft.gate().lock().await;
        let followed = follow_stacks(&app).await?;
        if !followed.is_empty() {
            // It now reads the screen or the audio and did not (the engine is told that only when
            // a scene goes on), or it added an HTML effect to a scene over its limit, which only
            // an apply enforces.
            let again = followed.iter().any(|stack| stack.caught.needs_grew)
                || (followed.iter().any(|stack| stack.caught.added_html)
                    && crate::scenes::over_html_limit(&app).await);
            let scene = app.scene.is_on() && !app.scene.is_taken_over() && !crate::scenes::safe_mode(&app);
            if again && scene {
                crate::scenes::apply_with(&app, &scene_lock, false).await;
            } else {
                crate::scenes::refresh_needs(&app).await;
            }
        }
    }

    let favorite = {
        let store = app.store.read().await;
        store.effects.favorites.iter().any(|f| f == &id)
    };
    tracing::info!(effect = %id, replaced = existing.is_some(), "a user effect was imported");

    // What the answer says comes from the rescan's outcome for this file, not from the
    // import's own load (the rescan can refuse a file for a reason the load cannot see, a
    // duplicate id, say). A file that loaded inside the normal budget is in the library, so
    // the answer is its summary. A file that only fits the import's longer load is in the
    // failed list, and the answer says it was saved, took too long to load just now, and will
    // be tried again, exactly as before this change; the retry path is unchanged.
    let waiting = app
        .user_effects
        .failures()
        .into_iter()
        .find(|(p, _)| p.file_name() == path.file_name())
        .map(|(_, error)| error);
    let stem_name = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.clone());
    let busy = |name: String| {
        (
            name.clone(),
            format!("{name} was saved, but it took too long to load just now; it will be tried again"),
            Default::default(),
        )
    };
    let (name, description, needs) = match waiting {
        Some(error) if error.ends_with("it will be tried again") => busy(stem_name.clone()),
        // The file is in the folder but the loader refused it for a reason of its own
        // (a duplicate id, say): say so.
        Some(error) => {
            return Err(ApiFailure::validation(format!(
                "the file was saved, but the effect does not load: {error}"
            )));
        }
        None => match app.user_effects.schemas().into_iter().find(|s| s.id == id) {
            Some(schema) => (schema.name, schema.description, schema.needs),
            None => busy(stem_name.clone()),
        },
    };

    Ok(Json(ImportEffectResponse {
        effect: EffectSummary {
            built_on: None,
            kind: canvas_proto::api::EffectKind::Canvas,
            id,
            name,
            description,
            needs,
            favorite,
        },
        replaced: existing.is_some(),
    }))
}

/// `DELETE /api/v1/effects/{id}`.
///
/// Removes a user HTML effect. Only an `html:` id can be deleted: the built-in effects
/// are part of the app.
///
/// The file goes from the effects folder and the folder is rescanned, so the effect
/// leaves the library at once.
pub async fn delete_effect(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    Query(query): Query<DeleteEffectQuery>,
) -> ApiResult<Json<DeleteEffectResponse>> {
    crate::unit::on_its_own("deleting the effect", delete_the_effect(app, id, query)).await
}

/// The delete itself, on its own task: the file work, the store and the apply finish together.
async fn delete_the_effect(
    app: Arc<App>,
    id: String,
    query: DeleteEffectQuery,
) -> ApiResult<Json<DeleteEffectResponse>> {
    // A stack is not a file: it lives in `stacks.json` and has its own route (D95.4.2).
    if let Some(name) = id.strip_prefix(canvas_proto::stack::STACK_ID_PREFIX) {
        return Err(ApiFailure::conflict(format!(
            "{id} is a stack, not an effect file; delete it with DELETE /api/v1/stacks/{name}"
        )));
    }
    let stem = id
        .strip_prefix(crate::user_effects::USER_EFFECT_PREFIX)
        .ok_or_else(|| {
            ApiFailure::validation(format!(
                "{id} is not a user effect; only html: effects can be deleted"
            ))
        })?;
    // The stem comes out of the URL, so it is checked like any other file name: no
    // folder, no `..`, no reserved Windows name.
    let file_name = format!("{stem}.html");
    crate::user_effects::check_file_name(&file_name).map_err(ApiFailure::validation)?;

    // One import or one delete at a time.
    let _guard = app.effect_writes.lock().await;

    // The delete re-applies the active scene below, and an apply ends any takeover by clearing
    // its flag (`scenes.rs`, `apply_body`). Hold the draft gate across the whole replace — the
    // file work, the ending of a draft and the apply — so a takeover that lands while this runs
    // waits for the delete instead of being forgotten by its apply (#500). This is the order
    // `api/patterns.rs` uses: its gate (`:98`) is taken before its store write (`:115`) and it
    // ends a draft with `stop_locked` (`:150`) under the same gate. Every route that takes all
    // three locks orders them scene lock, then gate, then store (`api/chains.rs:406`,
    // `api/lights.rs:186`, `api/stacks.rs:157,201`, `api/scenes.rs:638`, `effects.rs:218,235`):
    // this route takes no scene lock, so it takes the gate before its store write and never
    // inverts that order.
    let _gate = app.draft.gate().lock().await;

    // The file is looked up without regard to case, the same way the import looks for
    // a clash.
    let path = crate::user_effects::existing_file(&app.effects_dir, &file_name)
        .ok_or_else(|| ApiFailure::not_found(format!("no user effect with the id {id}")))?;
    // From here the id is the file's own: `html:Ink` finds `ink.html`, and everything saved for it
    // is keyed `html:ink`.
    let id = match path.file_stem() {
        Some(stem) => format!("{}{}", crate::user_effects::USER_EFFECT_PREFIX, stem.to_string_lossy()),
        None => id,
    };
    // Every group of every scene: an effect in a scene that is not active is still in use. A
    // scene that plays it refuses the delete until force, as a stack or a pattern does, because
    // that group would go dark. The one exception is a draft of this same saved effect: it is
    // in memory only, and deleting its prior ends the draft below (the active scene is not
    // counted then, because the draft holds its groups). When another scene still plays it, or
    // no draft of this effect is active, the refusal stands.
    let mut named_by = crate::scenes::scenes_playing(&app, &id).await;
    if app.draft.snapshot().is_some_and(|slot| slot.effect_id.as_deref() == Some(id.as_str())) {
        let active = {
            let store = app.store.read().await;
            crate::scenes::active_scene(&store.scenes).id.clone()
        };
        named_by.retain(|(scene_id, _)| scene_id != &active);
    }
    if !named_by.is_empty() && !query.force {
        let names: Vec<String> = named_by.iter().map(|(_, name)| name.clone()).collect();
        let name = id.strip_prefix(crate::user_effects::USER_EFFECT_PREFIX).unwrap_or(&id);
        return Err(ApiFailure::conflict(format!(
            "{name} plays in {}. Delete it anyway and the groups that play it go dark.",
            names.join(", ")
        )));
    }
    // A file removal can stall on a slow disk, so it runs on a blocking thread.
    let removed_path = path.clone();
    tokio::task::spawn_blocking(move || std::fs::remove_file(&removed_path))
        .await
        .map_err(|e| ApiFailure::internal(format!("the effect file removal did not finish: {e}")))?
        .map_err(|e| ApiFailure::internal(crate::api::unwritten("remove the effect file")).logged(e))?;

    // The folder is rescanned, so the effect leaves the library at once.
    {
        let user = app.user_effects.clone();
        let dir = app.effects_dir.clone();
        tokio::task::spawn_blocking(move || user.rescan(&dir))
            .await
            .map_err(|e| ApiFailure::internal(format!("the rescan task stopped: {e}")))?;
    }
    tracing::info!(effect = %id, "a user effect was deleted");
    // A stack on the lights that used it is drawn again without it; its other layers run on.
    if !follow_stacks(&app).await?.is_empty() {
        crate::scenes::refresh_needs(&app).await;
    }

    // Its starting values and its favourite go with it, and its presets unless the owner chose to
    // keep them: left behind they would come back, unseen, the day the same file is imported again.
    let key = id.clone();
    // effects.json is rewritten only when it held something of the effect, as before #241.
    let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&changed);
    let presets_removed = crate::store_io::store_save_rolled(
        &app,
        |store| {
            let before = store.effects.clone();
            store.effects.saved.remove(&key);
            store.effects.favorites.retain(|favorite| favorite != &key);
            let taken = if query.keep_presets { None } else { store.effects.presets.remove(&key) };
            flag.store(store.effects != before, std::sync::atomic::Ordering::SeqCst);
            Ok((taken.map_or(0, |list| list.len()), before))
        },
        move |store| {
            if changed.load(std::sync::atomic::Ordering::SeqCst) {
                store.save_effects()
            } else {
                Ok(())
            }
        },
        |before, store, e, _| {
            store.effects = before;
            ApiFailure::internal(
                "The effect was deleted, but canvas-rgb could not remove its saved values and \
                 presets from its settings. You do not need to do anything: they are used again only \
                 if you add an effect with the same file name.",
            )
            .logged(e)
        },
    )
    .await?;

    // The effect was the active one: the daemon falls back the same way it does when
    // the file is missing. The active scene still names it, so the restore path
    // cannot build it any more and says so, exactly as it does at start.
    let playing = crate::scenes::groups_playing(&app, &id).await;
    let mut draft_ended = None;
    if !playing.is_empty() {
        tracing::warn!(effect = %id, "a user effect a group plays was deleted");
        // A draft took this effect over from, and its prior (the active scene) now names a
        // file that is gone. End the draft first, chosen over refusing the delete with a 409:
        // the draft is in memory only, and deleting what the lights show is what the owner
        // asked for. The restore cannot build the file any more, so that group goes dark and
        // the note says so, in the answer as well as the log.
        if let Some(ended) = crate::draft::stop_locked(&app, None).await.ended {
            if let Some(note) = &ended.note {
                tracing::warn!(%note, "the draft ended when its prior effect was deleted");
            }
            draft_ended = Some(DraftEnded {
                note: crate::api::scrub_errors::scrub_optional(app.as_ref(), ended.note),
            });
        }
        // The scene goes on again: the group that played the deleted effect is dark.
        crate::scenes::apply_active_ungated(&app, false).await;
    }

    Ok(Json(DeleteEffectResponse { ok: true, id, presets_removed, draft_ended }))
}

/// Has the running stacks take a changed effect file (#945), and says what they now are. The
/// caller holds the draft gate, so a takeover does not start or end meanwhile.
async fn follow_stacks(app: &Arc<App>) -> ApiResult<Vec<crate::stacks::Followed>> {
    let takeover = match app.scene.is_taken_over() {
        true => Some(crate::scenes::over_html_limit(app).await),
        false => None,
    };
    let build = Arc::clone(app);
    let followed = tokio::task::spawn_blocking(move || build.stacks.follow_effects(&build.user_effects, takeover))
        .await
        .map_err(|e| ApiFailure::internal(format!("the stack update task stopped: {e}")))?;
    for stack in followed.iter().filter(|stack| !stack.caught.needs_grew && !stack.caught.held) {
        app.stack_preview.followed(&stack.live, &stack.structure);
        app.draft.followed(&stack.live, &stack.structure);
    }
    Ok(followed)
}

/// The largest request body the import route accepts, in bytes.
///
/// The body is JSON, and a file byte can take up to six bytes in it: a byte that has
/// to be escaped becomes `\u00XX`. A file of [`EFFECT_IMPORT_MAX_BYTES`] bytes is
/// therefore at most six times that in the body, plus a little for the keys and the
/// file name. The limit is that, with 4 KiB of room.
pub const IMPORT_BODY_LIMIT: usize =
    6 * canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES + 4096;

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_proto::props::PropValue;

    /// The three codes Windows uses for a path it cannot create are a validation error only
    /// when the name or the full path is in fact long; on a short legal name they stay the
    /// daemon's own error.
    #[test]
    fn a_path_windows_refuses_is_a_validation_failure_only_when_it_is_long() {
        let short = std::path::Path::new("effects").join("short.html");
        for code in [123, 206, 3] {
            let failure = import_write_failure(&short, std::io::Error::from_raw_os_error(code));
            assert_eq!(
                failure.status,
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "os error {code} on a short name"
            );
            assert!(
                failure.message.starts_with("Couldn't write the effect file.")
                    && !failure.message.contains("os error"),
                "os error {code} answers without the OS text: {}",
                failure.message
            );
        }

        // A name over the new-name limit, in a short folder.
        let long_name = std::path::Path::new("effects").join(format!("{}.html", "a".repeat(224)));
        // A short name under a folder deep enough that the final path is over 248 units.
        let long_path = std::path::Path::new("effects")
            .join("a".repeat(240))
            .join("short.html");
        for path in [&long_name, &long_path] {
            let length = path.as_os_str().to_string_lossy().encode_utf16().count();
            assert!(length >= LONG_PATH_UNITS || path.file_name().unwrap().len() > 219);
            for code in [123, 206, 3] {
                let failure = import_write_failure(path, std::io::Error::from_raw_os_error(code));
                assert_eq!(
                    failure.status,
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                    "os error {code} on a long path"
                );
                assert_eq!(
                    failure.code,
                    canvas_proto::api::error_codes::VALIDATION,
                    "os error {code} on a long path"
                );
                assert!(
                    failure.message.contains("260"),
                    "os error {code} names the limit: {}",
                    failure.message
                );
            }
        }
        // A real write failure (access denied) stays an internal error.
        let failure = import_write_failure(&short, std::io::Error::from_raw_os_error(5));
        assert_eq!(failure.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(failure.code, canvas_proto::api::error_codes::INTERNAL);
    }

    /// A Rainbow Wave saved when Direction was a plain number loads with the same direction.
    #[test]
    fn a_saved_number_direction_is_fitted_as_the_same_angle() {
        let schema = canvas_effects::rainbow_wave::RainbowWave::schema();
        let mut saved = Props::new();
        saved.insert("direction".into(), PropValue::Number(45.0));
        let fitted = fit_props_to_schema(&schema, saved, "saved");
        assert_eq!(fitted.get("direction"), Some(&PropValue::Angle(45.0)));

        let mut over = Props::new();
        over.insert("direction".into(), PropValue::Number(405.0));
        let fitted = fit_props_to_schema(&schema, over, "saved");
        assert_eq!(fitted.get("direction"), Some(&PropValue::Angle(0.0)));

        let mut under = Props::new();
        under.insert("direction".into(), PropValue::Number(-90.0));
        let fitted = fit_props_to_schema(&schema, under, "saved");
        assert_eq!(fitted.get("direction"), Some(&PropValue::Angle(0.0)));

        let mut bad = Props::new();
        bad.insert("direction".into(), PropValue::Number(f64::NAN));
        assert!(fit_props_to_schema(&schema, bad, "saved").is_empty());
    }
}

#[cfg(test)]
mod inspect_load_tests {
    use super::load_as_import;
    use crate::user_effects::IMPORT_LOAD_BUDGET_MS;
    use canvas_html::{HtmlError, LOAD_BUDGET_MS};

    /// The budgets the load was asked with, and what came of it, for loads that answer in turn.
    fn run(answers: Vec<Result<(), HtmlError>>) -> (Vec<u64>, Result<(), HtmlError>) {
        let mut budgets = Vec::new();
        let mut answers = answers.into_iter();
        let result = load_as_import(|budget_ms| {
            budgets.push(budget_ms);
            answers.next().expect("one load too many")
        });
        (budgets, result)
    }

    /// #1182: a file the import takes with its longer load is never refused by the check.
    #[test]
    fn a_load_that_ran_out_of_time_gets_the_import_s_longer_one() {
        let slow = || Err(HtmlError::Timeout("slow".to_string()));
        let (budgets, result) = run(vec![slow(), Ok(())]);
        assert_eq!(budgets, [LOAD_BUDGET_MS, IMPORT_LOAD_BUDGET_MS]);
        assert!(result.is_ok());
        let (budgets, result) = run(vec![slow(), slow()]);
        assert_eq!(budgets.len(), 2);
        assert!(matches!(result, Err(HtmlError::Timeout(_))));
    }

    #[test]
    fn a_load_that_answers_is_run_once() {
        assert_eq!(run(vec![Ok(())]).0, [LOAD_BUDGET_MS]);
        assert_eq!(run(vec![Err(HtmlError::Script("no".to_string()))]).0, [LOAD_BUDGET_MS]);
    }
}
