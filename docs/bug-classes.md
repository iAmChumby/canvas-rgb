# Bug classes

A bug class is a kind of mistake that can happen in more than one place. Each class
canvas-rgb has hit has one file in [docs/bug-classes/](bug-classes/), named for its `cause:` label: the
issues in it, and what closes the class for good. Read the ones that touch an area before you work there
for the first time.

Each class matches a `cause:` label on GitHub. The `area:` labels say where a bug showed up; the
`cause:` label says why.

## How a fix works

1. **Fix the bug and add a regression test** that runs on the fakes. The commit names the issue:
   `Fixes #N`.
2. **Search for siblings.** Before you close the issue, look for every other place the same mistake
   can happen. Fix each one, or file it with the same `cause:` label.
3. **On the second bug of a class, close the class.** One bug is a mistake. Two of the same kind,
   in different areas, mean the code makes the mistake easy. Make it impossible instead: a shared
   helper that every caller goes through, a type in `canvas-proto` that fails to compile, a check in
   CI, or one test that runs over every area. Then add or update the class's file in `docs/bug-classes/`. The folder is
   the list, so a new class edits no shared index.

## Known limit: crash detection (#577)

Safe start's verdict comes from the service, which sees every process exit and heartbeat
(`crates/canvas-svc/src/safe_start.rs`). Two ends are deliberately not detected: a panic on a
non-main thread is logged by `exit_log.rs` (`OtherThread`) and the daemon carries on, and a
frozen render thread that keeps sending heartbeats looks healthy. Neither produces an unclean
verdict, so neither turns safe start on. Both are UNKNOWN by construction, not a pass: a test
that needs them must make the daemon's own threads report the fault.
