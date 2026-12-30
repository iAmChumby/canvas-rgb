# `cause:timing-test`: a test whose verdict depends on how long the machine takes

A test passes on a quiet PC and fails once in a while on a shared CI runner, with no code change. It
checks the right property but reads the verdict off a real clock that a busy runner can push past the
line. Three mechanisms, and one bug the timing only exposed.

- [#39](https://github.com/iAmChumby/canvas-rgb/issues/39), [#47](https://github.com/iAmChumby/canvas-rgb/issues/47):
  `a_parked_engine_costs_almost_no_cpu` failed at 0.5208 % against a 0.05 % budget. 0.5208 % of 3 s is
  15.625 ms, one scheduler tick of `GetThreadTimes`; the budget was below the clock's resolution
  (`crates/canvas-core/src/cpu.rs`). Same test, same number: duplicates.
- [#51](https://github.com/iAmChumby/canvas-rgb/issues/51): `the_load_budget_covers_all_scripts_together`
  timed one loop once and scaled it to "0.9 s a script"; one noisy sample changed how many scripts fit
  in the 2 s budget (`crates/canvas-html/tests/effects.rs`). The same single-sample calibration was in
  `a_tile_render_does_not_hold_its_slot_much_past_its_budget` (`crates/canvas-daemon/src/user_effects.rs`).
- [#59](https://github.com/iAmChumby/canvas-rgb/issues/59): a `findByText` on a promise chain used Testing
  Library's 1 s default on a starved runner (`app/web/src/views/__tests__/PeripheralWrite.test.tsx`);
  vitest's own 5 s test timeout also capped any longer wait.
- [#66](https://github.com/iAmChumby/canvas-rgb/issues/66): `the_wait_for_setup_is_bounded` set a 40 ms
  limit, and `marker_is_overdue` compared whole seconds to `limit.as_secs()`, which is 0; the marker was
  "overdue" whenever the wall clock crossed a second during the test (`crates/canvas-svc/src/update_install.rs`).
  Reproduced locally: 1 failure in 60 runs. A product bug as well: a sub-second limit rounded to nothing.
- [#282](https://github.com/iAmChumby/canvas-rgb/issues/282): `a_panic_in_the_sweeper_does_not_stop_the_next_sweep`
  waited for the draft slot to empty, then read the engine. The sweeper empties the slot before it
  awaits the restore (`crates/canvas-daemon/src/draft.rs` `expire_locked`), so a busy runner read the
  engine in the gap. **Rule:** wait on the thing the assert reads (the engine's effect, a counter the
  fake bumps), never on a flag the code sets before the awaited work.
- [#411](https://github.com/iAmChumby/canvas-rgb/issues/411): `the_timeout_restores_the_length_and_the_lights`
  (`crates/canvas-daemon/tests/chains.rs`) waited for the header's length, then read the restore
  record, the hold and the session at once. The daemon ends those after it restores the length, so
  a busy runner read them in the gap. The same rule as #282: each state the assert reads is waited
  for. Two more tests in that file made the same read (`a_failed_rollback_keeps_both_records`,
  `start_up_rolls_back_a_leftover_intent`) and wait now. No guard: the mistake is two correct
  lines in the wrong order, which `timing_class.rs` cannot tell from a read that is safe.
- [#520](https://github.com/iAmChumby/canvas-rgb/issues/520): the D1 test of #509
  (`a_rescan_that_starts_from_an_unsettled_list_awaits_and_ends_with_the_right_answer`,
  `crates/canvas-adapters/tests/openrgb_rescan.rs`) asserted `stall < 600` on the longest gap of a 5 ms ticker,
  and `timing_class.rs` did not know `stall`. `stall`, `stalled`, `stall_ms`, `longest_stall` and
  `longest_stall_ms` are clock words now. The test judges an event instead: the rescan and a refresher run in one
  `tokio::join!`, the refresher waits for the fake to take packet 140 and then asks for a refresh, and the fake
  counts the list reads (`list_reads_probe`); a rescan that awaits answers it with the held list and no read, one
  that spins runs the refresher only after its hold is gone. No timer sits between the packet and the refresh.
  **Rule:** a test of "the runtime kept running" asks what state the other task found, not how long it
  waited to find it.
- [#429](https://github.com/iAmChumby/canvas-rgb/issues/429):
  `a_failed_resize_changes_nothing_and_keeps_the_session_for_a_retry` (`crates/canvas-daemon/tests/chains.rs`)
  failed once in CI with `left: None` where the setup session should be. The wait was right; the product
  was wrong. A refused resize is five seconds of the adapter's silence (`REPLY_TIMEOUT`,
  `crates/canvas-adapters/src/openrgb.rs`) against the setup's six-second idle limit (`SETUP_TIMEOUT_MS`,
  `crates/canvas-proto/src/scene.rs`), so a loaded runner pushed the commit past the limit and the
  identify ticker ended the session under the save. Measured: the refused commit took 5.043 s of the
  6 s; 30 of 30 passes alone and 16 of 16 with two copies at once, and with the limit set to 500 ms the
  old code loses the session in every run. **Rule:** a session that is serving a request does not idle
  out (`identify::SetupService`: every chain route that waits on the device holds one, and the idle
  clock restarts when it ends); a test for that changes the limit, never the wait, so the verdict
  stops depending on how fast the machine is.
- [#479](https://github.com/iAmChumby/canvas-rgb/issues/479): `a_failed_rollback_keeps_both_records`
  (`crates/canvas-daemon/tests/chains.rs`) failed 10 of 40 on main. The test held the commit at its
  final resize with `delay_resizes(1_500)`, but a delayed resize only moves when the new size lands;
  the adapter's re-enumerate after a resize is a plain count request the fake answers at once
  (`crates/canvas-adapters/src/fake.rs`, `REQUEST_CONTROLLER_COUNT`; `openrgb.rs`, `set_zone_size`),
  so the commit ran straight on and its rollback succeeded before the test damaged the snapshot.
  Measured: 33 of 40 runs failed here at `chains.rs`, and the answer named the successful
  rollback ("the chain was not saved: ..."), not the failed one. Fixed by holding the fake's replies
  (`hold_replies(true)`) and waiting on `held_replies()`, the handshake `chain_detach.rs` already
  uses: the commit is parked before its store write and its rollback. 0 failures in 100 runs, and 0
  in 40 runs of four copies at once. **Rule:** park the code by holding the reply it awaits; a hook
  that only moves when a device state lands leaves the code free to run on.
- [#483](https://github.com/iAmChumby/canvas-rgb/issues/483): "sets ring and reversed through the
  lights route" (`app/web/src/views/__tests__/DevicesLights.test.tsx`) failed once in CI with a
  10 s `waitFor`. After the Ring patch the row is busy until the patch and its read-back land, and
  the shape picker and the direction switch are disabled meanwhile (`DevicesView.tsx`,
  `LightControls`: `busy`). The test waited only for the patch call, which lands before the
  read-back, then clicked the disabled switch, and React dropped the click. Measured: 3 of 50 runs
  here, with `data-busy="true"` and `disabled="true"` at the click. Fixed by waiting for the switch
  to be enabled before clicking it. 0 failures in 100 runs. **Rule:** wait for the control you are
  about to click to be usable, not for an earlier side effect of the request.
- [#494](https://github.com/iAmChumby/canvas-rgb/issues/494):
  `commit_during_a_takeover_saves_and_lands_when_the_takeover_ends`
  (`crates/canvas-daemon/tests/chains.rs`) failed with "the scene was not put over the takeover".
  Measured here: 6 failures of 40 suite runs of origin/main (the test alone: 0 of 60; the flake
  needs the suite's load, which is what stretched the window below). The test faked the takeover
  with `land_takeover` directly, outside the draft gate every takeover lands under
  (`crates/canvas-daemon/src/draft.rs`: the draft, the greeting and the pattern edit all take
  `app.draft.gate()` first). A scene apply that was already running holds that gate
  (`crates/canvas-daemon/src/scenes.rs`, `apply_for_devices`) and its end clears the takeover flag
  (`set_held`, `takeover: []`), so a takeover that lands while an apply is in flight is forgotten:
  the commit's guard (`crates/canvas-daemon/src/api/chains.rs`, `if !app.scene.is_taken_over()`)
  then saw no takeover and put the committed scene over it. Traced in a failing run: the takeover
  landed, an apply that had started 29 ms earlier ended and cleared the flag, and the commit
  applied the parts. Every takeover lands under the gate, and every apply that can clear the flag
  holds it except one: deleting an effect re-applies the scene with the gate free, a real product
  race filed as [#500](https://github.com/iAmChumby/canvas-rgb/issues/500). Fixed by landing the fake takeover under the same gate, the
  way the product lands one, and by asserting that the takeover still holds after the commit.
  0 failures in 100 suite runs. **Rule:** a fake of a state the product takes a lock for takes the
  same lock; a state set outside it can be lost by the work that lock keeps apart.
- [#332](https://github.com/iAmChumby/canvas-rgb/issues/332): "the empty builder > queues a click on
  another starter while one is loading, and lands both"
  (`app/web/src/views/__tests__/StackBuilderStarters.test.tsx`) failed once in CI and passed on the
  re-run of the same commit (PR #324, PR #386), with
  `expected [ 'Warm white' ] to deeply equal [ 'Warm white', 'Sparkles', …(2) ]`. The wait was not the
  fault; it was the product's draft mirror. The builder's async edits read `draftRef`, and the builder
  assigned that mirror from a passive effect (`StackBuilder.tsx`), so a commit could land after an edit
  had already written a newer draft. Under load the builder's own first commit (its empty draft) ran
  late: a starter wrote its three layers, the mirror was put back to empty, and the queued starter
  composed on an empty stack (`useStackEdits.ts` `addStack`) and landed alone, overwriting the first.
  Measured in a loaded run of `src/views` (98 files in parallel): the test failed, log order `land
  sunset 3` → `ref-sync 0` → `land warm 1`. The trigger is the loaded machine: the file run alone
  failed once in 48 runs.
- **Class fix:** done (#332) for this mirror. One object, `DraftMirror`
  (`app/web/src/views/effects/draftMirror.ts`): `write()` is what an edit calls with the draft it
  wrote and its version, `commit()` is what the builder's effect calls with the draft React committed
  and its version, and either is ignored when its version is older than the mirror's, so the mirror
  only moves forward. The version comes from `useStackHistory`, which numbers every queued change
  (`versionOf` is the version on screen). Versions rather than arrival times, because both orders
  happen: a commit of an older draft arrives after a write (#332), and a load or a save resets the
  draft after a write (the reverse, which an identity-only rule broke: `StackBuilderStates.test.tsx`
  failed 4 of 6 runs). `addOne` and `addStack` write through the mirror; every other hook still reads
  `draftRef.current`. Test: `app/web/src/views/__tests__/DraftMirror.test.ts` (the late empty commit,
  a reset newer than a write, the write's own commit, a write older than the mirror) and
  `StackHistoryVersions.test.tsx`, which makes the late commit by hand on the real hook, with no
  wait, and checks that undo, redo and a reset each get a newer version. The queue test then passed
  60 times in two loaded runs of `src/views` (30 repetitions of it per run, 100 files in parallel).
- **The rule this adds:** a mirror of React state that async code reads is written by the code that
  writes the state, never assigned from every commit; a commit is followed only when it is at least as new as what
  the mirror already holds. Siblings of the shape, found and not fixed: the same file's two sleeps that decide a
  verdict (`StackBuilderStarters.test.tsx`, 150 ms and 50 ms) and
  `EffectDraft.test.tsx` (120 ms then a count of PUTs, which failed once in a loaded run of
  `src/views` and passed on the next).

- [#45](https://github.com/iAmChumby/canvas-rgb/issues/45), [#55](https://github.com/iAmChumby/canvas-rgb/issues/55)
  (a third sighting on #39): `every_daemon_kill_is_preceded_by_a_line_naming_the_reason` failed with a
  line missing from the capture. The line was not always the same one: the "terminating the daemon" INFO
  (`crates/canvas-svc/src/daemon.rs`), the "daemon crashed; restarting it" WARN next to it, or the
  "no user is logged on yet; waiting for a session" INFO in the logon test. Same test, same symptom:
  duplicates by symptom only. In #55 the neighboring lines of the same capture arrived. The clock-mix
  idea in #55 is FALSE (reaching that branch means the WARN ran).
  - **Mechanism (measured, #45):** tracing-core keeps one `Interest` per callsite for the whole process
    and computes it from the dispatcher of the thread that reached the callsite first
    (`tracing_core::callsite::register` -> `rebuild_callsite_interest`; `Dispatchers::rebuilder` answers
    with the *current thread's* dispatcher while only one dispatcher is alive). A thread with no
    subscriber in sight caches `Interest::never()` for that callsite, and `tracing`'s macro then drops
    every later event on it (`!interest.is_never()`), on every thread. The capture's subscriber was
    installed and enabled throughout: in a failing run the same capture held the "terminating the
    daemon" line and missed the "daemon crashed" line, microseconds apart on the same thread, so the
    subscriber was not the reason and the clock was not the reason. The cache is only recomputed when a
    dispatcher is created, so a capture that starts after the bad registration gets the line back and a
    capture that runs across it does not. The flake needs a test that logs the same line outside a
    capture to run in parallel: the daemon tests do (`a_daemon_the_service_ended_is_recorded_as_stopped`
    and the logon test log the same lines with no capture around them).
- [#36](https://github.com/iAmChumby/canvas-rgb/issues/36): not a test bug. The panic hook queued its line
  behind a deep log backlog, gave up draining after 250 ms and ignored the result
  (`crates/canvas-daemon/src/exit_log.rs`, `logging.rs`); the test was right to fail.
- [#120](https://github.com/iAmChumby/canvas-rgb/issues/120): ten test sites read CodeMirror's `.cm-content`
  (or `.cm-line`, a lint marker) right after finding its host div; the editor loads through `next/dynamic` and
  builds `.cm-content` in an effect, so under load the node was not there yet (`null.focus()`). Fixed with waiting
  helpers in `app/web/src/test/editor.ts`, and `app/web/src/test/editorGuard.test.ts` fails on any direct
  `.cm-*` query in a test file.
- [#170](https://github.com/iAmChumby/canvas-rgb/issues/170): the stack builder's "sends every 400 ms while changes
  keep coming" failed with `expected 300 to be greater than or equal to 350`
  (`app/web/src/views/__tests__/StackBuilder.test.tsx`). The test faked the clock *after* the builder had already
  sent its first preview, so the editor's "last send" was a wall-clock reading, and the drag's first wait came due
  400 ms after that send minus the wall-clock gap between the send and the fake clock's install: the machine's
  speed shortened the drag's wait. Measured: the gap was 60-130 ms when the test ran alone (the first send landed
  one 100 ms window early, the exact failure above) and 4 ms after the file's other tests had run.
- [#178](https://github.com/iAmChumby/canvas-rgb/issues/178):
  `an_unsettled_nonzero_count_at_the_cap_is_logged_with_the_count`
  (`crates/canvas-svc/src/openrgb_tests.rs`) pitted a 1 s tokio ticker and `Instant::now()` against the 5 s
  detection cap: the count the fake server reported, the moment the cap fell on, and whether the count looked
  settled were all read off the wall clock, so a late tick moved the verdict.
- [#250](https://github.com/iAmChumby/canvas-rgb/issues/250): `capture_wiring::an_audio_effect_reads_the_source_and_lights_the_sink`
  waited its full 10 s on CI while the five tests beside it finished in 0.05 s. Not load: a lost wake-up in
  the render loop (`crates/canvas-core/src/engine.rs`). The thread decides "nothing consumes frames, park",
  releases the state lock, then locks again and waits for the change counter (`wake_generation`) to move.
  It read that counter in the second lock, after the gap, so a sink added in the gap was already counted and
  the wait saw no change; the 100 ms `PARK_POLL` only re-loops the same test. The thread slept until the next
  unrelated change, here never. A real fault in the daemon too: a preview or device that connects in that
  gap stays dark. Fixed: the counter is read under the lock that makes the decision. Evidence:
  `a_consumer_that_arrives_between_the_park_decision_and_the_wait_is_not_slept_through` holds the thread in
  the gap with a test hook and fails 20 s on the old read, passes on the new; with a 100 ms sleep injected in
  the gap, the CI test failed 5/5 on the old read and 0/20 on the new (0/20 on the old read with no gap).
  [#143](https://github.com/iAmChumby/canvas-rgb/issues/143) (a first frame not seen within 3 s,
  `canvas-core/src/tests.rs`) has the same symptom and was settled by raising the ceiling to 20 s; the
  ceiling never could have helped a thread that sleeps until the next change. UNKNOWN whether that sighting
  was this race.
- [#194](https://github.com/iAmChumby/canvas-rgb/issues/194): `the_preview_socket_opens_with_only_a_query_token`
  reset once (`10054`). The test opened a real loopback socket for a check of the daemon's HTTP handshake. In
  a loop of the whole `api` test binary on a PC busy with other builds it failed 1 in 45 runs with
  `10060` (the connect timed out) in all three socket tests at once, on the line that opens the socket, with
  the server untouched; sccache's loopback connection timed out the same way on the same PC. So the test read
  its verdict off the operating system's network stack. UNKNOWN: whether the single `10054` of the report
  had the same trigger (its line was not kept). Fixed: these tests run the server over `tokio::io::duplex`
  through axum's `Listener` trait (`serve_in_memory` in `crates/canvas-daemon/tests/common/mod.rs`), so
  nothing between the two ends can drop or reset. The same shape in `tests/stacks.rs` (the preview
  sockets) moved too. After: 0 in 45 runs of the same loop. 1 in 45 before is too rare to prove the cure;
  the in-memory server removes the stack from the test, which the count cannot show.
- [#328](https://github.com/iAmChumby/canvas-rgb/issues/328): `cli_import`'s import test failed about one run
  in three and once held a build slot for the full 20 minutes. Two faults. The test picked a port by binding
  `127.0.0.1:0`, dropped the listener, and started its fake API on that port, so any process could take it in
  the gap (the file's five tests get neighboring ephemeral ports: 29601 and 29602 in one run). And nothing
  was bounded: the test waited on `Command::output()` of a CLI that set no timeout at all, where the tray's
  client sets 5 s (`app/src-tauri/src/api.rs`). Measured on a loaded PC: the fake, a copy of the test binary,
  took 36 s to start and bind; one CLI request in a 30-run loop spent 21.06 s in the connect and failed with
  the operating system's timeout (`timeout: connect`, WSAETIMEDOUT) while the fake was listening, and another
  run was answered after 65.9 s and succeeded. The dropped loopback connect is #194's fault seen here
  directly, with the error kept. Fixed (`crates/canvas-daemon/tests/cli_import.rs`): the child binds `:0`
  itself and publishes its port through a file, so no port is ever picked and given up; every child is
  bounded (a CLI run at 150 s, above the CLI's own 120 s request limit, the fake's start at 90 s, and the
  fake ends itself after 600 s); and the test runs the command once and reads its verdict, so it never
  decides on how long a run took. The CLI (`crates/canvas-daemon/src/cli/`) bounds every request (5 s to
  connect, 120 s in all, `bounded_agent`), says three different things about three different failures
  (nothing answered / did not answer within the limit / the transport's own text), treats a body it cannot
  read as a failed command instead of an empty answer, and tries a connect that failed up to 3 times, since
  a failed connect sent nothing. Siblings:
  `crates/canvas-daemon/tests/quit.rs` picked a free port and let the daemon bind it later, and now tries a
  fresh port when the daemon ends before its API answers. Safe as they stand, and why: the tests that need a
  port to stay *closed* (`app/src-tauri/src/api.rs`, `app/src-tauri/src/update/tests.rs`) only have to keep
  one free for a connect, and nothing is asked to bind it later; the ones that keep their listener bound for
  the whole check (`crates/canvas-daemon/src/cli/`, `crates/canvas-client/src/peer.rs`, `tests/exit_lines.rs`,
  `tests/quit.rs`'s `free_port` for OpenRGB) hold the socket while they read it.
- [#242](https://github.com/iAmChumby/canvas-rgb/issues/242): one full `cargo test -p canvas-rgb-tray`
  run failed four update tests and hung on the service-report test. Four shapes, all in the tray's
  own test code. A port was picked and given up (`app/src-tauri/src/api.rs`,
  `app/src-tauri/src/update/tests.rs`), so another socket could answer for it: the
  client then read a stranger's answer, or a read timeout, instead of a closed port. A test folder
  was named after the process id and a counter (`app/src-tauri/src/update/tests.rs`), so a run
  that was killed left its folder behind and the next run with the same process id and the same
  counter took it again, with the earlier run's state file and report in it. A report was dated by
  the machine's clock, and the tray reads a report only when it was written at or after the start
  of the install it belongs to (`read_fresh_result`), so a clock that stepped back made the tray
  ignore a report that was really this install's. And the download had no deadline of the test's
  own, so a server that never answered held the run for the production's fifteen minutes. Fixed:
  the port is held while the test runs (`closed_port`), the folder is emptied before it is used,
  the report carries the time of the install it belongs to, and the tests set their own download
  deadline (`Settings::download_timeout`). The guard below scans the tray's test code too.
- [#519](https://github.com/iAmChumby/canvas-rgb/issues/519): under machine load, `chain_detach.rs`, `chain_clash.rs`, `devices_rescan.rs` (22 failures), the resize retry in `chains.rs`, the slow-import case in `effects_import.rs` and the service's `the_boot_color_is_painted_while_the_daemon_starts` (`crates/canvas-svc/src/service_tests.rs`) failed about 1 in 90 runs. The shared clock was the adapter's 5 s reply deadline (`crates/canvas-adapters/src/openrgb.rs`, `REPLY_TIMEOUT`, used in `request_as`): a live but slow reply from the fake broke the link, and the tests then judged a wall-clock poll (`wait_for`, `wait_for_link`, a calibrated CPU-burning script). A 5.5 s stall on the fake's handshake reply made five of those tests red with exactly the reported lines ("no reply to packet 40 ... within 5s", "connect applies the saved 120", "the link never became Connected", "the daemon never applied a device list", "the boot color was not painted while the daemon starts"); with the fix the same stall left them green. The service test already waited on the fake's `wait_for_colors` write event; only its connect deadline had to become a hang guard. Three paused-clock tests in `devices_rescan.rs` also raced 60 s of virtual time ahead of real connect I/O with a 5 ms sleep poll; they now yield without advancing the clock.
  - A second, separate clock in this class: the release-only `assert_loop_closes` tests in `crates/canvas-html/tests/effects.rs` (`ink-drop`, `wet-smear`, `palette-knife`) judged loop closure after frames held to the product's 100 ms live frame budget; a shared CI runner made one frame report `timeout: the effect's script ran longer than 100 ms` (`palette-knife`, `rust-release`). The budget is product behavior and stays at 100 ms; the tests now use the existing tile frame budget (30 s) through `tile_mode()`, so no frame is dropped for being slow. An injected 20M-iteration frame went red on the old helper with that exact error and green with the tile budget.
  - **The fix:** done for this class's fake-server tests. The deadline is now a per-adapter value with a builder and a handle (`OpenRgbAdapter::with_reply_timeout`/`set_reply_timeout`/`reply_timeout`): production keeps 5 s, tests use a 60 s hang guard and lower it only when they mean the fake to go silent. Tests wait on the fake's own `wait_until`/`wait_for_colors`/`wait_for_events` watch channel (bumped on writes, resizes, held and released replies, rescans, list changes and restarts), never on a poll deadline. The effect-import case has no server: its verdict now comes from the builder's own call events (`timing_out_on(&[0, 2])`) instead of calibrating a CPU-burning script against the wall clock.
  - **The rule this adds:** a reply deadline is a hang guard, not a verdict; a test raises it while the fake is live and lowers it only at the moment it means the fake to stall. A test waits on the fake's watch channel, and the cap only ends a wait that would hang. Sibling shapes left open (see below) still use measured durations; this change does not claim them fixed.
- **Class fix:** partial. Each test named below is fixed, and a guard stops new instances of two shapes; siblings remain open (listed below). The rule: a test never decides on how long
  something took. It waits for an event (`wait_until`, `findBy*`), counts (wake-ups, frames), injects the
  clock, sizes its work by a warm-up and the best of several samples, or is an `#[ignore]`d measurement.
  A test also never picks a port and lets another process bind it later (#328): the child binds `:0` and
  reports which port it got, and every process a test starts is killed at a bound.
  - #66: the marker carries its start in milliseconds and the installer reads time through
    `UpdateConfig::now_unix_ms`, which a test drives; ages and limits compare as milliseconds.
  - #39/#47: the gate counts the parked loop's wake-ups (`CoreEngine::park_wakeups`) and that nothing
    rendered; the CPU-time measurement stays as an `#[ignore]` test with the command to run it. The gap:
    the CPU cost of each wake-up is no longer checked in CI (only the ignored measurement checks it, run
    by hand); the count catches a spinning loop, not a loop that wakes on time and then does too much.
  - #51: the multi-script test sizes one script from a warm-up and a probe long enough to dwarf the
    fixed cost of a load, then adds scripts until the total passes the budget, so it drives the real
    shared-budget path (`remaining_budget` is also unit-checked); the cost of one script is the best of
    three loads. The tile test sizes its frames from the best of three samples after a warm-up and bounds
    the hold to the budget plus ONE frame, measured from the built effect itself (best of three samples after a warm-up), so the slack follows the machine instead of a constant half second.
  - #59: `app/web/vitest.setup.ts` raises `asyncUtilTimeout` to 10 s and `vitest.config.mts` raises
    `testTimeout` to 20 s, from `vitest.limits.ts`; `src/test/setup.test.tsx` pins both and finds an
    element that appears after 1.5 s. A `findBy*` returns when its element appears, so a pass costs nothing.
  - #36: the main thread's panic line is written straight into the day's log file, in one write bounded
    to 250 ms (`logging::write_line_direct_within`), to the file the appender names for today's UTC date
    (made if the appender has not made it yet; a reparse point is refused on BOTH paths now: the direct
    writer and the rolling appender's own `create_writer`, which pre-opens today's file the same way). The
    tracing copy is only the
    fallback when that write failed or had not begun at the limit; a write that has begun and lands late
    owns the line, so the line is in the file at most once. A stalled disk can still lose it, and a
    panic on any thread but the main one still goes through the queue. The hook's logic is tested with a
    stuck queue and an injected writer (`exit_log::the_panic_hook_leaves_its_line_in_the_file_while_the_queue_is_stuck`),
    and now through the REAL hook too (`the_real_hook_writes_the_panic_line_to_todays_file_while_the_queue_is_stuck`),
    which installs `install_panic_hook` and fails on the old queue-only hook.
  - #72: `a_panicking_helper_lets_the_caller_write_the_fallback` (`crates/canvas-daemon/src/logging.rs`)
    rode a 50 ms window: the helper's panic had to finish inside it, or the caller read "the helper owns
    the line" and skipped the fallback, and the line was lost. Measured: with `RUST_BACKTRACE=1` the
    panic's backtrace capture takes about 170 ms, and the test failed 100 of 100 runs (the daemon's own
    lib suite running in parallel); without it, 200 of 200 passed, so the window, not the code, decided
    the verdict. Fixed: the wait is the helper's thread ending, an event and not a clock
    (`logging::write_once_waiting`), and the test also writes the fallback line and counts it in the log.
    The production path is unchanged: `write_once_within` still waits at most its 250 ms limit. The rule
    this adds: a test that waits on a helper thread waits for the thread to end, not for a window to
    pass.
  - #72, the windows PR #498 left in the same two files: five more tests read their verdict off a
    clock. `a_direct_line_reaches_the_file_while_a_backlog_is_stuck` asked the direct write to finish
    inside 250 ms; `a_failed_write_is_reported_so_the_caller_can_fall_back` asked the helper thread to
    start and finish inside 250 ms; `a_bounded_run_gives_up_on_a_stuck_step_and_waits_for_a_quick_one`
    put a 1 s ceiling on a give-up that happens at 250 ms (allow-listed as "open" in
    `crates/canvas-svc/tests/timing_class.rs`, and that entry is gone now);
    `a_write_that_lands_after_the_limit_is_not_written_twice` polled a 900 ms sleep against a 10 s
    deadline and read the file when the poll gave up; and
    `the_panic_hook_leaves_its_line_in_the_file_while_the_queue_is_stuck`
    (`crates/canvas-daemon/src/exit_log.rs`) read the log file right after the hook's 250 ms write
    window, so a machine slow to start the helper thread lost the panic line before the test looked.
    Measured: with the slow machine simulated (the helper thread starting 2 s late, a file write
    taking 11 s, the caller stalling 1.5 s) the old code failed four of the five ("the direct write
    finished inside its limit", "assertion failed: write_once_within(..., || Ok(()))", "gave up after
    1.762148s, not 5 s", "the panic line is in the file once, with the queue stuck: \"\"") and the new
    code passed all 580; with a stalled disk alone (the file write taking 11 s) the old code also lost
    the line that lands after the limit, which its 10 s poll gave up on. Fixed: each of the five waits
    on the helper's end (an event) or on a generous hang guard (`logging::HANG_GUARD`), and the
    production path is unchanged: `write_once_within` still waits at most its 250 ms limit and
    `run_bounded` still waits at most its limit. The rule this adds: a test that waits on a helper
    thread waits for the thread to end, not for a window to pass, and a bound that only guards against
    a hang is generous and says so.
  - #45/#55: every daemon kill goes through `terminate_daemon(process, reason)`, which logs the pid and
    reason first; the service tests share one log buffer (`crates/canvas-svc/src/test_logs.rs`; its
    `captured()` runs one capture at a time); the kill test asserts the full announcement for the pid on
    all four kill paths. The capture no longer depends on tracing's callsite interest cache: the shared
    helper installs one permissive global subscriber (`InterestKeeper`) the first time a capture runs, so
    no callsite can be cached as `Interest::never()` by a thread that has no subscriber in sight, and the
    capture's own thread-local subscriber still decides what the capture collects. The rule a new capture
    must keep: a capture reads lines through `test_logs::captured` (or `captured_async`), never through a
    subscriber it installs itself, and a test that logs the same line as a capture must not run beside it
    without the shared helper.
  - #45/#55, **the class fix in every crate that captures logs:** the keeper is now in the three crates
    whose tests capture logs, each with its own copy (a test module is not shared across crates, and every
    integration test binary compiles `tests/common/mod.rs` into itself, so each process installs its own):
    `canvas-svc` (`crates/canvas-svc/src/test_logs.rs`), `canvas-daemon`
    (`crates/canvas-daemon/src/test_logs.rs`, and the integration tests' shared helper
    `crates/canvas-daemon/tests/common/mod.rs`) and `canvas-adapters`
    (`crates/canvas-adapters/src/test_logs.rs`). The daemon's own hand-rolled `with_default` captures
    (`logging.rs`, `exit_log.rs`) now go through the crate's helper, or install the keeper before their own
    subscriber. Each crate carries the same deterministic regression test: a call site first reached on
    another thread, then logged on the capture's thread, is captured
    (`test_logs::a_capture_sees_a_line_whose_callsite_was_first_reached_on_another_thread`).
  - #170: the editor's test installs the fake clock *before* the builder opens and drives every timer
    with it, so the editor and the test read one clock and the drag's sends are measured against the
    last send before the drag, which is on that clock (`app/web/src/views/__tests__/StackBuilder.test.tsx`).
    The rule this test broke: a fake clock installed after the code under test has already read the
    wall clock leaves two clocks in the same calculation.
  - #178: the service's test announces the devices itself, through the fake server's `announce`, which
    takes no clock, and steps the `Instant` it hands the supervisor (`crates/canvas-svc/src/openrgb_tests.rs`).
    The count then differs at every tick and the 5 s cap falls on the same tick whatever the machine's
    speed, and the test waits 0.01 s instead of 6 s of ticker. The supervisor's connection is made
    before the ticks under test: a handshake that misses the adapter's 5 s reply timeout takes a tick
    of its own, and the job counts its cap from the tick it starts on. The rule this test broke: a
    ticker that paces the ticks and a clock that reads the ticks are two clocks, and the gap between
    them is the machine's speed.
- **The guard:** `crates/canvas-svc/tests/timing_class.rs` (part of `cargo test --workspace`, so CI) scans
  the test code under `crates/` and the tray's own test code (`app/src-tauri/src`, #242) (files in `tests/`, `tests.rs`, `*_tests.rs`, files that a `lib.rs` or
  `main.rs` declares as a `#[cfg(test)]` module such as `canvas-core/src/cpu.rs`, and a source file from
  its last `#[cfg(test)] mod`) and fails with `file:line` on (1) a measured duration compared with `<` or `<=`
  (`elapsed()`, `took`, `waited`, `.as_millis()` and similar), and (2) a `sleep(` followed within three
  lines by an `assert`. Every hit needs an allow-list entry (matched on the line, or for a sleep on the
  sleep line plus the three after it) with a reason (hang guard, the property under
  test, safe because the sleep is a minimum or the assert is about something that did not happen, or
  "open", a real sibling not yet fixed). The scan fails on an entry that matches no line.
- **What the guard cannot catch:** it reads text one line at a time. Product code with a clock in it
  (#36, #66); a bound with no `<` on a named clock (#51 scaled one sample); a bound written the other
  way round or through a helper; a sleep more than three lines from its assert; a poll loop or
  `recv_timeout` that is too short (a `while t.elapsed() < limit {` line is not flagged); a second
  identical line in a file whose text already has an entry; a ratio or percentage bound (`percent <
  0.05`, the original #39 shape: no distinctive word to match); web tests (#59 is held by the setup file
  and its test, not by the scan); hand-made log subscribers (no rule); a missing log line (#45/#55: the
  cause is now known and it is not the clock, it is tracing's callsite interest cache; the helper holds
  the line, the scan cannot see a subscriber).
  - #72, the fix pass on PR #521: `openrgb_supervisor.rs`
    `an_unsettled_detection_says_openrgb_is_still_detecting_and_which_list_answers` read `Unsettled` off a
    real 500 ms cap, so a 700 ms stall before the packet-140 ACK gave "did not acknowledge the rescan". It
    now uses a 30 s cap, waits on the fake's packet-140 count and the adapter's ACK count, and pauses the
    clock only after that I/O is done (a clock paused from the start runs to the cap while the runtime
    waits on the socket); the fake can hold the ACK back (`delay_the_rescan_ack`) so the 700 ms stall is
    in the test. `cli/tests.rs` `serve_once` stopped accepting at a 2 s wall deadline; it now accepts until a
    stop flag the test sets after the request returns, and the silent daemon reads until the client drops
    instead of sleeping 2 s.
- **Sibling search:** the allow-list entries marked "open" are the siblings: `timer.rs` upper bounds
  (3 tests), `effects_import.rs` and `quit.rs` ceilings, the `canvas-core/src/tests.rs` "sleep 300 ms
  then expect parked" tests and `wave1.rs`. The `api.rs` onboarding timers (60-350 ms sleeps against
  100 ms timers on a compressed time scale, `transient.rs`) now run on tokio's paused clock, so the
  sleeps advance virtual time and no real-time window decides their verdict (#72). Also open: a log capture that
  is still not on a shared helper that carries the keeper. Delete an entry when its test is fixed.
  - **The siblings of #170 and #178 (same shape, not yet fixed):** the other tests in
    `crates/canvas-svc/src/openrgb_tests.rs` that pair a `tokio::time::interval` with
    `Instant::now()` (`the_restart_limit_black_waits_for_detection_and_paints_late_devices`) read the
    fake server's detection schedule and the supervisor's clocks off the wall clock the same way
    #178 did. (`a_controller_announced_after_the_boot_write_is_painted_too` was one of these until
    #519: it now announces the late device from the test and steps the supervisor's clock itself.)
    In the
    editor, `drag()` in `app/web/src/views/__tests__/StackBuilder.test.tsx` still fakes the clock after
    the builder's first send, so the baseline it measures from is a wall-clock reading; its assertions
    are loose enough that the gap has not moved them, and it is a shape, not a sighting.
  - **The sibling of #494 (same shape, not fixed):**
    `a_pattern_edit_waits_while_a_takeover_holds_the_group`
    (`crates/canvas-daemon/tests/patterns.rs`) fakes its takeover with `land_takeover` outside
    the draft gate, the way #494's did, and judges it right after the pattern edit: an
    apply that is already running can clear the takeover, and the edit then puts the scene over the
    group the takeover held. A shape, not a sighting: that test has not been seen to fail.
- **The same mistake in another crate:** canvas-daemon has its own shared capture helper
  (`crates/canvas-daemon/src/test_logs.rs`) with the same shape as the service's: a thread-local
  subscriber installed with `with_default`. It carried the same hole (a callsite first reached on a thread
  with no subscriber in sight is cached as `Interest::never()` and its line is dropped for every thread),
  so it now carries the same `InterestKeeper`; the daemon's unit tests had not been seen to fail on it
  (the hole was a shape, not a sighting). canvas-adapters had the same shape
  (`crates/canvas-adapters/src/test_logs.rs`, a thread-local subscriber installed with `set_default`) and
  now carries the keeper too.
- **What stays UNKNOWN:** nothing for #45/#55: the mechanism is measured (the callsite interest cache),
  the fix is in the shared helper, and the loop counts are in the issue's report. What is still UNKNOWN is
  how often the daemon's own captures lose a line: no daemon test has failed on it, so the sibling above
  is a shape, not a sighting; the regression test reproduces the shape on purpose, it does not measure a
  flake.
- **How to check a new test:** if it compares `elapsed`, `took` or `waited` with `<`, or sleeps and
  then asserts, expect the scan to flag it; use `wait_until`, a count, a driven clock, or (for log
  lines in canvas-svc, canvas-daemon or canvas-adapters) the crate's shared capture helper
  (`test_logs::captured`, `test_logs::captured_async`, or the crate's `LogBuf::install`). A capture that
  installs its own subscriber is the #45/#55 shape: go through the shared helper instead. Run
  `cargo test -p canvas-svc --test timing_class`.

- [#826](https://github.com/iAmChumby/canvas-rgb/issues/826) (again #269's symptom, "Unable to find Sunset
  glow"): a builder test opened the previous test's stack. The clean-up made the history plain and then
  unmounted, and the unmount can run a waiting guard effect that queues a `history.back()` for the next
  test. **Class fix:** `cleanupHistory()` in `app/web/src/test/historyGuard.ts` makes the entry plain on
  both sides of the unmount; a test that renders an editor with a leave guard cleans up with it.

- [#926](https://github.com/iAmChumby/canvas-rgb/issues/926): a page request made while the editor was still loading was emitted before the page's listener existed, so the event was dropped; a delayed emit could also land in a recreated window. Fixed in `app/src-tauri/src/editor.rs`: per-window load state queues the latest requested page until `PageLoadEvent::Finished` plus the listener delay, assigns each window an id so stale timers do nothing, and clears the queue on destroy. Tests in `editor.rs` (`a_page_asked_for_while_the_window_loads_arrives_once_it_listens`, `a_page_asked_for_during_the_listener_delay_is_queued_and_last_wins`, `a_page_queued_for_a_closed_window_never_reaches_the_next_one`); the first failed on the old immediate emit with `left: Emit { id: 1, page: "updates" } / right: None`, and all pass after. **The rule:** an event that needs the page's listener waits for it and carries the window it belongs to.
- [#1083](https://github.com/iAmChumby/canvas-rgb/issues/1083): the backlog test of #36
  (`crates/canvas-daemon/tests/panic_log.rs`) failed once in CI, and the product was wrong. A panic that
  ends the process waited 250 ms for its own line. With the write slower than that, the process ended before
  the line landed; with the write not begun, the fallback copy went through the queue and the daily cap
  dropped it. Reproduced on the old code by a one-second delay at each point: the same missing line, the same
  cap note at the end. **Rule:** a step with nothing after it waits for the event, with a long hang guard
  (`FATAL_WRITE_LIMIT`, `crates/canvas-daemon/src/exit_log.rs`); a short limit belongs only where a deadline
  follows. A fallback path meets every limit the main path was built to pass, so it needs the same exemption
  (`ENDING_TARGET` in the daemon's log, `PANIC_TARGET` in the service's).
- [#242](https://github.com/iAmChumby/canvas-rgb/issues/242), again in #1148 and on the check of #1219: a tray
  update test stored "started now" and then wrote the installer's report, and the tray took the report for an
  older one. Windows stamps a file with a clock that runs behind `SystemTime::now()`: 603 of 2,000 files
  written right after reading the clock carried an earlier millisecond, by up to 1.3 ms. The app is right, because a real
  Setup reports seconds after its start. **Rule:** in `app/src-tauri/src/update/tests.rs` a report that answers a
  stored start is written by `plant_report` or, inside a fake launcher, `write_report_after_start`; both date it
  after the start.
