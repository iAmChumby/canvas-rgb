# `cause:wiring`: a control built but never connected to the frame

An effect declares a property, the editor draws a control for it, and no code reads it: the value
is stored and never reaches the picture. The control looks alive and the setting does nothing.
Every effect reads its own props in `init`, so nothing notices a declared control that nothing
uses.

- [#383](https://github.com/iAmChumby/canvas-rgb/issues/383): Rain's Trail Length resized a
  `trail` buffer in `init` and `update` never read it; every streak came from a fixed 0.88 fade
  (`crates/canvas-effects/src/rain.rs`). The control now sets how long a drop's light lingers:
  the per-frame fade is derived from it (`per_frame_fade`), and the default (14) on the 1/30 s
  frame gives exactly the old 0.88 at every Speed, so a saved scene or preset keeps its picture
  at 30 frames a second (checked against a frame fingerprint recorded from the old code,
  `the_default_trail_length_keeps_the_old_frames`). The unused buffer is gone.
- **Class fix:** done (#383). One test over every built-in effect
  (`crates/canvas-effects/src/lib.rs`, `every_numeric_or_choice_control_changes_the_frame`)
  renders each effect at the two ends of every numeric, angle and choice control with the same
  seed, keeps one fingerprint per frame, and fails naming the effect and the control when the
  frames are identical. The capture effects get the crate's own input, and the screen changes
  color and the spectrum falls partway through so Smoothing, Decay and Peak Decay have something
  to act on. It drives 31 controls over the 12 effects and found no other dead control; on the
  pre-#383 code it fails only on Rain's Trail Length. The exception list (`KNOWN_DEAD`) is empty,
  and the test fails on an entry that names no control. A color control has no two ends and no
  built-in has a bool control, so neither is driven; a control added later is covered without
  editing the test.

**A second mechanism, same cause: a log line wired to the target of the module it moved into.**

A line that lived in the `canvas-rgbd` binary logs under the target `canvas_rgbd`, and a
`RUST_LOG=canvas_rgbd=...` filter selects lines by that name. Move the same line into the
`canvas_daemon` library and it is wired to `canvas_daemon::<module>` instead, which that filter
does not select. Nothing errors: the line is still written, to a name the owner's filter never
matches, so a narrowed log silently loses it.

- [#87](https://github.com/iAmChumby/canvas-rgb/issues/87): the frame-write warning moved from the
  binary into `crates/canvas-daemon/src/writer.rs` and became `canvas_daemon::writer`. The default
  filter (`canvas_daemon=info,canvas_rgbd=info,warn`) still passed it, so only a narrowed
  `RUST_LOG` lost it.
- [#446](https://github.com/iAmChumby/canvas-rgb/issues/446): five more lines moved the same way,
  three into `crates/canvas-daemon/src/device_sync.rs` (`78eeb8bb`) and two into
  `crates/canvas-daemon/src/scenes.rs` (`9104caa8`). The issue counted one line in `scenes.rs`;
  the history has two (`the active scene was restored` and the missing user effect file).
- **Class fix:** done (#446). The target is one constant, `logging::LOG_TARGET`
  (`crates/canvas-daemon/src/logging.rs`), which the default filter names and every moved line
  passes as `target:`. One test over the crate,
  `every_line_that_came_from_the_binary_keeps_the_daemon_target`, lists each line that moved with
  the commit that moved it, finds its `tracing::` call in the source, and fails with `file:line`
  when the call has no `target: LOG_TARGET`. The frame-write warning, which a test can drive, is
  checked through `test_logs::captured` (`writer.rs`,
  `the_frame_write_warning_keeps_the_daemon_target`: the line reads `WARN canvas_rgbd:`).
  `the_daemon_log_target_is_spelled_once` fails when the string is written out in any file but
  `logging.rs`.
- **Sibling search (#446):** every log line in the `canvas_daemon` library was compared with the
  binary's history (`git log -S` on `crates/canvas-daemon/src/main.rs`); the six above are the
  complete set. Lines the library gained after the move, and the binaries' own lines, keep their
  module target on purpose.
- **How to check a new log line:** a line that lived in the `canvas-rgbd` binary sets
  `target: crate::logging::LOG_TARGET`; `cargo test -p canvas-daemon` fails when a known moved
  line logs without it.

**A third mechanism, same cause: one rule written twice, so a mark and the lights disagree.**

The editor shows a pattern's fit beside a group (`groupFit`/`lightFits` in
`app/web/src/lib/patternFit.ts`), and the daemon shows its own in the group's list
(`member_fits` in `crates/canvas-daemon/src/scenes.rs`). The second copy is wired to the
editor's own reading of `GET /lights`, and a scene save or a scene edit carries the copy's
answer onward, so a one-sided change makes the mark contradict the picture with no error
anywhere.

- [#504](https://github.com/iAmChumby/canvas-rgb/issues/504): the demo fitted each light on its
  own where the daemon fitted the whole run, so it said "Fits" where the lights were Stretched;
  the editor dropped a listed-but-unplugged light from the run and did not apply the 4096-LED
  cap; and a `canvas-rgb scenes edit` rebuilt every group without its `sequence`, so a One ring
  group came back as Each light.
- **Class fix:** done (#504, #510, #516, and this). One function instead of a copy where the
  rule can be shared: `canvas_core::arrangement::light_led_count` is what the engine plans,
  what `member_fits` fits, and what `view` in `crates/canvas-daemon/src/api/lights.rs` answers
  to the editor. Where a copy stays (the editor's `fitKind`/`runFit`, the demo's), it is pinned
  by generated vectors: `app/web/src/lib/__tests__/patternFit.vectors.json` is printed by
  `crates/canvas-daemon/examples/pattern_fit_vectors.rs` and written by
  `tools/pattern-fit-vectors.ps1`, the editor's test runs its own rules over every row, and
  `crates/canvas-daemon/tests/pattern_fit_vectors.rs` fails when the file is no longer what the
  Rust rules make. A row carries the group's members with their stored slice, their zone and
  the LED count the API answers, so the slice rule, the 4096 cap, a disconnected light and a
  light with no LEDs each move a verdict.
- **How to check a new fit rule:** write it once (in `light_led_count` or `fit_kind`), then add
  a row per branch to the printer and run the script; a copy on the editor's side fails the
  editor's test until it follows.

**A fourth mechanism, same cause: a guard wired to a fixed value while the thing it guards is built from another.**

- [#633](https://github.com/iAmChumby/canvas-rgb/issues/633): the tray built its API client from
  `consts::api_base_url()`, which honors `CANVAS_RGB_TEST_API_PORT` in a debug build, while
  `canvas_client::token::read_token` verified the listener on the fixed `consts::API_PORT`. A
  debug run with the test port set checked 9430 and then sent the token to the test port's holder.
  Fixed: `read_token_for_base(base)` is the only token read, it runs `peer::check_base` on the
  base it is given, and the tray's client passes its own base. `get_api_config` builds the base
  and reads the token from one value, and the tray's status poll checks the same `client.base()`.
  Tests: `the_token_check_verifies_the_port_the_client_talks_to` (tray; red on the fixed-port
  check, green after) and `the_owner_check_verifies_the_base_the_client_talks_to`
  (`crates/canvas-client/src/token.rs`; the default base and a test-port base). **The rule:** a
  check that gates a second value takes that value from its one producer, never a constant beside it.
- [#952](https://github.com/iAmChumby/canvas-rgb/issues/952): the daemon bound its API and its
  OpenRGB client to the ports named in `config.toml`, while every client, the Host guard and the
  service used the fixed ports, so changing the file cut the app off from itself. Fixed: the port
  keys of `ConfigFile` are never read; the daemon uses `consts::api_port()` and
  `consts::OPENRGB_PORT` (a debug test takes its ports from `CANVAS_RGB_TEST_API_PORT` and
  `CANVAS_RGB_FAKE_OPENRGB_PORT`), a file with other ports loads with one log line, and a save
  writes the fixed ones, which an older version needs in the file. Tests:
  `a_config_with_other_ports_loads_logs_once_and_saves_the_fixed_ones` in
  `crates/canvas-daemon/src/storage.rs`. **The rule:** a value every other part reads from a
  constant is not a setting; do not store a second copy of it where a hand edit can change it.

**A fifth mechanism, same cause: a document filled from a source that does not hold the values.**

- [#835](https://github.com/iAmChumby/canvas-rgb/issues/835): the config export built the fan config from
  the fan status, which lists the profiles by name only, and matched header ids against profile names. Every
  profile was exported empty. The export now asks the service for the config it holds
  (`base_fans_config` in `crates/canvas-daemon/src/api/fans.rs`), the read every whole-config write
  already used, and refuses when the service cannot give it.
  `the_export_carries_the_fan_config_the_service_holds` compares the whole document, so a field added
  later is covered.
- **Sibling search (#835):** nothing else in the daemon turns a status into a config file; the function that
  did is gone.

**A sixth mechanism, same cause: a sink stored and never submitted to.**

- [#837](https://github.com/iAmChumby/canvas-rgb/issues/837): `set_preview` stored its sink in the
  engine state and nothing ever submitted to it (`crates/canvas-core/src/engine.rs`). The old render
  loop submitted to it; the switch to scenes (#310) removed that code, and no code path replaced it.
  `GET /preview` opened and sent no picture, with or without `?stack=1`, so the stack builder's live
  preview and the Effects page's live picture of a playing effect stayed blank, while the group
  preview (`/preview/group`, #378) worked through its own sink. A probe on the real engine counted
  0 main-preview pictures against 13 group pictures over 60 rendered frames.
- **Fix:** the main preview is a second tap of the same kind as the group preview, resolved under
  the lock before a frame's effects leave their slots: the first group in scene order that plays
  something (an effect or a stack; not an Off group, not a failed one). The stack preview's engine
  has one group, so it gets the stack. Both taps share the one rendering and the one rate cap in
  `SceneRunner` (`tap_picture`, `tap_due`), each keeps its own rate state and its own delivery
  guard, and a group that drew black (its effect panicked this frame) gets no main picture. Tests
  on the real engine (`crates/canvas-core/src/tests.rs`, `the_main_preview_*`): the sink gets
  pictures (red on the unfixed code: 0 pictures in 20 s), the first playing group's picture, an
  Off or panicked first group skipped, both previews at once on the same and on different groups,
  and a scene switch; plus the stack preview's engine in `crates/canvas-daemon/src/preview.rs`.
- **Sibling search (#837):** every other `set_*` sink or source on the engine, and what reads
  what it stores. `set_fps`, `set_power`, `set_brightness`, `set_warmth` and `set_white_balance`
  are read every frame by the loop and the frame parameters; `add_sink`/`remove_sink` and
  `write_solid` submit device frames; `set_input_source` reaches `read_captures`; `set_scene`
  replaces the running scene; `set_group_effect` installs into its slot; `set_group_props` lands
  in `pending_props` and is applied by `init` in the group's next frame; `set_group_brightness`
  is the factor the LEDs and the picture get; `set_light_preview` gates the light frame;
  `set_group_preview` resolves to the group tap. `set_preview` was the only one whose stored
  value nothing read.
- **How to check a new sink:** drive the real engine with it set and count what it receives; a
  sink that is stored, logged and counted in stats can still be wired to nothing.

**A seventh mechanism, same cause: a request field parsed and never read.**

- [#845](https://github.com/iAmChumby/canvas-rgb/issues/845): `PATCH /lights/{id}` parsed `kind` and
  `patch_light` (`crates/canvas-daemon/src/api/lights.rs`) never read it. The Devices page's Fan, Strip
  and Other sent it, got a 200 with the light unchanged, and the choice sprang back. The editor's own
  test checked what was sent; no test checked what the daemon did with it.
- **Fix:** the kind is saved and sets the arrangement, unless the patch names one.
  `a_kind_is_saved_with_its_shape_and_a_named_arrangement_wins` goes through the real router. The
  handler takes the patch apart field by field (`let LightPatch { .. all fields .. } = patch;`), so a
  field that is added and not used is a compiler warning, and CI refuses warnings.
- **Sibling search (#845):** every field of every request body and query was looked up in the handler
  that takes it. `kind` was the only one parsed and never read. The editor's demo backend
  (`app/web/src/lib/demo.ts`) ignored it too, and now does what the daemon does. A `?device=` query for
  the readback was written and never wired to its route; nothing sent it, so it is gone.
  `Settings.boot_color` was saved and never sent to the service that uses it: fixed as the eighth
  mechanism, below ([#847](https://github.com/iAmChumby/canvas-rgb/issues/847)).
- **The rule:** a new patch handler takes its request apart by name, with no `..`.

**An eighth mechanism, same cause: one choice stored in two places, written to only one.**

The daemon's `Settings.boot_color` and the service's `FansFile.boot_color` are two stores of one
choice. The editor writes the daemon's; the service paints from its own before anyone signs in.
Nothing carried the value across: the save answered 200 and the settings page showed the color,
while the lights at boot stayed black. A `SetBootColor` request existed for this but only tests
sent it, and it cannot express "none", so Clear had no path at all.

- [#847](https://github.com/iAmChumby/canvas-rgb/issues/847): one sync function
  (`sync_boot_color` in `crates/canvas-daemon/src/api/fans.rs`) reconciles the two stores. Under
  the `fans_last` lock it reads the config the service holds (`base_fans_config`, as every
  whole-config write does) and, only when the boot color differs, sends the whole config back
  with just that field changed — clearing included — then updates the daemon's copy as the other
  whole-config writes do. It runs on its own task after a settings save that changed
  `boot_color`, after a config import, and after every answered `Hello`
  (`crates/canvas-daemon/src/pipe_client.rs`, `apply_hello`), so a service that was down catches
  up on the next connection. It is best effort by construction: a down, slow or refusing service
  never fails or slows the save that triggered it, the setting stays saved in the daemon, and the
  store's lock is never held across a pipe exchange. No other field changes, and a concurrent fan
  write cannot be lost: the sync holds the same lock the other whole-config writes hold.
  Regression tests on the fake fan service (`issue847_*` in
  `crates/canvas-daemon/tests/api.rs`): set, change and clear; an unchanged color sends nothing;
  a color saved while the service is down, or already saved at start, reaches it on the next
  connection; an imported setting wins over the bundle's fans copy; a slow service does not delay
  the settings answer; a fan write inside the sync's window survives it.
- **Sibling search (#847):** every field of `Settings`
  (`crates/canvas-proto/src/config.rs`) was checked for a second store another process reads.
  `fps`, `brightness`, `warmth` and `power` are applied to the engine in `put_settings`;
  `black_on_lock` is read by the daemon's own lock watcher (`crates/canvas-daemon/src/power.rs`);
  `on_quit` is read from the store at quit (`crates/canvas-daemon/src/main.rs`); `rev` is the
  daemon's own counter. `boot_color` was the only field with a counterpart in the service's
  config, and the only one nothing wrote to it. The service-native fields (`floor_percent`,
  profiles, hot limits) are already written whole-config from the service's own base (#295).
- [#864](https://github.com/iAmChumby/canvas-rgb/issues/864): a config import built `config.toml`
  from the defaults and copied back two fields by name, so each field added later was reset by
  every import: the welcome screen came back and the first-run setup ran again. The import now
  starts from this machine's config and replaces the settings, the one part a bundle carries
  (`crates/canvas-daemon/src/storage.rs`, `import_bundle_with_saved`). Its test names every field
  of `ConfigFile`, so a new field does not compile until someone gives it a value there.
  Sibling search: the import writes the other files whole from the bundle, and `fans.last.toml` is
  put back to what the service holds (#862).
- **How to check a new setting:** if another process holds a copy of the value, the save is only
  half the wiring. Name the writer of the second store, call it from the save, the import and
  the (re)connection, and prove it with a fake that holds its own copy: set it, change it, clear
  it, and take the fake down during the save.

**A ninth mechanism, same cause: status events decoded and then dropped on the floor.**

- [#937](https://github.com/iAmChumby/canvas-rgb/issues/937): the X6 adapter decoded the
  mouse's battery and DPI-button status events and announced them as `PeripheralEvent::Notice`
  values nothing consumed, with the battery level forced to `None` even when the report
  carried one above 10. The mouse's battery never reached `PeripheralInfo.battery`, and its
  charging state never reached the page, while the controller's battery did. The adapter now
  carries the battery in its `Battery` events and answers the hub's passive battery read from
  the last report, exactly as the controller does. The level shows only once the mouse reports
  it as a percent (a byte above 10 capped at 100, or 100 from the fully-charged state until the
  next report); an ambiguous byte (10 or below, unit unknown) clears the level, so an old level
  is never shown as current, while the charging state is kept and the page shows "Charging"
  with no number. A DPI press seen on that read puts the reported stage into the kept values
  for display, bumps `settings_rev` so an open page reloads that device's detail, and marks
  the cached DPI frame stale so a write still re-reads the DPI report first. Tests:
  `a_mouse_that_never_reported_a_battery_shows_none_not_zero`,
  `a_fully_charged_mouse_reports_the_full_level`,
  `an_ambiguous_byte_after_a_known_level_makes_the_level_unknown`,
  `a_dpi_press_seen_while_asking_the_battery_marks_the_stage_stale` (adapter) and
  `the_list_shows_the_fake_mouses_battery`,
  `a_dpi_press_moves_the_kept_stage_and_bumps_the_rev_once`,
  `a_charging_report_with_no_level_is_served_without_a_number` (daemon).
- **Sibling search (#937):** every `PeripheralEvent::Notice` producer in the adapters was
  looked up. The controller's paddle and XInput notices, like the mouse's DPI notice, still
  have no consumer; only the mouse's battery notices became a `Battery` level, because the
  list already has the field for it. No other adapter drops a battery level:
  `eightbitdo_ultimate2` puts its byte in `Battery { level: Some(..) }` at the decode.

The same shape with a guard instead of a control: the piece exists and a screen never connects it.

- [#473](https://github.com/iAmChumby/canvas-rgb/issues/473), flow F8: Displays and Peripherals held
  edits until Save and never registered the leave guard the editors use, so a rail link, the command
  palette or Back dropped them without asking, and closing the window did not warn. Fix: both use
  `app/web/src/lib/useUnsavedPage.tsx`, which is the editors' `useLeaveGuard`, `LeavePrompt` and focus
  trap for a whole page. **Class fix:** `app/web/src/test/leaveGuard.test.ts` reads every screen and
  fails on one that keeps a draft or a dirty flag and calls no guard, unless it is listed there with
  the reason. It sees the names `dirty`, `setDraft`, `setStagedBy` and `setDirty` only. Left: chain
  setup still drops its answers on Back and the command palette (its answers cannot be saved partway,
  so the prompt's Save has nothing to do there).

**A ninth mechanism, same cause: one comparison written twice, so a name finds its thing in one
route and not in another.**

Creating a preset refused a second name that differed only in ASCII case, and activating one
matched ignoring case, but renaming and deleting compared exactly. A preset saved as `Night`
was answered `no preset named night` on rename: every route compared the name its own way, so
the routes disagreed about which preset the name meant.

- [#946](https://github.com/iAmChumby/canvas-rgb/issues/946): one lookup
  (`preset_named` and `preset_index` in `crates/canvas-daemon/src/api/effects.rs`) now serves
  the clash check, activation, rename and delete. The comparison stays ASCII-only, as create
  and activate already were, so a saved file whose name differs from another only in a
  non-ASCII letter still lists and opens. Test:
  `a_preset_can_be_renamed_and_deleted_under_a_different_case` drives awkward names (a space,
  capitals, accents, Japanese, `#`, `%`, `?`) through create, rename and delete.
  **Sibling search:** fan profiles compare exactly on create as well as on lookup
  (`crates/canvas-svc/src/fans.rs`, `put_profile`), so they have no create-versus-lookup
  mismatch; every other name lookup in `crates/canvas-daemon/src/api` already ignored case.
- [#946](https://github.com/iAmChumby/canvas-rgb/issues/946) (A-211): the daemon minted scene
  ids its own slug kept outside ASCII (`Café lights` → `café-lights`, `日本` → itself), but a
  run's safety copy demanded the id be a run id (ASCII only), so `scenes edit` and `scenes
  delete` under `--run` refused exactly the scenes the daemon had named. The copy's file name
  now works for every id: plain lower-case run ids keep the released `<id>.rev<rev>.json`, and
  any other id gets `<hash>.<stem>.rev<rev>.json` (`scene_copy_path` in
  `crates/canvas-daemon/src/agent_run.rs`), unique per id and never a device name. Tests:
  `a_scene_copy_name_works_for_the_ids_the_daemon_mints` and
  `a_run_edits_a_scene_whose_id_has_letters_outside_ascii`. **The rule:** a name minted
  elsewhere must be usable everywhere it is needed; where a place needs its own naming rule,
  translate the name there, never refuse it.
- **The rule:** a name comparison that decides whether two names are the same thing is one
  function, used by the create route, the lookup routes and the rename and delete routes.
  When a route compares a name exactly, check that the route that creates the thing does too.

**A tenth mechanism, same cause: a whole-document save that skips the checks the single-item
routes make.**

`PUT /api/v1/effects/{id}` (`effects edit`) replaced an effect's saved values and presets
verbatim, so a script could store more than the preset limit, two names differing only in
case, an over-long or control-carrying name, a name a built-in preset already has, and values
the schema would never keep, while every sibling route refused each of those.

- [#912](https://github.com/iAmChumby/canvas-rgb/issues/912): `put_effect` in
  `crates/canvas-daemon/src/api/effects.rs` now runs the preset and defaults routes' own
  helpers (`clean_preset_name`, `check_preset_caps`, `fit_props_to_schema`, the `clash`
  comparison through `preset_named`, and the per-effect count) and refuses patterns and
  stacks as the defaults route does. Entries a saved file already holds keep their standing:
  an unchanged entry passes as it is, a changed preset entry keeps a stored name's standing
  but is checked for caps and fitting, a case group is refused only when the request holds
  more of an exact name than the file does (or a new name takes a built-in's), and the
  starting values are split into entries equal to what `GET` prints now, which pass as they
  are caps and all, and entries that differ, which take the defaults route's caps and
  fitting counted on their own. A saved starting value the schema no longer knows therefore
  stays saved while a request leaves it unchanged, and a document `effects show --json`
  prints can always be saved back. Tests:
  `effects_edit_refuses_names_and_values_the_preset_route_refuses`,
  `effects_edit_refuses_case_clashes_and_too_many_presets`,
  `effects_edit_fits_values_and_caps_starting_values`,
  `effects_edit_refuses_patterns_and_stacks`,
  `effects_edit_keeps_saved_rule_breaking_presets_editable`,
  `effects_edit_deleting_one_case_variant_while_editing_another`,
  `effects_edit_round_trips_a_document_with_65_properties`,
  `effects_edit_round_trips_a_default_over_the_byte_cap`,
  `effects_edit_keeps_a_saved_value_the_schema_no_longer_knows` and
  `effects_edit_still_refuses_65_hand_added_properties` in
  `crates/canvas-daemon/tests/api.rs` drive each refusal through the route and compare the
  status and sentence with the preset or defaults route.
- **The rule:** a route that writes a list whole runs the same checks as the route that adds
  one item to it, and a refusal changes nothing. When saved data already breaks a rule,
  refuse only what the request adds or changes — counted each way in the request's own
  terms (more of an exact name than the file holds; caps tallied over differing entries
  only) — so the saved data stays editable.

## A test that CI never runs on the change that breaks it (#689, #693)

The same mistake in CI's wiring: a job's tests read a file that the job's path filter does not
name, or a test file that no job runs, so the pull request is green and main goes red.

- [#689](https://github.com/iAmChumby/canvas-rgb/issues/689): the installer's test read a file
  that had moved, and a Rust-only pull request never ran the `installer` job.
- [#693](https://github.com/iAmChumby/canvas-rgb/issues/693): the editor, Rust, release, installer
  and version filters each left out files their tests read, and only one of the site's test files
  (and later a second) ran in CI.
- **Class fix:** `tools/tests/ci-path-filters.test.mjs` runs on every pull request and fails when a
  path named in a job's test files is outside that job's filter in `.github/workflows/ci.yml`. It
  reads strings only: a folder walk or a built path has to be added to its `ALSO_READS` table by
  hand. The `site` job runs `npm test` in `site/`, which takes every `site/tests/*.test.mjs`.
- **#954:** `about.toml`, `about.hbs`, `tools/fix-rust-notice-holders.mjs`,
  `tools/generate-credits.mjs`, `tools/rust-copyright.json` and `docs/thanks.md` are consumed by
  the `editor` job's "Generate third-party notices" step, and `tools/font-check.mjs` and
  `tools/overflow-check.mjs` run in `editor-layout`, but none of the six notice inputs were in the
  `editor` filter and the two scripts were missing from `TESTS.editor`. All six are now in the
  filter and in `ALSO_READS`, and both check scripts are in `TESTS.editor`. In the same issue,
  `tools/overflow-check.mjs` printed unmeasured portals as `UNKNOWN` and still exited 0,
  `tools/rail-check.mjs` did not fail when `checks === 0`, and
  `tools/ui-capture/capture-react.mjs` accepted empty/unmatched view or viewport lists, silently
  skipped an unmatched `UI_CAPTURE_SCROLL_TO` selector, and did not compare saved PNGs against
  the requested matrix. All three now fail non-zero and name what was missing or unmatched
  (`tools/tests/overflow-check.test.mjs`, `tools/tests/capture-react.test.mjs`).

