//! `canvas-rgb stacks ...`

use super::*;

/// `canvas-rgb stacks ...`
#[derive(Debug, Subcommand)]
pub enum StacksCommand {
    /// List the saved stacks.
    List,
    /// Show one stack and what each of its layers is doing.
    Show(StackShowArgs),
    /// Save a stack from a file: create it, or replace it.
    Save(StackSaveArgs),
    /// Export a stack and its user HTML effects as one `.canvas-stack.json` file.
    ///
    /// It lists your effects that go into the file. Share a downloaded effect only if its author
    /// allows it.
    Export(StackExportArgs),
    /// Import a `.canvas-stack.json` stack file.
    ///
    /// Replacing something that is playing changes the lights at once.
    Import(StackImportArgs),
    /// Delete a stack this run made.
    Delete(StackDeleteArgs),
    /// The builder's live preview, on its own engine.
    #[command(subcommand)]
    Preview(StacksPreviewCommand),
}

/// `canvas-rgb stacks preview ...`
#[derive(Debug, Subcommand)]
pub enum StacksPreviewCommand {
    /// Show a stack on the preview engine, on the group it is tuned for.
    ///
    /// The preview has no lease: it stays until `stacks preview stop`, another preview
    /// replaces it, or the daemon restarts.
    Start(StackPreviewStartArgs),
    /// Stop the preview.
    Stop(StackPreviewStopArgs),
}

/// `canvas-rgb stacks preview stop [--epoch <epoch>]`
#[derive(Debug, Args)]
pub struct StackPreviewStopArgs {
    /// Stop only the preview with this epoch (the one `stacks preview start` reports), leaving
    /// another page's preview running.
    #[arg(long, value_name = "EPOCH")]
    pub epoch: Option<String>,
}

/// `canvas-rgb stacks show <stack>`
#[derive(Debug, Args)]
pub struct StackShowArgs {
    /// The stack, by id (`stack:<name>`) or by name.
    pub stack: String,
}

/// `canvas-rgb stacks save <name> --from <file> [--run <run>]`
#[derive(Debug, Args)]
pub struct StackSaveArgs {
    /// The stack's name, with or without the `stack:` prefix.
    pub name: String,
    /// The stack document as JSON, in the API's shape: what `stacks show --json` prints.
    #[arg(long, value_name = "FILE")]
    pub from: String,
    /// The run this save belongs to: its record is `agent-runs/<run>.json`. A run may replace
    /// only a stack it made, and the old stack is copied into the run's folder first.
    #[arg(long, value_name = "RUN")]
    pub run: Option<String>,
}

/// `canvas-rgb stacks export <stack> --out <file>`
#[derive(Debug, Args)]
pub struct StackExportArgs {
    /// The stack, by id (`stack:<name>`) or by name.
    pub stack: String,
    /// Write the stack file to this new path (an existing file is never overwritten).
    #[arg(long, value_name = "FILE")]
    pub out: String,
}

/// `canvas-rgb stacks import <file> [--dry-run] [--name <name>] [--replace] [--rename-effect <from=to>]... [--replace-effects] [--remap-missing-areas] [--run <run>]`
#[derive(Debug, Args)]
pub struct StackImportArgs {
    /// The `.canvas-stack.json` stack file to import.
    pub file: String,
    /// Show what would be imported, renamed, or missing without saving anything.
    #[arg(long)]
    pub dry_run: bool,
    /// Save the stack under this name instead of the file's stack name.
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Replace an existing stack with the same name. If it is playing, the lights change at once.
    #[arg(long)]
    pub replace: bool,
    /// Rename a bundled effect (`old.html=New Name`), repeatable.
    #[arg(long = "rename-effect", value_name = "FROM=TO")]
    pub rename_effects: Vec<String>,
    /// Replace existing user effect files whose names match bundled effects. If one is playing,
    /// the lights change at once.
    #[arg(long)]
    pub replace_effects: bool,
    /// Remap device or zone areas that are missing on this PC to the whole canvas.
    #[arg(long)]
    pub remap_missing_areas: bool,
    /// The run this import belongs to: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: Option<String>,
}

/// `canvas-rgb stacks delete <stack> [--force] --run <run> [--dry-run]`
#[derive(Debug, Args)]
pub struct StackDeleteArgs {
    /// The stack, by id or name.
    pub stack: String,
    /// Delete it even though it changed since the run last saved it, or a scene plays it: that
    /// group goes dark.
    #[arg(long)]
    pub force: bool,
    /// The run that made the stack: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Run every check and print what would happen; delete nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// `canvas-rgb stacks preview start --from <file> [--group <group>]`
#[derive(Debug, Args)]
pub struct StackPreviewStartArgs {
    /// The stack document as JSON, in the API's shape.
    #[arg(long, value_name = "FILE")]
    pub from: String,
    /// The group of the active scene to show, by id. With no group, one temporary group of
    /// every light.
    #[arg(long, value_name = "GROUP")]
    pub group: Option<String>,
}

/// The route of one stack, its id or name as one path segment.
fn stack_route(stack: &str) -> String {
    canvas_proto::api::routes::STACK.replace("{id}", &path_segment(stack))
}

/// The id a `stacks` command's name means: the name with the `stack:` prefix.
pub(super) fn stack_id(name: &str) -> String {
    if name.starts_with(canvas_proto::stack::STACK_ID_PREFIX) {
        name.to_string()
    } else {
        format!("{}{name}", canvas_proto::stack::STACK_ID_PREFIX)
    }
}

/// The stack a `--from` document holds: the stack itself, or a `stacks show --json` answer
/// that wraps it under `stack`.
pub(super) fn stack_document(value: serde_json::Value) -> serde_json::Value {
    match value.get("stack") {
        Some(inner) if inner.is_object() => inner.clone(),
        _ => value,
    }
}

/// The `rev` a `--from` stack document carries, if it has one.
pub(super) fn stack_document_rev(document: &serde_json::Value) -> Option<u64> {
    document.get("rev").and_then(|v| v.as_u64())
}

/// `canvas-rgb stacks list`.
pub fn stacks_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::STACKS, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let stacks = answer.get("stacks").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if stacks.is_empty() {
        return Ok(Output::Text("no stacks\n".to_string()));
    }
    let mut text = format!("{:<28} {:>6} {:>5}  ID\n", "NAME", "LAYERS", "HTML");
    for stack in &stacks {
        let name = str_of(stack, "name");
        let layers = stack.get("layers").and_then(|v| v.as_u64()).unwrap_or(0);
        let html = stack.get("html_layers").and_then(|v| v.as_u64()).unwrap_or(0);
        let id = str_of(stack, "id");
        let missing: Vec<&str> = stack
            .get("missing")
            .and_then(|v| v.as_array())
            .map(|list| list.iter().filter_map(|m| m.as_str()).collect())
            .unwrap_or_default();
        let tail = if missing.is_empty() {
            String::new()
        } else {
            format!("  (missing {})", missing.join(", "))
        };
        text.push_str(&format!("{name:<28} {layers:>6} {html:>5}  {id}{tail}\n"));
    }
    Ok(Output::Text(text))
}

/// `canvas-rgb stacks show <stack>`.
pub fn stacks_show(api: &dyn Api, args: &StackShowArgs, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", &stack_route(&stack_id(&args.stack)), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(stack_detail_text(&answer))
    })
}

/// The text `stacks show` prints: the stack, then one line per layer.
fn stack_detail_text(answer: &serde_json::Value) -> String {
    let stack = answer.get("stack").unwrap_or(answer);
    let id = str_of(stack, "id");
    let name = id.strip_prefix(canvas_proto::stack::STACK_ID_PREFIX).unwrap_or(id);
    let rev = stack.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
    let layers = stack.get("layers").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let statuses = answer.get("layers").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut text = format!(
        "{name} ({id}, rev {rev}, {})\n",
        count_text(layers.len(), "layer", "layers")
    );
    for layer in &layers {
        let layer_id = str_of(layer, "id");
        let status = statuses
            .iter()
            .find(|status| status.get("id").and_then(|v| v.as_str()) == Some(layer_id))
            .map(stack_status_text)
            .unwrap_or_else(|| "ok".to_string());
        let mask = layer
            .get("mask")
            .and_then(|mask| mask.get("effect"))
            .and_then(|v| v.as_str())
            .map(|effect| format!(" mask:{effect}"))
            .unwrap_or_default();
        let hidden = if layer.get("visible").and_then(|v| v.as_bool()) == Some(false) {
            " hidden"
        } else {
            ""
        };
        text.push_str(&format!(
            "  {:<4} {:<20} {:<24} {:<22} {:<8} {:>3}%  {status}{mask}{hidden}\n",
            layer_id,
            str_of(layer, "name"),
            str_of(layer, "effect"),
            layer_area_text(layer.get("area").unwrap_or(&serde_json::Value::Null)),
            str_of(layer, "blend"),
            layer.get("opacity").and_then(|v| v.as_u64()).unwrap_or(0),
        ));
    }
    text
}

/// One layer's status, with the measured time when the daemon reports one.
fn stack_status_text(status: &serde_json::Value) -> String {
    let state = str_of(status, "status");
    match status.get("last_ms").and_then(|v| v.as_f64()) {
        Some(ms) => format!("{state} ({ms:.1} ms)"),
        None => state.to_string(),
    }
}

/// A layer's area, as one short phrase.
pub(super) fn layer_area_text(area: &serde_json::Value) -> String {
    let number = |key: &str| area.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0);
    match area.get("kind").and_then(|v| v.as_str()) {
        Some("device") => format!("device:{}", str_of(area, "device")),
        Some("zone") => format!(
            "zone:{}#{}",
            str_of(area, "device"),
            area.get("zone").and_then(|v| v.as_u64()).unwrap_or(0)
        ),
        Some("rect") => format!(
            "rect {:.0},{:.0} {:.0}x{:.0}",
            number("x"),
            number("y"),
            number("width"),
            number("height")
        ),
        _ => "canvas".to_string(),
    }
}

/// `n` with its noun: `1 layer`, `2 layers`.
pub(super) fn count_text(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// True when an error is the API saying the document is not there.
pub(super) fn is_not_found(error: &CliError) -> bool {
    matches!(error, CliError::Api { status: 404, .. })
}

/// `canvas-rgb stacks save <name> --from <file> [--run <run>]`.
///
/// The stack is read first, so the write carries the `rev` it was made from (the file's own
/// `rev` wins when it has one) and a newer edit in the app is a `409` rather than an
/// overwrite. A `PUT` creates a name that is new. With `--run` the save is recorded, and a run
/// may replace only a stack it made: the old stack is copied into the run's folder first.
pub fn stacks_save(api: &dyn Api, args: &StackSaveArgs, json: bool) -> Result<Output, CliError> {
    // A run id is checked before it is joined to a path, and before anything is sent.
    let existing = match &args.run {
        Some(run) => crate::agent_run::read(run)?,
        None => None,
    };
    // The file is read before anything is asked of the daemon.
    let document = stack_document(read_json_document(&args.from)?);
    let id = stack_id(&args.name);
    let path = stack_route(&id);
    let current = match api.call("GET", &path, None) {
        Ok(answer) => Some(answer),
        Err(e) if is_not_found(&e) => None,
        Err(e) => return Err(e),
    };
    if current.is_none() {
        refuse_rev_on_missing(&format!("the stack {id}"), stack_document_rev(&document))?;
    }
    let expected = stack_document_rev(&document)
        .or_else(|| current.as_ref().and_then(|answer| answer.pointer("/stack/rev")).and_then(|v| v.as_u64()));

    let mut record = None;
    if let Some(run) = &args.run {
        let mut started = match existing {
            Some(record) => record,
            // No record, and the stack is there: this run did not make it.
            None if current.is_some() => {
                return Err(CliError::Other(format!(
                    "the stack {id} was not made by run {run}; nothing changed"
                )));
            }
            None => record_for_write(api, run, None)?,
        };
        if let Some(current) = &current {
            let Some(made) = started.made_named("stack", &id).cloned() else {
                return Err(not_made_by(&started, run, &format!("the stack {id}")));
            };
            let current_stack = current.pointer("/stack").unwrap_or(current);
            let current_rev = current_stack.get("rev").and_then(|v| v.as_u64());
            if named_changed(&made, current_stack, current_rev) {
                // Saving over someone else's edit needs the rev just read in the file; the
                // entry is marked changed before the write, so the run may never delete it.
                let same = made.fingerprint.as_ref() == Some(&fingerprint_of(current_stack));
                if !read_since_the_change(stack_document_rev(&document), current_rev, same, Some(made.rev)) {
                    return Err(CliError::Other(changed_sentence(&id, run, "nothing changed")));
                }
                started.mark_named_changed("stack", &id);
            }
            // The copy goes first: the stack is still there if the save fails.
            crate::agent_run::save_named_copy(run, "stack", &id, current)?;
        }
        begin_write(&mut started, "stack-save", &id)?;
        record = Some(started);
    }

    let write_path = match expected {
        Some(rev) => format!("{path}?expected_rev={rev}"),
        None => path,
    };
    let body = document.to_string();
    let answer = match api.call("PUT", &write_path, Some(&body)) {
        Ok(answer) => answer,
        Err(e) => {
            if let Some(record) = record.as_mut() {
                settle_pending(record, "stack-save", &id, &e);
            }
            return Err(e);
        }
    };
    if let Some(mut record) = record {
        let rev = answer.get("rev").and_then(|v| v.as_u64()).unwrap_or_default();
        let saved_stack = answer.get("stack").filter(|v| v.is_object()).unwrap_or(&answer);
        record.note_named("stack", &id, stack_name(&id), rev, Some(fingerprint_of(saved_stack)));
        record.finish("stack-save", &id);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the stack {id} was saved, but its run record could not be written: {e}"
            ))
        })?;
    }

    let created = current.is_none();
    let rev = answer.get("rev").and_then(|v| v.as_u64()).unwrap_or_default();
    Ok(if json {
        match &args.run {
            Some(run) => Output::Json(serde_json::json!({
                "saved": true,
                "run": run,
                "stack": id,
                "rev": rev,
            })),
            None => Output::Json(answer),
        }
    } else {
        let said = if created { "created" } else { "saved" };
        Output::Text(format!("{said} stack \"{}\" at rev {rev}\n", stack_name(&id)))
    })
}

/// A stack id without its prefix.
fn stack_name(id: &str) -> &str {
    id.strip_prefix(canvas_proto::stack::STACK_ID_PREFIX).unwrap_or(id)
}

/// Refuses a delete of a stack or a pattern someone changed since the run last saved it, as
/// `scenes delete` does, unless `--force` was given. `current` is the document as the daemon
/// answered it (a stack's own document, its `layers` statuses aside). A record with a
/// fingerprint, or one marked changed by someone else, gets the changed sentence; an older
/// record keeps the `rev` sentence it has always had.
pub(super) fn refuse_if_changed(
    made: &crate::agent_run::MadeNamed,
    current: &serde_json::Value,
    run: &str,
    force: bool,
) -> Result<(), CliError> {
    if force {
        return Ok(());
    }
    let now = current.get("rev").and_then(|v| v.as_u64()).unwrap_or_default();
    if made.changed_by_other || made.fingerprint.is_some() {
        if named_changed(made, current, Some(now)) {
            return Err(CliError::Other(format!(
                "{}. Use --force to delete it anyway.",
                changed_sentence(&made.id, run, "nothing deleted")
            )));
        }
        return Ok(());
    }
    if now == made.rev {
        return Ok(());
    }
    Err(CliError::Other(format!(
        "{} changed since run {run} made it (rev {now}, was {}); nothing deleted. Use --force to delete it anyway.",
        made.id, made.rev
    )))
}

/// `canvas-rgb stacks delete <stack> [--force] --run <run> [--dry-run]`.
///
/// Only a stack the run made may be deleted: any other is refused before anything is sent.
/// The stack is copied whole into the run's folder, and the delete is saved to the record as
/// pending, before the delete is sent. `--force` skips the check that nobody changed it since the
/// run saved it, and is the API's own flag for a stack a scene
/// plays. A dry run runs the checks and writes nothing.
pub fn stacks_delete(api: &dyn Api, args: &StackDeleteArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let path = stack_route(&stack_id(&args.stack));
    let current = api.call("GET", &path, None)?;
    let id = current
        .pointer("/stack/id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| stack_id(&args.stack));
    let Some(made) = record.made_named("stack", &id) else {
        return Err(not_made_by(&record, &args.run, &format!("the stack {id}")));
    };
    refuse_if_changed(made, current.pointer("/stack").unwrap_or(&current), &args.run, args.force)?;
    let mut answer = serde_json::Value::Null;
    if !args.dry_run {
        // The copy goes first: the stack is still there if the delete fails.
        crate::agent_run::save_named_copy(&args.run, "stack", &id, &current)?;
        begin_write(&mut record, "stack-delete", &id)?;
        let write_path = if args.force { format!("{path}?force=true") } else { path };
        match api.call("DELETE", &write_path, None) {
            Ok(saved) => answer = saved,
            Err(e) => {
                settle_pending(&mut record, "stack-delete", &id, &e);
                return Err(e);
            }
        }
        record.forget_named("stack", &id);
        record.finish("stack-delete", &id);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the stack {id} was deleted, but its run record could not be written: {e}"
            ))
        })?;
    }
    let note = answer.get("note").and_then(|v| v.as_str()).map(str::to_string);
    Ok(if json {
        Output::Json(serde_json::json!({
            "saved": !args.dry_run,
            "run": args.run,
            "deleted": id,
            "note": note,
        }))
    } else {
        let said = if args.dry_run { "would delete" } else { "deleted" };
        let tail = note.map(|note| format!(" ({note})")).unwrap_or_default();
        Output::Text(format!("{said} stack \"{}\"{tail}\n", stack_name(&id)))
    })
}

/// `canvas-rgb stacks preview start --from <file> [--group <group>]`.
///
/// The preview is its own engine with no device sink, so it changes no light. A new session
/// epoch is made for every start, with sequence 1: the newest epoch owns the preview. It has no
/// lease, so it stays until it is stopped or replaced.
pub fn stacks_preview_start(
    api: &dyn Api,
    args: &StackPreviewStartArgs,
    json: bool,
) -> Result<Output, CliError> {
    let document = stack_document(read_json_document(&args.from)?);
    let id = document.get("id").and_then(|v| v.as_str()).unwrap_or("?").to_string();
    let epoch = new_epoch();
    let seq = 1;
    let mut path = canvas_proto::api::routes::STACK_PREVIEW.to_string();
    if let Some(group) = &args.group {
        path.push_str(&format!("?group={}", path_segment(group)));
    }
    let body = serde_json::json!({ "stack": document, "epoch": epoch, "seq": seq }).to_string();
    let answer = api.call("PUT", &path, Some(&body))?;
    if answer.get("applied").and_then(|v| v.as_bool()) == Some(false) {
        return Err(CliError::Other(stack_preview_text(&id, &answer).trim().to_string()));
    }
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(stack_preview_text(&id, &answer))
    })
}

/// The text `stacks preview start` prints: whether the preview applied, and every layer that
/// is not running.
fn stack_preview_text(id: &str, answer: &serde_json::Value) -> String {
    let applied = answer.get("applied").and_then(|v| v.as_bool()).unwrap_or(false);
    let epoch = answer.get("epoch").and_then(|v| v.as_str()).unwrap_or("?");
    let seq = answer.get("seq").and_then(|v| v.as_u64()).unwrap_or(0);
    if !applied {
        return format!(
            "another page owns the preview (epoch {epoch}, seq {seq}); nothing changed\n"
        );
    }
    let mut text = format!("previewing {id} (epoch {epoch}, seq {seq})\n");
    for layer in answer.get("layers").and_then(|v| v.as_array()).into_iter().flatten() {
        let state = str_of(layer, "status");
        if state == "ok" {
            continue;
        }
        let error = layer
            .get("error")
            .and_then(|v| v.as_str())
            .map(|error| format!(": {error}"))
            .unwrap_or_default();
        text.push_str(&format!("  {}  {state}{error}\n", str_of(layer, "id")));
    }
    text
}

/// `canvas-rgb stacks preview stop [--epoch <epoch>]`: with an epoch, only that preview stops.
pub fn stacks_preview_stop(api: &dyn Api, epoch: Option<&str>, json: bool) -> Result<Output, CliError> {
    let path = match epoch {
        Some(epoch) => format!("{}?epoch={}", canvas_proto::api::routes::STACK_PREVIEW, path_segment(epoch)),
        None => canvas_proto::api::routes::STACK_PREVIEW.to_string(),
    };
    let answer = api.call("DELETE", &path, None)?;
    let applied = answer.get("applied").and_then(|v| v.as_bool()).unwrap_or(true);
    if epoch.is_some() && !applied {
        return Err(CliError::Refused {
            message: "the preview belongs to another page; nothing was stopped".to_string(),
            body: answer,
        });
    }
    Ok(if json {
        Output::Json(answer)
    } else {
        let running = answer.get("running").and_then(|v| v.as_bool()).unwrap_or(false);
        Output::Text(
            if !applied {
                "the preview belongs to another page; nothing was stopped\n"
            } else if running {
                "stopped the stack preview\n"
            } else {
                "no stack preview was running\n"
            }
            .to_string(),
        )
    })
}

/// `canvas-rgb stacks export <stack> --out <file>`: writes one `.canvas-stack.json` file.
/// Refuses to overwrite an existing output file.
pub fn stacks_export(api: &dyn Api, args: &StackExportArgs, json: bool) -> Result<Output, CliError> {
    check_new_out(&args.out)?;
    let path = canvas_proto::api::routes::STACK_EXPORT.replace("{id}", &path_segment(&stack_id(&args.stack)));
    let answer = api.call("GET", &path, None)?;
    let text = serde_json::to_string_pretty(&answer)
        .map_err(|e| CliError::Other(format!("could not format stack file: {e}")))?;
    write_new_file(&args.out, text.as_bytes())?;
    let effect_files: Vec<&str> = answer
        .get("effects")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .map(|effect| str_of(effect, "file_name"))
        .collect();
    let effects_count = effect_files.len();
    Ok(if json {
        Output::Json(serde_json::json!({
            "exported": true,
            "stack": answer.pointer("/stack/id").cloned().unwrap_or(serde_json::Value::Null),
            "effects": effects_count,
            "effect_files": effect_files,
            "out": args.out,
            "bytes": text.len(),
        }))
    } else {
        let mut text = format!(
            "exported {} ({}) to {}\n",
            stack_name(&stack_id(&args.stack)),
            count_text(effects_count, "effect", "effects"),
            args.out
        );
        for file in &effect_files {
            text.push_str(&format!("  your effect in the file: {file}\n"));
        }
        if !effect_files.is_empty() {
            text.push_str("Share a downloaded effect only if its author allows it.\n");
        }
        Output::Text(canvas_proto::text::for_terminal(&text))
    })
}

/// Reads a `.canvas-stack.json` file within [`canvas_proto::stack_pack::STACK_PACK_MAX_BYTES`],
/// rejecting duplicate JSON keys and deep nesting before sending it.
fn read_stack_pack_file(file: &str) -> Result<serde_json::Value, CliError> {
    use std::io::Read as _;
    let f = std::fs::File::open(file)
        .map_err(|e| CliError::Other(format!("could not read {file}: {e}")))?;
    let max = canvas_proto::stack_pack::STACK_PACK_MAX_BYTES as u64;
    let mut bytes = Vec::new();
    f.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| CliError::Other(format!("could not read {file}: {e}")))?;
    if bytes.len() as u64 > max {
        return Err(CliError::Other(format!(
            "{file} is over the limit of {max} bytes"
        )));
    }
    canvas_proto::stack_pack::validate_json_bytes(
        &bytes,
        canvas_proto::stack_pack::STACK_PACK_MAX_JSON_DEPTH,
    )
    .map_err(|e| CliError::Other(format!("{file} is not a valid stack file: {e}")))
}

/// Parses `--rename-effect old.html=New Name`.
fn parse_rename_effects(pairs: &[String]) -> Result<serde_json::Map<String, serde_json::Value>, CliError> {
    let mut map = serde_json::Map::new();
    for pair in pairs {
        let Some((from, to)) = pair.split_once('=') else {
            return Err(CliError::Other(format!(
                "--rename-effect expects FROM=TO, got {pair:?}"
            )));
        };
        let from = from.trim();
        let to = to.trim();
        if from.is_empty() || to.is_empty() {
            return Err(CliError::Other(format!(
                "--rename-effect expects non-empty FROM=TO, got {pair:?}"
            )));
        }
        if map.insert(from.to_string(), serde_json::Value::String(to.to_string())).is_some() {
            return Err(CliError::Other(format!(
                "--rename-effect names {from:?} more than once"
            )));
        }
    }
    Ok(map)
}

/// `canvas-rgb stacks import <file> ...`: previews or imports a `.canvas-stack.json` stack file.
///
/// With `--run` the import is checked first: a run may replace only a stack and effects that it
/// made and that nobody changed since. They are copied into the run's folder before the import.
pub fn stacks_import(api: &dyn Api, args: &StackImportArgs, json: bool) -> Result<Output, CliError> {
    // A message about the file can quote it, and this goes to a terminal.
    import_the_pack(api, args, json).map_err(terminal_safe)
}

fn terminal_safe(error: CliError) -> CliError {
    use canvas_proto::text::for_terminal;
    match error {
        CliError::Api { status, message, body } => CliError::Api { status, message: for_terminal(&message), body },
        CliError::Other(message) => CliError::Other(for_terminal(&message)),
        other => other,
    }
}

/// What a run's import writes over, as it is now.
struct Overwrites {
    stack: Option<(String, serde_json::Value)>,
    effects: Vec<String>,
}

/// The strings of the list under `key`.
fn strings_of<'a>(answer: &'a serde_json::Value, key: &str) -> impl Iterator<Item = &'a str> {
    answer.get(key).and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str())
}

/// The id of the effect in a file of this name.
fn effect_of_file(file_name: &str) -> String {
    let stem = file_name.len().checked_sub(".html".len()).and_then(|end| file_name.get(..end));
    format!("{}{}", crate::user_effects::USER_EFFECT_PREFIX, stem.unwrap_or(file_name))
}

/// What the previewed import would write over, refused unless the run made all of it and nobody
/// changed it since.
fn run_may_overwrite(
    api: &dyn Api,
    run: &str,
    record: Option<&crate::agent_run::RunRecord>,
    preview: &serde_json::Value,
    replace_stack: bool,
    replace_effects: bool,
) -> Result<Overwrites, CliError> {
    let not_made = |what: &str| match record {
        Some(record) => not_made_by(record, run, what),
        None => CliError::Other(format!("{what} was not made by run {run}; nothing changed")),
    };
    let mut over = Overwrites { stack: None, effects: Vec::new() };
    if replace_stack && preview.get("stack_clash").and_then(|v| v.as_bool()) == Some(true) {
        let current = api.call("GET", &stack_route(str_of(preview, "stack_id")), None)?;
        let stack = current.pointer("/stack").unwrap_or(&current);
        let id = str_of(stack, "id").to_string();
        let Some(made) = record.and_then(|r| r.made_named("stack", &id)) else {
            return Err(not_made(&format!("the stack {id}")));
        };
        if named_changed(made, stack, stack.get("rev").and_then(|v| v.as_u64())) {
            return Err(CliError::Other(changed_sentence(&id, run, "nothing changed")));
        }
        over.stack = Some((id, current));
    }
    // An effect is written over only when that was asked for; otherwise the import refuses the
    // name and says to rename, as it does without a run.
    for file_name in strings_of(preview, "replaced_effects").filter(|_| replace_effects) {
        let id = effect_of_file(file_name);
        let Some(made) = record.and_then(|r| r.made_effect(&id)) else {
            return Err(not_made(&id));
        };
        if made.fingerprint.is_some() || made.changed_by_other {
            let source = source_to_compare(api, &made.id, "nothing changed")?;
            if effect_source_changed(made, &source) {
                return Err(CliError::Other(changed_sentence(&made.id, run, "nothing changed")));
            }
        }
        over.effects.push(made.id.clone());
    }
    Ok(over)
}

fn import_the_pack(api: &dyn Api, args: &StackImportArgs, json: bool) -> Result<Output, CliError> {
    let existing_run = match &args.run {
        Some(run) => crate::agent_run::read(run)?,
        None => None,
    };
    let pack = read_stack_pack_file(&args.file)?;
    let rename_effects = parse_rename_effects(&args.rename_effects)?;
    let mut body = serde_json::json!({
        "pack": pack,
        "replace_stack": args.replace,
        "rename_effects": rename_effects,
        "replace_effects": args.replace_effects,
        "remap_missing_areas": args.remap_missing_areas,
    });
    if let Some(name) = &args.name {
        body["rename_to"] = serde_json::Value::String(name.clone());
    }
    let route = if args.dry_run {
        format!("{}?dry_run=true", canvas_proto::api::routes::STACKS_IMPORT)
    } else {
        canvas_proto::api::routes::STACKS_IMPORT.to_string()
    };

    let key = args.name.clone().unwrap_or_else(|| {
        body.pointer("/pack/stack/id")
            .and_then(|v| v.as_str())
            .map(stack_name)
            .unwrap_or("stack")
            .to_string()
    });
    let mut record = None;
    if let Some(run) = &args.run {
        let preview_route = format!("{}?dry_run=true", canvas_proto::api::routes::STACKS_IMPORT);
        let preview = api.call("POST", &preview_route, Some(&body.to_string()))?;
        let over = run_may_overwrite(api, run, existing_run.as_ref(), &preview, args.replace, args.replace_effects)?;
        // Ask to replace only what was checked: a thing that turns up meanwhile is refused.
        body["replace_stack"] = serde_json::json!(over.stack.is_some());
        body["replace_effects"] = serde_json::json!(!over.effects.is_empty());
        if !args.dry_run {
            let mut started = record_for_write(api, run, existing_run)?;
            if let Some((id, current)) = &over.stack {
                crate::agent_run::save_named_copy(run, "stack", id, current)?;
            }
            for effect in &over.effects {
                copy_effect(api, run, effect, true)?;
            }
            begin_write(&mut started, "stack-import", &key)?;
            record = Some(started);
        }
    }

    let answer = match api.call("POST", &route, Some(&body.to_string())) {
        Ok(answer) => answer,
        Err(e) => {
            if let Some(record) = record.as_mut() {
                settle_pending(record, "stack-import", &key, &e);
            }
            return Err(e);
        }
    };

    if let Some(mut record) = record {
        let id = str_of(&answer, "stack_id").to_string();
        let name = str_of(&answer, "stack_name").to_string();
        let unrecorded = |e: String| {
            CliError::SavedWithoutRecord(format!(
                "the stack {id} was imported, but its run record could not be written: {e}"
            ))
        };
        let detail = api.call("GET", &stack_route(&id), None).map_err(|e| unrecorded(e.to_string()))?;
        let saved_stack = detail.get("stack").filter(|v| v.is_object()).unwrap_or(&detail);
        let rev = saved_stack.get("rev").and_then(|v| v.as_u64()).unwrap_or(1);
        record.note_named("stack", &id, &name, rev, Some(fingerprint_of(saved_stack)));
        for file_name in strings_of(&answer, "imported_effects") {
            // Read back what was saved: a new name changes the title.
            let effect = effect_of_file(file_name);
            let source = source_to_compare(api, &effect, "the run record was not finished")
                .map_err(|e| unrecorded(e.to_string()))?;
            record.note_effect(&effect, Some(crate::agent_run::fingerprint_text(&source)));
        }
        for preset in answer.get("added_presets").and_then(|v| v.as_array()).into_iter().flatten() {
            let effect = effect_of_file(str_of(preset, "file_name"));
            let saved_as = str_of(preset, "saved_as");
            let detail = api
                .call("GET", &effect_route(canvas_proto::api::routes::EFFECT, &effect), None)
                .map_err(|e| unrecorded(e.to_string()))?;
            record.note_preset(&effect, saved_as, preset_fingerprint_from(&detail, saved_as));
        }
        record.finish("stack-import", &key);
        record.save().map_err(|e| unrecorded(e.to_string()))?;
    }

    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(canvas_proto::text::for_terminal(&stack_import_text(&answer, args.dry_run)))
    })
}

fn stack_import_text(answer: &serde_json::Value, dry_run: bool) -> String {
    let name = str_of(answer, "stack_name");
    let id = str_of(answer, "stack_id");
    let layers = answer.get("layer_count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let verb = if dry_run { "would import" } else { "imported" };
    let mut text = format!("{verb} stack \"{name}\" ({id}, {})\n", count_text(layers, "layer", "layers"));
    if answer.get("stack_clash").and_then(|v| v.as_bool()) == Some(true) {
        let suggested = answer
            .get("suggested_stack_name")
            .and_then(|v| v.as_str())
            .unwrap_or("?");
        text.push_str(&format!(
            "  clash: A stack is already called {name}. Try --name \"{suggested}\".\n"
        ));
    }
    if let Some(list) = answer.get("imported_effects").and_then(|v| v.as_array()) {
        for item in list {
            if let Some(f) = item.as_str() {
                if strings_of(answer, "replaced_effects").any(|replaced| replaced == f) {
                    text.push_str(&format!("  effect: {f} (replaces your file)\n"));
                } else {
                    text.push_str(&format!("  effect: {f}\n"));
                }
            }
        }
    }
    if let Some(list) = answer.get("reused_effects").and_then(|v| v.as_array()) {
        for item in list {
            if let Some(f) = item.as_str() {
                text.push_str(&format!("  reused: {f} (already installed with the same content)\n"));
            }
        }
    }
    for preset in answer.get("added_presets").and_then(|v| v.as_array()).into_iter().flatten() {
        let (file, name, saved_as) =
            (str_of(preset, "file_name"), str_of(preset, "name"), str_of(preset, "saved_as"));
        if name == saved_as {
            text.push_str(&format!("  preset: {name} for {file}\n"));
        } else {
            text.push_str(&format!(
                "  preset: {name} for {file}, added as {saved_as} (yours called {name} stays)\n"
            ));
        }
    }
    if let Some(clashes) = answer.get("effect_clashes").and_then(|v| v.as_array()) {
        for clash in clashes {
            let file_name = str_of(clash, "file_name");
            let reason = str_of(clash, "reason");
            let suggested = str_of(clash, "suggested_name");
            text.push_str(&format!(
                "  clash: {file_name}: {reason} Try --rename-effect \"{file_name}={suggested}\".\n"
            ));
        }
    }
    if let Some(areas) = answer.get("missing_areas").and_then(|v| v.as_array()) {
        for area in areas {
            let layer = str_of(area, "layer_name");
            let kind = area
                .get("device_kind")
                .and_then(|v| v.as_str())
                .unwrap_or("device");
            text.push_str(&format!(
                "  missing area: {layer} targets a {kind} not on this PC (--remap-missing-areas uses whole canvas)\n"
            ));
        }
    }
    text
}

/// Runs one `canvas-rgb stacks` command.
pub fn run_stacks(api: &dyn Api, command: &StacksCommand, json: bool) -> Result<Output, CliError> {
    match command {
        StacksCommand::List => stacks_list(api, json),
        StacksCommand::Show(args) => stacks_show(api, args, json),
        StacksCommand::Save(args) => stacks_save(api, args, json),
        StacksCommand::Export(args) => stacks_export(api, args, json),
        StacksCommand::Import(args) => stacks_import(api, args, json),
        StacksCommand::Delete(args) => stacks_delete(api, args, json),
        StacksCommand::Preview(StacksPreviewCommand::Start(args)) => {
            stacks_preview_start(api, args, json)
        }
        StacksCommand::Preview(StacksPreviewCommand::Stop(args)) => {
            stacks_preview_stop(api, args.epoch.as_deref(), json)
        }
    }
}
