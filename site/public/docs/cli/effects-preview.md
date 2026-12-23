# Preview an effect draft

## Syntax

```sh
canvas-rgb effects preview <file.html> [--prop <key=value>]... [--out <file>]
```

Renders an HTML draft headless through the daemon and lists its schema name and id, source hash, warnings and runtime errors. `--prop` repeats to render with those values. `--out` writes the loop to a new `.png` contact sheet or `.gif`, like `effects thumbnail`.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--prop` | `<key=value>` | A property to render with, as `key=value`. Repeatable. |
| `--out` | `<file>` | Write the preview to this new file: `.png` for a contact sheet of its frames, `.gif` for the loop. |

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
