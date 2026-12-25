# `cause:react-lifecycle`: an effect restarts because a parent re-rendered

An effect lists a callback or object that a parent creates inline. The shell re-renders every
second on the status poll, so the effect tears down and starts again before it can finish.

- [#12](https://github.com/iAmChumby/canvas-rgb/issues/12): toasts never cleared. `ToastHost` passed
  `onDone={() => remove(t.id)}`, the timer effect depended on it, and the 1 s status tick restarted
  the 2.6 s timer forever. Fix: the timer depends on the toast id only; the callback lives in a ref.
  Regression test: `components/__tests__/Toast.test.tsx` (the editor's first unit test; it went away with `ToastHost`).
- **Class fix:** not yet (one bug). Sibling search found no second case: every other effect with a
  callback dependency only re-binds a listener, is guarded by a ref, or is a `useMemo` (`CommandPalette.tsx`,
  `Popover.tsx`, `IdentifyWalker.tsx` (removed in #338) re-bind listeners; `OnboardingGate.tsx`,
  `LayoutView.tsx`, `Onboarding.tsx` are ref-guarded one-time actions).

- [#295](https://github.com/iAmChumby/canvas-rgb/issues/295): the fan header editor was keyed on the
  polled mode (`FansView.tsx`) and drew the polled mode, so a poll that landed before the service's
  answer remounted it and dropped the mode and curve points being edited. Fix: the editor keeps its own
  draft and takes the service's mode only when nothing is pending and the mode was not its own
  (`app/web/src/views/__tests__/FansEditorDraft.test.tsx`). Siblings: `DisplaysView.tsx` keys each card
  on its saved config (`JSON.stringify(row.config)`), so a save from elsewhere resets that card's draft;
  left as is, it is stated in its comment.
- The same issue's other half was in the daemon, not React: `PUT /fans/hot` built the whole-config push
  from `fans_last`, which is empty after a daemon start and never sees `SetHeaderMode`, so the first
  hot-limit set reset every header to BIOS. Fix: a whole-config push starts from the config the service
  holds, asked for over the pipe (`GetFanConfig`; `crates/canvas-daemon/src/api/fans.rs`
  `base_fans_config`). The daemon never reads `%ProgramData%\canvas-rgb\fans.toml` itself: that tree's
  owner and reparse-point checks belong to the service, so the first cut, which read the file, was
  refused in review. The mode and profile PATCHes take the same `fans_last` lock the pushes hold, so a
  push cannot replace a change made inside its window, and `put_profile` reads the base before its first
  send. Tests in `crates/canvas-daemon/tests/api.rs` (`issue295_*`). Rule: a writer that replaces a whole
  config asks the owner for its current copy, never its own cache, never a file the owner guards, and
  never the defaults.
- [#481](https://github.com/iAmChumby/canvas-rgb/issues/481): an editor closed while an undo's light
  write was in flight put its pattern back on the lights. The hook canceled its queued frame on
  unmount, but the write landed afterwards and `finishUndo → restore → applyDoc → schedule` queued a
  new one; `send` checked `alive` only after the PUT, so a draft was revived for up to `DRAFT_LEASE`
  (15 s) after the unmount's DELETE (`app/web/src/views/patterns/usePatternEditor.ts`,
  `app/web/src/views/patterns/PatternEditor.tsx`). The shape picker's PATCH had the same window.
  Fix: the hook marks itself unmounted in its cleanup and refuses to schedule after that; `send`
  checks `alive` before the PUT and `chooseShape` checks it after its PATCH. Regression tests:
  `app/web/src/views/patterns/__tests__/PatternUndo491.test.ts` "P5: unmounting during the undo's light
  write sends no draft afterwards" and `PatternSpin.test.tsx` "closing the editor during a pending undo
  write sends no draft after the DELETE (#491)". Rule: an async continuation of an editor action checks
  that its owner still exists before it sends anything; a request guard checked only on the answer is
  checked on the send too.
- [#171](https://github.com/iAmChumby/canvas-rgb/issues/171), again in #481 (the fix for the entry above
  broke it): the `mounted` ref the unmount guard reads started `true` and only its cleanup wrote it,
  `mounted.current = false`. StrictMode (`reactStrictMode: true` in `next.config.ts`) mounts, runs the
  cleanup and mounts again on the same instance, so the flag stayed `false` for the editor's whole
  life and `schedule()` dropped every draft: nothing reached the lights (`usePatternEditor.ts`). Fix:
  the effect body sets the flag back to `true`, as `EffectEditor.tsx` already did after #171. Class
  fix: `app/web/src/test/mountGuard.test.ts` reads every source and fails on a file that writes
  `mounted`/`alive`/`isMounted` `.current = false` and never `= true`; the pattern editor is also
  tested under `<StrictMode>` (`PatternGesture491.test.tsx` "S1"). Rule: a lifecycle flag is set in
  the effect body and cleared in its cleanup, never initialized and only cleared.
- #481, the same pass: the Spin slider's gesture gate was a boolean opened by a keydown and closed by
  any keyup, a pointer end or nothing (focus loss sends no keyup). A held key then pushed one history
  entry per repeat, or its Spin/Off click was lost. Fix: the `Slider` owns the gesture as the set of
  inputs that are down; it begins with the first and ends once with the last, or on blur or unmount
  (`app/web/src/components/Slider.tsx`, `components/__tests__/SliderGesture.test.tsx`). Rule: a
  gesture that brackets history is owned by the control that sees every input of it, not by flags the
  callers flip.
- [#917](https://github.com/iAmChumby/canvas-rgb/issues/917) round 2: the effect editor's draft
  answers were applied in arrival order, so with one window open a slow PUT could answer a Stop
  or a preset pressed after it and the window said another window had the lights. Fix: every PUT
  and Stop takes the next request number and an older answer is ignored outright; every Try
  starts a new session (epoch) and only beats and presets reuse it; a preset's answer schedules
  the next beat. Adoption on open took any HTML draft on the lights: now only this tab's own,
  told by the epoch kept in session storage for that effect when its PUT was applied.
  Regression tests: `views/__tests__/EffectDraftAdopt917.test.tsx` (Stop during a slow start,
  preset while a beat builds, Try after losing the lights, this tab's draft after a reload, a
  different effect's draft and another window's draft left alone). Rule: an async answer is
  applied only when it is still the newest request its owner sent.
- [#917](https://github.com/iAmChumby/canvas-rgb/issues/917) round 2, the scene rename: a rename
  waiting behind a saving group edit was written through `edit`, which writes to whichever scene
  is active when it runs, so switching the active scene while it waited put the name on the
  wrong scene. Fix: the rename re-checks its scene is still active just before the queued write
  and otherwise goes to its own scene's route by id. Regression test: `scenes/__tests__/useScene.test.ts`
  "a rename waiting while the active scene changes is written to the scene it was made for".
  Rule: an async continuation writes to the target it captured, never to a "current" target it
  re-reads after an await.
- [#917](https://github.com/iAmChumby/canvas-rgb/issues/917) round 2, the pattern editor's light
  records: the next open after a close decided a light's whole record at once instead of field
  by field, so one field changed elsewhere lost the put-back of the fields still ours and
  dropped the record; and the record held the last written value only after the PATCH answered,
  so a close in between reported our own change as another window's. Fix: the open uses the same
  per-field plan as the restore, and the intended value is persisted before the PATCH is sent
  and taken back when the PATCH is refused. Regression tests:
  `patterns/__tests__/PatternOrderRestore.test.tsx` (mixed record decided per field; intended
  value in the record before the PATCH answers). Rule: a record of a write is updated to what
  the write intends before the write is sent, and a refusal puts it back.
- [#886](https://github.com/iAmChumby/canvas-rgb/issues/886), and #800 before it on the status strip:
  a surface's own window or document listener (a press outside, Escape, an Alt key) was added in
  `useEffect`. React runs that after the surface is painted unless a press or a key drew it, so a
  surface drawn by a timer or an answer was on screen before it could be closed. Fix: those listeners
  are added in `useLayoutEffect` (`Popover`, `useFocusTrap`, `useAccessKeys`, `Select`, `ColorField`,
  `CommandPalette`, the chain overlays, the fan note, the area picker, the leave prompt); test
  `components/__tests__/EarlyPress.test.tsx`. Drag listeners start from a press, where React runs
  effects at once, and stay. Rule: a listener that belongs to something that has just appeared is a
  layout effect.
