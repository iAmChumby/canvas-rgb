# Write an effect thumbnail

## Syntax

```sh
canvas-rgb effects thumbnail <effect> --out <file>
```

Renders the effect's library tile and writes it to a new file: `.png` is a contact sheet of the tile's frames, `.gif` is the loop. Any other ending is refused before a request is made, and an existing file is never written over.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--out` | `<file>` | Write the tile to this new file: `.png` for a contact sheet of its frames, `.gif` for the loop. |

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
