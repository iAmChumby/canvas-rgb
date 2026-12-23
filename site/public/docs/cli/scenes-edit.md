# Edit a scene

## Syntax

```sh
canvas-rgb scenes edit <scene> --from <file> --run <run> [--dry-run]
```

Replaces a scene's groups from the JSON file. `--run` is the run that made the scene. An edit over a scene the person has changed since the run saved it is still saved — but the run record then marks the scene as changed by someone else, so a later `scenes delete --run` for it is refused for good, even after more saves by the run. `--dry-run` runs the checks and saves nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | A JSON file holding the groups: an array of `NewGroup`, each with a `sequence` of `"ring"`, `"line"` or `"each"` when the group runs its effect as one. |
| `--run` | `<run>` | The run that made the scene: its record is `agent-runs/<run>.json`. |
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
