# Start a chain setup

## Syntax

```sh
canvas-rgb chains setup start <device> <zone>
```

Starts a setup on one header: the header is raised to its maximum length and the lights are held while the parts are walked. The answer carries the session the other setup commands need. `commit`, `cancel` or `empty` ends the setup. A setup also cancels itself 6 seconds after it starts or after the last `light`, so send `light` again to keep it open.

## Flags

No command-specific flags. Global flags still apply.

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
