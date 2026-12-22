# Replace a preset

## Syntax

```sh
canvas-rgb effects preset replace <effect> <name> [--rename-to <name>] [--prop <key=value>]... --run <run> [--dry-run]
```

Replaces a user preset this run saved, optionally renaming it. The old preset is copied into the run's folder before the write, and the `--prop` values become the preset's whole new set. A preset changed since the run saved it is refused, and one changed in another window while the command runs is a conflict; neither is overwritten. `--dry-run` runs the checks and saves nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--rename-to` | `<name>` | The preset's new name, or leave it out to keep the name. |
| `--prop` | `<key=value>` | A property of the preset, as `key=value`. Repeatable; the preset's values are replaced by these. |
| `--run` | `<run>` | The run that saved the preset: its record is `agent-runs/<run>.json`. |
| `--dry-run` | `—` | Run every check and print what would happen; replace nothing. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command succeeded. |
| 1 | The API refused the request, or a local check failed. |
| 2 | The API port has no listener, its listener is outside the client's trusted programs, or the daemon went past its request limit. A wrong argument also exits 2. |

## Global flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--json` | `—` | Print the answer as JSON. Honoured by every command except config export and diag dump-frames. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |
