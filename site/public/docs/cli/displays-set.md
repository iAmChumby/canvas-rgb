# Save display settings

## Syntax

```sh
canvas-rgb displays set <id> [--source <s>] [--unit <u>] [--decimals <n>] [--blink-above <v|off>]
```

Saves what a numeric display shows. The id must be one `displays list` knows (found now, or with a saved config); any other id is refused and nothing is changed, except that the display list can be empty right after a start, and then a `--source` goes through with a default config. On a display that already has a saved config, any flag not given keeps its value. `--source` takes `cpu-temp`, `gpu-temp`, `board-temp:<sensor>`, `fan-rpm:<header>`, `fixed:<value>` or `api`. `--unit` takes `celsius` (`c`) or `fahrenheit` (`f`). `--decimals` is `0` or `1`. A `fan-rpm` source takes `0`, and gets it when the flag is not given. `--blink-above` blinks while the shown value is at or above that number, or takes `off` to stop blinking.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--source` | `<s>` | Source: `cpu-temp`, `gpu-temp`, `board-temp:<sensor>`, `fan-rpm:<header>`, `fixed:<value>` or `api`. |
| `--unit` | `<u>` | Temperature unit: `celsius` (`c`) or `fahrenheit` (`f`). |
| `--decimals` | `<n>` | Decimal digits to show: 0 or 1. A `fan-rpm` source takes 0, which it gets when this is not given. |
| `--blink-above` | `<v\|off>` | Blink while the shown value is at or above this number, or `off` to stop blinking. |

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
