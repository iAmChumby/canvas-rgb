//! The settings routes, the first-run panel and the config export/import (G10).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use canvas_proto::api::{ConfigImported, ImportedFans, OutputState};
use canvas_proto::config::{ConfigFile, ExportBundle, Settings};
use canvas_proto::fans::HotKind;
use canvas_proto::rev::WriteQuery;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult, WriteFailure};
use crate::state::App;

/// `GET /api/v1/settings`.
pub async fn get_settings(State(app): State<Arc<App>>) -> Json<Settings> {
    let settings = app.store.read().await.config.settings.clone();
    Json(settings)
}

/// `PUT /api/v1/settings`.
///
/// The editor's Settings page. The fps, brightness, warmth and power are applied to the
/// engine as well as saved. A body without `warmth` (a client older than #50) keeps the
/// stored warmth: a whole-object write from an old snapshot must never reset it to off.
///
/// `?expected_rev=N` names the `rev` the body was made from: a save from an older one is 409 with
/// `error` `stale` and the settings as they are now in `current`, and neither the store nor the
/// engine changes (#473). The answer carries the `rev` it was saved at.
pub async fn put_settings(
    State(app): State<Arc<App>>,
    Query(query): Query<WriteQuery>,
    Json(mut body): Json<serde_json::Value>,
) -> Result<Json<Settings>, WriteFailure> {
    // `Settings` is also the shape saved in `config.toml`, so it stays lenient for
    // files; the route refuses an unknown field by name (#913 A-256). A field the saved
    // settings hold in `extra` may be echoed back whole (the editor does):
    // it is stripped here and the saved value is merged back below.
    let stored = app.store.read().await.config.settings.clone();
    crate::api::strict_object_keys_saved(
        &mut body,
        "settings",
        &[
            "fps",
            "black_on_lock",
            "on_quit",
            "boot_color",
            "brightness",
            "power",
            "warmth",
            "rev",
        ],
        &stored.extra,
    )?;
    let has_warmth = body.get("warmth").is_some();
    let settings: Settings = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the settings do not parse: {e}")))?;
    // The warmth and the kept fields are merged from the stored settings inside the save
    // below, under its lock, not from the copy read here (#913): a save that lands between
    // this read and that one (an import, say) must not have its warmth or its kept fields
    // overwritten by the older copy.
    crate::storage::validate_settings(&settings).map_err(ApiFailure::validation)?;

    // The rev is checked under the store write lock the save holds, so two windows cannot both
    // start from the same document: the one that read the older rev is `stale` and nothing is
    // written (#473). A `rev` in the body is ignored. From the save on, one unit finishes the
    // save and applies the saved values to the lights, even if the client goes away.
    let app_for_unit = Arc::clone(&app);
    crate::unit::on_its_own("saving the settings", async move {
        let written = crate::store_io::store_save(
            &app_for_unit,
            move |store| {
                let rev = canvas_proto::rev::check_rev(
                    query.expected_rev,
                    Some(store.config.settings.rev),
                )
                .map_err(|_| {
                    ApiFailure::new(
                        StatusCode::CONFLICT,
                        canvas_proto::api::error_codes::STALE,
                        "the settings are stale",
                    )
                })?;
                let mut next = settings;
                if !has_warmth {
                    next.warmth = store.config.settings.warmth;
                }
                // A whole-object write from a client that does not know a field a later
                // version wrote keeps that field, as the warmth above is kept (#913). Read
                // from the store this save holds, so the merge cannot resurrect kept fields
                // an import landing after the route's first read replaced.
                let saved_extra = store.config.settings.extra.clone();
                for (key, value) in &saved_extra {
                    next.extra.entry(key.clone()).or_insert_with(|| value.clone());
                }
                next.rev = rev;
                store.config.settings = next.clone();
                Ok(next)
            },
            |store| {
                store
                    .save_config()
                    .map_err(|e| ApiFailure::internal(crate::api::unwritten("save the settings")).logged(e))
            },
        )
        .await;
        let settings = match written {
            Ok(settings) => settings,
            Err(failure) if failure.code == canvas_proto::api::error_codes::STALE => {
                let current = app_for_unit.store.read().await.config.settings.clone();
                return Err(WriteFailure::changed("settings", &current));
            }
            Err(failure) => return Err(WriteFailure::Api(failure)),
        };
        // Quit stops the lights: the value is saved, and the engine is told nothing more.
        if !app_for_unit.quitting() {
            // The engine takes the saved values, so what it shows and what the file holds agree.
            // Safe start (#577): a value this save leaves as it was keeps what safe start shows.
            app_for_unit.owner_chose_output(settings.power != stored.power, settings.brightness != stored.brightness);
            app_for_unit.engine.set_fps(settings.fps);
            app_for_unit.engine.set_brightness(app_for_unit.effective_output(&settings).1);
            app_for_unit.engine.set_warmth(settings.warmth);
            // The HTML budget a stack's layers are held to follows the frame rate.
            app_for_unit.stacks.set_fps(settings.fps);
            if !settings.black_on_lock {
                crate::api::output::release_screen_holds(&app_for_unit, app_for_unit.effective_output(&settings).0);
            }
            if settings.power != stored.power {
                crate::api::output::apply_power(&app_for_unit, settings.power);
            }

            // The boot colour is the service's to paint before anyone signs in (#847): a changed
            // setting is synced to it on its own task, so a slow or absent service never holds up
            // this answer. The setting is saved either way and retried on the next connection.
            if settings.boot_color != stored.boot_color {
                crate::api::fans::spawn_boot_color_sync(&app_for_unit);
            }
        }

        Ok(Json(settings))
    })
    .await
}

/// `POST /api/v1/first-run/dismiss-zone-panel`.
///
/// The "size your ARGB headers" panel goes away and stays away.
pub async fn dismiss_zone_panel(State(app): State<Arc<App>>) -> ApiResult<Json<serde_json::Value>> {
    crate::store_io::store_save(
        &app,
        |store| {
            store.config.zone_panel_dismissed = true;
            Ok(())
        },
        |store| {
            store
                .save_config()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("dismiss that panel")).logged(e))
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// The most dismissal keys the store keeps; the oldest goes when a new one is added (#580 C5).
pub const MAX_DISMISSED_FAULTS: usize = 32;

/// Only a note the current status actually carries may be dismissed or shown again (C5).
async fn check_active_fault(app: &Arc<App>, key: &str) -> ApiResult<()> {
    if key.is_empty() || key.len() > 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiFailure::validation("the fault key is not a dismissal key"));
    }
    let status = app
        .status()
        .await
        .ok_or_else(|| ApiFailure::service_unavailable("The daemon is not answering yet."))?;
    if !status.faults.iter().any(|f| f.key == key) {
        // The spine has no `unknown_fault` code; `not_found` is its 404 code and the message says
        // exactly what was not found. Adding a new code needs a spine change.
        return Err(ApiFailure::new(
            StatusCode::NOT_FOUND,
            canvas_proto::api::error_codes::NOT_FOUND,
            "That hardware note is not active, so there is nothing to change.",
        ));
    }
    Ok(())
}

/// `POST /api/v1/faults/{key}/dismiss` (#580).
///
/// The note goes away on this viewer and stays away across restarts. Its key is stored beside
/// `zone_panel_dismissed` in `config.toml` and comes back when the condition clears and returns.
pub async fn dismiss_fault(
    State(app): State<Arc<App>>,
    Path(key): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    check_active_fault(&app, &key).await?;
    crate::store_io::store_save(
        &app,
        |store| {
            if !store.config.dismissed_faults.iter().any(|k| k == &key) {
                store.config.dismissed_faults.push(key.clone());
            }
            // Trim in one go, so a config that already holds more than the cap shrinks to it on
            // the first dismiss instead of losing one key per call (#580 fix pass 2).
            if store.config.dismissed_faults.len() > MAX_DISMISSED_FAULTS {
                let drop = store.config.dismissed_faults.len() - MAX_DISMISSED_FAULTS;
                store.config.dismissed_faults.drain(..drop);
            }
            Ok(())
        },
        |store| {
            store
                .save_config()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("dismiss that note")).logged(e))
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// `DELETE /api/v1/faults/{key}/dismiss` (#580 C2): the strip's "Show again" puts the note back
/// on the page while its condition is still active.
pub async fn show_fault_again(
    State(app): State<Arc<App>>,
    Path(key): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    check_active_fault(&app, &key).await?;
    if !app.store.read().await.config.dismissed_faults.iter().any(|k| k == &key) {
        return Ok(Json(serde_json::json!({ "ok": true })));
    }
    crate::store_io::store_save(
        &app,
        |store| {
            store.config.dismissed_faults.retain(|k| k != &key);
            Ok(())
        },
        |store| {
            store
                .save_config()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("show that note again")).logged(e))
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// `POST /api/v1/onboarding/complete`.
///
/// The user reached Done in the onboarding. The window stops opening by itself.
pub async fn complete_onboarding(State(app): State<Arc<App>>) -> ApiResult<Json<serde_json::Value>> {
    crate::store_io::store_save(
        &app,
        |store| {
            store.config.onboarding_complete = true;
            Ok(())
        },
        |store| {
            store
                .save_config()
                .map_err(|e| ApiFailure::internal(crate::api::unwritten("save that the setup is done")).logged(e))
        },
    )
    .await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// What a config import that could not write its files answers. When some files hold the imported
/// values and could not be put back, it says which settings those are.
fn import_stopped(error: &std::io::Error) -> String {
    let half = error.get_ref().and_then(|inner| inner.downcast_ref::<crate::storage::HalfWritten>());
    let Some(half) = half else {
        return format!(
            "The import did not finish: a file could not be written. {} Then import the file again.",
            crate::api::WRITE_NEXT_STEP
        );
    };
    let settings: Vec<&str> = half.files.iter().map(|file| setting_words(file)).collect();
    format!(
        "The import is only half done. These now have the imported values: {}. Everything else is as \
         it was. Close any program that has canvas-rgb's files open, then import the file again to \
         finish it.",
        settings.join(", ")
    )
}

/// What the person calls the settings a file of the store holds.
fn setting_words(file: &str) -> &str {
    use canvas_proto::{config, pattern, scene, stack};
    match file {
        config::CONFIG_FILE => "general settings",
        config::ZONES_FILE => "zone sizes",
        config::EFFECTS_FILE => "effect settings and presets",
        crate::displays::DISPLAYS_FILE => "display settings",
        scene::LIGHTS_FILE => "lights",
        scene::SCENES_FILE => "scenes",
        stack::STACKS_FILE => "stacks",
        pattern::PATTERNS_FILE => "patterns",
        crate::storage::FANS_LAST_FILE => "the saved copy of the fan settings",
        other => other,
    }
}

/// `GET /api/v1/config/export`.
///
/// The fans are the config the service holds when it is up (#835): the fan status lists the profiles
/// by name only. A service that is up and cannot give its config refuses the export, because a
/// bundle without the fans would look like a whole backup. A service that has not been seen since the
/// daemon started is not asked: the fans are then the last config the daemon pushed.
pub async fn config_export(State(app): State<Arc<App>>) -> ApiResult<Json<ExportBundle>> {
    let service_is_up = app.fans.read().await.is_some();
    // #909 A-199: an export with defaults for a file that could not be read at start would look
    // like a whole backup and wipe the real values on import. Refuse, as the fan-service answer
    // does when it is out of reach.
    let stacks_unreadable = app.stacks.unreadable();
    let patterns_unreadable = app.patterns.unreadable();
    {
        let store = app.store.read().await;
        let blocked = export_blocker(&store, stacks_unreadable, patterns_unreadable, !service_is_up);
        if let Some(name) = blocked {
            if crate::storage::newer_at_load(&store.home, name) {
                return Err(newer_export_refusal(name));
            }
            return Err(ApiFailure::service_unavailable(format!(
                "The saved {} could not be read at start, so nothing was exported. Restart canvas-rgb, then export again.",
                setting_words(name)
            )));
        }
    }
    let fans = if service_is_up {
        crate::api::fans::base_fans_config(&app).await.map_err(|_| {
            ApiFailure::service_unavailable("the service's fan config could not be read, so nothing was exported")
        })?
    } else {
        last_fans(&app).await?
    };

    let store = app.store.read().await;
    // The scenes travel with the bundle (0.14.0), unless the migration has not run yet: then
    // only the layouts do, and the import migrates them with its own devices.
    let (lights, scenes) = crate::storage::scenes_for_export(&store);
    let bundle = ExportBundle {
        patterns: app.patterns.all(),
        schema_version: canvas_proto::config::EXPORT_SCHEMA,
        exported_at: crate::storage::export_timestamp(),
        app_version: crate::version(),
        settings: store.config.settings.clone(),
        layouts: canvas_proto::config::LayoutsFile { schema_version: canvas_proto::config::LAYOUTS_SCHEMA, active: String::new(), layouts: Vec::new() },
        zones: store.zones.clone(),
        effects: store.effects.clone(),
        fans,
        displays: store.displays.displays.clone(),
        stacks: app.stacks.all(),
        lights,
        scenes,
    };
    Ok(Json(bundle))
}

/// The export's answer when `name` is from a newer version, where a restart does not help (#1103).
fn newer_export_refusal(name: &str) -> ApiFailure {
    ApiFailure::service_unavailable(format!(
        "A newer canvas-rgb saved the {}, so nothing was exported. {}",
        setting_words(name),
        crate::storage::NEWER_HELP
    ))
}

/// The first file the export would fill with defaults because it could not be read at start, if
/// any (#909 A-199). When the service is up the fans come from it, so `fans.last.toml` is not
/// consulted; otherwise a blocked copy refuses the export too.
fn export_blocker(
    store: &crate::storage::Store,
    stacks_unreadable: bool,
    patterns_unreadable: bool,
    fans_from_file: bool,
) -> Option<&'static str> {
    use canvas_proto::{config, pattern, scene, stack};
    for name in [config::CONFIG_FILE, config::ZONES_FILE, config::EFFECTS_FILE, crate::displays::DISPLAYS_FILE] {
        if store.blocked.contains(name) {
            return Some(name);
        }
    }
    if store.lights_blocked {
        return Some(scene::LIGHTS_FILE);
    }
    if store.scenes_blocked {
        return Some(scene::SCENES_FILE);
    }
    if stacks_unreadable {
        return Some(stack::STACKS_FILE);
    }
    if patterns_unreadable {
        return Some(pattern::PATTERNS_FILE);
    }
    if fans_from_file && store.blocked.contains(crate::storage::FANS_LAST_FILE) {
        return Some(crate::storage::FANS_LAST_FILE);
    }
    None
}

/// The last fan config the daemon pushed, or the default when there is none. A file that exists
/// but could not be read refuses the export instead of exporting defaults (#909 A-199).
async fn last_fans(app: &Arc<App>) -> Result<canvas_proto::config::FansFile, ApiFailure> {
    let home = app.store.read().await.home.clone();
    if let Some(fans) = app.fans_last.read().await.clone() {
        return Ok(fans);
    }
    match crate::storage::load_fans_last(&home) {
        Ok(Some(fans)) => Ok(fans),
        Ok(None) => Ok(canvas_proto::config::FansFile::default()),
        Err(e) => {
            tracing::error!(error = %e, "fans.last.toml could not be read; it is left alone");
            if crate::storage::is_newer_file(&home, crate::storage::FANS_LAST_FILE) {
                return Err(newer_export_refusal(crate::storage::FANS_LAST_FILE));
            }
            Err(ApiFailure::service_unavailable(format!(
                "The saved {} could not be read, so nothing was exported. Restart canvas-rgb, then export again.",
                setting_words(crate::storage::FANS_LAST_FILE)
            )))
        }
    }
}

/// A seam in the config import, for the tests.
///
/// The import stops here, between the end of the draft and the swap of the store, so a test
/// can put a draft PUT in that gap and see what the import does with it (#94).
///
/// The daemon never sets one: [`crate::state::App::set_import_seam`] is how a test does.
#[derive(Clone, Default)]
pub struct ImportSeam {
    /// The import is at the seam.
    reached: Arc<tokio::sync::Notify>,
    /// The test lets the import go on.
    go: Arc<tokio::sync::Notify>,
}

impl ImportSeam {
    /// A seam nobody watches yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Says the import is at the seam.
    pub fn reached(&self) {
        self.reached.notify_one();
    }

    /// Waits until the import is at the seam.
    pub async fn wait_until_reached(&self) {
        self.reached.notified().await;
    }

    /// Lets the import go on.
    pub fn go(&self) {
        self.go.notify_one();
    }

    /// Waits until the test lets the import go on.
    pub async fn wait_for_go(&self) {
        self.go.notified().await;
    }
}

/// Whether a file that did not parse is still a backup: every one carries both names.
fn names_a_backup(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .is_ok_and(|v| v.get("schema_version").is_some() && v.get("exported_at").is_some())
}

/// `POST /api/v1/config/import`.
///
/// Validates the bundle and refuses fan values below the floors with 422. The bundle's fans go to
/// the fan service once the import's own files are in place (#862); the answer says whether the
/// service has them, and a service that is down or refuses them does not fail the import.
pub async fn config_import(
    State(app): State<Arc<App>>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> ApiResult<Json<ConfigImported>> {
    // The body is read as bytes, so an oversized backup is answered with the API's own error
    // shape and not axum's plain text.
    let bytes = crate::api::limited_body(body, crate::paths::MAX_BUNDLE_BYTES as usize)?;
    let bundle: ExportBundle = serde_json::from_slice(&bytes).map_err(|e| {
        let (message, hint) = if names_a_backup(&bytes) {
            (
                "This canvas-rgb backup is damaged, or a newer version of canvas-rgb wrote it.",
                "Update canvas-rgb or choose another backup, then try again.",
            )
        } else {
            (
                "This file is not a canvas-rgb backup.",
                "Choose a backup file exported from canvas-rgb, then try again.",
            )
        };
        ApiFailure::validation(message).with_hint(hint).logged(e)
    })?;
    // The whole import runs on a task of its own, so a client that goes away while the files
    // are written cannot stop the files from being taken into memory and applied.
    crate::unit::on_its_own("the config import", import_config(app, bundle)).await
}

/// The import itself, on its own task: validation, the files, memory, and the lights.
async fn import_config(app: Arc<App>, mut bundle: ExportBundle) -> ApiResult<Json<ConfigImported>> {
    // Issue #912: an export a 0.24.0 build wrote can carry a curve temperature a save would
    // refuse; the import repairs it (the same pure repair the service runs at load) before it
    // validates, writes or sends the fans to the service, so the backup still imports.
    bundle.fans = crate::storage::repaired_fans_file(&bundle.fans);
    // Issue #130: the hot limits are validated against the rated maxima from the
    // last fans status when it is known (as `put_fan_hot` does); without a status
    // the fallbacks apply and the service validates again on receipt.
    let status = app.fans.read().await.clone();
    let rated_of = |kind: HotKind| {
        status
            .as_ref()
            .and_then(|s| s.hot.iter().find(|h| h.kind == kind).and_then(|h| h.rated_max_c))
    };
    let (rated_cpu, rated_gpu) = (rated_of(HotKind::Cpu), rated_of(HotKind::Gpu));
    // The machines's current devices, so a bundle with scenes and no lights rebuilds its lights
    // (and so a 0.13 bundle's layouts are migrated with this machine's zones: a matrix zone is a
    // Grid here, not a Strip).
    let devices = app.devices.read().await.clone();
    crate::storage::validate_bundle_rated(&bundle, &devices, rated_cpu, rated_gpu)
        .map_err(|e| ApiFailure::validation(e.to_string()))?;

    // The stacks in the bundle go through the rules a PUT does (D95.1.2). A bundle from before
    // stacks has none, and importing it replaces the saved stacks with none, as it does the
    // display configs.
    let known = crate::stacks::KnownEffects::from_user(&app.user_effects);
    let mut stacks: Vec<canvas_proto::stack::Stack> = Vec::new();
    for stack in &bundle.stacks {
        // Canonicalised as a save does, then checked as a load does (#256): a mask whose effect
        // does not resolve is kept, and the layer draws unmasked, instead of refusing the config.
        let mut stack = stack.clone();
        crate::stacks::canonicalise_and_validate_for_import(&mut stack, &known, &stacks)
            .map_err(ApiFailure::validation)?;
        stacks.push(stack);
    }

    // The patterns in the bundle keep the rules a PUT does: each one is checked, and two
    // patterns of the bundle may not share a name, ignoring case, exactly as a save refuses.
    let mut patterns: Vec<canvas_proto::pattern::Pattern> = Vec::new();
    for pattern in &bundle.patterns {
        canvas_proto::pattern::validate_pattern(pattern)
            .map_err(|error| ApiFailure::validation(format!("{}: {error}", pattern.id)))?;
        if patterns
            .iter()
            .any(|saved| saved.name().eq_ignore_ascii_case(pattern.name()))
        {
            return Err(ApiFailure::validation(format!(
                "{:?} is the name of two patterns in the bundle, ignoring case",
                pattern.name()
            )));
        }
        patterns.push(pattern.clone());
    }

    // The import saves over the stacks and patterns that are already there, so each one's `rev`
    // goes up (#473): a window that read the old document is refused on its next save instead of
    // putting the old one back over the import. A document new to this machine keeps the bundle's.
    let old_stacks = app.stacks.all();
    for stack in &mut stacks {
        let now = old_stacks.iter().find(|old| old.id == stack.id).map(|old| old.rev);
        stack.rev = crate::storage::bumped_rev(now, stack.rev);
    }
    let old_patterns = app.patterns.all();
    for pattern in &mut patterns {
        let now = old_patterns.iter().find(|old| old.id == pattern.id).map(|old| old.rev);
        pattern.rev = crate::storage::bumped_rev(now, pattern.rev);
    }

    // The fans the service holds go into the snapshot the import takes (#862). With no copy of them
    // there is no way back, so the service's fans are then left alone.
    let fans_kept = if crate::storage::carries_fan_settings(&bundle.fans) {
        crate::api::fans::keep_service_fans(&app).await.map_err(|e| e.message.trim_end_matches('.').to_string())
    } else {
        Err("the file holds no fan settings, as every export made before 0.23.0 does".to_string())
    };

    let home = app.store.read().await.home.clone();
    // Set when the files were left part imported, or nobody can say how they were left.
    let half = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let half_flag = Arc::clone(&half);
    // The whole import runs on a blocking thread, because every write syncs to disk and the set
    // must not hold a runtime worker (#241).
    let written = {
        let (home, bundle, devices) = (home.clone(), bundle.clone(), devices.clone());
        let (stacks, patterns) = (stacks.clone(), patterns.clone());
        tokio::task::spawn_blocking(move || -> Result<(), ApiFailure> {
            crate::storage::import_bundle_with_saved(
                &home,
                &bundle,
                &devices,
                rated_cpu,
                rated_gpu,
                &stacks,
                &patterns,
            )
            .map_err(|e| match &e {
                // A file this machine cannot read refuses the import (nothing was written),
                // and a scene that cannot be made valid is the bundle's fault: both are the
                // caller's to fix, not an internal failure. A file the import writes that could
                // not be snapshotted is the same blocked-store state, so it is a conflict too.
                crate::storage::ImportError::Blocked(_) => ApiFailure::conflict(e.to_string()),
                crate::storage::ImportError::Snapshot(file) => ApiFailure::conflict(format!(
                    "Nothing was imported: the snapshot taken first could not copy {file}. {}",
                    crate::api::WRITE_NEXT_STEP
                ))
                .logged(&e),
                crate::storage::ImportError::Scenes(_) => ApiFailure::validation(e.to_string()),
                crate::storage::ImportError::Io(io) => {
                    if io.get_ref().is_some_and(|inner| inner.is::<crate::storage::HalfWritten>()) {
                        half_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    ApiFailure::internal(import_stopped(io)).logged(&e)
                }
                _ => ApiFailure::internal(e.to_string()),
            })?;
            Ok(())
        })
        .await
    };
    let written = written.map_err(|e| {
        half.store(true, std::sync::atomic::Ordering::SeqCst);
        ApiFailure::internal("The import stopped part way. Restart canvas-rgb, then import the file again.")
            .logged(e)
    });
    if let Err(failure) = written.and_then(|result| result) {
        // Some files hold the imported values now: memory and the lights take them, so a later
        // save does not write the old values back over them (#473).
        if half.load(std::sync::atomic::Ordering::SeqCst) {
            // The person hears that the import is half done, whether or not the files read back.
            if let Err(e) = take_the_files(&app, &home, &known).await {
                tracing::warn!(error = %e.message, "a half-done import's files could not be read back");
            }
            crate::api::fans::reload_fans_copy(&app).await;
            if !app.quitting() {
                crate::api::fans::spawn_boot_color_sync(&app);
            }
        }
        return Err(failure);
    }

    take_the_files(&app, &home, &known).await?;

    // Last, with everything else in place: the fans go to the service that owns them (#862).
    let restored = match fans_kept {
        Ok(()) => crate::api::fans::restore_fans(&app, &bundle.fans).await.map_err(|e| e.message.trim_end_matches('.').to_string()),
        Err(reason) => {
            crate::api::fans::reload_fans_copy(&app).await;
            Err(reason)
        }
    };
    let fans = match restored {
        Ok(()) => ImportedFans { restored: true, reason: None },
        Err(reason) => {
            tracing::warn!(%reason, "the config import left the fan service's profiles as they were");
            ImportedFans { restored: false, reason: Some(reason) }
        }
    };

    // The imported settings carry a boot colour of their own (#847): sync it to the service
    // on its own task, as a settings save does. The store is swapped by now, so the sync
    // reads the imported setting, not the bundle's fans copy.
    if !app.quitting() {
        crate::api::fans::spawn_boot_color_sync(&app);
    }

    tracing::info!(fans_restored = fans.restored, "the config was imported");
    Ok(Json(ConfigImported { ok: true, fans }))
}

/// Puts what the store's files hold into memory and on the lights, after an import wrote them.
async fn take_the_files(
    app: &Arc<App>,
    home: &std::path::Path,
    known: &crate::stacks::KnownEffects,
) -> ApiResult<()> {
    // Before the gate below: OpenRGB can take many seconds to answer, and every scene change waits
    // for that gate.
    take_the_header_sizes(app, home).await;

    // A draft on the lights holds the layout's effect from before the import as its prior,
    // and the import brings a layout of its own. The draft ends here, before the store is
    // swapped: its prior effect goes back on the lights the normal way (the layout in
    // force now still names it), and the draft's slot, lease and epoch are gone, so the
    // draft cannot end later and put the pre-import effect back over the imported one
    // (#94).
    //
    // The draft gate is held from here across the swap of the store and the layout that
    // goes with it. A PUT that starts in the gap between the end of the draft and the swap
    // would read its prior from the store that is about to go, and its later restore would
    // put the pre-import effect back over the imported one (#94). Holding the gate makes
    // the end of the draft, the swap and the layout one step: the PUT waits for the import
    // and reads the layout the import brought in.
    //
    // The order is the gate, then the store, the order `put` uses (the gate, then
    // `store.read()`), so nothing inverts.
    {
        let _gate = app.draft.gate().lock().await;
        let ended = crate::draft::stop_locked(app, None).await;
        if ended.ended.is_some() {
            tracing::info!("the config import ended the draft on the lights");
        }

        // The seam: the import waits here, between the end of the draft and the swap of the
        // store, so a test can put a draft PUT in that gap (#94).
        if let Some(seam) = app.import_seam() {
            seam.reached();
            seam.wait_for_go().await;
        }

        // Reload the store from disk and apply it.
        let reload_from = home.to_path_buf();
        let loaded = tokio::task::spawn_blocking(move || crate::storage::Store::load_from(&reload_from))
            .await
            .map_err(|e| {
                ApiFailure::internal(
                    "The files were imported, but canvas-rgb could not read them back. Restart \
                     canvas-rgb to use them.",
                )
                .logged(e)
            })?;
        crate::store_io::store_edit(app, |guard| *guard = loaded).await;
        // The stacks are read again from the file the import wrote, so the library shows them at
        // once and the next frame resolves them against the new layout.
        app.stacks.reload_with(known);
        // The patterns too: the file the import wrote is what every group builds from now.
        app.patterns.reload();
        // The display task reads the saved configs on its next pass; wake it so it does not wait.
        app.displays.changed();
        // A unit running at quit still puts the files into memory; it lights nothing more.
        if app.quitting() {
            return Ok(());
        }
        // The import keeps this machine's audio-source pick (B1): the daemon
        // matches the kept-on-disk pick, like a restart does.
        let audio_source = app.store.read().await.config.audio_source.clone();
        app.inputs.set_requested(audio_source);
        let settings = app.store.read().await.config.settings.clone();
        let (power, brightness) = if crate::scenes::safe_mode(app) {
            app.raise_safe_output(&settings)
        } else {
            (settings.power, settings.brightness)
        };
        app.engine.set_fps(settings.fps);
        app.engine.set_brightness(brightness);
        app.engine.set_warmth(settings.warmth);
        if !settings.black_on_lock {
            crate::api::output::release_screen_holds(app, power);
        }
        crate::api::output::follow_power(app, power);
        let balances = crate::api::devices::white_balance_map(&app.store.read().await.config);
        app.engine.set_white_balance(balances);
        app.stacks.set_fps(settings.fps);
        // The scene goes on again (Scenes, 0.14.0): the import brought a store of its own, and
        // the active scene is what plays now.
        crate::scenes::apply_active_ungated(app, false).await;
    }
    Ok(())
}

/// Makes the imported header sizes the live map, which the supervisor applies and a later resize
/// saves from, and gives them to the devices now, not at the next start.
async fn take_the_header_sizes(app: &Arc<App>, home: &std::path::Path) {
    let home = home.to_path_buf();
    let loaded = tokio::task::spawn_blocking(move || crate::storage::Store::load_from(&home).zones.sizes).await;
    // A failure here is told by the caller, which reads the same files next.
    let Ok(zones) = loaded else { return };
    *app.zones.write().await = zones.clone();
    if app.quitting() || zones.is_empty() {
        return;
    }
    let holds = app.zone_holds.read().await.clone();
    let apply = crate::openrgb_supervisor::effective_sizes(&zones, &holds);
    // One re-read, bounded: waiting for the adapter lock is at most the supervisor's rescan budget
    // (5 s), and a stalled OpenRGB reply fails at the adapter's own 5 s reply timeout. A busy link
    // leaves the imported sizes to the next refresh.
    let locked = tokio::time::timeout(crate::openrgb_supervisor::RESCAN_BUDGET, app.adapter.lock()).await;
    match locked {
        Ok(mut adapter) => match crate::openrgb_supervisor::refresh_devices(adapter.as_mut(), &apply).await {
            Ok(list) => *app.devices.write().await = list,
            Err(e) => tracing::warn!(error = %e, "could not re-read the devices after the config import"),
        },
        Err(_) => tracing::warn!(
            "the adapter was busy after the config import; the imported sizes apply on the next refresh"
        ),
    }
}

/// The output state after an import, for the CLI.
pub fn output_state(settings: &Settings) -> OutputState {
    OutputState { power: settings.power, brightness: settings.brightness, warmth: settings.warmth }
}

/// A default config, for the tests.
pub fn default_config() -> ConfigFile {
    ConfigFile::default()
}
