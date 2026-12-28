//! `canvas-rgb effects ...`

use super::*;

/// `canvas-rgb effects ...`
#[derive(Debug, Subcommand)]
pub enum EffectsCommand {
    /// List the effects: the built-ins and the user HTML effects.
    List,
    /// Show one effect: its id, name, favorite, values and presets.
    Show(EffectShowArgs),
    /// Replace an effect's saved values, presets and favorite as a whole from a file.
    Edit(EffectEditArgs),
    /// Set an effect's starting values.
    Defaults(EffectDefaultsArgs),
    /// Mark an effect as a favorite, or remove it.
    Favorite(EffectFavoriteArgs),
    /// Write an effect's library tile as a GIF or a contact sheet PNG.
    Thumbnail(EffectThumbnailArgs),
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
    /// Render an HTML draft headless, and write its loop to a new file.
    Preview(EffectPreviewArgs),
    /// Try a draft on the real lights, or clear it.
    #[command(subcommand)]
    Draft(DraftCommand),
    /// The presets of an effect (#377).
    #[command(subcommand)]
    Preset(PresetCommand),
}

/// `canvas-rgb effects draft ...`: a draft on the lights.
#[derive(Debug, Subcommand)]
pub enum DraftCommand {
    /// Show the draft that is on the lights, if any.
    Show,
    /// Put a draft on the real lights for the lease (15 seconds). It plays on the person's
    /// lights until `effects draft clear` ends it or the lease runs out.
    Set(DraftSetArgs),
    /// End the draft on the lights and put the previous effect back.
    Clear(DraftClearArgs),
}

/// `canvas-rgb effects draft clear [--epoch <epoch>]`
#[derive(Debug, Args)]
pub struct DraftClearArgs {
    /// End only the draft with this epoch (the one `effects draft set --json` reports), leaving
    /// another page's draft running.
    #[arg(long, value_name = "EPOCH")]
    pub epoch: Option<String>,
}

/// `canvas-rgb effects draft set --html|--stack|--pattern <file> [--prop k=v]...`
///
/// Plays on the real lights for the lease (15 seconds), then the previous effect comes back.
/// `effects draft clear` ends it at once.
#[derive(Debug, Args)]
pub struct DraftSetArgs {
    /// The HTML file to put on the lights.
    #[arg(long, value_name = "FILE")]
    pub html: Option<String>,
    /// A JSON file holding a whole stack to put on the lights.
    #[arg(long, value_name = "FILE")]
    pub stack: Option<String>,
    /// A JSON file holding a whole pattern to put on the lights.
    #[arg(long, value_name = "FILE")]
    pub pattern: Option<String>,
    /// A property to run the draft with, as `key=value`. Repeatable; not with `--pattern`.
    #[arg(long = "prop", value_name = "KEY=VALUE")]
    pub props: Vec<String>,
}

/// `canvas-rgb effects show <effect>`
#[derive(Debug, Args)]
pub struct EffectShowArgs {
    /// The effect's id or name.
    pub effect: String,
}

/// `canvas-rgb effects edit <effect> --from <file>`: replaces the saved values, presets and
/// favorite as a whole.
#[derive(Debug, Args)]
pub struct EffectEditArgs {
    /// The effect's id or name.
    pub effect: String,
    /// A JSON file holding the whole effect document, as `effects show <effect> --json` prints it.
    #[arg(long, value_name = "FILE")]
    pub from: String,
}

/// `canvas-rgb effects defaults <effect> --prop k=v...`
#[derive(Debug, Args)]
pub struct EffectDefaultsArgs {
    /// The effect's id or name.
    pub effect: String,
    /// A starting value for the property, as `key=value`. Repeatable; at least one is required.
    #[arg(long = "prop", value_name = "KEY=VALUE", required = true)]
    pub props: Vec<String>,
}

/// `canvas-rgb effects favorite <effect> on|off`
#[derive(Debug, Args)]
pub struct EffectFavoriteArgs {
    /// The effect's id or name.
    pub effect: String,
    /// `on` to mark it a favorite, `off` to remove it.
    #[arg(value_enum)]
    pub state: Switch,
}

/// `canvas-rgb effects thumbnail <effect> --out <file>`
#[derive(Debug, Args)]
pub struct EffectThumbnailArgs {
    /// The effect's id or name.
    pub effect: String,
    /// Write the tile to this new file: `.png` for a contact sheet of its frames, `.gif` for the loop.
    #[arg(long, value_name = "FILE")]
    pub out: String,
}

/// `canvas-rgb effects preview <file.html> [--prop k=v]... [--out <file>]`
#[derive(Debug, Args)]
pub struct EffectPreviewArgs {
    /// The HTML file to preview.
    pub file: String,
    /// A property to render with, as `key=value`. Repeatable.
    #[arg(long = "prop", value_name = "KEY=VALUE")]
    pub props: Vec<String>,
    /// Write the preview to this new file: `.png` for a contact sheet of its frames, `.gif` for the loop.
    #[arg(long, value_name = "FILE")]
    pub out: Option<String>,
}

/// `canvas-rgb effects preset ...` (#377)
#[derive(Debug, Subcommand)]
pub enum PresetCommand {
    /// List an effect's presets: the built-in ones and yours.
    List(PresetListArgs),
    /// Save a new preset of yours: a name and the properties.
    Save(PresetSaveArgs),
    /// Replace a user preset this run saved, keeping a copy of the old one.
    Replace(PresetReplaceArgs),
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

/// `canvas-rgb effects preset replace <effect> <name> [--rename-to <n>] [--prop k=v]... --run <run> [--dry-run]`
#[derive(Debug, Args)]
pub struct PresetReplaceArgs {
    /// The effect's id.
    pub effect: String,
    /// The preset's name.
    pub name: String,
    /// The preset's new name, or leave it out to keep the name.
    #[arg(long, value_name = "NAME")]
    pub rename_to: Option<String>,
    /// A property of the preset, as `key=value`. Repeatable; the preset's values are replaced by these.
    #[arg(long = "prop", value_name = "KEY=VALUE")]
    pub props: Vec<String>,
    /// The run that saved the preset: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Run every check and print what would happen; replace nothing.
    #[arg(long)]
    pub dry_run: bool,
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

/// `canvas-rgb effects delete <effect> [--keep-presets] [--force] --run <run> [--dry-run]` (#377)
#[derive(Debug, Args)]
pub struct EffectDeleteArgs {
    /// The effect's id.
    pub effect: String,
    /// Keep the effect's presets in the library. Without it they go with the effect.
    /// A delete is refused while the effect has starting values or a favorite mark set since the
    /// import.
    #[arg(long)]
    pub keep_presets: bool,
    /// Delete it even though a scene plays it: that group goes dark.
    #[arg(long)]
    pub force: bool,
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
    /// Start from this preset of the effect, built-in or your own, by name. The properties go on
    /// top of it. Works before and after the properties, like `--group`.
    #[arg(long, value_name = "NAME")]
    pub preset: Option<String>,
}

/// The groups named by `--group <name>` in the activate's trailing arguments, and the rest of
/// them.
///
/// The properties are a trailing var arg (everything after the effect), so `--group` can come
/// before or after them: the pairs are taken out of the list, whatever their place.
pub fn split_groups(args: &[String]) -> (Vec<String>, Vec<String>) {
    split_flag(canvas_proto::cli::GROUP_FLAG, args)
}

/// The values of one `--<flag> <value>` in the activate's trailing arguments, and the rest of them.
fn split_flag(flag: &str, args: &[String]) -> (Vec<String>, Vec<String>) {
    let mut found = Vec::new();
    let mut props = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == flag {
            if let Some(value) = rest.next() {
                found.push(value.clone());
                continue;
            }
        }
        // `--group=NAME` is the same flag.
        if let Some(value) = arg.strip_prefix(&format!("{flag}=")) {
            found.push(value.to_string());
            continue;
        }
        props.push(arg.clone());
    }
    (found, props)
}

/// `canvas-rgb effects import <file> [--replace] [--run <run>]`
#[derive(Debug, Args)]
pub struct ImportArgs {
    /// The HTML file to import.
    pub file: String,
    /// Overwrite an effect of the same name. With `--run`, a run may replace only an effect that
    /// same run imported and nobody changed since, and never a file `effects list` does not show:
    /// any other is refused, and the effect's whole content is copied into the
    /// run's folder before the import is sent. Without `--run` this is the plain overwrite a
    /// person at the keyboard uses, with no record and no copy.
    #[arg(long)]
    pub replace: bool,
    /// Import it under this name instead: the effect's title, and the file's name is made from
    /// it. The file you give is left as it is. Use it when an effect already has the file's name.
    #[arg(long, value_name = "NAME", conflicts_with = "replace")]
    pub name: Option<String>,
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

/// True when an effect's answer shows a favorite mark, or a starting value that is not the
/// effect's own default. An answer that cannot be read is an error, never "no".
fn has_settings(detail: &serde_json::Value) -> Result<bool, CliError> {
    let detail: canvas_proto::api::EffectDetail = serde_json::from_value(detail.clone())
        .map_err(|e| CliError::Other(format!("could not read the effect's settings; nothing deleted: {e}")))?;
    let defaults = detail.schema.defaults();
    Ok(detail.favorite || detail.props.iter().any(|(key, value)| defaults.get(key) != Some(value)))
}

/// The effect's source as it is now, to compare with what the run imported. An effect whose
/// source cannot be read is left alone: `tail` says what did not happen.
pub(super) fn source_to_compare(api: &dyn Api, id: &str, tail: &str) -> Result<String, CliError> {
    let answer = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT_SOURCE, id), None)?;
    let source = answer.get("source").and_then(|v| v.as_str()).map(str::to_string);
    source.ok_or_else(|| CliError::Other(format!("could not read the source of {id}; {tail}")))
}

/// The fingerprint of the preset `name`'s props in a `user_presets` answer, when the answer
/// carries that preset with props: what a save or a replace actually saved, never what was sent.
pub(super) fn preset_fingerprint_from(answer: &serde_json::Value, name: &str) -> Option<String> {
    answer
        .get("user_presets")
        .and_then(|v| v.as_array())
        .and_then(|list| list.iter().find(|p| str_of(p, "name").eq_ignore_ascii_case(name)))
        .and_then(|preset| preset.get("props"))
        .map(preset_fingerprint)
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
    // The name the file gets in the folder, which is what the run's record notes.
    let file_name = match &args.name {
        Some(name) => crate::user_effects::file_name_for_name(name).map_err(CliError::Other)?,
        None => file_name,
    };

    let mut record = None;
    let mut replace = args.replace;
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
                let made_entry = existing.as_ref().and_then(|r| r.made_effect(&id)).cloned();
                let Some(made_entry) = made_entry else {
                    return Err(match &existing {
                        Some(record) => not_made_by(record, run, &id),
                        None => CliError::Other(format!("{id} was not made by run {run}; nothing changed")),
                    });
                };
                let made = made_entry.id.clone();
                if made_entry.fingerprint.is_some() || made_entry.changed_by_other {
                    let source = source_to_compare(api, &made, "nothing changed")?;
                    if effect_source_changed(&made_entry, &source) {
                        return Err(CliError::Other(changed_sentence(&made, run, "nothing changed")));
                    }
                }
                // The copy goes first: a failed copy sends nothing.
                copy_effect(api, run, &made, false)?;
            } else {
                // The list leaves out a file that does not load and one added a moment ago. No
                // effect to replace is known, so the daemon is asked for a plain import: it
                // refuses when the folder does hold a file of that name.
                replace = false;
            }
        }
        let mut started = record_for_write(api, run, existing)?;
        begin_write(&mut started, "import", &file_name)?;
        record = Some(started);
    }
    let mut body = serde_json::json!({ "file_name": file_name, "html": html, "replace": replace });
    if let Some(name) = &args.name {
        body["name"] = serde_json::json!(name);
    }
    let body = body.to_string();
    let answer = match api.call("POST", canvas_proto::api::routes::EFFECTS_IMPORT, Some(&body)) {
        Ok(answer) => answer,
        Err(e) => {
            if let Some(record) = record.as_mut() {
                settle_pending(record, "import", &file_name, &e);
            }
            if args.replace && !replace && matches!(&e, CliError::Api { status: 409, .. }) {
                return Err(CliError::Other(format!(
                    "{file_name} is in the effects folder but not among the effects the daemon lists, so it cannot be compared with what run {} imported; nothing changed",
                    args.run.as_deref().unwrap_or_default()
                )));
            }
            if let CliError::Api { status, message, body: Some(answer) } = &e {
                if answer.get("error").and_then(|v| v.as_str()) == Some(canvas_proto::api::error_codes::NAME_TAKEN) {
                    return Err(CliError::Api {
                        status: *status,
                        message: format!("{message} Give yours another one with --name, for example --name \"My effect\"."),
                        body: Some(answer.clone()),
                    });
                }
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
        // When `--name` is given the daemon rewrites the `<title>`, so read back what it saved
        // instead of fingerprinting the original input or computing the title a second time.
        let saved = match &args.name {
            Some(_) => source_to_compare(api, id, "the run record was not finished").map_err(|e| {
                CliError::SavedWithoutRecord(format!(
                    "the effect {id} was imported, but its saved source could not be read back for the run record: {e}"
                ))
            })?,
            None => html,
        };
        record.note_effect(id, Some(crate::agent_run::fingerprint_text(&saved)));
        record.finish("import", &file_name);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the effect {id} was imported, but its run record could not be written: {e}"
            ))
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

/// The two pictures `--out` writes: a looping GIF, or a contact sheet PNG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PictureFormat {
    Gif,
    Png,
}

/// The format an `--out` file name asks for. Any other ending is refused before a request is made.
fn picture_format(out: &str) -> Result<PictureFormat, CliError> {
    let ext = std::path::Path::new(out)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("gif") => Ok(PictureFormat::Gif),
        Some("png") => Ok(PictureFormat::Png),
        _ => Err(CliError::Other(format!("{out} must end in .png or .gif"))),
    }
}

/// Refuses an `--out` file that is already there, before a request is made. The write itself
/// reserves the file again, so a file created while the request ran is never overwritten either.
pub(super) fn check_new_out(out: &str) -> Result<(), CliError> {
    if std::path::Path::new(out).exists() {
        return Err(CliError::Other(format!("{out} already exists; pick another file name")));
    }
    Ok(())
}

/// The width, height and frame count of a thumbnail body, refusing a malformed one.
fn tile_dims(body: &[u8]) -> Result<(usize, usize, usize), String> {
    if body.len() < 6 {
        return Err("it is shorter than its 6-byte header".to_string());
    }
    let w = u16::from_le_bytes([body[0], body[1]]) as usize;
    let h = u16::from_le_bytes([body[2], body[3]]) as usize;
    let frames = u16::from_le_bytes([body[4], body[5]]) as usize;
    if w == 0 || h == 0 || frames == 0 {
        return Err("its header names an empty size or no frames".to_string());
    }
    let frame_bytes = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| "its size overflows".to_string())?;
    let expected = frames
        .checked_mul(frame_bytes)
        .and_then(|n| n.checked_add(6))
        .ok_or_else(|| "its size overflows".to_string())?;
    if body.len() != expected {
        return Err(format!(
            "it holds {} bytes, not the {expected} its header names",
            body.len()
        ));
    }
    Ok((w, h, frames))
}

/// Writes a thumbnail body as a GIF or a contact sheet PNG into a brand-new file. An existing
/// file is never written over; a file reserved here is removed if the encoder fails.
fn write_picture(out: &str, format: PictureFormat, body: &[u8]) -> Result<(usize, usize, usize), CliError> {
    let dims = tile_dims(body)
        .map_err(|e| CliError::Other(format!("the daemon sent a thumbnail that is not in the tile format: {e}")))?;
    write_new_file(out, &[])?;
    let path = std::path::Path::new(out);
    let written = match format {
        PictureFormat::Gif => write_tile_gif(path, body),
        PictureFormat::Png => write_tile_sheet(path, body),
    };
    if let Err(e) = written {
        let _ = std::fs::remove_file(path);
        return Err(CliError::Other(e));
    }
    Ok(dims)
}

/// `--prop` pairs typed against an HTML draft's own schema. With no pairs the file is not
/// parsed here: the daemon does that and its refusal names what is wrong with the file.
fn html_props(html: &str, prop_args: &[String]) -> Result<canvas_proto::props::Props, CliError> {
    let pairs = parse_prop_args(prop_args)?;
    if pairs.is_empty() {
        return Ok(canvas_proto::props::Props::new());
    }
    let effect = canvas_html::HtmlEffect::from_source("draft", html, &canvas_proto::props::Props::new())
        .map_err(|e| CliError::Other(crate::user_effects::load_error_sentence(&e.to_string())))?;
    let schema = effect.schema();
    let props = typed_props(&pairs, |key| {
        Ok(schema.properties.iter().find(|p| p.key == key).map(|p| p.kind.clone()))
    })?;
    Ok(props)
}

/// `--prop <layer>.<key>` pairs for a stack draft, typed against the schema of the effect on
/// that layer. The layer's effect is read through the daemon, so a missing effect's refusal
/// reaches the person whole.
fn stack_props(
    api: &dyn Api,
    pairs: &[(String, String)],
    stack: &serde_json::Value,
) -> Result<canvas_proto::props::Props, CliError> {
    if pairs.is_empty() {
        return Ok(canvas_proto::props::Props::new());
    }
    let layers = stack
        .get("layers")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let mut schemas: BTreeMap<String, Vec<serde_json::Value>> = BTreeMap::new();
    for (key, _) in pairs {
        let (layer_id, _) = key.split_once('.').ok_or_else(|| {
            CliError::Other(format!(
                "{key} is not a property of a layer in this stack; write it as <layer>.<key>"
            ))
        })?;
        let layer = layers
            .iter()
            .find(|layer| str_of(layer, "id") == layer_id)
            .ok_or_else(|| CliError::Other(format!("{key}: this stack has no layer {layer_id}")))?;
        let effect = str_of(layer, "effect").to_string();
        if let std::collections::btree_map::Entry::Vacant(entry) = schemas.entry(effect.clone()) {
            let detail = api.call(
                "GET",
                &effect_route(canvas_proto::api::routes::EFFECT, &effect),
                None,
            )?;
            let properties = detail
                .get("schema")
                .and_then(|schema| schema.get("properties"))
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            entry.insert(properties);
        }
    }
    let props = typed_props(pairs, |key| {
        let (layer_id, prop) = key.split_once('.').ok_or_else(|| {
            format!("{key} is not a property of a layer in this stack; write it as <layer>.<key>")
        })?;
        let layer = layers
            .iter()
            .find(|layer| str_of(layer, "id") == layer_id)
            .ok_or_else(|| format!("{key}: this stack has no layer {layer_id}"))?;
        let effect = str_of(layer, "effect");
        let properties = schemas.get(effect).expect("the layer's schema was read");
        json_prop_kind(properties, prop)
    })?;
    Ok(props)
}

/// `canvas-rgb effects show <effect>`: the effect's id, name, favorite, values and presets.
pub fn effects_show(api: &dyn Api, args: &EffectShowArgs, json: bool) -> Result<Output, CliError> {
    let detail = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT, &args.effect), None)?;
    if json {
        return Ok(Output::Json(detail));
    }
    let schema = detail.get("schema").cloned().unwrap_or(serde_json::Value::Null);
    let id = effect_id_of(&detail, &args.effect);
    let name = str_of(&schema, "name");
    let favorite = detail.get("favorite").and_then(|v| v.as_bool()).unwrap_or(false);
    let mut text = String::new();
    text.push_str(&format!("id          {id}\n"));
    text.push_str(&format!("name        {name}\n"));
    if let Some(description) = schema.get("description").and_then(|v| v.as_str()).filter(|d| !d.is_empty()) {
        text.push_str(&format!("description {description}\n"));
    }
    text.push_str(&format!("favorite    {}\n", if favorite { "yes" } else { "no" }));
    let props = props_line(detail.get("props"));
    text.push_str(&format!("props       {props}\n"));
    for preset in schema.get("presets").and_then(|v| v.as_array()).into_iter().flatten() {
        text.push_str(&format!("built-in    {}\n", str_of(preset, "name")));
    }
    for preset in detail.get("user_presets").and_then(|v| v.as_array()).into_iter().flatten() {
        text.push_str(&format!("yours       {}\n", str_of(preset, "name")));
    }
    Ok(Output::Text(text))
}

/// A props object as `key=value` pairs, or `none`.
fn props_line(props: Option<&serde_json::Value>) -> String {
    let list: Vec<String> = props
        .and_then(|v| v.as_object())
        .into_iter()
        .flatten()
        .map(|(key, value)| format!("{key}={}", prop_value_text(value)))
        .collect();
    if list.is_empty() {
        "none".to_string()
    } else {
        list.join(" ")
    }
}

/// `canvas-rgb effects edit <effect> --from <file>`: replaces the effect's saved values, presets
/// and favorite as a whole with the document in the file.
pub fn effects_edit(api: &dyn Api, args: &EffectEditArgs, json: bool) -> Result<Output, CliError> {
    let document = read_json_document(&args.from)?;
    let body = document.to_string();
    let answer = api.call(
        "PUT",
        &effect_route(canvas_proto::api::routes::EFFECT, &args.effect),
        Some(&body),
    )?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let id = answer.get("id").and_then(|v| v.as_str()).unwrap_or(&args.effect);
        Output::Text(format!("saved {id}\n"))
    })
}

/// `canvas-rgb effects defaults <effect> --prop k=v...`: sets the effect's starting values.
pub fn effects_defaults(api: &dyn Api, args: &EffectDefaultsArgs, json: bool) -> Result<Output, CliError> {
    if args.props.is_empty() {
        return Err(CliError::Other("give at least one --prop key=value".to_string()));
    }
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
    let body = serde_json::to_string(&props).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call(
        "PATCH",
        &effect_route(canvas_proto::api::routes::EFFECT_DEFAULTS, &effect),
        Some(&body),
    )?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let id = answer.get("id").and_then(|v| v.as_str()).unwrap_or(&effect);
        Output::Text(format!("set starting values of {id}\n"))
    })
}

/// `canvas-rgb effects favorite <effect> on|off`.
pub fn effects_favorite(api: &dyn Api, args: &EffectFavoriteArgs, json: bool) -> Result<Output, CliError> {
    let favorite = args.state.is_on();
    let body = serde_json::to_string(&canvas_proto::api::SetFavorite { favorite })
        .map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call(
        "PUT",
        &effect_route(canvas_proto::api::routes::EFFECT_FAVORITE, &args.effect),
        Some(&body),
    )?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let id = answer.get("id").and_then(|v| v.as_str()).unwrap_or(&args.effect);
        if favorite {
            Output::Text(format!("marked {id} as a favorite\n"))
        } else {
            Output::Text(format!("removed {id} from favorites\n"))
        }
    })
}

/// `canvas-rgb effects thumbnail <effect> --out <file>`: the library tile as a GIF loop or a
/// contact sheet PNG, written to a new file.
pub fn effects_thumbnail(api: &dyn Api, args: &EffectThumbnailArgs, json: bool) -> Result<Output, CliError> {
    let format = picture_format(&args.out)?;
    check_new_out(&args.out)?;
    let body = api.bytes(&effect_route(canvas_proto::api::routes::EFFECT_THUMBNAIL, &args.effect))?;
    let (width, height, frames) = write_picture(&args.out, format, &body)?;
    let format_name = match format {
        PictureFormat::Gif => "gif",
        PictureFormat::Png => "png",
    };
    Ok(if json {
        Output::Json(serde_json::json!({
            "effect": args.effect,
            "out": args.out,
            "format": format_name,
            "width": width,
            "height": height,
            "frames": frames,
            "bytes": body.len(),
        }))
    } else {
        let what = match format {
            PictureFormat::Gif => "GIF",
            PictureFormat::Png => "contact sheet PNG",
        };
        Output::Text(format!(
            "wrote {frames} frames of {} to {} ({what})\n",
            args.effect, args.out
        ))
    })
}

/// `canvas-rgb effects preview <file.html> [--prop k=v]... [--out <file>]`: renders a draft
/// headless through the daemon, and writes its loop as a GIF or a contact sheet PNG.
pub fn effects_preview(api: &dyn Api, args: &EffectPreviewArgs, json: bool) -> Result<Output, CliError> {
    let format = match &args.out {
        Some(out) => {
            let format = picture_format(out)?;
            check_new_out(out)?;
            Some(format)
        }
        None => None,
    };
    let html = read_effect_source_file(&args.file).map_err(CliError::Other)?;
    let props = html_props(&html, &args.props)?;
    let request = canvas_proto::api::EffectPreviewRequest { html, props };
    let body = serde_json::to_string(&request).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = api.call("POST", canvas_proto::api::routes::EFFECT_PREVIEW, Some(&body))?;
    let Some(out) = &args.out else {
        return Ok(if json {
            Output::Json(answer)
        } else {
            Output::Text(preview_text(&answer, None, None))
        });
    };
    let format = format.expect("checked when --out was given");
    let encoded = answer.get("thumbnail").and_then(|v| v.as_str()).ok_or_else(|| {
        CliError::Other("the daemon's preview carried no thumbnail; nothing was written".to_string())
    })?;
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).map_err(|e| {
        CliError::Other(format!(
            "the daemon's preview thumbnail could not be decoded: {e}; nothing was written"
        ))
    })?;
    let dims = write_picture(out, format, &bytes)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(preview_text(&answer, Some(out), Some(dims)))
    })
}

/// What `effects preview` prints: the draft's schema name and id, its source hash, the picture
/// written when one was, and every warning and runtime error the daemon reported.
fn preview_text(answer: &serde_json::Value, out: Option<&str>, dims: Option<(usize, usize, usize)>) -> String {
    let schema = answer.get("schema").cloned().unwrap_or(serde_json::Value::Null);
    let mut text = String::new();
    text.push_str(&format!("id          {}\n", str_of(&schema, "id")));
    text.push_str(&format!("name        {}\n", str_of(&schema, "name")));
    text.push_str(&format!("hash        {}\n", str_of(answer, "source_hash")));
    if let Some((w, h, frames)) = dims {
        text.push_str(&format!("thumbnail   {w}x{h}, {frames} frames\n"));
    }
    if let Some(out) = out {
        text.push_str(&format!("out         {out}\n"));
    }
    for warning in answer.get("warnings").and_then(|v| v.as_array()).into_iter().flatten() {
        if let Some(warning) = warning.as_str() {
            text.push_str(&format!("warning     {warning}\n"));
        }
    }
    for error in answer.get("errors").and_then(|v| v.as_array()).into_iter().flatten() {
        let message = str_of(error, "message");
        match (
            error.get("line").and_then(|v| v.as_u64()),
            error.get("column").and_then(|v| v.as_u64()),
        ) {
            (Some(line), Some(column)) => text.push_str(&format!("error       {line}:{column} {message}\n")),
            (Some(line), None) => text.push_str(&format!("error       line {line} {message}\n")),
            _ => text.push_str(&format!("error       {message}\n")),
        }
    }
    text
}

/// `canvas-rgb effects draft show`.
pub fn draft_show(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let status = api.call("GET", canvas_proto::api::routes::EFFECT_DRAFT, None)?;
    Ok(if json {
        Output::Json(status)
    } else {
        Output::Text(draft_status_text(&status))
    })
}

/// Milliseconds as seconds: `15 s` for a whole number, `14.5 s` otherwise.
fn seconds_text(ms: u64) -> String {
    if ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{:.1} s", ms as f64 / 1000.0)
    }
}

/// The draft's status as plain text.
fn draft_status_text(status: &serde_json::Value) -> String {
    let active = status.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
    if !active {
        return match status.get("note").and_then(|v| v.as_str()) {
            Some(note) => format!("no draft on the lights: {note}\n"),
            None => "no draft on the lights\n".to_string(),
        };
    }
    let id = str_of(status, "id");
    let remaining = status.get("lease_remaining_ms").and_then(|v| v.as_u64()).unwrap_or(0);
    let lease = status.get("lease_ms").and_then(|v| v.as_u64()).unwrap_or(0);
    let mut text = format!("id          {id}\n");
    text.push_str(&format!(
        "lease       {} left of {}\n",
        seconds_text(remaining),
        seconds_text(lease)
    ));
    text.push_str(&format!("props       {}\n", props_line(status.get("props"))));
    if let Some(note) = status.get("note").and_then(|v| v.as_str()) {
        text.push_str(&format!("note        {note}\n"));
    }
    text
}

/// `canvas-rgb effects draft set --html|--stack|--pattern <file> [--prop k=v]...`. Plays on the
/// real lights for the lease (`DRAFT_LEASE`); the reply says how long and how to end it.
pub fn draft_set(api: &dyn Api, args: &DraftSetArgs, json: bool) -> Result<Output, CliError> {
    let chosen = usize::from(args.html.is_some())
        + usize::from(args.stack.is_some())
        + usize::from(args.pattern.is_some());
    if chosen == 0 {
        return Err(CliError::Other("give one of --html, --stack or --pattern".to_string()));
    }
    if chosen > 1 {
        return Err(CliError::Other(
            "give one of --html, --stack or --pattern, not more than one".to_string(),
        ));
    }
    let pairs = parse_prop_args(&args.props)?;
    let request = if let Some(file) = &args.html {
        let html = read_effect_source_file(file).map_err(CliError::Other)?;
        let props = html_props(&html, &args.props)?;
        canvas_proto::api::DraftRequest { html, stack: None, pattern: None, epoch: None, seq: None, props }
    } else if let Some(file) = &args.stack {
        let document = read_json_document(file)?;
        let stack: canvas_proto::stack::Stack = serde_json::from_value(document.clone())
            .map_err(|e| CliError::Other(format!("{file} is not a stack: {e}")))?;
        let props = stack_props(api, &pairs, &document)?;
        canvas_proto::api::DraftRequest {
            html: String::new(),
            stack: Some(stack),
            pattern: None,
            epoch: Some(new_epoch()),
            seq: Some(1),
            props,
        }
    } else if let Some(file) = &args.pattern {
        if !args.props.is_empty() {
            return Err(CliError::Other(
                "a pattern has no properties; do not give --prop with --pattern".to_string(),
            ));
        }
        let document = read_json_document(file)?;
        let pattern: canvas_proto::pattern::Pattern = serde_json::from_value(document)
            .map_err(|e| CliError::Other(format!("{file} is not a pattern: {e}")))?;
        canvas_proto::api::DraftRequest {
            html: String::new(),
            stack: None,
            pattern: Some(pattern),
            epoch: Some(new_epoch()),
            seq: Some(1),
            props: canvas_proto::props::Props::new(),
        }
    } else {
        unreachable!("exactly one draft source was chosen");
    };
    let body = serde_json::to_string(&request).map_err(|e| CliError::Other(e.to_string()))?;
    let status = api.call("PUT", canvas_proto::api::routes::EFFECT_DRAFT, Some(&body))?;
    if status.get("applied").and_then(|v| v.as_bool()) == Some(false) {
        // The answer's `note` is about how the last draft ended, so it is no reason for this one.
        return Err(CliError::Other(
            "the daemon did not apply the draft: another draft holds the lights; nothing changed".to_string(),
        ));
    }
    Ok(if json {
        Output::Json(status)
    } else {
        let active = status.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
        if !active {
            return Ok(Output::Text(draft_status_text(&status)));
        }
        let id = str_of(&status, "id");
        let lease = status.get("lease_ms").and_then(|v| v.as_u64()).unwrap_or(0);
        let lease_text = if lease.is_multiple_of(1000) {
            format!("{}", lease / 1000)
        } else {
            format!("{:.1}", lease as f64 / 1000.0)
        };
        let epoch = status
            .get("epoch")
            .and_then(|v| v.as_str())
            .map(|epoch| format!(" (epoch {epoch}; effects draft clear --epoch {epoch} ends only this draft)"))
            .unwrap_or_default();
        return Ok(Output::Text(format!(
            "draft {id} on the lights for up to {lease_text} s; canvas-rgb effects draft clear ends it{epoch}\n"
        )));
    })
}

/// `canvas-rgb effects draft clear [--epoch <epoch>]`: ends the draft and puts the previous
/// effect back; with an epoch, only that draft ends.
pub fn draft_clear(api: &dyn Api, epoch: Option<&str>, json: bool) -> Result<Output, CliError> {
    let path = match epoch {
        Some(epoch) => format!("{}?epoch={}", canvas_proto::api::routes::EFFECT_DRAFT, path_segment(epoch)),
        None => canvas_proto::api::routes::EFFECT_DRAFT.to_string(),
    };
    let status = api.call("DELETE", &path, None)?;
    if epoch.is_some() && status.get("applied").and_then(|v| v.as_bool()) == Some(false) {
        let another = status.get("active").and_then(|v| v.as_bool()) == Some(true);
        let message = if another {
            "the draft on the lights belongs to another page; nothing was cleared"
        } else {
            "no draft with that epoch is on the lights; nothing was cleared"
        };
        return Err(CliError::Refused {
            message: message.to_string(),
            body: status,
        });
    }
    Ok(if json {
        Output::Json(status)
    } else {
        match status.get("note").and_then(|v| v.as_str()) {
            Some(note) => Output::Text(format!("draft cleared; {note}\n")),
            None => Output::Text("draft cleared\n".to_string()),
        }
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

/// `canvas-rgb effects delete <effect> [--keep-presets] [--force] --run <run> [--dry-run]`.
///
/// Refused, before anything is sent, for an effect the run did not import, for an effect any
/// scene still plays unless `--force` is given, and for an effect a saved stack uses as a layer
/// or as a layer's mask (the scenes and the stacks are named; there is no flag to force the
/// stack case, because that stack would play without it). With `--force` the search for played
/// scenes is skipped and the delete carries the API's own `force`: the scenes that play it go
/// dark. The effect's whole content is copied into the run's folder, and the delete is saved to
/// the record as pending, before the delete is sent. A dry run runs the checks and sends, copies
/// and writes nothing.
///
/// The daemon refuses a scene that plays the effect with 409 unless the request carries
/// `force`: a scene edited to play it between the read here and the DELETE is refused there,
/// never deleted silently.
pub fn effects_delete(api: &dyn Api, args: &EffectDeleteArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let Some(made_entry) = record.made_effect(&args.effect).cloned() else {
        return Err(not_made_by(&record, &args.run, &args.effect));
    };
    let made = made_entry.id.clone();
    if !args.force {
        let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
        let players: Vec<String> = scenes_of(&list)
            .iter()
            .filter(|scene| scene_plays_effect(scene, &made))
            .map(|scene| format!("\"{}\"", str_of(scene, "name")))
            .collect();
        if !players.is_empty() {
            return Err(CliError::Other(format!(
                "{made} is played by {} {}; nothing deleted. Use --force to delete it anyway.",
                if players.len() == 1 { "the scene" } else { "the scenes" },
                players.join(", ")
            )));
        }
    }
    let stackers = stacks_naming_effect(api, &made)?;
    if !stackers.is_empty() {
        return Err(CliError::Other(format!(
            "{made} is a layer or a mask of {} {}; nothing deleted. Change those layers to another effect first.",
            if stackers.len() == 1 { "the stack" } else { "the stacks" },
            stackers.join(", ")
        )));
    }
    // #856: an effect the run imported may still not be the run's to delete. Its source is
    // compared with what the run imported, and its user presets with what the run saved:
    // a preset someone else saved, or changed since, is named and the delete refused unless
    // `--keep-presets` leaves it behind. An older record, with no fingerprints to compare,
    // checks neither, as before.
    // A source that cannot be read stops the delete: nothing says it is still the run's.
    let checked = made_entry.fingerprint.is_some()
        || made_entry.changed_by_other
        || record.presets.iter().any(|p| {
            p.effect.eq_ignore_ascii_case(&made) && (p.fingerprint.is_some() || p.changed_by_other)
        });
    if checked {
        let source = source_to_compare(api, &made, "nothing deleted")?;
        if effect_source_changed(&made_entry, &source) {
            return Err(CliError::Other(changed_sentence(&made, &args.run, "nothing deleted")));
        }
        let detail = api.call("GET", &effect_route(canvas_proto::api::routes::EFFECT, &made), None)?;
        // The delete also clears the starting values and the favourite mark. An import starts
        // with neither, so one that is there was set since.
        if made_entry.fingerprint.is_some() && has_settings(&detail)? {
            return Err(CliError::Other(format!(
                "{made} has starting values or a favorite mark set since run {} imported it; nothing deleted. \
                 Whoever set them can delete it in the app.",
                args.run
            )));
        }
        if !args.keep_presets {
            let held: Vec<String> = user_presets_of(&detail, "nothing deleted")?
                .iter()
                .filter(|preset| {
                    let preset_name = str_of(preset, "name");
                    match record.made_preset(&made, preset_name) {
                        None => true,
                        Some(made_preset) => {
                            let props = preset.get("props").cloned().unwrap_or(serde_json::Value::Null);
                            preset_changed(made_preset, &props)
                        }
                    }
                })
                .map(|preset| format!("\"{}\"", str_of(preset, "name")))
                .collect();
            if !held.is_empty() {
                return Err(CliError::Other(format!(
                    "{made} has the user presets {} that are not what run {} saved; nothing deleted. \
                     Use --keep-presets to delete the effect and keep them.",
                    held.join(", "),
                    args.run
                )));
            }
        }
    }
    if args.dry_run {
        return Ok(effect_deleted_output(&args.run, &made, None, true, json));
    }
    // The copy goes first: the effect is still there if the delete fails.
    copy_effect(api, &args.run, &made, true)?;
    begin_write(&mut record, "effect-delete", &made)?;
    let mut path = effect_route(canvas_proto::api::routes::EFFECT, &made);
    if args.keep_presets && args.force {
        path.push_str("?keep_presets=true&force=true");
    } else if args.keep_presets {
        path.push_str("?keep_presets=true");
    } else if args.force {
        path.push_str("?force=true");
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
        CliError::SavedWithoutRecord(format!(
            "the effect {made} was deleted, but its run record could not be written: {e}"
        ))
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

/// `canvas-rgb effects preset replace <effect> <name> [--rename-to <n>] [--prop k=v]... --run <run> [--dry-run]`.
///
/// Only a preset the run saved may be replaced. The `expected` values are the preset it just
/// read, so a change made in another window is the daemon's `409` and nothing is lost. The old
/// preset is copied whole into the run's folder, and the replace is saved to the record as
/// pending, before the PUT is sent. A dry run runs the checks, sends no PUT, copies nothing and
/// writes nothing.
pub fn preset_replace(api: &dyn Api, args: &PresetReplaceArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let pairs = parse_prop_args(&args.props)?;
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
    let Some(made_preset) = record.made_preset(&effect, &name).cloned() else {
        return Err(not_made_by(&record, &args.run, &format!("the preset \"{name}\" of {effect}")));
    };
    let found_props = found.get("props").cloned().unwrap_or(serde_json::Value::Null);
    if preset_changed(&made_preset, &found_props) {
        return Err(CliError::Other(changed_sentence(
            &format!("the preset \"{name}\" of {effect}"),
            &args.run,
            "nothing changed",
        )));
    }
    let properties = detail
        .get("schema")
        .and_then(|schema| schema.get("properties"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let props = typed_props(&pairs, |key| json_prop_kind(&properties, key))?;
    let expected: canvas_proto::props::Props =
        serde_json::from_value(found.get("props").cloned().unwrap_or(serde_json::Value::Null))
            .map_err(|e| CliError::Other(format!("could not read the preset's values; nothing changed: {e}")))?;
    let rename_trimmed = args.rename_to.as_deref().map(str::trim).map(str::to_string);
    let renamed = rename_trimmed.is_some();
    // The daemon's own rules for the new name, so a dry run refuses what the write would.
    if let Some(new_name) = &rename_trimmed {
        crate::api::effects::clean_preset_name(new_name).map_err(|e| CliError::Other(format!("{}; nothing changed", e.message)))?;
        let taken = |list: Option<&serde_json::Value>| {
            list.and_then(|v| v.as_array()).is_some_and(|presets| {
                presets.iter().map(|p| str_of(p, "name")).any(|n| n.eq_ignore_ascii_case(new_name) && n != name)
            })
        };
        if taken(detail.pointer("/schema/presets")) || taken(detail.get("user_presets")) {
            return Err(CliError::Other(format!("{new_name} is already a preset of this effect; nothing changed")));
        }
    }
    let preview_name = rename_trimmed.clone().unwrap_or_else(|| name.clone());
    let what = format!("{effect}/{name}");
    if args.dry_run {
        return Ok(preset_replaced_output(
            PresetReplaced {
                run: &args.run,
                effect: &effect,
                old_name: &name,
                new_name: &preview_name,
                renamed,
                answer: None,
                dry_run: true,
            },
            json,
        ));
    }
    // The copy goes first: the old preset is still there if the replace fails.
    crate::agent_run::save_preset_copy(&args.run, &effect, &found)?;
    begin_write(&mut record, "preset-replace", &what)?;
    let request = canvas_proto::api::PresetReplace {
        rename_to: args.rename_to.clone(),
        props,
        expected,
    };
    let body = serde_json::to_string(&request).map_err(|e| CliError::Other(e.to_string()))?;
    let answer = match api.call("PUT", &preset_route(&effect, &name), Some(&body)) {
        Ok(answer) => answer,
        Err(e) => {
            settle_pending(&mut record, "preset-replace", &what, &e);
            return Err(e);
        }
    };
    let new_name = match &rename_trimmed {
        Some(to) => answer
            .get("user_presets")
            .and_then(|v| v.as_array())
            .and_then(|list| list.iter().find(|p| str_of(p, "name").eq_ignore_ascii_case(to)))
            .map(|p| str_of(p, "name").to_string())
            .unwrap_or_else(|| to.clone()),
        None => name.clone(),
    };
    let fingerprint = preset_fingerprint_from(&answer, &new_name);
    if new_name != name {
        record.forget_preset(&effect, &name);
        record.note_preset(&effect, &new_name, fingerprint);
    } else if fingerprint.is_some() {
        // The fingerprint follows every successful replace, or a later delete would compare
        // against the props this replace just overwrote.
        record.note_preset(&effect, &new_name, fingerprint);
    }
    record.finish("preset-replace", &what);
    record.save().map_err(|e| {
        CliError::SavedWithoutRecord(format!(
            "the preset \"{name}\" of {effect} was replaced, but its run record could not be written: {e}"
        ))
    })?;
    Ok(preset_replaced_output(
        PresetReplaced {
            run: &args.run,
            effect: &effect,
            old_name: &name,
            new_name: &new_name,
            renamed,
            answer: Some(&answer),
            dry_run: false,
        },
        json,
    ))
}

/// What a `preset replace` did, for [`preset_replaced_output`].
struct PresetReplaced<'a> {
    run: &'a str,
    effect: &'a str,
    old_name: &'a str,
    new_name: &'a str,
    renamed: bool,
    answer: Option<&'a serde_json::Value>,
    dry_run: bool,
}

/// What `effects preset replace` prints.
fn preset_replaced_output(done: PresetReplaced<'_>, json: bool) -> Output {
    if json {
        return Output::Json(serde_json::json!({
            "saved": !done.dry_run,
            "run": done.run,
            "effect": done.effect,
            "preset": done.old_name,
            "renamed_to": if done.renamed {
                serde_json::Value::String(done.new_name.to_string())
            } else {
                serde_json::Value::Null
            },
            "user_presets": done
                .answer
                .and_then(|a| a.get("user_presets").cloned())
                .unwrap_or(serde_json::Value::Null),
        }));
    }
    let said = if done.dry_run { "would replace" } else { "replaced" };
    let rename_tail = if done.renamed {
        format!(" as \"{}\"", done.new_name)
    } else {
        String::new()
    };
    Output::Text(format!(
        "{said} preset \"{}\" of {}{rename_tail}\n",
        done.old_name, done.effect
    ))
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
        let fingerprint = preset_fingerprint_from(&answer, &name);
        record.note_preset(&effect, &name, fingerprint);
        record.finish("preset-save", &what);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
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
    let Some(made_preset) = record.made_preset(&effect, &name).cloned() else {
        return Err(not_made_by(&record, &args.run, &format!("the preset \"{name}\" of {effect}")));
    };
    let found_props = found.get("props").cloned().unwrap_or(serde_json::Value::Null);
    if preset_changed(&made_preset, &found_props) {
        return Err(CliError::Other(changed_sentence(
            &format!("the preset \"{name}\" of {effect}"),
            &args.run,
            "nothing deleted",
        )));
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
            CliError::SavedWithoutRecord(format!(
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
        &format!("{}/{}", canvas_proto::api::routes::EFFECTS, path_segment(&args.effect)),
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
    // `--preset` is taken out the same way. A property an effect calls `preset` or `group` is set
    // with `effects defaults --prop` or `scenes group props --prop`.
    let (from_props, prop_args) = split_flag("--preset", &prop_args);
    // A preset given twice, trailing or once as the named flag and once trailing, is refused
    // rather than silently taking the last one (#913).
    if from_props.len() > 1 || (from_props.len() == 1 && args.preset.is_some()) {
        return Err(CliError::Other(
            "--preset is given twice; give each property once".to_string(),
        ));
    }
    let preset = from_props.first().or(args.preset.as_ref());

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
    if let Some(preset) = preset {
        body.insert("preset".into(), serde_json::json!(preset));
    }
    let body = serde_json::Value::Object(body).to_string();
    let answer = api.call(
        "POST",
        &format!("{}/{}/activate", canvas_proto::api::routes::EFFECTS, path_segment(&args.effect)),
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
        EffectsCommand::Show(args) => effects_show(api, args, json),
        EffectsCommand::Edit(args) => effects_edit(api, args, json),
        EffectsCommand::Defaults(args) => effects_defaults(api, args, json),
        EffectsCommand::Favorite(args) => effects_favorite(api, args, json),
        EffectsCommand::Thumbnail(args) => effects_thumbnail(api, args, json),
        EffectsCommand::Activate(args) => effects_activate(api, args, json),
        EffectsCommand::Import(args) => effects_import(api, args, json),
        EffectsCommand::Source(args) => effects_source(api, args, json),
        EffectsCommand::Delete(args) => effects_delete(api, args, json),
        EffectsCommand::Preview(args) => effects_preview(api, args, json),
        EffectsCommand::Draft(DraftCommand::Show) => draft_show(api, json),
        EffectsCommand::Draft(DraftCommand::Set(args)) => draft_set(api, args, json),
        EffectsCommand::Draft(DraftCommand::Clear(args)) => draft_clear(api, args.epoch.as_deref(), json),
        EffectsCommand::Preset(PresetCommand::List(args)) => preset_list(api, args, json),
        EffectsCommand::Preset(PresetCommand::Save(args)) => preset_save(api, args, json),
        EffectsCommand::Preset(PresetCommand::Replace(args)) => preset_replace(api, args, json),
        EffectsCommand::Preset(PresetCommand::Delete(args)) => preset_delete(api, args, json),
        // The binary runs the check itself: it needs no daemon and prints as it goes.
        EffectsCommand::Check(_) => Err(CliError::Other("effects check runs without the daemon".to_string())),
    }
}
