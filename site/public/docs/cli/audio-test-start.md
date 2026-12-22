# Start an audio test

## Syntax

```sh
canvas-rgb audio test start [--listen]
```

Starts a live audio test lease. A lease lasts 3 seconds unless it is read. Pass `--listen` to open a picked microphone or line-in input.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--listen` | `—` | Open a picked input (microphone or line-in) for the test. Without this, only outputs are opened. |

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
