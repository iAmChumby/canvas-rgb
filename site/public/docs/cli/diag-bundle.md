# Bundle logs and config

## Syntax

```sh
canvas-rgb diag bundle [--out <zip>] [--list]
```

Zips the logs and the config. With no `--out` and a daemon running, the daemon writes the bundle and the command prints where it went. With `--out`, or when no daemon is running, the command writes it itself. Either way it goes to the app's own diagnostics folder: the path given to `--out` is not used, and the command prints where the zip is. A daemon that is up and refuses is an error, never a silent fallback to the local write. `--list` lists what a bundle would hold; when no daemon is running it reads locally. It cannot be given with `--out`.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--out` | `<zip>` | Write the bundle without asking the daemon. It always goes to the app's own diagnostics folder, whatever this path says, and the command prints where. |
| `--list` | `—` | List what the bundle would hold. Reads locally if the background service is not running. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command succeeded. |
| 1 | The API refused the request, or a local check failed. |
| 2 | The API port has no listener, its listener is outside the client's trusted programs, or the daemon went past its request limit. A wrong argument also exits 2. |

## Global flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--json` | `—` | Print the answer as JSON. Honored by every command. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |
