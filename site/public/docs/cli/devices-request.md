# Request device support

## Syntax

```sh
canvas-rgb devices request <n> [--print]
```

Builds a pre-filled GitHub device support request for the numbered entry from `devices unknown`, prints the exact fields and address, and opens it in your browser unless `--print` is given. For a Bluetooth device, or one whose connection Windows does not tell, it opens nothing, because the name often holds a person's name: check the text, then open the address yourself. Nothing is posted until you submit it on GitHub.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--print` | `—` | Print the preview and request address without opening a browser. |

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
