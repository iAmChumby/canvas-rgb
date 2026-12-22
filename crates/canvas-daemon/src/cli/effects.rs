//! `canvas-rgb effects ...`

use super::*;

/// `canvas-rgb effects ...`
#[derive(Debug, Subcommand)]
pub enum EffectsCommand {
    /// List the effects: the built-ins and the user HTML effects.
    List,
    /// Activate an effect.
    Activate(ActivateArgs),
    /// Import a SignalRGB-format HTML effect into the effects folder.
    Import(ImportArgs),
    /// Check a SignalRGB-format HTML effect. No daemon needed.
    Check(CheckArgs),
    /// Print an effect's HTML source, or write it to a new file (#377).
    Source(SourceArgs),
    /// Delete an effect this run imported (#377).
    Delete(EffectDeleteArgs),
    /// The presets of an effect (#377).
    #[command(subcommand)]
    Preset(PresetCommand),
}

/// `canvas-rgb effects preset ...` (#377)
#[derive(Debug, Subcommand)]
pub enum PresetCommand {
    /// List an effect's presets: the built-in ones and yours.
    List(PresetListArgs),
    /// Save a new preset of yours: a name and the properties.
    Save(PresetSaveArgs),
    /// Delete a preset this run saved.
    Delete(PresetDeleteArgs),
}

/// `canvas-rgb effects preset list <effect>` (#377)
#[derive(Debug, Args)]
pub struct PresetListArgs {
    /// The effect's id.
    pub effect: String,
}

/// `canvas-rgb effects preset save <effect> <name> [--prop k=v]... [--run <run>]` (#377)
#[derive(Debug, Args)]
pub struct PresetSaveArgs {
    /// The effect's id.
    pub effect: String,
    /// The preset's name: a new one, at most 40 characters.
    pub name: String,
    /// A property of the preset, as `key=value`. Repeatable.
    #[arg(long = "prop", value_name = "KEY=VALUE")]
    pub props: Vec<String>,
    /// The run this save belongs to: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: Option<String>,
}

/// `canvas-rgb effects preset delete <effect> <name> --run <run> [--dry-run]` (#377)
#[derive(Debug, Args)]
pub struct PresetDeleteArgs {
    /// The effect's id.
    pub effect: String,
    /// The preset's name.
    pub name: String,
    /// The run that saved the preset: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Run every check and print what would happen; delete nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb effects source <effect> [--out <file>]` (#377)
#[derive(Debug, Args)]
pub struct SourceArgs {
    /// The effect's id: an `html:` effect, a stock one included.
    pub effect: String,
    /// Write the source to this new file instead of printing it. An existing file is not
    /// written over.
    #[arg(long, value_name = "FILE")]
    pub out: Option<String>,
}

/// `canvas-rgb effects delete <effect> [--keep-presets] --run <run> [--dry-run]` (#377)
#[derive(Debug, Args)]
pub struct EffectDeleteArgs {
    /// The effect's id.
    pub effect: String,
    /// Keep the effect's presets in the library. Without it they go with the effect.
    #[arg(long)]
    pub keep_presets: bool,
    /// The run that imported the effect: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Run every check and print what would happen; delete nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb effects activate <Name|id> [--<prop> <value>]...`
#[derive(Debug, Args)]
pub struct ActivateArgs {
    /// The effect's name or id. Names match case-insensitively.
    pub effect: String,
    /// The properties, as `--<prop> <value>` pairs, e.g. `--color #ff0000`.
    #[arg(allow_hyphen_values = true, trailing_var_arg = true)]
    pub props: Vec<String>,
    /// The groups of the active scene to play it on, by name. Repeatable. With no group, every
    /// group of the active scene plays it.
    ///
    /// The properties are a trailing list (everything after the effect is one), so a `--group`
    /// after them is taken out of that list by [`split_groups`]: the flag works before and after
    /// the properties.
    #[arg(long = "group", value_name = "NAME")]
    pub groups: Vec<String>,
}

/// The groups named by `--group <name>` in the activate's trailing arguments, and the rest of
/// them.
///
/// The properties are a trailing var arg (everything after the effect), so `--group` can come
/// before or after them: the pairs are taken out of the list, whatever their place.
pub fn split_groups(args: &[String]) -> (Vec<String>, Vec<String>) {
    let mut groups = Vec::new();
    let mut props = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == canvas_proto::cli::GROUP_FLAG {
            if let Some(name) = rest.next() {
                groups.push(name.clone());
                continue;
            }
        }
        // `--group=NAME` is the same flag.
        if let Some(name) = arg.strip_prefix(&format!("{}=", canvas_proto::cli::GROUP_FLAG)) {
            groups.push(name.to_string());
            continue;
        }
        props.push(arg.clone());
    }
    (groups, props)
}

/// `canvas-rgb effects import <file> [--replace] [--run <run>]`
#[derive(Debug, Args)]
pub struct ImportArgs {
    /// The HTML file to import.
    pub file: String,
    /// Overwrite an effect of the same name. With `--run`, a run may replace only an effect that
    /// same run imported: any other is refused, and the effect's whole content is copied into the
    /// run's folder before the import is sent. Without `--run` this is the plain overwrite a
    /// person at the keyboard uses, with no record and no copy.
    #[arg(long)]
    pub replace: bool,
    /// The run this import belongs to: its record is `agent-runs/<run>.json` (#377).
    #[arg(long, value_name = "RUN")]
    pub run: Option<String>,
}

/// A route with `{id}` filled in with an effect's id.
pub(super) fn effect_route(route: &str, effect: &str) -> String {
    route.replace("{id}", &path_segment(effect))
}

/// The route of one preset of an effect.
pub(super) fn preset_route(effect: &str, name: &str) -> String {
    canvas_proto::api::routes::EFFECT_PRESET
        .replace("{id}", &path_segment(effect))
        .replace("{name}", &path_segment(name))
}

/// The effect's canonical id in an `GET /effects/{id}` answer, or what the caller typed.
pub(super) fn effect_id_of(detail: &serde_json::Value, typed: &str) -> String {
    detail
        .get("schema")
        .and_then(|schema| schema.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or(typed)
        .to_string()
}

/// True when any group of the scene plays the effect (the id matches without regard to case).
pub(super) fn scene_plays_effect(scene: &serde_json::Value, effect: &str) -> bool {
    scene.get("groups").and_then(|v| v.as_array()).is_some_and(|groups| {
        groups.iter().any(|group| {
            let plays = group.get("plays");
            plays.and_then(|p| p.get("type")).and_then(|v| v.as_str()) == Some("effect")
                && plays
                    .and_then(|p| p.get("effect"))
                    .and_then(|v| v.as_str())
                    .is_some_and(|played| played.eq_ignore_ascii_case(effect))
        })
    })
}

/// True when a JSON string field names the effect (the ids match without regard to case).
pub(super) fn names_effect(field: Option<&serde_json::Value>, effect: &str) -> bool {
    field.and_then(|v| v.as_str()).is_some_and(|id| id.eq_ignore_ascii_case(effect))
}

/// True when a layer of a stack names the effect, as the layer's own effect or as its mask's (the
/// ids match without regard to case).
pub(super) fn stack_names_effect(stack: &serde_json::Value, effect: &str) -> bool {
    stack.get("layers").and_then(|v| v.as_array()).is_some_and(|layers| {
        layers.iter().any(|layer| {
            names_effect(layer.get("effect"), effect)
                || names_effect(layer.get("mask").and_then(|mask| mask.get("effect")), effect)
        })
    })
}

/// The names of the saved stacks that name the effect as a layer or as a layer's mask, quoted, in
/// the order the daemon lists them. The list route carries no layer ids, so each stack is read
/// whole through the same client; a stack that cannot be read refuses the delete rather than
/// letting it go blind.
pub(super) fn stacks_naming_effect(api: &dyn Api, effect: &str) -> Result<Vec<String>, CliError> {
    let listed = api.call("GET", canvas_proto::api::routes::STACKS, None)?;
    let mut names = Vec::new();
    for summary in listed.get("stacks").and_then(|v| v.as_array()).into_iter().flatten() {
        let id = str_of(summary, "id");
        let detail = api.call("GET", &effect_route(canvas_proto::api::routes::STACK, id), None)?;
        if detail.get("stack").is_some_and(|stack| stack_names_effect(stack, effect)) {
            names.push(format!("\"{}\"", str_of(summary, "name")));
        }
    }
    Ok(names)
}

/// The effect's own presets, from a `GET /effects/{id}` answer. A missing `user_presets`, or one
/// that is not an array, is an error and never "no presets": a copy has to be the effect's whole
/// content, so a delete must not drop presets it failed to copy. `after` says what did not happen.
pub(super) fn user_presets_of<'a>(detail: &'a serde_json::Value, after: &str) -> Result<&'a Vec<serde_json::Value>, CliError> {
    detail
        .get("user_presets")
        .and_then(|v| v.as_array())
        .ok_or_else(|| CliError::Other(format!("could not read the effect's presets; {after}")))
}

/// The whole of an effect, copied into the run's folder before it is deleted or written over: its
/// id, file name and source, and with `presets` also its user presets (a delete takes them too).
/// The effect's source is read from the daemon; an answer with no source, or with no readable list
/// of presets, is an error, and nothing is copied or sent.
pub(super) fn copy_effect(api: &dyn Api, run: &str, effect: &str, presets: bool) -> Result<(), CliError> {
    let answer = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT_SOURCE, effect), None)?;
    let Some(source) = answer.get("source").and_then(|v| v.as_str()) else {
        return Err(CliError::Other(format!("the daemon sent no source for {effect}; nothing changed")));
    };
    let mut doc = serde_json::json!({
        "id": effect,
        "file_name": answer.get("file_name").cloned().unwrap_or(serde_json::Value::Null),
        "source": source,
    });
    if presets {
        let detail = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT, effect), None)?;
        doc["user_presets"] =
            serde_json::Value::Array(user_presets_of(&detail, "nothing deleted")?.clone());
    }
    crate::agent_run::save_effect_copy(run, &doc)?;
    Ok(())
}

/// `canvas-rgb effects import <file> [--replace] [--run <run>]`.
///
/// The file is read first, capped at [`canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES`]: a file
/// that is missing or too big is a local problem, reported without asking the daemon anything.
/// With `--run` the import is saved to the run's record as pending before the request goes out,
/// and the new effect's id is noted after. With `--run` and `--replace`, an effect that already
/// has the file's name is overwritten only when the run imported it, and its whole content is
/// copied into the run's folder first; any other is refused. Without `--run` nothing is recorded
/// or copied, as before.
pub fn effects_import(api: &dyn Api, args: &ImportArgs, json: bool) -> Result<Output, CliError> {
    // A run id is checked before it is joined to a path, and before anything is read or sent.
    let existing = match &args.run {
        Some(run) => crate::agent_run::read(run)?,
        None => None,
    };
    let path = std::path::Path::new(&args.file);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| CliError::Other(format!("{} has no file name", args.file)))?;
    let html = read_effect_source_file(&args.file)?;

    let mut record = None;
    if let Some(run) = &args.run {
        if args.replace {
            // The id the file will have, as the daemon derives it: `html:` and the file's stem.
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let id = format!("{}{stem}", crate::user_effects::USER_EFFECT_PREFIX);
            let listed = api.call("GET", canvas_proto::api::routes::EFFECTS, None)?;
            let exists = listed
                .get("effects")
                .and_then(|v| v.as_array())
                .is_some_and(|list| list.iter().any(|e| str_of(e, "id").eq_ignore_ascii_case(&id)));
            if exists {
                let made = existing.as_ref().and_then(|r| r.made_effect(&id)).map(|m| m.id.clone());
                let Some(made) = made else {
                    return Err(match &existing {
                        Some(record) => not_made_by(record, run, &id),
                        None => CliError::Other(format!("{id} was not made by run {run}; nothing changed")),
                    });
                };
                // The copy goes first: a failed copy sends nothing.
                copy_effect(api, run, &made, false)?;
            }
        }
        let mut started = record_for_write(api, run, existing)?;
        begin_write(&mut started, "import", &file_name)?;
        record = Some(started);
    }
    let body = serde_json::json!({ "file_name": file_name, "html": html, "replace": args.replace }).to_string();
    let answer = match api.call("POST", canvas_proto::api::routes::EFFECTS_IMPORT, Some(&body)) {
        Ok(answer) => answer,
        Err(e) => {
            if let Some(record) = record.as_mut() {
                settle_pending(record, "import", &file_name, &e);
            }
            return Err(e);
        }
    };
    let effect = answer.get("effect");
    let id = effect.and_then(|e| e.get("id")).and_then(|v| v.as_str()).map(str::to_string);
    let name = effect.and_then(|e| e.get("name")).and_then(|v| v.as_str()).unwrap_or("?").to_string();
    let replaced = answer.get("replaced").and_then(|v| v.as_bool()).unwrap_or(false);
    if let Some(mut record) = record {
        // An answer with no id leaves the pending entry: the effect may be there, unnamed.
        let Some(id) = &id else {
            return Err(CliError::Other(format!(
                "the daemon's answer named no effect, so {file_name} is not in the run record; check canvas-rgb effects list"
            )));
        };
        record.note_effect(id);
        record.finish("import", &file_name);
        record.save().map_err(|e| {
            CliError::Other(format!("the effect {id} was imported, but its run record could not be written: {e}"))
        })?;
    }
    let id = id.unwrap_or_else(|| "?".to_string());
    Ok(if json {
        Output::Json(serde_json::json!({
            "saved": true,
            "run": args.run,
            "effect": effect.cloned().unwrap_or(serde_json::Value::Null),
            "replaced": replaced,
        }))
    } else if replaced {
        Output::Text(format!("imported {id} ({name}); it replaced the file of the same name\n"))
    } else {
        Output::Text(format!("imported {id} ({name})\n"))
    })
}

/// `canvas-rgb effects source <effect> [--out <file>]`: an `html:` effect's source, stock ones
/// included. Printed as it is, or written to a new file (an existing file is never written over).
pub fn effects_source(api: &dyn Api, args: &SourceArgs, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT_SOURCE, &args.effect), None)?;
    let Some(source) = answer.get("source").and_then(|v| v.as_str()) else {
        return Err(CliError::Other(format!("the daemon sent no source for {}", args.effect)));
    };
    let Some(out) = &args.out else {
        return Ok(if json { Output::Json(answer.clone()) } else { Output::Text(source.to_string()) });
    };
    write_new_file(out, source.as_bytes())?;
    Ok(if json {
        Output::Json(serde_json::json!({
            "id": args.effect,
            "file_name": answer.get("file_name").cloned().unwrap_or(serde_json::Value::Null),
            "out": out,
            "bytes": source.len(),
        }))
    } else {
        Output::Text(format!("wrote {} bytes of {} to {out}\n", source.len(), args.effect))
    })
}

/// `canvas-rgb effects delete <effect> [--keep-presets] --run <run> [--dry-run]`.
///
/// Refused, before anything is sent, for an effect the run did not import, for an effect any
/// scene still plays, and for an effect a saved stack uses as a layer or as a layer's mask (the
/// scenes and the stacks are named; there is no flag to force it, because those groups and
/// layers would go dark). The effect's whole content is copied into the run's folder, and the
/// delete is saved to the record as pending, before the delete is sent. A dry run runs the checks
/// and sends, copies and writes nothing.
///
/// The scenes and the stacks are read before the delete and the daemon does not refuse: a scene
/// or a stack edited into the effect between that read and the DELETE is not seen. The gap is
/// named in `.build/reports/fixpass-412.md` (item 3, which lives in the main checkout), and a
/// daemon-side refusal is the follow-up.
pub fn effects_delete(api: &dyn Api, args: &EffectDeleteArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let Some(made) = record.made_effect(&args.effect).map(|m| m.id.clone()) else {
        return Err(not_made_by(&record, &args.run, &args.effect));
    };
    let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
    let players: Vec<String> = scenes_of(&list)
        .iter()
        .filter(|scene| scene_plays_effect(scene, &made))
        .map(|scene| format!("\"{}\"", str_of(scene, "name")))
        .collect();
    if !players.is_empty() {
        return Err(CliError::Other(format!(
            "{made} is played by {} {}; nothing deleted. Move those groups to another effect first.",
            if players.len() == 1 { "the scene" } else { "the scenes" },
            players.join(", ")
        )));
    }
    let stackers = stacks_naming_effect(api, &made)?;
    if !stackers.is_empty() {
        return Err(CliError::Other(format!(
            "{made} is a layer or a mask of {} {}; nothing deleted. Change those layers to another effect first.",
            if stackers.len() == 1 { "the stack" } else { "the stacks" },
            stackers.join(", ")
        )));
    }
    if args.dry_run {
        return Ok(effect_deleted_output(&args.run, &made, None, true, json));
    }
    // The copy goes first: the effect is still there if the delete fails.
    copy_effect(api, &args.run, &made, true)?;
    begin_write(&mut record, "effect-delete", &made)?;
    let mut path = effect_route(canvas_proto::api::routes::EFFECT, &made);
    if args.keep_presets {
        path.push_str("?keep_presets=true");
    }
    let answer = match api.call("DELETE", &path, None) {
        Ok(answer) => answer,
        Err(e) => {
            settle_pending(&mut record, "effect-delete", &made, &e);
            return Err(e);
        }
    };
    record.forget_effect(&made);
    if !args.keep_presets {
        record.forget_presets_of(&made);
    }
    record.finish("effect-delete", &made);
    record.save().map_err(|e| {
        CliError::Other(format!("the effect {made} was deleted, but its run record could not be written: {e}"))
    })?;
    Ok(effect_deleted_output(&args.run, &made, Some(&answer), false, json))
}

/// What `effects delete` prints: `deleted html:x (2 presets removed)`, or `would delete html:x`.
pub(super) fn effect_deleted_output(
    run: &str,
    id: &str,
    answer: Option<&serde_json::Value>,
    dry_run: bool,
    json: bool,
) -> Output {
    let removed = answer.and_then(|a| a.get("presets_removed")).and_then(|v| v.as_u64()).unwrap_or(0);
    if json {
        return Output::Json(serde_json::json!({
            "saved": !dry_run,
            "run": run,
            "deleted": id,
            "presets_removed": removed,
        }));
    }
    let said = if dry_run { "would delete" } else { "deleted" };
    let tail = match removed {
        0 => String::new(),
        1 => " (1 preset removed)".to_string(),
        n => format!(" ({n} presets removed)"),
    };
    Output::Text(format!("{said} {id}{tail}\n"))
}

/// `canvas-rgb effects preset list <effect>`: the built-in presets and the user's own.
///
/// The answer must carry the effect's own list: "none of yours" is a list, and a missing or
/// unreadable one is an error rather than an effect that looks presetless.
pub fn preset_list(api: &dyn Api, args: &PresetListArgs, json: bool) -> Result<Output, CliError> {
    let detail = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT, &args.effect), None)?;
    let built_in = detail
        .get("schema")
        .and_then(|schema| schema.get("presets"))
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let user = serde_json::Value::Array(user_presets_of(&detail, "nothing changed")?.clone());
    if json {
        return Ok(Output::Json(serde_json::json!({
            "effect": effect_id_of(&detail, &args.effect),
            "presets": built_in,
            "user_presets": user,
        })));
    }
    Ok(Output::Text(preset_list_text(&built_in, &user)))
}

/// The presets, one per line: where it comes from, its name, and its properties as `key=value`.
pub(super) fn preset_list_text(built_in: &serde_json::Value, user: &serde_json::Value) -> String {
    let mut text = String::new();
    for (source, list) in [("built-in", built_in), ("yours", user)] {
        for preset in list.as_array().into_iter().flatten() {
            let props = preset
                .get("props")
                .and_then(|v| v.as_object())
                .map(|props| {
                    props
                        .iter()
                        .map(|(key, value)| format!("{key}={}", prop_value_text(value)))
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            text.push_str(&format!("{source:<9} {:<40} {props}\n", str_of(preset, "name")));
        }
    }
    if text.is_empty() {
        "no presets\n".to_string()
    } else {
        text
    }
}

/// `canvas-rgb effects preset save <effect> <name> [--prop k=v]... [--run <run>]`.
///
/// The properties are parsed, and checked against the effect's schema, before anything is
/// written. A save is a POST only: a name that already exists (a built-in preset's included) is a
/// `409`, never an overwrite. With `--run` the save is pending in the record before the request
/// goes out and the preset is noted after.
pub fn preset_save(api: &dyn Api, args: &PresetSaveArgs, json: bool) -> Result<Output, CliError> {
    let existing = match &args.run {
        Some(run) => crate::agent_run::read(run)?,
        None => None,
    };
    let pairs = parse_prop_args(&args.props)?;
    let detail = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT, &args.effect), None)?;
    let effect = effect_id_of(&detail, &args.effect);
    let properties = detail
        .get("schema")
        .and_then(|schema| schema.get("properties"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let props = typed_props(&pairs, |key| json_prop_kind(&properties, key))?;
    let name = args.name.trim().to_string();
    let what = format!("{effect}/{name}");

    let mut record = None;
    if let Some(run) = &args.run {
        let mut started = record_for_write(api, run, existing)?;
        begin_write(&mut started, "preset-save", &what)?;
        record = Some(started);
    }
    let body = serde_json::to_string(&canvas_proto::api::PresetCreate { name: name.clone(), props })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let answer = match api.call("POST", &effect_route(canvas_proto::api::routes::EFFECT_PRESETS, &effect), Some(&body)) {
        Ok(answer) => answer,
        Err(e) => {
            if let Some(record) = record.as_mut() {
                settle_pending(record, "preset-save", &what, &e);
            }
            return Err(e);
        }
    };
    if let Some(mut record) = record {
        record.note_preset(&effect, &name);
        record.finish("preset-save", &what);
        record.save().map_err(|e| {
            CliError::Other(format!(
                "the preset \"{name}\" of {effect} was saved, but its run record could not be written: {e}"
            ))
        })?;
    }
    Ok(if json {
        Output::Json(serde_json::json!({
            "saved": true,
            "run": args.run,
            "effect": effect,
            "preset": name,
            "user_presets": answer.get("user_presets").cloned().unwrap_or(serde_json::Value::Null),
        }))
    } else {
        Output::Text(format!("saved preset \"{name}\" of {effect}\n"))
    })
}

/// `canvas-rgb effects preset delete <effect> <name> --run <run> [--dry-run]`.
///
/// Only a preset the run saved may be deleted: any other is refused before anything is sent. The
/// preset is copied whole into the run's folder, and the delete is saved to the record as
/// pending, before the delete is sent. A dry run runs the checks and writes nothing.
pub fn preset_delete(api: &dyn Api, args: &PresetDeleteArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let detail = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT, &args.effect), None)?;
    let effect = effect_id_of(&detail, &args.effect);
    let wanted = args.name.trim();
    let found = detail
        .get("user_presets")
        .and_then(|v| v.as_array())
        .and_then(|list| list.iter().find(|p| str_of(p, "name").eq_ignore_ascii_case(wanted)))
        .cloned();
    let Some(found) = found else {
        return Err(CliError::Other(format!(
            "{effect} has no preset of yours named \"{wanted}\"; nothing changed"
        )));
    };
    let name = str_of(&found, "name").to_string();
    if record.made_preset(&effect, &name).is_none() {
        return Err(not_made_by(&record, &args.run, &format!("the preset \"{name}\" of {effect}")));
    }
    if !args.dry_run {
        let what = format!("{effect}/{name}");
        // The copy goes first: the preset is still there if the delete fails.
        crate::agent_run::save_preset_copy(&args.run, &effect, &found)?;
        begin_write(&mut record, "preset-delete", &what)?;
        if let Err(e) = api.call("DELETE", &preset_route(&effect, &name), None) {
            settle_pending(&mut record, "preset-delete", &what, &e);
            return Err(e);
        }
        record.forget_preset(&effect, &name);
        record.finish("preset-delete", &what);
        record.save().map_err(|e| {
            CliError::Other(format!(
                "the preset \"{name}\" of {effect} was deleted, but its run record could not be written: {e}"
            ))
        })?;
    }
    Ok(if json {
        Output::Json(serde_json::json!({
            "saved": !args.dry_run,
            "run": args.run,
            "deleted": { "effect": effect, "preset": name },
        }))
    } else {
        let said = if args.dry_run { "would delete" } else { "deleted" };
        Output::Text(format!("{said} preset \"{name}\" of {effect}\n"))
    })
}

/// `canvas-rgb effects list`.
pub fn effects_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::EFFECTS, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let active = answer.get("active").and_then(|v| v.as_str()).unwrap_or("");
    let effects = answer
        .get("effects")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut text = String::new();
    for effect in &effects {
        let id = effect.get("id").and_then(|v| v.as_str()).unwrap_or("?");
        let name = effect.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        let favorite = effect.get("favorite").and_then(|v| v.as_bool()).unwrap_or(false);
        let marker = if favorite { "*" } else { " " };
        let active_mark = if id == active { " (active)" } else { "" };
        text.push_str(&format!("{marker} {:<20} {:<14}{active_mark}\n", id, name));
    }
    Ok(Output::Text(text))
}

/// `canvas-rgb effects activate <Name|id> [--<prop> <value>]...`.
pub fn effects_activate(api: &dyn Api, args: &ActivateArgs, json: bool) -> Result<Output, CliError> {
    // The props are parsed against the effect's schema, so a bad value is refused
    // before it reaches the daemon.
    let detail = api.call(
        "GET",
        &format!("{}/{}", canvas_proto::api::routes::EFFECTS, args.effect),
        None,
    )?;
    let schema = detail.get("schema").cloned().unwrap_or(serde_json::Value::Null);
    let properties = schema.get("properties").and_then(|v| v.as_array()).cloned().unwrap_or_default();

    // The groups the effect plays on, by name: with none, every group of the active scene
    // plays it. The `--group` pairs are taken out of the trailing list, so the flag works
    // before and after the properties.
    let (from_props, prop_args) = split_groups(&args.props);
    let mut groups = args.groups.clone();
    groups.extend(from_props);

    let raw = parse_activate_props(&prop_args)?;
    let mut props = serde_json::Map::new();
    for (key, value) in raw {
        let Some(property) = properties.iter().find(|p| p.get("key").and_then(|v| v.as_str()) == Some(key.as_str()))
        else {
            return Err(CliError::Other(format!(
                "{key} is not a property of this effect"
            )));
        };
        let kind = property.get("kind").cloned().unwrap_or(serde_json::Value::Null);
        let kind: canvas_proto::props::PropKind = serde_json::from_value(kind)
            .map_err(|e| CliError::Other(format!("could not read the schema of {key}: {e}")))?;
        let parsed = parse_prop_value(&kind, &value)
            .map_err(|e| CliError::Other(format!("--{key}: {e}")))?;
        props.insert(key, serde_json::to_value(parsed).map_err(|e| CliError::Other(e.to_string()))?);
    }

    let mut body = serde_json::Map::new();
    body.insert("props".into(), serde_json::Value::Object(props));
    if !groups.is_empty() {
        body.insert("groups".into(), serde_json::json!(groups));
    }
    let body = serde_json::Value::Object(body).to_string();
    let answer = api.call(
        "POST",
        &format!("{}/{}/activate", canvas_proto::api::routes::EFFECTS, args.effect),
        Some(&body),
    )?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(format!("activated {}\n", args.effect))
    })
}

/// Runs one `canvas-rgb effects` command.
pub fn run_effects(api: &dyn Api, command: &EffectsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        EffectsCommand::List => effects_list(api, json),
        EffectsCommand::Activate(args) => effects_activate(api, args, json),
        EffectsCommand::Import(args) => effects_import(api, args, json),
        EffectsCommand::Source(args) => effects_source(api, args, json),
        EffectsCommand::Delete(args) => effects_delete(api, args, json),
        EffectsCommand::Preset(PresetCommand::List(args)) => preset_list(api, args, json),
        EffectsCommand::Preset(PresetCommand::Save(args)) => preset_save(api, args, json),
        EffectsCommand::Preset(PresetCommand::Delete(args)) => preset_delete(api, args, json),
        // The binary runs the check itself: it needs no daemon and prints as it goes.
        EffectsCommand::Check(_) => Err(CliError::Other("effects check runs without the daemon".to_string())),
    }
}
