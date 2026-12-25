# Clear the draft

## Syntax

```sh
canvas-rgb effects draft clear [--epoch <epoch>]
```

Ends the draft on the lights and puts the previous effect back. With `--epoch`, only the draft with that epoch ends; if another page's draft or no draft with that epoch is on the lights, nothing is cleared, the command says so and exits 1 (with `--json`, stdout carries the daemon's draft status).

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--epoch` | `<epoch>` | End only the draft with this epoch (the one `effects draft set --json` reports), leaving another page's draft running. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command succeeded. |
| 1 | The API refused the request, or a local check failed. |
| 2 | The API port has no listener, its listener is outside the client's trusted programs, or the daemon went past its request limit. A wrong argument also exits 2. |

## Global flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--json` | `—` | Print the answer as JSON. Honored by every command. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |
