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
  failures after a successful daemon write reported `saved: false` (`CliError::SavedWithoutRecord` across all 14 sites), and `config export` and `diag dump-frames` ignored `--json`.

## Not known yet, could not be read, empty, and a real answer look alike

A page treats a null list or a failed read as an empty list (a count of 0, settings still open for a
stage that is gone, a saved display still marked Unsaved because its head shows nothing, a dismissed
note hiding a live problem, Blink keys vanishing when the lights fail). The fix reuses the shared
loading, failed-read and empty states and keeps each state distinct.

- [#920](https://github.com/iAmChumby/canvas-rgb/issues/920): Peripherals, Displays, the status strip
  and Devices. A digit count of 0 is the daemon's unknown sentinel and reads as not connected.
  `DisplayStatus.saved` says whether a config is stored, so a stored display that shows nothing
  is not marked Unsaved; an older daemon without the field falls back to what the head shows.
