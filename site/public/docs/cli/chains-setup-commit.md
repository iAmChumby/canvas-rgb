# Commit a chain setup

## Syntax

```sh
canvas-rgb chains setup commit <device> <zone> --session <session> --part <name:leds[:copies]:kind>...
```

Saves the parts in chain order, resizes the header to their total length and ends the setup. Each `--part` is `name:leds:kind`, or `name:leds:copies:kind` when the header shows this run more than once; the kind is `fan`, `strip` or `other`, and a part name holds no `:`. At least one part is required.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--session` | `<session>` | The setup session `chains setup start` answered with. |
| `--part` | `<name:leds[:copies` | One part, `name:leds:kind` or `name:leds:copies:kind`, in chain order; repeat it. The kind is `fan`, `strip` or `other`, and the name holds no `:`. |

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
