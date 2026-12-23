# Save group pictures

## Syntax

```sh
canvas-rgb preview group <group> --out <dir> [--frames <n>]
```

Saves pictures of one group of the active scene, named by its id or name. The daemon keeps one group preview open and the newest one wins, so this can interrupt the one open in the app.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--frames` | `<n>` | How many pictures of the group to save before the command stops. Defaults to 1. |
| `--out` | `<dir>` | The folder for the group's PNGs, made when it is missing. A file already there is kept. |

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
