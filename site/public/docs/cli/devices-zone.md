# Resize a zone

## Syntax

```sh
canvas-rgb devices zone <id> <zone> --leds <n>
```

Sets a resizable zone's LED count and saves it. The daemon refuses a zone that cannot be resized, a count outside its range, and a zone being set up as a chain.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--leds` | `<n>` | The zone's new LED count. |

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
