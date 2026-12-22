# Save a fan profile

## Syntax

```sh
canvas-rgb fans profile-save <name> [--from <file>] [--run <run>]
```

Creates or replaces a fan profile. `--from` reads a JSON file with `name`, `headers` and `rev`, as `fans profile-show --json` prints it; a `rev` older than the saved one is a conflict and nothing is written. To save it under a new name, change `name` and remove `rev`. With no `--from`, the profile is a copy of the current one. `--run` records a profile that did not exist before, so that run can delete it.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | A fan profile as JSON, as `profile-show --json` prints it. Without it, the current profile is copied. |
| `--run` | `<run>` | The run this save belongs to: its record is `agent-runs/<run>.json`. |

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
