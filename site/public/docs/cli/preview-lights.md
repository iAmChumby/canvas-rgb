# Read LED colours

## Syntax

```sh
canvas-rgb preview lights [--frames <n>]
```

Prints the colour of every LED, one line per light. With more than one frame, each frame starts with its number.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--frames` | `<n>` | How many frames of LED colours to read before the command stops. Defaults to 1. |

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
