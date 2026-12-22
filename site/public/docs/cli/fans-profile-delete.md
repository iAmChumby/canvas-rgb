# Delete a fan profile

## Syntax

```sh
canvas-rgb fans profile-delete <name> --run <run> [--dry-run]
```

Deletes a fan profile this run saved, after copying it into the run's folder. `--run` is the run that saved it. The delete is refused when the profile's content has changed since the run saved it. `--dry-run` runs the checks and saves nothing. The daemon refuses to delete the active profile or the last one.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--run` | `<run>` | The run that saved the profile: its record is `agent-runs/<run>.json`. |
| `--dry-run` | `—` | Run the checks and print what would happen; delete nothing. |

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
