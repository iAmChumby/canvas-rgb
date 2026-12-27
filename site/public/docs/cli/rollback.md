# Go back a version

## Syntax

```sh
canvas-rgb rollback [--settings before|keep] [--dry-run]
```

Goes back to the version you had before the last update: it downloads that release's setup from GitHub, checks that the release key signed it for that version, and runs it. It works when the background service is not running, and needs an internet connection. Windows asks for permission. Once setup runs, the command says that setup takes over; setup closes the command when you have allowed it, and the earlier version opens when setup is done. `--settings before` puts back the settings and effects that version had before the update; `--settings keep` leaves them as they are now. Both copies are kept. It goes back to 0.26.0 at the earliest. When the last version change went down, it offers no earlier version until the next update. Without `--settings` it says what it can do, downloads nothing and exits with 2. `--dry-run` says what would happen and downloads nothing. It refuses while a canvas-rgb setup is running and from a window run as administrator. For scripts: `--dry-run --json` is reliable. Exit code 1 means going back did not start or did not finish, and the message says why. When setup closes the command, as it does when going back works, the exit code is -1, whether it works or not: when setup has ended, read the version with `canvas-rgb --version`. If canvas-rgb will not start, open Command Prompt from the Start menu and run `canvas-rgb rollback`. If that fails too, download the older setup from the releases page and run it.

## Flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--settings` | `before\|keep` | Which settings the earlier version starts with. Without it nothing is started. |
| `--dry-run` | `—` | Say what would happen and download nothing. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command succeeded: it answered, or Setup ran to its end and left it open. |
| 1 | Going back did not start or did not finish. The message says why. |
| -1 | Setup closed the command while going back, whether that works or not: read the version with canvas-rgb --version. |
| 2 | Run without --settings: it says what it can do and starts nothing. |

## Global flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--json` | `—` | Print the answer as JSON. Honored by every command. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |
