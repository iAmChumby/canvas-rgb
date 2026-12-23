# Set effect starting values

## Syntax

```sh
canvas-rgb effects defaults <effect> --prop <key=value>...
```

Sets the effect's starting values, merging the given `--prop` pairs over the saved ones. A group already playing the effect keeps its own values. At least one `--prop` is required.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--prop` | `<key=value>` | A starting value for the property, as `key=value`. Repeatable; at least one is required. |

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
