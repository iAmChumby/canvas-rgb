# Start a stack preview

## Syntax

```sh
canvas-rgb stacks preview start --from <file> [--group <group>]
```

Shows a stack on the builder's preview engine, which has no device output, so no light changes. `--group` names a group of the active scene by id; with no group the preview is one temporary group of every light. Each start makes a new session epoch and sends sequence 1; the answer carries the epoch. The preview has no lease: it stays until `stacks preview stop`, another preview replaces it, or the daemon restarts. When the daemon answers that the preview was not applied (another page owns it), the command prints the reason and exits 1.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--from` | `<file>` | The stack document as JSON, in the API's shape. |
| `--group` | `<group>` | The group of the active scene to show, by id. With no group, one temporary group of every light. |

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
