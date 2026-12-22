# Show build information

## Syntax

```sh
canvas-rgb about [--report]
```

Shows the build: version, commit, build date, operating system, service version and last exit. With `--report`, prints the shareable support report instead; it is scrubbed by the daemon and holds no serials, device ids or private paths.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--report` | `—` | Print the shareable support report instead of the build facts. |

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
