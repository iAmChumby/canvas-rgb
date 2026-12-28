//! A write that names a run (`--run <run>`): its record is saved before the request goes out.

use super::*;

/// The refusal for a scene the run's record does not list. When the record holds a pending
/// create of this scene's name (case aside), it says that create has no known outcome and leaves
/// the scene to the app; otherwise it names any pending writes the run holds.
pub(super) fn delete_refusal(record: &crate::agent_run::RunRecord, run: &str, id: &str, name: &str) -> String {
    let same_name = record
        .pending
        .iter()
        .any(|p| p.op == "create" && p.scene.trim().eq_ignore_ascii_case(name.trim()));
    if same_name {
        return format!(
            "{id} was not recorded as made by run {run}, and a create of \"{name}\" by this run has no known outcome, so nothing was deleted; delete it in the app if it is the run's."
        );
    }
    format!("{id} was not made by run {run}; nothing changed{}", pending_note(record, run))
}

/// A sentence naming the writes a run's record holds with no known outcome, or nothing when it
/// holds none: ` Run x holds writes with no known outcome: create Night, delete movie.`
pub(super) fn pending_note(record: &crate::agent_run::RunRecord, run: &str) -> String {
    if record.pending.is_empty() {
        return String::new();
    }
    let list: Vec<String> = record.pending.iter().map(|p| format!("{} {}", p.op, p.scene)).collect();
    format!(". Run {run} holds writes with no known outcome: {}.", list.join(", "))
}

/// A write failed after its pending entry was saved. The entry is removed only when the write
/// certainly did not happen: the daemon refused it (an API error under `500`), or nothing was
/// ever connected to (`NotRunning`, `NotTrusted`). Every other failure keeps the entry, because
/// the request may have reached the daemon first: no answer, a `5xx`, and an error the transport
/// raised mid-request (a reset after the body went out). The record is saved again after the
/// removal; if that fails, the entry stays, which only says more.
pub(super) fn settle_pending(record: &mut crate::agent_run::RunRecord, op: &str, scene: &str, error: &CliError) {
    let refused = match error {
        CliError::NotRunning(_) | CliError::NotTrusted(_) => true,
        CliError::Api { status, .. } => *status < 500,
        CliError::NoAnswer(_)
        | CliError::Refused { .. }
        | CliError::SavedWithoutRecord(_)
        | CliError::Other(_)
        | CliError::Choose { .. }
        | CliError::NeedsPerson(_) => false,
    };
    if refused {
        clear_pending(record, op, scene);
    }
}

/// Removes a pending entry and saves the record; a failed save leaves the entry on disk.
pub(super) fn clear_pending(record: &mut crate::agent_run::RunRecord, op: &str, scene: &str) {
    record.finish(op, scene);
    let _ = record.save();
}

/// The record of a run that is about to write for the first time: the one it has, or a new one
/// started from the scenes as they are now (the `before` an undo needs).
pub(super) fn record_for_write(
    api: &dyn Api,
    run: &str,
    existing: Option<crate::agent_run::RunRecord>,
) -> Result<crate::agent_run::RunRecord, CliError> {
    match existing {
        Some(record) => Ok(record),
        None => {
            let list = api.call("GET", canvas_proto::api::routes::SCENES, None)?;
            Ok(crate::agent_run::RunRecord::start(run, &list))
        }
    }
}

/// Saves the record with a write pending, before the request goes out. A record that cannot be
/// written sends nothing.
pub(super) fn begin_write(record: &mut crate::agent_run::RunRecord, op: &str, what: &str) -> Result<(), CliError> {
    record.begin(op, what);
    record
        .save()
        .map(|_| ())
        .map_err(|e| CliError::Other(format!("{e}; nothing was sent")))
}

/// The refusal for a thing a run did not make: `<what> was not made by run <run>; nothing
/// changed`, with the writes the run holds with no known outcome named.
pub(super) fn not_made_by(record: &crate::agent_run::RunRecord, run: &str, what: &str) -> CliError {
    CliError::Other(format!("{what} was not made by run {run}; nothing changed{}", pending_note(record, run)))
}

/// The fingerprint of a document as the daemon answered it: [`crate::agent_run::fingerprint_value`].
pub(super) fn fingerprint_of(value: &serde_json::Value) -> String {
    crate::agent_run::fingerprint_value(value)
}

/// `<thing> changed since run <run> saved it; <tail>`: the #856 refusal for content the run
/// did not save. `tail` is `nothing deleted` or `nothing changed`, with any `--force` sentence
/// the caller adds after it.
pub(super) fn changed_sentence(thing: &str, run: &str, tail: &str) -> String {
    format!("{thing} changed since run {run} saved it; {tail}")
}

/// True when what the run saved is not what is there now. A `changed_by_other` the run saved
/// over the person's edit settles it for good; a recorded fingerprint compares content (its
/// `rev` aside); with neither, the `rev` is all there is, as before.
pub(super) fn named_changed(
    made: &crate::agent_run::MadeNamed,
    current: &serde_json::Value,
    current_rev: Option<u64>,
) -> bool {
    if made.changed_by_other {
        return true;
    }
    match &made.fingerprint {
        Some(fingerprint) => fingerprint_of(current) != *fingerprint,
        None => current_rev.unwrap_or_default() != made.rev,
    }
}

/// True when a file's `rev` shows it was written from what is there now, so a run may save it over
/// a thing someone else changed. A thing deleted and made again starts its `rev` over: while that
/// `rev` has not passed the one the run saved, a file from before the delete can carry the same
/// number, and it proves nothing.
pub(super) fn read_since_the_change(file_rev: Option<u64>, current_rev: Option<u64>, same_content: bool, run_rev: Option<u64>) -> bool {
    current_rev.is_some() && file_rev == current_rev && (same_content || current_rev > run_rev)
}

/// True when a scene is not what the run saved, by the same three measures as
/// [`named_changed`]: the flag, then the fingerprint, then the `rev`.
pub(super) fn scene_changed(made: &crate::agent_run::MadeScene, current: &serde_json::Value) -> bool {
    if made.changed_by_other {
        return true;
    }
    match &made.fingerprint {
        Some(fingerprint) => fingerprint_of(current) != *fingerprint,
        None => current.get("rev").and_then(|v| v.as_u64()).unwrap_or_default() != made.rev,
    }
}

/// True when a fan profile is not what the run saved: the flag, then the fingerprint over
/// its content, then (no fingerprint recorded) the `rev` when both sides carry one.
pub(super) fn fan_profile_changed(detail: &crate::agent_run::MadeFanProfile, current: &serde_json::Value) -> bool {
    if detail.changed_by_other {
        return true;
    }
    match &detail.fingerprint {
        Some(fingerprint) => fingerprint_of(current) != *fingerprint,
        None => match (detail.rev, current.get("rev").and_then(|v| v.as_u64())) {
            (Some(was), Some(now)) => now != was,
            _ => false,
        },
    }
}

/// True when a preset's props are not what the run saved: the flag, then the fingerprint over
/// the props. A record with no fingerprint keeps today's behavior: nothing to compare.
pub(super) fn preset_changed(made: &crate::agent_run::MadePreset, props: &serde_json::Value) -> bool {
    if made.changed_by_other {
        return true;
    }
    match &made.fingerprint {
        Some(fingerprint) => preset_fingerprint(props) != *fingerprint,
        None => false,
    }
}

/// The fingerprint of a preset's props, for noting what a save or replace saved. The props go in
/// one level down: at the top a `rev` is left out, and an effect may have a property of that name.
pub(super) fn preset_fingerprint(props: &serde_json::Value) -> String {
    fingerprint_of(&serde_json::json!({ "props": props }))
}

/// True when an effect's source is not what the run imported: the flag, then the fingerprint
/// over the source as the daemon read it back.
pub(super) fn effect_source_changed(made: &crate::agent_run::MadeEffect, source: &str) -> bool {
    if made.changed_by_other {
        return true;
    }
    match &made.fingerprint {
        Some(fingerprint) => crate::agent_run::fingerprint_text(source) != *fingerprint,
        None => false,
    }
}
