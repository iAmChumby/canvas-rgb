//! One-file Stack Pack (`.canvas-stack.json`) export and import routes (#1165).
//!
//! Security rules enforced here:
//! - Exports omit `DeviceId` (which can hold a serial or USB location), `rev`, device names,
//!   file paths, built-in effects, stock HTML effects, and unrelated user effects or presets.
//! - Imports check raw JSON bytes for duplicate keys and deep nesting before typed decoding,
//!   check `format`/`format_version` before strict `deny_unknown_fields` decoding, run the exact
//!   same `check_import` and `#1137` `name_taken` rules as single-effect import, serialize writes
//!   under `app.effect_writes`, and a later failure removes the files this import created, puts
//!   back the ones it wrote over and puts back the stack it replaced.
//! - Imports only add presets: the person's own stay.
//! - An export passes the import's own checks, or says what stops it.
//! - Imports never play the stack and never touch lights, scenes, fans, or settings.

use axum::extract::{Path, Query, State};
use axum::Json;
use canvas_proto::api::error_codes;
use canvas_proto::device::DeviceInfo;
use canvas_proto::props::{Preset, PropertySchema, Props};
use canvas_proto::stack::{LayerArea, LayerMask, Stack, StackLayer, STACK_ID_PREFIX};
use canvas_proto::stack_pack::{
    validate_json_bytes, PackedEffect, PackedLayer, PackedLayerArea, PackedMask, PackedPreset,
    PackedStack, StackPack, StackPackEffectClash, StackPackImportRequest, StackPackImportResponse,
    StackPackMissingArea, StackPackPresetAdd, STACK_PACK_FORMAT, STACK_PACK_MAX_BYTES, STACK_PACK_MAX_EFFECTS,
    STACK_PACK_MAX_JSON_DEPTH, STACK_PACK_VERSION,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::api::{effects, ApiFailure, ApiResult};
use crate::stacks::KnownEffects;
use crate::state::App;
use crate::user_effects::{
    check_new_file_name, effect_file_count, existing_file, file_name_for_name, fnv1a,
    is_stock_stem, move_new, write_atomic_new, ImportCheck, MAX_EFFECT_FILES,
    USER_EFFECT_PREFIX,
};

#[derive(serde::Deserialize, Default)]
pub struct ImportQuery {
    #[serde(default)]
    pub dry_run: bool,
}

/// Formats `SystemTime::now()` as a UTC ISO-8601 timestamp (`YYYY-MM-DDTHH:MM:SSZ`) with no local
/// offset or timezone information.
fn utc_now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    // Howard Hinnant's civil_from_days (UTC proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

/// Converts a saved `LayerArea` to its privacy-safe [`PackedLayerArea`], dropping any `DeviceId`
/// (serial or USB location) and keeping only the `DeviceKind` when known.
fn pack_area(area: &LayerArea, devices: &[DeviceInfo]) -> PackedLayerArea {
    match area {
        LayerArea::Canvas => PackedLayerArea::Canvas,
        LayerArea::Rect { x, y, width, height } => PackedLayerArea::Rect {
            x: *x,
            y: *y,
            width: *width,
            height: *height,
        },
        LayerArea::Device { device } => {
            let device_kind = devices.iter().find(|d| d.id == *device).map(|d| d.kind);
            PackedLayerArea::Device { device_kind }
        }
        LayerArea::Zone { device, zone } => {
            let device_kind = devices.iter().find(|d| d.id == *device).map(|d| d.kind);
            PackedLayerArea::Zone {
                device_kind,
                zone: *zone,
            }
        }
    }
}

/// `GET /api/v1/stacks/{id}/export`.
///
/// Exports a stack and every user `html:` effect its layers and masks reference into one
/// [`StackPack`]. Built-in effects, shipped stock effects, device serials/ids/names, paths, `rev`,
/// and unrelated effects or presets are never included.
pub async fn export_stack_pack(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<StackPack>> {
    let stack = app
        .stacks
        .get(&id)
        .ok_or_else(|| ApiFailure::not_found(format!("no stack with the id or name {id}")))?;
    let devices = app.devices.read().await.clone();

    // Each `html:` effect the stack uses, with the first layer that uses it.
    let mut referenced_user: BTreeMap<String, String> = BTreeMap::new();
    let layers: Vec<PackedLayer> = stack
        .layers
        .iter()
        .map(|layer| {
            let who = if layer.name.is_empty() { &layer.id } else { &layer.name };
            if layer.effect.starts_with(USER_EFFECT_PREFIX) {
                referenced_user.entry(layer.effect.clone()).or_insert_with(|| who.clone());
            }
            let mask = layer.mask.as_ref().map(|m| {
                if m.effect.starts_with(USER_EFFECT_PREFIX) {
                    referenced_user.entry(m.effect.clone()).or_insert_with(|| who.clone());
                }
                PackedMask {
                    effect: m.effect.clone(),
                    props: m.props.clone(),
                    source: m.source,
                    invert: m.invert,
                    amount: m.amount,
                }
            });
            PackedLayer {
                id: layer.id.clone(),
                name: layer.name.clone(),
                effect: layer.effect.clone(),
                props: layer.props.clone(),
                area: pack_area(&layer.area, &devices),
                blend: layer.blend,
                opacity: layer.opacity,
                visible: layer.visible,
                mask,
            }
        })
        .collect();
    let mut layers: Vec<PackedLayer> = layers;

    let mut packed_effects: Vec<PackedEffect> = Vec::new();
    let mut bundled_ids: BTreeSet<String> = BTreeSet::new();
    // Edited copies of built-in effects, old id (lowercase) to the free name's id.
    let mut edited: BTreeMap<String, String> = BTreeMap::new();
    let mut taken: BTreeSet<String> = referenced_user.keys().map(|id| id.to_ascii_lowercase()).collect();
    for (eff_id, layer) in &referenced_user {
        let stem = &eff_id[USER_EFFECT_PREFIX.len()..];
        let stock = crate::user_effects::STOCK_EFFECTS
            .iter()
            .find(|(shipped, _)| shipped.eq_ignore_ascii_case(stem));
        let Some((source, file_name)) = app.user_effects.source_and_file_name(eff_id) else {
            return Err(ApiFailure::validation(format!(
                "Layer {layer} uses {eff_id}, which is not installed. Pick another effect or remove the layer, then export again."
            )));
        };
        let (file_name, html) = match stock {
            // Every install has the built-in one.
            Some((_, shipped)) if *shipped == &*source => continue,
            Some(_) => {
                let title = canvas_html::title(&source).unwrap_or_else(|| stem.to_string());
                let (title, file_name) = free_copy_name(&title, &app.effects_dir, &taken)?;
                let id = format!("{USER_EFFECT_PREFIX}{}", &file_name[..file_name.len() - ".html".len()]);
                taken.insert(id.to_ascii_lowercase());
                edited.insert(eff_id.to_ascii_lowercase(), id);
                (file_name, canvas_html::with_title(&source, &title))
            }
            None => {
                check_shareable_name(&file_name, &source)?;
                (file_name, source.to_string())
            }
        };
        packed_effects.push(PackedEffect { file_name, html });
        bundled_ids.insert(eff_id.to_ascii_lowercase());
    }
    for layer in &mut layers {
        if let Some(id) = edited.get(&layer.effect.to_ascii_lowercase()) {
            layer.effect = id.clone();
        }
        if let Some(mask) = &mut layer.mask {
            if let Some(id) = edited.get(&mask.effect.to_ascii_lowercase()) {
                mask.effect = id.clone();
            }
        }
    }

    // Export presets for bundled user effects only, stripped of any unknown `extra` fields.
    let presets: BTreeMap<String, Vec<PackedPreset>> = {
        let store = app.store.read().await;
        store
            .effects
            .presets
            .iter()
            .filter(|(k, v)| !v.is_empty() && bundled_ids.contains(&k.to_ascii_lowercase()))
            .map(|(k, list)| {
                let packed = list
                    .iter()
                    .map(|p| PackedPreset {
                        name: p.name.clone(),
                        props: p.props.clone(),
                    })
                    .collect();
                let key = edited.get(&k.to_ascii_lowercase()).unwrap_or(k).clone();
                (key, packed)
            })
            .collect()
    };

    let pack = StackPack {
        format: STACK_PACK_FORMAT.to_string(),
        format_version: STACK_PACK_VERSION,
        exported_at: Some(utc_now_iso()),
        app_version: Some(app.version.clone()),
        stack: PackedStack {
            id: stack.id.clone(),
            layers,
        },
        effects: packed_effects,
        presets,
    };
    check_shareable(app, &pack).await?;
    Ok(Json(pack))
}

/// Runs the import's own checks on an export, so the sender hears what would stop it.
async fn check_shareable(app: Arc<App>, pack: &StackPack) -> ApiResult<()> {
    let unwritable = |e: serde_json::Error| ApiFailure::internal("the stack file could not be made").logged(e);
    // The file as the editor and the command line write it.
    let size = serde_json::to_vec_pretty(pack).map_err(unwritable)?.len();
    if size > STACK_PACK_MAX_BYTES {
        return Err(ApiFailure::validation(format!(
            "This stack and its effects make a file of {size} bytes, and the limit is {STACK_PACK_MAX_BYTES}. Use smaller effects or fewer of them."
        )));
    }
    let body = serde_json::to_vec(&serde_json::json!({ "pack": pack })).map_err(unwritable)?;
    import_stack_pack_bytes(app, &body, true, None).await.map_err(|e| {
        ApiFailure::validation(format!("This stack cannot be shared yet: {}", e.message))
    })?;
    Ok(())
}

/// The import's name rules for one effect file. Import skips the second one for a file that is
/// already installed, so export asks it here.
fn check_shareable_name(file_name: &str, html: &str) -> ApiResult<()> {
    if check_new_file_name(file_name).is_err() {
        return Err(ApiFailure::validation(format!(
            "The file {file_name} has a name that cannot be shared. Use a shorter name with only English letters, digits, spaces, dashes and underscores, then export again."
        )));
    }
    let plain = canvas_proto::api::ImportEffect {
        file_name: file_name.to_string(),
        html: html.to_string(),
        replace: false,
        name: None,
        over_shipped: None,
    };
    if effects::holder_of_name(file_name, html, false, &plain).is_some() {
        return Err(ApiFailure::validation(format!(
            "The effect in {file_name} has the name of a built-in effect. Give it another title, then export again."
        )));
    }
    Ok(())
}

/// A title and file name for a copy of a built-in effect that no built-in, installed or bundled
/// effect has.
fn free_copy_name(
    title: &str,
    effects_dir: &std::path::Path,
    taken: &BTreeSet<String>,
) -> ApiResult<(String, String)> {
    for n in 1..=99 {
        let candidate = if n == 1 { format!("My {title}") } else { format!("My {title} {n}") };
        let Ok(file_name) = file_name_for_name(&candidate) else { continue };
        let Ok(id) = check_new_file_name(&file_name) else { continue };
        if !taken.contains(&id.to_ascii_lowercase())
            && existing_file(effects_dir, &file_name).is_none()
            && crate::user_effects::our_effect_named(&candidate).is_none()
        {
            return Ok((candidate, file_name));
        }
    }
    Err(ApiFailure::validation(format!(
        "Your copy of {title} needs a title of its own. Change its title, then export again."
    )))
}

/// Checks `format` and `format_version` on the raw JSON before strict deserialization so a file
/// saved by a newer version reports a clear upgrade message instead of an unknown-field error.
fn check_pack_header(root: &serde_json::Value) -> ApiResult<()> {
    let pack = root
        .get("pack")
        .ok_or_else(|| ApiFailure::validation("the request body must include `pack`"))?;
    let Some(obj) = pack.as_object() else {
        return Err(ApiFailure::validation("`pack` must be a JSON object"));
    };
    let format = obj.get("format").and_then(|v| v.as_str()).unwrap_or("");
    if format != STACK_PACK_FORMAT {
        return Err(ApiFailure::validation(
            "This file is not a canvas-rgb stack file.",
        ));
    }
    let version = obj
        .get("format_version")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| ApiFailure::validation("This stack file is missing a valid format version."))?;
    if version > STACK_PACK_VERSION as u64 {
        return Err(ApiFailure::validation(format!(
            "This stack file was saved by a newer version of canvas-rgb (format {version}); update canvas-rgb to open it."
        )));
    }
    if version < 1 {
        return Err(ApiFailure::validation(format!(
            "This stack file has an unsupported format version ({version})."
        )));
    }
    Ok(())
}

/// Extracts the stem from a `.html` file name (case-insensitive extension).
fn stem_of(file_name: &str) -> Option<&str> {
    if file_name.len() > ".html".len() && file_name.to_ascii_lowercase().ends_with(".html") {
        Some(&file_name[..file_name.len() - ".html".len()])
    } else {
        None
    }
}

/// Finds a free stack name (`"<base> 2"`, `"<base> 3"`, ...) that does not clash with any
/// existing stack or known effect name.
fn suggest_free_stack_name(base: &str, stacks: &[Stack], known: &KnownEffects) -> String {
    // Short enough that the number still fits.
    let cut: String = base.trim().chars().take(canvas_proto::stack::STACK_NAME_MAX - 5).collect();
    let trimmed = cut.trim_end();
    let taken = |cand: &str| {
        stacks.iter().any(|s| s.name().eq_ignore_ascii_case(cand))
            || known.takes(cand).is_some()
            || cand.eq_ignore_ascii_case("preview")
            || cand.eq_ignore_ascii_case("import")
    };
    for n in 2..=999 {
        let candidate = format!("{trimmed} {n}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    format!("{trimmed} copy")
}

/// Finds a free effect display name (`"<base> 2"`, `"<base> 3"`, ...) whose generated file name
/// does not clash with any installed, built-in, stock, or planned file name.
fn suggest_free_effect_name(
    base: &str,
    effects_dir: &std::path::Path,
    reserved_stems: &BTreeSet<String>,
) -> String {
    let trimmed = base.trim();
    let base_clean = if trimmed.is_empty() { "Effect" } else { trimmed };
    for n in 2..=999 {
        let candidate = format!("{base_clean} {n}");
        let Ok(file_name) = file_name_for_name(&candidate) else { continue };
        let Some(stem) = stem_of(&file_name) else { continue };
        let lower = stem.to_ascii_lowercase();
        if reserved_stems.contains(&lower) {
            continue;
        }
        if existing_file(effects_dir, &file_name).is_some() {
            continue;
        }
        if crate::user_effects::our_effect_named(stem).is_some()
            || crate::user_effects::our_effect_named(&candidate).is_some()
        {
            continue;
        }
        if canvas_proto::EFFECT_IDS.iter().any(|id| id.eq_ignore_ascii_case(stem)) {
            continue;
        }
        return candidate;
    }
    format!("{base_clean} copy")
}

fn stack_name_taken(name: &str) -> ApiFailure {
    ApiFailure::new(
        axum::http::StatusCode::CONFLICT,
        error_codes::NAME_TAKEN,
        format!("A stack is already called {name}."),
    )
    .with_hint("Import yours under another name.")
}

/// Resolves a user-supplied rename value (`"My Sky 2"` or `"my-sky-2.html"`) to a validated file name.
fn resolve_rename_file_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().ends_with(".html") {
        check_new_file_name(trimmed)?;
        Ok(trimmed.to_string())
    } else {
        let file = file_name_for_name(trimmed)?;
        check_new_file_name(&file)?;
        Ok(file)
    }
}

/// An effect's presets after an import, and what came in: the name in the file and the name it got.
type AddedPresets = (Vec<Preset>, Vec<(String, String)>);

/// The person's presets with the file's added: none of theirs is changed or dropped. A preset the
/// file shares with them is left alone, and one with a taken name and other values comes in under a
/// new name.
fn add_presets(
    mine: &[Preset],
    incoming: &[Preset],
    fit: impl Fn(&Preset) -> Props,
) -> ApiResult<AddedPresets> {
    let mut all = mine.to_vec();
    let mut added = Vec::new();
    'presets: for preset in incoming {
        let props = fit(preset);
        for n in 1..=effects::PRESETS_PER_EFFECT_MAX + incoming.len() + 1 {
            let name = if n == 1 {
                preset.name.clone()
            } else {
                let number = format!(" {n}");
                let cut: String = preset.name.chars().take(effects::PRESET_NAME_MAX - number.len()).collect();
                format!("{}{number}", cut.trim_end())
            };
            let lower = name.to_lowercase();
            if let Some(held) = all.iter().find(|p| p.name.to_lowercase() == lower) {
                if held.props == props || fit(held) == props {
                    continue 'presets;
                }
                continue;
            }
            // A numbered name must not take the name of a later preset in the file.
            if n > 1 && incoming.iter().any(|p| p.name.to_lowercase() == lower) {
                continue;
            }
            if all.len() >= effects::PRESETS_PER_EFFECT_MAX {
                return Err(ApiFailure::validation(format!(
                    "An effect holds at most {} presets, and the file's preset {} does not fit. Delete one of yours, then import again.",
                    effects::PRESETS_PER_EFFECT_MAX, preset.name
                )));
            }
            added.push((preset.name.clone(), name.clone()));
            all.push(Preset { name, props: props.clone(), extra: Default::default() });
            continue 'presets;
        }
    }
    Ok((all, added))
}

/// The stored presets key of an effect, whatever its spelling.
fn preset_key(presets: &BTreeMap<String, Vec<Preset>>, id: &str) -> String {
    presets
        .keys()
        .find(|key| key.eq_ignore_ascii_case(id))
        .cloned()
        .unwrap_or_else(|| id.to_string())
}

/// One planned effect write/reuse operation after all validation passes.
struct PlannedEffect {
    orig_file_name: String,
    orig_id_lower: String,
    final_file_name: String,
    final_id: String,
    final_html: String,
    target_path: PathBuf,
    reused: bool,
    replacing: bool,
}

/// The effect files one import has written, so that a later failure can take them back.
#[derive(Default)]
struct Written {
    created: Vec<PathBuf>,
    /// The new file's path, and where the person's file it replaced waits.
    replaced: Vec<(PathBuf, PathBuf)>,
}

/// Renames the file at `target` out of the way, in its own folder, under a name that is not an
/// effect's: `<file>.before-import`. A file a stopped app left under that name is never written over.
fn set_aside(target: &std::path::Path) -> std::io::Result<PathBuf> {
    let name = target
        .file_name()
        .ok_or_else(|| std::io::Error::other("the path has no file name"))?
        .to_string_lossy()
        .into_owned();
    let mut n = 1u32;
    loop {
        let suffix = if n == 1 { String::new() } else { format!("-{n}") };
        let aside = target.with_file_name(format!("{name}.before-import{suffix}"));
        match move_new(target, &aside) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => n += 1,
            moved => return moved.map(|()| aside),
        }
    }
}

impl Written {
    /// Removes the files this import made and renames the replaced ones back. A file that cannot
    /// be renamed back is named in the answer, with where it is.
    async fn undo(self, app: &Arc<App>, mut failure: ApiFailure) -> ApiFailure {
        for path in &self.created {
            let _ = std::fs::remove_file(path);
        }
        for (target, aside) in &self.replaced {
            let back = crate::storage::pass_rename_gates(target).and_then(|()| std::fs::rename(aside, target));
            if let Err(e) = back {
                let file = |p: &std::path::Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                tracing::error!(file = %file(aside), error = %e, "a replaced effect could not be put back");
                failure.message.push_str(&format!(
                    " Your effect {} could not be put back: it is kept as {} in the effects folder. Rename it to {} to get it back.",
                    file(target),
                    file(aside),
                    file(target)
                ));
            }
        }
        let user = app.user_effects.clone();
        let dir = app.effects_dir.clone();
        let _ = tokio::task::spawn_blocking(move || user.rescan(&dir)).await;
        failure
    }

    /// The import worked: the replaced files are no longer needed.
    fn keep(self, warnings: &mut Vec<String>) {
        for (_, aside) in &self.replaced {
            if std::fs::remove_file(aside).is_err() {
                let name = aside.file_name().unwrap_or_default().to_string_lossy();
                warnings.push(format!("The replaced effect is still in the effects folder as {name}."));
            }
        }
    }
}

/// Adds each effect's presets to the person's and saves them; a failed save changes nothing.
async fn save_presets(
    app: &Arc<App>,
    presets_to_save: Vec<(String, String, Vec<Preset>)>,
) -> Result<Vec<StackPackPresetAdd>, ApiFailure> {
    let schemas = app.user_effects.schemas();
    crate::store_io::store_save_rolled(
        app,
        |store| {
            let mut before: Vec<(String, Option<Vec<Preset>>)> = Vec::new();
            let mut merged: Vec<(String, Vec<Preset>)> = Vec::new();
            let mut adds: Vec<StackPackPresetAdd> = Vec::new();
            for (file_name, id, incoming) in &presets_to_save {
                let key = preset_key(&store.effects.presets, id);
                let held = store.effects.presets.get(&key).cloned();
                let schema = schemas.iter().find(|s| s.id == *id);
                let (all, added) = add_presets(held.as_deref().unwrap_or_default(), incoming, |p| {
                    match schema {
                        Some(schema) => effects::fit_props_to_schema(schema, p.props.clone(), &p.name),
                        None => p.props.clone(),
                    }
                })?;
                if added.is_empty() {
                    continue;
                }
                adds.extend(added.into_iter().map(|(name, saved_as)| StackPackPresetAdd {
                    file_name: file_name.clone(),
                    name,
                    saved_as,
                }));
                before.push((key.clone(), held));
                merged.push((key, all));
            }
            store.effects.presets.extend(merged);
            Ok((adds, before))
        },
        |store| store.save_effects(),
        |before, store, e, _| {
            for (k, old) in before {
                match old {
                    Some(v) => {
                        store.effects.presets.insert(k, v);
                    }
                    None => {
                        store.effects.presets.remove(&k);
                    }
                }
            }
            ApiFailure::internal(crate::api::unwritten("save the presets")).logged(e)
        },
    )
    .await
}

/// Takes back the presets [`save_presets`] added to effects the failed import made.
async fn remove_presets(
    app: &Arc<App>,
    planned: &[PlannedEffect],
    adds: Vec<StackPackPresetAdd>,
) -> Result<(), ApiFailure> {
    let gone: Vec<(String, String)> = adds
        .into_iter()
        .filter_map(|add| {
            let item = planned.iter().find(|p| p.final_file_name == add.file_name)?;
            Some((item.final_id.clone(), add.saved_as))
        })
        .collect();
    crate::store_io::store_save_rolled(
        app,
        move |store| {
            for (id, name) in &gone {
                let key = preset_key(&store.effects.presets, id);
                if let Some(list) = store.effects.presets.get_mut(&key) {
                    list.retain(|preset| preset.name != *name);
                    if list.is_empty() {
                        store.effects.presets.remove(&key);
                    }
                }
            }
            Ok(((), ()))
        },
        |store| store.save_effects(),
        |_, _, e, _| ApiFailure::internal(crate::api::unwritten("save the presets")).logged(e),
    )
    .await
}

/// `POST /api/v1/stacks/import[?dry_run=true]`.
pub async fn import_stack_pack(
    State(app): State<Arc<App>>,
    Query(query): Query<ImportQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> ApiResult<Json<StackPackImportResponse>> {
    let bytes = crate::api::limited_body(body, canvas_proto::stack_pack::STACK_PACK_BODY_LIMIT)?;
    // Its own task: a closed page or a command line that gave up leaves no half an import.
    let dry_run = query.dry_run;
    crate::unit::on_its_own("importing the stack", async move {
        import_stack_pack_bytes(app, &bytes, dry_run, None).await
    })
    .await
    .map(Json)
}

/// Core implementation of Stack Pack import. Public so integration tests can simulate a
/// mid-write failure partway between two effect files (`fail_after_writes`).
pub async fn import_stack_pack_bytes(
    app: Arc<App>,
    bytes: &[u8],
    dry_run: bool,
    fail_after_writes: Option<usize>,
) -> ApiResult<StackPackImportResponse> {
    if bytes.len() > canvas_proto::stack_pack::STACK_PACK_BODY_LIMIT {
        return Err(ApiFailure::new(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            error_codes::VALIDATION,
            format!(
                "the request body is over the limit of {} bytes",
                canvas_proto::stack_pack::STACK_PACK_BODY_LIMIT
            ),
        ));
    }

    // 1. Strict raw JSON validation: UTF-8, no duplicate object keys, bounded nesting depth.
    let root = validate_json_bytes(bytes, STACK_PACK_MAX_JSON_DEPTH).map_err(ApiFailure::validation)?;

    // 2. Check format & format_version BEFORE strict struct deserialization.
    check_pack_header(&root)?;

    // Measure serialized pack size directly.
    let pack_bytes_len = root
        .get("pack")
        .and_then(|p| serde_json::to_vec(p).ok())
        .map(|v| v.len())
        .unwrap_or(bytes.len());
    if pack_bytes_len > STACK_PACK_MAX_BYTES {
        return Err(ApiFailure::new(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            error_codes::VALIDATION,
            format!("the stack file is {pack_bytes_len} bytes; the limit is {STACK_PACK_MAX_BYTES}"),
        ));
    }

    // 3. Strict typed decode (`deny_unknown_fields` blocks smuggled settings/fans/scenes/lights/rev/device).
    let request: StackPackImportRequest = serde_json::from_value(root)
        .map_err(|e| ApiFailure::validation("the request body does not parse").logged(e))?;

    // 4. Serialize imports and effect writes so two concurrent imports never race.
    let _write_guard = app.effect_writes.lock().await;
    // The stacks as the import found them. One the person saves from here on stays theirs.
    let all_stacks = app.stacks.all();

    let pack = &request.pack;
    if pack.effects.len() > STACK_PACK_MAX_EFFECTS {
        return Err(ApiFailure::validation(format!(
            "a stack file may carry at most {STACK_PACK_MAX_EFFECTS} effects, and this one has {}",
            pack.effects.len()
        )));
    }

    // Before anything is made per layer, and before the page is told about any.
    let max_layers = canvas_proto::stack::STACK_MAX_LAYERS;
    if pack.stack.layers.len() > max_layers {
        return Err(ApiFailure::validation(format!(
            "a stack holds at most {max_layers} layers, and this one has {}",
            pack.stack.layers.len()
        )));
    }

    // 5. Validate stack structure and collect every referenced effect id.
    let mut referenced_all: BTreeSet<String> = BTreeSet::new();
    for layer in &pack.stack.layers {
        if layer.effect.starts_with(STACK_ID_PREFIX) {
            return Err(ApiFailure::validation(format!(
                "layer {}: a stack cannot contain a stack ({})",
                layer.id, layer.effect
            )));
        }
        if layer
            .effect
            .starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX)
        {
            return Err(ApiFailure::validation(format!(
                "layer {}: a pattern cannot be a layer of a stack ({})",
                layer.id, layer.effect
            )));
        }
        referenced_all.insert(layer.effect.clone());
        if let Some(mask) = &layer.mask {
            if mask.effect.starts_with(STACK_ID_PREFIX) {
                return Err(ApiFailure::validation(format!(
                    "layer {}: a mask cannot be a stack ({})",
                    layer.id, mask.effect
                )));
            }
            if mask
                .effect
                .starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX)
            {
                return Err(ApiFailure::validation(format!(
                    "layer {}: a mask cannot be a pattern ({})",
                    layer.id, mask.effect
                )));
            }
            referenced_all.insert(mask.effect.clone());
        }
    }

    let referenced_lower: BTreeSet<String> = referenced_all
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    // 6. Validate every bundled effect entry before doing any writes or checks.
    let mut bundled_by_lower: BTreeMap<String, &PackedEffect> = BTreeMap::new();
    for eff in &pack.effects {
        // Strict file name validation (ASCII, no traversal, no reserved Windows names, no
        // trailing dot/space, length <= MAX_FILE_NAME_UNITS).
        let id = check_new_file_name(&eff.file_name).map_err(|e| {
            // Built-in effect ids like `fire.html` are reported with #1137 `name_taken`.
            if let Some(stem) = stem_of(&eff.file_name) {
                if let Some(builtin) = canvas_proto::EFFECT_IDS
                    .iter()
                    .find(|b| b.eq_ignore_ascii_case(stem))
                {
                    return effects::name_taken(&app, builtin);
                }
            }
            ApiFailure::validation(format!(
                "bundled effect {:?} has an invalid name; nothing was saved",
                eff.file_name
            ))
            .logged(e)
        })?;
        if eff.html.len() > canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES {
            return Err(ApiFailure::validation(format!(
                "the effect {} is {} bytes; the limit is {}",
                eff.file_name,
                eff.html.len(),
                canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES
            )));
        }
        let id_lower = id.to_ascii_lowercase();
        if bundled_by_lower.contains_key(&id_lower) {
            return Err(ApiFailure::validation(format!(
                "duplicate bundled effect entry {:?}",
                eff.file_name
            )));
        }
        if !referenced_lower.contains(&id_lower) {
            return Err(ApiFailure::validation(format!(
                "the stack file carries an unused effect {:?}; nothing was imported",
                eff.file_name
            )));
        }
        bundled_by_lower.insert(id_lower, eff);
    }

    // Check every referenced effect is either bundled or already installed (or a built-in).
    let installed_known = KnownEffects::from_user(&app.user_effects);
    for eff_id in &referenced_all {
        let lower = eff_id.to_ascii_lowercase();
        if eff_id.starts_with(USER_EFFECT_PREFIX) {
            if !bundled_by_lower.contains_key(&lower)
                && installed_known.takes(eff_id).is_none()
            {
                return Err(ApiFailure::validation(format!(
                    "the stack uses {eff_id}, which is neither in this file nor installed; nothing was saved"
                )));
            }
        } else if installed_known.takes(eff_id).is_none() {
            return Err(ApiFailure::validation(format!(
                "the stack uses {eff_id}, which is not a known effect; nothing was saved"
            )));
        }
    }

    // 7. Validate bundled presets: only for bundled effects, no case-insensitive duplicates.
    let mut presets_by_lower: BTreeMap<String, Vec<Preset>> = BTreeMap::new();
    for (key, list) in &pack.presets {
        let key_lower = key.to_ascii_lowercase();
        if !bundled_by_lower.contains_key(&key_lower) {
            return Err(ApiFailure::validation(format!(
                "the stack file carries presets for {key}, which is not a bundled effect"
            )));
        }
        if presets_by_lower.contains_key(&key_lower) {
            return Err(ApiFailure::validation(format!(
                "duplicate presets entry for {key}"
            )));
        }
        if list.len() > effects::PRESETS_PER_EFFECT_MAX {
            return Err(ApiFailure::validation(format!(
                "an effect has at most {} presets",
                effects::PRESETS_PER_EFFECT_MAX
            )));
        }
        let mut seen_names: BTreeSet<String> = BTreeSet::new();
        let mut cleaned = Vec::with_capacity(list.len());
        for p in list {
            let clean_name = effects::clean_preset_name(&p.name)?;
            let norm = clean_name.to_lowercase();
            if !seen_names.insert(norm) {
                return Err(ApiFailure::validation(format!(
                    "duplicate preset name {:?} for {key}",
                    p.name
                )));
            }
            effects::check_preset_caps(&p.props)?;
            cleaned.push(Preset {
                name: clean_name,
                props: p.props.clone(),
                extra: Default::default(),
            });
        }
        presets_by_lower.insert(key_lower, cleaned);
    }

    // Validate `rename_effects` keys refer to bundled effects (case-insensitive).
    let mut rename_map: BTreeMap<String, String> = BTreeMap::new();
    for (from, to) in &request.rename_effects {
        let Some(from_stem) = stem_of(from) else {
            return Err(ApiFailure::validation(format!(
                "rename_effects key {from:?} must end in .html"
            )));
        };
        let from_lower = format!("{USER_EFFECT_PREFIX}{}", from_stem.to_ascii_lowercase());
        if !bundled_by_lower.contains_key(&from_lower) {
            return Err(ApiFailure::validation(format!(
                "rename_effects names {from:?}, which is not in this stack file"
            )));
        }
        if rename_map.contains_key(&from_lower) {
            return Err(ApiFailure::validation(format!(
                "duplicate rename_effects entry for {from:?}"
            )));
        }
        rename_map.insert(from_lower, to.clone());
    }

    // 8. Resolve final effect names, reuse identical files, and collect #1137 clashes.
    let mut planned: Vec<PlannedEffect> = Vec::new();
    let mut reused_effects: Vec<String> = Vec::new();
    let mut renamed_effects: BTreeMap<String, String> = BTreeMap::new();
    let mut effect_clashes: Vec<StackPackEffectClash> = Vec::new();
    let mut reserved_stems: BTreeSet<String> = BTreeSet::new();
    let mut id_remap: BTreeMap<String, String> = BTreeMap::new();

    // The bundled effects a preview reports as a clash, so nobody has chosen what happens to them.
    let mut undecided: BTreeSet<String> = BTreeSet::new();

    for eff in &pack.effects {
        let orig_stem = stem_of(&eff.file_name).expect("validated above");
        let orig_id_lower = format!("{USER_EFFECT_PREFIX}{}", orig_stem.to_ascii_lowercase());
        let explicit_rename = rename_map.get(&orig_id_lower);

        let (final_file_name, final_html, was_renamed) = match explicit_rename {
            Some(new_name) => {
                let target_file = resolve_rename_file_name(new_name).map_err(ApiFailure::validation)?;
                let title = if new_name.trim().to_ascii_lowercase().ends_with(".html") {
                    stem_of(new_name.trim()).unwrap_or(new_name.trim())
                } else {
                    new_name.trim()
                };
                let rewritten = canvas_html::with_title(&eff.html, title);
                (target_file, rewritten, true)
            }
            None => (eff.file_name.clone(), eff.html.clone(), false),
        };

        let existing = existing_file(&app.effects_dir, &final_file_name);
        // A file that is there keeps its own spelling: the id must match it exactly.
        let final_file_name = match existing.as_ref().and_then(|path| path.file_name()) {
            Some(name) if !was_renamed => name.to_string_lossy().into_owned(),
            _ => final_file_name,
        };

        let final_stem = stem_of(&final_file_name).expect("validated above");
        let final_stem_lower = final_stem.to_ascii_lowercase();
        if !reserved_stems.insert(final_stem_lower.clone()) {
            return Err(ApiFailure::new(
                axum::http::StatusCode::CONFLICT,
                error_codes::NAME_TAKEN,
                format!("Two bundled effects would both use {final_file_name}."),
            )
            .with_hint("Give each effect its own name."));
        }
        let final_id = format!("{USER_EFFECT_PREFIX}{final_stem}");

        // If the exact same bytes are already installed (and not being explicitly renamed over it),
        // reuse the existing file cleanly without writing or prompting.
        if let Some(ref existing_path) = existing {
            if !was_renamed {
                if let Ok(existing_bytes) = std::fs::read(existing_path) {
                    if fnv1a(&existing_bytes) == fnv1a(final_html.as_bytes())
                        && existing_bytes == final_html.as_bytes()
                    {
                        reused_effects.push(eff.file_name.clone());
                        id_remap.insert(orig_id_lower, final_id.clone());
                        planned.push(PlannedEffect {
                            orig_file_name: eff.file_name.clone(),
                            orig_id_lower: format!("{USER_EFFECT_PREFIX}{}", orig_stem.to_ascii_lowercase()),
                            final_file_name,
                            final_id,
                            final_html,
                            target_path: existing_path.clone(),
                            reused: true,
                            replacing: false,
                        });
                        continue;
                    }
                }
            }
        }

        // Apply #1137's exact `holder_of_name` rule for built-in and shipped stock effects.
        let fake_req = canvas_proto::api::ImportEffect {
            file_name: eff.file_name.clone(),
            html: eff.html.clone(),
            replace: request.replace_effects && !was_renamed,
            name: explicit_rename.cloned(),
            over_shipped: None,
        };
        let holder = effects::holder_of_name(&final_file_name, &final_html, existing.is_some(), &fake_req);
        let title_display = canvas_html::title(&final_html)
            .unwrap_or_else(|| final_stem.to_string());

        if let Some(holder_id) = holder {
            let failure = effects::name_taken(&app, &holder_id);
            let is_stock_or_builtin = canvas_proto::EFFECT_IDS
                .iter()
                .any(|b| b.eq_ignore_ascii_case(&holder_id))
                || holder_id
                    .strip_prefix(USER_EFFECT_PREFIX)
                    .is_some_and(is_stock_stem);
            if !dry_run {
                return Err(failure);
            }
            effect_clashes.push(StackPackEffectClash {
                file_name: eff.file_name.clone(),
                title: title_display.clone(),
                reason: failure.message,
                suggested_name: suggest_free_effect_name(&title_display, &app.effects_dir, &reserved_stems),
                can_replace: !is_stock_or_builtin,
            });
        } else if existing.is_some() && !request.replace_effects {
            let existing_name = app
                .user_effects
                .schemas()
                .into_iter()
                .find(|s| s.id.eq_ignore_ascii_case(&final_id))
                .map(|s| s.name)
                .unwrap_or_else(|| final_stem.to_string());
            let failure = ApiFailure::new(
                axum::http::StatusCode::CONFLICT,
                error_codes::NAME_TAKEN,
                format!("An effect is already called {existing_name}."),
            )
            .with_hint("Import yours under another name.");
            if !dry_run {
                return Err(failure);
            }
            effect_clashes.push(StackPackEffectClash {
                file_name: eff.file_name.clone(),
                title: title_display.clone(),
                reason: failure.message,
                suggested_name: suggest_free_effect_name(&title_display, &app.effects_dir, &reserved_stems),
                can_replace: !was_renamed,
            });
        }

        if effect_clashes.last().is_some_and(|clash| clash.file_name == eff.file_name) {
            undecided.insert(orig_id_lower.clone());
        }
        if was_renamed {
            renamed_effects.insert(eff.file_name.clone(), final_file_name.clone());
        }
        id_remap.insert(orig_id_lower.clone(), final_id.clone());

        let target_path = existing
            .clone()
            .unwrap_or_else(|| app.effects_dir.join(&final_file_name));
        planned.push(PlannedEffect {
            orig_file_name: eff.file_name.clone(),
            orig_id_lower,
            final_file_name,
            final_id,
            final_html,
            target_path,
            reused: false,
            replacing: existing.is_some(),
        });
    }

    // 9. Run `check_import` on every non-reused bundled effect BEFORE writing anything.
    for item in &planned {
        if item.reused {
            continue;
        }
        let check_id = item.final_id.clone();
        let check_html = item.final_html.clone();
        let checker = app.user_effects.clone();
        let checked = tokio::task::spawn_blocking(move || checker.check_import(&check_id, &check_html))
            .await
            .map_err(|e| ApiFailure::internal(format!("the parse task stopped: {e}")))?;
        match checked {
            ImportCheck::Loads => {}
            ImportCheck::NeverLoads(_) => {
                return Err(ApiFailure::validation(format!(
                    "the effect {} did not finish loading within {} s; nothing was saved",
                    item.orig_file_name,
                    crate::user_effects::IMPORT_LOAD_BUDGET_MS / 1_000
                )));
            }
            ImportCheck::Failed(e) => {
                return Err(
                    ApiFailure::validation(format!("the effect {} does not parse", item.orig_file_name))
                        .logged(e),
                );
            }
        }
    }

    // 10. Check the folder file-count cap before writing anything.
    let new_files_needed = planned.iter().filter(|p| !p.reused && !p.replacing).count();
    if new_files_needed > 0
        && effect_file_count(&app.effects_dir) + new_files_needed > MAX_EFFECT_FILES
    {
        return Err(ApiFailure::validation(format!(
            "the effects folder cannot hold {new_files_needed} more effect(s); the limit is {MAX_EFFECT_FILES}"
        )));
    }

    // 11. Build the candidate `Stack`, checking missing device/zone areas and stack name clashes.
    let devices = app.devices.read().await.clone();
    let mut missing_areas: Vec<StackPackMissingArea> = Vec::new();
    let mut layers: Vec<StackLayer> = Vec::with_capacity(pack.stack.layers.len());

    let remap_eff = |raw: &str| -> String {
        id_remap
            .get(&raw.to_ascii_lowercase())
            .cloned()
            .or_else(|| crate::stacks::layer_effect_id(&installed_known, raw).map(str::to_string))
            .unwrap_or_else(|| raw.to_string())
    };

    for packed in &pack.stack.layers {
        let area = match &packed.area {
            PackedLayerArea::Canvas => LayerArea::Canvas,
            PackedLayerArea::Rect { x, y, width, height } => LayerArea::Rect {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
            },
            PackedLayerArea::Device { device_kind } => {
                let matched = device_kind
                    .is_some_and(|kind| devices.iter().any(|d| d.kind == kind));
                if !matched {
                    missing_areas.push(StackPackMissingArea {
                        layer_id: packed.id.clone(),
                        layer_name: packed.name.clone(),
                        area_kind: "device".to_string(),
                        device_kind: *device_kind,
                        zone: None,
                    });
                }
                if request.remap_missing_areas && !matched {
                    LayerArea::Canvas
                } else {
                    // Never silently bind to a device id; leave unassigned until picked in builder.
                    LayerArea::Device {
                        device: canvas_proto::device::DeviceId(String::new()),
                    }
                }
            }
            PackedLayerArea::Zone { device_kind, zone } => {
                let matched = device_kind
                    .is_some_and(|kind| devices.iter().any(|d| d.kind == kind));
                if !matched {
                    missing_areas.push(StackPackMissingArea {
                        layer_id: packed.id.clone(),
                        layer_name: packed.name.clone(),
                        area_kind: "zone".to_string(),
                        device_kind: *device_kind,
                        zone: Some(*zone),
                    });
                }
                if request.remap_missing_areas && !matched {
                    LayerArea::Canvas
                } else {
                    LayerArea::Zone {
                        device: canvas_proto::device::DeviceId(String::new()),
                        zone: *zone,
                    }
                }
            }
        };

        let mask = packed.mask.as_ref().map(|m| LayerMask {
            effect: remap_eff(&m.effect),
            props: m.props.clone(),
            source: m.source,
            invert: m.invert,
            amount: m.amount,
            extra: Default::default(),
        });

        layers.push(StackLayer {
            id: packed.id.clone(),
            name: packed.name.clone(),
            effect: remap_eff(&packed.effect),
            props: packed.props.clone(),
            area,
            blend: packed.blend,
            opacity: packed.opacity,
            visible: packed.visible,
            mask,
            extra: Default::default(),
        });
    }

    let target_stack_name = request
        .rename_to
        .as_deref()
        .map(str::trim)
        .unwrap_or_else(|| pack.stack.name())
        .to_string();
    let target_stack_id = format!("{STACK_ID_PREFIX}{target_stack_name}");

    let existing_stack = all_stacks
        .iter()
        .find(|s| s.name().eq_ignore_ascii_case(&target_stack_name));
    let stack_clash = existing_stack.is_some();
    // Refuse a taken name unless it was explicitly resolved, before writing anything.
    if !dry_run && stack_clash && !request.replace_stack {
        return Err(stack_name_taken(&target_stack_name));
    }
    let suggested_stack_name = stack_clash
        .then(|| suggest_free_stack_name(&target_stack_name, &all_stacks, &installed_known));

    // Validate the stack with a combined known-effects table that includes the bundled effects.
    let mut candidate_schemas: Vec<PropertySchema> = canvas_effects::registry()
        .into_iter()
        .map(|f| f().schema())
        .collect();
    candidate_schemas.extend(app.user_effects.schemas());
    for item in &planned {
        candidate_schemas.push(PropertySchema {
            id: item.final_id.clone(),
            name: item.final_id.clone(),
            description: String::new(),
            needs: Default::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        });
    }
    let candidate_known = KnownEffects::from_schemas(&candidate_schemas);
    let others: Vec<Stack> = all_stacks
        .iter()
        .filter(|s| {
            !(request.replace_stack && s.name().eq_ignore_ascii_case(&target_stack_name))
        })
        .cloned()
        .collect();
    let mut candidate_stack = Stack {
        id: target_stack_id.clone(),
        rev: 0,
        layers,
        extra: Default::default(),
    };
    // A preview of a taken name checks the stack under the name it would get, so it shows the
    // same errors the import would.
    let mut checked = candidate_stack.clone();
    if !request.replace_stack {
        if let Some(free) = &suggested_stack_name {
            checked.id = format!("{STACK_ID_PREFIX}{free}");
        }
    }
    crate::stacks::validate_stack(&checked, &candidate_known, &others)
        .map_err(ApiFailure::validation)?;

    let imported_effects: Vec<String> = planned
        .iter()
        .filter(|p| !p.reused)
        .map(|p| p.final_file_name.clone())
        .collect();
    let replaced_effects: Vec<String> = planned
        .iter()
        .filter(|p| p.replacing && !undecided.contains(&p.orig_id_lower))
        .map(|p| p.final_file_name.clone())
        .collect();

    // If replacing an existing stack, preserve its exact stored id casing.
    let old_stack = existing_stack.filter(|_| request.replace_stack).cloned();
    if let Some(old) = &old_stack {
        candidate_stack.id = old.id.clone();
    }

    // What the presets will be, worked out before anything is written.
    let mut added_presets: Vec<StackPackPresetAdd> = Vec::new();
    {
        let schemas = app.user_effects.schemas();
        let store = app.store.read().await;
        for item in planned.iter().filter(|p| !undecided.contains(&p.orig_id_lower)) {
            let Some(incoming) = presets_by_lower.get(&item.orig_id_lower) else { continue };
            let key = preset_key(&store.effects.presets, &item.final_id);
            let mine = store.effects.presets.get(&key).map(Vec::as_slice).unwrap_or_default();
            // Only an installed, unchanged effect has its settings known yet.
            let schema = schemas
                .iter()
                .find(|s| item.reused && s.id.eq_ignore_ascii_case(&item.final_id));
            let (_, added) = add_presets(mine, incoming, |p| match schema {
                Some(schema) => effects::fit_props_to_schema(schema, p.props.clone(), &p.name),
                None => p.props.clone(),
            })?;
            added_presets.extend(added.into_iter().map(|(name, saved_as)| StackPackPresetAdd {
                file_name: item.final_file_name.clone(),
                name,
                saved_as,
            }));
        }
    }

    if dry_run {
        if old_stack.is_some() {
            let _scene_lock = app.scene.lock().await;
            crate::scenes::check_stack_html_limit(&app, &candidate_stack)
                .await
                .map_err(ApiFailure::validation)?;
        }
        return Ok(StackPackImportResponse {
            replaced_effects,
            added_presets,
            stack_id: target_stack_id,
            stack_name: target_stack_name,
            layer_count: candidate_stack.layers.len() as u32,
            saved: false,
            stack_clash,
            suggested_stack_name,
            imported_effects,
            reused_effects,
            renamed_effects,
            effect_clashes,
            missing_areas,
            warnings: Vec::new(),
        });
    }

    let expected_rev = old_stack.as_ref().map(|old| old.rev);

    let _scene_lock = app.scene.lock().await;
    if request.replace_stack {
        crate::scenes::check_stack_html_limit(&app, &candidate_stack)
            .await
            .map_err(ApiFailure::validation)?;
    }

    // 12. Write the effect files. The stack is saved last, so nothing of the person's stack ever
    // has to be put back; a replaced effect waits beside the new one under another name.
    let mut written = Written::default();
    let mut writes_done = 0usize;

    for item in &planned {
        if item.reused {
            continue;
        }
        if fail_after_writes.is_some_and(|n| writes_done >= n) {
            let failure = ApiFailure::internal(crate::api::unwritten("write the effect file"));
            return Err(written.undo(&app, failure).await);
        }
        let target = item.target_path.clone();
        let data = item.final_html.clone();
        let replacing = item.replacing;
        let write_res = tokio::task::spawn_blocking(move || {
            let aside = if replacing { Some(set_aside(&target)?) } else { None };
            let wrote = write_atomic_new(&target, data.as_bytes());
            Ok::<_, std::io::Error>((target, aside, wrote))
        })
        .await;

        let failure = match write_res {
            Ok(Ok((target, aside, wrote))) => {
                match (aside, &wrote) {
                    (Some(aside), _) => written.replaced.push((target, aside)),
                    (None, Ok(())) => written.created.push(target),
                    (None, Err(_)) => {}
                }
                match wrote {
                    Ok(()) => None,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Some(ApiFailure::new(
                        axum::http::StatusCode::CONFLICT,
                        error_codes::NAME_TAKEN,
                        format!("{} appeared while importing; nothing was saved", item.final_file_name),
                    )),
                    Err(e) => Some(ApiFailure::internal(crate::api::unwritten("write the effect file")).logged(e)),
                }
            }
            Ok(Err(e)) => Some(ApiFailure::internal(crate::api::unwritten("write the effect file")).logged(e)),
            Err(e) => Some(ApiFailure::internal(format!("the effect file write did not finish: {e}"))),
        };
        if let Some(failure) = failure {
            return Err(written.undo(&app, failure).await);
        }
        writes_done += 1;
    }

    // Rescan so the newly written effects are registered before their presets and the stack.
    let rescan_user = app.user_effects.clone();
    let rescan_dir = app.effects_dir.clone();
    let rescan_res = tokio::task::spawn_blocking(move || rescan_user.rescan(&rescan_dir)).await;
    if rescan_res.is_err() {
        let failure = ApiFailure::internal("the effect rescan did not finish");
        return Err(written.undo(&app, failure).await);
    }

    // 13. Add the file's presets. The person's own stay as they are.
    let mut presets_to_save: Vec<(String, String, Vec<Preset>)> = Vec::new();
    for item in &planned {
        let Some(list) = presets_by_lower.get(&item.orig_id_lower) else { continue };
        if list.is_empty() {
            continue;
        }
        let schema = app
            .user_effects
            .schemas()
            .into_iter()
            .find(|s| s.id.eq_ignore_ascii_case(&item.final_id));
        if let Some(schema) = schema {
            presets_to_save.push((item.final_file_name.clone(), schema.id.clone(), list.clone()));
        }
    }

    added_presets.clear();
    if !presets_to_save.is_empty() {
        match save_presets(&app, presets_to_save).await {
            Ok(adds) => added_presets = adds,
            Err(failure) => return Err(written.undo(&app, failure).await),
        }
    }

    // 14. Save the stack. A stack saved since the import started wins.
    let final_known = KnownEffects::from_user(&app.user_effects);
    let save_stacks = Arc::clone(&app.stacks);
    let stack_to_save = candidate_stack.clone();
    let saved_stack = tokio::task::spawn_blocking(move || match expected_rev {
        Some(rev) => save_stacks.put_checked(stack_to_save, &final_known, Some(rev)),
        None => save_stacks.put_new(stack_to_save, &final_known),
    })
    .await;

    let saved_stack = match saved_stack {
        Ok(Ok(s)) => s,
        failed => {
            let meanwhile = || {
                ApiFailure::conflict(
                    "A stack was saved while this one was importing. Yours stays as you saved it. Import the file again to choose.",
                )
            };
            let failure = match failed {
                Ok(Err(crate::stacks::StacksError::Invalid(msg))) => ApiFailure::validation(msg),
                Ok(Err(crate::stacks::StacksError::Io(msg))) => {
                    ApiFailure::internal(crate::api::unwritten("save the stack")).logged(msg)
                }
                Ok(_) => meanwhile(),
                Err(e) => ApiFailure::internal(format!("the stack save did not finish: {e}")),
            };
            // Presets of an effect this import made go with it; those added to yours stay.
            let made: Vec<String> = planned
                .iter()
                .filter(|p| !p.reused && !p.replacing)
                .map(|p| p.final_file_name.clone())
                .collect();
            added_presets.retain(|add| made.contains(&add.file_name));
            if !added_presets.is_empty() {
                if let Err(e) = remove_presets(&app, &planned, added_presets).await {
                    tracing::error!(error = %e.message, "presets of a failed import's effects stayed");
                }
            }
            return Err(written.undo(&app, failure).await);
        }
    };

    let mut warnings = Vec::new();
    written.keep(&mut warnings);

    Ok(StackPackImportResponse {
        replaced_effects,
        added_presets,
        stack_id: saved_stack.id.clone(),
        stack_name: saved_stack.name().to_string(),
        layer_count: saved_stack.layers.len() as u32,
        saved: true,
        stack_clash: false,
        suggested_stack_name: None,
        imported_effects,
        reused_effects,
        renamed_effects,
        effect_clashes: Vec::new(),
        missing_areas,
        warnings,
    })
}
