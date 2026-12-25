# `cause:unclear-state`: the app knows what happened and the person cannot tell

The screen or an answer leaves the person without what happened, or what to do next. The label covers
many surfaces. This file records the closures that have a check; the design rules are in the issues.

## Raw errors in a daemon answer

A handler builds its answer with `format!("could not save ...: {e}")`, so a failed save ends in an
operating-system sentence or an error code.

- [#730](https://github.com/iAmChumby/canvas-rgb/issues/730): the display save and the effect read.
- [#801](https://github.com/iAmChumby/canvas-rgb/issues/801): the other save paths. The class fix:
  - `ApiFailure::logged` (`crates/canvas-daemon/src/api/mod.rs`) sends the raw error to the log, and
    `unwritten` there writes the sentence and next step of a failed save.
  - `no_new_answer_pastes_a_raw_error` (`crates/canvas-daemon/tests/save_errors.rs`) fails when a line
    in `crates/canvas-daemon/src/api/` puts `{e}`, `{error}`, `{err}`, `{message}` (or `{e:?}`, or
    `("{}", e)`) into a string, or gives `e.to_string()` to a 500 or 503, and is not on its list of
    answers that are not a failed write. Its limits: it reads one line at a time, knows only the
    names `e`, `error`, `err` and `message`, skips everything after a file's first `#[cfg(test)]`,
    lets an allowed phrase excuse its whole line, and sees nothing built outside `api/`.
- [#794](https://github.com/iAmChumby/canvas-rgb/issues/794): the raw error still reaches a problem report.
  `ApiFailure::logged` also puts it in the answer's `details`, which the edge layer scrubs; the editor shows it
  only behind Details and Copy error (`detailsOf` in `app/web/src/lib/errors.ts`), never in the message.

## A failure said in the corner

The control that failed is on screen and the person is looking at it, and the error arrives as a
toast at the bottom right.

- [#798](https://github.com/iAmChumby/canvas-rgb/issues/798): every error toast was settled, one by
  one: beside its control with `<ErrorState compact>` (what failed, the next step, cleared on the
  next try), or a toast because the control is gone. The class fix is
  `app/web/src/test/errorToastGuard.test.ts`: a `notify()` that carries an error fails unless it is
  on that file's list with its reason. Its limit: a plain sentence whose tone is held in a variable
  is not seen.

## Command-line exit codes and JSON answers

- [#914](https://github.com/iAmChumby/canvas-rgb/issues/914): fixed six mismatches between what
  `canvas-rgb` did and what its exit code or `--json` output reported: `effects check --json`
  printed a second envelope after its report (`CliError::Refused`), `effects draft clear --epoch`
  and its sibling `stacks preview stop --epoch` exited 0 when `applied` was `false`, stdout writes
  panicked on a closed pipe (`write_stdout`), saving a file carrying `rev` to a missing fan profile,
  stack or pattern said it was "removed in another window" (`refuse_rev_on_missing`), `record.save()`
  failures after a successful daemon write reported `saved: false` (`CliError::SavedWithoutRecord`
  across all 14 sites), and `config export` and `diag dump-frames` ignored `--json`.

## An outcome one process knows and the next never reads

The installer, the service and the tray each hold one piece of an update's outcome. A piece written
for the next process (`update-result.json`) was only read on the path that expected success, or was
never rewritten when a later step failed after an ok report already stood.

- [#926](https://github.com/iAmChumby/canvas-rgb/issues/926): a failed command-line update set no
  state in the tray (`settle_unrecorded_update` returned on `!ok`); a failed per-user step after a
  service update was logged by the service while setup's earlier `ok:true` stood, so the tray said
  "Updated"; and a `--after-update` start waited up to 30 minutes for a report from a setup that
  was already over. The class fix is to settle from the report file on every `--after-update`
  start (ok recorded for the running version, not-ok shown for the running version or a newer
  one, each report file once and only once its setup has ended), to have the service rewrite that
  same file when its step fails (every tray version reads it the same way), and to wait only while setup is not
  known to be over.
