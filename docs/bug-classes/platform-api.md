# `cause:platform-api`: a Windows API called the wrong way

The call compiles and returns an error code, or no data, at run time. The fakes do not exercise these
APIs, so the tests pass.

- [#1](https://github.com/iAmChumby/canvas-rgb/issues/1): Audio Spectrum and Screen Ambience turned
  every light off. The WASAPI loopback client got an 18-byte copy of the mix format, which dropped the
  `WAVEFORMATEXTENSIBLE` extension (`crates/canvas-daemon/src/capture/audio.rs`). `D3D11CreateDevice`
  used the wrong driver type with an adapter (`crates/canvas-daemon/src/capture/screen.rs`). Both are
  fixed in 0.1.0; the issue stays open until they are confirmed on real lights.
- [#5](https://github.com/iAmChumby/canvas-rgb/issues/5): after a wake, the RAM shows its own rainbow.
  The daemon's message-only window never received `WM_POWERBROADCAST` (no suspend or resume in the log
  across two sleeps), and the registration results were discarded (`let _ =` in
  `crates/canvas-daemon/src/power.rs`). Fixed: sleep, wake and display state register with
  `DEVICE_NOTIFY_CALLBACK` (no window), every `Register*Notification` result is logged and the first
  notification is logged. Microsoft documents that a message-only window "does not receive broadcast
  messages" (Window Features, Message-Only Windows); that is the likely cause but is UNKNOWN until one
  real sleep logs `reason="suspend"` and `reason="resume"` (the first-notification line alone also fires for display-state changes, so it settles nothing). The display-state notifications were never
  handled before; they are registered and logged now, and acting on them is a follow-up. See also `cause:sleep-state`.
- [#641](https://github.com/iAmChumby/canvas-rgb/issues/641): the editor window let WebView2's own
  browser behavior show through. A right-click on a link offered the browser's menu ("Open link
  in new window", "Save link as", "Copy link"), "Open link in new window", Ctrl/Shift/middle-click,
  `target="_blank"` and `window.open` opened a bare WebView2 window, a plain click on an outside
  link navigated the editor away, links and images could be dragged out, and the browser's keys
  and Ctrl+wheel still reloaded, printed, found and zoomed. `app/src-tauri/src/editor.rs` built the
  window with no policy. Fixed at the window and at the page: `editor::window_action` is the one
  rule — the editor's own origin (`http(s)://tauri.localhost`, `tauri://localhost`) stays, any
  other http/https address goes to the default browser through the opener plugin, and every other
  scheme (`file:`, `javascript:`, `data:`, `mailto:`, `about:`, …) is refused. The builder wires it
  to `on_navigation` and to `on_new_window`, which always answers `NewWindowResponse::Deny`; it
  turns zoom hotkeys off and keeps devtools off in release builds, and `harden_webview` turns the
  WebView2 status bar and zoom control off through the controller's own settings.
  `app/web/src/lib/browserGuard.ts`, installed once by the shell in the Tauri host only, refuses
  the context menu everywhere except text fields (so Cut/Copy/Paste stays native), refuses link
  and image drags, and refuses F5, Ctrl+R, Ctrl+Shift+R, Ctrl+P, Ctrl+F, Ctrl+G, Ctrl+U, Ctrl+S,
  Ctrl+wheel, Ctrl+plus/minus/0 and Alt+Left/Right without taking the editor's own keys.
  Tests: `editor::tests` in `app/src-tauri/src/editor.rs` (own origin, an outside page, every
  refused scheme, a spoofed host, a source scan that fails when the builder stops wiring the
  policy, and a window built on the mock runtime) and
  `app/web/src/lib/__tests__/browserGuard.test.ts`. #697 turned the webview's own
  `AreBrowserAcceleratorKeysEnabled` switch off in release builds through
  `ICoreWebView2Settings3` (the direct `webview2-com` dependency is pinned to the version wry
  resolves), so the browser keys do nothing even before the page guard is listening; the page
  guard stays as the second layer. The switch also turns off F12 and Ctrl+Shift+C, so it is
  applied only when `debug_assertions` is off, and a debug build keeps its devtools door.
  Whether the switch covers the first page load, and whether the page still receives a
  `keydown` for a key the switch turns off, are UNKNOWN until one real press in the window.
- [#931](https://github.com/iAmChumby/canvas-rgb/issues/931) (A-296): the editor window left
  WebView2's general autofill at its default (on), so typing in a name or search field could
  bring up the browser's own list of earlier entries. Fixed by turning it off where the window
  policy is wired (`.general_autofill_enabled(false)` in `with_editor_policy`,
  `app/src-tauri/src/editor.rs`, guarded by the same source-scan test as the #641 policy). The
  pinned tauri 2.12.5 / wry 0.57.1 exposes the switch and, on Windows, forwards it to WebView2's
  `SetIsGeneralAutofillEnabled`; wry documents that WebView2's "Suggestions" may not honor
  `autocomplete="off"`, which is why the window switch is the layer that counts. It does not
  affect password or credit-card autofill (the editor has no such fields). Whether WebView2
  actually showed suggestions in these fields, and whether the switch covers the first page
  load, are UNKNOWN until tested in the installed app: type a name, save it, reopen the field
  and type the first letter.
- [#659](https://github.com/iAmChumby/canvas-rgb/issues/659): the service opened `PawnIOLib.dll`
  with `Library::new`, which applies the default load flags, so the DLL's own dependencies
  resolved through the standard search order (the program folder, System32, then PATH) in a
  LocalSystem process. Fixed: every service DLL load goes through one of two seams that own its
  flags. `crates/canvas-svc/src/nvml_load.rs` loads `nvml.dll` from System32 only;
  `crates/canvas-svc/src/pawnio_load.rs` loads `PawnIOLib.dll` from its admin-owned folder with
  `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32` and refuses a relative
  folder before any load. `crates/canvas-svc/tests/nvml_source.rs` fails with `file:line` on
  any library load in `crates/canvas-svc/src` outside the two seams, whatever DLL it names, and
  keeps the workspace-wide NVML rule. Tests: the flag pair and the relative-folder refusal in
  `pawnio_load.rs`, and the scan's own fixtures. UNKNOWN until the first hardware session:
  whether the installed `PawnIOLib.dll` has a dependency outside its folder and System32; the
  fix holds whichever way that answers.
- [#853](https://github.com/iAmChumby/canvas-rgb/issues/853): replacing an imported effect failed
  with "Access is denied" (os error 5) about one time in forty, for good. A new effect file was made
  by hard-linking a temp file to its final name and deleting the temp name
  (`write_atomic_new`, `crates/canvas-daemon/src/user_effects.rs`). Windows refused a replace of 81 in
  3,413 files made that way and 0 in 6,617 made by a rename. Fixed: the file is moved with
  `MoveFileExW` and no replace flag, which still fails when the name is taken. Test:
  `a_new_file_can_be_replaced_every_time`. **Sibling search:** no other product code makes a hard
  link; every other save is a rename.
- [#878](https://github.com/iAmChumby/canvas-rgb/issues/878): the audio source list named every
  device by its raw id. The property key was typed by hand with a wrong id
  (`crates/canvas-daemon/src/capture/audio.rs`), so both name lookups came back empty. #875 was
  the same mistake with the two display-state ids in `crates/canvas-daemon/src/power.rs`. A wrong
  id compiles and finds nothing. Fixed: the `windows` crate's constants, and a name must be
  non-empty text. A saved raw id in `name_hint` is replaced when the device is next listed.
  **Class fix:** take a Windows id from the `windows` crate, never type it.
  `crates/canvas-svc/tests/guid_source.rs` fails on a hand-typed GUID outside its allow list. A
  constant that must be typed gets a test comparing it with the crate's.
- **Class fix for discarded results:** still due. Each capture path logs a WARN when it fails to start
  (`crates/canvas-daemon/src/capture/mod.rs`), but a capture that starts and then gets no data stays
  silent, and a failed power registration leaves no trace. Candidate: no Windows API result is
  discarded with `let _ =`; every one is logged, and every subscription logs its first event.
- [#889](https://github.com/iAmChumby/canvas-rgb/issues/889): closing the installed app's window threw
  unsaved work away. The only guard was the page's `beforeunload`, which a destroyed WebView2 does not
  run (Microsoft's `ICoreWebView2Controller::Close` documentation), and the shell let the close go on.
  Fixed: the shell holds the close (`prevent_close`, `app/src-tauri/src/close.rs`) and asks the page,
  which answers through the one navigation guard (`app/web/src/lib/windowClose.ts`). A destroy runs no `pagehide`
  either, so the page runs those handlers itself before it lets go (an open ARGB setup is ended). No answer within
  2 s closes the window, so a dead page never traps the person. Tray Quit asks the same way, and the
  update banner asks before it starts the installer. Windows sign-out and shutdown are not held: tao
  0.37.2 exits on `WM_ENDSESSION`. The installer and uninstaller end the tray with `Stop-Process`, so
  an edit made while an update installs is still lost. Every leave question has a way out with the daemon down
  (`windowCloseDaemonDown.test.tsx`). Rule: a page event is no guard for a window the
  shell destroys; hold the close in the shell.
- [#946](https://github.com/iAmChumby/canvas-rgb/issues/946): first-run setup read SignalRGB's
  LED counts from values named `0` to `63` under each device key, and read whatever type a
  value held as UTF-16 text (`find_in_registry` in `crates/canvas-daemon/src/first_run.rs`).
  The installed SignalRGB names its device values descriptively, so the named values were
  never read, and a binary value's bytes were scanned as if they were text. Fixed: values are
  enumerated by position with `RegEnumValueW`, and only `REG_SZ`, `REG_EXPAND_SZ` and
  `REG_MULTI_SZ` are decoded and scanned. Test:
  `registry_counts_come_from_named_string_values_only` — a temporary key under
  `HKCU\Software\Classes\canvas-rgb-test-…`, deleted by the test, holds a named string value
  and a binary value whose bytes would give a count of 999 if read as text. The same issue
  fixed the log reader beside it: one byte that is not valid UTF-8 dropped the whole log, so
  the log is now decoded lossily and the valid lines still count
  (`a_log_with_one_bad_byte_still_gives_its_counts`). Rule: enumerate a key's values by
  position unless the owner documents names, and check a value's type before decoding it as
  text.
- [#924](https://github.com/iAmChumby/canvas-rgb/issues/924): the service reached the fan chip with
  several port accesses and no lock, so another monitoring program could select its own register
  between them. Fixed: `canvas-svc/src/isa_lock.rs` takes `Global\Access_ISABUS.HTP.Method` around
  each sequence (`another_program_cannot_get_between_a_select_and_its_data`). Rule: a bus other
  programs use is reached only inside the mutex they share. The CPU temperature reads go to PCI
  space, which those programs guard with `Global\Access_PCI`; that one is not taken yet.
