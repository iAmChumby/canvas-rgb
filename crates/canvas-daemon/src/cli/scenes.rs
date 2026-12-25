//! `canvas-rgb scenes ...`

use super::*;

/// `canvas-rgb scenes ...`
#[derive(Debug, Subcommand)]
pub enum ScenesCommand {
    /// List the scenes: the active one is marked.
    List,
    /// Set the scene by name or id. Names match case-insensitively.
    Set {
        /// The scene's name or id.
        name: String,
    },
    /// Make a scene from a file of groups (#377).
    Create(CreateArgs),
    /// Replace a scene's groups from a file (#377).
    Edit(EditArgs),
    /// Rename a scene, keeping its groups. Takes no `--run`: it may rename a scene a person made.
    Rename(RenameArgs),
    /// Delete a scene this run made (#377).
    Delete(DeleteArgs),
    /// Put the scenes in a new order: name every scene once (#371).
    Order(OrderArgs),
    /// The groups of a scene.
    #[command(subcommand)]
    Group(ScenesGroupCommand),
}

/// `canvas-rgb scenes create <name> [--from <groups.json>] [--run <run>] [--dry-run]` (#377)
#[derive(Debug, Args)]
pub struct CreateArgs {
    /// The new scene's name.
    pub name: String,
    /// A JSON file holding the groups: an array of `NewGroup`, each with a `sequence` of
    /// `"ring"`, `"line"` or `"each"` when the group runs its effect as one.
    #[arg(long, value_name = "FILE")]
    pub from: Option<String>,
    /// Copy the groups of the scene named (by id or name) instead of giving `--from`.
    #[arg(long = "copy-of", value_name = "SCENE")]
    pub copy_of: Option<String>,
    /// The run this create belongs to: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: Option<String>,
    /// Run every check and print what would happen; save nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb scenes edit <scene> --from <groups.json> --run <run> [--dry-run]` (#377)
#[derive(Debug, Args)]
pub struct EditArgs {
    /// The scene, by id or name.
    pub scene: String,
    /// A JSON file holding the groups: an array of `NewGroup`, each with a `sequence` of
    /// `"ring"`, `"line"` or `"each"` when the group runs its effect as one.
    #[arg(long, value_name = "FILE")]
    pub from: String,
    /// The run that made the scene: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Run every check and print what would happen; save nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb scenes rename <scene> <new name> [--dry-run]`
#[derive(Debug, Args)]
pub struct RenameArgs {
    /// The scene, by id or name.
    pub scene: String,
    /// The scene's new name.
    pub new_name: String,
    /// Run every check and print what would happen; save nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb scenes delete <scene> --run <run> [--force] [--dry-run]` (#377)
#[derive(Debug, Args)]
pub struct DeleteArgs {
    /// The scene, by id or name.
    pub scene: String,
    /// The run that made the scene: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Delete it even though it changed since the run made it.
    #[arg(long)]
    pub force: bool,
    /// Run every check and print what would happen; save nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb scenes order <scene>... [--dry-run]` (#371)
#[derive(Debug, Args)]
pub struct OrderArgs {
    /// Every scene once, in the new order. A scene is named by its id or its name.
    #[arg(required = true, num_args = 1..)]
    pub scenes: Vec<String>,
    /// Check the order and print it; save nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb scenes group ...`
#[derive(Debug, Subcommand)]
pub enum ScenesGroupCommand {
    /// Move or copy a group to another scene (#368).
    Move(GroupMoveArgs),
    /// Set properties on one group of a scene.
    Props(GroupPropsArgs),
    /// Set one group's brightness, 0 to 100.
    Brightness(GroupBrightnessArgs),
    /// Put a scene's groups in a new order: name every group once.
    Order(GroupOrderArgs),
}

/// `canvas-rgb scenes group move <group> --from <scene> --to <scene> [--copy] [--dry-run]` (#368)
#[derive(Debug, Args)]
pub struct GroupMoveArgs {
    /// The group, by name or id.
    pub group: String,
    /// The scene the group is in, by id or name.
    #[arg(long)]
    pub from: String,
    /// The scene the group goes to, by id or name.
    #[arg(long)]
    pub to: String,
    /// Copy the group: the source scene keeps it.
    #[arg(long)]
    pub copy: bool,
    /// Run every check and print what would happen; save nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb scenes group props <scene> <group> --prop <key=value>...`
#[derive(Debug, Args)]
pub struct GroupPropsArgs {
    /// The scene, by id or name.
    pub scene: String,
    /// The group, by id or name.
    pub group: String,
    /// One property to set, as `key=value`; repeat it for each property.
    #[arg(long = "prop", value_name = "KEY=VALUE", required = true)]
    pub props: Vec<String>,
}

/// `canvas-rgb scenes group brightness <scene> <group> <0-100>`
#[derive(Debug, Args)]
pub struct GroupBrightnessArgs {
    /// The scene, by id or name.
    pub scene: String,
    /// The group, by id or name.
    pub group: String,
    /// The brightness, 0 to 100.
    #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
    pub brightness: u8,
}

/// `canvas-rgb scenes group order <scene> <group>...`
#[derive(Debug, Args)]
pub struct GroupOrderArgs {
    /// The scene, by id or name.
    pub scene: String,
    /// Every group of the scene once, in the new order, by id or name.
    #[arg(required = true, num_args = 1..)]
    pub groups: Vec<String>,
}

/// `canvas-rgb scenes list`: the scenes, the active one marked.
pub fn scenes_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(scenes_list_text(&answer))
    })
}

/// `canvas-rgb scenes set <name>`: sets the scene by name, case-insensitively, or by its id.
///
/// A name that matches nothing prints the list and fails: the owner sees the names the daemon
/// knows and picks one. A name that matches several scenes is refused too, and the matches are
/// listed: scene names are not unique, and picking one of them is the owner's call. An id
/// names one scene, so it is accepted as well.
pub fn scenes_set(api: &dyn Api, name: &str, json: bool) -> Result<Output, CliError> {
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let found = resolve_scene(&list, name, json)?;
    set_scene(api, &found, json)
}

/// The scene `name` means in a scenes answer: an exact id first, then a name without regard to
/// case. A name that matches nothing fails and prints the list; a name that matches several
/// scenes is refused and the matches are listed (scene names are not unique, and picking one
/// of them is the owner's call).
pub(super) fn resolve_scene(list: &serde_json::Value, name: &str, json: bool) -> Result<serde_json::Value, CliError> {
    let scenes = list.get("scenes").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    // An exact id names one scene.
    if let Some(found) = scenes.iter().find(|scene| scene.get("id").and_then(|v| v.as_str()) == Some(name)) {
        return Ok(found.clone());
    }
    let matches: Vec<&serde_json::Value> = scenes
        .iter()
        .filter(|scene| {
            scene
                .get("name")
                .and_then(|v| v.as_str())
                .is_some_and(|scene_name| scene_name.eq_ignore_ascii_case(name))
        })
        .collect();
    if matches.len() > 1 {
        let names: Vec<String> = matches
            .iter()
            .map(|scene| {
                let id = scene.get("id").and_then(|v| v.as_str()).unwrap_or("?");
                let scene_name = scene.get("name").and_then(|v| v.as_str()).unwrap_or("?");
                format!("{id} ({scene_name})")
            })
            .collect();
        return Err(CliError::Other(format!(
            "{name} names {} scenes: {}; name one of them by its id",
            matches.len(),
            names.join(", ")
        )));
    }
    let Some(found) = matches.first() else {
        let list_text = scenes_list_text(list);
        if json {
            return Err(CliError::Other(format!(
                "no scene is named {name}; the scenes are: {}",
                list_text.trim()
            )));
        }
        return Err(CliError::Other(format!("no scene is named {name}\n{list_text}")));
    };
    Ok((*found).clone())
}

/// `canvas-rgb scenes order <scene>... [--dry-run]` (#371): names every scene once, in the new
/// order. It reads the scenes, checks the names, and writes the order with the order it read as
/// `expected_order`, so another window's change is a `409` and not a lost update.
pub fn scenes_order(api: &dyn Api, names: &[String], dry_run: bool, json: bool) -> Result<Output, CliError> {
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let scenes = list.get("scenes").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let now: Vec<String> = scenes.iter().map(|s| str_of(s, "id").to_string()).collect();
    let mut order: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let found = resolve_scene(&list, name, json)?;
        order.push(str_of(&found, "id").to_string());
    }
    let mut sorted = order.clone();
    sorted.sort();
    let mut sorted_now = now.clone();
    sorted_now.sort();
    if sorted != sorted_now {
        let list_text = scenes_list_text(&list);
        return Err(CliError::Other(if json {
            format!("name every scene once; the scenes are: {}", list_text.trim())
        } else {
            format!("name every scene once, in the order you want\n{list_text}")
        }));
    }
    let title = |id: &String| {
        scenes.iter().find(|s| str_of(s, "id") == id).map(|s| str_of(s, "name").to_string()).unwrap_or_default()
    };
    let titles = order.iter().map(title).collect::<Vec<_>>().join(", ");
    if dry_run {
        return Ok(if json {
            Output::Json(serde_json::json!({ "saved": false, "order": order }))
        } else {
            Output::Text(format!("would order: {titles}\n"))
        });
    }
    let body = serde_json::to_string(&canvas_proto::api::ScenesWrite {
        order: Some(order),
        expected_order: Some(now),
        ..Default::default()
    })
    .map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("PUT", canvas_proto::api::routes::SCENES, Some(&body))?;
    Ok(if json { Output::Json(answer) } else { Output::Text(format!("the scenes are in this order: {titles}\n")) })
}

/// `canvas-rgb scenes group move <group> --from <scene> --to <scene> [--copy] [--dry-run]`
/// (#368). The scenes resolve like `scenes set`, the group by id and then by name. It sends the
/// revs it read, so a scene that changed since is a `409` and nothing moves.
pub fn scenes_group_move(api: &dyn Api, args: &GroupMoveArgs, json: bool) -> Result<Output, CliError> {
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let from = resolve_scene(&list, &args.from, json)?;
    let to = resolve_scene(&list, &args.to, json)?;
    let groups = from.get("groups").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let group = resolve_group(&groups, str_of(&from, "name"), &args.group)?;
    let rev = |scene: &serde_json::Value| scene.get("rev").and_then(|v| v.as_u64()).unwrap_or_default();
    let body = serde_json::to_string(&canvas_proto::api::GroupMove {
        to: str_of(&to, "id").to_string(),
        copy: args.copy,
        expected_rev_from: rev(&from),
        expected_rev_to: rev(&to),
        dry_run: args.dry_run,
    })
    .map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::GROUP_MOVE
        .replace("{id}", str_of(&from, "id"))
        .replace("{group}", str_of(&group, "id"));
    let answer = api.call("POST", &path, Some(&body))?;
    if json {
        return Ok(Output::Json(answer));
    }
    let done: canvas_proto::api::GroupMoved = serde_json::from_value(answer)
        .map_err(|e| CliError::Other(format!("the daemon's answer was not a group move: {e}")))?;
    Ok(Output::Text(group_move_text(
        args,
        str_of(&group, "name"),
        str_of(&from, "name"),
        str_of(&to, "name"),
        &done,
    )))
}

/// The group `group` means in a scene's groups: an exact id first, then a name without regard
/// to case. A name that matches nothing fails and lists the scene's groups; a name that matches
/// several groups is refused and the matches are listed.
pub(super) fn resolve_group(groups: &[serde_json::Value], scene_name: &str, group: &str) -> Result<serde_json::Value, CliError> {
    if let Some(found) = groups.iter().find(|g| str_of(g, "id") == group) {
        return Ok(found.clone());
    }
    let named: Vec<&serde_json::Value> =
        groups.iter().filter(|g| str_of(g, "name").eq_ignore_ascii_case(group)).collect();
    match named.as_slice() {
        [one] => Ok((*one).clone()),
        [] => {
            let names: Vec<&str> = groups.iter().map(|g| str_of(g, "name")).collect();
            Err(CliError::Other(format!(
                "{scene_name} has no group named {group}; its groups are: {}",
                names.join(", ")
            )))
        }
        many => {
            let ids: Vec<String> =
                many.iter().map(|g| format!("{} ({})", str_of(g, "id"), str_of(g, "name"))).collect();
            Err(CliError::Other(format!(
                "{group} names {} groups in {scene_name}: {}; name one of them by its id",
                many.len(),
                ids.join(", ")
            )))
        }
    }
}

/// `canvas-rgb scenes group props <scene> <group> --prop <key=value>...`: sets the named
/// properties on one group. The scene and the group resolve by id or name first, so their ids
/// can go in the route. For a group playing a normal effect the values are checked against that
/// effect's schema here, as `effects preset save` checks them; a group playing nothing, or a
/// stack, sends an empty patch, so the daemon's own refusal reaches the person whole.
pub fn scenes_group_props(api: &dyn Api, args: &GroupPropsArgs, json: bool) -> Result<Output, CliError> {
    if args.props.is_empty() {
        return Err(CliError::Other("give at least one --prop key=value".to_string()));
    }
    let pairs = parse_prop_args(&args.props)?;
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let scene = resolve_scene(&list, &args.scene, json)?;
    let groups = scene.get("groups").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let group = resolve_group(&groups, str_of(&scene, "name"), &args.group)?;
    let plays = group.get("plays");
    let effect = plays
        .and_then(|p| p.get("effect"))
        .and_then(|v| v.as_str())
        .filter(|id| !id.is_empty() && !id.starts_with(canvas_proto::stack::STACK_ID_PREFIX));
    let plays_effect = plays.and_then(|p| p.get("type")).and_then(|v| v.as_str()) == Some("effect");
    let props = match (plays_effect, effect) {
        (true, Some(effect)) => {
            let detail = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT, effect), None)?;
            let properties = detail
                .get("schema")
                .and_then(|schema| schema.get("properties"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            typed_props(&pairs, |key| json_prop_kind(&properties, key))?
        }
        _ => canvas_proto::props::Props::new(),
    };
    let body = serde_json::to_string(&props).map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::GROUP_PROPS
        .replace("{id}", &path_segment(str_of(&scene, "id")))
        .replace("{group}", &path_segment(str_of(&group, "id")));
    let answer = api.call("PATCH", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let keys: Vec<&str> = pairs.iter().map(|(key, _)| key.as_str()).collect();
        Output::Text(format!(
            "set {} on {} in {}\n",
            keys.join(", "),
            str_of(&group, "name"),
            str_of(&scene, "name")
        ))
    })
}

/// `canvas-rgb scenes group brightness <scene> <group> <0-100>`: sets one group's brightness.
pub fn scenes_group_brightness(api: &dyn Api, args: &GroupBrightnessArgs, json: bool) -> Result<Output, CliError> {
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let scene = resolve_scene(&list, &args.scene, json)?;
    let groups = scene.get("groups").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let group = resolve_group(&groups, str_of(&scene, "name"), &args.group)?;
    let body = serde_json::to_string(&canvas_proto::api::GroupBrightnessPut { brightness: args.brightness })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::GROUP_BRIGHTNESS
        .replace("{id}", &path_segment(str_of(&scene, "id")))
        .replace("{group}", &path_segment(str_of(&group, "id")));
    let answer = api.call("PUT", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!(
            "set {} in {} to {}\n",
            str_of(&group, "name"),
            str_of(&scene, "name"),
            args.brightness
        ))
    })
}

/// `canvas-rgb scenes group order <scene> <group>...`: puts a scene's groups in a new order.
/// There is no route of its own: the scene is read, its groups reordered, and the whole scene
/// saved through `PUT /scenes/{id}` with the `rev` that was read, so a scene another window
/// changed since is a `409` and nothing is lost. Every group is named once, as `scenes order`
/// names every scene once.
pub fn scenes_group_order(api: &dyn Api, args: &GroupOrderArgs, json: bool) -> Result<Output, CliError> {
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let found = resolve_scene(&list, &args.scene, json)?;
    let current: canvas_proto::scene::Scene = serde_json::from_value(found.clone())
        .map_err(|e| CliError::Other(format!("the daemon's answer was not a scene: {e}")))?;
    let groups = found.get("groups").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut order: Vec<String> = Vec::with_capacity(args.groups.len());
    let mut names: Vec<String> = Vec::with_capacity(args.groups.len());
    for name in &args.groups {
        let group = resolve_group(&groups, str_of(&found, "name"), name)?;
        order.push(str_of(&group, "id").to_string());
        names.push(str_of(&group, "name").to_string());
    }
    let now: Vec<String> = current.groups.iter().map(|g| g.id.clone()).collect();
    let mut sorted = order.clone();
    sorted.sort();
    let mut sorted_now = now.clone();
    sorted_now.sort();
    if sorted != sorted_now {
        let all: Vec<&str> = current.groups.iter().map(|g| g.name.as_str()).collect();
        return Err(CliError::Other(if json {
            format!("name every group in {} once; its groups are: {}", str_of(&found, "name"), all.join(", "))
        } else {
            format!(
                "name every group in {} once, in the order you want; its groups are: {}\n",
                str_of(&found, "name"),
                all.join(", ")
            )
        }));
    }
    let mut by_id: std::collections::BTreeMap<String, canvas_proto::scene::Group> = std::collections::BTreeMap::new();
    for group in current.groups.iter() {
        by_id.insert(group.id.clone(), group.clone());
    }
    let reordered: Vec<canvas_proto::scene::Group> = order.iter().map(|id| by_id[id].clone()).collect();
    let scene = canvas_proto::scene::Scene { groups: reordered, ..current };
    let body = serde_json::to_string(&canvas_proto::api::ScenePut {
        scene,
        expected_rev: found.get("rev").and_then(|v| v.as_u64()).unwrap_or_default(),
        dry_run: false,
    })
    .map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::SCENE.replace("{id}", &path_segment(str_of(&found, "id")));
    let answer = api.call("PUT", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!(
            "the groups in {} are in this order: {}\n",
            str_of(&found, "name"),
            names.join(", ")
        ))
    })
}

/// One line: `moved Desk from Gaming to Movie: 2 devices taken from Everything; 1 group removed`.
/// A dry run starts `would move` / `would copy`.
pub(super) fn group_move_text(
    args: &GroupMoveArgs,
    group: &str,
    from: &str,
    to: &str,
    done: &canvas_proto::api::GroupMoved,
) -> String {
    let verb = match (args.dry_run, args.copy) {
        (false, false) => "moved",
        (false, true) => "copied",
        (true, false) => "would move",
        (true, true) => "would copy",
    };
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut details: Vec<String> = done
        .taken
        .iter()
        .map(|t| format!("{} taken from {}", count(t.lights.len(), "device", "devices"), t.group_name))
        .collect();
    if !done.emptied.is_empty() {
        details.push(format!("{} removed", count(done.emptied.len(), "group", "groups")));
    }
    let tail = if details.is_empty() { String::new() } else { format!(": {}", details.join("; ")) };
    format!("{verb} {group} from {from} to {to}{tail}\n")
}

/// `canvas-rgb scenes create <name> [--from <groups.json>] [--run <run>] [--dry-run]` (#377).
///
/// It reads the scenes first: a name another scene already has is refused here, because the
/// daemon lets two scenes share one (the editor's Duplicate relies on it). With `--from` or
/// `--dry-run` it first asks the daemon its version: an older daemon ignores `groups` and
/// `dry_run` and would save a scene, so nothing is sent to one. With `--run` a real create
/// saves the run's record with the create pending before the request goes out, and with the
/// scene noted after: the list it read, the active scene, and the new scene.
pub fn scenes_create(api: &dyn Api, args: &CreateArgs, json: bool) -> Result<Output, CliError> {
    // A run id is checked before it is joined to a path, and before anything is sent.
    let existing = match &args.run {
        Some(run) => crate::agent_run::read(run)?,
        None => None,
    };
    if args.from.is_some() && args.copy_of.is_some() {
        return Err(CliError::Other("give --from or --copy-of, not both".to_string()));
    }
    // The file is read before anything is asked of the daemon.
    let groups = match &args.from {
        Some(file) => Some(read_groups(file)?),
        None => None,
    };
    if args.from.is_some() || args.copy_of.is_some() || args.dry_run {
        check_daemon_version(api, env!("CARGO_PKG_VERSION"))?;
    }
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let name = args.name.trim().to_string();
    // A name matches without regard to case, as `scenes set` matches it.
    let taken = scenes_of(&list)
        .into_iter()
        .find(|scene| str_of(scene, "name").eq_ignore_ascii_case(&name));
    if let Some(taken) = taken {
        return Err(CliError::Other(format!(
            "a scene named \"{name}\" already exists (id {}); pick another name",
            str_of(&taken, "id")
        )));
    }
    // Before the record is written: a scene that is not there leaves no create pending.
    let copy_of = match &args.copy_of {
        Some(scene) => {
            let found = resolve_scene(&list, scene, json)?;
            Some(str_of(&found, "id").to_string())
        }
        None => None,
    };
    // Only a real create that the run named goes into the record.
    let mut record = None;
    if let (Some(run), false) = (&args.run, args.dry_run) {
        let mut started = existing.unwrap_or_else(|| crate::agent_run::RunRecord::start(run, &list));
        started.begin("create", &name);
        started
            .save()
            .map_err(|e| CliError::Other(format!("{e}; nothing was sent")))?;
        record = Some(started);
    }
    let key = name.clone();
    let body = serde_json::to_string(&canvas_proto::api::SceneCreate {
        name,
        copy_of,
        groups: groups.map(|held| held.into_iter().map(|file| file.group).collect()),
        dry_run: args.dry_run,
    })
    .map_err(|e| CliError::Other(e.to_string()))?;
    let answer = match api.call("POST", canvas_proto::api::routes::SCENES, Some(&body)) {
        Ok(answer) => answer,
        Err(e) => {
            if let Some(record) = record.as_mut() {
                settle_pending(record, "create", &key, &e);
            }
            return Err(e);
        }
    };
    let (saved, scene) = match scene_answer(&answer, args.dry_run) {
        Ok(done) => done,
        Err(e) => {
            // A real write the daemon says it did not save left nothing behind to account for.
            if let (Some(record), true) = (record.as_mut(), says_not_saved(&answer)) {
                clear_pending(record, "create", &key);
            }
            return Err(e);
        }
    };
    if let Some(mut record) = record {
        let raw_scene = answer.get("scene").cloned().unwrap_or_else(|| answer.clone());
        record.note_value(&raw_scene);
        record.finish("create", &key);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the scene {} was created, but its run record could not be written: {e}",
                scene.id
            ))
        })?;
    }
    scene_output(true, saved, args.run.as_deref(), &scene, json)
}

/// `canvas-rgb scenes edit <scene> --from <groups.json> --run <run> [--dry-run]` (#377).
///
/// Only a scene the run made may be edited. The daemon's version is checked first (an older
/// daemon ignores `dry_run` and saves). The scene as it is now is copied into the run's folder
/// and the edit is saved to the record as pending before the write is sent, so there is always a
/// way back; the `rev` it read goes with the write, so a scene another window changed is a `409`
/// and nothing is lost.
pub fn scenes_edit(api: &dyn Api, args: &EditArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let groups = read_groups(&args.from)?;
    check_daemon_version(api, env!("CARGO_PKG_VERSION"))?;
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let found = resolve_scene(&list, &args.scene, json)?;
    let id = str_of(&found, "id").to_string();
    let Some(made) = record.made(&id).cloned() else {
        return Err(CliError::Other(format!(
            "{id} was not made by run {}; nothing changed{}",
            args.run,
            pending_note(&record, &args.run)
        )));
    };
    let changed_by_other = scene_changed(&made, &found);
    let current: canvas_proto::scene::Scene = serde_json::from_value(found.clone())
        .map_err(|e| CliError::Other(format!("the daemon's answer was not a scene: {e}")))?;
    let groups = groups_with_ids(&groups, &current.groups);
    let scene = canvas_proto::scene::Scene { groups, ..current };
    if !args.dry_run {
        // An edit always works, even over the person's edit; the entry is marked changed
        // before the write goes out, so the run may never delete the scene again.
        if changed_by_other {
            record.mark_scene_changed(&id);
        }
        // The copy goes first: a failed write still leaves the scene as it was.
        crate::agent_run::save_scene_copy(&args.run, &found)?;
        record.begin("edit", &id);
        record
            .save()
            .map_err(|e| CliError::Other(format!("{e}; nothing was sent")))?;
    }
    let body = serde_json::to_string(&canvas_proto::api::ScenePut {
        scene,
        expected_rev: found.get("rev").and_then(|v| v.as_u64()).unwrap_or_default(),
        dry_run: args.dry_run,
    })
    .map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::SCENE.replace("{id}", &path_segment(&id));
    let answer = match api.call("PUT", &path, Some(&body)) {
        Ok(answer) => answer,
        Err(e) => {
            if !args.dry_run {
                settle_pending(&mut record, "edit", &id, &e);
            }
            return Err(e);
        }
    };
    let (saved, scene) = match scene_answer(&answer, args.dry_run) {
        Ok(done) => done,
        Err(e) => {
            // A real write the daemon says it did not save left nothing behind to account for.
            if !args.dry_run && says_not_saved(&answer) {
                clear_pending(&mut record, "edit", &id);
            }
            return Err(e);
        }
    };
    if !args.dry_run {
        let raw_scene = answer.get("scene").cloned().unwrap_or_else(|| answer.clone());
        record.note_value(&raw_scene);
        record.finish("edit", &id);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the scene {} was saved, but its run record could not be written: {e}",
                scene.id
            ))
        })?;
    }
    scene_output(false, saved, Some(args.run.as_str()), &scene, json)
}

/// `canvas-rgb scenes rename <scene> <new name> [--dry-run]`: the scene as read, with its name
/// changed, saved back under the `rev` that was read. No `--run`: unlike `scenes edit`, a rename
/// may name a scene a person made, because the person may ask for exactly that.
pub fn scenes_rename(api: &dyn Api, args: &RenameArgs, json: bool) -> Result<Output, CliError> {
    let new_name = args.new_name.trim().to_string();
    if new_name.is_empty() {
        return Err(CliError::Other("the new name is empty".to_string()));
    }
    if args.dry_run {
        check_daemon_version(api, env!("CARGO_PKG_VERSION"))?;
    }
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let found = resolve_scene(&list, &args.scene, json)?;
    let id = str_of(&found, "id").to_string();
    let old_name = str_of(&found, "name").to_string();
    let mut scene: canvas_proto::scene::Scene = serde_json::from_value(found.clone())
        .map_err(|e| CliError::Other(format!("the daemon's answer was not a scene: {e}")))?;
    scene.name = new_name.clone();
    let body = serde_json::to_string(&canvas_proto::api::ScenePut {
        scene,
        expected_rev: found.get("rev").and_then(|v| v.as_u64()).unwrap_or_default(),
        dry_run: args.dry_run,
    })
    .map_err(|e| CliError::Other(e.to_string()))?;
    let path = canvas_proto::api::routes::SCENE.replace("{id}", &path_segment(&id));
    let answer = api.call("PUT", &path, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else if args.dry_run {
        Output::Text(format!("would rename {old_name} to {new_name}\n"))
    } else {
        Output::Text(format!("renamed {old_name} to {new_name}\n"))
    })
}

/// `canvas-rgb scenes delete <scene> --run <run> [--force] [--dry-run]` (#377).
///
/// Three refusals, all before anything is sent: a scene the run did not make, the active scene
/// (the daemon would not refuse it: it switches the lights to another scene instead), and a
/// scene that changed since the run made it unless `--force` says otherwise. `--force` skips
/// only the last one. The scene is read again just before acting, so an edit since the first
/// read refuses too (#917). The scene is copied into the run's folder, and the delete is saved to the
/// record as pending, before the delete is sent.
///
/// A scene the record does not list is never deleted, even when the record holds a pending
/// create of its name: that create has no known outcome, and a scene of the same name may be
/// one someone made by hand. The refusal says so, and the scene is left for the app.
pub fn scenes_delete(api: &dyn Api, args: &DeleteArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let found = resolve_scene(&list, &args.scene, json)?;
    let id = str_of(&found, "id").to_string();
    let name = str_of(&found, "name").to_string();
    let Some(made) = record.made(&id).cloned() else {
        return Err(CliError::Other(delete_refusal(&record, &args.run, &id, &name)));
    };
    if list.get("active").and_then(|v| v.as_str()) == Some(id.as_str()) {
        return Err(CliError::Other(format!(
            "{name} is the active scene. Switch first: canvas-rgb scenes set \"{}\"",
            record.prior_active
        )));
    }
    let now = found.get("rev").and_then(|v| v.as_u64()).unwrap_or_default();
    if !args.force && (made.changed_by_other || made.fingerprint.is_some()) && scene_changed(&made, &found) {
        return Err(CliError::Other(format!(
            "{}. Use --force to delete it anyway.",
            changed_sentence(&name, &args.run, "nothing deleted")
        )));
    }
    if now != made.rev && !args.force && made.fingerprint.is_none() && !made.changed_by_other {
        return Err(CliError::Other(format!(
            "{name} changed since run {} made it (rev {now}, was {}); nothing deleted. Use --force to delete it anyway.",
            args.run, made.rev
        )));
    }
    // Just before acting, read the scene again (#917): an edit made since the first read, or
    // the scene made active in between, refuses the delete instead of being silently lost
    // with it. `--force` skips the change check, never the active one, as above. From here
    // the copy that is saved is this second read.
    let was_fingerprint = fingerprint_of(&found);
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let found = resolve_scene(&list, &args.scene, json)?;
    if list.get("active").and_then(|v| v.as_str()) == Some(id.as_str()) {
        return Err(CliError::Other(format!(
            "{name} is the active scene. Switch first: canvas-rgb scenes set \"{}\"",
            record.prior_active
        )));
    }
    let now_rev = found.get("rev").and_then(|v| v.as_u64()).unwrap_or_default();
    let changed_since_read = str_of(&found, "id") != id
        || now_rev != now
        || fingerprint_of(&found) != was_fingerprint;
    if changed_since_read && !args.force {
        return Err(CliError::Other(format!(
            "{}. Use --force to delete it anyway.",
            changed_sentence(&name, &args.run, "nothing deleted")
        )));
    }
    if !args.dry_run {
        // The copy goes first: the scene is still there if the delete fails.
        crate::agent_run::save_scene_copy(&args.run, &found)?;
        record.begin("delete", &id);
        record
            .save()
            .map_err(|e| CliError::Other(format!("{e}; nothing was sent")))?;
        let path = canvas_proto::api::routes::SCENE.replace("{id}", &path_segment(&id));
        if let Err(e) = api.call("DELETE", &path, None) {
            settle_pending(&mut record, "delete", &id, &e);
            return Err(e);
        }
        record.forget(&id);
        record.finish("delete", &id);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the scene {id} was deleted, but its run record could not be written: {e}"
            ))
        })?;
    }
    Ok(if json {
        Output::Json(serde_json::json!({ "saved": !args.dry_run, "run": args.run, "deleted": id }))
    } else {
        let said = if args.dry_run { "would delete" } else { "deleted" };
        Output::Text(format!("{said} {id}\n"))
    })
}

/// The scenes in a scenes answer.
pub(super) fn scenes_of(list: &serde_json::Value) -> Vec<serde_json::Value> {
    list.get("scenes").and_then(|v| v.as_array()).cloned().unwrap_or_default()
}

/// The most a `--from` file may hold: 1 MiB.
pub(super) const GROUPS_FILE_MAX: u64 = 1024 * 1024;

/// One group of a `--from <groups.json>` file: the [`canvas_proto::api::NewGroup`] the file holds,
/// and whether the file named its shape.
///
/// The shape is [`canvas_proto::api::NewGroup::sequence`] (`"ring"` or `"line"`), and `"each"` is
/// the file's word for no run at all (#504). Whether the file said anything matters: a group with
/// no shape in it keeps the scene's group of the same name's shape, where a group that says
/// `"each"` goes back to each light.
pub(super) struct FileGroup {
    group: canvas_proto::api::NewGroup,
    shape_named: bool,
}

/// The groups a `--from <groups.json>` file holds: an array of [`canvas_proto::api::NewGroup`].
/// A file over [`GROUPS_FILE_MAX`] is refused without being read whole.
pub(super) fn read_groups(file: &str) -> Result<Vec<FileGroup>, CliError> {
    use std::io::Read as _;
    let unreadable = |e: std::io::Error| CliError::Other(format!("could not read {file}: {e}"));
    let mut text = String::new();
    std::fs::File::open(file)
        .map_err(unreadable)?
        .take(GROUPS_FILE_MAX + 1)
        .read_to_string(&mut text)
        .map_err(unreadable)?;
    if text.len() as u64 > GROUPS_FILE_MAX {
        return Err(CliError::Other(format!("{file} is over 1 MiB, more than a groups file may hold")));
    }
    let values: Vec<serde_json::Value> = serde_json::from_str(&text)
        .map_err(|e| CliError::Other(format!("{file} is not a list of groups: {e}")))?;
    values
        .into_iter()
        .enumerate()
        .map(|(n, mut value)| {
            // "each" is no run, which `NewGroup` says by leaving the field out.
            let says_each = value.get("sequence").and_then(|v| v.as_str()) == Some("each");
            let shape_named = says_each || value.get("sequence").is_some();
            if says_each {
                if let Some(fields) = value.as_object_mut() {
                    fields.remove("sequence");
                }
            }
            let group = serde_json::from_value(value).map_err(|e| {
                CliError::Other(format!("{file}: group {} is not a group: {e}", n + 1))
            })?;
            Ok(FileGroup { group, shape_named })
        })
        .collect()
}

/// The groups a scene holds after an edit: each [`canvas_proto::api::NewGroup`] with an id.
///
/// A group keeps the id the scene's group of the same name had, so a group that only changed
/// its props or its brightness keeps the id the editor knows it by; a new name gets
/// [`slug`](crate::scenes::slug) and, when that is taken, a number.
///
/// The shape is the file's when it names one (`"ring"`, `"line"` or `"each"`), even on a group
/// whose name changed (#504); without one, a group of the same name keeps the shape the owner
/// set (#510), so a plain edit never quietly turned "One ring" and "One line" back into "Each
/// light". A new name starts at each light.
pub(super) fn groups_with_ids(
    groups: &[FileGroup],
    current: &[canvas_proto::scene::Group],
) -> Vec<canvas_proto::scene::Group> {
    let mut used: Vec<String> = Vec::new();
    let mut out = Vec::with_capacity(groups.len());
    for file in groups {
        let group = &file.group;
        let kept = current
            .iter()
            .find(|old| old.name == group.name && !used.contains(&old.id));
        let (id, sequence) = match kept {
            Some(old) => (
                old.id.clone(),
                if file.shape_named { group.sequence } else { old.sequence },
            ),
            None => (
                crate::scenes::fresh_id(
                    &crate::scenes::slug(&group.name),
                    used.iter().map(String::as_str),
                ),
                group.sequence,
            ),
        };
        used.push(id.clone());
        out.push(canvas_proto::scene::Group {
            id,
            name: group.name.clone(),
            members: group.members.clone(),
            plays: group.plays.clone(),
            mode: group.mode,
            brightness: group.brightness,
            sequence,
            extra: Default::default(),
        });
    }
    out
}

/// What a create, an edit or a dry run of either answers: whether it was saved, and the scene.
///
/// A real write answers the plain [`canvas_proto::scene::Scene`], with no `saved` field; a dry
/// run answers a [`canvas_proto::api::SceneDryRun`], the same scene with `saved: false` beside
/// it. A dry run whose answer lacks `saved: false` came from a daemon that ignored `dry_run`, so
/// it may have written: that is an error, and so is a real write the daemon says it did not save.
pub(super) fn scene_answer(
    answer: &serde_json::Value,
    dry_run: bool,
) -> Result<(bool, canvas_proto::scene::Scene), CliError> {
    let saved = match (dry_run, answer.get("saved").and_then(|v| v.as_bool())) {
        (true, Some(false)) => false,
        (true, Some(true)) => {
            return Err(CliError::Other(
                "this was a dry run, but the daemon says it saved the scene".to_string(),
            ));
        }
        (true, None) => {
            return Err(CliError::Other(
                "the daemon did not say whether it saved: this was a dry run, so it may have saved the scene; check canvas-rgb scenes list"
                    .to_string(),
            ));
        }
        (false, Some(false)) => {
            return Err(CliError::Other("the daemon says it did not save the scene".to_string()));
        }
        (false, _) => true,
    };
    let scene = answer.get("scene").cloned().unwrap_or_else(|| answer.clone());
    let scene = serde_json::from_value(scene)
        .map_err(|e| CliError::Other(format!("the daemon's answer was not a scene: {e}")))?;
    Ok((saved, scene))
}

/// What a create or an edit prints: `created desk: 2 groups` or `saved desk: 2 groups`, and a
/// dry run's own words. With `--json` it is one document: the `saved` flag, the run (when one
/// was named) and the scene as the daemon answered it.
pub(super) fn scene_output(
    created: bool,
    saved: bool,
    run: Option<&str>,
    scene: &canvas_proto::scene::Scene,
    json: bool,
) -> Result<Output, CliError> {
    let count = scene.groups.len();
    if json {
        return Ok(Output::Json(serde_json::json!({
            "saved": saved,
            "run": run,
            "scene": scene,
        })));
    }
    let verb = match (created, saved) {
        (true, true) => "created",
        (true, false) => "would create",
        (false, true) => "saved",
        (false, false) => "would save",
    };
    let unsaved = if saved { "" } else { " (nothing saved)" };
    Ok(Output::Text(format!(
        "{verb} {}: {count} {}{unsaved}\n",
        scene.id,
        groups_word(count)
    )))
}

/// `1 group` or `2 groups`.
pub(super) fn groups_word(count: usize) -> &'static str {
    if count == 1 {
        "group"
    } else {
        "groups"
    }
}

/// Sets the scene the answer names.
pub(super) fn set_scene(api: &dyn Api, scene: &serde_json::Value, json: bool) -> Result<Output, CliError> {
    let id = scene.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let canonical = scene.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let body = serde_json::json!({ "id": id }).to_string();
    let answer = api.call("PUT", canvas_proto::api::routes::SCENE_ACTIVE, Some(&body))?;
    Ok(if json {
        Output::Json(answer.clone())
    } else {
        Output::Text(format!("the scene is {canonical}\n"))
    })
}

/// The scenes, one per line: the id, the name, and a mark on the active one.
pub fn scenes_list_text(answer: &serde_json::Value) -> String {
    let active = answer.get("active").and_then(|v| v.as_str()).unwrap_or("");
    let scenes = answer.get("scenes").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if scenes.is_empty() {
        return "no scenes\n".into();
    }
    let mut out = String::new();
    for scene in &scenes {
        let id = scene.get("id").and_then(|v| v.as_str()).unwrap_or("?");
        let name = scene.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let marker = if id == active { "*" } else { " " };
        out.push_str(&format!("{marker} {id:<24} {name}\n"));
    }
    out
}

/// Runs one `canvas-rgb scenes` command.
pub fn run_scenes(api: &dyn Api, command: &ScenesCommand, json: bool) -> Result<Output, CliError> {
    match command {
        ScenesCommand::List => scenes_list(api, json),
        ScenesCommand::Set { name } => scenes_set(api, name, json),
        ScenesCommand::Order(args) => scenes_order(api, &args.scenes, args.dry_run, json),
        ScenesCommand::Create(args) => scenes_create(api, args, json),
        ScenesCommand::Edit(args) => scenes_edit(api, args, json),
        ScenesCommand::Rename(args) => scenes_rename(api, args, json),
        ScenesCommand::Delete(args) => scenes_delete(api, args, json),
        ScenesCommand::Group(ScenesGroupCommand::Move(args)) => scenes_group_move(api, args, json),
        ScenesCommand::Group(ScenesGroupCommand::Props(args)) => scenes_group_props(api, args, json),
        ScenesCommand::Group(ScenesGroupCommand::Brightness(args)) => scenes_group_brightness(api, args, json),
        ScenesCommand::Group(ScenesGroupCommand::Order(args)) => scenes_group_order(api, args, json),
    }
}
