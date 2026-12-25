# `cause:retry-after`: a wait the server names, trusted past the render it gates

A route answers 503 with `Retry-After`, and the client schedules its retry with exactly that wait.
A wrong, abusive or future header then holds the client in "busy" for as long as the header says.
The handle of the timer that holds that wait is overwritten when a new one is stored, so two
retries can wait for one busy answer.

- [#97](https://github.com/iAmChumby/canvas-rgb/issues/97): both faults hit twice, once in the code
  editor and once in the stack builder, which inherited the editor's design. The class fix shipped
  in PR #169 (`a0e19da`, `1010c17`), released in 0.8.3 (`CHANGELOG.md`, the 0.8.3 section with the #97
  line):
  - the wait is clamped to `MAX_PREVIEW_RETRY_MS = 30_000` at both call sites
    (`app/web/src/views/effects/EffectEditor.tsx`, `app/web/src/views/effects/usePreview.ts` — the
    latter moved out of `StackBuilder.tsx` in #257 phase 4). 30 s because the renderer's own budget is
    30 s (`RENDER_BUDGET`, `crates/canvas-daemon/src/thumbnail.rs`) and the editor's preview deadline is
    35 s (`EFFECT_PREVIEW_TIMEOUT_MS`, `app/web/src/lib/api.ts`), so a retry inside one render cycle is
    always honored and a header past the cycle is not; the daemon's contract is `Retry-After: 1`
    (`crates/canvas-daemon/src/api/editor.rs`, the 503 with `.with_retry_after(1)`).
  - the retry timer is cleared before the ref is overwritten at the start of every run
    (`runPreview` in `EffectEditor.tsx`, `sendPreview` in `usePreview.ts`), so one busy answer costs one
    retry and never two; a busy daemon is tried once, not polled.
  - an in-flight preview a newer draft supersedes is let go of client side: `send`/`request` take an
    optional `{ signal }` (`app/web/src/lib/api.ts`), a caller abort surfaces as `AbortError` (not the
    deadline's `ApiFailure`), and the editor drops aborts in its catch. Regression tests:
    `app/web/src/views/__tests__/EffectPreviewRetry.test.tsx`, `StackPreviewRetry.test.tsx`,
    `StackPreviewRetryTimer.test.tsx`; the five of them fail on the pre-#169 tree and pass on it and
    after it.
- **The daemon keeps rendering an aborted request.** The preview's slot permit
  (`tokio::sync::OwnedSemaphorePermit`) is moved into the blocking task (`let _slot = slot;` inside the
  `spawn_blocking` closure, `crates/canvas-daemon/src/api/editor.rs`), with the note that a client that
  goes away does not free the slot while the render still runs. The client abort frees only the client's
  socket; the render is not canceled and the slot stays held for its full budget.
- **Sibling search:** `git grep retryAfterMs` — the two preview call sites above are the only consumers,
  and both clamp; `git grep -i retry-after` finds no other schedule built on a server-told wait.
- **Rule:** a schedule built from a server-told wait is clamped to the caller's own render budget, and
  a timer stored in a ref is cleared before the ref is overwritten.
- Left: the installed-app checks on #97 (Back/Forward and mouse back with unsaved code, the close/reload
  warning, CSS `round()` in WebView2), the phone code layer and screen readers need the installed app
  and are out of the fakes' reach. #97 carries no `cause:` label (not applied; left to the main agent).
- [#926](https://github.com/iAmChumby/canvas-rgb/issues/926): a failed "tell the tray" was treated
  as done. Opening What's new sent `update_dismiss_updated` and marked the notes seen whether or
  not the tray answered; a failure also blocked any retry for that visit. Fixed in
  `app/web/src/views/UpdatesView.tsx`: only a confirmed dismiss marks the release seen, the
  in-flight version clears on failure, and the next tray state push tries again. Test:
  `UpdatesViewDismiss926.test.tsx` (`retries after a failed dismiss on the next tray update and
  only then counts the notes seen`); fail-before expected 2 dismiss calls and saw 1, pass-after
  sends 2 and keeps the notes readable after the tray clears `updated_to`. **The rule:** a failed
  send is not a finished action; leave it retryable and mark it seen only after the answer
  confirms it.
