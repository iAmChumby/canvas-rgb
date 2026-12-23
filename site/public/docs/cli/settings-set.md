# Change settings

## Syntax

```sh
canvas-rgb settings set [<key=value>...] [--from <file>]
```

Changes settings. The keys are `fps`, `black_on_lock`, `on_quit`, `boot_color`, `brightness`, `power` and `warmth`. An unknown key is refused by name, with the known keys listed, before anything is sent. Only the named keys change; the whole document goes back with the `rev` it was read at, so a save from an older `rev` is refused as a conflict and nothing is written. `boot_color` takes a colour such as `#ff1000`, or `none` for black. With `--from`, the file holds the whole document as `settings show --json` prints it (the wrapped form under `settings` works too), and the `rev` in the file goes when it has one, else the `rev` just read. Give pairs or `--from`, not both.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | A JSON file holding the whole settings document, as `settings show --json` prints it. |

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
