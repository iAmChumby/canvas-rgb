# Set a white balance

## Syntax

```sh
canvas-rgb devices white-balance set <id> --red <f> --green <f> --blue <f>
```

Sets one device's white-balance gains, each a number from 0 to 1. The id must be one `devices list` knows, one with a saved light, or one that already carries a white balance (a device that is away counts); any other id is refused and nothing is changed. While the daemon is still starting and the device list is empty, the write goes through. Neutral gains (1, 1, 1) store no entry.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--red` | `<f>` | The red gain, from 0 to 1. |
| `--green` | `<f>` | The green gain, from 0 to 1. |
| `--blue` | `<f>` | The blue gain, from 0 to 1. |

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
