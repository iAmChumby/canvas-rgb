# List devices

## Syntax

```sh
canvas-rgb devices list [--rescan]
```

Lists the devices OpenRGB found, with their zones and LED counts. `--rescan` asks OpenRGB to read the devices again, waits for the new list to apply (status, zones and frame sinks, as on every refresh) and answers with it; the scene keeps playing and frames do not wait on it, but a changed device set gives the lights new sinks. A failed rescan answers with the failure and leaves the held list alone.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--rescan` | `—` | Ask OpenRGB to read the devices again, wait for the new list to apply (status, zones and frame sinks, as on every refresh) and answer with it. The scene keeps playing and frames do not wait on it; a changed device set gives the lights new sinks. |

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
