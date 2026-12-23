# Delete a scene

## Syntax

```sh
canvas-rgb scenes delete <scene> --run <run> [--force] [--dry-run]
```

Deletes a scene this run made. `--force` deletes it even when it changed since the run made it. `--run` is required. Without `--force`, the delete is refused when the scene's content has changed since the run last saved it — a matching `rev` is not enough, because a scene deleted and recreated under the same name can sit at the same `rev` with different content. `--dry-run` runs the checks and saves nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--run` | `<run>` | The run that made the scene: its record is `agent-runs/<run>.json`. |
| `--force` | `—` | Delete it even though it changed since the run made it. |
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
