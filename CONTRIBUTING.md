# Contributing to canvas-rgb

Bug reports and ideas are welcome. Pull requests are open for hardware support only: drivers and
board entries. For anything else, open an issue or a discussion. Say which device you own and what
you saw on it.

- Something broken? [Open an issue](https://github.com/iAmChumby/canvas-rgb/issues/new/choose).
- Got an idea or a question?
  [Start a discussion](https://github.com/iAmChumby/canvas-rgb/discussions).

## What a pull request may change

- `crates/canvas-adapters/`, except `Cargo.toml`, `build.rs` and files whose names start with a dot.
  A new probe in `examples/` is read by a reviewer before anyone runs it.
- The board and device lists: `fan_boards.rs` in `crates/canvas-proto/src/`, and
  `supportedDevices.ts` and `fanBoards.ts` in `app/web/src/lib/`.
- `docs/adapters.md`, `docs/thanks.md`, `NOTICE`, `changelog.d/` and protocol notes in a
  `protocols` folder under `docs/`.

The `outside-scope` check on a pull request from a fork fails on anything else and names the files.
A new dependency is outside too: ask for it in an issue.

For maintainers: a pull request can edit the workflow that runs this check, so the run on GitHub is a
first filter. Before a merge, run the same check from your own up-to-date `main`, where a pull
request has no say:

```powershell
$pr = gh pr view <number> --json baseRefOid,headRefOid,number | ConvertFrom-Json
$env:BASE_SHA = $pr.baseRefOid; $env:HEAD_SHA = $pr.headRefOid; $env:PR_NUMBER = $pr.number
node tools/check-outside-scope.mjs
```

Merge only the commit it checked.

The rest of this file is for working on the code.

canvas-rgb is a Windows 11 app. The code is Rust (a Cargo workspace), with a Tauri 2 tray app and a
Next.js editor in `app/web`. Use the current stable Rust, as CI does (the Tauri crates need 1.90 or
newer), and Node.js 22. Start with [README.md](README.md) for what the
app does.

## Build and test

Run these before you open a pull request. CI runs them on `windows-latest`, along with more checks
(see `.github/workflows/ci.yml`):

```powershell
cd app/web; npm ci; npm run build; cd ../..   # typecheck, lint and next build
npm --prefix app/web test                     # the editor's tests
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pwsh -NoProfile -File installer/tests/run-all.ps1
```

Run the installer tests when you touch `installer/`. The release workflow runs them too.

The daemon's integration tests in `crates/canvas-daemon/tests/` build as one binary, `it`. Run one
file with `cargo test -p canvas-daemon --test it devices::`, where the last part is the file's
name. A new file needs a `mod` line in `tests/it.rs`. A file that changes state the whole process
shares gets its own `[[test]]` in the crate's `Cargo.toml` instead; `--test <file>` runs it. Two
tests in `it.rs` fail when a file is in neither list or is in the wrong one.

## Fakes by default

Tests run against fakes, and no test needs real hardware:

- Device protocols run on a fake transport or opener. `crates/canvas-adapters/src/fake.rs` holds
  the fake OpenRGB server.
- The fan control runs on a register-level fake NCT6687D-R. `crates/canvas-svc/src/fakes.rs` holds
  `FakeChip`.

A test must not reach a real device. The probes in `crates/canvas-adapters/examples/` do reach
hardware. They are for a person at the machine, not for a test run. See
[docs/adapters.md](docs/adapters.md) before you write one.

## Code style

Match the code around your change: its naming, its error handling and its comments. There is no
separate style guide. Clippy runs with warnings as errors, so fix its warnings.

## Line endings and encoding

CI fails a pull request whose committed files have line endings that differ from `.gitattributes`
or from the file's earlier version, a change that is only line endings, text that is not valid
UTF-8, or newly double-encoded characters. Run the same check on your commits:

```sh
node tools/check-line-endings.mjs
```

To run it before every push, if you choose to, put these two lines in `.git/hooks/pre-push`:

```sh
#!/bin/sh
exec node tools/check-line-endings.mjs --pre-push
```

## Site docs

The Markdown copies under `site/public/` are generated and committed. After a change to the site's
docs, the API reference or the CLI reference, run `npm --prefix site run gen:docs` and commit the
result; CI fails a pull request whose copies are behind.

## Fixing a bug

A fix commit names its issue (`Fixes #N`) and adds a regression test that runs on the fakes. Before
you close the issue, look for the same mistake elsewhere. Label each issue with one or more `area:`
labels (where it showed up) and a `cause:` label (why). The second bug of one cause means the class
gets a structural fix. [docs/bug-classes.md](docs/bug-classes.md) has the steps, and
[docs/bug-classes/](docs/bug-classes/) the classes so far.

## Changelog and versions

A change people using canvas-rgb can notice adds a small file to `changelog.d/`, in the same commit
([changelog.d/README.md](changelog.d/README.md) has the name and the format). `CHANGELOG.md` itself
changes only at a release. Versions belong to releases, not to fixes: fixes ship as the next patch
(`0.1.1`), features as the next minor (`0.2.0`). Never edit a version by hand; run
`tools/set-version.ps1`. The rules and the release steps are in [docs/releasing.md](docs/releasing.md).

## UI changes

The rules are in [docs/ui-rules.md](docs/ui-rules.md): spacing, type, window sizes and layout. After a
web build, run `node tools/ui-check.mjs --shots .build/shots`. It measures the rules at every window
size and saves a picture of each page. Put the ones you changed in the pull request, at 1440x900 and
900x600, and open them yourself first. A reviewer opens them too.

## Effects

An effect is one HTML file in the SignalRGB format. The guide is [docs/effects.md](docs/effects.md).
Check an effect with `canvas-rgb effects check --strict <file>` before you send it. The check needs no daemon.

## Devices

A new device is an adapter behind one of the three traits in `crates/canvas-proto/src/traits.rs`.
The steps are in [docs/adapters.md](docs/adapters.md). A protocol you learned from other people's
work needs a `NOTICE` line and a `docs/thanks.md` paragraph.

## Security

Do not file security problems as public issues. See [SECURITY.md](SECURITY.md).
