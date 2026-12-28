# Unreadable and damaged saved files (`cause:unreadable-file`)

A saved file that cannot be read or parsed at load must never cause the app to silently delete data in it or in another file that refers to it.

Earlier unreadable-file entries (where missing, empty, unreadable, and damaged files are told apart, damaged files are copied aside as `*.corrupt`, and saves refuse over unreadable or newer-schema files) live in [unchecked-state.md](unchecked-state.md).

## Issues in this class

- [#1113](https://github.com/iAmChumby/canvas-rgb/issues/1113): when `lights.json` was damaged, the first start copied it aside and rebuilt whole-zone lights from the devices; on the second start, `lights.json` was no longer empty, so `repair` in `crates/canvas-daemon/src/scenes.rs` dropped every split light and chain light from `scenes.json` and saved over it. Fixed in `crates/canvas-daemon/src/storage.rs` and `crates/canvas-daemon/src/scenes.rs` by writing `lights-rebuilt.json` (naming the `.corrupt` copy) atomically beside the rebuilt `lights.json`, keeping unknown scene members via `repair_keeping_unknown` and re-raising `FaultKind::SavedFileSetAside` while unknown members remain, and clearing the marker once every member is known again. An unreadable `lights-rebuilt.json` also keeps unknown members rather than dropping them. Deleting a light (`crates/canvas-daemon/src/api/lights.rs`) removes that light by its id and keeps every other member, also one that names no light.
  - Tests: `a_damaged_lights_file_does_not_drop_split_lights_and_chains_from_scenes` (`crates/canvas-daemon/tests/scenes.rs`), `a_rebuilt_lights_file_keeps_unknown_members_and_re_raises_the_note_until_resolved`, `an_unreadable_rebuilt_marker_keeps_unknown_members`, `normal_repair_without_rebuilt_marker_still_drops_unknown_members` (`crates/canvas-daemon/src/storage.rs`), `deleting_a_light_keeps_the_lights_a_damaged_file_lost` (`crates/canvas-daemon/tests/lights.rs`).

## Sibling audit (#1113)

- `effects.json` (saved values, presets, favorites): referenced by effect id; missing/damaged `effects.json` is quarantined and defaults load. Nothing drops effect ids from `scenes.json` or `stacks.json` on rebuild.
- `stacks.json`: referenced by `scenes.json` (`stack:<id>`) and `effects.json` (presets/favorites). `loaded_layers` in `crates/canvas-daemon/src/stacks.rs` keeps layers and masks whose effect ids do not resolve. When `stacks.json` is damaged, scenes and `effects.json` keep their references.
- `patterns.json`: referenced by `scenes.json` (`pattern:<id>`), `stacks.json` layers, and `effects.json`. Nothing drops `pattern:<id>` references from scenes, stacks, or `effects.json` when `patterns.json` is quarantined or rebuilt.
- `displays.json`: nothing outside `displays.json` references display configs; damaged files are quarantined with a note.
- `zones.json`: custom LED counts referenced by device/zone; `sync_lights` ignores `led_count == 0` and never removes lights, and `scenes::repair` checks `lights.json`, not `zones.json`.
- `fans.toml` and `fans.last.toml` (fan profiles): nothing outside `fans.toml` references a fan profile name; damaged `fans.toml` is copied aside by `canvas-svc` (`set_aside_unreadable` in `crates/canvas-svc/src/app.rs`).
- `peripherals.json`: nothing outside `peripherals.json` references its entries.

## The rule

When a damaged file is rebuilt from defaults or hardware, anything that refers to entries that could not be rebuilt keeps those references until the person restores the file or removes them, and the app keeps showing the `SavedFileSetAside` note naming the `.corrupt` copy.
