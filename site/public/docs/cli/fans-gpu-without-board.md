# Drive graphics fans alone

## Syntax

```sh
canvas-rgb fans gpu-without-board <on|off>
```

An advanced setting, off by default, for a PC whose graphics card answers but whose motherboard fan chip does not (the PawnIO driver is missing, or the board has no supported chip). `on` lets curves, fixed speeds and profiles drive the graphics fans as they would beside the chip; a fixed speed is watched against the graphics card's own temperature, and goes back to automatic if that reading is lost. `off` hands the graphics fans back to automatic at once. It never unlocks motherboard headers and changes nothing when the chip is there.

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
| `--json` | `—` | Print the answer as JSON. Honored by every command. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |
