# `cause:state-token`: a state token taken before an await and given back only on the happy path

A route or task marks something as busy or in flight before it awaits, and takes the mark away at the
end of the success path only. Every other exit — an error, a panic, a join error, a canceled or
dropped task — leaves the mark set. The next caller reads the mark as true, so it either joins work
that is already dead or is refused, and nothing can clear it until a restart.

- [#95](https://github.com/iAmChumby/canvas-rgb/issues/95), PR #100: a stack draft or preview whose
  build failed kept its token in `in_flight`. `begin_build` wrote it before the blocking build, and
  `take_in_flight_if` ran only after the build *and* the apply succeeded; the `?` on the build error
  (`crates/canvas-daemon/src/draft.rs`, `crates/canvas-daemon/src/preview.rs`) returned first. Later
  beats joined the dead build and answered `200 applied:true`, so a bad HTML source looked applied
  forever. Fix: `BuildLease`, a drop guard taken right after `begin_build`, which takes only its own
  token back (`draft.rs`, `preview.rs`); the join answers the stored build error (422) when the
  failure is known. Tests: `a_failed_draft_build_answers_its_error_on_every_beat`,
  `a_builder_that_panics_leaves_the_draft_route_free`,
  `a_builder_that_panics_leaves_the_preview_route_free` (`crates/canvas-daemon/tests/stacks.rs`).
- [#917](https://github.com/iAmChumby/canvas-rgb/issues/917) round 2: the draft routes took
  ownership of the lights route (`EpochBook::offer` in `crates/canvas-daemon/src/draft.rs`)
  before the build, the busy check and the HTML limit, and gave it back nowhere: a refused PUT
  (broken source, busy, limit, safe start) left its epoch owning the route, so the running
  draft's owner got `applied: false` on its next beat and an epoch-less PUT was locked out.
  Fix: `EpochBook::offer_undo` captures the owner, ceiling and live sequence before the offer
  changes them, and `undo_offer` puts them back (and forgets a newly inserted epoch whole)
  when the PUT is refused and its offer still stands; every refused exit in the HTML, stack
  and pattern draft PUTs calls it. Regression tests:
  `a_refused_put_leaves_the_running_draft_and_its_owner_alone` and
  `a_refused_put_with_nothing_running_leaves_no_owner_behind`
  (`crates/canvas-daemon/tests/effects_editor.rs`), plus the `undoing_an_offer_*` unit tests in
  `crates/canvas-daemon/src/epoch.rs`. Rule: a PUT takes ownership of the route only when its
  draft is accepted; a refused PUT rewinds the offer it made.
- **Class fix:** done for this PR's routes, with the drop guard as the pattern the sibling guards
  already use (`peripherals::ReadingGuard`, `thumbnail::GiveUpAtGuard`). Sibling search, same PR:
  `api/preview.rs` `run` gave the subscriber count and the engine's preview sink back only at the end
  of its loop (a canceled socket left the engine rendering for nobody) — now `Session`'s drop;
  `StackPreview::engine` set `configured` before reading the layout (a caller dropped in that window
  left the engine unconfigured for good) — the flag is now set last; `first_run::maybe_run` cleared
  `RUNNING` after `run` returns, so a panic in the task left the first run off for the daemon's life —
  now `RunningGuard`'s drop.
- **Left open:** no route was found that takes a token into a *lock* and relies on the happy path:
  the API's per-route guards are RAII already (`effect_writes`, `preview_slots`, the adapters'
  `tokio::sync::Mutex`). When adding a route that starts asynchronous work, take the token and the
  guard in the same statement.
