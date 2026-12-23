# Show a peripheral

## Syntax

```sh
canvas-rgb peripherals show <id> [--fresh]
```

Shows one peripheral: what it has, what it holds and what the daemon may do with it. With `--fresh` the daemon reads the device now for its values, instead of answering with the values it holds; a failed fresh read answers with empty values and the problem.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--fresh` | `—` | Read the device now for its values, instead of the values it holds. |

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
