# Edit a light

## Syntax

```sh
canvas-rgb lights edit <id> [--name <n>] [--clear-name] [--kind <fan|strip|other>] [--arrangement <single|strip|ring|grid>] [--reversed <on|off>] [--first-led <n>]
```

Changes a light: its name, what it is, how its LEDs read the group's canvas, whether it runs backwards, or which LED is first (0 puts it back to the start). `--clear-name` clears the name, back to the device and zone name. `--kind` sets the arrangement that goes with it, a ring for a fan and a strip for the others, unless `--arrangement` is given too. With no flag the command refuses and sends nothing.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--name` | `<n>` | The light's new name. |
| `--clear-name` | `—` | Clear the light's name, back to the device and zone name. |
| `--kind` | `<fan\|strip\|other>` | What the part is. A fan reads the canvas as a ring, the others as a strip. |
| `--arrangement` | `<single\|strip\|ring\|grid>` | How the light's LEDs read the group's canvas. Wins over the shape `--kind` brings. |
| `--reversed` | `<on\|off>` | Run the light backwards, or forwards again. |
| `--first-led` | `<n>` | Which LED is first. 0 puts it back to the start of the run. |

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
