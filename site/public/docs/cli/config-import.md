# Import the config

## Syntax

```sh
canvas-rgb config import <file>
```

Imports a file that `config export` wrote. It replaces every saved setting, scene, light, display, stack and pattern with the one the file carries. The file's fan profiles, active profile and hot limits replace the ones the fan service has. The fans stay as they were when the service is down or refuses the profiles, and when the file holds no fan settings, as every export made before 0.23.0 does; the command then says why. Export the current configuration first to keep a copy.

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
