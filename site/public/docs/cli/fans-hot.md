# Set temperature limits

## Syntax

```sh
canvas-rgb fans hot [--cpu <c|auto>] [--gpu <c|auto>] [--board <c|auto>]
```

Sets the temperatures not to exceed, in degrees C; `auto` returns one to its automatic value. A limit you do not name stays as it is.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--cpu` | `<c\|auto>` | The CPU limit in degrees C, or `auto`. |
| `--gpu` | `<c\|auto>` | The GPU limit in degrees C, or `auto`. |
| `--board` | `<c\|auto>` | The limit for every board sensor in degrees C, or `auto`. |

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
