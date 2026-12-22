# Set group properties

## Syntax

```sh
canvas-rgb scenes group props <scene> <group> --prop <key=value>...
```

Sets properties on one group of a scene. The scene and the group are named by id or by name; a name that matches several groups is refused and the matches are listed. `--prop` repeats, at least one is required, and each property is given once. With `--json`, the scene the daemon saved is printed unchanged.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--prop` | `<key=value>` | One property to set, as `key=value`; repeat it for each property. |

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
