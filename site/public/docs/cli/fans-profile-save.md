# Save a fan profile

## Syntax

```sh
canvas-rgb fans profile-save <name> [--from <file>] [--run <run>]
```

Creates or replaces a fan profile. A header that the save leaves out and the chip does not report right now (no chip, no graphics card, or a header it does not have) keeps the saved profile's entry; a reported header is changed or removed as the save says. `--from` reads a JSON file with `name`, `headers` and `rev`, as `fans profile-show --json` prints it; a `rev` older than the saved one is a conflict and nothing is written. To save it under a new name, change `name` and remove `rev` (a file with a `rev` for a name that does not exist is refused and names removing `rev`). With no `--from`, the profile is a copy of the current one. With `--run`, saving over a profile that run did not make is refused, and saving over a profile the run made but that has changed since the run saved it is refused unless the `--from` document carries the profile's current `rev` (and, for a profile deleted and made again, that `rev` has passed the one the run saved); either refusal changes nothing, and a run-made profile is copied into the run's folder before a save over it. A successful `--run` save records the profile the run saved, with a fingerprint of its content taken from the daemon's answer, so that run can delete it later.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | A fan profile as JSON, as `profile-show --json` prints it. Without it, the current profile is copied. |
| `--run` | `<run>` | The run this save belongs to: its record is `agent-runs/<run>.json`. |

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
