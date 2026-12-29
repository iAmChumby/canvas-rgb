---
title: CLI reference
summary: Every canvas-rgb command and flag, taken from the CLI's own definitions.
order: 3
---

# CLI reference

The command is `canvas-rgb`. Install puts it on the PATH.

Most commands talk to the daemon over the local API. The client checks who holds port 9430 before it reads the token file or sends anything. Three commands work without a daemon: `effects check`, `diag dump-frames` and `rollback`. `diag bundle` works without one too: with no `--out` it asks the daemon when one answers, and writes the bundle locally when none does or when `--out` is given.

## Global flags

| Flag | What it does |
| --- | --- |
| `--json` | Print the answer as JSON. Honored by every command. |
| `--api <URL>` | The API base URL. Defaults to `http://127.0.0.1:9430`. Also read from `CANVAS_RGB_API`. |
| `-h`, `--help` | Print help. No daemon needed. |
| `-V`, `--version` | Print the version. |

With `--json`, a command prints the API's answer unchanged, unless this paragraph names it. `effects check` prints one report document with the name, properties, frame times, `black`, `problems`, `notes` and tile scores. `effects source` prints the API answer unchanged, or with `--out` a document with `id`, `file_name`, `out` and `bytes`. `effects thumbnail` prints a document with `effect`, `out`, `format`, `width`, `height`, `frames` and `bytes`. `preview lights` builds `{"frames": [{"lights": {"<light id>": ["#rrggbb"]}}]}`, and `preview effect` and `preview group` build `{"files": [{"file", "width", "height", "bytes"}]}`. `effects preset list` builds its own document with `effect`, `presets` and `user_presets`. The write commands wrap the answer in one document: `scenes create` and `scenes edit` print `saved`, `run` and `scene`; `scenes delete` prints `saved`, `run` and `deleted`; `effects import` prints `saved`, `run`, `effect` and `replaced`; `effects delete` prints `saved`, `run`, `deleted` and `presets_removed`; `effects preset save` prints `saved`, `run`, `effect`, `preset` and `user_presets`; `effects preset replace` prints `saved`, `run`, `effect`, `preset`, `renamed_to` and `user_presets`; `effects preset delete` prints `saved`, `run` and `deleted`, with the effect and preset as the fields of `deleted`. `fans profile-save` with `--run` prints `saved`, `run`, `owned` and `profile`; `fans profile-delete` prints `saved`, `run` and `deleted`. A `stacks save` or `patterns save` with `--run` prints `saved`, `run`, `rev` and the id under `stack` or `pattern`; `stacks delete` and `patterns delete` print `saved`, `run`, `deleted` and `note`. `scenes order --dry-run` prints `saved` and `order`. `diag bundle` prints the daemon's answer, or `path` when it writes the zip itself. `config export` prints `file` and `bytes`. `diag dump-frames` prints `out`, `effect`, `frames`, `fps`, `width` and `height`. `quit` prints `quitting` when the daemon closed before it answered. `rollback` prints `available`, `version`, `from` and `settings_copy`.

With `--json`, a failed `scenes create`, `scenes edit`, `scenes delete`, `effects import`, `effects check`, `effects source`, `effects delete`, `effects preset list`, `effects preset save`, `effects preset replace`, `effects preset delete`, `stacks save`, `stacks delete`, `patterns save`, `patterns delete`, `fans profile-save` or `fans profile-delete` prints one document on stdout: `{"saved": false, "run": <run or null>, "error": "<text>"}`, except that when the daemon already saved the change and only the run record could not be written, `saved` is `true`, and when `effects check` found problems after building its report, stdout holds that report alone. `run` is null for `effects check`, `effects source` and `effects preset list`. With `--json`, other commands print the API's error body on stdout when there is one. Without `--json`, no command writes a failure document or an error body to stdout. Every failed command also prints a line on stderr.

A `--run` record keeps, for every scene, effect, preset, stack, pattern and fan profile the run saved, a fingerprint of the thing as the daemon holds it after the run's last write, next to the `rev` the run already kept. A later `delete --run` or a save over that thing under the same run first reads what is there now: when its content differs from what the run saved — in its `rev` or not, because a thing deleted and recreated under the same name can sit at the same `rev` with different content — the command refuses and changes nothing, naming the run, the thing and that it changed since the run saved it. `--dry-run` refuses the same cases. A `scenes edit`, and a stack, pattern or fan profile save whose file carries the current `rev`, go ahead over a changed thing and mark it as changed by someone else. A thing deleted and made again starts its `rev` over: until that `rev` passes the one the run saved, a save over it is refused, because the file may be from before the delete. Commands of one run take turns: each waits up to 60 seconds for the one before it, so parallel commands all land in the record. Without `--run`, nothing here changes. A run record written before fingerprints existed keeps the older checks: the `rev` where the kind had one, and the behavior the kind had before where it did not.

## Exit codes

- 0: The command succeeded.
- 1: The API refused the request, or a local check failed, such as a file that cannot be read or parsed.
- 2: The API port has no listener, its listener is outside the client's trusted programs, or the daemon went past its request limit. The client withholds the token in the first two cases. In the last case the request may have reached the daemon. `rollback` without `--settings` exits with 2 too, after saying what it would do. A wrong argument also exits with 2: the command prints how it is used and never asks the daemon.

An error prints one `error:` line on stderr. When the daemon sent the raw error behind it, a second line, `details: ...`, follows for a problem report. With `--json`, stdout carries the same raw text in a `details` key, both in the API's error body and in the `{"saved": false, ...}` document; that key is left out when there is none, and the sentence itself is unchanged.

## status

`canvas-rgb status`

Prints the daemon's status: version, power, brightness, frame rate and the scene playing. With `--json`, the answer is the raw status object.

## devices

`canvas-rgb devices list [--rescan]`

Lists the devices OpenRGB found, with their zones and LED counts. `--rescan` asks OpenRGB to read the devices again, waits for the new list to apply (status, zones and frame sinks, as on every refresh) and answers with it; the scene keeps playing and frames do not wait on it, but a changed device set gives the lights new sinks. A failed rescan answers with the failure and leaves the held list alone.

`canvas-rgb devices identify <id> [--zone <n> --led <n> [--count <n>] | --stop]`

Lights `--count` LEDs from `--led` in `--zone` of the device, at full brightness, with every other LED black, so the owner can find it. One LED by default. It ends by itself after about 4 seconds and the normal scene comes back; run the command again before then to keep it lit. `--stop` ends it at once. Giving `--zone` and `--led` with `--stop`, or neither, is refused and nothing is sent.

`canvas-rgb devices zone <id> <zone> --leds <n>`

Sets a resizable zone's LED count and saves it. The daemon refuses a zone that cannot be resized, a count outside its range, and a zone being set up as a chain.

`canvas-rgb devices white-balance list`

Lists every device that carries a white balance, with its red, green and blue gains. A device not listed is neutral.

`canvas-rgb devices white-balance set <id> --red <f> --green <f> --blue <f>`

Sets one device's white-balance gains, each a number from 0 to 1. The id must be one `devices list` knows, one with a saved light, or one that already carries a white balance (a device that is away counts); any other id is refused and nothing is changed. While the daemon is still starting and the device list is empty, the write goes through. Neutral gains (1, 1, 1) store no entry.

`canvas-rgb devices white-balance clear <id>`

Clears one device's white balance, back to neutral.

`canvas-rgb devices unknown`

Lists unsupported HID devices via Windows HID enumeration (`hidapi` opens each interface with zero desired access — metadata only — queries attributes, caps and strings, and closes it; canvas-rgb drops serial numbers, device paths and manufacturer strings unread and sends no reports). RGB candidates appear under "Not supported yet"; ambiguous devices appear under "Other devices". Supported devices and devices OpenRGB already controls are left out.

`canvas-rgb devices request <n> [--print]`

Builds a pre-filled GitHub device support request for the numbered entry from `devices unknown`, prints the exact fields and address, and opens it in your browser unless `--print` is given. For a Bluetooth device, or one whose connection Windows does not tell, it opens nothing, because the name often holds a person's name: check the text, then open the address yourself. Nothing is posted until you submit it on GitHub.

## hardware

`canvas-rgb hardware`

Shows one list of what canvas-rgb found on this PC and what it can control: lights, fans, temperatures, mouse, controller, keyboard and displays. Opens no device, starts no scan and writes nothing. Serial numbers and Bluetooth addresses are excluded. When the background service is not answering, it prints the motherboard name and the supported USB devices that Windows lists, and says that this is only what Windows lists.

## lights

`canvas-rgb lights list`

Lists every light with its id, LED count and whether it is connected.

`canvas-rgb lights edit <id> [--name <n>] [--clear-name] [--kind <fan|strip|other>] [--arrangement <single|strip|ring|grid>] [--reversed <on|off>] [--first-led <n>]`

Changes a light: its name, what it is, how its LEDs read the group's canvas, whether it runs backwards, or which LED is first (0 puts it back to the start). `--clear-name` clears the name, back to the device and zone name. `--kind` sets the arrangement that goes with it, a ring for a fan and a strip for the others, unless `--arrangement` is given too. With no flag the command refuses and sends nothing.

`canvas-rgb lights delete <id>`

Removes a light the daemon does not drive, and prints every group the delete left empty. A light on a driven device is refused: those go through chain setup.

`canvas-rgb lights flash [<id>...] [--stop]`

Flashes the named lights white at full brightness, every other LED black. The flash ends by itself after about 4 seconds and the normal scene comes back; run the command again before then to keep it going. `--stop` ends it at once. With no id and no `--stop` the command refuses and sends nothing.

## effects

`canvas-rgb effects list`

Lists the built-in effects and the HTML effects in the effects folder.

`canvas-rgb effects activate <name-or-id> [--preset <name>] [--<prop> <value>]... [--group <name>]...`

Activates an effect. Names ignore case. Properties are `--color #ff0000` style pairs and form a trailing list, so a `--group` works before or after them. `--group` names a group of the active scene and can be repeated. With no `--group`, every group of the active scene plays the effect. `--preset` starts from one of the effect's presets, by name, in place of its saved values; properties go on top of it.

`canvas-rgb effects import <file> [--replace] [--name <name>] [--run <run>]`

Imports a SignalRGB-format HTML effect. The file name is checked and the file is parsed before anything is written. `--replace` overwrites an effect of the same name. A file named for an effect that comes with canvas-rgb, such as `ink-drop.html`, is refused; `--name` imports it under another name, which becomes its title and its file name, and leaves your file as it is. With `--run`, a run may replace only an effect that same run imported, and the effect's whole content is copied into the run's folder before the import is sent, so the old file is kept. The run record keeps a fingerprint of the effect's source as imported; a `--replace` under `--run` is refused when the source on disk has changed since that import, because the new file would overwrite a change the person made. A file in the effects folder that `effects list` does not show (it does not load, or was added a moment ago) is never overwritten under `--run`. Without `--run` the overwrite is plain: nothing is recorded and no copy is made. A run is the name this invocation gives to the changes it makes; a later delete or preset save must name the same run to change what this one saved.

`canvas-rgb effects check <file> [--png <path>] [--preview <dir>] [--prop <key=value>]... [--strict]`

Checks an effect with the same parser the daemon uses and renders 120 frames. No daemon needed. `--png` writes frame 60. `--preview` writes the library tile as a GIF and a contact sheet into the folder. `--prop` repeats to set a property for the 120 frames and the PNG. The library tile is always drawn at the effect's own defaults. Without `--strict`, only script errors, time limits, files that do not load, and pictures that stay fully black exit 1; still, single-color, ignored-tag, and library-picture findings are plain notes with exit 0. `--strict` applies the full shipped-effect standard and exits 1 when any check misses.

`canvas-rgb effects source <id> [--out <file>]`

Prints an effect's HTML source, or writes it to a new file. An existing `--out` file is refused with an "already exists" error.

`canvas-rgb effects delete <id> [--keep-presets] [--force] --run <run> [--dry-run]`

Deletes an effect this run imported. `--run` is the run that imported it. Its starting values and favorite mark go with it, and so do its presets unless you add `--keep-presets`. With `--run`, the delete is refused when the effect's source has changed since the run imported it, when it has starting values or a favorite mark set since the import (put your own back with `effects defaults` and `effects favorite <effect> off` first), and — unless `--keep-presets` is given — when the effect holds a user preset the run did not save, or one that changed since the run saved it; the refusal names those presets. A scene that plays the effect refuses the delete, naming the scenes, unless you add `--force`: the delete then goes ahead and those groups go dark. A saved stack that uses the effect as a layer or as a mask always refuses it. `--dry-run` runs the checks and saves nothing.

`canvas-rgb effects show <effect>`

Shows one effect: its id, name, description, whether it is a favorite, its values and its presets. `--json` prints the API's answer unchanged, which `effects edit --from` accepts.

`canvas-rgb effects edit <effect> --from <file>`

Replaces the effect's saved values, presets and favorite as a whole with the JSON document in the file, as `effects show <effect> --json` prints it. A value or preset left out of the file is gone; edit the document before saving.

`canvas-rgb effects defaults <effect> --prop <key=value>...`

Sets the effect's starting values, merging the given `--prop` pairs over the saved ones. A group already playing the effect keeps its own values. At least one `--prop` is required.

`canvas-rgb effects favorite <effect> on|off`

Marks the effect as a favorite, or removes it.

`canvas-rgb effects thumbnail <effect> --out <file>`

Renders the effect's library tile and writes it to a new file: `.png` is a contact sheet of the tile's frames, `.gif` is the loop. Any other ending is refused before a request is made, and an existing file is never written over.

`canvas-rgb effects preview <file.html> [--prop <key=value>]... [--out <file>]`

Renders an HTML draft headless through the daemon and lists its schema name and id, source hash, warnings and runtime errors. `--prop` repeats to render with those values. `--out` writes the loop to a new `.png` contact sheet or `.gif`, like `effects thumbnail`.

`canvas-rgb effects draft show`

Shows the draft that is on the lights, if any, with its lease left and values.

`canvas-rgb effects draft set [--html <file>] [--stack <file>] [--pattern <file>] [--prop <key=value>]...`

Puts a draft on the real lights for the lease (15 seconds); `effects draft clear` ends it and puts the previous effect back. Give exactly one of `--html` (an HTML file), `--stack` (a JSON stack document) or `--pattern` (a JSON pattern document). `--prop` repeats for an HTML draft, or as `<layer>.<key>` for a stack draft; a pattern has no properties. A stack or pattern draft's answer carries its epoch, and the text prints it: `effects draft clear --epoch <epoch>` ends only that draft. When the daemon answers that the draft was not applied (another page owns the lights), the command prints the reason and exits 1.

`canvas-rgb effects draft clear [--epoch <epoch>]`

Ends the draft on the lights and puts the previous effect back. With `--epoch`, only the draft with that epoch ends; if another page's draft or no draft with that epoch is on the lights, nothing is cleared, the command says so and exits 1 (with `--json`, stdout carries the daemon's draft status).

`canvas-rgb effects preset list <effect>`

Lists an effect's presets, built-in and saved.

`canvas-rgb effects preset save <effect> <name> [--prop <key=value>]... [--run <run>]`

Saves a preset. The name is at most 40 characters. `--prop` repeats; `--run` records the run the save belongs to, with a fingerprint of the preset's properties as saved, taken from the daemon's answer.

`canvas-rgb effects preset replace <effect> <name> [--rename-to <name>] [--prop <key=value>]... --run <run> [--dry-run]`

Replaces a user preset this run saved, optionally renaming it. The old preset is copied into the run's folder before the write, and the `--prop` values become the preset's whole new set. A preset changed since the run saved it is refused, and one changed in another window while the command runs is a conflict; neither is overwritten. `--dry-run` runs the checks and saves nothing.

`canvas-rgb effects preset delete <effect> <name> --run <run> [--dry-run]`

Deletes a preset this run saved. `--run` is the run that saved it. The delete is refused when the preset's properties have changed since the run saved them. `--dry-run` runs the checks and saves nothing.

## scenes

`canvas-rgb scenes list`

Lists the scenes, with the active one marked.

`canvas-rgb scenes set <name>`

Sets a scene by name or id. Names ignore case. A name that matches nothing prints the list and fails. A name that matches several scenes is refused and the matches are listed.

`canvas-rgb scenes create <name> [--from <file>] [--copy-of <scene>] [--run <run>] [--dry-run]`

Creates a scene. `--from` reads a JSON file of groups. `--copy-of` copies the groups of the scene named, by id or name; give `--from` or `--copy-of`, not both. `--run` records the run, with a fingerprint of the scene as the daemon saved it. `--dry-run` runs the checks and saves nothing.

`canvas-rgb scenes edit <scene> --from <file> --run <run> [--dry-run]`

Replaces a scene's groups from the JSON file. `--run` is the run that made the scene. An edit over a scene the person has changed since the run saved it is still saved — but the run record then marks the scene as changed by someone else, so a later `scenes delete --run` for it is refused for good, even after more saves by the run. `--dry-run` runs the checks and saves nothing.

`canvas-rgb scenes rename <scene> <new name> [--dry-run]`

Renames a scene, keeping its groups. The scene is named by id or name, and may be a scene a person made: rename takes no `--run`. The scene as read goes back through the save with the rev it was read at, so a scene another window changed is a conflict and nothing is overwritten. `--dry-run` runs the checks and saves nothing.

### The `--from` groups file

The file is a JSON array of `NewGroup` objects, at most 1 MiB. A `NewGroup` is one group: it has a `name`, `members` (light ids in order), and `plays`. The light ids are the `ID` column of `canvas-rgb lights list`; the two in the example stand for your own. `plays` is `{ "type": "off" }` or `{ "type": "effect", "effect": "<id>", "props": {} }`. A `NewGroup` may also carry `mode` (`flow_across` or `each_its_own`), `brightness` from 0 to 100, and `sequence`.

The API accepts `ring` and `line` for `sequence`. `ring` joins the members end to end with the last meeting the first; `line` joins them with two ends. Leaving `sequence` out makes each light play the pattern on its own. The CLI's `each` maps to leaving the field out.

```json
[
  {
    "name": "Fans",
    "members": ["openrgb:mb#z3", "openrgb:kb#z0"],
    "plays": { "type": "effect", "effect": "rainbow_wave", "props": {} },
    "mode": "flow_across",
    "brightness": 80,
    "sequence": "ring"
  }
]
```

`canvas-rgb scenes delete <scene> --run <run> [--force] [--dry-run]`

Deletes a scene this run made. `--force` deletes it even when it changed since the run made it. `--run` is required. Without `--force`, the delete is refused when the scene's content has changed since the run last saved it — a matching `rev` is not enough, because a scene deleted and recreated under the same name can sit at the same `rev` with different content. `--dry-run` runs the checks and saves nothing.

`canvas-rgb scenes order <scene>... [--dry-run]`

Puts every scene in a new order. Name each scene once, by id or name. `--dry-run` checks the order and prints it without saving.

`canvas-rgb scenes group move <group> --from <scene> --to <scene> [--copy] [--dry-run]`

Moves one group to another scene in one save. `--copy` leaves the group in the source scene. Both scene flags are required. `--dry-run` runs the checks and saves nothing.

`canvas-rgb scenes group props <scene> <group> --prop <key=value>...`

Sets properties on one group of a scene. The scene and the group are named by id or by name; a name that matches several groups is refused and the matches are listed. `--prop` repeats, at least one is required, and each property is given once. With `--json`, the scene the daemon saved is printed unchanged.

`canvas-rgb scenes group brightness <scene> <group> <0-100>`

Sets one group's brightness, 0 to 100. The scene and the group are named by id or by name. With `--json`, the scene the daemon saved is printed unchanged.

`canvas-rgb scenes group order <scene> <group>...`

Puts a scene's groups in a new order. Name every group of the scene once, by id or name. The scene is read, reordered and saved with the revision that was read, so a scene changed since is refused. With `--json`, the scene the daemon saved is printed unchanged.

The `scenes group` commands take no `--run` and change the scene, so a scene a run made and later changed through `scenes group` no longer matches what the run saved: a later `scenes delete --run` for it is refused as changed since the run saved it. Delete the scene in the app instead, or use `scenes delete --force`, which deletes a scene even though it changed since the run made it.

## chains

`canvas-rgb chains list`

Lists the chains: the resizable headers, with their state, length and parts. With `--json`, the API's answer is printed unchanged.

`canvas-rgb chains setup start <device> <zone>`

Starts a setup on one header: the header is raised to its maximum length and the lights are held while the parts are walked. The answer carries the session the other setup commands need. `commit`, `cancel` or `empty` ends the setup. A setup also cancels itself 6 seconds after it starts or after the last `light`, so send `light` again to keep it open.

`canvas-rgb chains setup light <device> <zone> --session <session> --run <start:count:color>...`

Shows colored runs on the header while its setup is open, and keeps the session alive. Each `--run` is `start:count:#rrggbb` by LED index inside the zone; `--run` repeats and at least one is required.

`canvas-rgb chains setup commit <device> <zone> --session <session> --part <name:leds[:copies]:kind>...`

Saves the parts in chain order, resizes the header to their total length and ends the setup. Each `--part` is `name:leds:kind`, or `name:leds:copies:kind` when the header shows this run more than once; the kind is `fan`, `strip` or `other`, and a part name holds no `:`. At least one part is required.

`canvas-rgb chains setup empty <device> <zone> --session <session>`

Ends the setup and records that nothing is plugged into the header. The header goes back to its earlier length and is driven black.

`canvas-rgb chains setup cancel <device> <zone> --session <session>`

Ends the setup and puts the header's earlier length and the scene back.

With `--json`, every `chains` command prints the API's answer unchanged.

## stacks

`canvas-rgb stacks list`

Lists the saved stacks with their names, layer counts, HTML layer counts and ids. When a layer's effect is missing, the layer's id is listed after its stack, as `(missing <id>)`.

`canvas-rgb stacks show <stack>`

Shows one stack and what each of its layers is doing: its id, rev, each layer's effect, area, blend and opacity, and its status. `<stack>` is the id (`stack:<name>`) or the name.

`canvas-rgb stacks save <name> --from <file> [--run <run>]`

Saves a stack from a JSON file in the API's own shape, so `stacks show <x> --json > f.json`, an edit, then `save --from f.json` works; a show answer that wraps the stack under `stack` is accepted too. A new name is created and an existing one replaced. The `id` in the file must match the name you save to, so to save a copy under a new name, change `id` to `stack:<new name>` and remove `rev` (a file with a `rev` for a name that does not exist is refused and names removing `rev`). The command reads the stack first and sends the rev it read as `expected_rev`, unless the file carries its own rev, so a newer edit in the app is a 409 conflict and nothing is overwritten. `preview` and `import` are reserved stack names. With `--run`, the save is recorded in the run's record: a run may replace only a stack it made, and the old stack is copied into the run's folder first. Saving over a stack the run made but that has changed since the run saved it is refused, unless the `--from` document carries the stack's current `rev` (and, for a stack deleted and made again, that `rev` has passed the one the run saved); that save marks the stack as changed by someone else, so a later `stacks delete --run` refuses it for good.

`canvas-rgb stacks export <stack> --out <file>`

Exports a stack and every user HTML effect its layers and masks use into one `.canvas-stack.json` file. Device ids (which can carry a serial or location), device names, file paths, built-in effects, shipped stock effects and unrelated presets are left out. An existing output file is never overwritten. It lists your effects that go into the file; share a downloaded effect only if its author allows it. A copy of a built-in effect that you edited goes in under a new name. An export that an import would refuse is refused, with the reason.

`canvas-rgb stacks import <file> [--dry-run] [--name <name>] [--replace] [--rename-effect <from=to>]... [--replace-effects] [--remap-missing-areas] [--run <run>]`

Validates and imports a `.canvas-stack.json` stack file. It never plays the stack and never touches lights, scenes, fans or settings. `--dry-run` shows what would be imported, reused, renamed or missing without writing anything. A taken stack or effect name is refused unless you pass `--name`, `--replace`, `--rename-effect` (repeatable, `old.html=New Name`) or `--replace-effects`; an effect already installed with identical bytes is reused. `--remap-missing-areas` turns device or zone areas not on this PC into whole canvas. The stack is saved last, so an import that fails leaves your stacks as they were. A replaced effect waits in the effects folder as `<file>.before-import` while the import runs; if the app stops halfway it stays there, and renaming it to `<file>` brings it back. Replacing something that is playing changes the lights at once. Your presets stay: a preset in the file with a name you have, and other values, comes in under a new name. `--run` records the imported stack, effects and presets in the run's record; with it, `--replace` and `--replace-effects` write over only what the run made and nobody changed since, and keep a copy in the run's folder.

`canvas-rgb stacks delete <stack> [--force] --run <run> [--dry-run]`

Deletes a stack this run made. `--run` is required, and only a stack that run's record lists may be deleted. A stack whose content has changed since the run last saved it is refused — a matching `rev` is not enough, because a stack deleted and recreated under the same name can sit at the same `rev` with different content. The stack is copied into the run's folder before the delete. `--force` deletes it even though it changed, or even though a scene plays it, and that group goes dark. `--dry-run` runs the checks and deletes nothing.

`canvas-rgb stacks preview start --from <file> [--group <group>]`

Shows a stack on the builder's preview engine, which has no device output, so no light changes. `--group` names a group of the active scene by id; with no group the preview is one temporary group of every light. Each start makes a new session epoch and sends sequence 1; the answer carries the epoch. The preview has no lease: it stays until `stacks preview stop`, another preview replaces it, or the daemon restarts. When the daemon answers that the preview was not applied (another page owns it), the command prints the reason and exits 1.

`canvas-rgb stacks preview stop [--epoch <epoch>]`

Stops the preview, and says whether there was one. With `--epoch`, only the preview with that epoch stops; if another page owns the preview, nothing is stopped, the command says so and exits 1 (with `--json`, stdout carries the daemon's preview status). With no epoch it drops whatever preview is running.

## patterns

`canvas-rgb patterns list`

Lists the saved patterns with their names, LED counts, frame counts and ids.

`canvas-rgb patterns show <pattern>`

Shows one pattern: its id, rev, the LEDs it was built on, its motion, whether it loops, and each frame's color count, hold and transition. `<pattern>` is the id (`pattern:<name>`) or the name.

`canvas-rgb patterns save <name> --from <file> [--run <run>]`

Saves a pattern from a JSON file in the API's own shape, so `patterns show <x> --json > f.json`, an edit, then `save --from f.json` works. A new name is created and an existing one replaced. The `id` in the file must match the name you save to, so to save a copy under a new name, change `id` to `pattern:<new name>` and remove `rev` (a file with a `rev` for a name that does not exist is refused and names removing `rev`). The command reads the pattern first and sends the rev it read as `expected_rev`, unless the file carries its own rev, so a newer edit in the app is a 409 conflict and nothing is overwritten. With `--run`, the save is recorded in the run's record: a run may replace only a pattern it made, and the old pattern is copied into the run's folder first. Saving over a pattern the run made but that has changed since the run saved it is refused, unless the `--from` document carries the pattern's current `rev` (and, for a pattern deleted and made again, that `rev` has passed the one the run saved); that save marks the pattern as changed by someone else, so a later `patterns delete --run` refuses it for good.

`canvas-rgb patterns delete <pattern> [--force] --run <run> [--dry-run]`

Deletes a pattern this run made. `--run` is required, and only a pattern that run's record lists may be deleted. A pattern whose content has changed since the run last saved it is refused — a matching `rev` is not enough, because a pattern deleted and recreated under the same name can sit at the same `rev` with different content. The pattern is copied into the run's folder before the delete. `--force` deletes it even though it changed, or even though a scene plays it, and that group goes dark. `--dry-run` runs the checks and deletes nothing.

## output

`canvas-rgb output status`

Shows the output state: power, brightness and warmth.

`canvas-rgb output pause`

Pauses the lighting: black once, then the render loop stops.

`canvas-rgb output resume`

Resumes the lighting.

`canvas-rgb output brightness <0-100>`

Sets the output brightness, from 0 to 100, and saves it.

`canvas-rgb output warmth <kelvin|off>`

Sets the output warmth in kelvin (1800 to 6500), or `off`. `output brightness` and `output warmth` patch one field of the output and save it into Settings, bumping its rev; `settings set brightness=...` instead writes the whole Settings document back under the rev it read.

## fans

`canvas-rgb fans status`

Shows the fan headers, the temperatures and the active profile.

`canvas-rgb fans profile [<name>]`

With a name, switches to that fan profile. With no name, prints the profile in force.

`canvas-rgb fans set <header> [--bios] [--fixed <percent>] [--curve <source>] [--point <temp>:<percent>]...`

Sets one header's mode. Give exactly one of `--bios`, `--fixed` or `--curve`. The curve's source is `cpu`, `gpu` or `board:<name>`, with the name `fans status` shows, and `--point` repeats once per point, 2 to 8 points in rising temperature. The change is saved in the active profile, and the command prints that profile's name. The daemon and the service hold the floors and refuse a speed or a curve outside them.

`canvas-rgb fans profile-show <name>`

Shows one saved fan profile: every header it sets, with a curve's points written out. Headers it does not list stay on BIOS. With `--json` the answer can be edited and given back to `profile-save --from`.

`canvas-rgb fans profile-save <name> [--from <file>] [--run <run>]`

Creates or replaces a fan profile. A header that the save leaves out and the chip does not report right now (no chip, no graphics card, or a header it does not have) keeps the saved profile's entry; a reported header is changed or removed as the save says. `--from` reads a JSON file with `name`, `headers` and `rev`, as `fans profile-show --json` prints it; a `rev` older than the saved one is a conflict and nothing is written. To save it under a new name, change `name` and remove `rev` (a file with a `rev` for a name that does not exist is refused and names removing `rev`). With no `--from`, the profile is a copy of the current one. With `--run`, saving over a profile that run did not make is refused, and saving over a profile the run made but that has changed since the run saved it is refused unless the `--from` document carries the profile's current `rev` (and, for a profile deleted and made again, that `rev` has passed the one the run saved); either refusal changes nothing, and a run-made profile is copied into the run's folder before a save over it. A successful `--run` save records the profile the run saved, with a fingerprint of its content taken from the daemon's answer, so that run can delete it later.

`canvas-rgb fans profile-delete <name> --run <run> [--dry-run]`

Deletes a fan profile this run saved, after copying it into the run's folder. `--run` is the run that saved it. The delete is refused when the profile's content has changed since the run saved it. `--dry-run` runs the checks and saves nothing. The daemon refuses to delete the active profile or the last one.

`canvas-rgb fans profile-rename <name> <new name> [--dry-run]`

Renames one saved fan profile in one step: the active profile stays active under its new name, header entries for headers the chip does not report now stay in the profile, and when the fan service refuses the push nothing changes. A new name another profile already has is refused, and the rename names the profile's current revision, so a profile another window saved first is a conflict and nothing is renamed. It takes no `--run`: it may rename a profile a person made. `--dry-run` runs the checks and saves nothing.

`canvas-rgb fans hot [--cpu <c|auto>] [--gpu <c|auto>] [--board <c|auto>]`

Sets the temperatures not to exceed, in degrees C; `auto` returns one to its automatic value. A limit you do not name stays as it is.

`canvas-rgb fans gpu-without-board <on|off>`

An advanced setting, off by default, for a PC whose graphics card answers but whose motherboard fan chip does not (the PawnIO driver is missing, or the board has no supported chip). `on` lets curves, fixed speeds and profiles drive the graphics fans as they would beside the chip; a fixed speed is watched against the graphics card's own temperature, and goes back to automatic if that reading is lost. `off` hands the graphics fans back to automatic at once. It never unlocks motherboard headers and changes nothing when the chip is there.

`canvas-rgb fans availability <header> <shown|hidden|auto>`

Says whether a header is on your board. `hidden` is "not on my board", `shown` is "show anyway" and `auto` leaves it to the board's own list.

`canvas-rgb fans test`

Tests which fans canvas-rgb can control on a listed motherboard. Asks Windows for permission first, then speeds up one fan at a time and asks which one you heard. Refuses with exit code 2 when input is not a terminal, or with `--json` or `--run`.

`canvas-rgb fans test status`

Shows the progress and results of the running or most recent fan test.

`canvas-rgb fans test cancel`

Stops a running fan test and saves nothing.

## displays

`canvas-rgb displays list`

Lists numeric displays, their saved config and what they show now.

`canvas-rgb displays set <id> [--source <s>] [--unit <u>] [--decimals <n>] [--blink-above <v|off>]`

Saves what a numeric display shows. The id must be one `displays list` knows (found now, or with a saved config); any other id is refused and nothing is changed, except that the display list can be empty right after a start, and then a `--source` goes through with a default config. On a display that already has a saved config, any flag not given keeps its value. `--source` takes `cpu-temp`, `gpu-temp`, `board-temp:<sensor>`, `fan-rpm:<header>`, `fixed:<value>` or `api`. `--unit` takes `celsius` (`c`) or `fahrenheit` (`f`). `--decimals` is `0` or `1`. A `fan-rpm` source takes `0`, and gets it when the flag is not given. `--blink-above` blinks while the shown value is at or above that number, or takes `off` to stop blinking.

`canvas-rgb displays delete <id>`

Removes a display's saved config, stops writing and closes the device so its vendor app can take it back.

`canvas-rgb displays value <id> [<number>] [--clear]`

Sets the number shown on a display using the `api` source, or clears it with `--clear` (sends `value: null`; the display holds what it shows).

## peripherals

`canvas-rgb peripherals list`

Lists the peripherals the adapters see. An adapter is the part of canvas-rgb that talks to one kind of hardware.

`canvas-rgb peripherals show <id> [--fresh]`

Shows one peripheral: what it has, what it holds and what the daemon may do with it. With `--fresh` the daemon reads the device now for its values, instead of answering with the values it holds; a failed fresh read answers with empty values and the problem.

`canvas-rgb peripherals access <id> [--reads on|off] [--writes on|off]`

Turns reads and config writes on or off for one device. At least one of `--reads` or `--writes` is required; a call with neither is refused. `--reads` off means the daemon never opens it. `--writes` needs reads on.

`canvas-rgb peripherals set <id> --prop <key=value>...`

Writes settings to one peripheral. Each value is typed from the schema in `peripherals show`. `--prop` repeats and is required.

`canvas-rgb peripherals read <id>`

Shows the stage of a peripheral read that is running now (`idle`, `opening`, `waking` or `reading`).

`canvas-rgb peripherals create-profile <id> [--dry-run]`

Creates a first saved default profile on a controller whose fresh read shows a blank image. Saves and reads back a copy of what was on the controller before writing anything, then reads the new image back and restores the copy if anything does not match. With `--dry-run`, checks every precondition without saving a copy or writing to the controller. It saves to the store of the mode the controller is in (XInput or DirectInput). Keeping a DirectInput save through a power cycle and using it over Bluetooth come from reading the controller's firmware and are not yet tried on a controller. After a profile is saved, turn the controller off and on; the app checks the controller's image and says if it did not keep the last change; that note lasts until the app restarts.

## audio

`canvas-rgb audio list`

Lists audio endpoints and what the current audio source resolved to.

`canvas-rgb audio set <target>`

Picks the audio source. Pass `default` to follow the Windows default output, or an endpoint id or name. Names match without regard to case; an ambiguous name is refused and the matches are listed. When a connected device and the saved device that is not connected share a name, the connected one is picked.

`canvas-rgb audio test start [--listen]`

Starts a live audio test lease. A lease lasts 3 seconds unless it is read. Pass `--listen` to open a picked microphone or line-in input.

`canvas-rgb audio test status <lease>`

Reads and renews a running audio test lease. An unknown or expired lease returns status 410.

`canvas-rgb audio test stop <lease>`

Stops a running audio test lease and releases capture at once.

## preview

The live previews, read from the daemon. Each command stops by itself after `--frames` frames, 1 unless you say otherwise. A preview that sends nothing for 10 seconds ends with exit code 2.

`canvas-rgb preview effect --out <dir> [--frames <n>] [--stack]`

Saves pictures of the scene's first group that plays something, as `frame_00000.png` and up in `--out`. A file that is already there is not written over. `--stack` reads the stack preview, which no light shows. A pattern has no picture: when that first group plays one, the command ends after 10 seconds. Use `preview group` for another group, or `preview lights` for every LED. The editor's own live picture keeps running beside this command.

`canvas-rgb preview lights [--frames <n>]`

Prints the color of every LED, one line per light. With more than one frame, each frame starts with its number.

`canvas-rgb preview group <group> --out <dir> [--frames <n>]`

Saves pictures of one group of the active scene, named by its id or name. The daemon keeps one group preview open and the newest one wins, so this can interrupt the one open in the app.

## diag

`canvas-rgb diag check [--problem <kind>]`

Looks for the usual causes when something does not work: the background service, other RGB programs, OpenRGB, PawnIO, the devices and the saved settings. Each line says `Problem`, `OK` or `Could not tell`. It changes nothing, needs no administrator and works while canvas-rgb is not answering. `--problem` takes `service_down`, `lights_not_working`, `device_missing`, `fans_not_working` or `other`; without it every check runs.

`canvas-rgb diag readback`

Dumps the colors as the hardware reports them.

`canvas-rgb diag dump-frames --effect <id> --out <dir> [--frames <n>] [--fps <n>] [--width <n>] [--height <n>] [--prop <key=value>]...`

Renders frames locally, without the daemon. `--effect` takes a built-in effect id, such as `rainbow_wave`. An `html:` id answers `no effect with the id` because no daemon is there to read the effect file. `--frames` defaults to 60, `--fps` to 60, `--width` to 320 and `--height` to 200. `--prop` repeats to set a property.

`canvas-rgb diag bundle [--out <zip>] [--list]`

Zips the logs and the config. With no `--out` and a daemon running, the daemon writes the bundle and the command prints where it went. With `--out`, or when no daemon is running, the command writes it itself. Either way it goes to the app's own diagnostics folder: the path given to `--out` is not used, and the command prints where the zip is. A daemon that is up and refuses is an error, never a silent fallback to the local write. `--list` lists what a bundle would hold; when no daemon is running it reads locally. It cannot be given with `--out`.

`canvas-rgb diag fail-sensor <source> [--clear]`

Makes a temperature source look failed, as a safety test. The source is `cpu`, `gpu` or `board:<name>`. `--clear` removes a failure that was set earlier.

## config

`canvas-rgb config export <file>`

Exports the configuration as one JSON file. The file must not exist yet; an existing file is refused with an "already exists" error.

`canvas-rgb config import <file>`

Imports a file that `config export` wrote. It replaces every saved setting, scene, light, display, stack and pattern with the one the file carries. The file's fan profiles, active profile and hot limits replace the ones the fan service has. The fans stay as they were when the service is down or refuses the profiles, and when the file holds no fan settings, as every export made before 0.23.0 does; the command then says why. Export the current configuration first to keep a copy.

## update

`canvas-rgb update --file <installer> --sig <installer.sig>`

Asks the fan and update service, which runs as SYSTEM, to install a signed build with no permission prompt. Both flags are required. The command prints the signed version it started.

## settings

`canvas-rgb settings show`

Shows the settings, one per line, with the `rev` they were read at. With `--json`, the settings document is printed unchanged.

`canvas-rgb settings set [<key=value>...] [--from <file>]`

Changes settings. The keys are `fps`, `black_on_lock`, `on_quit`, `boot_color`, `brightness`, `power` and `warmth`. An unknown key is refused by name, with the known keys listed, before anything is sent. Only the named keys change; the whole document goes back with the `rev` it was read at, so a save from an older `rev` is refused as a conflict and nothing is written. `boot_color` takes a color such as `#ff1000`, or `none` for black. With `--from`, the file holds the whole document as `settings show --json` prints it (the wrapped form under `settings` works too), and the `rev` in the file goes when it has one, else the `rev` just read. Give pairs or `--from`, not both.

## about

`canvas-rgb about [--report]`

Shows the build: version, commit, build date, operating system, service version and last exit. With `--report`, prints the shareable support report instead; it is scrubbed by the daemon and holds no serials, device ids or private paths.

## rollback

`canvas-rgb rollback [--settings before|keep] [--dry-run]`

Goes back to the version you had before the last update: it downloads that release's setup from GitHub, checks that the release key signed it for that version, and runs it. It works when the background service is not running, and needs an internet connection. Windows asks for permission. Once setup runs, the command says that setup takes over; setup closes the command when you have allowed it, and the earlier version opens when setup is done. `--settings before` puts back the settings and effects that version had before the update; `--settings keep` leaves them as they are now. Both copies are kept. It goes back to 0.26.0 at the earliest. When the last version change went down, it offers no earlier version until the next update. Without `--settings` it says what it can do, downloads nothing and exits with 2. `--dry-run` says what would happen and downloads nothing. It refuses while a canvas-rgb setup is running and from a window run as administrator. For scripts: `--dry-run --json` is reliable. Exit code 1 means going back did not start or did not finish, and the message says why. When setup closes the command, as it does when going back works, the exit code is -1, whether it works or not: when setup has ended, read the version with `canvas-rgb --version`.

If canvas-rgb will not start, open Command Prompt from the Start menu and run `canvas-rgb rollback`. If that fails too, download the older setup from the releases page and run it.

## safe-start

`canvas-rgb safe-start <on|off>`

Switches safe start on or off. The daemon restarts when that changes the mode; when the mode is already in force nothing happens, and the command says so.

## faults

`canvas-rgb faults dismiss <key>`

Hides a hardware note. The key is in `status --json`, under `faults`. A key that is not active is refused with the daemon's message.

`canvas-rgb faults restore <key>`

Shows a hidden hardware note again. The key is in `status --json`, under `faults`.

## setup

`canvas-rgb setup dismiss-zone-panel`

Dismisses the first-run "size your ARGB headers" panel.

`canvas-rgb setup complete`

Says the first-run onboarding is complete.

## quit

`canvas-rgb quit`

Quits the daemon. It applies the `on_quit` setting and ends. The daemon may close the connection as it answers; the command still exits 0 when the quit worked.
