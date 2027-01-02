# `cause:sleep-state`: a state a sleep resets and the code never restores

Hardware or a chip falls back to its own state when the PC sleeps, and the program set that state
once per connection or once per start and trusts it forever.

- [#5](https://github.com/iAmChumby/canvas-rgb/issues/5): the ENE DRAM sticks drop out of direct mode
  over a sleep, and the daemon sent `SET_CUSTOM_MODE` once per OpenRGB connection
  (`crates/canvas-adapters/src/openrgb.rs`). Fix built, pending a real wake: the mode is sent again after every resume and every
  10 s while frames stream (`CUSTOM_MODE_KEEPALIVE`, a starting value to measure; ASUS Aura USB
  motherboard controllers skip the 10 s re-send and get it after a sleep gap instead, #1225); the ROYUAN keyboard's
  direct-mode report is sent again after a resume (`crates/canvas-adapters/src/royuan.rs`). One call,
  `canvas_adapters::note_resume()`, reaches both. The keepalive covers the RAM even if the resume never reaches the daemon; the keyboard re-sends its colors, and since [#309](https://github.com/iAmChumby/canvas-rgb/issues/309) reads its light mode every 5 s (`MODE_POLL`) while it holds direct mode with live off, and sets it again when it changed, so a missed resume is covered there when the board answers.
- [#29](https://github.com/iAmChumby/canvas-rgb/issues/29): the service's 1 Hz fan loop kept writing
  through the resume transition. A duty write landed while firmware still owned the fan controller,
  its readback failed for the full `READBACK_SETTLE`, and the safety handback (correct in itself) stayed
  until the user re-applied a profile (`crates/canvas-svc/src/fans.rs`). The service accepted no power
  notifications (`crates/canvas-svc/src/winsvc.rs`). Fix built, pending a real wake: `SERVICE_CONTROL_POWEREVENT` pauses writes
  on suspend and, after `RESUME_GRACE`, re-applies every header that was under control; a wall-clock
  gap between ticks (`SystemTime`, because `Instant` may not count a sleep) is the fallback signal; an
  apply inside the window is held until it ends; a suspend with no resume ends its hold after
  `SUSPEND_HOLD_CAP_TICKS`; a failed readback logs every reading and the mode bit.
  Regression tests: `fans_tests.rs`, on a `FakeChip` that models firmware owning the controller.
  UNKNOWN until one real wake: whether the chip resets or firmware only holds it, and for how long.
- [#875](https://github.com/iAmChumby/canvas-rgb/issues/875): "black on lock and monitors off" wrote
  black once and left the engine running, and the display-state registration used a mistyped GUID,
  which registers without an error and never notifies. The lock and monitors-off are now holds in the
  same set as a suspend's (`crates/canvas-daemon/src/api/output.rs`), and a resume under a remaining
  hold writes black again. No hold's black reaches the controller rings (#376). Regression tests: `crates/canvas-daemon/tests/screen_hold.rs`, and a test
  that holds the GUID equal to the `windows` crate's. UNKNOWN until a real lock and monitors-off:
  whether Windows sends both as expected.
- [#947](https://github.com/iAmChumby/canvas-rgb/issues/947): each event changed the lights by itself.
  A pause wrote black once (the engine writes nothing while already paused), so a wake, a replug, a
  reconnect or a start while paused left the controller's own lighting. A failed power save kept the
  lock's hold ended, a canceled shutdown kept the lights black, and a suspend returned before the
  black frame was written. Fixed: the wanted state is in `OutputPending`
  (`crates/canvas-daemon/src/api/output.rs`: paused or running, the holds, and the holds an unsaved
  request ended), every event and every device list brings the lights to it, the session window is a
  hidden top-level window that tells an ended session from a canceled one, and a suspend or shutdown
  notification waits up to `GOODBYE_WAIT` for the frame (`crates/canvas-daemon/src/power.rs`).
  Regression tests: `crates/canvas-daemon/tests/power_state.rs`. UNKNOWN until one real sleep and one
  real shutdown: whether the frame reaches the controllers before the machine stops.
- **Sibling search (#29, canvas-svc):** the GPU fans (NVML) re-assert manual mode on every speed write,
  so the same re-apply covers them. The daemon supervisor's 5 s heartbeat check compares `Instant`s; if
  `Instant` counts the sleep, a wake looks like a missed heartbeat, so a resume now refreshes the
  heartbeat clock (`Core::on_power`, `Core::tick`). Sensor-loss timeouts get a fresh clock when the
  grace ends. The OpenRGB supervisor's timers (the `PaintJob` clocks at
  `crates/canvas-svc/src/openrgb.rs`, stepped by `tick`) took an `Instant` tick too:
  settled below.
- **The OpenRGB timers across a sleep:** `Instant` is a monotonic clock, and the standard library
  says it is "not specified whether system suspends count as elapsed time or not" (on Windows it
  reads `QueryPerformanceCounter`), so no timer may lean on it alone. Two did:
  - the adapter's keepalive (`crates/canvas-adapters/src/openrgb.rs`): the mode was sent again every
    10 s, but only once the monotonic clock had passed the interval. When that clock did not count
    the sleep, the RAM's own rainbow lasted until 10 more seconds of wakefulness had passed. The
    keepalive watches the wall clock as well now: it follows the RTC, so it counts the sleep
    whatever the monotonic clock did, and the first frame after the wake sets the mode again.
    ASUS Aura USB motherboard controllers do not take the 10 s keepalive (#1225,
    `needs_mode_keepalive`): OpenRGB re-sends an effect packet for each one, suspected to cause
    a flick in a steady colour. They still get the mode on the first frame, after a reset, and
    after a sleep gap measured from the last frame on both clocks (`stale_reason`), so a sleep
    is caught whether or not `Instant` counts it.
  - the service's boot-color watch window (`crates/canvas-svc/src/openrgb.rs`): it ends 15 s after
    the first write. When the monotonic clock counted the sleep, the window ended at the wake, and a
    controller OpenRGB announced after it never got the color. A resume starts the window again.
  A wake that only the tick gap shows starts the window again too (#947): that branch had
  refreshed the daemon heartbeat only.
  A wall clock set backwards is not a sleep: nothing is set again for no reason.
- **Class fix:** the guard is done; the fixes it protects (#5, #29) are pending a real wake and
  both issues stay open. Every adapter says what it does on a resume
  (`canvas_adapters::resume::ResumeBehavior`; the method has no default, so an adapter has to
  choose). The OpenRGB controllers and the ROYUAN keyboard say `SetsModeAgain`; the CHIONE pump
  display, the Attack Shark X6 mouse and the 8BitDo pad say `NothingToRestore` and are not given a
  fake mode to restore. Three parts hold it together:
  - the compiler: the daemon takes its adapters through bounds that include `ResumeBehavior`
    (`App::new`, `App::with_displays`, `DisplayHub::new`, and the daemon's `Peripheral` trait in
    `crates/canvas-daemon/src/`), so an adapter handed to the daemon through those without it does
    not compile. The OpenRGB reconnect loop (`openrgb_supervisor::supervise`) takes an already boxed
    adapter with no bound; in production it only gets the one `App::new` checked.
    The bound is in the daemon and not on the spine traits (`DeviceAdapter` and the others in
    `canvas-proto`), because the spine is the shared contract of every area and cannot depend on
    the adapters crate. An adapter that is never handed to the daemon is
    not checked by the compiler. Nothing at run time calls `on_resume()`: the resume itself goes
    through `note_resume()`.
  - one test over the adapters the daemon can build
    (`crates/canvas-daemon/tests/resume_guard.rs`): a simulated resume makes each mode-setting
    adapter set its mode again, and a scan over the production source fails with `file:line` when an
    adapter exists that the test does not drive. The scan reads real `#[cfg(test)]` items and
    `tests/` directories as test code and everything else as production code.
  - for each `NothingToRestore` adapter, a test on its fake transport that calls the production
    `note_resume()` and shows that the next operation sends what it would have sent anyway
    (`a_resume_makes_the_display_send_nothing_extra` in `chione.rs`, and the same for the mouse and
    the pad in `attack_shark_x6/mod.rs` and `eightbitdo_ultimate2/mod.rs`).
  UNKNOWN until one real wake: (a) whether the firmware of the X6 keeps an LED mode or color that
  the app wrote, over a sleep (the app writes it on request and the mouse stores it; no re-send is
  built); (b) whether the 8BitDo pad keeps the stick and trigger ranges and the paddle map the app
  wrote (the app writes no LED state to this pad); (c) whether the resume reaches the daemon at all:
  the RAM has the keepalive as a second path and the keyboard has the mode read-back (#309), which covers
  direct mode with live off only, and only a board that answers it (`PowerEvent::Resume` in `crates/canvas-daemon/src/power.rs`).
- **Sibling search (#5, canvas-adapters and canvas-daemon):** OpenRGB (every controller, GPU and
  motherboard included): fixed. ROYUAN keyboard: fixed. CHIONE pump display: no mode state (every
  250 ms packet carries its mode bytes; the 0xFF query is firmware info). Attack Shark X6 mouse and
  8BitDo pad: settings are read and written on request, with no mode set at connect. Not covered:
  the service's fan chip (#29, another fix).
