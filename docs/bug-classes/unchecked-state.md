# `cause:unchecked-state`: the system states something it never checked

A message, banner or log line says something about the PC or a device that no code ever checked,
or acts as if a step worked without checking that it did.

- [#14](https://github.com/iAmChumby/canvas-rgb/issues/14): Displays always says to close ZEUS
  CAST. The warning is hard-coded; the daemon knows whether ZEUS CAST runs but never sends it.
- [#18](https://github.com/iAmChumby/canvas-rgb/issues/18): the boot color is written before
  OpenRGB has found any device (`devices=0`), and the service moves on as if it had worked.
- [#19](https://github.com/iAmChumby/canvas-rgb/issues/19): the daemon's exits leave no line, so
  the service's "crashed" is the only account and it is a guess.
- [#419](https://github.com/iAmChumby/canvas-rgb/issues/419): a per-group save retried every group
  a scene had dark without reading why it was dark, so a group the HTML limit left dark was rebuilt
  and ran past the cap. Fixed: the retry reads the scene's own order
  (`scenes::groups_over_the_html_limit`), so only a real build failure is tried again.
- [#393](https://github.com/iAmChumby/canvas-rgb/issues/393): a keyboard the app drives itself
  also came through OpenRGB as a second device the daemon never drives, and the scenes code made
  a light for it without asking. Devices showed a nameless, not connected light. One question,
  "does the daemon drive this device?", now gates every place a light is made
  (`crates/canvas-daemon/src/scenes.rs`, `scene_migration.rs`, `composite.rs`), and the leftover
  already stored is removed at start, after a snapshot, only when the owner never touched it.
  The rule itself now lives in one shared place, `crates/canvas-adapters/src/drive.rs`
  (`is_driven`), so the service's boot and black paint ask it too (#413).
- [#500](https://github.com/iAmChumby/canvas-rgb/issues/500): deleting an effect re-applied the
  active scene with the draft gate free (`crates/canvas-daemon/src/api/effects.rs`, the delete's
  `apply_active_ungated`), so a takeover that landed under the gate during that apply was
  forgotten: the apply ends by clearing the takeover flag (`scenes.rs`, `apply_body`), and the
  next commit or scene write put the scene over the lights the editor was previewing on. Fixed:
  the delete takes `app.draft.gate()` before its store write and holds it across `stop_locked`
  and the apply, the order `api/patterns.rs` uses. Regression test on the fakes:
  `deleting_an_effect_keeps_a_takeover_that_lands_during_the_apply` (`tests/scenes.rs`) parks the
  apply at a user effect's builder with a condvar, lands a takeover under the gate, and asserts it
  still holds after the delete; red on origin/main, green after. Sibling search: every other
  non-test `apply_active_ungated` caller holds the gate already (`draft.rs`,
  `first_run.rs`, `transient.rs`, `scenes.rs`, `api/stacks.rs`,
  `api/settings.rs`, `api/patterns.rs`); `scenes::apply_active` (`scenes.rs`) takes the
  scene order but no gate and has no product callers, only tests, so it is a trap rather than a
  second sighting. No sibling found; the class fix is not due on this count.
- [#509](https://github.com/iAmChumby/canvas-rgb/issues/509): on OpenRGB protocol 5 a packet names a
  controller by its position in OpenRGB's list, and a rescan swaps the list into the server before
  it sends packet 100 (`ResourceManager.cpp:1041,1045,1067`). The adapter held the list only from
  packet 100, so a frame, a zone resize or a color read sent between its own
  REQUEST_RESCAN_DEVICES and packet 100 reached whatever device then sat at that position
  (`crates/canvas-adapters/src/openrgb.rs`, `rescan_shared`). Fixed: `rescan_shared` takes a hold
  (`Session::rescan_requests`, the `RescanHold` guard) before it writes packet 140, a 100 hands the
  hold to `unsettled`, and `write_packet` re-checks it under the socket lock for every positional
  packet (`send_frame`, `send_positional`, `request_positional`). While the hold is on, `try_settle`
  refuses to call the list settled, and the hold ends early once `first` passes with no 100 (OpenRGB
  sends its 100 inside the packet-140 handler, so none means no detection started); without that
  guard a rescan from an already-changing list spun a runtime worker until the cap. Protocol 6 names a controller by an
  id that is never reused and is unchanged. Regression tests on the fakes, with the fake's
  `park_list_change` holding packet 100 back
  (`crates/canvas-adapters/tests/openrgb_rescan.rs`): a frame, a resize and a `read_back` sent in the
  window land on, resize or read no device; the socket-lock re-check has its own tests in
  `openrgb.rs` (`rescan_hold_tests`). Sibling search: every `controller()` caller (frame, identify,
  SET_CUSTOM_MODE, resize, `read_back`) and every `send*`/`request*` that carries a position; the
  read in `enumerate()` is the one deliberate exception (it settles the list). **The rule:** an
  address that is a position is valid only for the list it was read from; a packet that carries one
  goes through `write_packet` with `positional` set, and the check sits under the socket lock, where
  a list change cannot slip between the check and the write. [#520](https://github.com/iAmChumby/canvas-rgb/issues/520):
  the hold was not applied to an adapter with no list yet (`list_is_unsettled` and the hold check in
  `enumerate()` both required a non-empty list), so `discover()` and a frame's controller lookup read the
  list by position through the hold and cached it. Fixed: a hold makes an empty list unsettled too
  (`an_empty_list_under_a_rescan_hold_is_not_read_and_no_frame_goes_out_by_position`). The other
  `controllers.is_empty()` checks in `openrgb.rs` are start-up rules (an empty list that is changing with no
  hold is a start-up that found nothing yet, and a read of it is the list) and stay. Left: a list change
  OpenRGB makes on its own (a hot plug) is announced only by its 100, after the swap, and no hold the
  client takes can cover it.
- **Class fix:** done (PR #23). Every user-facing claim about system state comes from a field the
  daemon or service measured, never from a constant: `DisplayInfo.blocked_by` (spine) replaces the
  hard-coded ZEUS CAST warning, and the onboarding tag names what was checked ("SignalRGB not seen").
  Every step that can do nothing says so: `log_device_write` (WARN at zero devices; one copy in the
  service, one in the daemon) and `warn_if_err` in place of `let _ =` where a success was reported.
- **Sibling search:** every area (`crates/*`, the tray, the editor, the installer). Fixed in PR #23:
  the tray's silent menu, tooltip and icon updates, the daemon's quit that said `quitting` without
  reaching the main task, and the dropped saves after a reported success. Fixed after: #24 (the
  uninstaller skipped an unreadable SignalRGB restore record and still said it finished), and #951
  (`setup.ps1` claimed SignalRGB was installed without checking detection state,
  `Find-SignalRgbAutostart` matched non-`.lnk` Startup files that uninstall refuses, `setup-user.ps1`
  removed or moved entries even when `Write-RestoreFile -KeepExisting` kept an earlier record (a second
  install now adds to that record before it turns anything off), `-PurgeConfig` deleted the only copy
  of a start-up item uninstall had just refused to put back, and it left both `%LOCALAPPDATA%` folders
  behind). Left on
  purpose: `composite.rs` `ensure_royuan` (the keyboard is optional), `state.rs` `try_send` (a full
  queue drops a refresh hint), and best-effort UI calls that claim nothing afterwards.
- **How to check a new notice or log line:** name the field or the measurement behind it. If there
  is none, it is this bug.
- [#572](https://github.com/iAmChumby/canvas-rgb/issues/572): over a connection that carries no
  settings (the 8BitDo pad on Bluetooth, or in DInput mode on its receiver) the page promised a
  background read, offered Change and Read again, and showed `error.to_string()` with its
  `protocol:` prefix. The mouse's empty page promised a background read it never gets (#567).
  Fixed: the adapter says from its enumeration that the connection has none
  (`Peripheral::settings_unavailable`, `crates/canvas-daemon/src/peripherals.rs`) and describes no
  section, a plain GET answers the reason, and the page switches Change and Read again off. Every
  adapter error a person reads goes through one function, `peripherals::user_words`; an adapter's
  `Protocol` and `Unsupported` text is written for that person, and the technical text goes to the
  log. The same pass closed three more sights of the class: the 8BitDo and X6 write paths named
  settings by internal key, debug-quoted mode ids and hex chunks; the API's write guards and the
  `Zone` arm printed ids and fragments; and the page's kept read was keyed by device id alone, so a
  pad that moved from receiver to Bluetooth briefly showed the receiver's sections and an enabled
  Change. Now the write paths name a setting by its schema label or give a sentence about what to
  pick, the guards name the device's display name and the UI's Change and Read switches, and
  `adapter_failure` turns every adapter error into words through `user_words` while logging the id,
  zone and link cause. A write that may have sent bytes keeps the adapter's sentence all the way
  to the answer: the write paths wrap it in an `Io` whose source is `write_failure::WriteFailure`,
  which `user_words` reads back, and a bare `Io` during a write says the change may be incomplete
  and to press Read again (`PARTIAL_WRITE`). The kept read is keyed by id **and** connection
  (`location` and `name`), so a different connection cannot borrow the earlier one's sections.
  That key alone was not enough with the page left open: the page now asks for the list again
  every 10 s (`usePoll`, the rail's `REFRESH_MS` cadence) and, when the selected device's
  connection changes, drops the loaded detail and asks for the new one, drawing a head with no
  sections and Change switched off while the answer is on its way. Tests:
  `a_connection_with_no_settings_offers_none_and_says_why_in_plain_words`,
  `a_refused_change_is_in_plain_words_on_the_fake_pad` and
  `a_refused_write_is_in_plain_words_on_the_fake_mouse` (adapters),
  `a_pad_over_bluetooth_says_why_on_a_plain_get_and_offers_no_settings`,
  `a_failed_read_is_told_in_plain_words`, `write_guards_and_a_missing_device_are_in_plain_words`,
  `a_partly_applied_write_says_so_in_the_http_answer_for_both_devices`,
  `a_refused_write_is_in_plain_words_on_the_http_answer_for_both_devices` and
  `a_missing_device_is_named_on_one_sentence` (`tests/peripherals.rs`; the two write-answer tests drive
  the fake peripheral, so the mouse adapter's own sentence is covered only by its adapter unit test),
  `a_zone_failure_is_told_in_plain_words_by_the_shared_helper` (`peripherals.rs`),
  `app/web/src/views/__tests__/PeripheralNoSettings.test.tsx` and
  `app/web/src/views/__tests__/PeripheralConnectionCache.test.tsx` (the page stays mounted across the
  connection change, with the new answer held back too, and a failed background list refresh keeps
  the page). Sibling search: the other
  peripheral adapter (the mouse) has its messages rewritten; displays and lighting devices report
  their errors through other routes and were left.
- A second mechanism, same cause: the editor draws a value it never received. A control, a count or a
  figure falls back to a default (`?? 0`, `?? "1"`, `?? "#ffffff"`, a schema default) when the answer
  is missing, so an unknown value reads as a real one.
  [#258](https://github.com/iAmChumby/canvas-rgb/issues/258): "0 of 0 connected" before the first
  status. [#264](https://github.com/iAmChumby/canvas-rgb/issues/264): a device with reads off drew the
  schema's DPI stages, colors and profile as if read.
  [#276](https://github.com/iAmChumby/canvas-rgb/issues/276): a read that came back with only some
  keys drew the missing ones from the schema (`app/web/src/views/PropertyControls.tsx`
  `?? defaultFor(def.kind)`; the DPI panel's `?? 6`, `?? "1"`, `?? 0`, `?? "#ffffff"` and the
  controller's `?? "1"` for `active-profile`, both in `PeripheralsView.tsx`).
- **Class fix, second mechanism:** done (#276). A peripheral page asks "what does the device hold?"
  through one helper, `known(values, key)` (`app/web/src/lib/peripherals.ts`), which answers
  `undefined` for a key the read did not carry and never a default. `PropertyControls` takes
  `fromDevice` (a peripheral's values, where an effect's unset key still means its default) and draws
  an unread key as `UnreadValue` (`app/web/src/components/UnreadValue.tsx`): a dash with the tooltip
  "not read from the device" and no control, so a default the device never held cannot be written. The
  DPI strip and the controller's profile and button map do the same. One test over every peripheral
  schema in the fakes (`app/web/src/views/__tests__/PeripheralPartialRead.test.tsx`) removes each key
  in turn and fails on a control labeled with that setting, a chip with a figure or a color for it,
  a stage strip with no count, an active stage or an active profile that was not read. Siblings
  closed by [#279](https://github.com/iAmChumby/canvas-rgb/issues/279): `header.pwm_percent ?? 0`
  and `header.rpm ?? 0` in `app/web/src/views/FansView.tsx` (the duty meter and the RPM figures,
  plus a temperature with no `celsius`), `h.rpm ?? 0` in the RPM history
  (`app/web/src/lib/store.ts`, which now keeps a `null` slot for a poll with no reading), and the
  made-up `0` in the service banner's `fmtSeconds` and in the demo display's fan read. The Fans
  page draws each missing reading as `UnreadValue`; the history keeps one slot per poll, so the
  sparkline breaks its line at a `null` slot instead of bridging it, and every reader of the
  history (`peakOf`) skips `null`. Only a header whose label the daemon marks "(tach only)" is
  called tach only; any other header with no duty is "duty not read". A header with no duty
  reading is offered no Fixed or Curve, in the bulk bar and in the header editor alike: the daemon
  accepts the request (it checks only the register map, `crates/canvas-svc/src/fans.rs`), but
  every write is read back (`fans.rs`), and with no reading the write fails and the
  header goes back to BIOS. BIOS itself stays offered: it is the way back for a header left in
  Fixed or Curve. The page's "no duty" can come from one failed poll (`fans.rs` turns a read
  error into `None`), so a lockout must never take the way back with it. When adding a device value to the page, read it with `known()` and draw
  `UnreadValue` for `undefined`.
- A third mechanism, same cause: a protection that is applied when a thing is created and never
  checked again. The state the code trusts is "I made this, so it is safe", and that is only true on
  the day it was made.
  [#542](https://github.com/iAmChumby/canvas-rgb/issues/542): the daemon's API token file
  (`%APPDATA%\canvas-rgb\api-token`) had its DACL (the calling user and SYSTEM only, protected) set
  only when the file was first made (`crates/canvas-daemon/src/token.rs`, `load_or_create`). A token
  file that was copied in, restored from a backup or made by an older build kept the wider ACL it
  came with, and whoever its ACL allowed could hold the bearer token and drive the lights and the
  fans with it.
- **Class fix, third mechanism:** done (#542). The protection is checked every time the file is
  loaded, not only when it is created: `token::load_or_create` reads the file's DACL
  (`GetNamedSecurityInfoW`, then the ACEs one by one with `GetAce`), and when it is not the
  locked-down one it puts it back and reads it back to be sure it took. The locked-down DACL is
  written with `SetNamedSecurityInfoW` and `PROTECTED_DACL_SECURITY_INFORMATION`, so it is protected
  and inherits nothing from the folder it is in; the owner is not changed. The token value is never
  changed, and the file is never deleted, renamed or replaced. A DACL that cannot be put right is an
  error that names the path: the daemon refuses to start rather than hand out a token that someone
  else can read. Reading the ACEs one by one is what makes the check honest: it sees an extra
  principal, a deny ACE, a narrower right and an unprotected DACL, not only a different owner. The
  re-apply is logged at INFO when it happened. Tests (`crates/canvas-daemon/src/token.rs`): a token
  file with a wider ACL (BUILTIN\Users may read it) is locked down on load, the DACL names only the
  current user and SYSTEM, it is protected, and the token is unchanged; a file the daemon makes is
  locked down; a file that is already locked down is left alone. The rule: **a protection that is
  applied when something is created is checked every time it is used.** Making it protected is not
  the same as keeping it protected.
- **Sibling search (#542):** the API token is the only secret the daemon or the service writes with a
  restricted ACL.
  - The installer writes the same file (`installer/lib.ps1`, `Initialize-ApiToken`): it applied the
    locked-down ACL only when the file was missing, so it had the same create-only shape. It now puts
    the ACL back on a file that is already there and never rewrites the token
    (`installer/tests/RestoreFile.Tests.ps1`: a token file that Everyone may read is locked down
    again and keeps its token). `Set-Acl` cannot write a protected DACL over one that is already
    protected (it asks for `SeSecurityPrivilege`, which a plain user does not hold, measured on
    Windows PowerShell 5.1), so the installer writes the DACL through the .NET setter.
  - The service's machine home (`%ProgramData%\canvas-rgb`, `crates/canvas-svc/src/secure.rs`): the
    protected DACL is applied on every start (`secure_home` calls `apply_protected_dacl` on the home
    whatever else it does), and an entry inside it that is not trusted fails the step closed. Not
    create-only.
  - The service's update staging folder (`<home>\updates`, `crates/canvas-svc/src/update_install.rs`):
    it is created with the private DACL, and every use checks the owner, the reparse point and the
    write access of anyone who is not an administrator, and fails closed. Not create-only.
  - The daemon's other files (`config.toml`, `scenes.json`, the effects folder) are user data in the
    user's own folder: no secret, and no restricted ACL to keep.

- [#534](https://github.com/iAmChumby/canvas-rgb/issues/534) and
  [#568](https://github.com/iAmChumby/canvas-rgb/issues/568): a replugged device kept its dead
  link, and the code went on as if it still worked. In #568 the Attack Shark X6's `read_report`
  (`crates/canvas-adapters/src/attack_shark_x6/mod.rs`) wrapped every failed HID call as a
  protocol refusal, so the hub, which closes a device only on `AdapterError::Io` or `NotConnected`
  (`device_failure` in `crates/canvas-daemon/src/peripherals.rs`), kept the dead handle for 17
  hours. Fixed: a failed HID call is `ReadFailure::Transport`, the pass sends nothing more on it,
  and a read with nothing back is `Io`. Tests on the fake receiver:
  `a_dead_handle_is_an_io_error_and_the_pass_stops_568`,
  `a_handle_that_dies_mid_pass_keeps_what_was_read_568` and
  `a_replug_while_waiting_for_the_mouse_to_wake_is_io_not_asleep_568`; the hub's close and reopen
  after `Io` is asserted in `a_failed_read_drops_the_kept_values` (`tests/peripherals.rs`).
  Sibling search: the 8BitDo adapter already maps link failures to `Io` (`io_failure`); the
  ROYUAN keyboard (`royuan.rs`) and the CHIONE display (`chione.rs`) still report a failed HID
  write as `Protocol`: [#570](https://github.com/iAmChumby/canvas-rgb/issues/570). Fixed in #570:
  every adapter that talks HID now shares one helper, `io_failure` in
  `crates/canvas-adapters/src/link.rs` (the 8BitDo and the X6 use it too), and a failed HID call
  is `Io`: the ROYUAN's direct-mode report on a connect, the direct report a resume arms, and the
  whole-board color write; the CHIONE's query write and read, the display write and the ack read.
  Tests on each adapter's fake: `a_dead_handle_on_the_colour_write_is_io_570`,
  `a_dead_handle_on_the_connect_report_is_io_570`,
  `a_dead_handle_on_the_direct_report_is_io_570`, `a_failed_query_write_is_io_570`,
  `a_failed_query_read_is_io_570` and `a_failed_ack_read_is_io_and_drops_the_device_570`, each red
  on the old mapping (`Protocol("unplugged")`) and green after. **The rule:** a HID call that
  returns an error is the link, `AdapterError::Io`; a reply with the wrong bytes or length, a
  checksum that does not match, or a request the device answered and refused stays `Protocol`.
  Left: an `open()` failure stays `Protocol` (Windows could not open the collection: another
  program holds it, as with the X6's `not_opened`); a short write stays `Protocol` (a length
  error); and a refused ROYUAN per-key page or live frame (`send_picture_report`) keeps the
  connection on purpose, because falling back to the whole-board color is what recovers the
  board (#312), and the color write that follows reports `Io`. One more instance of the same
  rule: the X6's pre-write DPI refresh (`refresh_dpi`) mapped every failure to a `Protocol`
  refusal, so a transport failure there never reopened the device; it now maps
  `ReadFailure::Transport` to `Io` and keeps the refusal for refused or malformed replies.
  Tests: `a_transport_failure_in_the_pre_write_dpi_read_is_an_io_failure` and
  `a_refused_pre_write_dpi_read_stays_a_refusal`. The same write path judged a DPI change
  against the cached frame before refreshing it, so turning off the stage the app last saw
  active stayed refused after the mouse's own button moved on; it now refreshes first
  (`a_dpi_write_after_the_button_moved_off_the_cached_active_stage_succeeds`).
- [#920](https://github.com/iAmChumby/canvas-rgb/issues/920): the 8BitDo DInput battery byte
  carries 0 to 127 in its low seven bits, and the value was shown as-is, over 100% included.
  `decode_dinput` now caps any reading at 100 at the decode, the one place a DInput percent
  enters the app. Test: `a_dinput_battery_reading_above_full_is_capped_at_100`.
- [#926](https://github.com/iAmChumby/canvas-rgb/issues/926): the ROYUAN picture-mode hourly
  budget (`may_enter_picture` in `crates/canvas-adapters/src/royuan.rs`) counted an entry in
  memory and swallowed the save (`let _ = self.persist(now)`), so when the counter file could
  not be written the board still entered light mode 13 and spent its flash: the entry lived
  only in memory, a restart forgot it, and the hour's cap was beaten by restarting while the
  picture mode wore the flash at every still scene change. `start_upload` already refused on
  the same save failure; the entry path now does too: the stamp is popped back and the entry
  refused, so the caller keeps the whole-board color streaming and no picture mode report
  goes out. A failed save refuses that attempt only, not the run: `persist` records when it
  failed, retries the save at most once a second, and logs the cause once an hour ("no picture
  will be uploaded until it can be written"), so a disk that comes back lets the picture return.
  The other swallowed saves are benign by
  their own comments: `drop_picture` ("a failed save here only costs a rewrite later") and
  the hash saves in `picture_shown` and page 6 of an upload (a failed save costs a rewrite
  next run, never an uncounted entry). Tests:
  `an_entry_that_cannot_be_saved_does_not_enter_the_picture_mode` and
  `an_entry_comes_back_once_the_save_works_again`. **The rule:** a counter
  that caps wear on a device is spent only once its save is durable; a failed save takes the
  stamp back.
- [#626](https://github.com/iAmChumby/canvas-rgb/issues/626): a read error taken for a missing
  file, then overwritten. `paths::read_optional` mapped every read error to `None`, so the
  daemon started from defaults and the next save wrote over `config.toml`, `zones.json`,
  `effects.json`, `displays.json`, `peripherals.json`, `stacks.json`, `patterns.json` and
  `fans.last.toml`. Fixed: `paths::read_checked` is the only read path
  (`crates/canvas-daemon/src/paths.rs`); it returns the error for anything but `NotFound`. The
  store holds an unreadable file as blocked (`Store::blocked`) and every save refuses with the
  file named, as `lights.json`/`scenes.json` already did; the stacks and patterns stores refuse
  too, and so does the daemon's copy of `fans.last.toml` (the fan change itself still reaches
  the service). The block is set only at load, so a file blocked at start stays blocked until
  the daemon restarts. The API token is regenerated on purpose when it cannot be read: it holds
  no user data, and exiting would leave the user with no lights. Tests:
  `an_unreadable_file_is_left_alone_and_its_save_refuses` (`storage.rs`),
  `the_first_run_leaves_an_unreadable_zones_file_alone` (`tests/scenes.rs`),
  `an_unreadable_fans_last_file_is_not_written_over` (`tests/api.rs`),
  `an_unreadable_patterns_file_is_not_written_over` (`patterns.rs`) and
  `an_unreadable_stacks_file_is_not_written_over` (`stacks.rs`); red on the old swallow,
  green after. **The rule:** an error from reading a file is never "no file", except the API
  token, which is a secret the daemon can replace.
- [#635](https://github.com/iAmChumby/canvas-rgb/issues/635): every config, scenes, lights,
  patterns and stacks file was read whole before it was parsed, so a file grown by a bug or a
  script (a config or scenes file appended in a loop) could stall the daemon at start or fill its
  memory before the parse refused it. Fixed:
  `paths::read_checked` takes the file's length from its metadata before it opens the file and
  refuses anything over `paths::MAX_CONFIG_BYTES` (8 MiB) as the same unreadable case as #626:
  the store runs on defaults in memory, every save to it refuses, and its bytes stay where they
  are. The read also stops one byte over the cap, so a file that grows between the check and the
  read is caught too. The fault and the log line name the file and the cap. Regression test:
  `an_oversized_config_file_is_not_read_and_its_save_refuses` (`storage.rs`) holds the file with
  every share mode off, so a read would fail with a sharing violation; the refusal names the cap
  instead, which shows the length was checked before any read. Red on the old `std::fs::read`,
  green after. Sibling search: the store's reads all go through `read_checked`; the CLI's token
  read and config import now do too, and so does the chain rollback's snapshot copies. The
  service's `fans.toml`, `chip.toml`, `fans.toml.corrupt` copies, `bios-state.json` and
  `safe-start.json`, and the tray's `prefs.json`, are read whole with no cap and are listed for a
  follow-up. **The rule:** a file is read only after its length is under the cap; a size the
  daemon never agreed to is a read error, not a file to parse.
- [#656](https://github.com/iAmChumby/canvas-rgb/issues/656): the 1 MiB effect import cap
  (`canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES`) covered only the import and editor routes,
  so a file placed straight in the user effects folder was read whole on every rescan, and
  hashed whole, with no cap. Fixed: every effect-file read goes through
  `user_effects::read_effect_file`, which takes the length from the directory entry before it
  opens the file and stops the read at cap + 1. The folder's cap is `EFFECT_READ_MAX_BYTES`
  (8 MiB, the daemon's `paths::MAX_CONFIG_BYTES`), while the import stays at 1 MiB: an effect
  that plays today is not refused because the import's smaller limit never applied to it. An
  over-cap file appears in the effects answer's `failed` list, the same shape and place as a
  file that does not parse (#16), with its size and the limit ("this effect file is 1.0 GiB;
  the limit is 8 MiB"); it is never read, hashed, parsed or played, and it can still be
  deleted. Tests: `an_effect_file_over_the_read_cap_is_listed_unusable_and_never_read`
  (`user_effects.rs`, a sparse 1 GiB file held with every share mode off),
  `an_effect_file_over_the_read_cap_is_listed_as_too_large` and
  `an_effect_file_over_the_read_cap_can_still_be_deleted` (`tests/effects_import.rs`), and
  `a_broken_effect_file_over_the_cap_is_refused` (`tests/effects_editor.rs`). **The rule:**
  every read of a file the user can place in a folder goes through one length check, and the
  folder's cap is not the import's cap. The first run's read of SignalRGB's newest log goes
  through `paths::read_checked` too (#676): a log over the cap is skipped, its size is in the
  log line, and the JARGB header counts stay unknown.
- A file that cannot be used is replaced by defaults, and the defaults are saved over it.
  [#627](https://github.com/iAmChumby/canvas-rgb/issues/627): the service read `fans.toml` and
  `chip.toml`, and on a parse error logged once and ran on `FansFile::default()` or
  `ChipState::unconfirmed()` (`crates/canvas-svc/src/app.rs`). The next fan save then wrote the
  defaults over the file, so the user's profiles, curves, hot limits and header overrides were
  gone. Fixed: before defaults are used, the unreadable file is copied beside itself as
  `<name>.corrupt` (then `.corrupt.1`, and so on, so an earlier copy is never overwritten;
  `store::set_aside`) and the copy's path is logged. The copy is made through the store's
  `write_atomic` inside the secured home, so SYSTEM owns it like the service's other files. The
  original is left in place: the service never deletes or renames anything under its home. The one
  chip.toml save path that ignored a parse error, `--confirm-channel-map`, now copies the file
  aside before it replaces it. If the copy cannot be made, every save to that file is refused
  for the rest of the run with a `StoreError::Refused`, and the chip keeps working from
  memory. Regression tests:
  `a_malformed_fans_toml_is_copied_aside_before_a_fan_save_overwrites_it` and
  `a_malformed_chip_toml_is_copied_aside_before_defaults_are_used` (`app_tests.rs`), the
  confirmation path (`a_malformed_chip_toml_is_copied_aside_before_a_confirmation_replaces_it`),
  the refusal guards (`fans_tests.rs`) and the copy naming (`store.rs`). Sibling search in
  `canvas-svc`: `bios-state.json` also falls back to `BiosState::default()` on a parse error and
  is saved later, but it is an internal crash-restore record rebuilt from the live chip before
  every manual write, and startup treats a damaged record as proof that every header must go back
  to BIOS (#1085), so no user data is lost; left.
  `safe-start.json` falls back to `Persisted::default()` and is saved later; its read and parse
  errors are fixed in #638, below. The update marker and `svc-run.json` are never defaulted
  over: a failed read is an error.
- [#652](https://github.com/iAmChumby/canvas-rgb/issues/652): an effect import trusted the file
  system to accept a file name it never measured. `check_file_name`
  (`crates/canvas-daemon/src/user_effects.rs`) checked the characters, extension, reserved names
  and `..` but not the length, and the write goes through `.{name}.tmp{pid}-{counter}`, so a
  300-unit name failed at the temp file and the import answered 500 `internal` (os error 123)
  instead of 422. Fixed: `MAX_FILE_NAME_UNITS` is the file system's 255-unit component limit less
  the widest overhead `temp_path`'s format can add (`.` + `.tmp` + 10 pid digits + `-` + 20
  counter digits = 219 units). It is checked by a separate `check_new_file_name`, used only where
  a name is created (a first import, Save as, a rename or duplicate target); `check_file_name`
  keeps the safety rules and no length rule, so a route that addresses an existing file (delete,
  the editor's open, replace) still works on a longer name that imported before the rule. The
  import route maps the OS path errors (123, 206, 3) to a 422 only when the name or the full path
  is in fact long; on a short legal name they stay the internal error with the OS text.
  Tests: `a_new_file_name_at_the_length_limit_is_accepted_and_one_more_is_refused` and
  `a_multi_byte_file_name_is_measured_in_utf16_units` (`user_effects.rs`),
  `an_import_name_the_file_system_cannot_hold_is_a_validation_error` (the #647 fuzz test, now
  un-ignored), the length, multi-byte and existing-file cases in `tests/api_fuzz.rs`, and
  `a_path_windows_refuses_is_a_validation_failure_only_when_it_is_long` (`api/effects.rs`).
  **The rule:** a new-name length rule belongs in its own check; a shared safety check must not
  gain a rule that refuses files that already exist. A new validation rule on a shared name
  check must not apply to routes that address existing files.
- [#638](https://github.com/iAmChumby/canvas-rgb/issues/638): the siblings of #626 outside the
  daemon, found by its sibling search. A read error was a missing file at four sites:
  `app/src-tauri/src/prefs.rs` and `app/src-tauri/src/update/state.rs` (`Err(_) => default`),
  `app/src-tauri/src/onboard.rs` (an unreadable counter read as 0) and
  `crates/canvas-svc/src/safe_start.rs` (`Persisted::default()`), and each was written over
  later. What the person loses: the editor and update channel they chose (`prefs.json`), a
  pending update, the skipped version and the snooze (`update.json`), and the unclean streak
  and safe-start mode (`safe-start.json`); the counter holds only how often the onboarding
  opened itself. Fixed: only `NotFound` is a missing file. A read error other than `NotFound`
  keeps the bytes: the tray's `state_file::Loaded` carries the value and a blocked flag, and
  both saves refuse a file that could not be read; the service's `Book` refuses its save for
  the run (`Loaded::blocked_state`). A file that reads but does not parse is damaged, not
  unreadable: it is copied beside itself as `<name>.corrupt` (an identical copy is reused, so
  restarts never use up the names), the defaults are then used, and writes proceed - in the
  tray (`state_file::set_aside`) and in the service (`store::set_aside`), so crash-loop
  protection comes back after a bad `safe-start.json`. If the copy cannot be made, the writes
  are refused for the run instead. The onboarding counter holds no user data and keeps its
  bytes: a garbled value stops the automatic open instead of resetting the count, and an
  unreadable one is logged and not written (#926). Tests:
  `an_unreadable_prefs_file_is_left_alone_by_a_save_638`,
  `an_unreadable_state_file_is_left_alone_by_a_save_638`,
  `an_unreadable_counter_is_not_written_over_638`,
  `an_unreadable_safe_start_file_is_left_alone_by_the_book_638`,
  `a_parse_error_is_copied_aside_and_crash_loop_protection_returns_638` and
  `a_corrupt_state_file_is_copied_aside_and_the_tray_carries_on_638`; red on the old swallow,
  green after. **The rule:** a read error is never "no file".
- [#909](https://github.com/iAmChumby/canvas-rgb/issues/909) (A-210): the tray's JSON state
  files were read with `read_to_string`, so a file holding non-text bytes failed with
  `InvalidData` and took the could-not-be-read branch of #638 forever: the defaults were used
  every run, saves refused every run, and no choice stuck until the file was deleted by hand.
  The same read also sent a file saved with a leading byte-order mark to the damaged-file path
  instead of reading it. Fixed: every tray JSON file (`prefs.json`, `update.json`,
  `window.json`) goes through `state_file::load_json`, which reads bytes first: missing is the
  defaults, unreadable (locked, no permission) blocks saves for the run and keeps its bytes,
  non-text or unparsable is copied aside as `<name>.corrupt` with the defaults used and saves
  allowed again, and a leading byte-order mark is stripped before parsing. Test:
  `every_tray_state_file_recovers_from_damage_and_never_overwrites_a_locked_file_210`
  (`editor.rs`), over all three files with damaged, non-text, byte-order-mark and locked
  contents, each followed by a save; red on the old `read_to_string`, green after. The setup
  window's open counter (`onboard.rs`) reads bytes too: a damaged value keeps its bytes, stops
  the automatic open and is not counted; a leading byte-order mark reads fine. **The rule:**
  reading a text file means reading its bytes and decoding them yourself, so bad text is the
  damaged case and only a real read failure is the unreadable case.
- [#684](https://github.com/iAmChumby/canvas-rgb/issues/684): `PUT /peripherals/{id}/access`
  stored any device id in `peripherals.json` with no cap on the id's length or on the number of
  entries (`PeripheralsFile::set`, `crates/canvas-daemon/src/peripherals.rs`). A script holding
  the API token could grow the file past the 8 MiB read cap, after which the daemon could not
  read its own file and every saved mouse and controller permission was ignored. Fixed: a new id
  is 1 to 256 bytes and the map holds at most 128 devices (`PERIPHERAL_ACCESS_MAX_ID_LEN`,
  `PERIPHERAL_ACCESS_MAX_DEVICES` in `crates/canvas-daemon/src/api/peripherals.rs`), decided
  under the store writer mutex and refused with a 422 that names the limit. The caps apply to a
  new id only: a file that already holds more entries or a longer id still loads, and each entry
  in it can still be changed and switched off through the route. An access of both off removes
  the entry, because every reader takes a missing id as both off. Tests:
  `a_new_device_id_over_the_length_limit_is_refused`,
  `a_129th_new_device_is_refused_and_the_first_128_are_kept`,
  `a_saved_file_over_the_caps_still_loads_and_every_entry_can_be_changed_and_switched_off` and
  `an_access_of_both_off_stores_nothing_for_a_new_id` (`crates/canvas-daemon/tests/peripherals.rs`);
  the API fuzz pins the 422 for a 300-byte id (`crates/canvas-daemon/tests/api_fuzz.rs`).
  **The rule:** a route that stores a caller-chosen key in a saved file bounds the key and the
  map, applies the bound to new keys only, and removes a key whose value means "absent".
- [#912](https://github.com/iAmChumby/canvas-rgb/issues/912): a save could still write a file over
  the read cap (six long animated patterns do), and the next start then refused the whole file.
  `write_atomic` and `write_set` (`crates/canvas-daemon/src/storage.rs`) now refuse to write one, so
  the file that is there stays. Test:
  `a_save_that_would_outgrow_the_read_cap_is_refused_and_the_rest_still_loads`.
- [#632](https://github.com/iAmChumby/canvas-rgb/issues/632): a save that writes several files
  wrote them one after another, so a write error or a full disk left a mixed set no version of
  the app ever made: a new `config.toml` beside an old `effects.json`. Fixed:
  `storage::write_set` writes a set in two phases - every file to its `.<name>.set.tmp` and
  synced to disk, then the temps renamed into place in order - and a reported error leaves every
  file as it was. A rename that fails puts back the files already renamed; the error names the
  file that failed and any file that could not be put back. Before putting a file back, the
  rollback reads it and leaves it alone, naming it as "changed by another save, left as is", when
  a single-file save or another program wrote newer bytes there; the compare-read is
  `paths::read_checked`, so a file over the cap counts as another save's and is never read whole
  (#681); `write_atomic` takes the same set-writer lock, so an in-process single-file save cannot
  land between the set's renames. The
  old bytes are held in memory,
  because a rename over the target never leaves it missing, while a `.old` sibling leaves it
  absent between its two renames. `Store::save_all`, the first-run scenes migration, a chain
  commit and the leftover-light cleanup go through it, and so does the config import: its nine
  files (the store files, `stacks.json`, `patterns.json` and `fans.last.toml`) land together or
  not at all. The pre-import snapshot is required for exactly those nine files; every other file
  on the snapshot's keep list is best effort: a file that cannot be read is skipped, logged and
  recorded in `snapshot-skips.json`, and a restore leaves a recorded file exactly as it is
  instead of deleting or replacing it. A file the import will write that cannot be snapshotted
  refuses the import before it changes anything of the person's, as a conflict that names the file
  and the reason. One write comes before the snapshot on purpose (#862): `fans.last.toml`, the
  daemon's copy of the fans, is brought up to what the fan service holds, so that the snapshot can
  bring those fans back. A refused import leaves that copy newer, and the fans as they were. Snapshot folders are created new (`<stamp>-<label>`, then `-1`, `-2`, ...), so two
  imports in one second never share, reuse or delete each other's folder.
  A crash between two renames of phase two
  still leaves a mixed set: this is failure-atomic, not crash-atomic, and no journal is added;
  a leftover `.<name>.set.tmp` is ignored by every reader and truncated by the next set write.
  Tests: `a_save_that_fails_on_its_third_file_leaves_every_file_as_it_was` and the first/last
  variants, `a_save_puts_every_file_back_when_a_rename_fails`,
  `a_save_names_the_files_that_stay_new_when_putting_them_back_fails`,
  `a_rollback_leaves_a_file_another_save_changed_alone`,
  `the_first_device_list_writes_lights_and_scenes_as_a_set`,
  `a_chain_plan_writes_scenes_lights_and_zones_as_a_set`,
  `an_import_that_fails_on_its_third_file_leaves_every_file_as_it_was` and its first/last
  variants, `an_import_puts_every_file_back_when_a_rename_fails`,
  `an_import_names_the_files_that_stay_new_when_putting_them_back_fails`,
  `an_import_refuses_before_writing_when_the_snapshot_cannot_be_written`,
  `an_oversized_peripherals_file_does_not_refuse_the_import`,
  `a_locked_layouts_file_does_not_refuse_the_import`,
  `an_import_conflicts_when_a_file_it_writes_cannot_be_snapshotted`,
  `a_snapshot_at_the_same_second_uses_a_new_folder_and_leaves_the_first_alone`,
  `a_file_the_snapshot_recorded_as_skipped_is_left_alone_by_a_restore`; red on the sequential
  writes and the all-required snapshot, green after. #681 finished the remaining actions outside
  `storage.rs`: the light delete (`lights.json` and `scenes.json`),
  the pattern and stack delete (`effects.json` with `patterns.json`/`stacks.json`), and the chain
  rollback's snapshot restore (three files) are one set each, with the same set writer; the
  rollback's compare-read is capped (see above), and a file the snapshot lacks is removed only
  after the set landed (a removal that fails is named and the set stays). A pattern or stack that
  another request removed before the set write still answers 404, not 500. Tests:
  `a_failed_light_delete_leaves_lights_and_scenes_as_they_were`,
  `a_light_delete_writes_what_the_store_holds`,
  `a_failed_pattern_delete_leaves_effects_and_patterns_as_they_were`,
  `a_pattern_delete_writes_what_the_stores_hold`,
  `a_failed_stack_delete_leaves_effects_and_stacks_as_they_were`,
  `a_stack_delete_writes_what_the_stores_hold`,
  `a_restore_that_fails_on_its_third_file_puts_none_of_them_back` and
  `the_import_set_and_import_files_name_the_same_files` (the import's write list and
  `IMPORT_FILES` name the same nine files),
  `a_restore_that_fails_before_its_set_keeps_the_extra_file_and_a_skipped_file`,
  `a_removal_that_fails_after_the_set_names_the_file_and_keeps_the_set`,
  `a_pattern_gone_before_the_set_write_is_a_404_and_writes_nothing` and
  `a_stack_gone_before_the_set_write_is_a_404_and_writes_nothing`; red on the sequential writes
  and the 500, green after. The chain records and the effect import are covered in the same issue:
  `the_commit_records_are_one_set`, `a_commit_that_cannot_write_its_records_changes_nothing`,
  `a_commit_writes_what_the_stores_hold_and_leaves_no_records`,
  `a_restore_record_that_cannot_be_deleted_after_a_commit_leaves_the_files_alone` and
  `an_import_writes_only_the_effect_file_and_never_effects_json`.
  The first run's zone sizes, lights and scenes are one set through
  `Store::prepare_finish_scenes` (the build half of `Store::finish_scenes_at`, split out so the
  held migration is written with the sizing instead of before it) and `write_set`, published
  through `store_save_rolled` so a failed set leaves the store's zone sizes, lights, scenes and
  held migration as they were; each file keeps the `may_write_scenes_files` guard the single-file
  saves use, so a `lights.json` or `scenes.json` the store could not read at load is never written
  over (#626). Tests: `a_failed_first_run_save_leaves_the_zone_sizes_and_scenes_as_they_were`,
  `a_failed_first_run_save_leaves_lights_and_scenes_as_they_were`,
  `the_first_run_writes_what_the_stores_hold`, `the_first_run_leaves_an_unreadable_scenes_file_alone`
  and `the_first_run_leaves_an_unreadable_lights_file_alone_but_writes_the_scenes`
  (`crates/canvas-daemon/tests/scenes.rs`).
  The first run is marked done only when that set landed (#692): a failed set leaves
  `first_run_done` false so the next start runs the first run again, and the header is resized
  only after the set landed, so a failed save never leaves a sized header beside a store that
  says it is unsized. A header the device reports as not resizable is left out before the set is
  built, so no size or light is recorded for a resize the device would refuse. The resize runs
  through the supervisor's own refresh body, so a zone already at its saved size is skipped and a
  refused resize (a dropped link) is applied by the next 5 s refresh. A `zones.json` the store
  holds as blocked keeps the sizing in memory and on the device only, and the first run is not
  done then either. `lights_save_warned` stays set when `lights.json` is left out of the set, as
  main's refused `save_lights` left it. Tests:
  `a_first_run_whose_sizing_cannot_be_saved_runs_again_on_the_next_start`,
  `a_header_the_device_reports_as_not_resizable_is_left_out_of_the_first_run`,
  `a_resize_that_fails_after_the_set_lands_is_applied_by_the_supervisor_refresh`,
  `a_second_start_does_not_resize_a_header_already_at_its_saved_size`, and
  `the_first_run_leaves_an_unreadable_lights_file_alone_but_writes_the_scenes` asserts the
  warning.
  **Sibling search:** every multi-file action #681 listed is one set now. The chain records are
  one pair: a commit writes the setup's restore record with its intent as one set, so a failed
  write leaves the record the setup wrote and no intent. The effect import writes one file and
  never `effects.json`, so there is no file-then-favorite pair on that path; a test pins it. The
  service's settings and token are one file each and stay out. **The rule:** files that must agree
  are written as one set through `storage::write_set`, never one after another.
- [#851](https://github.com/iAmChumby/canvas-rgb/issues/851): deleting an imported effect answered as
  if all of it was gone, and left its starting values and its favorite in `effects.json`
  (`delete_effect` in `crates/canvas-daemon/src/api/effects.rs`). The same file imported again got
  both back. Fixed: they leave in the same write as the presets, and a failed write puts all three
  back in memory; only the presets can be kept. Test:
  `deleting_a_user_effect_removes_its_starting_values_and_its_favourite`. **Sibling search:** the
  stack and pattern deletes already clear what is keyed by their id, and the demo backend clears all
  three. **The rule:** a delete clears every map in `effects.json` that is keyed by the id.
- [#855](https://github.com/iAmChumby/canvas-rgb/issues/855): the command line and the tray check that
  `canvas-rgbd.exe` holds the port before they send the API token, and then sent it through the proxy
  in `HTTP_PROXY` or `ALL_PROXY` when one was set: the check was about a connection they did not make.
  Fixed: both local clients turn the proxy off (`crates/canvas-daemon/src/cli/client.rs`,
  `app/src-tauri/src/api.rs`). `every_ureq_client_turns_the_proxy_off_or_is_the_update_feeds`
  (`crates/canvas-client/tests/privacy_allowlist.rs`) fails for a new client that does not.
  **Sibling search:** the live preview connects a socket to the loopback address itself, and the
  update check talks to GitHub and may use the proxy.
- [#856](https://github.com/iAmChumby/canvas-rgb/issues/856): a run record stated "the run made
  this" and the delete and save-over paths acted on that statement without checking the thing
  still held what the run saved. A fan profile the person had edited was deleted under `--run`;
  a stack, scene or pattern deleted and recreated under the same name sat at the same `rev` and
  was deleted under `--run`; a preset the person had edited was deleted; and `fans profile-save
  --run` overwrote a profile the run never made. Fixed: the record keeps, for every kind (scene,
  effect, preset, stack, pattern, fan profile), a SHA-256 fingerprint of the thing's canonical
  JSON without `rev`, taken from the daemon's version after the run's write (an effect's
  source as sent, a preset's props), stored next to the existing `rev`
  (`crates/canvas-daemon/src/agent_run.rs`), and every `--run` delete and save-over compares what
  is there now before touching it (`crates/canvas-daemon/src/cli/runs.rs`). A mismatch refuses,
  naming the run, the thing and that it changed since the run saved it; `--dry-run` refuses the
  same cases. A save-over the run still went ahead with (a scene edit always goes ahead; a stack,
  pattern or fan profile save whose `--from` document carries the current `rev` goes ahead)
  marks the entry changed by someone else, so a later run delete refuses it for good.
  `effects delete --run` also refuses an effect holding presets the run did not save or that
  changed since, naming them unless `--keep-presets` is given. Records written before fingerprints
  existed fall back to the checks they had (the `rev` where the kind had one); the new fields are
  additive with defaults, so old and new readers both load either record. Tests: the six cases
  from the issue on fakes (`cli/tests.rs`, `cli/stacks_tests.rs`, `cli/fans_tests.rs`), each red
  on the old code, plus untouched save-then-delete round trips for every kind through the real
  router (`crates/canvas-daemon/tests/run_safety.rs`). **Sibling search:** every kind a run can
  make was checked — scenes, effects, presets, stacks, patterns and fan profiles all fingerprint
  and refuse the same way, and a save-over of a thing the run did not make is refused for fan
  profiles as it already was for stacks and patterns. Commands with no `--run` are untouched by
  design, including `scenes group`, which changes a scene with no run record; the consequence is
  documented in `site/content/docs/cli.md` (the run delete then refuses; delete in the app, or
  `scenes delete --force`). **The rule:** a record that a run made a thing is checked against the
  thing's content every time the run touches it again, never trusted from the day it was made.
- [#860](https://github.com/iAmChumby/canvas-rgb/issues/860): the same guards trusted three more
  things unchecked. "Not in `effects list`" was read as "not there", so `effects import --replace
  --run` overwrote a file that does not load; the import now goes out without `replace` and the
  daemon, which sees the folder, refuses. A run record was read, changed and saved with nothing held
  in between, so parallel commands of one run saved over each other's entries; reading a record now
  takes a named mutex until the command ends (`hold` in `crates/canvas-daemon/src/agent_run.rs`). A
  file's `rev` equal to the current one was read as "written from what is there", which a delete and
  recreate breaks (`read_since_the_change` in `crates/canvas-daemon/src/cli/runs.rs`). `effects delete
  --run` also refuses an effect with starting values or a favorite set since the import.
  **Sibling search:** scenes, stacks, patterns, fan profiles and presets are read by name from the
  daemon before a write, so only effects had a listing that leaves things out; every run command
  reads its record through `read` or `load`, which take the mutex.
- [#902](https://github.com/iAmChumby/canvas-rgb/issues/902): Update now installed the release the last
  daily check had stored, up to a day old, so a newer one that was out took a second update. Fixed:
  `update_install` (`app/src-tauri/src/update/mod.rs`) reads the feed first and installs what it offers.
  **Sibling search:** the tray menu's Update row and the editor's banner and Updates page all go through
  that command or open the page; no other caller installs a stored release.
- [#909](https://github.com/iAmChumby/canvas-rgb/issues/909), saved files: a locked, damaged, empty or
  oddly encoded file was treated as empty or fine, and the next save wrote over it. Fixed: one
  load-and-save rule in `storage.rs` covers every saved file (stacks, patterns, displays, chain
  records, scenes, lights, effects, config, peripherals, fans.last and agent runs). Missing, empty and
  unreadable are told apart; a file that exists but cannot be read at load is never written over
  (`stacks.json`'s put, delete and delete-with-files, the displays routes, the chain records and an
  agent run's record now refuse it too); a damaged file is copied aside as `*.corrupt` and its
  original left in place until a save replaces it, so a failed save never takes the old file with it
  (patterns and stacks used to rename it away first); a leading UTF-8 byte-order mark is skipped by
  every JSON and TOML reader; and `write_atomic` and `write_set` refuse a save over
  `paths::MAX_CONFIG_BYTES` (8 MiB), which used to make `patterns.json` unreadable after a restart.
  Tests: `every_saved_file_keeps_its_bytes_and_tells_damage_from_missing`,
  `a_failed_save_after_a_partly_damaged_load_keeps_the_original_file`,
  `saves_through_the_api_refuse_stores_that_were_locked_at_start`,
  `a_locked_stacks_file_refuses_put_delete_and_delete_with_files`,
  `a_pattern_that_would_take_patterns_json_over_the_read_cap_is_refused` and
  `files_written_by_the_released_version_still_load_save_and_delete` (`tests/saved_files.rs`); red on
  the old code, green after. Review r969-980: an empty or byte-order-mark-only `lights.json` or
  `scenes.json` is not damaged and no longer blocks a config import
  (`an_empty_or_bom_only_lights_or_scenes_file_does_not_block_an_import` in `storage.rs`); patterns
  `delete` and `delete_with_files` refuse before looking up when `patterns.json` could not be read at
  start, as stacks do (`a_locked_patterns_file_refuses_put_delete_and_delete_with_files`); the
  `tests/saved_files.rs` table covers `peripheral-values.json` through
  `PeripheralHub::save_kept_now`, which refuses a save over a file unreadable at start; and an
  unreadable chain record's refusal names the file and the next step
  (`a_start_over_a_too_big_chain_record_names_the_file_and_what_helps`,
  `a_start_over_a_held_chain_record_names_the_file_and_what_helps` in `tests/chains.rs`). **Sibling
  search:** every `serde_json`/`toml` parse of a daemon file
  (including `layouts.json`, `snapshot-skips.json`, `peripheral-values.json` and the config import's
  parse check) and every store save path; the tray's own files are handled separately (A-210).
  Review round 2: the branch keeps main's one size check (`refuse_too_large`, `ErrorKind::FileTooLarge`, #912/#983)
  and drops the second one, so `patterns.rs`'s plain-word "8 MB" refusal and main's
  `a_save_that_would_outgrow_the_read_cap_is_refused_and_the_rest_still_loads` stay green; every
  saved-file reader treats whitespace-only bytes as empty through `storage::is_blank` (the table's
  blank row and the import `blank` case); and a permission-denied chain record says to check that
  the file may be read by the user
  (`a_start_over_a_permission_denied_chain_record_says_how_to_allow_it` in `tests/chains.rs`).
  **The rule:** a saved file's read tells missing from empty and unreadable, a damaged one is copied
  aside before it is replaced, and a save that would exceed the read cap is refused.
- [#909](https://github.com/iAmChumby/canvas-rgb/issues/909), chain recovery and snapshots: a chain
  recovery with no snapshot folder treated every missing source as a removal and deleted the lights,
  scenes and header sizes; it now checks the folder first and changes nothing. A commit whose files
  were put back but whose header resize failed replayed the snapshot at every start over newer edits;
  `IntentRecord.files_restored` (additive, default false for records already on disk) is written
  after the files are back, and a later start only retries the resize. `storage::snapshot_required`
  takes the files the action writes (light delete: lights and scenes; chain commit: lights, scenes
  and zones), and the startup `storage::snapshot` is best effort, skipping and recording unreadable
  files in `snapshot-skips.json`. Tests:
  `a_restore_with_no_snapshot_folder_changes_nothing` (`chain_records.rs`),
  `a_snapshot_needs_only_the_files_the_action_writes_and_startup_is_best_effort` (`storage.rs`),
  `a_locked_layouts_file_does_not_stop_removing_a_light` (`tests/lights.rs`) and
  `a_recovery_that_already_put_the_files_back_only_retries_the_resize` (`tests/chains.rs`); red on
  the old code, green after. **Sibling search:** every `storage::snapshot` caller was given the files
  its action writes (`api/lights.rs`, `api/chains.rs`, the leftover-light cleanup and the
  before-scenes snapshot in `storage.rs`); the startup call stays best effort. Review r969-980: a
  snapshot folder that is gone can never come back, so the live files stay, the header goes to the
  live `zones.json` size (or is left when `zones.json` holds none), and both records are removed so
  the next setup starts
  (`a_leftover_intent_with_a_missing_snapshot_folder_keeps_the_live_files_and_lets_a_setup_start`,
  `a_leftover_intent_with_a_missing_snapshot_and_no_saved_zone_size_leaves_the_header`); when a
  rollback marked `files_restored` but the store reload fails, `Store::recovery_stale` refuses
  saves until a later reload works and retries the reload on the next recovery attempt
  (`a_failed_reload_after_restoring_files_refuses_saves_until_a_reload_works`). Round 2: the same
  give-up path runs when the snapshot folder holds none of `lights.json`, `scenes.json` and
  `zones.json` and no skip record names one, or when `snapshot-skips.json` cannot be read.
  `chain_records::snapshot_state` tells that from a snapshot that legitimately lacks a file,
  including a 0.24.0 snapshot with no skip record: it holds at least one of the three files, or its
  valid skip record accounts for one. Tests:
  `a_leftover_intent_with_an_empty_snapshot_folder_keeps_the_live_files_and_lets_a_setup_start`,
  `a_leftover_intent_with_a_damaged_skip_record_keeps_the_live_files_and_lets_a_setup_start` and
  `a_snapshot_with_a_file_or_a_valid_skip_is_recoverable_and_an_empty_or_damaged_one_is_not`; when
  marking `files_restored` fails after the files were put back, `recovery_stale` is set too
  (`a_failed_mark_after_restoring_files_refuses_saves_until_a_later_recovery_works`). **The rule:** a
  snapshot requires only what the action will write, a missing or unrecoverable backup folder changes nothing
  permanent, a finished recovery is recorded so it never runs twice, and stale memory never saves
  over restored files.
- [#909](https://github.com/iAmChumby/canvas-rgb/issues/909), export and light settings: the config
  export filled in defaults for a blocked settings file (config, zones, effects, displays, stacks,
  patterns, fans.last) and only filtered lights and scenes; it now refuses (503, "nothing was
  exported") whenever a file it would export could not be read at start, and `last_fans` refuses
  instead of defaulting. An import whose bundle has no lights, no scenes and no layouts (an export
  made when both files were unreadable) now leaves this machine's `lights.json` and `scenes.json`
  alone instead of writing an empty lights file and a default scene; the import snapshot and
  unreadable-file guard likewise only require the files it will write. `Store::build_scenes` keeps
  held lights and only adds missing ones, so a damaged or deleted `scenes.json` no longer resets a
  light's name, arrangement or `reversed`, and an old `layouts.json` cannot override a light the
  owner named or changed (an untouched placeholder still takes the layout's label). Tests:
  `an_export_refuses_when_a_saved_file_was_locked_at_start` (`tests/saved_files.rs`),
  `an_import_with_no_lights_or_scenes_leaves_this_machines_files_alone` (`storage.rs`),
  `a_damaged_scenes_file_keeps_the_held_lights_names_shape_and_direction` and
  `an_old_layouts_file_does_not_replace_a_held_lights_settings` (`scene_migration.rs`); red on the
  old code, green after. Round 2: the placeholder check is shared (`is_untouched_with`) with the
  leftover cleanup, compares every field the light edit route's `LightPatch` can change (`name`,
  `arrangement`, `reversed`, `kind`, `first_led`) plus the app-set `leds`/`copies` through an
  exhaustive `Light` destructuring, and compares `arrangement` with the zone's default from
  `scenes::default_arrangement` (the stick ring's `first_led` already marks it changed). Test:
  `an_old_layouts_file_does_not_reset_a_shape_only_change` (`scene_migration.rs`); plus the
  existing `a_light_the_owner_touched_is_kept_and_no_file_is_rewritten` covers every owner field.
  **Sibling search:** only the HTTP export builds a bundle for a person
  (`storage::export_bundle` has no production caller and keeps its omission shape for lights and
  scenes); every import path goes through `import_bundle_with_saved`. **The rule:** a backup never
  carries defaults for a file that was not read, and a missing section means leave that part alone.
- [#909](https://github.com/iAmChumby/canvas-rgb/issues/909), A-200: a damaged saved file that
  was copied aside as `*.corrupt` logged once and left the person looking at reset settings with no
  in-app notice. Fixed: `storage::quarantine` returns the bare copy name without recording on its
  own, and only load paths that fall back to defaults (`storage::read_parsed_recorded` for the
  store, `stacks::reload_with`, and `load_zone_sizes`, plus `storage::record_set_aside` from
  `patterns::Patterns::quarantine` and `peripherals::keep_unusable_copy`) record the entry (one
  per file, keyed by home path with no `canonicalize` syscall). Partial loads that drop bad
  entries (`keep_aside_after_a_dropped_load`), `check_before_replace` (chain recovery records,
  agent runs), and mid-run export/import reads raise no note. `faults::build_with_files` emits a
  `FaultKind::SavedFileSetAside` note whose dismissal key hashes the file name and copy name
  together (so a new copy later always shows even if an older one was dismissed). The status strip
  counts it, the popover shows its full words and Dismiss / Show again buttons (keeping keyboard
  focus on the replacement button in the same row), and `canvas-rgb status` prints it. Clean
  starts, first runs, empty files and locked files raise no note. Tests:
  `damaged_saved_files_raise_notes_that_can_be_dismissed`,
  `a_dropped_pattern_entry_and_save_raise_no_set_aside_note`,
  `a_dropped_stack_entry_and_save_raise_no_set_aside_note`,
  `chain_recovery_records_and_mid_run_reads_raise_no_set_aside_note`,
  `every_file_that_falls_back_to_defaults_raises_one_note` and
  `clean_first_run_empty_and_locked_files_raise_no_set_aside_note` (`tests/faults.rs`),
  `the_status_table_prints_notes_and_their_fix` (`cli/status.rs`), `statusFaults.test.ts` and
  `StripFaultMark.test.tsx`.
- [#945](https://github.com/iAmChumby/canvas-rgb/issues/945): what a playing stack needed was worked
  out when it started and trusted from then on. A deleted effect stayed on the lights, a skipped
  layer's mask kept the capture on, a layer shown later was read on a strip the old way, and a mask
  broken by a live value was not reported. Fixed: each running instance keeps what its layers were
  built from and is compared with the effect files after an import or a delete; only what changed
  is replaced, at the next frame (`follow_effects` in `crates/canvas-daemon/src/stacks.rs`). The
  strip read and the statuses are worked out again with the areas, and a skipped layer's mask is not
  built. Tests: `crates/canvas-daemon/tests/stack_follow.rs`, all red on the old code. **Not
  covered:** a file edited or removed in the effects folder by hand reaches a playing stack at its
  next start, as it does for an effect a group plays directly.
- [#950](https://github.com/iAmChumby/canvas-rgb/issues/950): a failed service update started the
  service without asking how far setup got, so a copy that broke half way ran old and new programs
  together. Every unfinished install now asks one function, `Get-InstallRestartDecision`
  (`installer/lib.ps1`), and a mix of files is also kept from starting with Windows. In the service,
  `check_tree` (`crates/canvas-svc/src/secure.rs`) read "listed" as "still there": a setup temp file
  deleted under the walk distrusted the whole home. An entry that is gone is now skipped; every
  other failure still refuses, and a resume with a pending update tries a refused folder again.
  **Sibling search:** every start of the service after an install (`restart-canvas.ps1`, the catch
  in `setup-elevated.ps1`, whose own script-install copy had the same half-copied case, and the
  uninstall paths, which start nothing from a half-copied folder).
- [#950](https://github.com/iAmChumby/canvas-rgb/issues/950): ending a hung setup ended the recorded
  process and took that for the whole setup. A child outlives its parent on Windows, so the setup
  doing the work ran on beside the next one, and the result of the end was logged and ignored. The
  probe now ends the whole tree (children created after their parent only), and what will not end
  is kept in the marker and refuses the next install (`update_install.rs`). **Sibling search:**
  every `TerminateProcess` in the service: the daemon and the user-step kills end one process of
  their own by design.
  The same rule in review: "cannot tell" is never "gone" (an unreadable process list, a survivor with
  no creation time), no marker is dropped by age before its setup is asked about, and a by-hand setup
  reads the marker before it copies (`Get-RunningUpdateRefusal`, `installer/lib.ps1`).
- [#926](https://github.com/iAmChumby/canvas-rgb/issues/926): with experimental builds on, a feed
  that could not be read (a 500, or a 404 from the stable feed while its release was still
  attaching) beside a feed answering "nothing newer" was read as "Up to date" and stamped as a
  finished check. Fixed then: any offer won, and with no offer any failure was the check's failure.
  [#1101](https://github.com/iAmChumby/canvas-rgb/issues/1101) removed the second feed: there is one
  feed, and every answer from it that is not a manifest, a 404 too, is a failed check (`fetch_feed`
  in `app/src-tauri/src/update/mod.rs`; test `check_failures_are_told_apart`). **The rule:** "could
  not look" is never "nothing there".
- [#921](https://github.com/iAmChumby/canvas-rgb/issues/921): the OpenRGB server the daemon started
  was started once and trusted from then on. If it exited, the supervisor retried connecting to a
  dead port for ever, and the restart budget that was meant to bound a relaunch had no caller.
  Fixed: a watchdog (`watch_own_openrgb` in `crates/canvas-daemon/src/main.rs`) asks the child it
  owns whether it still runs and, when it has exited, starts it again within that budget
  (`ChildRestart` in `crates/canvas-daemon/src/openrgb_supervisor.rs`), by the same rule as at
  first start (`restart_decision`): never while the service looks after OpenRGB, while another
  server answers on the port, while quitting or in safe start. Each of those only delays the
  restart, and so does a spent budget or a program that cannot be started: giving up for good on
  a state that passes would leave the lights off until the app restarts.
  **The rule:** a child the daemon owns is checked, not trusted.
- [#921](https://github.com/iAmChumby/canvas-rgb/issues/921): a failure that may pass was stored
  like a permanent one, the editor-side twin of the read error taken for a missing file. A draft
  whose load timed out once replayed its error for the rest of the session; a garbled thumbnail
  body parsed to a fulfilled null that stayed in the session cache; and any failed effect read
  set the schema to null ("missing") forever. Fixed: a load timeout is rebuilt on a later beat,
  a few times at most with a pause between, while a script error still stands
  (`crates/canvas-daemon/src/draft.rs`); a malformed thumbnail is forgotten like a failed request
  (`app/web/src/lib/thumbs.ts`); and only a 404 marks an effect missing, through one helper
  (`isEffectMissing` in `app/web/src/lib/errors.ts`, used by `useStackLoad`, `useStackEdits` and
  `useMaskDrop`), so the next load, choice or service return asks again — with no loop inside one
  load. Tests: `a_draft_that_timed_out_loading_is_built_again_on_a_later_beat` and
  `a_draft_that_always_times_out_stops_being_rebuilt` (`crates/canvas-daemon/tests/stacks.rs`),
  `thumbsRetry.test.ts`, `effectMissingRetry.test.tsx`. **The rule:** a failure that may pass is
  never stored as a permanent one; only the answer that cannot change is kept.
- [#1192](https://github.com/iAmChumby/canvas-rgb/issues/1192): "Fix a problem" said that the
  background service was fine while it hung. Windows reports a hung service as running, and the
  check did not ask canvas-rgb, whose heartbeats got no answer. Fixed: `DaemonFacts.service_down`
  carries that to the check (`crates/canvas-diag/src/diagnose.rs`, `service`). Tests:
  `a_service_that_stopped_answering_canvas_rgb_is_found` and
  `get_diag_check_says_when_the_service_does_not_answer`. No other check reads the state of
  canvas-rgb's own service from Windows alone.
- [#1205](https://github.com/iAmChumby/canvas-rgb/issues/1205): a write was checked against the device's
  memory and not its storage. The 8BitDo Ultimate 2 answers a profile read from RAM, so a profile committed
  to the other mode's flash store read back byte for byte, was reported as saved, and was gone after a
  restart. Fixed in two parts. Part 1 stopped writes while the pad's image said DInput (`check_mode` in
  `crates/canvas-adapters/src/eightbitdo_ultimate2/mod.rs`) and added the restart wording. Part 2 sends the
  platform select (`0x14`) with the image's mode, requires a positive reply, writes the chunks, reads the
  mode again, sends `0x14` with that confirmed mode and requires its reply, then commits at once, so a
  restart in the same mode also cannot write the other store. In XInput mode a missing reply after three
  tries is allowed because the target starts at XInput and whether the 2.4G receiver forwards `0x14` is
  UNKNOWN; a wrong or negative reply refuses, and DInput refuses a missing reply. Writes work in both modes
  into their own stores. The fake pad has both stores, a memory image, a commit target that starts at XInput
  and changes only with `0x14`, a profile button and a power cycle that reloads memory from the store. The
  adapter remembers the mode and the images before and after the last commit (active-slot bytes left out),
  and says "The controller did not keep the last change." only when a new connection in the same mode shows
  the image from before the commit and not the committed one; the note lasts until the app restarts, stands
  beside a blank pad's no-profile reason, and a ring write does not clear it. Tests:
  `crates/canvas-adapters/src/eightbitdo_ultimate2/dinput_tests.rs` (each mode's save, power-cycle and
  untouched other store; same-mode and other-mode restarts; silent/wrong/negative `0x14`; unknown mode;
  profile button before and after a save; switch flipped and back; another app's edit; a second pad; a real
  loss; a ring write after a loss) and `crates/canvas-daemon/tests/peripherals.rs`. Proven on the fake pad
  only; whether a real pad keeps it is UNKNOWN. **The rule:** a read-back proves what it reads from. Say
  "saved" only for what was read from storage, or say how to check it.
