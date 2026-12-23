# Stop a stack preview

## Syntax

```sh
canvas-rgb stacks preview stop [--epoch <epoch>]
```

Stops the preview, and says whether there was one. With `--epoch`, only the preview with that epoch stops; another page's preview keeps running. With no epoch it drops whatever preview is running.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--epoch` | `<epoch>` | Stop only the preview with this epoch (the one `stacks preview start` reports), leaving another page's preview running. |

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
