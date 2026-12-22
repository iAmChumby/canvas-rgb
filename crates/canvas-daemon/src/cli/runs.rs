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
        CliError::NoAnswer(_) | CliError::Other(_) => false,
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
