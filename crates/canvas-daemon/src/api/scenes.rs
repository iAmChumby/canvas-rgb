//! The scenes routes (Scenes plan, Task 6): list, create, replace, delete, set, one group's
//! values and brightness, and the lights flash.
//!
//! Every route that changes a scene takes the scene order first ([`crate::scenes::SceneLock`]) and
//! holds it from reading the revision to handing the engine the result, so two windows never
//! interleave (Review Focus 4). A scene is saved before the engine hears of it, and a save that
//! fails puts the old scene back.

use axum::extract::{Path, State};
use axum::response::IntoResponse;
use axum::Json;
use crate::api::ObjectJson;
use canvas_proto::api::{
    FlashRequest, GroupBrightnessPut, GroupMove, GroupMoved, NewGroup, SceneActivePut, SceneCreate,
    SceneDryRun, ScenePut, ScenesResponse, ScenesWrite,
};
use canvas_proto::props::Props;
use canvas_proto::scene::{
    Group, Plays, Scene, GROUP_BRIGHTNESS_MAX, SCENE_NAME_MAX,
};
use canvas_proto::stack::STACK_ID_PREFIX;
use std::sync::Arc;

use crate::api::{ApiFailure, ApiResult};
use crate::scene_move;
use crate::scenes::{self, fresh_id, slug, SceneLock};
use crate::state::App;

/// The id no scene may take: `PUT /scenes/active` sets the active scene, so a scene with that id
/// could never be reached by `PUT /scenes/{id}`.
const RESERVED_SCENE_ID: &str = "active";

/// Merges a saved group's kept fields into the group the body carries (#913): a field
/// the body left out comes back from the saved group of the same id; a field the body
/// carries — echoed, copied or new — stays as the body sent it, and a group with no
/// saved match (deleted then sent back, duplicated under a new id) is kept whole.
/// Never refuses.
fn merge_missing_group_fields(scene: &mut Scene, saved: &Scene) {
    for group in &mut scene.groups {
        if let Some(old) = saved.groups.iter().find(|candidate| candidate.id == group.id) {
            for (key, value) in &old.extra {
                group.extra.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
    }
}

/// The most lights one flash request may name. A house has tens of lights; a list past this is a
/// mistake (or an attack on the lookup below), so it is refused before any light is looked up.
pub const FLASH_LIGHTS_MAX: usize = 256;

/// A seam in a scene PUT, for the tests (#497).
///
/// The PUT stops here, after it has validated the new scene against the lights and before it
/// writes, so a test can put a light delete in that gap and see which one wins. The daemon never
/// sets one: [`crate::state::App::set_scene_put_seam`] is how a test does.
#[derive(Clone, Default)]
pub struct ScenePutSeam {
    /// The PUT is at the seam.
    reached: Arc<tokio::sync::Notify>,
    /// The test lets the PUT go on.
    go: Arc<tokio::sync::Notify>,
}

impl ScenePutSeam {
    /// A seam nobody watches yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Says the PUT is at the seam.
    pub fn reached(&self) {
        self.reached.notify_one();
    }

    /// Waits until the PUT is at the seam.
    pub async fn wait_until_reached(&self) {
        self.reached.notified().await;
    }

    /// Lets the PUT go on.
    pub fn go(&self) {
        self.go.notify_one();
    }

    /// Waits until the test lets the PUT go on.
    pub async fn wait_for_go(&self) {
        self.go.notified().await;
    }
}

/// A route's failure: the API's usual error, or a `409` that carries what is stale as it is now.
pub enum SceneFailure {
    Api(ApiFailure),
    /// A scene's `rev` is stale. `which` is `"from"` or `"to"` for a group move, and absent for a
    /// whole-scene write; `scene` is the scene as it is now.
    Conflict { which: Option<&'static str>, scene: Box<Scene> },
    /// The scene order is stale; the body carries the order as it is now.
    OrderConflict(Vec<String>),
}

impl From<ApiFailure> for SceneFailure {
    fn from(failure: ApiFailure) -> Self {
        Self::Api(failure)
    }
}

impl IntoResponse for SceneFailure {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Api(failure) => failure.into_response(),
            Self::Conflict { which, scene } => {
                let mut body = serde_json::json!({
                    "error": canvas_proto::api::error_codes::CONFLICT,
                    "message": "this scene was changed in another window; its current state is in `scene`",
                    "scene": scene,
                });
                if let Some(which) = which {
                    body["which"] = serde_json::json!(which);
                }
                (axum::http::StatusCode::CONFLICT, Json(body)).into_response()
            }
            Self::OrderConflict(order) => (
                axum::http::StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "error": canvas_proto::api::error_codes::CONFLICT,
                    "message": "the scenes were put in another order in another window; the current order is in `order`",
                    "order": order,
                })),
            )
                .into_response(),
        }
    }
}

/// Why a scene could not be saved: the file waits or is blocked (the owner's to fix, a 503), or
/// the disk refused (a 500).
fn save_failure(store: &crate::storage::Store, error: std::io::Error) -> ApiFailure {
    let newer = [canvas_proto::scene::SCENES_FILE, canvas_proto::scene::LIGHTS_FILE]
        .iter()
        .any(|name| crate::storage::newer_at_load(&store.home, name));
    if newer {
        ApiFailure::service_unavailable(format!(
            "The scenes cannot be saved, because a newer canvas-rgb saved them. {}",
            crate::storage::NEWER_HELP
        ))
        .logged(error)
    } else if store.scenes_pending.is_some() || store.scenes_blocked || store.lights_blocked {
        ApiFailure::service_unavailable(
            "The scenes cannot be saved yet. canvas-rgb is still waiting for your devices, or could \
             not read its saved files when it started. Check that your devices are listed, or \
             restart canvas-rgb, then try again.",
        )
        .logged(error)
    } else {
        ApiFailure::internal(crate::api::unwritten("save the scenes")).logged(error)
    }
}

/// The whole answer of the list, the set and the delete routes.
///
/// A daemon whose render engine has never answered says so (a 503): an empty group
/// list would say that no group failed, and a group can fail (#241).
async fn response(app: &App) -> ApiResult<ScenesResponse> {
    let (active, scenes, lights) = {
        let store = app.store.read().await;
        (
            scenes::active_scene(&store.scenes).clone(),
            store.scenes.scenes.clone(),
            store.lights.lights.clone(),
        )
    };
    // The store's lock is given back before the groups are asked for: a reader that
    // holds it across that wait blocks every writer, and through them every other
    // reader (#241).
    let group_states = scenes::group_states(app, &active, &lights).await?;
    Ok(ScenesResponse { active: active.id.clone(), scenes, group_states })
}

/// The whole answer of a route that has already written.
///
/// The write landed. The read that follows it may not be possible, and a 503 then says
/// the write failed when it did not (#241). The answer is the state the daemon knows:
/// the engine's last answer when there is one, and the scene's own groups when there
/// is not.
async fn response_after_write(app: &App) -> ScenesResponse {
    let (active, scenes, lights) = {
        let store = app.store.read().await;
        (
            scenes::active_scene(&store.scenes).clone(),
            store.scenes.scenes.clone(),
            store.lights.lights.clone(),
        )
    };
    // The store's lock is given back before the groups are asked for, as in `response`.
    let group_states = scenes::group_states_known(app, &active, &lights).await;
    ScenesResponse { active: active.id.clone(), scenes, group_states }
}

/// Replaces the scene with `new`'s id and saves. On a failed save the old scene is back and the
/// error says why. Returns the scene it replaced.
pub(crate) async fn replace_saved(app: &Arc<App>, new: Scene) -> ApiResult<Scene> {
    let id = new.id.clone();
    crate::store_io::store_save_rolled(
        app,
        move |store| {
            let Some(slot) = store.scenes.scenes.iter().position(|s| s.id == id) else {
                return Err(ApiFailure::not_found(format!("no scene with the id {id}")));
            };
            let old = std::mem::replace(&mut store.scenes.scenes[slot], new);
            Ok((old, slot))
        },
        |store| store.save_scenes(),
        |slot, store, e, old| {
            store.scenes.scenes[slot] = old.clone();
            save_failure(store, e)
        },
    )
    .await
}

/// Replaces every scene in `new` (by id) and saves the whole file ONCE. On a failed save every
/// replaced scene is back as it was and the error says why; the file on disk is never half
/// written (`write_json` writes a temp file and renames it). Returns the scenes it replaced, in
/// the order of `new`.
pub(crate) async fn replace_all_saved(app: &Arc<App>, new: Vec<Scene>) -> ApiResult<Vec<Scene>> {
    crate::store_io::store_save_rolled(
        app,
        move |store| {
            let mut slots = Vec::with_capacity(new.len());
            for scene in &new {
                let Some(slot) = store.scenes.scenes.iter().position(|s| s.id == scene.id) else {
                    return Err(ApiFailure::not_found(format!("no scene with the id {}", scene.id)));
                };
                slots.push(slot);
            }
            let mut old = Vec::with_capacity(new.len());
            for (slot, scene) in slots.iter().zip(new) {
                old.push(std::mem::replace(&mut store.scenes.scenes[*slot], scene));
            }
            Ok((old, slots))
        },
        |store| store.save_scenes(),
        |slots, store, e, old| {
            for (slot, was) in slots.iter().zip(old) {
                store.scenes.scenes[*slot] = was.clone();
            }
            save_failure(store, e)
        },
    )
    .await
}

/// A copy of the scene with this id, if there is one.
async fn find_scene(app: &App, id: &str) -> ApiResult<Scene> {
    app.store
        .read()
        .await
        .scenes
        .scenes
        .iter()
        .find(|s| s.id == id)
        .cloned()
        .ok_or_else(|| ApiFailure::not_found(format!("no scene with the id {id}")))
}

async fn is_active(app: &App, id: &str) -> bool {
    scenes::active_scene(&app.store.read().await.scenes).id == id
}

/// `GET /api/v1/scenes`.
pub async fn list_scenes(State(app): State<Arc<App>>) -> ApiResult<Json<ScenesResponse>> {
    Ok(Json(response(&app).await?))
}

/// What `POST /api/v1/scenes` and `PUT /api/v1/scenes/{id}` answer: the scene a write saved, or,
/// for a dry run, the scene it would save with `saved: false` (#377). A real write answers the
/// `Scene` it always answered, so the editor's call is unchanged.
pub enum SceneAnswer {
    Saved(Scene),
    DryRun(SceneDryRun),
}

impl IntoResponse for SceneAnswer {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Saved(scene) => Json(scene).into_response(),
            Self::DryRun(probe) => Json(probe).into_response(),
        }
    }
}

/// The groups a create asked for, in its order. Each id is minted from the group's name with
/// [`fresh_id`], against every group id of every scene, exactly as the copy path mints them; a
/// name a group of the same request already took mints `-2`, `-3` and so on. A group carries the
/// shape it was asked for (#504), so a ring or a line is made in the one request.
fn asked_groups(scenes: &[Scene], asked: &[NewGroup]) -> Vec<Group> {
    let mut used: Vec<String> =
        scenes.iter().flat_map(|s| s.groups.iter().map(|g| g.id.clone())).collect();
    let mut groups = Vec::with_capacity(asked.len());
    for group in asked {
        let id = fresh_id(&slug(&group.name), used.iter().map(String::as_str));
        used.push(id.clone());
        groups.push(Group {
            id,
            name: group.name.clone(),
            members: group.members.clone(),
            plays: group.plays.clone(),
            mode: group.mode,
            brightness: group.brightness,
            sequence: group.sequence,
            extra: Default::default(),
        });
    }
    groups
}

/// `POST /api/v1/scenes`.
///
/// With `groups` (#377) the new scene holds exactly those groups, each id minted from its name,
/// and it then passes every check [`put_scene`] runs, in its order — [`scenes::check_saveable`]
/// (the spine's `validate_scene`, the names, the HTML limit) and then [`fit_group_props`] — before
/// ONE save; a failed save pops the scene, so the store is as it was. With `dry_run` the checks
/// run (those of `groups`, when it has them) and nothing is written: the answer is the scene it would save. A scene made this way is
/// never made active and the engine is not told, as before. Without `groups` the route is what it
/// was, byte for byte, except that a dry run saves nothing.
pub async fn create_scene(
    State(app): State<Arc<App>>,
    ObjectJson(request): ObjectJson<SceneCreate>,
) -> ApiResult<SceneAnswer> {
    let SceneCreate { name, copy_of, groups: asked, dry_run } = request;
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(ApiFailure::validation("a scene needs a name"));
    }
    if name.chars().count() > SCENE_NAME_MAX {
        return Err(ApiFailure::validation(format!("a scene's name is at most {SCENE_NAME_MAX} characters")));
    }
    if asked.is_some() && copy_of.is_some() {
        return Err(ApiFailure::validation(
            "A scene takes either a copy of another scene or its own groups, not both.",
        ));
    }
    let _lock = app.scene.lock().await;
    let store = app.store.read().await;
    let mut taken: Vec<&str> = store.scenes.scenes.iter().map(|s| s.id.as_str()).collect();
    taken.push(RESERVED_SCENE_ID);
    let id = fresh_id(&slug(&name), taken);
    // A copy carries the source scene's kept fields (#913), as the store's own copy does.
    let mut copied_extra = serde_json::Map::new();
    let groups = match (copy_of.as_deref(), asked.as_deref()) {
        (Some(source), _) => {
            let source = store
                .scenes
                .scenes
                .iter()
                .find(|s| s.id == source)
                .ok_or_else(|| ApiFailure::not_found(format!("no scene with the id {source}")))?;
            copied_extra = source.extra.clone();
            // Fresh group ids: none of them is a group id any scene has.
            let mut used: Vec<String> =
                store.scenes.scenes.iter().flat_map(|s| s.groups.iter().map(|g| g.id.clone())).collect();
            let mut copied = Vec::with_capacity(source.groups.len());
            for group in &source.groups {
                let fresh = fresh_id(&slug(&group.name), used.iter().map(String::as_str));
                used.push(fresh.clone());
                copied.push(Group { id: fresh, ..group.clone() });
            }
            copied
        }
        (None, Some(asked)) => asked_groups(&store.scenes.scenes, asked),
        (None, None) => scenes::everything_group(&store.lights.lights)
            .map(|g| Group { plays: Plays::Off, ..g })
            .into_iter()
            .collect(),
    };
    let mut scene = Scene { id, name, rev: 1, groups, extra: copied_extra };
    if asked.is_some() {
        scenes::check_saveable(&app, &scene, &store.lights.lights)?;
        fit_group_props(&app, &mut scene)?;
    }
    if dry_run {
        // A dry run refuses what the save would refuse: a scenes file that waits or is blocked.
        if let Err(e) = store.scenes_writable() {
            return Err(save_failure(&store, e));
        }
        return Ok(SceneAnswer::DryRun(SceneDryRun { saved: false, scene }));
    }
    drop(store);
    let saved = scene.clone();
    crate::store_io::store_save_rolled(
        &app,
        |store| {
            store.scenes.scenes.push(saved);
            Ok(((), ()))
        },
        |store| store.save_scenes(),
        |_, store, e, _| {
            store.scenes.scenes.pop();
            save_failure(store, e)
        },
    )
    .await?;
    Ok(SceneAnswer::Saved(scene))
}

/// `PUT /api/v1/scenes/{id}`.
///
/// With `dry_run` every check runs, the rev is the one it would be saved at, and nothing is
/// written and no engine told: the answer is the scene it would save, with `saved: false`. A
/// stale `expected_rev` is still a `409` in a dry run (#377).
pub async fn put_scene(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
    ObjectJson(put): ObjectJson<ScenePut>,
) -> Result<SceneAnswer, SceneFailure> {
    let ScenePut { scene, expected_rev, dry_run } = put;
    let lock = app.scene.lock().await;
    let old = find_scene(&app, &id).await?;
    if scene.id != id {
        return Err(ApiFailure::validation("the scene's id must be the id in the path").into());
    }
    if old.rev != expected_rev {
        return Err(SceneFailure::Conflict { which: None, scene: Box::new(old) });
    }
    // The scene was echoed whole from a GET: a field the saved scene holds in `extra`
    // takes the saved value, and any other unknown field is refused by name.
    let mut scene = scene;
    crate::api::reconcile_saved_extra(&mut scene.extra, &old.extra, "scene")?;
    merge_missing_group_fields(&mut scene, &old);
    let mut new = scene;
    new.rev = old.rev + 1;
    for (key, value) in &old.extra {
        new.extra.entry(key.clone()).or_insert_with(|| value.clone());
    }
    {
        let store = app.store.read().await;
        scenes::check_saveable(&app, &new, &store.lights.lights)?;
    }
    fit_group_props(&app, &mut new)?;
    if dry_run {
        // A dry run refuses what the save would refuse: a scenes file that waits or is blocked.
        let store = app.store.read().await;
        if let Err(e) = store.scenes_writable() {
            return Err(save_failure(&store, e).into());
        }
        return Ok(SceneAnswer::DryRun(SceneDryRun { saved: false, scene: new }));
    }
    // A test can park the PUT here, between validation and the write (#497). No seam is set in
    // the daemon, so this is a no-op in production.
    if let Some(seam) = app.scene_put_seam() {
        seam.reached();
        seam.wait_for_go().await;
    }
    // From the save on, the unit owns the scene order and finishes even if the client goes away.
    let app_for_unit = Arc::clone(&app);
    crate::unit::on_its_own("saving the scene", async move {
        replace_saved(&app_for_unit, new.clone()).await?;
        if is_active(&app_for_unit, &id).await {
            let replace = crate::draft::hold_for_replace(&app_for_unit).await;
            if replace.ended_takeover() {
                // Something held the lights: the whole scene goes on again, so the group the
                // takeover was on plays the scene's effect and not the takeover's.
                replace.end_takeover(&app_for_unit, true).await;
            } else {
                scenes::apply_group_change(&app_for_unit, &lock, &old, &new).await;
            }
        }
        Ok(SceneAnswer::Saved(new))
    })
    .await
}

/// What the engine is told after the active scene changed from `old` to `new`: the same tail as
/// [`put_scene`]. A takeover that held the lights ends and the whole scene goes on again; else
/// the engine follows the change (a group added or removed rebuilds the scene's effects, as any
/// change of its shape does).
async fn tell_engine(app: &Arc<App>, lock: &SceneLock, old: &Scene, new: &Scene) {
    let replace = crate::draft::hold_for_replace(app).await;
    if replace.ended_takeover() {
        replace.end_takeover(app, true).await;
    } else {
        scenes::apply_group_change(app, lock, old, new).await;
    }
}

/// `POST /api/v1/scenes/{id}/groups/{group}/move` (#368).
///
/// Moves or copies one group to another scene. Both scenes land or neither: every check runs
/// before anything is written, then ONE save writes the lot ([`replace_all_saved`]). The engine
/// hears of it once, after the write, and only when the active scene is one of the two.
pub async fn move_group(
    State(app): State<Arc<App>>,
    Path((id, group)): Path<(String, String)>,
    ObjectJson(request): ObjectJson<GroupMove>,
) -> Result<Json<GroupMoved>, SceneFailure> {
    crate::unit::on_its_own("moving the group", async move {
        let lock = app.scene.lock().await;
        let from = find_scene(&app, &id).await?;
        let to = find_scene(&app, &request.to).await?;
        if from.id == to.id {
            return Err(ApiFailure::validation("A group goes to another scene.").into());
        }
        if from.rev != request.expected_rev_from {
            return Err(SceneFailure::Conflict { which: Some("from"), scene: Box::new(from) });
        }
        if to.rev != request.expected_rev_to {
            return Err(SceneFailure::Conflict { which: Some("to"), scene: Box::new(to) });
        }
        let plan = scene_move::plan_move(&from, &to, &group, request.copy).map_err(|e| match e {
            scene_move::MoveError::SameScene => ApiFailure::validation("A group goes to another scene."),
            scene_move::MoveError::NoGroup(group) => {
                ApiFailure::not_found(format!("scene {} has no group {group}", from.id))
            }
        })?;
        // Every scene that would be written passes the one door every write path uses.
        {
            let store = app.store.read().await;
            if plan.from_changed {
                scenes::check_saveable(&app, &plan.from, &store.lights.lights)?;
            }
            scenes::check_saveable(&app, &plan.to, &store.lights.lights)?;
        }
        let answer = |saved: bool| GroupMoved {
            group_id: plan.group_id.clone(),
            saved,
            scenes: vec![plan.from.clone(), plan.to.clone()],
            before: vec![from.clone(), to.clone()],
            taken: plan.taken.clone(),
            emptied: plan.emptied.clone(),
        };
        if request.dry_run {
            return Ok(Json(answer(false)));
        }
        let mut written = vec![plan.to.clone()];
        if plan.from_changed {
            written.insert(0, plan.from.clone());
        }
        replace_all_saved(&app, written).await?;
        let active = scenes::active_scene(&app.store.read().await.scenes).id.clone();
        if active == from.id && plan.from_changed {
            tell_engine(&app, &lock, &from, &plan.from).await;
        } else if active == to.id {
            tell_engine(&app, &lock, &to, &plan.to).await;
        }
        Ok(Json(answer(true)))
    })
    .await
}

/// `PUT /api/v1/scenes` (#368 undo and redo, #371 scene order).
///
/// Writes several whole scenes and/or the order of the scene bar in ONE save, all or nothing.
/// Checked in this order, before anything is written: a repeated or unknown scene id and an order
/// that is not a permutation are a 422; every `expected_rev` and the `expected_order` are a 409
/// when stale (the body names the scene, or carries the order); each scene then passes
/// [`scenes::check_saveable`] and the props fit. A written scene lands at `rev` = current + 1. The
/// same order as now, with no scenes, is a 200 with no write.
pub async fn put_scenes(
    State(app): State<Arc<App>>,
    Json(body): Json<serde_json::Value>,
) -> Result<Json<ScenesResponse>, SceneFailure> {
    // Read as a value so an unknown field is refused by name in the API's own shape
    // (#913 A-256), not axum's plain text; an array body is refused here too, so the
    // all-default `ScenesWrite` can never read `[]` as an empty write.
    crate::api::strict_object_keys(&body, "scenes write", &["scenes", "order", "expected_order"])?;
    let write: ScenesWrite = serde_json::from_value(body)
        .map_err(|e| ApiFailure::validation(format!("the scenes write does not parse: {e}")))?;
    crate::unit::on_its_own("saving the scenes", async move {
        let lock = app.scene.lock().await;
        let (current, ids): (Vec<Scene>, Vec<String>) = {
            let store = app.store.read().await;
            (store.scenes.scenes.clone(), store.scenes.scenes.iter().map(|s| s.id.clone()).collect())
        };

        // Shape first: ids that name a scene, each once; an order that names every scene once.
        let mut seen = std::collections::HashSet::new();
        for item in &write.scenes {
            let id = item.scene.id.as_str();
            if !ids.iter().any(|known| known == id) {
                return Err(ApiFailure::validation(format!("there is no scene with the id {id}")).into());
            }
            if !seen.insert(id) {
                return Err(ApiFailure::validation(format!("the scene {id} is named twice")).into());
            }
        }
        if let Some(order) = &write.order {
            let mut sorted_new: Vec<&String> = order.iter().collect();
            let mut sorted_now: Vec<&String> = ids.iter().collect();
            sorted_new.sort();
            sorted_now.sort();
            if sorted_new != sorted_now {
                return Err(ApiFailure::validation("The order must name every scene once.").into());
            }
        }

        // Then every revision and the order, before any write.
        for item in &write.scenes {
            let now = current.iter().find(|s| s.id == item.scene.id).expect("checked above");
            if now.rev != item.expected_rev {
                return Err(SceneFailure::Conflict { which: None, scene: Box::new(now.clone()) });
            }
        }
        if let Some(expected) = &write.expected_order {
            if *expected != ids {
                return Err(SceneFailure::OrderConflict(ids));
            }
        }

        // Each scene is saveable as it will be written.
        let mut planned: Vec<(Scene, Scene)> = Vec::with_capacity(write.scenes.len());
        {
            let store = app.store.read().await;
            for item in write.scenes {
                let old = current.iter().find(|s| s.id == item.scene.id).expect("checked above").clone();
                let mut new = item.scene;
                // Echoed whole from a GET: saved `extra` values win, typos are refused
                // by name; the merge below adds what the body left out.
                crate::api::reconcile_saved_extra(&mut new.extra, &old.extra, "scene")?;
                merge_missing_group_fields(&mut new, &old);
                new.rev = old.rev + 1;
                for (key, value) in &old.extra {
                    new.extra.entry(key.clone()).or_insert_with(|| value.clone());
                }
                scenes::check_saveable(&app, &new, &store.lights.lights)?;
                fit_group_props(&app, &mut new)?;
                planned.push((old, new));
            }
        }
        let reorder = write.order.filter(|order| *order != ids);
        if planned.is_empty() && reorder.is_none() {
            // Nothing was written, so there is nothing that can have failed: the answer is
            // the state the daemon knows (#241).
            return Ok(Json(response_after_write(&app).await));
        }

        // One save for the lot; a failed save puts everything back.
        let planned_save = planned.clone();
        let reorder_save = reorder.clone();
        crate::store_io::store_save_rolled(
            &app,
            move |store| {
                let before = store.scenes.clone();
                for (_, new) in &planned_save {
                    if let Some(slot) = store.scenes.scenes.iter().position(|s| s.id == new.id) {
                        store.scenes.scenes[slot] = new.clone();
                    }
                }
                if let Some(order) = &reorder_save {
                    let mut sorted = Vec::with_capacity(order.len());
                    for id in order {
                        if let Some(slot) = store.scenes.scenes.iter().position(|s| &s.id == id) {
                            sorted.push(store.scenes.scenes[slot].clone());
                        }
                    }
                    store.scenes.scenes = sorted;
                }
                Ok(((), before))
            },
            |store| store.save_scenes(),
            |before, store, e, _| {
                store.scenes = before;
                save_failure(store, e)
            },
        )
        .await
        .map_err(SceneFailure::from)?;
        let active = scenes::active_scene(&app.store.read().await.scenes).id.clone();
        if let Some((old, new)) = planned.iter().find(|(_, new)| new.id == active) {
            tell_engine(&app, &lock, old, new).await;
        }
        // The write landed: the answer is the state the daemon knows, and not a 503 that
        // says the write failed when it did not (#241).
        Ok(Json(response_after_write(&app).await))
    })
    .await
}

/// The caps and the schema fit a props patch applies, for every group of a whole scene. A stack
/// keeps its namespaced values as they are (its own builder owns them), but they pass the caps.
fn fit_group_props(app: &App, scene: &mut Scene) -> Result<(), ApiFailure> {
    for group in &mut scene.groups {
        let Plays::Effect { effect, props } = &mut group.plays else { continue };
        crate::api::effects::check_props_caps(props)?;
        if effect.starts_with(STACK_ID_PREFIX) {
            continue;
        }
        if let Some(schema) = crate::api::effects::find_schema(&app.user_effects, &app.stacks, &app.patterns, effect) {
            *props = crate::api::effects::fit_props_to_schema(&schema, std::mem::take(props), "the group");
        }
    }
    Ok(())
}

/// `DELETE /api/v1/scenes/{id}`.
pub async fn delete_scene(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult<Json<ScenesResponse>> {
    crate::unit::on_its_own("deleting the scene", async move {
        let lock = app.scene.lock().await;
        let key = id.clone();
        let was_active = crate::store_io::store_save_rolled(
            &app,
            move |store| {
                let Some(slot) = store.scenes.scenes.iter().position(|s| s.id == key) else {
                    return Err(ApiFailure::not_found(format!("no scene with the id {key}")));
                };
                if store.scenes.scenes.len() == 1 {
                    return Err(ApiFailure::conflict("the last scene cannot be deleted"));
                }
                let before = store.scenes.clone();
                let was_active = store.scenes.active == key;
                store.scenes.scenes.remove(slot);
                if was_active {
                    store.scenes.active = store.scenes.scenes[0].id.clone();
                }
                Ok((was_active, before))
            },
            |store| store.save_scenes(),
            |before, store, e, _| {
                store.scenes = before;
                save_failure(store, e)
            },
        )
        .await?;
        // The scene is gone, so the groups it kept an HTML runtime for are named by nothing: the
        // record of the choice (#384) would otherwise outlive it.
        app.scene.set_html_kept(&id, Vec::new());
        if was_active {
            let _replace = crate::draft::hold_for_replace(&app).await;
            scenes::apply_with(&app, &lock, true).await;
        }
        // The write landed: the answer is the state the daemon knows, and not a 503 that
        // says the write failed when it did not (#241).
        Ok(Json(response_after_write(&app).await))
    })
    .await
}

/// `PUT /api/v1/scenes/active`.
///
/// The scene that is set must be able to run: a scene that starts more HTML runtimes than a scene
/// may have is refused, before the lights change.
pub async fn put_active(
    State(app): State<Arc<App>>,
    ObjectJson(request): ObjectJson<SceneActivePut>,
) -> ApiResult<Json<ScenesResponse>> {
    crate::unit::on_its_own("setting the active scene", async move {
        let lock = app.scene.lock().await;
        {
            let store = app.store.read().await;
            let Some(scene) = store.scenes.scenes.iter().find(|s| s.id == request.id) else {
                return Err(ApiFailure::not_found(format!("no scene with the id {}", request.id)));
            };
            // The scene must not start more HTML runtimes than a scene may: it is about to be on the
            // lights.
            scenes::check_html_limit(&app, scene).map_err(ApiFailure::validation)?;
        }
        let active_id = request.id.clone();
        crate::store_io::store_save_rolled(
            &app,
            |store| {
                let before = std::mem::replace(&mut store.scenes.active, active_id);
                Ok(((), before))
            },
            |store| store.save_scenes(),
            |before, store, e, _| {
                store.scenes.active = before;
                save_failure(store, e)
            },
        )
        .await?;
        let _replace = crate::draft::hold_for_replace(&app).await;
        scenes::apply_with(&app, &lock, true).await;
        // The write landed: the answer is the state the daemon knows, and not a 503 that
        // says the write failed when it did not (#241).
        Ok(Json(response_after_write(&app).await))
    })
    .await
}

/// Finds the group index of `group` in `scene`, or a 404.
fn group_index(scene: &Scene, group: &str) -> ApiResult<usize> {
    scene
        .groups
        .iter()
        .position(|g| g.id == group)
        .ok_or_else(|| ApiFailure::not_found(format!("scene {} has no group {group}", scene.id)))
}

/// `PATCH /api/v1/scenes/{id}/groups/{group}/props`.
///
/// The scene order, then the draft gate: the order every route takes. A group a takeover holds
/// keeps the draft; the change is in the scene, and the takeover's restore puts the scene back
/// with the change.
pub async fn patch_group_props(
    State(app): State<Arc<App>>,
    Path((id, group)): Path<(String, String)>,
    ObjectJson(patch): ObjectJson<Props>,
) -> ApiResult<Json<Scene>> {
    crate::api::effects::check_props_caps(&patch)?;
    crate::unit::on_its_own("saving the group's values", async move {
        let lock = app.scene.lock().await;
        let _gate = app.draft.gate().lock().await;
        let old = find_scene(&app, &id).await?;
        let at = group_index(&old, &group)?;
        let Plays::Effect { effect, props: current } = &old.groups[at].plays else {
            return Err(ApiFailure::conflict(format!("group {group} plays nothing; pick an effect first")));
        };
        if effect.starts_with(STACK_ID_PREFIX) {
            return Err(ApiFailure::conflict(format!(
                "{effect} is a stack; change its values in the stack builder, not with this route"
            )));
        }
        let patch = match crate::api::effects::find_schema(&app.user_effects, &app.stacks, &app.patterns, effect) {
            Some(schema) => crate::api::effects::fit_props_to_schema(&schema, patch, "the group"),
            None => patch,
        };
        let mut merged = current.clone();
        merged.extend(patch);
        let mut new = old.clone();
        new.rev = old.rev + 1;
        new.groups[at].plays = Plays::Effect { effect: effect.clone(), props: merged.clone() };
        replace_saved(&app, new.clone()).await?;
        if is_active(&app, &id).await {
            // Through the same path as a whole-scene save, so what the engine runs and what a repeat
            // device list compares against stay one thing.
            scenes::apply_group_change(&app, &lock, &old, &new).await;
        }
        Ok(Json(new))
    })
    .await
}

/// `PUT /api/v1/scenes/{id}/groups/{group}/brightness`.
///
/// The scene order, then the draft gate: the order every route takes. A group a takeover holds
/// keeps the draft; the change is in the scene, and the takeover's restore puts the scene back
/// with the change.
pub async fn put_group_brightness(
    State(app): State<Arc<App>>,
    Path((id, group)): Path<(String, String)>,
    ObjectJson(request): ObjectJson<GroupBrightnessPut>,
) -> ApiResult<Json<Scene>> {
    if request.brightness > GROUP_BRIGHTNESS_MAX {
        return Err(ApiFailure::validation(format!("brightness is 0 to {GROUP_BRIGHTNESS_MAX}")));
    }
    crate::unit::on_its_own("saving the group's brightness", async move {
        let lock = app.scene.lock().await;
        let _gate = app.draft.gate().lock().await;
        let old = find_scene(&app, &id).await?;
        let at = group_index(&old, &group)?;
        let mut new = old.clone();
        new.rev = old.rev + 1;
        new.groups[at].brightness = request.brightness;
        replace_saved(&app, new.clone()).await?;
        if is_active(&app, &id).await {
            scenes::apply_group_change(&app, &lock, &old, &new).await;
        }
        Ok(Json(new))
    })
    .await
}

/// What `POST /effects/{id}/activate` does to the active scene: the groups it names (or every
/// group) play `effect` with `props`. `Ok(None)` when no group changes; a 503 while the scenes are
/// held in memory for the migration. Validates the result; the
/// caller saves it with [`commit_activation`] under the same lock.
pub async fn plan_activation(
    app: &App,
    effect: &str,
    props: &Props,
    groups: Option<&[String]>,
) -> ApiResult<Option<(Scene, Scene)>> {
    let old = {
        let store = app.store.read().await;
        if store.scenes_pending.is_some() {
            // The scenes are only in memory until the first device list; they are written (from
            // the layouts) when it arrives, so a change made now would be lost. Say so rather than
            // answer ok with the lights unchanged.
            tracing::info!("the scenes are not written yet; the effect is not set on a group");
            return Err(ApiFailure::service_unavailable(
                "the scenes are not written yet (the app is still waiting for its devices); try again in a moment",
            ));
        }
        scenes::active_scene(&store.scenes).clone()
    };
    let targets: Vec<usize> = match groups {
        None => (0..old.groups.len()).collect(),
        Some(names) => {
            let mut found = Vec::new();
            for name in names {
                let at = old
                    .groups
                    .iter()
                    .position(|g| g.name.eq_ignore_ascii_case(name) || g.id == *name)
                    .ok_or_else(|| ApiFailure::not_found(format!("scene {} has no group named {name}", old.name)))?;
                if !found.contains(&at) {
                    found.push(at);
                }
            }
            found
        }
    };
    let mut new = old.clone();
    for at in targets {
        new.groups[at].plays = Plays::Effect { effect: effect.to_string(), props: props.clone() };
    }
    if new.groups == old.groups {
        return Ok(None);
    }
    new.rev = old.rev + 1;
    scenes::check_html_limit(app, &new).map_err(ApiFailure::validation)?;
    Ok(Some((old, new)))
}

/// Saves and applies what [`plan_activation`] planned.
///
/// `full` puts the whole scene on again instead of the groups that changed: the caller uses it
/// when something held the lights, so the group it was on plays the scene's effect. The guard
/// does that apply ([`crate::draft::ReplaceGuard::end_takeover`]), and it does the same when
/// the save fails, so a takeover is never left on the lights with nothing owning it.
pub async fn commit_activation(
    app: &Arc<App>,
    lock: &SceneLock,
    planned: (Scene, Scene),
    full: bool,
    replace: &crate::draft::ReplaceGuard<'_>,
) -> ApiResult<()> {
    let (old, new) = planned;
    if let Err(error) = replace_saved(app, new.clone()).await {
        // The save failed: the takeover is still on the lights and nothing owns it. The guard
        // puts the scene back before the error goes out.
        replace.fail(app).await;
        return Err(error);
    }
    if full {
        // The whole scene goes on again: the group the takeover was on plays the scene's
        // effect and not the takeover's.
        replace.end_takeover(app, false).await;
    } else {
        scenes::apply_group_change(app, lock, &old, &new).await;
    }
    Ok(())
}

/// `POST /api/v1/lights/flash`.
///
/// The identify override with several runs: the named lights white at full brightness, every other
/// LED black, under the same watchdog. `stop: true` ends it.
pub async fn flash_lights(
    State(app): State<Arc<App>>,
    ObjectJson(request): ObjectJson<FlashRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    crate::transient::touch(&app);
    if request.stop {
        if app.identify.stop() {
            crate::identify::restore(&app).await;
        }
        return Ok(Json(serde_json::json!({ "ok": true })));
    }
    if request.lights.is_empty() {
        return Err(ApiFailure::validation("name at least one light to flash"));
    }
    if request.lights.len() > FLASH_LIGHTS_MAX {
        return Err(ApiFailure::validation(format!("a flash names at most {FLASH_LIGHTS_MAX} lights")));
    }
    let devices = app.devices.read().await.clone();
    let mut runs = Vec::new();
    {
        let store = app.store.read().await;
        for id in &request.lights {
            let light = store
                .lights
                .lights
                .iter()
                .find(|l| &l.id == id)
                .ok_or_else(|| ApiFailure::not_found(format!("no light with the id {id}")))?;
            // A light of a device that is gone has nothing to flash.
            let Some(device) = devices.iter().find(|d| d.connected && d.id == light.device_id) else {
                continue;
            };
            let Some(zone) = device.zones.iter().find(|z| z.index == light.zone_index) else {
                continue;
            };
            let (start, count) = match &light.leds {
                Some(slice) => {
                    let start = slice.start.min(zone.led_count);
                    (start, slice.count.min(zone.led_count - start))
                }
                None => (0, zone.led_count),
            };
            let run = crate::identify::Run { device: device.id.clone(), zone: zone.index, led: start, count };
            // A light that cannot be lit (a stick ring, an empty zone) is left out: a flash of
            // only such lights would black out the others for nothing.
            if count > 0 && crate::identify::can_light(&run, &devices) {
                runs.push(run);
            }
        }
    }
    if app.identify.holds_lights() {
        return Err(ApiFailure::conflict("A header is being set up: finish or close that first. Nothing was changed."));
    }
    if runs.is_empty() {
        return Err(ApiFailure::conflict("none of these lights is connected, or none can be flashed"));
    }
    tracing::info!(lights = request.lights.len(), runs = runs.len(), "light flash request");
    let start = app.identify.start_runs(runs, std::time::Instant::now());
    // Send the first frames now; the ticker repeats them and runs the watchdog.
    if let crate::identify::Tick::Frames(frames) = app.identify.tick(std::time::Instant::now(), &devices) {
        app.identify.push(frames);
    }
    if start {
        crate::identify::spawn_ticker(app.clone());
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[cfg(test)]
mod save_failure_tests {
    /// #1103: a restart does not help with a file from a newer version.
    #[test]
    fn a_save_refused_for_a_newer_file_says_to_update_not_to_restart() {
        let home = std::env::temp_dir().join(format!("canvas-rgb-save-failure-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(canvas_proto::scene::LIGHTS_FILE), r#"{"schema_version":99,"lights":[]}"#).unwrap();
        let store = crate::storage::Store::load_from(&home);
        let error = store.save_scenes().expect_err("the save is refused");
        let failure = super::save_failure(&store, error);
        assert!(failure.message.contains("Update canvas-rgb"), "{}", failure.message);
        assert!(!failure.message.contains("estart"), "{}", failure.message);
        let _ = std::fs::remove_dir_all(&home);
    }
}
