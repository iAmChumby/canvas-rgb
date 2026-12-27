# List unsupported devices

## Syntax

```sh
canvas-rgb devices unknown
```

Lists unsupported HID devices via Windows HID enumeration (`hidapi` opens each interface with zero desired access — metadata only — queries attributes, caps and strings, and closes it; canvas-rgb drops serial numbers, device paths and manufacturer strings unread and sends no reports). RGB candidates appear under "Not supported yet"; ambiguous devices appear under "Other devices". Supported devices and devices OpenRGB already controls are left out.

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
