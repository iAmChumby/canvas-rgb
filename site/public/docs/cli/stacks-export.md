# Export a stack

## Syntax

```sh
canvas-rgb stacks export <stack> --out <file>
```

Exports a stack and every user HTML effect its layers and masks use into one `.canvas-stack.json` file. Device ids (which can carry a serial or location), device names, file paths, built-in effects, shipped stock effects and unrelated presets are left out. An existing output file is never overwritten. It lists your effects that go into the file; share a downloaded effect only if its author allows it. A copy of a built-in effect that you edited goes in under a new name. An export that an import would refuse is refused, with the reason.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--out` | `<file>` | Write the stack file to this new path (an existing file is never overwritten). |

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
