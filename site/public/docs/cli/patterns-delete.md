# Delete a pattern

## Syntax

```sh
canvas-rgb patterns delete <pattern> [--force] --run <run> [--dry-run]
```

Deletes a pattern this run made. `--run` is required, and only a pattern that run's record lists may be deleted. A pattern whose content has changed since the run last saved it is refused — a matching `rev` is not enough, because a pattern deleted and recreated under the same name can sit at the same `rev` with different content. The pattern is copied into the run's folder before the delete. `--force` deletes it even though it changed, or even though a scene plays it, and that group goes dark. `--dry-run` runs the checks and deletes nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--force` | `—` | Delete it even though it changed since the run last saved it, or a scene plays it: that group goes dark. |
| `--run` | `<run>` | The run that made the pattern: its record is `agent-runs/<run>.json`. |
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
