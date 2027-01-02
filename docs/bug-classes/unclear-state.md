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

## A locked control that names the wrong cause

The reason shown is true of the code path and false about what the person can do.

- [#925](https://github.com/iAmChumby/canvas-rgb/issues/925): with no motherboard fan chip the graphics
  fans said a fan map was not confirmed, which could not be done. The reason now comes from the chip
  open's answer (`no_board_chip_reason` in `crates/canvas-svc/src/fans.rs`), pinned by
  `off_by_default_the_fans_stay_automatic_and_the_reason_names_the_cause`.

## A failure said in the corner

The control that failed is on screen and the person is looking at it, and the error arrives as a
toast at the bottom right.

- [#798](https://github.com/iAmChumby/canvas-rgb/issues/798): every error toast was settled, one by
  one: beside its control with `<ErrorState compact>` (what failed, the next step, cleared on the
  next try), or a toast because the control is gone. The class fix is
  `app/web/src/test/errorToastGuard.test.ts`: a `notify()` that carries an error fails unless it is
  on that file's list with its reason. Its limit: a plain sentence whose tone is held in a variable
  is not seen.

## A control that says the opposite of what happened

- [#919](https://github.com/iAmChumby/canvas-rgb/issues/919) A-214: lights removed from every
  group held their last colors on screen. The daemon's feed (`/api/v1/preview/lights`) names
  only the lights a group plays, so deleting the last group stopped frames for its lights while
  the resend index still listed them, and `useLightFeed` only overwrote lights a frame named.
  The shared lookup now answers nothing for a light no group of the active scene owns and drops
  its held colors — the same rule the demo feed always had (`demoLightColours` leaves an
  ungrouped light black). A frame that merely skips a grouped light never blanks it. The rail
  strip repainted only on frames, so it also redraws when the scenes answer changes. Tests:
  `useLightFeed.test.ts` ("goes dark for a light no group owns once its group is deleted (#919
  A-214)") and `RailStripLive.test.tsx`, red before (the removed light kept `[0, 0, 255]`, the
  cells stayed purple), green after.
- [#926](https://github.com/iAmChumby/canvas-rgb/issues/926): copy buttons and Finish setup.
  `Copy details` on the fan warning copied `Windows: unknown` unless Report issue had already
  fetched the report (`app/web/src/shell/GlobalBanners.tsx`); it now asks `api.aboutReport()` once
  when the banner's keys appear and writes in the press itself, with the Windows version once it
  has arrived and with `unknown` only when that fetch failed or has not answered. Copy buttons kept saying `Copied` after a later
  refusal (RecoveryKeys, ErrorState, HelpView, ReportIssue, DiagnosticsPanel); one shared hook
  (`app/web/src/lib/clipboard.ts`, `useClipboardCopy` with `COPY_REFUSED`) now clears `Copied` and
  shows the refusal beside the button. The site's Copy button and docs PageActions
  (`site/src/lib/clipboard.mjs`, `site/src/lib/useCopyStatus.ts`) check `response.ok`, check the
  `execCommand` boolean and say `Copy failed` instead of `Copied` on refusal. Finish setup
  (`app/web/src/views/setup/SetupChecklist.tsx`) closed only after `refreshStatus()`, so a failed
  or slow re-read put the checklist straight back; the saved finish now marks the local status
  complete and closes before the re-read, while a failed save stays open with its error. Tests:
  `CopyButtons926.test.tsx`, `SetupChecklist.test.tsx` (saved finish with failed and pending
  re-read, failed save), `HelpView.test.tsx`, `site/tests/clipboard.test.mjs`; red before the
  fixes, green after. **The rule:** a control claims success only after the action confirmed it,
  and a later refusal clears the earlier success.
- [#919](https://github.com/iAmChumby/canvas-rgb/issues/919): a control or choice kept an old
  value because nothing re-checked it. The effect picker answered starting values and presets
  from a session memory nothing invalidated (only the sheet's own preset save refetched), so a
  change made on the Effects page or in another window applied stale values until a reload.
  Now opening the picker or the sheet always reads the detail again (an in-flight read is still
  shared, and the remembered detail shows while the fresh one is on its way).
  And the peripheral access switches kept the old position after a refused toggle, although the
  daemon saves the access first and only then can fail to open the device; the page now reads
  the device again after any access failure, keeping the refusal readable.
  Tests: `EffectPicker.test.tsx` (reopening previews the new starting values),
  `PeripheralWriteErrorPerDevice.test.tsx` (saved access shown after the open failure).
  **The rule:** a remembered or refused value is re-read before it is shown or applied again.

## Command-line exit codes and JSON answers

- [#914](https://github.com/iAmChumby/canvas-rgb/issues/914): fixed six mismatches between what
  `canvas-rgb` did and what its exit code or `--json` output reported: `effects check --json`
  printed a second envelope after its report (`CliError::Refused`), `effects draft clear --epoch`
  and its sibling `stacks preview stop --epoch` exited 0 when `applied` was `false`, stdout writes
  panicked on a closed pipe (`write_stdout`), saving a file carrying `rev` to a missing fan profile,
  stack or pattern said it was "removed in another window" (`refuse_rev_on_missing`), `record.save()`
  failures after a successful daemon write reported `saved: false` (`CliError::SavedWithoutRecord` across all 14 sites), and `config export` and `diag dump-frames` ignored `--json`.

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

## Not known yet, could not be read, empty, and a real answer look alike

A page treats a null list or a failed read as an empty list (a count of 0, settings still open for a
stage that is gone, a saved display still marked Unsaved because its head shows nothing, a dismissed
note hiding a live problem, Blink keys vanishing when the lights fail). The fix reuses the shared
loading, failed-read and empty states and keeps each state distinct.

- [#920](https://github.com/iAmChumby/canvas-rgb/issues/920): Peripherals, Displays, the status strip
  and Devices. A digit count of 0 is the daemon's unknown sentinel and reads as not connected.
  `DisplayStatus.saved` says whether a config is stored, so a stored display that shows nothing
  is not marked Unsaved; an older daemon without the field falls back to what the head shows.
- [#919](https://github.com/iAmChumby/canvas-rgb/issues/919): the last reading stays up as if current
  after its source stops. The rail decides from one place, `serviceDown` in `app/web/src/lib/store.ts`
  (the store's `statusError` once the held status is dropped on the second failed read, so one missed
  poll holds the values and the second blanks them), and the status details say "not answering" for
  the links behind a stopped service instead of "connecting". Tests:
  `app/web/src/shell/__tests__/RailOldReadings919.test.tsx`. **The rule:** a value whose source has
  stopped is blank, and the one store answer that says so is the only gate.

- [#920](https://github.com/iAmChumby/canvas-rgb/issues/920): the pickers. `Select` keeps
  `chosen = -1` for an absent value: no trigger span is shown, no row is `aria-selected`, the
  accessible name omits the value, and `aria-activedescendant` names nothing when the list is
  empty; `onChange` fires only on an explicit pick, so a caller's held value survives a save.
  The library mirrors the chooser popover (#734): a null list with the read's error shows
  "The effect list could not be read" with a Retry, without one it shows skeleton lines, and
  "No effect matches that." is left for a list that was read and is empty. `StackStage` passes
  a failed preview to the stage's existing `feedFailed` wait end. AddDevices says "No devices
  yet." when the lights were read and there are none, says so while they are not read, and "No other group holds a device." for an empty
  other-groups section. The check is the per-state tests beside each fix
  (`SelectAbsent920`, `LibraryStates920`, `StagePreviewFail920`, and the AddDevices and
  DisplaysView cases); it cannot see a caller that syncs its held value to the first option on
  its own, so each `Select` caller was audited for what it shows and saves while absent.

## An id shown as a name

A device is gone, its name went with it, and the code falls back to its id: a USB id is a long system path.

- [#1229](https://github.com/iAmChumby/canvas-rgb/issues/1229): the label of a light (`gone_device_name` in
  `crates/canvas-daemon/src/api/lights.rs`) and the area of a stack layer (`deviceName` in
  `app/web/src/lib/groupCanvas.ts`, the one copy). **The rule:** a missing device gets a readable stand-in,
  never its id. Tests: `a_light_whose_usb_device_is_gone_is_named_without_its_path` and the `areaWords` case
  in `groupCanvas.test.ts`.
