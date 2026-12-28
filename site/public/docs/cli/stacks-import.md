# Import a stack

## Syntax

```sh
canvas-rgb stacks import <file> [--dry-run] [--name <name>] [--replace] [--rename-effect <from=to>]... [--replace-effects] [--remap-missing-areas] [--run <run>]
```

Validates and imports a `.canvas-stack.json` stack file. It never plays the stack and never touches lights, scenes, fans or settings. `--dry-run` shows what would be imported, reused, renamed or missing without writing anything. A taken stack or effect name is refused unless you pass `--name`, `--replace`, `--rename-effect` (repeatable, `old.html=New Name`) or `--replace-effects`; an effect already installed with identical bytes is reused. `--remap-missing-areas` turns device or zone areas not on this PC into whole canvas. The stack is saved last, so an import that fails leaves your stacks as they were. A replaced effect waits in the effects folder as `<file>.before-import` while the import runs; if the app stops halfway it stays there, and renaming it to `<file>` brings it back. Replacing something that is playing changes the lights at once. Your presets stay: a preset in the file with a name you have, and other values, comes in under a new name. `--run` records the imported stack, effects and presets in the run's record; with it, `--replace` and `--replace-effects` write over only what the run made and nobody changed since, and keep a copy in the run's folder.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--dry-run` | `—` | Show what would be imported, renamed, or missing without saving anything. |
| `--name` | `<name>` | Save the stack under this name instead of the file's stack name. |
| `--replace` | `—` | Replace an existing stack with the same name. If it is playing, the lights change at once. |
| `--rename-effect` | `<from=to>` | Rename a bundled effect (`old.html=New Name`), repeatable. |
| `--replace-effects` | `—` | Replace existing user effect files whose names match bundled effects. If one is playing, the lights change at once. |
| `--remap-missing-areas` | `—` | Remap device or zone areas that are missing on this PC to the whole canvas. |
| `--run` | `<run>` | The run this import belongs to: its record is `agent-runs/<run>.json`. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command succeeded. |
| 1 | The API refused the request, or a local check failed. |
| 2 | The API port has no listener, its listener is outside the client's trusted programs, or the daemon went past its request limit. A wrong argument also exits 2. |

## Global flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--json` | `—` | Print the answer as JSON. Honored by every command. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |
