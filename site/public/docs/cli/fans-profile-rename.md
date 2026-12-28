# Rename a fan profile

## Syntax

```sh
canvas-rgb fans profile-rename <name> <new name> [--dry-run]
```

Renames one saved fan profile in one step: the active profile stays active under its new name, header entries for headers the chip does not report now stay in the profile, and when the fan service refuses the push nothing changes. A new name another profile already has is refused, and the rename names the profile's current revision, so a profile another window saved first is a conflict and nothing is renamed. It takes no `--run`: it may rename a profile a person made. `--dry-run` runs the checks and saves nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--dry-run` | `—` | Run the checks and print what would happen; rename nothing. |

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
