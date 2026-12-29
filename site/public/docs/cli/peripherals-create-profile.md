# Create first controller profile

## Syntax

```sh
canvas-rgb peripherals create-profile <id> [--dry-run]
```

Creates a first saved default profile on a controller whose fresh read shows a blank image. Saves and reads back a copy of what was on the controller before writing anything, then reads the new image back and restores the copy if anything does not match. With `--dry-run`, checks every precondition without saving a copy or writing to the controller. It saves to the store of the mode the controller is in (XInput or DirectInput). Keeping a DirectInput save through a power cycle and using it over Bluetooth come from reading the controller's firmware and are not yet tried on a controller. After a profile is saved, turn the controller off and on; the app checks the controller's image and says if it did not keep the last change; that note lasts until the app restarts.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--dry-run` | `—` | Check preconditions on a fresh read without saving a copy or writing. |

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
