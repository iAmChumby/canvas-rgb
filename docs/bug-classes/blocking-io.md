# `cause:blocking-io`

## Work that grows with the square of an input the app accepts

A size cap says how much one pass over an input may cost. Code that rescans the whole input
once per element inside it turns that pass into a square, so an input under the cap still
holds the thread that loads it. The work is measured in bytes read, never by the clock.

- [#667](https://github.com/iAmChumby/canvas-rgb/issues/667): the effect HTML scanner lowercased
  the whole file to find one `</title>` or `</script>` tag, once per tag
  (`crates/canvas-html/src/parse.rs`, `read_text_until` and `skip_past_close`). A file of tags at
  the 1 MiB import cap (`EFFECT_IMPORT_MAX_BYTES`) stalls the import past the editor's 60 s
  deadline and holds the daemon's blocking load thread. Fixed: the positions of every `</title`,
  every `</script` and every `>` are collected in one pass over the file at the start of the parse
  (`CloseTags`), and the two reads binary-search that index. The scan position keeps main's exact
  rules (a title does not move it), so the parsed result is unchanged as well as the work. The
  fuzz test (`parse::fuzz::break_every_tag_lowercases_the_whole_file`) counts bytes examined by
  the index and fails when a lookup begins behind an earlier one: 64 empty titles, 10,000 script
  pairs, an unclosed script with 100 KiB behind it, mixed-case tags, 64 titles with one close at
  the end, and 10,000 unclosed titles or scripts each stay within four times the file length.
  `parse::fuzz::the_scanner_matches_main_for_every_input` compares the branch with a copy of
  main's old scanner for the review's three inputs, the whole fuzz corpus, every effect file in
  the repo and the close-tag shapes; `parse::tests::bundled_effects_parse_to_the_same_shape` pins
  the title, property names and script count of every bundled effect.
- **The rule:** a scan collects what every element needs in one pass, or each search starts where
  the last one stopped. A size cap is a budget for one pass, not for one element.
- Sibling search (#667, `crates/canvas-html/src` and `crates/canvas-daemon/src/user_effects.rs`):
  - `parse.rs` `MetaTag::attr` and `tag_name`: a `find` and a `to_ascii_lowercase` over one tag's
    own bytes, with a fixed number of lookups per tag: linear in the tag. Left.
  - `parse.rs` `find_tag_end`, `parse_attrs` and `find_sub` (comments): one scan over one tag or
    one comment, and the outer loop resumes past it: linear in the file. Left.
  - `parse.rs` `read_text_until` and `skip_past_close`: the bug; fixed as above, with the close
    positions indexed once and searched by binary search.
  - `lib.rs` `property_kind`'s per-attribute `to_ascii_lowercase` and `split`: one pass over one
    attribute: linear in the tag. Left.
  - `lib.rs` `thumbnail_recipe`: `properties.iter().find` for each `key=value` pair in the
    thumbnail's `props` attribute was properties × pairs. Fixed here with a map built once
    (the first property of a repeated key wins, as before).
  - `user_effects.rs`: the `to_lowercase` and `find` calls there are one per effect name or one
    per lookup (sorting, reserved names, a file name in a directory listing), not inside the tag
    or property loops: linear in the effect list. Left.

## A slow or blocking call holds up an unrelated path

A route, a task or a background job waits on something outside its own job — the render
thread's lock, a file write, a pipe — and the path that waits for it stops answering. The
call itself is not wrong; what is wrong is that nothing bounds the wait, or that the wait
happens on a thread the rest of the daemon needs.

- [#241](https://github.com/iAmChumby/canvas-rgb/issues/241): the fake daemon stopped
  answering `GET /api/v1/settings` during long GPUI capture runs. The status route asked
  the render engine on a runtime worker (`crates/canvas-daemon/src/state.rs`,
  `App::status`), and the engine's handle is a `std::sync::Mutex` the render thread takes
  as well: a render thread that did not hand the lock over took that worker for good. The
  daemon's runtime has **two** workers (`crates/canvas-daemon/src/main.rs`), so two status
  polls (the editor polls the status every second) took both, and nothing was served while
  the port kept listening. The scenes route asked the engine the same way while it held
  the store's read lock (`crates/canvas-daemon/src/api/scenes.rs`, `response`), and the
  store's lock is a fair one: one writer queued behind that reader stopped every other
  reader, so `/api/v1/settings` timed out too.
  What is measured: an engine that does not answer takes the API down that way. What is
  **not** established: that this is the hang the capture saw — the capture never
  reproduced it on `main` (the report's own UNKNOWN), so the cause of that hang stays
  open and this fix only removes one way the API can stop answering.
  Fixed: the daemon's own watcher threads keep the engine's numbers and its group states
  (one thread each, asking every 250 ms), and the routes read those. The copy says when
  it was filled, and a copy older than three seconds is asked of the engine again, so a
  watcher that stops does not freeze the numbers. The watchers ignore the daemon's quit
  flag: a quit that could not reach the main task puts the flag back to zero
  (`crates/canvas-daemon/src/api/status.rs`), and a watcher that stopped there would
  freeze the numbers for the rest of the daemon's life. A route that has to ask the
  engine itself does it on a thread of its own with a bound (`state.rs`, `EngineGate`),
  and answers with what it already knew; when the engine has never answered, the route
  says so (a 503, "the render engine is not answering") instead of zeros or an empty group
  list, which look like a measurement and like a group that is fine. The store's lock is
  given back before the engine is asked. A write that landed answers with what the
  daemon knows (`api/scenes.rs`, `response_after_write`): a 503 after the write would
  say the write failed when it did not.
  **The bound alone was not enough (the review of 2026-11-16).** The first fix put the
  call on the blocking pool and gave the route a 500 ms timeout. The timeout gives the
  route its answer back; it does not take the thread back, and the call stays inside the
  engine. Ten status requests therefore left ten threads inside the engine, and the
  daemon's thread count grew with the number of requests. One call at a time per kind
  is the bound (`state.rs`, `EngineGate`): a request that arrives while a call is
  outstanding joins that call instead of starting one of its own, and the watchers ask
  the engine through the same gate, so there is one thread inside the engine per kind,
  however many requests arrive. The call runs outside every runtime, so a runtime that
  goes away does not take it with it.
  Regression test: `crates/canvas-daemon/tests/engine_calls.rs` — eleven tests with an
  engine that answers far too late, with the watchers running, with the store's writer
  queued behind a stuck scenes request, and with fifty requests at once against an
  engine that never answers.
- **Class fix:** not yet (one bug). The read paths are fixed; the write paths are the
  siblings below, and they are one-off writes rather than the every-second polls the
  report is about.
  - **Sibling search (not fixed):** every other call the daemon makes into the render
    engine from an async path takes the same lock on a runtime worker:
    `crates/canvas-daemon/src/api/settings.rs` (`set_fps`, `set_brightness`,
    `set_warmth`), `crates/canvas-daemon/src/api/output.rs`
    (`set_brightness`, `set_warmth`, `set_power`, which paints through `paint_solid`),
    `crates/canvas-daemon/src/api/status.rs` (`paint_solid` on quit),
    `crates/canvas-daemon/src/state.rs` (`set_input_source`), and
    `crates/canvas-daemon/src/scenes.rs` (the takeover
    and the pattern paths). A write that reaches one of them waits for the render thread
    the same way; it is one request, not a poll every second. The takeover paths are left
    alone on purpose: a takeover that is not applied leaves the lights on the old effect,
    so a bounded wait there needs its own answer (a refusal the caller can see), not a
    silent skip.
- [#628](https://github.com/iAmChumby/canvas-rgb/issues/628): a pipe exchange nothing bounds.
  The daemon's requests to the fan service (`crates/canvas-daemon/src/pipe_client.rs`,
  `PipeClient::request`) had no time limit, so a service that took the connection and stopped
  answering froze the fan poller, the heartbeat loop and the routes that ask it (config
  export, diagnostics, safe start, update) for the rest of the run. The service's slowest
  ordinary answer is a fan write holding its core lock for `READBACK_SETTLE` (3 s) per
  header; the daemon already gives writers under the fans lock 5 s (#225).
- **Class fix:** done (#628). One bounded exchange is the only way to the pipe:
  `PipeClient::request` applies `pipe_client::EXCHANGE_LIMIT` (10 s), chosen above the 6 s the
  service's own #129 test measures for two stuck headers and above the 5 s fans bound; an
  update install uses `INSTALL_EXCHANGE_LIMIT` (110 s, inside the tray's 120 s route timeout).
  A timeout drops the connection handle, so a late answer cannot be read as the next reply and
  the loops reconnect. Routes go through `pipe_client::send`, which bounds the app's `PipeLink`
  with the same helper; `send_under_fans_lock` keeps its tighter `App::fans_pipe_limit`.
  Tests (`crates/canvas-daemon/tests/pipe_timeouts.rs`, paused clock): a fake named pipe that
  answers `Hello` and then stalls gives `pipe_client::fan_poll` `PipeError::Timeout` at the
  bound and sees the client close the pipe; `POST /api/v1/diag/fail-sensor` answers 503 at the
  bound against a link that never answers; and a source scan fails with `file:line` when daemon
  code calls `pipe_client::exchange_unbounded` outside `PipeClient::request`.
- [#630](https://github.com/iAmChumby/canvas-rgb/issues/630): a WebSocket send nothing bounds.
  `crates/canvas-daemon/src/api/preview.rs` (`run`) sent both the stack and main preview binary
  frames and the 1013 refusal close frame with unbounded `socket.send(...).await` while holding
  `Session` (`stack_subs`, `preview_subs` and the engine's preview sink), whereas `run_lights`
  and `run_group` in the same file already used `send_in_time` (`app.scene.feed.send_timeout()`,
  `LIGHT_FEED_SEND_TIMEOUT`). An editor window that stopped reading held the stack preview sink
  and refused every new stack preview with 1013 ("another stack preview is open; close it
  first"). Fixed: `run` sends frames through `send_in_time` and ends the session when the
  timeout runs out, and the 1013 refusal drops `_session` before sending through `send_in_time`.
  Every `socket.send` in `crates/canvas-daemon/src/api/preview.rs` now goes through
  `send_in_time`; the three `socket.recv()` arms in `tokio::select!` (`run`, `run_lights`,
  `run_group`) are read waits paired with bounded sends and stay unbounded so an idle preview
  stays open. Tests (`crates/canvas-daemon/tests/stacks.rs`, paused clock):
  `a_stack_preview_client_that_never_reads_is_dropped_and_the_next_opens`,
  `a_refused_stack_preview_socket_that_never_reads_does_not_hold_the_session`, and
  `a_plain_preview_client_that_never_reads_is_dropped_and_the_engine_parks`.
- [#636](https://github.com/iAmChumby/canvas-rgb/issues/636): the HTTP router itself had no
  time bound and no concurrency cap, so a handler waiting on something that never answers, or
  a request whose body never finishes, held a connection and a task without end — enough of
  them and the editor showed "Daemon connecting" while the port still listened. Fixed in
  `crates/canvas-daemon/src/api/bounds.rs`, one middleware layered so that it runs inside
  the auth guard (a later `.layer` wraps earlier ones, so the bounds are added before the
  guard: a request the guard refuses never holds a slot, and the bounds' own answers pass
  back through the guard, which adds the CORS headers an allowed origin needs to read them
  — without that, the webview blocks a 503 and the editor's client reports "unreachable"
  and drops the token) and inside the scrub layer (so the two new answers are scrubbed and
  hinted like every other error): every request runs under `REQUEST_TIMEOUT` (60 s, above
  the pipe's 10 s exchange so the user gets the pipe's own error, and above every device and
  editor bound), and at most `MAX_CONCURRENT_REQUESTS` (48) run at once, answered
  `daemon_busy` with `Retry-After: 1` beyond it, never queued — the shape the preview routes
  already answer when both render slots are busy. `GET /status` is outside the cap (it keeps
  the time bound): it is the tray's health check, where any failure says the daemon is
  offline, and the editor reads its 503 as the render engine not answering (the other 503, a
  daemon that is stopping, lasts under two seconds), so a busy daemon must not look like a
  broken engine or a dead one. Dropping the handler future at
  the bound gives back its locks and its slot; work it had already put on a task of its own
  (a chain commit, a readback) keeps running to its own end. The body side of a slow sender
  is covered (axum runs every extractor inside the handler future); the head side is covered
  at the listener, in `crates/canvas-daemon/src/api/serve.rs`, which replaced `axum::serve`
  (it exposes no header-read timeout): every connection's HTTP/1 header read carries
  `HEADER_READ_TIMEOUT` (10 s) with the `TokioTimer` hyper needs (without a timer it panics),
  and so does the up-to-24-byte read hyper-util does to tell HTTP/2's preface from an HTTP/1
  request line, so a client that connects and sends nothing at all is cut too. A connection
  that sends nothing, a half-sent head, and an idle keep-alive connection are all closed at
  that bound; the editor's next request opens a new connection. The long-by-design routes
  keep no bound, because each of their waits is already bounded elsewhere (the diagnostics
  bundle and the config import by the disk on the blocking pool, the effect import by its
  budgets, the thumbnails by the 30 s render budget, the update install by the pipe's own
  110 s limit) — the exemption table is in the middleware's doc comment. Tests
  (`crates/canvas-daemon/tests/request_bounds.rs`, paused clock or events): the held handler
  answers the timeout error and releases its gate, a half-sent body is cut at the bound, the
  stalled pipe still answers its own error, a preview socket stays open past the bound, the
  bundle write and the config import answer past twice the default bound, the full cap
  answers `daemon_busy` at once and serves again after one slot frees, the busy and timeout
  answers to an allowed origin carry the CORS headers, a request with no token is refused
  401 by the guard while the cap is full, and status answers 200 while the cap is full.
  Tests (`crates/canvas-daemon/tests/header_read_bound.rs`, a real loopback listener on port
  0): a half-sent head is cut at the bound, a connection that sends nothing is cut at the
  bound, an idle keep-alive connection is closed at the bound, a normal request and a token
  route answer through the new loop, the guard still answers 200 for an allowed host and
  token and 401 and 403 for the refusals, two requests on one keep-alive connection both
  answer, and a preview WebSocket still upgrades and carries a frame.

## A synchronous file write inside an async handler, under the store lock

The daemon's config, scenes, lights, effects, zones, displays and peripherals are written by
synchronous methods on `Store` (temp file, flush, `sync_all`, rename). A handler that took
`app.store.write().await`, changed the store and called one of those methods while holding the
guard parked a Tokio worker on the disk and made every reader wait for the write through the same
lock. The API port kept listening, so the editor showed "Daemon connecting" rather than an
error: a slow or stalled disk looked exactly like a dead daemon (#241).

- [#241](https://github.com/iAmChumby/canvas-rgb/issues/241): the part-1 report
  (`.build/reports/t3-241.md`, main checkout) found the same fault shape at the settings, audio,
  scenes, effects, chains and device-sync routes but could not reproduce a permanent hang on the
  fakes: without a slow disk the writes finish in milliseconds. The re-find on the same base
  listed the sites below; the writes are bounded by the disk, not permanent, so a test needs an
  injected slow writer to expose them.
- **Class fix:** done (#241). The helpers in `crates/canvas-daemon/src/store_io.rs` are the only
  path that writes the store from async code: `store_save` and `store_publish` change a copy,
  write it on `spawn_blocking` and publish it only after the write succeeded;
  `store_save_rolled` changes memory first and puts it back when the write fails; `store_edit`
  covers mutations with no save. A reader never waits for the disk. Three rules hold for every helper, and the
  first review of this fix (`.build/reports/r-517.md`, main checkout) found the rewrite had
  broken all three:
  1. **Read-modify-write is atomic.** The per-App writer mutex is taken before the closure that
     decides what to change, and held to the commit. A route finds its target (a light by id, a
     preset by name, the `expected` props) inside that closure, never before it: reading under
     a read lock and writing later lost presets, patched the wrong light after a delete, and let
     two replaces with the same `expected` both win. A recovery path puts back only what the
     route took (`restore_favorite`, `restore_effects`), never a whole `effects` clone from before.
  2. **A save outlives its caller.** After the mutation the write, the commit and the rollback run
     in a spawned task that owns the writer guard, and the handler only awaits its handle. A client
     that drops mid-save (the editor aborts a fetch during the very stall this fixes) cannot leave
     memory changed and disk not, and the next save cannot start while the write is still on its
     blocking thread, so no two writes to one target share the temp name. Nothing awaits between
     the mutation and the spawn. One helper call is cancel-safe on its own; a route that makes
     two of them in a row has a cancel point between them. `DELETE /patterns/{id}` and
     `DELETE /stacks/{id}` (a favorite or presets in `effects.json`, then the pattern or stack
     file) therefore run the whole delete as one detached task the handler awaits through its
     join handle, as `commit_setup` does for a chain commit: a client that leaves gets both
     halves or neither. A new route that makes two saves does the same.
  3. **After a failed save, memory, disk, the devices and the editor agree (#473).** The default
     is write first: `store_save` and `store_publish` show nothing until the file is written.
     `store_save_rolled` is for a route that needs the old value to undo itself; a `GET` that lands
     during its write sees the new state, and a failed write takes it back. A value that must be
     on the lights at once (an output PATCH, so a drag is seen while the disk is slow) goes to the
     engine first; each time a PATCH settles, the stored value goes on for every field no newer
     PATCH is waiting on. A state the daemon observed rather than was asked for (a dismissed note
     whose fault cleared, the first run having had its attempt) stays in memory when its write
     fails, so the thing it stops does not repeat. A zone resize goes back
     to the saved length. An import left half done is read back from the files before it answers.
     The fan service follows the same rule (`FanController::commit`). Until #473, `store_save` changed
     the live store first and never took it back, so settings, output, the audio source, effect
     defaults, favorites and the first-run flags showed a change the file did not hold.
  Each route's own rollback text and its 5xx or 503 are unchanged. `GET /api/v1/settings` and the
  other readers take only the store lock. The same class holds for every other write an async
  handler makes, and each runs on `spawn_blocking`, never under a store guard: the snapshots and
  the chain records (`chain_records::*_async`, used by every `api/chains.rs` call), the pattern
  and stack `put`s and deletes, the config import's set write and its read-back, its writes of
  `fans.last.toml` around them (#862, under the `fans_last` lock as every fan write is), the first
  run's zone sizes, the peripheral hub's kept values (`save_kept`, serialized by the hub's `kept_writer`: it takes
  the mutex first, builds the snapshot of the values after that, and writes in a spawned task that
  owns the guard, so a dropped caller cannot free the mutex mid-write, two writes never overlap and
  the last writer holds the newest values), the effect import and delete, and the
  editor's source read. `Patterns`/`Stacks` hold their `RwLock` only for the read and the swap,
  with a writer mutex across the disk write. A save that must undo a half-written pair does it on
  the blocking thread inside its `save` closure (the light delete puts `lights.json` back there),
  not in `failed`, which runs on a worker under the store lock. The `%ProgramData%` fail-closed
  checks stay inside the store's save methods and are untouched. The test gate in
  `storage::write_atomic` is created only by a test (`write_gate()`, `write_gate_in()`): a daemon
  finds no gate and skips it. Not converted, and why: the start-up writes in `main.rs` and the
  token file run before the API listens, so no reader waits on them; the CLI (`agent_run.rs`,
  `bin/cli.rs`, `bundle.rs`) is not async code; `openrgb_supervisor::start_server` makes one
  `create_dir_all` on its own task, holds no lock and syncs nothing; the config import's
  `stacks.reload_with` and `patterns.reload` read their files under the import's draft gate.
- **#631 (same class, one more site):** `POST /api/v1/diag/bundle` read the logs and zipped them inside the async handler, holding the scrubber mutex, so a large log or a slow disk held one of the two runtime workers. `GET /api/v1/diag/bundle` read the same logs the same way. Both now run on `spawn_blocking` in `crates/canvas-daemon/src/api/diag.rs`; the handler clones the scrubber under a short lock and holds no guard across an await. Tests: `crates/canvas-daemon/tests/diag_bundle_blocking.rs` holds the helper's write on the blocking pool and asserts another task on a one-thread runtime still runs; `crates/canvas-daemon/tests/diag_bundle_route.rs` sends both routes through the router and fails when either handler does its file work on the runtime thread (#649).
- **Failed-write class check:** `crates/canvas-daemon/tests/save_through.rs` runs every
  store-writing route with its write failing and compares memory, disk and the engine with what
  they were; a new mutating route fails it until it has a case or a stated reason.
- **Regression tests:** `crates/canvas-daemon/tests/blocking_saves.rs` parks a `PUT
  /api/v1/settings` in the gate and asserts a concurrent `GET` answers while it is parked.
  `crates/canvas-daemon/tests/store_guarantees.rs` covers the three rules: two preset creates
  queued behind a stalled write both land, a patch racing a delete of another light patches the
  right light, of two replaces with the same `expected` one is refused, a failed displays save and
  a failed peripheral-access save change nothing, and a dropped preset create whose write fails
  leaves memory equal to disk. The same file parks the first write of a pattern delete and of a
  stack delete, aborts the request, releases the write, and asserts the favorite (or the presets)
  and the pattern (or the stack) are both there or both gone. The chain commit needs no such
  test: `commit_setup` already runs on its own task (#457), and `tests/chain_detach.rs` covers it.
- **How to check a new store write:** it goes through `store_save` (or `store_edit` when it does
  not write). A `Store` save called directly while an `app.store.write()` guard is held is this
  bug again.
