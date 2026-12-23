# Create a scene

## Syntax

```sh
canvas-rgb scenes create <name> [--from <file>] [--copy-of <scene>] [--run <run>] [--dry-run]
```

Creates a scene. `--from` reads a JSON file of groups. `--copy-of` copies the groups of the scene named, by id or name; give `--from` or `--copy-of`, not both. `--run` records the run, with a fingerprint of the scene as the daemon saved it. `--dry-run` runs the checks and saves nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | A JSON file holding the groups: an array of `NewGroup`, each with a `sequence` of `"ring"`, `"line"` or `"each"` when the group runs its effect as one. |
| `--copy-of` | `<scene>` | Copy the groups of the scene named (by id or name) instead of giving `--from`. |
| `--run` | `<run>` | The run this create belongs to: its record is `agent-runs/<run>.json`. |
| `--dry-run` | `—` | Run every check and print what would happen; save nothing. |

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
