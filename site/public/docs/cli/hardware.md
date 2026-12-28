# List found hardware

## Syntax

```sh
canvas-rgb hardware
```

Shows one list of what canvas-rgb found on this PC and what it can control: lights, fans, temperatures, mouse, controller, keyboard and displays. Opens no device, starts no scan and writes nothing. Serial numbers and Bluetooth addresses are excluded. When the background service is not answering, it prints the motherboard name and the supported USB devices that Windows lists, and says that this is only what Windows lists.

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
