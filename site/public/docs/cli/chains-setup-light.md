# Light a chain setup

## Syntax

```sh
canvas-rgb chains setup light <device> <zone> --session <session> --run <start:count:color>...
```

Shows coloured runs on the header while its setup is open, and keeps the session alive. Each `--run` is `start:count:#rrggbb` by LED index inside the zone; `--run` repeats and at least one is required.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--session` | `<session>` | The setup session `chains setup start` answered with. |
| `--run` | `<start:count:color>` | One coloured run, `start:count:#rrggbb`; repeat it for each run. |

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
