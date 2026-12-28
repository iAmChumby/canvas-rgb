# Delete an effect

## Syntax

```sh
canvas-rgb effects delete <id> [--keep-presets] [--force] --run <run> [--dry-run]
```

Deletes an effect this run imported. `--run` is the run that imported it. Its starting values and favorite mark go with it, and so do its presets unless you add `--keep-presets`. With `--run`, the delete is refused when the effect's source has changed since the run imported it, when it has starting values or a favorite mark set since the import (put your own back with `effects defaults` and `effects favorite <effect> off` first), and — unless `--keep-presets` is given — when the effect holds a user preset the run did not save, or one that changed since the run saved it; the refusal names those presets. A scene that plays the effect refuses the delete, naming the scenes, unless you add `--force`: the delete then goes ahead and those groups go dark. A saved stack that uses the effect as a layer or as a mask always refuses it. `--dry-run` runs the checks and saves nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--keep-presets` | `—` | Keep the effect's presets in the library. Without it they go with the effect. A delete is refused while the effect has starting values or a favorite mark set since the import. |
| `--force` | `—` | Delete it even though a scene plays it: that group goes dark. |
| `--run` | `<run>` | The run that imported the effect: its record is `agent-runs/<run>.json`. |
| `--dry-run` | `—` | Run every check and print what would happen; delete nothing. |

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
