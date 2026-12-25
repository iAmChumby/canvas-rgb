//! `canvas-rgb patterns ...`

use super::*;

/// `canvas-rgb patterns ...`
#[derive(Debug, Subcommand)]
pub enum PatternsCommand {
    /// List the saved patterns.
    List,
    /// Show one pattern.
    Show(PatternShowArgs),
    /// Save a pattern from a file: create it, or replace it.
    Save(PatternSaveArgs),
    /// Delete a pattern this run made.
    Delete(PatternDeleteArgs),
}

/// `canvas-rgb patterns show <pattern>`
#[derive(Debug, Args)]
pub struct PatternShowArgs {
    /// The pattern, by id (`pattern:<name>`) or by name.
    pub pattern: String,
}

/// `canvas-rgb patterns save <name> --from <file> [--run <run>]`
#[derive(Debug, Args)]
pub struct PatternSaveArgs {
    /// The pattern's name, with or without the `pattern:` prefix.
    pub name: String,
    /// The pattern document as JSON, in the API's shape: what `patterns show --json` prints.
    #[arg(long, value_name = "FILE")]
    pub from: String,
    /// The run this save belongs to: its record is `agent-runs/<run>.json`. A run may replace
    /// only a pattern it made, and the old pattern is copied into the run's folder first.
    #[arg(long, value_name = "RUN")]
    pub run: Option<String>,
}

/// `canvas-rgb patterns delete <pattern> [--force] --run <run> [--dry-run]`
#[derive(Debug, Args)]
pub struct PatternDeleteArgs {
    /// The pattern, by id or name.
    pub pattern: String,
    /// Delete it even though it changed since the run last saved it, or a scene plays it: that
    /// group goes dark.
    #[arg(long)]
    pub force: bool,
    /// The run that made the pattern: its record is `agent-runs/<run>.json`.
    #[arg(long, value_name = "RUN")]
    pub run: String,
    /// Run every check and print what would happen; delete nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// The route of one pattern, its id or name as one path segment.
fn pattern_route(pattern: &str) -> String {
    canvas_proto::api::routes::PATTERN.replace("{id}", &path_segment(pattern))
}

/// The id a `patterns` command's name means: the name with the `pattern:` prefix.
pub(super) fn pattern_id(name: &str) -> String {
    if name.starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX) {
        name.to_string()
    } else {
        format!("{}{name}", canvas_proto::pattern::PATTERN_ID_PREFIX)
    }
}

/// The `rev` a `--from` pattern document carries, if it has one.
pub(super) fn pattern_document_rev(document: &serde_json::Value) -> Option<u64> {
    document.get("rev").and_then(|v| v.as_u64())
}

/// A pattern id without its prefix.
fn pattern_name(id: &str) -> &str {
    id.strip_prefix(canvas_proto::pattern::PATTERN_ID_PREFIX).unwrap_or(id)
}

/// `canvas-rgb patterns list`.
pub fn patterns_list(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::PATTERNS, None)?;
    if json {
        return Ok(Output::Json(answer));
    }
    let patterns = answer.get("patterns").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    if patterns.is_empty() {
        return Ok(Output::Text("no patterns\n".to_string()));
    }
    let mut text = format!("{:<28} {:>6} {:>6}  ID\n", "NAME", "LEDS", "FRAMES");
    for pattern in &patterns {
        let id = str_of(pattern, "id");
        let leds = pattern
            .pointer("/built_on/led_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let frames = pattern.get("frames").and_then(|v| v.as_array()).map_or(0, Vec::len);
        text.push_str(&format!(
            "{:<28} {leds:>6} {frames:>6}  {id}\n",
            pattern_name(id)
        ));
    }
    Ok(Output::Text(text))
}

/// `canvas-rgb patterns show <pattern>`.
pub fn patterns_show(api: &dyn Api, args: &PatternShowArgs, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", &pattern_route(&pattern_id(&args.pattern)), None)?;
    Ok(if json {
        Output::Json(answer)
    } else {
        Output::Text(pattern_text(&answer))
    })
}

/// The text `patterns` prints for one pattern.
pub(super) fn pattern_text(pattern: &serde_json::Value) -> String {
    let id = str_of(pattern, "id");
    let rev = pattern.get("rev").and_then(|v| v.as_u64()).unwrap_or(0);
    let leds = pattern
        .pointer("/built_on/led_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let arrangement = pattern
        .pointer("/built_on/arrangement")
        .and_then(|v| v.as_str())
        .unwrap_or("?");
    let frames = pattern.get("frames").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let kind = pattern.pointer("/motion/type").and_then(|v| v.as_str()).unwrap_or("none");
    let mut text = format!(
        "{} ({id}, rev {rev})\n  {leds} LEDs, {arrangement}; {}\n",
        pattern_name(id),
        count_text(frames.len(), "frame", "frames")
    );
    text.push_str(&format!(
        "  motion {kind}, {}\n",
        if pattern.get("playback").and_then(|p| p.get("loop")).and_then(|v| v.as_bool()) == Some(false) {
            "plays once"
        } else {
            "loops"
        }
    ));
    for (n, frame) in frames.iter().enumerate() {
        let colours = frame.get("colors").and_then(|v| v.as_array()).map_or(0, Vec::len);
        let hold = frame.get("hold").and_then(|v| v.as_u64()).unwrap_or(0);
        let transition = frame
            .pointer("/transition/kind")
            .and_then(|v| v.as_str())
            .unwrap_or("cut");
        text.push_str(&format!(
            "  frame {:<3} {colours:>4} colors  hold {hold} ms  {transition}\n",
            n + 1
        ));
    }
    text
}

/// `canvas-rgb patterns save <name> --from <file> [--run <run>]`.
///
/// The pattern is read first, so the write carries the `rev` it was made from (the file's own
/// `rev` wins when it has one) and a newer edit in the app is a `409` rather than an
/// overwrite. A `PUT` creates a name that is new. With `--run` the save is recorded, and a run
/// may replace only a pattern it made: the old pattern is copied into the run's folder first.
pub fn patterns_save(api: &dyn Api, args: &PatternSaveArgs, json: bool) -> Result<Output, CliError> {
    // A run id is checked before it is joined to a path, and before anything is sent.
    let existing = match &args.run {
        Some(run) => crate::agent_run::read(run)?,
        None => None,
    };
    // The file is read before anything is asked of the daemon.
    let document = read_json_document(&args.from)?;
    let id = pattern_id(&args.name);
    let path = pattern_route(&id);
    let current = match api.call("GET", &path, None) {
        Ok(answer) => Some(answer),
        Err(e) if is_not_found(&e) => None,
        Err(e) => return Err(e),
    };
    if current.is_none() {
        refuse_rev_on_missing(&format!("the pattern {id}"), pattern_document_rev(&document))?;
    }
    let expected = pattern_document_rev(&document)
        .or_else(|| current.as_ref().and_then(|answer| answer.get("rev")).and_then(|v| v.as_u64()));

    let mut record = None;
    if let Some(run) = &args.run {
        let mut started = match existing {
            Some(record) => record,
            // No record, and the pattern is there: this run did not make it.
            None if current.is_some() => {
                return Err(CliError::Other(format!(
                    "the pattern {id} was not made by run {run}; nothing changed"
                )));
            }
            None => record_for_write(api, run, None)?,
        };
        if let Some(current) = &current {
            let Some(made) = started.made_named("pattern", &id).cloned() else {
                return Err(not_made_by(&started, run, &format!("the pattern {id}")));
            };
            let current_rev = current.get("rev").and_then(|v| v.as_u64());
            if named_changed(&made, current, current_rev) {
                // Saving over someone else's edit needs the rev just read in the file; the
                // entry is marked changed before the write, so the run may never delete it.
                let same = made.fingerprint.as_ref() == Some(&fingerprint_of(current));
                if !read_since_the_change(pattern_document_rev(&document), current_rev, same, Some(made.rev)) {
                    return Err(CliError::Other(changed_sentence(&id, run, "nothing changed")));
                }
                started.mark_named_changed("pattern", &id);
            }
            // The copy goes first: the pattern is still there if the save fails.
            crate::agent_run::save_named_copy(run, "pattern", &id, current)?;
        }
        begin_write(&mut started, "pattern-save", &id)?;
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
                settle_pending(record, "pattern-save", &id, &e);
            }
            return Err(e);
        }
    };
    if let Some(mut record) = record {
        let rev = answer.get("rev").and_then(|v| v.as_u64()).unwrap_or_default();
        record.note_named("pattern", &id, pattern_name(&id), rev, Some(fingerprint_of(&answer)));
        record.finish("pattern-save", &id);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the pattern {id} was saved, but its run record could not be written: {e}"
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
                "pattern": id,
                "rev": rev,
            })),
            None => Output::Json(answer),
        }
    } else {
        let said = if created { "created" } else { "saved" };
        Output::Text(format!("{said} pattern \"{}\" at rev {rev}\n", pattern_name(&id)))
    })
}

/// `canvas-rgb patterns delete <pattern> [--force] --run <run> [--dry-run]`.
///
/// Only a pattern the run made may be deleted: any other is refused before anything is sent.
/// The pattern is copied whole into the run's folder, and the delete is saved to the record as
/// pending, before the delete is sent. `--force` skips the check that nobody changed it since the
/// run saved it, and is the API's own flag for a pattern a scene
/// plays. A dry run runs the checks and writes nothing.
pub fn patterns_delete(api: &dyn Api, args: &PatternDeleteArgs, json: bool) -> Result<Output, CliError> {
    let mut record = crate::agent_run::load(&args.run)?;
    let path = pattern_route(&pattern_id(&args.pattern));
    let current = api.call("GET", &path, None)?;
    let id = current
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| pattern_id(&args.pattern));
    let Some(made) = record.made_named("pattern", &id) else {
        return Err(not_made_by(&record, &args.run, &format!("the pattern {id}")));
    };
    refuse_if_changed(made, &current, &args.run, args.force)?;
    let mut answer = serde_json::Value::Null;
    if !args.dry_run {
        // The copy goes first: the pattern is still there if the delete fails.
        crate::agent_run::save_named_copy(&args.run, "pattern", &id, &current)?;
        begin_write(&mut record, "pattern-delete", &id)?;
        let write_path = if args.force { format!("{path}?force=true") } else { path };
        match api.call("DELETE", &write_path, None) {
            Ok(saved) => answer = saved,
            Err(e) => {
                settle_pending(&mut record, "pattern-delete", &id, &e);
                return Err(e);
            }
        }
        record.forget_named("pattern", &id);
        record.finish("pattern-delete", &id);
        record.save().map_err(|e| {
            CliError::SavedWithoutRecord(format!(
                "the pattern {id} was deleted, but its run record could not be written: {e}"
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
        Output::Text(format!("{said} pattern \"{}\"{tail}\n", pattern_name(&id)))
    })
}

/// Runs one `canvas-rgb patterns` command.
pub fn run_patterns(api: &dyn Api, command: &PatternsCommand, json: bool) -> Result<Output, CliError> {
    match command {
        PatternsCommand::List => patterns_list(api, json),
        PatternsCommand::Show(args) => patterns_show(api, args, json),
        PatternsCommand::Save(args) => patterns_save(api, args, json),
        PatternsCommand::Delete(args) => patterns_delete(api, args, json),
    }
}
