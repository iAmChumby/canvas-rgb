# Set display value

## Syntax

```sh
canvas-rgb displays value <id> [<number>] [--clear]
```

Sets the number shown on a display using the `api` source, or clears it with `--clear` (sends `value: null`; the display holds what it shows).

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--clear` | `—` | Clear the value (sends `null`; the display holds what it shows). |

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
