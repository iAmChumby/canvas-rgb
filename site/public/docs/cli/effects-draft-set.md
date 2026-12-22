# Set the draft

## Syntax

```sh
canvas-rgb effects draft set [--html <file>] [--stack <file>] [--pattern <file>] [--prop <key=value>]...
```

Puts a draft on the real lights for the lease (15 seconds); `effects draft clear` ends it and puts the previous effect back. Give exactly one of `--html` (an HTML file), `--stack` (a JSON stack document) or `--pattern` (a JSON pattern document). `--prop` repeats for an HTML draft, or as `<layer>.<key>` for a stack draft; a pattern has no properties.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--html` | `<file>` | The HTML file to put on the lights. |
| `--stack` | `<file>` | A JSON file holding a whole stack to put on the lights. |
| `--pattern` | `<file>` | A JSON file holding a whole pattern to put on the lights. |
| `--prop` | `<key=value>` | A property to run the draft with, as `key=value`. Repeatable; not with `--pattern`. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command succeeded. |
| 1 | The API refused the request, or a local check failed. |
| 2 | The API port has no listener, its listener is outside the client's trusted programs, or the daemon went past its request limit. |

## Global flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--json` | `—` | Print the answer as JSON. Honoured by every command except config export and diag dump-frames. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |
