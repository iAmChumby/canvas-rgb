# Save a stack

## Syntax

```sh
canvas-rgb stacks save <name> --from <file> [--run <run>]
```

Saves a stack from a JSON file in the API's own shape, so `stacks show <x> --json > f.json`, an edit, then `save --from f.json` works; a show answer that wraps the stack under `stack` is accepted too. A new name is created and an existing one replaced. The `id` in the file must match the name you save to, so to save a copy under a new name, change `id` to `stack:<new name>` and remove `rev` (a file with a `rev` for a name that does not exist is refused and names removing `rev`). The command reads the stack first and sends the rev it read as `expected_rev`, unless the file carries its own rev, so a newer edit in the app is a 409 conflict and nothing is overwritten. `preview` and `import` are reserved stack names. With `--run`, the save is recorded in the run's record: a run may replace only a stack it made, and the old stack is copied into the run's folder first. Saving over a stack the run made but that has changed since the run saved it is refused, unless the `--from` document carries the stack's current `rev` (and, for a stack deleted and made again, that `rev` has passed the one the run saved); that save marks the stack as changed by someone else, so a later `stacks delete --run` refuses it for good.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | The stack document as JSON, in the API's shape: what `stacks show --json` prints. |
| `--run` | `<run>` | The run this save belongs to: its record is `agent-runs/<run>.json`. A run may replace only a stack it made, and the old stack is copied into the run's folder first. |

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
