# Identify a device

## Syntax

```sh
canvas-rgb devices identify <id> [--zone <n> --led <n> [--count <n>] | --stop]
```

Lights `--count` LEDs from `--led` in `--zone` of the device, at full brightness, with every other LED black, so the owner can find it. One LED by default. It ends by itself after about 4 seconds and the normal scene comes back; run the command again before then to keep it lit. `--stop` ends it at once. Giving `--zone` and `--led` with `--stop`, or neither, is refused and nothing is sent.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--zone` | `<n>` | The zone to light the LED in. |
| `--led` | `<n>` | The LED to light, from the start of the zone. |
| `--count` | `<n>` | How many LEDs from `--led` to light. One by default. |
| `--stop` | `—` | Stop identifying: put the normal scene back. |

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
