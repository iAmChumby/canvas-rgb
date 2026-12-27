# Find the usual causes

## Syntax

```sh
canvas-rgb diag check [--problem <kind>]
```

Looks for the usual causes when something does not work: the background service, other RGB programs, OpenRGB, PawnIO, the devices and the saved settings. Each line says `Problem`, `OK` or `Could not tell`. It changes nothing, needs no administrator and works while canvas-rgb is not answering. `--problem` takes `service_down`, `lights_not_working`, `device_missing`, `fans_not_working` or `other`; without it every check runs.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--problem` | `<kind>` | `service_down`, `lights_not_working`, `device_missing`, `fans_not_working` or `other`. Without it, every check runs. |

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
