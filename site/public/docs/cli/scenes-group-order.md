# Order scene groups

## Syntax

```sh
canvas-rgb scenes group order <scene> <group>...
```

Puts a scene's groups in a new order. Name every group of the scene once, by id or name. The scene is read, reordered and saved with the revision that was read, so a scene changed since is refused. With `--json`, the scene the daemon saved is printed unchanged. The `scenes group` commands take no `--run` and change the scene, so a scene a run made and later changed through `scenes group` no longer matches what the run saved: a later `scenes delete --run` for it is refused as changed since the run saved it. Delete the scene in the app instead, or use `scenes delete --force`, which deletes a scene even though it changed since the run made it.

## Flags

No command-specific flags. Global flags still apply.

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
