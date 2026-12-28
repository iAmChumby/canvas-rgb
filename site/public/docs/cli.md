# CLI reference

The command is `canvas-rgb`. Install puts it on the PATH.
Most commands talk to the daemon over the local API. The client checks who holds port 9430 before it reads the token file or sends anything. Three commands work without a daemon: `effects check`, `diag dump-frames` and `rollback`. `diag bundle` works without one too: with no `--out` it asks the daemon when one answers, and writes the bundle locally when none does or when `--out` is given.

## Global flags

| Flag | VALUE | What it does |
| --- | --- | --- |
| `--json` | `—` | Print the answer as JSON. Honored by every command. |
| `--api <URL>` | `<url>` | The API base URL. Defaults to http://127.0.0.1:9430. Also read from CANVAS_RGB_API. |
| `-h, --help` | `—` | Print help. No daemon needed. |
| `-V, --version` | `—` | Print the version. |

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | The command succeeded. |
| 1 | The API refused the request, or a local check failed, such as a file that cannot be read or parsed. |
| 2 | The API port has no listener, its listener is outside the client's trusted programs, or the daemon went past its request limit. The client withholds the token in the first two cases. In the last case the request may have reached the daemon. `rollback` without `--settings` exits with 2 too, after saying what it would do. A wrong argument also exits with 2: the command prints how it is used and never asks the daemon. |

## JSON output

With `--json`, a command prints the API's answer unchanged, unless this paragraph names it. `effects check` prints one report document with the name, properties, frame times, `black`, `problems`, `notes` and tile scores. `effects source` prints the API answer unchanged, or with `--out` a document with `id`, `file_name`, `out` and `bytes`. `effects thumbnail` prints a document with `effect`, `out`, `format`, `width`, `height`, `frames` and `bytes`. `preview lights` builds `{"frames": [{"lights": {"<light id>": ["#rrggbb"]}}]}`, and `preview effect` and `preview group` build `{"files": [{"file", "width", "height", "bytes"}]}`. `effects preset list` builds its own document with `effect`, `presets` and `user_presets`. The write commands wrap the answer in one document: `scenes create` and `scenes edit` print `saved`, `run` and `scene`; `scenes delete` prints `saved`, `run` and `deleted`; `effects import` prints `saved`, `run`, `effect` and `replaced`; `effects delete` prints `saved`, `run`, `deleted` and `presets_removed`; `effects preset save` prints `saved`, `run`, `effect`, `preset` and `user_presets`; `effects preset replace` prints `saved`, `run`, `effect`, `preset`, `renamed_to` and `user_presets`; `effects preset delete` prints `saved`, `run` and `deleted`, with the effect and preset as the fields of `deleted`. `fans profile-save` with `--run` prints `saved`, `run`, `owned` and `profile`; `fans profile-delete` prints `saved`, `run` and `deleted`. A `stacks save` or `patterns save` with `--run` prints `saved`, `run`, `rev` and the id under `stack` or `pattern`; `stacks delete` and `patterns delete` print `saved`, `run`, `deleted` and `note`. `scenes order --dry-run` prints `saved` and `order`. `diag bundle` prints the daemon's answer, or `path` when it writes the zip itself. `config export` prints `file` and `bytes`. `diag dump-frames` prints `out`, `effect`, `frames`, `fps`, `width` and `height`. `quit` prints `quitting` when the daemon closed before it answered. `rollback` prints `available`, `version`, `from` and `settings_copy`.
With `--json`, a failed `scenes create`, `scenes edit`, `scenes delete`, `effects import`, `effects check`, `effects source`, `effects delete`, `effects preset list`, `effects preset save`, `effects preset replace`, `effects preset delete`, `stacks save`, `stacks delete`, `patterns save`, `patterns delete`, `fans profile-save` or `fans profile-delete` prints one document on stdout: `{"saved": false, "run": <run or null>, "error": "<text>"}`, except that when the daemon already saved the change and only the run record could not be written, `saved` is `true`, and when `effects check` found problems after building its report, stdout holds that report alone. `run` is null for `effects check`, `effects source` and `effects preset list`. With `--json`, other commands print the API's error body on stdout when there is one. Without `--json`, no command writes a failure document or an error body to stdout. Every failed command also prints a line on stderr.
With `--json`, every `chains` command prints the API's answer unchanged.

## Command groups

### status

- [`canvas-rgb status`](/docs/cli/status)

### devices

- [`canvas-rgb devices list [--rescan]`](/docs/cli/devices-list)
- [`canvas-rgb devices identify <id> [--zone <n> --led <n> [--count <n>] | --stop]`](/docs/cli/devices-identify)
- [`canvas-rgb devices zone <id> <zone> --leds <n>`](/docs/cli/devices-zone)
- [`canvas-rgb devices white-balance list`](/docs/cli/devices-white-balance-list)
- [`canvas-rgb devices white-balance set <id> --red <f> --green <f> --blue <f>`](/docs/cli/devices-white-balance-set)
- [`canvas-rgb devices white-balance clear <id>`](/docs/cli/devices-white-balance-clear)
- [`canvas-rgb devices unknown`](/docs/cli/devices-unknown)
- [`canvas-rgb devices request <n> [--print]`](/docs/cli/devices-request)

### hardware

- [`canvas-rgb hardware`](/docs/cli/hardware)

### lights

- [`canvas-rgb lights list`](/docs/cli/lights-list)
- [`canvas-rgb lights edit <id> [--name <n>] [--clear-name] [--kind <fan|strip|other>] [--arrangement <single|strip|ring|grid>] [--reversed <on|off>] [--first-led <n>]`](/docs/cli/lights-edit)
- [`canvas-rgb lights delete <id>`](/docs/cli/lights-delete)
- [`canvas-rgb lights flash [<id>...] [--stop]`](/docs/cli/lights-flash)

### effects

- [`canvas-rgb effects list`](/docs/cli/effects-list)
- [`canvas-rgb effects activate <name-or-id> [--preset <name>] [--<prop> <value>]... [--group <name>]...`](/docs/cli/effects-activate)
- [`canvas-rgb effects import <file> [--replace] [--name <name>] [--run <run>]`](/docs/cli/effects-import)
- [`canvas-rgb effects check <file> [--png <path>] [--preview <dir>] [--prop <key=value>]... [--strict]`](/docs/cli/effects-check)
- [`canvas-rgb effects source <id> [--out <file>]`](/docs/cli/effects-source)
- [`canvas-rgb effects delete <id> [--keep-presets] [--force] --run <run> [--dry-run]`](/docs/cli/effects-delete)
- [`canvas-rgb effects show <effect>`](/docs/cli/effects-show)
- [`canvas-rgb effects edit <effect> --from <file>`](/docs/cli/effects-edit)
- [`canvas-rgb effects defaults <effect> --prop <key=value>...`](/docs/cli/effects-defaults)
- [`canvas-rgb effects favorite <effect> on|off`](/docs/cli/effects-favorite)
- [`canvas-rgb effects thumbnail <effect> --out <file>`](/docs/cli/effects-thumbnail)
- [`canvas-rgb effects preview <file.html> [--prop <key=value>]... [--out <file>]`](/docs/cli/effects-preview)
- [`canvas-rgb effects draft show`](/docs/cli/effects-draft-show)
- [`canvas-rgb effects draft set [--html <file>] [--stack <file>] [--pattern <file>] [--prop <key=value>]...`](/docs/cli/effects-draft-set)
- [`canvas-rgb effects draft clear [--epoch <epoch>]`](/docs/cli/effects-draft-clear)
- [`canvas-rgb effects preset list <effect>`](/docs/cli/effects-preset-list)
- [`canvas-rgb effects preset save <effect> <name> [--prop <key=value>]... [--run <run>]`](/docs/cli/effects-preset-save)
- [`canvas-rgb effects preset replace <effect> <name> [--rename-to <name>] [--prop <key=value>]... --run <run> [--dry-run]`](/docs/cli/effects-preset-replace)
- [`canvas-rgb effects preset delete <effect> <name> --run <run> [--dry-run]`](/docs/cli/effects-preset-delete)

### scenes

- [`canvas-rgb scenes list`](/docs/cli/scenes-list)
- [`canvas-rgb scenes set <name>`](/docs/cli/scenes-set)
- [`canvas-rgb scenes create <name> [--from <file>] [--copy-of <scene>] [--run <run>] [--dry-run]`](/docs/cli/scenes-create)
- [`canvas-rgb scenes edit <scene> --from <file> --run <run> [--dry-run]`](/docs/cli/scenes-edit)
- [`canvas-rgb scenes rename <scene> <new name> [--dry-run]`](/docs/cli/scenes-rename)
- [`canvas-rgb scenes delete <scene> --run <run> [--force] [--dry-run]`](/docs/cli/scenes-delete)
- [`canvas-rgb scenes order <scene>... [--dry-run]`](/docs/cli/scenes-order)
- [`canvas-rgb scenes group move <group> --from <scene> --to <scene> [--copy] [--dry-run]`](/docs/cli/scenes-group-move)
- [`canvas-rgb scenes group props <scene> <group> --prop <key=value>...`](/docs/cli/scenes-group-props)
- [`canvas-rgb scenes group brightness <scene> <group> <0-100>`](/docs/cli/scenes-group-brightness)
- [`canvas-rgb scenes group order <scene> <group>...`](/docs/cli/scenes-group-order)

### chains

- [`canvas-rgb chains list`](/docs/cli/chains-list)
- [`canvas-rgb chains setup start <device> <zone>`](/docs/cli/chains-setup-start)
- [`canvas-rgb chains setup light <device> <zone> --session <session> --run <start:count:color>...`](/docs/cli/chains-setup-light)
- [`canvas-rgb chains setup commit <device> <zone> --session <session> --part <name:leds[:copies]:kind>...`](/docs/cli/chains-setup-commit)
- [`canvas-rgb chains setup empty <device> <zone> --session <session>`](/docs/cli/chains-setup-empty)
- [`canvas-rgb chains setup cancel <device> <zone> --session <session>`](/docs/cli/chains-setup-cancel)

### stacks

- [`canvas-rgb stacks list`](/docs/cli/stacks-list)
- [`canvas-rgb stacks show <stack>`](/docs/cli/stacks-show)
- [`canvas-rgb stacks save <name> --from <file> [--run <run>]`](/docs/cli/stacks-save)
- [`canvas-rgb stacks export <stack> --out <file>`](/docs/cli/stacks-export)
- [`canvas-rgb stacks import <file> [--dry-run] [--name <name>] [--replace] [--rename-effect <from=to>]... [--replace-effects] [--remap-missing-areas] [--run <run>]`](/docs/cli/stacks-import)
- [`canvas-rgb stacks delete <stack> [--force] --run <run> [--dry-run]`](/docs/cli/stacks-delete)
- [`canvas-rgb stacks preview start --from <file> [--group <group>]`](/docs/cli/stacks-preview-start)
- [`canvas-rgb stacks preview stop [--epoch <epoch>]`](/docs/cli/stacks-preview-stop)

### patterns

- [`canvas-rgb patterns list`](/docs/cli/patterns-list)
- [`canvas-rgb patterns show <pattern>`](/docs/cli/patterns-show)
- [`canvas-rgb patterns save <name> --from <file> [--run <run>]`](/docs/cli/patterns-save)
- [`canvas-rgb patterns delete <pattern> [--force] --run <run> [--dry-run]`](/docs/cli/patterns-delete)

### output

- [`canvas-rgb output status`](/docs/cli/output-status)
- [`canvas-rgb output pause`](/docs/cli/output-pause)
- [`canvas-rgb output resume`](/docs/cli/output-resume)
- [`canvas-rgb output brightness <0-100>`](/docs/cli/output-brightness)
- [`canvas-rgb output warmth <kelvin|off>`](/docs/cli/output-warmth)

### fans

- [`canvas-rgb fans status`](/docs/cli/fans-status)
- [`canvas-rgb fans profile [<name>]`](/docs/cli/fans-profile)
- [`canvas-rgb fans set <header> [--bios] [--fixed <percent>] [--curve <source>] [--point <temp>:<percent>]...`](/docs/cli/fans-set)
- [`canvas-rgb fans profile-show <name>`](/docs/cli/fans-profile-show)
- [`canvas-rgb fans profile-save <name> [--from <file>] [--run <run>]`](/docs/cli/fans-profile-save)
- [`canvas-rgb fans profile-delete <name> --run <run> [--dry-run]`](/docs/cli/fans-profile-delete)
- [`canvas-rgb fans profile-rename <name> <new name> [--dry-run]`](/docs/cli/fans-profile-rename)
- [`canvas-rgb fans hot [--cpu <c|auto>] [--gpu <c|auto>] [--board <c|auto>]`](/docs/cli/fans-hot)
- [`canvas-rgb fans gpu-without-board <on|off>`](/docs/cli/fans-gpu-without-board)
- [`canvas-rgb fans availability <header> <shown|hidden|auto>`](/docs/cli/fans-availability)
- [`canvas-rgb fans test`](/docs/cli/fans-test)
- [`canvas-rgb fans test status`](/docs/cli/fans-test-status)
- [`canvas-rgb fans test cancel`](/docs/cli/fans-test-cancel)

### displays

- [`canvas-rgb displays list`](/docs/cli/displays-list)
- [`canvas-rgb displays set <id> [--source <s>] [--unit <u>] [--decimals <n>] [--blink-above <v|off>]`](/docs/cli/displays-set)
- [`canvas-rgb displays delete <id>`](/docs/cli/displays-delete)
- [`canvas-rgb displays value <id> [<number>] [--clear]`](/docs/cli/displays-value)

### peripherals

- [`canvas-rgb peripherals list`](/docs/cli/peripherals-list)
- [`canvas-rgb peripherals show <id> [--fresh]`](/docs/cli/peripherals-show)
- [`canvas-rgb peripherals access <id> [--reads on|off] [--writes on|off]`](/docs/cli/peripherals-access)
- [`canvas-rgb peripherals set <id> --prop <key=value>...`](/docs/cli/peripherals-set)
- [`canvas-rgb peripherals read <id>`](/docs/cli/peripherals-read)
- [`canvas-rgb peripherals create-profile <id> [--dry-run]`](/docs/cli/peripherals-create-profile)

### audio

- [`canvas-rgb audio list`](/docs/cli/audio-list)
- [`canvas-rgb audio set <target>`](/docs/cli/audio-set)
- [`canvas-rgb audio test start [--listen]`](/docs/cli/audio-test-start)
- [`canvas-rgb audio test status <lease>`](/docs/cli/audio-test-status)
- [`canvas-rgb audio test stop <lease>`](/docs/cli/audio-test-stop)

### preview

- [`canvas-rgb preview effect --out <dir> [--frames <n>] [--stack]`](/docs/cli/preview-effect)
- [`canvas-rgb preview lights [--frames <n>]`](/docs/cli/preview-lights)
- [`canvas-rgb preview group <group> --out <dir> [--frames <n>]`](/docs/cli/preview-group)

### diag

- [`canvas-rgb diag check [--problem <kind>]`](/docs/cli/diag-check)
- [`canvas-rgb diag readback`](/docs/cli/diag-readback)
- [`canvas-rgb diag dump-frames --effect <id> --out <dir> [--frames <n>] [--fps <n>] [--width <n>] [--height <n>] [--prop <key=value>]...`](/docs/cli/diag-dump-frames)
- [`canvas-rgb diag bundle [--out <zip>] [--list]`](/docs/cli/diag-bundle)
- [`canvas-rgb diag fail-sensor <source> [--clear]`](/docs/cli/diag-fail-sensor)

### config

- [`canvas-rgb config export <file>`](/docs/cli/config-export)
- [`canvas-rgb config import <file>`](/docs/cli/config-import)

### update

- [`canvas-rgb update --file <installer> --sig <installer.sig>`](/docs/cli/update)

### settings

- [`canvas-rgb settings show`](/docs/cli/settings-show)
- [`canvas-rgb settings set [<key=value>...] [--from <file>]`](/docs/cli/settings-set)

### about

- [`canvas-rgb about [--report]`](/docs/cli/about)

### rollback

- [`canvas-rgb rollback [--settings before|keep] [--dry-run]`](/docs/cli/rollback)

### safe-start

- [`canvas-rgb safe-start <on|off>`](/docs/cli/safe-start)

### faults

- [`canvas-rgb faults dismiss <key>`](/docs/cli/faults-dismiss)
- [`canvas-rgb faults restore <key>`](/docs/cli/faults-restore)

### setup

- [`canvas-rgb setup dismiss-zone-panel`](/docs/cli/setup-dismiss-zone-panel)
- [`canvas-rgb setup complete`](/docs/cli/setup-complete)

### quit

- [`canvas-rgb quit`](/docs/cli/quit)
