# Save preview pictures

## Syntax

```sh
canvas-rgb preview effect --out <dir> [--frames <n>] [--stack]
```

Saves pictures of the scene's first group that plays something, as `frame_00000.png` and up in `--out`. A file that is already there is not written over. `--stack` reads the stack preview, which no light shows. A pattern has no picture: when that first group plays one, the command ends after 10 seconds. Use `preview group` for another group, or `preview lights` for every LED. The editor's own live picture keeps running beside this command.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--frames` | `<n>` | How many pictures to save before the command stops. Defaults to 1. |
| `--out` | `<dir>` | The folder for the PNGs, made when it is missing. A file already there is not written over. |
| `--stack` | `—` | Read the stack preview engine, which no light shows, instead of the scene. |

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
