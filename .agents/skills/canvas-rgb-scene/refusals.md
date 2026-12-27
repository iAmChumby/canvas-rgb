# Refusals of the canvas-rgb command line

Each row is a sentence the commands in `SKILL.md` print, what caused it and what to do next.
`{x}` marks a part that changes. Exit code 0 is done; 1 is a refusal or a 4xx answer; 2 is no
daemon, an untrusted listener, or no answer. Under `--json` a failed `scenes create`,
`scenes edit`, `scenes delete`, `effects import`, `effects check`, `effects source`,
`effects delete`, `effects preset list`, `effects preset save` or `effects preset delete`
prints one document,
`{"saved": false, "run": ..., "error": "<the sentence>"}`; read `error` and repeat it. Two
differ: `effects check` that found problems prints its report instead, with the reasons in
`problems` (and non-failing observations in `notes`), and `saved` is `true` when the change was made and only the run record failed. Every
failure also prints `error: <the sentence>` on stderr, and other commands under `--json` print
the API's error body, whole.

A failure can also carry the raw error behind the sentence: a second stderr line,
`details: <raw error>`, and under `--json` a `details` key beside `error`. It is for a problem
report. Do not read it out, and do not treat it as part of the sentence.

Repeat the sentence to the person word for word. Then do the next step.

## The daemon

| Sentence | Cause | Next step |
|---|---|---|
| `the daemon is not running (nothing answers on {url})`, or `canvas-rgb daemon not running` | canvas-rgb is not running. Nothing was sent. | Say "canvas-rgb is not running. Start it, then ask again." Stop. |
| `canvas-rgb daemon not running (port {port} is held by {name})`, or `canvas-rgb sends its API token only to a loopback address such as http://127.0.0.1:9430, not to {base}` | Something other than the canvas-rgb daemon holds the port, or `--api` points off this machine. The token was not sent. | Repeat the sentence and stop. Never retry with another `--api`, port or token. |
| `the daemon did not answer within {limit} ({base})` | The connection was made and no answer came. A write may have happened. | The outcome is UNKNOWN. Run `canvas-rgb scenes list --json` and `canvas-rgb effects list` and look before you retry. |
| `the API returned 503: this request did not finish within {seconds} seconds and was given up on` | The daemon gave up on the request at its time bound (#636). What the request may have done first is UNKNOWN for a write: the bound drops the handler, but work it had already put on a task of its own (a chain commit, a readback) keeps running. | Run `canvas-rgb scenes list --json` and `canvas-rgb effects list` and look before you retry. If it keeps happening, say so and stop; the daemon may be wedged. |
| `the API returned 503: the daemon is already serving {count} requests; try again shortly` | The daemon is at its concurrency limit (#636). Nothing was sent to a handler, so nothing changed. | Wait a few seconds and run the same command again. |
| `the running canvas-rgb is version {reported}, older than this command line's {own}: restart canvas-rgb, then try again; nothing was changed.`, or `the running canvas-rgb reported no version, and this command line is version {own}: restart canvas-rgb, then try again; nothing was changed.`, or `the running canvas-rgb reported version "{reported}", which cannot be read, and this command line is version {own}: restart canvas-rgb, then try again; nothing was changed.` | The app running in the background is older than the command line, so it would ignore the new request fields and write without them. | Tell the person to restart canvas-rgb. Do not restart it yourself. Run the command again after they say it is back. |

## Scenes

| Sentence | Cause | Next step |
|---|---|---|
| `a scene named "{name}" already exists (id {id}); pick another name` | A scene has that name, in any letter case. | Retry with "{name} 2" and tell the person. |
| `the API returned 422: A scene runs 2 HTML effects at a time. This one has 3. Move one to another scene.` (the numbers are the daemon's) | More groups play HTML effects than a scene may run. | Move one group to a built-in effect, say which, and dry-run again. |
| `the API returned 422: light {id} is in more than one group` | A light is in two groups. | Remove it from one group and dry-run again. |
| `the API returned 422: there is no light {id}` | A member id is not in `lights list`. | Copy ids from `canvas-rgb lights list --json` and dry-run again. |
| `the API returned 422: a scene's name is at most 40 characters` | The scene name is too long. | Shorten it. |
| ``the API returned 409: this scene was changed in another window; its current state is in `scene` (scene {id} is at rev {n} now)`` | The scene changed after the edit read it. Nothing was saved. | Run `canvas-rgb scenes list --json`, rebuild the groups from the current scene, dry-run, and retry once. Say "Changed in another window. Nothing changed." |
| `{file} is over 1 MiB, more than a groups file may hold` | The groups file is too big. | Shrink it. |
| `no scene is named {name}` followed by the list of scenes | The name matches no scene. | Use an id or name from the list. |
| `this was a dry run, but the daemon says it saved the scene` | The daemon contradicted a dry run. | Run `canvas-rgb scenes list --json`. Report UNKNOWN until it shows what is saved. |
| `the daemon did not say whether it saved: this was a dry run, so it may have saved the scene; check canvas-rgb scenes list` | The answer has no `saved` field. | Run `canvas-rgb scenes list --json` and look before you create. |
| `the daemon says it did not save the scene` | A real write was answered `saved: false`. | The scene does not exist. Dry-run and try once more, or report it. |
| `the scene {id} was created, but its run record could not be written: {error}` (also `was saved` for an edit, `was deleted` for a delete) | The write happened; the record did not. The scene now has no guard. | Tell the person the scene exists and its id. Do not try to delete it by command. The person can remove it in the Scenes view. |
| `could not write the run record at {path}: {error}; nothing was sent` | The record's folder is not writable. Nothing was sent. | Say so and stop. |

## The run record

| Sentence | Cause | Next step |
|---|---|---|
| `{id} was not made by run {run}; nothing changed` | `edit` or `delete` of something this run did not make. Nothing was touched. | Leave it. Say it is not yours to change; the person can use the editor. |
| `{id} was not made by run {run}; nothing changed. Run {run} holds writes with no known outcome: {op} {scene}, {op} {scene}.` | As above, and the run has a write whose outcome is UNKNOWN (a timeout or a 5xx). | Run `canvas-rgb scenes list --json` and `canvas-rgb effects list`. Report what the daemon shows, not what you sent. |
| `{id} was not recorded as made by run {run}, and a create of "{name}" by this run has no known outcome, so nothing was deleted; delete it in the app if it is the run's.` | The run's create may have succeeded but its answer was lost. The scene might be someone else's. | Do not force it. Tell the person the id and let them delete it in the Scenes view. |
| `no record of run {run}; nothing changed` | The record file is missing or unreadable. | Say "I have no record of run {run}; I will not delete anything." Stop. |
| `could not take the record of run {run}: another command is still using it; nothing was sent` | Another command of the same run held its record for over a minute. Nothing was sent. | Wait for that command to end, then run this one again. |
| `{run:?} is not a run id: use 1 to 64 characters of A-Z, a-z, 0-9, '.', '_' or '-', with no '..', no '.' first or last, and not a Windows device name such as con or nul` | The run id breaks the rule. Nothing was read or sent. | Pick a new id. Use it from the start of the work. |
| `{name} is the active scene. Switch first: canvas-rgb scenes set "{prior}"` | The scene is playing. | If the person asked for undo, run the `scenes set` it names, then delete again. Otherwise ask first. |
| `{name} changed since run {run} made it (rev {now}, was {then}); nothing deleted. Use --force to delete it anyway.` | Someone edited the scene after the run made it. | Do not use `--force`. Tell the person; they decide. |
| `{thing} changed since run {run} saved it; nothing deleted` — on scenes, stacks and patterns the sentence continues ` Use --force to delete it anyway.`; `{thing}` is the scene name, the stack or pattern id, `the fan profile {name}`, `the preset "{name}" of {effect}` or the effect id | The thing's content differs from what the run saved, at any `rev`: the person edited it, or it was deleted and recreated under the same name. Nothing was deleted. `--dry-run` refuses the same way. | Do not use `--force` and do not retry. Tell the person; they decide. The thing stays. |
| `{thing} changed since run {run} saved it; nothing changed` (a save over what the run made: a stack, pattern or fan profile save, an effect `import --replace`, or `effects preset replace`) | The thing changed since the run saved it, and the write would have overwritten the person's change. Nothing was changed. A stack, pattern or fan profile save whose `--from` document carries the thing's current `rev` is allowed, unless the thing was deleted and made again and its `rev` has not passed the one the run saved, and that save marks the thing as changed by someone else, so a later run delete refuses it for good. | Leave it. Tell the person the sentence. Do not save over it. |
| `could not read the source of {effect}; nothing deleted` or `could not read the source of {effect}; nothing changed` | The daemon sent no source for the effect, so nothing says it is still what the run imported. | Leave the effect. Tell the person. |
| `the fan profile {name} was not made by run {run}; nothing changed` | `fans profile-save --run` over a profile this run did not make. Nothing was changed. | Leave it. The person saves profiles in the app. |

## Effects and presets

| Sentence | Cause | Next step |
|---|---|---|
| `{made} has the user presets {names} that are not what run {run} saved; nothing deleted. Use --keep-presets to delete the effect and keep them.` | `effects delete --run` would have taken presets with the effect that this run did not save, or that changed since the run saved them. Nothing was deleted. | Leave the effect, or ask the person first. Do not add `--keep-presets` on your own. |
| `{id} is played by the scene "A"; nothing deleted. Move those groups to another effect first.` or `{id} is played by the scenes "A", "B"; nothing deleted. Move those groups to another effect first.` | A scene plays the effect. | Delete or edit those scenes away first (they are this run's, so `scenes delete --run`), then delete the effect. |
| `{id} is a layer or a mask of the stack "A"; nothing deleted. Change those layers to another effect first.` or `{id} is a layer or a mask of the stacks "A", "B"; nothing deleted. Change those layers to another effect first.` | A saved stack uses the effect as a layer, or as a layer's mask. This skill makes no stacks, so the stack is the person's. | Say the sentence and leave the effect. The person changes the stack in the editor. |
| `{effect} has starting values or a favorite mark set since run {run} imported it; nothing deleted. Whoever set them can delete it in the app.` | Someone set the effect up after the import, and the delete would clear that. Nothing was deleted. | Leave the effect. Tell the person. |
| `could not read the effect's settings; nothing deleted: {error}` | The daemon's answer for the effect could not be read, so nothing says whether someone set it up. | Leave the effect. Say that its settings could not be read. |
| `could not read the effect's presets; nothing deleted` | The daemon's answer for the effect carried no readable list of presets, so the copy a delete takes first could not be made. The effect is still there. | Leave the effect. Say that its presets could not be read. |
| `could not read the effect's presets; nothing changed` | The same, on `effects preset list`. | Say the sentence. The presets of that effect are UNKNOWN. |
| `the daemon sent no source for {effect}; nothing changed` | The daemon's answer for the effect's source carried no source, so the copy could not be made. The effect is still there. | Leave the effect. |
| `the daemon sent no source for {effect}` | `effects source` got an answer with no source. | Check the id with `canvas-rgb effects list`. |
| `could not read {file}: {error}` | The file could not be opened or read. Nothing was sent. | Check the path, then run the command again. |
| `{file} is over 1048576 bytes, more than an effect file may hold` | `effects import` or `effects check` read the file over the cap of 1048576 bytes. Nothing was sent. | Shrink the file and run the command again. |
| `{file} is not text (UTF-8)` | The file is not UTF-8 text. Nothing was sent. | Save the file as UTF-8 text. |
| `{file} has no file name` | The path ends in `..` or names a root, so it has no file name in it. | Give the file's path. |
| `{path} already exists; pick another file name` | `effects source --out` never writes over a file. | Use a new file name. |
| `could not create {path}: {error}` or `could not write {path}: {error}` | The output file could not be written (a folder that is not there, a disk that is full). | Fix the path or the disk, then run the command again. |
| `the API returned 409: An effect is already called {name}. Give yours another one with --name, for example --name "My effect".` | `effects import` of a file, or with a `--name`, under a name another effect has. Nothing was saved. | Import it again with `--name` and a new name. |
| `the API returned 409: {file_name} is already installed; ask for a replace to overwrite it` | `effects import` of a file whose effect already exists, without `--replace`. Nothing was saved. | Pick a new file name and import again. Never pass `--replace`, and do not ask the person for a replace; the run's rule is in `SKILL.md` step 3. |
| `the API returned 409: {file_name} appeared while the effect was being imported; ask for a replace to overwrite it` | The file appeared between the check and the write. Nothing was saved. | Pick a new file name and import again. |
| `the API returned 422: the effect does not parse: {error}` | The daemon parsed the file and refused it. Nothing was saved. | Fix the file with the `canvas-rgb-effect` skill and import it again. |
| `the API returned 422: the file name is too long: {units} UTF-16 units; the limit for a new effect is 219...` | A new effect's file name is longer than the file system can hold (over 219 characters), so nothing was saved. A file already in the folder with a longer name still opens, plays and deletes. | Give the file a shorter name and import it again. |
| `{id} was not made by run {run}; nothing changed` (from `effects import --replace`) | `effects import --replace` of an effect this run did not import. With `--run` a replace may only overwrite an effect that same run imported. | Import the file under a new name instead. |
| `{file_name} is in the effects folder but not among the effects the daemon lists, so it cannot be compared with what run {run} imported; nothing changed` | `effects import --replace --run` met a file that does not load, or was added a moment ago. It may be the person's, or the run's own file changed since. Nothing was changed. | Import the file under a new name instead. |
| `the daemon's answer named no effect, so {file_name} is not in the run record; check canvas-rgb effects list` | The daemon's answer named no effect, so the run record has no entry for it. The import may have happened. | Run `canvas-rgb effects list` and look. Report UNKNOWN until it shows. |
| `the effect {id} was imported, but its run record could not be written: {error}` or `the effect {id} was deleted, but its run record could not be written: {error}` | The write happened; the record did not. The effect has no guard. | Tell the person the effect exists and its id. Do not try to delete it by command. The person can remove it in the app. |
| `the preset "{name}" of {effect} was saved, but its run record could not be written: {error}` or `the preset "{name}" of {effect} was deleted, but its run record could not be written: {error}` | The write happened; the record did not. The preset has no guard. | Tell the person the preset exists. Do not try to delete it by command. |
| `the preset "{name}" of {effect} was not made by run {run}; nothing changed` | The run did not save that preset. | Leave it. |
| `{effect} has no preset of yours named "{name}"; nothing changed` | No preset of that name. | Run `canvas-rgb effects preset list {effect} --json`. |
| `the API returned 409: {name} is already a preset of this effect` | `effects preset save` met a name that exists, a built-in preset's too. Nothing was overwritten. | Pick a new name. |
| `the API returned 422: a preset name is at most 40 characters` | The preset name is too long. | Shorten it. |
| `{arg:?} is not a key=value pair` | A `--prop` has no `=`. The value is printed in quotes. | Write `--prop key=value`. |
| `{arg:?} has no property name before the =` | A `--prop` starts with `=`. The value is printed in quotes. | Write `--prop key=value`. |
| `--prop {key} is given twice; give each property once` | A key repeats. | Give it once. |
| `{key} is not a property of this effect` | The effect has no such property. | Read the property names from `canvas-rgb effects check <file>` or `effects list`. |
| `--prop {key}: {rule}` | The value breaks the property's range or kind. | Follow the rule it states. |
| `the daemon's schema for {key} carries no kind, so --prop {key} cannot be checked` | The daemon's schema for that key names no kind, so the value cannot be checked. | Do not set that property. Say the sentence. |
| `the daemon's schema for {key} carries a kind this command cannot read: {error}` | The daemon's schema for that key has a kind this command line does not know. | Do not set that property. Say the sentence. |
| `the API returned 404: no effect with the id or name {id}` or `the API returned 404: no user effect with the id {id}` | The daemon has no effect with that id. | Read the ids from `canvas-rgb effects list`. |
