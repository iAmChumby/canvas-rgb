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

## Not known yet, could not be read, empty, and a real answer look alike

A control or list drawn from a value that has not been read, failed to read, or is absent from
its options was rendered as if the value were known: `Select` clamped a missing value to the
first option (`Math.max(0, findIndex(...))`), the stack builder's library said "No effect
matches that." for an unread or failed list, a failed preview left the stage canvas waiting
forever, and the add-devices sections claimed every device was placed when there were none.

- [#920](https://github.com/iAmChumby/canvas-rgb/issues/920): the pickers. `Select` keeps
  `chosen = -1` for an absent value: no trigger span is shown, no row is `aria-selected`, the
  accessible name omits the value, and `aria-activedescendant` names nothing when the list is
  empty; `onChange` fires only on an explicit pick, so a caller's held value survives a save.
  The library mirrors the chooser popover (#734): a null list with the read's error shows
  "The effect list could not be read" with a Retry, without one it shows skeleton lines, and
  "No effect matches that." is left for a list that was read and is empty. `StackStage` passes
  a failed preview to the stage's existing `feedFailed` wait end. AddDevices says "No devices
  yet." when the lights list itself is empty and "No other group holds a device." for an empty
  other-groups section. The check is the per-state tests beside each fix
  (`SelectAbsent920`, `LibraryStates920`, `StagePreviewFail920`, and the AddDevices and
  DisplaysView cases); it cannot see a caller that syncs its held value to the first option on
  its own, so each `Select` caller was audited for what it shows and saves while absent.
