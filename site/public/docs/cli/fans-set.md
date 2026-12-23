# Set a fan header

## Syntax

```sh
canvas-rgb fans set <header> [--bios] [--fixed <percent>] [--curve <source>] [--point <temp>:<percent>]...
```

Sets one header's mode. Give exactly one of `--bios`, `--fixed` or `--curve`. The curve's source is `cpu`, `gpu` or `board:<name>`, with the name `fans status` shows, and `--point` repeats once per point, 2 to 8 points in rising temperature. The change is saved in the active profile, and the command prints that profile's name. The daemon and the service hold the floors and refuse a speed or a curve outside them.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--bios` | `—` | Give the header back to the BIOS. |
| `--fixed` | `<percent>` | Hold the header at this percent. |
| `--curve` | `<source>` | Follow a curve on this temperature: `cpu`, `gpu` or `board:<name>`. |
| `--point` | `<temp>:<percent>` | One point of the curve, in rising temperature. Give it once per point, 2 to 8 times. |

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
