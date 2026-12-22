# Flash lights

## Syntax

```sh
canvas-rgb lights flash [<id>...] [--stop]
```

Flashes the named lights white at full brightness, every other LED black. The flash ends by itself after about 4 seconds and the normal scene comes back; run the command again before then to keep it going. `--stop` ends it at once. With no id and no `--stop` the command refuses and sends nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--stop` | `—` | Stop flashing: put the normal scene back. |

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
