# Delete a preset

## Syntax

```sh
canvas-rgb effects preset delete <effect> <name> --run <run> [--dry-run]
```

Deletes a preset this run saved. `--run` is the run that saved it. The delete is refused when the preset's properties have changed since the run saved them. `--dry-run` runs the checks and saves nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--run` | `<run>` | The run that saved the preset: its record is `agent-runs/<run>.json`. |
| `--dry-run` | `—` | Run every check and print what would happen; delete nothing. |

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
