//! canvas-rgbd internals, shared by the daemon and CLI binaries.

pub mod agent_run;
pub mod api;
pub mod auth;
pub mod bundle;
pub mod capture;
pub mod chain_plan;
pub mod chain_records;
pub mod cli;
pub mod composite;
pub mod conflict;
pub mod device_sync;
pub mod displays;
pub mod draft;
pub mod elevated;
pub mod epoch;
pub mod exit_log;
pub mod fakes;
pub mod faults;
pub mod first_run;
pub mod identify;
pub mod last_frame;
pub mod logging;
pub mod migration;
pub mod openrgb_supervisor;
pub mod paths;
pub mod pattern_effect;
pub mod patterns;
/// The owner check every client runs before it sends the API token: one implementation, shared
/// with the tray through `canvas-client`.
pub use canvas_client::peer;
pub mod peripherals;
pub mod pipe_client;
pub mod power;
pub mod scene_migration;
pub mod scene_move;
pub mod scenes;
pub mod scrub;
pub mod preview;
pub mod state;
pub mod stack;
pub mod store_io;
pub mod stacks;
pub mod storage;
pub mod strip_read_guard;
pub mod thumbnail;
pub mod tile_store;
pub mod transient;
pub mod token;
pub mod unit;
pub mod untested;
pub mod user_effects;
pub mod version_backup;
pub mod writer;

#[cfg(test)]
pub(crate) mod test_logs;

use std::sync::Arc;

use crate::state::App;

/// The builder one layer of a stack is built with: the lights' builder, which refuses a `stack:`
/// id outright so a stack can never contain a stack (D95.4.8), and a `pattern:` id, because a
/// pattern cannot be a layer yet.
pub fn leaf_builder(user: &Arc<user_effects::UserEffects>) -> crate::stack::LeafBuilder {
    let user = Arc::clone(user);
    Arc::new(move |id: &str| {
        if id.starts_with(canvas_proto::stack::STACK_ID_PREFIX) {
            return Err(format!(
                "{id} is a stack, and a stack cannot contain a stack"
            ));
        }
        if id.starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX) {
            return Err(format!(
                "{id} is a pattern, and a pattern cannot be a layer of a stack"
            ));
        }
        match user.create(id) {
            Some(made) => made,
            None => canvas_effects::create(id).ok_or_else(|| format!("no effect with the id {id}")),
        }
    })
}

/// The builder a stack's library tile is built from: the same leaf rule, with the tile's fixed
/// seed, so a layer draws the tile's own picture (D95.4.10). A layer's build says whether it ran
/// out of its load budget, so the tile path can give the tile up rather than cache a picture
/// without that layer (#58).
pub fn tile_leaf_builder(user: &Arc<user_effects::UserEffects>) -> crate::stack::TileLeafBuilder {
    let user = Arc::clone(user);
    Arc::new(move |id: &str| {
        if id.starts_with(canvas_proto::stack::STACK_ID_PREFIX) {
            return Err(crate::thumbnail::BuildError::plain(format!(
                "{id} is a stack, and a stack cannot contain a stack"
            )));
        }
        if id.starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX) {
            return Err(crate::thumbnail::BuildError::plain(format!(
                "{id} is a pattern, and a pattern cannot be a layer of a stack"
            )));
        }
        match user.create_for_tile(id) {
            Some(made) => made,
            None => canvas_effects::create(id)
                .ok_or_else(|| crate::thumbnail::BuildError::plain(format!("no effect with the id {id}"))),
        }
    })
}

/// A fresh instance of the effect with this id. User HTML effects (`html:<stem>`) come from
/// the effects folder, stacks (`stack:<name>`) from `stacks.json`, patterns (`pattern:<name>`)
/// from `patterns.json`, and everything else from the built-in registry.
///
/// `group` is the group the effect plays in: a stack resolves its layers in that group's
/// canvas. `None` when no group is running the effect (a preview, or a test of the effect alone).
///
/// Returns an error when the id is unknown or the effect fails to build.
pub fn create_effect(
    user: &Arc<user_effects::UserEffects>,
    stacks: &crate::stacks::Stacks,
    patterns: &crate::patterns::Patterns,
    id: &str,
    group: Option<&str>,
) -> Result<Box<dyn canvas_proto::traits::Effect>, String> {
    // A pattern is an effect with no picture: the engine reads its colours itself. A pattern a
    // scene still names but the file no longer holds is an error like a missing effect file, and
    // only that group goes dark.
    if id.starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX) {
        let pattern = patterns
            .get(id)
            .ok_or_else(|| format!("no pattern with the id {id}"))?;
        return Ok(Box::new(crate::pattern_effect::PatternEffect::new(pattern)));
    }
    if let Some(stack) = stacks.get(id) {
        let structure = crate::stack::structure_hash(&crate::stack::structure(&stack, &|id| {
            user.source_and_file_name(id).map(|(source, _)| source.to_string())
        }));
        let live = stacks.live_for(&stack, &structure);
        let mut effect = stacks.build_following(&stack, user, || {
            crate::stack::StackEffect::new(&stack, leaf_builder(user), Arc::clone(&live), stacks.areas())
                .with_clock(stacks.clock())
                .with_fps(stacks.fps_handle())
                .with_status_sink(stacks.status_sink())
        });
        if let Some(group) = group {
            effect = effect.with_group(group);
        }
        // The engine is about to run this stack: record the structure it was built from, so a
        // save-then-activate with the same structure reuses it instead of rebuilding.
        stacks.note_running(&stack.id, &structure, live, group);
        return Ok(Box::new(effect));
    }
    match user.create(id) {
        Some(made) => made,
        None => canvas_effects::create(id).ok_or_else(|| format!("no effect with the id {id}")),
    }
}

/// A fresh instance of the effect with this id, for a library tile.
///
/// The same effect the lights would run, but with a fixed seed: a tile is rendered again
/// and again, so it has to be the same picture every time. An HTML effect is built with
/// the seeded builder; a built-in one reads the seed from the properties the tile path
/// hands it (see [`crate::thumbnail::render`]). A stack is built from the seeded builders too,
/// with a live map of its own: a tile may render while another stack runs, and it touches
/// nothing that runs.
///
/// A pattern has no picture: its tile is its dots, drawn by the page from `built_on` and the
/// frame, so this answers an error and the tile route
/// refuses it rather than rendering a black picture.
pub fn create_effect_for_tile(
    user: &Arc<user_effects::UserEffects>,
    stacks: &crate::stacks::Stacks,
    id: &str,
) -> Result<Box<dyn canvas_proto::traits::Effect>, crate::thumbnail::BuildError> {
    if id.starts_with(canvas_proto::pattern::PATTERN_ID_PREFIX) {
        return Err(crate::thumbnail::BuildError::plain(format!(
            "{id} is a pattern: it has no picture, so it is drawn as its dots"
        )));
    }
    if let Some(stack) = stacks.get(id) {
        let live = Arc::new(std::sync::RwLock::new(crate::stack::LiveMap::from_stack(&stack, 1)));
        let (effect, timed_out) = crate::stack::StackEffect::new_for_tile(
            &stack,
            tile_leaf_builder(user),
            live,
            stacks.areas(),
        );
        // A layer whose build lost to the clock leaves the stack's picture different from the
        // one the stack draws, so the tile is given up and tried again later, exactly like a
        // user effect's tile whose load timed out (#58).
        if let Some(error) = timed_out {
            return Err(error);
        }
        let effect = effect.with_fps(stacks.fps_handle());
        return Ok(Box::new(effect));
    }
    match user.create_for_tile(id) {
        Some(made) => made,
        None => canvas_effects::create(id)
            .ok_or_else(|| crate::thumbnail::BuildError::plain(format!("no effect with the id {id}"))),
    }
}

/// A panic payload as text. Same rule as the engine's `panic_text`
/// (`crates/canvas-core/src/engine.rs`).
pub(crate) fn panic_payload_text(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with a payload that is not text".to_string()
    }
}

/// The builder a takeover makes its instances with: the effect with this id, built again for
/// each group the takeover lands on. A stack resolves its layers in that group's canvas.
pub fn takeover_builder(app: &Arc<App>, id: &str) -> crate::scenes::EffectBuilder {
    let app = Arc::clone(app);
    let id = id.to_string();
    Arc::new(move |group| {
        create_effect(&app.user_effects, &app.stacks, &app.patterns, &id, Some(group))
    })
}

/// Devices the app never writes to, and the question every writer asks (#393).
///
/// The rule lives in `canvas_adapters::drive`, so the service's boot paint and black paint read
/// the same one the daemon does (#413). The daemon's own places keep calling it by this name.
pub use canvas_adapters::drive::{is_driven, is_never_driven, NOT_DRIVEN};

/// How many of `devices` a solid paint reaches: connected, driven, with LEDs, and not the
/// controller rings (an [`identify::IdentifyGate::paint_solid`] leaves them out, #376).
/// The engine skips a sink with no LEDs, so counting every sink would report a write to a device
/// that got none (class `cause:unchecked-state`, #18).
pub fn solid_write_targets(devices: &[canvas_proto::DeviceInfo]) -> usize {
    devices
        .iter()
        .filter(|d| {
            d.connected
                && is_driven(&d.id)
                && d.led_count() > 0
                && !d.id.0.starts_with(canvas_adapters::eightbitdo_ultimate2::ring::RING_PREFIX)
        })
        .count()
}

/// The daemon's version, as reported by `/status`.
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(test)]
mod tests {
    use canvas_proto::DeviceId;

    fn device(id: &str, leds: u32, connected: bool) -> canvas_proto::DeviceInfo {
        use canvas_proto::device::{DeviceKind, ZoneInfo, ZoneKind};
        canvas_proto::DeviceInfo {
            id: DeviceId(id.into()),
            name: id.into(),
            vendor: String::new(),
            kind: DeviceKind::Motherboard,
            adapter: "openrgb".into(),
            adapter_index: 0,
            serial: String::new(),
            location: String::new(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "Zone".into(),
                kind: ZoneKind::Linear,
                led_count: leds,
                min_leds: leds,
                max_leds: leds,
                resizable: false,
            }],
            connected,
        }
    }

    /// `write_solid` skips a sink with no LEDs, so the "queued black for N devices" line counts
    /// only the devices it writes: not a zero-LED header, a disconnected device or a device that
    /// is never driven.
    #[test]
    fn the_solid_write_count_skips_devices_the_engine_skips() {
        let devices = vec![
            device("openrgb:a", 4, true),
            device("openrgb:empty-header", 0, true),
            device("openrgb:gone", 4, false),
            device(r"openrgb:HID#VID_3151&PID_4015&MI_02", 4, true),
            device("openrgb:b", 9, true),
            device("ring:8bitdo-ultimate-2", 24, true),
        ];
        assert_eq!(super::solid_write_targets(&devices), 2, "the rings are not painted");
        assert_eq!(super::solid_write_targets(&[device("openrgb:empty-header", 0, true)]), 0);
    }
}
