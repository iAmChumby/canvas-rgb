# Replace an effect

## Syntax

```sh
canvas-rgb effects edit <effect> --from <file>
```

Replaces the effect's saved values, presets and favourite as a whole with the JSON document in the file, as `effects show <effect> --json` prints it. A value or preset left out of the file is gone; edit the document before saving.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | A JSON file holding the whole effect document, as `effects show <effect> --json` prints it. |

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
