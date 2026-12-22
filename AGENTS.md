# Agents in this repository

canvas-rgb is a Windows app that drives RGB lighting from one place: a Rust daemon with a local
API, a command line (`canvas-rgb`), and a web editor in `app/web`.

## Skills

Two skills live in `.claude/skills/`. Use them by name.

- `canvas-rgb-effect`: write, port or fix an effect (one HTML file).
- `canvas-rgb-scene`: build a scene, which is groups of lights each playing an effect. It calls
  `canvas-rgb-effect` when a new effect has to be written.

## What you may do with the command line

`canvas-rgb --help` is the source of truth for the commands, and `canvas-rgb <command> --help`
for each one. The skills quote the ones they use. In a checkout, build and run it with
`cargo run -p canvas-daemon --bin canvas-rgb-cli --`.

Every operation of the local API has a command.

- Read freely: every `list`, `show` and `status`, `about`, `fans profile-show`, `effects source`,
  `effects thumbnail`, `diag readback`, `preview effect` and `preview lights`. Add `--json` for the
  raw answer. `preview group` takes the group preview away from an open editor window.
- Check an effect before you install it: `effects check`. It needs no daemon. `effects preview`
  renders one through the daemon and touches no light.
- Create, edit and delete scenes, effects, presets, stacks, patterns and fan profiles only with a
  run id: pass the same `--run <run>` on every command that takes one. Run `--dry-run` first where
  a command has it. A delete touches only what that run made, and an effect that a scene plays or a
  stack uses is refused too.
- These change the person's app at once, take no run id and have no undo. Run one only when the
  person asked for that change, and read the old value first so that you can put it back:
  `settings set`, `devices zone`, `devices white-balance`, `lights edit`, `lights delete`,
  `scenes group`, `scenes order`, `effects defaults`, `effects edit`, `effects favorite`,
  `chains setup`, `displays set`, `displays delete`, `peripherals set`, `audio set`,
  `config import`, `faults`, `setup`.
- Fans cool the PC. `fans set`, `fans profile`, `fans hot` and `fans availability` need the
  person's yes for that exact change.
- `quit`, `safe-start` and `update` stop or restart the app. Never run them unless asked.
- Never read the API token file and never call the local API yourself. The command line checks
  that the port belongs to the canvas-rgb daemon before it sends the token.

## The person's lights

Never switch the person's lights without their yes in the conversation. A scene you build is
saved and not playing. These show on the lights at once: `scenes set`, `effects activate`,
`effects draft set`, `output`, `lights flash`, `devices identify` and `chains setup`. Do not run them
unless they ask you to, and put back what they had when you are done.

## Other rules

- Effects: read `docs/effects.md` before you write one. Never commit someone else's effect.
- Keep paths in anything you publish (issues, pull requests, commit messages, docs) relative to
  the repository root.
- A change people using the app can notice gets one plain line in a new file under
  `changelog.d/` (`changelog.d/README.md` has the format).
- Do not change a version number or push a version tag. See `docs/releasing.md`.
