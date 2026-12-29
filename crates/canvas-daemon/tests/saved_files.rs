//! #909: every saved file goes through one load-and-save rule.
//!
//! The table below runs every kind of saved file through the same cases — damaged, locked with
//! share mode none, a leading UTF-8 byte-order mark, and non-text bytes — then a save. A damaged
//! or non-text file is copied aside as `*.corrupt` before the save replaces it; a locked file is
//! never written over, and the save refuses; a byte-order mark is skipped and the content loads.
//! Also: a save over the read cap is refused, and files in the released 0.24.0 format still load,
//! save and delete.

use canvas_daemon::agent_run::{read_file_at, record_path_in, RunRecord};
use canvas_daemon::chain_records::{
    read_intent, read_restore, write_intent, write_restore, IntentRecord, RestoreRecord,
};
use canvas_daemon::displays::{default_config, DisplaysFile, DISPLAYS_FILE, DISPLAYS_SCHEMA};
use canvas_daemon::patterns::Patterns;
use canvas_daemon::peripherals::{
    KeptValues, KeptValuesFile, PeripheralHub, PeripheralsFile, KEPT_FORMAT, KEPT_VALUES_FILE,
    PERIPHERALS_FILE,
};
use canvas_daemon::stacks::{KnownEffects, Stacks};
use canvas_daemon::state::App;
use canvas_daemon::storage::{self, Store};
use canvas_proto::config::{
    ConfigFile, EffectsFile, FansFile, ZonesFile, CONFIG_FILE, CONFIG_SCHEMA, EFFECTS_FILE,
    EFFECTS_SCHEMA, ZONES_FILE, ZONES_SCHEMA,
};
use canvas_proto::device::{DeviceId, DeviceKind};
use canvas_proto::pattern::{
    BuiltOn, Frame, Motion, Pattern, PatternsFile, PATTERNS_FILE, PATTERNS_SCHEMA, PATTERN_LEDS_MAX,
};
use canvas_proto::peripheral::PeripheralAccess;
use canvas_proto::props::{PropValue, Props};
use canvas_proto::scene::{
    Arrangement, LightsFile, ScenesFile, CHAIN_INTENT_FILE, CHAIN_RESTORE_FILE, LIGHTS_FILE,
    SCENES_FILE,
};
use canvas_proto::stack::{
    BlendMode, LayerArea, Stack, StackFile, StackLayer, STACKS_FILE, STACKS_SCHEMA,
};
use canvas_proto::Rgb8;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const BOM: &[u8; 3] = b"\xEF\xBB\xBF";
const NON_TEXT: &[u8] = &[0xFF, 0xFE, 0x00, 0x01, 0x80, 0xC3, 0x28];

static HOMES: AtomicUsize = AtomicUsize::new(0);

struct TempHome(PathBuf);

impl TempHome {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-saved-{tag}-{}-{}",
            std::process::id(),
            HOMES.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Config,
    Zones,
    Effects,
    Displays,
    Peripherals,
    PeripheralValues,
    FansLast,
    Lights,
    Scenes,
    Stacks,
    Patterns,
    ChainRestore,
    ChainIntent,
    AgentRun,
}

impl Kind {
    const ALL: [Kind; 14] = [
        Kind::Config,
        Kind::Zones,
        Kind::Effects,
        Kind::Displays,
        Kind::Peripherals,
        Kind::PeripheralValues,
        Kind::FansLast,
        Kind::Lights,
        Kind::Scenes,
        Kind::Stacks,
        Kind::Patterns,
        Kind::ChainRestore,
        Kind::ChainIntent,
        Kind::AgentRun,
    ];

    /// The file the kind writes, relative to the home folder.
    fn file(self) -> &'static str {
        match self {
            Kind::Config => CONFIG_FILE,
            Kind::Zones => ZONES_FILE,
            Kind::Effects => EFFECTS_FILE,
            Kind::Displays => DISPLAYS_FILE,
            Kind::Peripherals => PERIPHERALS_FILE,
            Kind::PeripheralValues => KEPT_VALUES_FILE,
            Kind::FansLast => storage::FANS_LAST_FILE,
            Kind::Lights => LIGHTS_FILE,
            Kind::Scenes => SCENES_FILE,
            Kind::Stacks => STACKS_FILE,
            Kind::Patterns => PATTERNS_FILE,
            Kind::ChainRestore => CHAIN_RESTORE_FILE,
            Kind::ChainIntent => CHAIN_INTENT_FILE,
            Kind::AgentRun => "agent-runs/run1.json",
        }
    }
}

fn pattern_file(name: &str, leds: u32, frames: usize) -> Vec<u8> {
    let colors = vec![Rgb8::new(255, 0, 0); leds as usize];
    let pattern = Pattern {
        rev: 0,
        id: format!("pattern:{name}"),
        built_on: BuiltOn {
            led_count: leds,
            arrangement: Arrangement::Ring,
            grid: None,
            extra: Default::default(),
        },
        frames: (0..frames)
            .map(|_| Frame {
                colors: colors.clone(),
                hold: 0,
                transition: None,
                extra: Default::default(),
            })
            .collect(),
        motion: Motion::none(),
        playback: None,
        extra: Default::default(),
    };
    serde_json::to_vec_pretty(&PatternsFile {
        schema_version: PATTERNS_SCHEMA,
        patterns: vec![pattern],
        extra: Default::default(),
    })
    .unwrap()
}

fn stack_layer() -> StackLayer {
    StackLayer {
        id: "l1".into(),
        name: "Base".into(),
        effect: "solid".into(),
        props: Default::default(),
        area: LayerArea::Canvas,
        blend: BlendMode::Normal,
        opacity: 100,
        visible: true,
        mask: None,
        extra: Default::default(),
    }
}

fn stack_file() -> Vec<u8> {
    serde_json::to_vec_pretty(&StackFile {
        schema_version: STACKS_SCHEMA,
        stacks: vec![Stack {
            rev: 1,
            id: "stack:Marker".into(),
            layers: vec![stack_layer()],
            extra: Default::default(),
        }],
        extra: Default::default(),
    })
    .unwrap()
}

fn known_effects() -> KnownEffects {
    let schemas: Vec<_> = canvas_effects::registry()
        .into_iter()
        .map(|f| f().schema())
        .collect();
    KnownEffects::from_schemas(&schemas)
}

fn scene_pair() -> (LightsFile, ScenesFile) {
    let (mut lights, mut scenes) =
        crate::common::a_scene("solid", &canvas_proto::props::Props::new());
    lights.lights[0].name = Some("Desk".into());
    scenes.scenes[0].name = "MarkerScene".into();
    (lights, scenes)
}

fn device() -> canvas_proto::device::DeviceInfo {
    crate::common::device("x", DeviceKind::Keyboard, 12)
}

/// Writes the valid files a kind starts from (and the files it belongs with) and returns the
/// bytes of its own file.
fn seed(kind: Kind, home: &Path) -> Vec<u8> {
    let write = |name: &str, bytes: &[u8]| {
        let path = home.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    match kind {
        Kind::Config => {
            let mut config = ConfigFile::default();
            config.settings.fps = 45;
            let bytes = toml::to_string_pretty(&config).unwrap().into_bytes();
            write(CONFIG_FILE, &bytes);
            bytes
        }
        Kind::Zones => {
            let zones = ZonesFile {
                schema_version: ZONES_SCHEMA,
                sizes: [(
                    "openrgb:board".to_string(),
                    [(0u32, 77u32)].into_iter().collect(),
                )]
                .into_iter()
                .collect(),
                extra: Default::default(),
            };
            let bytes = serde_json::to_vec_pretty(&zones).unwrap();
            write(ZONES_FILE, &bytes);
            bytes
        }
        Kind::Effects => {
            let effects = EffectsFile {
                schema_version: EFFECTS_SCHEMA,
                saved: Default::default(),
                presets: Default::default(),
                favorites: vec!["marker-effect".into()],
                extra: Default::default(),
            };
            let bytes = serde_json::to_vec_pretty(&effects).unwrap();
            write(EFFECTS_FILE, &bytes);
            bytes
        }
        Kind::Displays => {
            let displays = DisplaysFile {
                schema_version: DISPLAYS_SCHEMA,
                displays: vec![default_config(DeviceId("openrgb:board".into()))],
                extra: Default::default(),
            };
            let bytes = serde_json::to_vec_pretty(&displays).unwrap();
            write(DISPLAYS_FILE, &bytes);
            bytes
        }
        Kind::Peripherals => {
            let mut peripherals = PeripheralsFile::default();
            peripherals.set(
                &DeviceId("fake:pad".into()),
                PeripheralAccess {
                    reads: true,
                    writes: false,
                    extra: Default::default(),
                },
            );
            let bytes = serde_json::to_vec_pretty(&peripherals).unwrap();
            write(PERIPHERALS_FILE, &bytes);
            bytes
        }
        Kind::PeripheralValues => {
            let mut values = Props::new();
            values.insert("dpi-stage-1".into(), PropValue::Number(1234.0));
            let kept = KeptValues {
                adapter: "fake-peripheral".into(),
                read_at_ms: 1_700_000_000_000,
                read_from: None,
                mode: None,
                values,
            };
            let file = KeptValuesFile {
                format: KEPT_FORMAT,
                devices: [("fake-peripheral:0001:0001".to_string(), kept)]
                    .into_iter()
                    .collect(),
            };
            let bytes = serde_json::to_vec_pretty(&file).unwrap();
            write(KEPT_VALUES_FILE, &bytes);
            bytes
        }
        Kind::FansLast => {
            let fans = FansFile {
                floor_percent: 33,
                ..Default::default()
            };
            let bytes = toml::to_string_pretty(&fans).unwrap().into_bytes();
            write(storage::FANS_LAST_FILE, &bytes);
            bytes
        }
        Kind::Lights | Kind::Scenes => {
            let (lights, scenes) = scene_pair();
            let lights_bytes = serde_json::to_vec_pretty(&lights).unwrap();
            let scenes_bytes = serde_json::to_vec_pretty(&scenes).unwrap();
            write(LIGHTS_FILE, &lights_bytes);
            write(SCENES_FILE, &scenes_bytes);
            if matches!(kind, Kind::Lights) {
                lights_bytes
            } else {
                scenes_bytes
            }
        }
        Kind::Stacks => {
            let bytes = stack_file();
            write(STACKS_FILE, &bytes);
            bytes
        }
        Kind::Patterns => {
            let bytes = pattern_file("Marker", 12, 1);
            write(PATTERNS_FILE, &bytes);
            bytes
        }
        Kind::ChainRestore => {
            let record = RestoreRecord {
                device_id: DeviceId("openrgb:board".into()),
                zone_index: 0,
                leds: 48,
            };
            let bytes = serde_json::to_vec_pretty(&record).unwrap();
            write(CHAIN_RESTORE_FILE, &bytes);
            bytes
        }
        Kind::ChainIntent => {
            let record = IntentRecord {
                device_id: DeviceId("openrgb:board".into()),
                zone_index: 0,
                restore_leds: 48,
                final_leds: 120,
                snapshot: "20260101T120000-before-chain-setup".into(),
                files_restored: false,
            };
            let bytes = serde_json::to_vec_pretty(&record).unwrap();
            write(CHAIN_INTENT_FILE, &bytes);
            bytes
        }
        Kind::AgentRun => {
            let record = RunRecord::start(
                "run1",
                &serde_json::json!({"active": "gaming", "scenes": []}),
            );
            let bytes = serde_json::to_vec_pretty(&record).unwrap();
            write("agent-runs/run1.json", &bytes);
            bytes
        }
    }
}

struct Outcome {
    loaded: bool,
    saved: Result<(), String>,
}

/// Restarts on the file in `home`, reads whether the marker loaded, then saves a small change
/// through the kind's own save path.
fn load_and_save(kind: Kind, home: &Path) -> Outcome {
    match kind {
        Kind::Config => {
            let mut store = Store::load_from(home);
            let loaded = store.config.settings.fps == 45;
            store.config.settings.fps = 50;
            let saved = store.save_config().map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::Zones => {
            let store = Store::load_from(home);
            let loaded = store
                .zones
                .sizes
                .get("openrgb:board")
                .and_then(|z| z.get(&0))
                == Some(&77);
            let saved = store.save_zones().map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::Effects => {
            let store = Store::load_from(home);
            let loaded = store.effects.favorites.iter().any(|f| f == "marker-effect");
            let saved = store.save_effects().map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::Displays => {
            let store = Store::load_from(home);
            let loaded = store.displays.displays.len() == 1;
            let saved = store.save_displays().map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::Peripherals => {
            let store = Store::load_from(home);
            let loaded = store.peripherals.access(&DeviceId("fake:pad".into()))
                == (PeripheralAccess {
                    reads: true,
                    writes: false,
                    extra: Default::default(),
                });
            let saved = store.save_peripherals().map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::PeripheralValues => {
            let hub = PeripheralHub::with_home(Vec::new(), home);
            let loaded = hub
                .kept(&DeviceId("fake-peripheral:0001:0001".into()))
                .and_then(|props| props.get("dpi-stage-1").cloned())
                == Some(PropValue::Number(1234.0));
            let saved = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime for the hub's save")
                .block_on(hub.save_kept_now())
                .map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::FansLast => {
            let blocked = Store::load_from(home)
                .blocked
                .contains(storage::FANS_LAST_FILE);
            let loaded = storage::load_fans_last(home)
                .ok()
                .flatten()
                .is_some_and(|f| f.floor_percent == 33);
            let fans = FansFile {
                floor_percent: 40,
                ..Default::default()
            };
            let saved = storage::save_fans_last(home, &fans, blocked).map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::Lights => {
            let store = Store::load_from(home);
            let loaded = store
                .lights
                .lights
                .iter()
                .any(|l| l.name.as_deref() == Some("Desk"));
            let saved = store.save_lights().map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::Scenes => {
            let mut store = Store::load_from(home);
            let loaded = store.scenes.scenes.iter().any(|s| s.name == "MarkerScene");
            let saved = if store.scenes_pending.is_some() {
                if store.finish_scenes(&[device()]) {
                    Ok(())
                } else {
                    Err("the scenes could not be written".to_string())
                }
            } else {
                store.save_scenes().map_err(|e| e.to_string())
            };
            Outcome { loaded, saved }
        }
        Kind::Stacks => {
            let store = Stacks::new(home);
            let known = known_effects();
            store.reload_with(&known);
            let loaded = store.get("stack:Marker").is_some();
            let new_stack = Stack {
                rev: 0,
                id: "stack:Saved".into(),
                layers: vec![stack_layer()],
                extra: Default::default(),
            };
            let saved = store
                .put(new_stack, &known)
                .map(|_| ())
                .map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::Patterns => {
            let store = Patterns::new(home);
            store.reload();
            let loaded = store.get("pattern:Marker").is_some();
            let bytes = pattern_file("Saved", 12, 1);
            let file: PatternsFile = serde_json::from_slice(&bytes).unwrap();
            let saved = store
                .put(file.patterns[0].clone())
                .map(|_| ())
                .map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::ChainRestore => {
            let loaded = read_restore(home).is_some();
            let record = RestoreRecord {
                device_id: DeviceId("openrgb:board".into()),
                zone_index: 0,
                leds: 60,
            };
            let saved = write_restore(home, &record).map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::ChainIntent => {
            let loaded = read_intent(home).is_some();
            let record = IntentRecord {
                device_id: DeviceId("openrgb:board".into()),
                zone_index: 0,
                restore_leds: 60,
                final_leds: 120,
                snapshot: "20260101T120000-before-chain-setup".into(),
                files_restored: false,
            };
            let saved = write_intent(home, &record).map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
        Kind::AgentRun => {
            let loaded = read_file_at(home, "run1")
                .ok()
                .flatten()
                .is_some_and(|r| r.prior_active == "gaming");
            let record = RunRecord::start(
                "run1",
                &serde_json::json!({"active": "changed", "scenes": []}),
            );
            let saved = record.save_at(home).map(|_| ()).map_err(|e| e.to_string());
            Outcome { loaded, saved }
        }
    }
}

fn copy_holding(path: &Path, original: &[u8]) -> bool {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let dir = path.parent().unwrap();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        entry_name.starts_with(&format!("{name}."))
            && entry_name.ends_with(".corrupt")
            && std::fs::read(entry.path()).ok().as_deref() == Some(original)
    })
}

#[cfg(windows)]
fn hold_exclusively(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(path)
        .expect("the file is held with share mode none")
}

#[test]
fn every_saved_file_keeps_its_bytes_and_tells_damage_from_missing() {
    for kind in Kind::ALL {
        let tag = format!("{kind:?}");
        // 1. Damaged: an incomplete document. It loads as defaults, its copy is kept aside, and
        //    the save replaces the original only after that copy exists.
        let home = TempHome::new(&tag);
        let valid = seed(kind, home.path());
        let damaged = valid[..valid.len() / 2].to_vec();
        let file = home.path().join(kind.file());
        std::fs::write(&file, &damaged).unwrap();
        let out = load_and_save(kind, home.path());
        assert!(!out.loaded, "{tag}: a damaged file loads as defaults");
        assert!(
            out.saved.is_ok(),
            "{tag}: a damaged file can be saved after its copy is kept: {:?}",
            out.saved
        );
        assert!(
            copy_holding(&file, &damaged),
            "{tag}: the damaged bytes are kept beside it"
        );

        // 2. Non-text bytes: same rule as a damaged file.
        let home = TempHome::new(&format!("{tag}-nontext"));
        seed(kind, home.path());
        let file = home.path().join(kind.file());
        std::fs::write(&file, NON_TEXT).unwrap();
        let out = load_and_save(kind, home.path());
        assert!(!out.loaded, "{tag}: non-text bytes load as defaults");
        assert!(
            out.saved.is_ok(),
            "{tag}: non-text bytes can be saved after the copy: {:?}",
            out.saved
        );
        assert!(
            copy_holding(&file, NON_TEXT),
            "{tag}: the non-text bytes are kept beside it"
        );

        // 3. Byte-order mark: the document loads, and a save still works.
        let home = TempHome::new(&format!("{tag}-bom"));
        let valid = seed(kind, home.path());
        let file = home.path().join(kind.file());
        let mut with_bom = BOM.to_vec();
        with_bom.extend_from_slice(&valid);
        std::fs::write(&file, &with_bom).unwrap();
        let out = load_and_save(kind, home.path());
        assert!(out.loaded, "{tag}: a leading byte-order mark is skipped");
        assert!(
            out.saved.is_ok(),
            "{tag}: a file with a byte-order mark saves: {:?}",
            out.saved
        );

        // 4. Locked (share mode none): the load marks the file unreadable, the save refuses, and
        //    the bytes are still there, untouched.
        #[cfg(windows)]
        {
            let home = TempHome::new(&format!("{tag}-locked"));
            let valid = seed(kind, home.path());
            let file = home.path().join(kind.file());
            let held = hold_exclusively(&file);
            let out = load_and_save(kind, home.path());
            drop(held);
            assert!(!out.loaded, "{tag}: a locked file loads as defaults");
            assert!(
                out.saved.is_err(),
                "{tag}: a save refuses a file it could not read"
            );
            assert_eq!(
                std::fs::read(&file).unwrap(),
                valid,
                "{tag}: the locked file is byte for byte what it was"
            );
        }

        // 5. Missing and empty are not damaged: defaults are used, no copy is made, and a save
        //    writes the file.
        let home = TempHome::new(&format!("{tag}-empty"));
        seed(kind, home.path());
        let file = home.path().join(kind.file());
        std::fs::write(&file, b"").unwrap();
        let out = load_and_save(kind, home.path());
        assert!(!out.loaded, "{tag}: an empty file loads as defaults");
        assert!(
            out.saved.is_ok(),
            "{tag}: an empty file saves: {:?}",
            out.saved
        );
        assert!(
            !copy_holding(&file, b""),
            "{tag}: an empty file is not damaged and needs no copy"
        );

        // 6. Whitespace only (spaces and line breaks) counts as empty like no bytes: defaults are
        //    used, no copy is made, and a save writes the file.
        let home = TempHome::new(&format!("{tag}-blank"));
        seed(kind, home.path());
        let file = home.path().join(kind.file());
        let blank = b" \t\r\n  \n";
        std::fs::write(&file, blank).unwrap();
        let out = load_and_save(kind, home.path());
        assert!(!out.loaded, "{tag}: a whitespace-only file loads as defaults");
        assert!(
            out.saved.is_ok(),
            "{tag}: a whitespace-only file saves: {:?}",
            out.saved
        );
        assert!(
            !copy_holding(&file, blank),
            "{tag}: a whitespace-only file is not damaged and needs no copy"
        );
    }
}

#[test]
fn a_locked_stacks_file_refuses_put_delete_and_delete_with_files() {
    let home = TempHome::new("stack-write-paths");
    let valid = seed(Kind::Stacks, home.path());
    let path = home.path().join(STACKS_FILE);
    let held = hold_exclusively(&path);
    let store = Stacks::new(home.path());
    let known = known_effects();
    store.reload_with(&known);
    let new_stack = Stack {
        rev: 0,
        id: "stack:New".into(),
        layers: vec![stack_layer()],
        extra: Default::default(),
    };
    assert!(store.put(new_stack.clone(), &known).is_err(), "put refuses");
    assert!(store.delete("stack:Marker").is_err(), "delete refuses");
    assert!(
        store.delete_with_files("stack:Marker", Vec::new()).is_err(),
        "delete_with_files refuses"
    );
    assert!(store.save().is_err(), "save refuses");
    drop(held);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        valid,
        "stacks.json is never written over"
    );
}

#[cfg(windows)]
#[test]
fn a_locked_patterns_file_refuses_put_delete_and_delete_with_files() {
    let home = TempHome::new("pattern-write-paths");
    let valid = seed(Kind::Patterns, home.path());
    let path = home.path().join(PATTERNS_FILE);
    let held = hold_exclusively(&path);
    let store = Patterns::new(home.path());
    store.reload();
    let new_pattern: PatternsFile = serde_json::from_slice(&pattern_file("New", 12, 1)).unwrap();
    assert!(
        store.put(new_pattern.patterns[0].clone()).is_err(),
        "put refuses"
    );
    let delete = store.delete("pattern:Marker").expect_err("delete refuses");
    assert!(
        delete.to_string().contains("could not be read at start"),
        "delete refuses because the file could not be read: {delete}"
    );
    let delete_with_files = store
        .delete_with_files("pattern:Marker", Vec::new())
        .expect_err("delete_with_files refuses");
    assert!(
        delete_with_files.to_string().contains("could not be read at start"),
        "delete_with_files refuses because the file could not be read: {delete_with_files}"
    );
    drop(held);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        valid,
        "patterns.json is never written over"
    );
}

#[test]
fn a_failed_save_after_a_partly_damaged_load_keeps_the_original_file() {
    let known = known_effects();
    // Patterns: one good pattern and one that breaks a rule.
    let home = TempHome::new("pattern-failed-save");
    let damaged = br##"{"schema_version": 1, "patterns": [
        {"id": "pattern:Good", "built_on": {"led_count": 2, "arrangement": "ring"},
         "frames": [{"colors": ["#ff0000", "#00ff00"]}]},
        {"id": "pattern:Short", "built_on": {"led_count": 2, "arrangement": "ring"},
         "frames": [{"colors": ["#ff0000"]}]}
    ]}"##
        .to_vec();
    let path = home.path().join(PATTERNS_FILE);
    std::fs::write(&path, &damaged).unwrap();
    let patterns = Patterns::new(home.path());
    patterns.reload();
    assert_eq!(patterns.all().len(), 1, "the good pattern loads");
    let gate = storage::write_gate_in(home.path());
    gate.fail_write_of(&path);
    let new: PatternsFile = serde_json::from_slice(&pattern_file("New", 12, 1)).unwrap();
    assert!(
        patterns.put(new.patterns[0].clone()).is_err(),
        "the save fails as a full disk does"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        damaged,
        "a failed save leaves the partly damaged patterns.json in place, not renamed away"
    );
    assert!(
        copy_holding(&path, &damaged),
        "and the copy is still kept aside"
    );

    // Stacks: one good stack and one with no prefix (dropped at load).
    let home = TempHome::new("stack-failed-save");
    let damaged = br#"{"schema_version":1,"stacks":[
        {"id":"stack:Good","layers":[{"id":"l1","name":"Base","effect":"solid"}]},
        {"id":"Glow","layers":[{"id":"l1","name":"Base","effect":"solid"}]}]}"#
        .to_vec();
    let path = home.path().join(STACKS_FILE);
    std::fs::write(&path, &damaged).unwrap();
    let stacks = Stacks::new(home.path());
    stacks.reload_with(&known);
    assert_eq!(stacks.all().len(), 1, "the good stack loads");
    let gate = storage::write_gate_in(home.path());
    gate.fail_write_of(&path);
    let new = Stack {
        rev: 0,
        id: "stack:New".into(),
        layers: vec![stack_layer()],
        extra: Default::default(),
    };
    assert!(
        stacks.put(new, &known).is_err(),
        "the save fails as a full disk does"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        damaged,
        "a failed save leaves the partly damaged stacks.json in place, not renamed away"
    );
    assert!(
        copy_holding(&path, &damaged),
        "and the copy is still kept aside"
    );
}

#[test]
fn a_pattern_that_would_take_patterns_json_over_the_read_cap_is_refused() {
    let home = TempHome::new("pattern-cap");
    let store = Patterns::new(home.path());
    store.reload();
    let small: PatternsFile = serde_json::from_slice(&pattern_file("Kept", 12, 1)).unwrap();
    store
        .put(small.patterns[0].clone())
        .expect("a small pattern saves");
    let path = home.path().join(PATTERNS_FILE);
    let before = std::fs::read(&path).unwrap();

    let big: PatternsFile =
        serde_json::from_slice(&pattern_file("Huge", PATTERN_LEDS_MAX, 100)).unwrap();
    let error = match store.put(big.patterns[0].clone()) {
        Ok(_) => panic!("the save over the cap was accepted"),
        Err(error) => error,
    };
    let text = error.to_string();
    assert!(
        text.contains("There is no room for this pattern")
            && text.contains("the saved patterns together would be over 8 MB"),
        "the refusal uses the plain-word message: {text}"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        before,
        "patterns.json is unchanged"
    );
    assert_eq!(store.all().len(), 1, "memory holds only the stored pattern");
}

#[cfg(windows)]
#[tokio::test]
async fn saves_through_the_api_refuse_stores_that_were_locked_at_start() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use canvas_proto::api::routes;
    use std::sync::Arc;
    use tower::ServiceExt;

    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let app_at = |home: &Path| {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Arc::new(App::new(
            Store::load_from(home),
            Arc::new(crate::common::FakeEngine::default()),
            Box::new(crate::common::FakeAdapter::default()),
            token.to_string(),
            "0.1.0-test".to_string(),
            tx,
        ));
        canvas_daemon::api::router(app)
    };
    let request = |method: &str, path: &str, body: Option<String>| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:9430")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, Body::from))
            .unwrap()
    };

    // A locked stacks.json: PUT /stacks/{name} refuses instead of replacing every saved stack.
    let home = TempHome::new("api-stacks-locked");
    let valid = seed(Kind::Stacks, home.path());
    let path = home.path().join(STACKS_FILE);
    let held = hold_exclusively(&path);
    let router = app_at(home.path());
    drop(held);
    let body = serde_json::to_string(&Stack {
        rev: 0,
        id: "stack:New".into(),
        layers: vec![stack_layer()],
        extra: Default::default(),
    })
    .unwrap();
    let response = router
        .oneshot(request(
            "PUT",
            &format!("{}/stack:New", routes::STACKS),
            Some(body),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let text = String::from_utf8_lossy(
        &axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap(),
    )
    .into_owned();
    assert!(text.contains("could not be read at start"), "{text}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        valid,
        "stacks.json is never written over"
    );

    // A locked displays.json: PUT /displays/{id} refuses too.
    let home = TempHome::new("api-displays-locked");
    let valid = seed(Kind::Displays, home.path());
    let path = home.path().join(DISPLAYS_FILE);
    let held = hold_exclusively(&path);
    let router = app_at(home.path());
    drop(held);
    let body = serde_json::to_string(&default_config(DeviceId("openrgb:board".into()))).unwrap();
    let response = router
        .oneshot(request("PUT", "/api/v1/displays/openrgb:board", Some(body)))
        .await
        .unwrap();
    assert_ne!(
        response.status(),
        StatusCode::OK,
        "a locked displays.json is not written over"
    );
    assert_eq!(
        std::fs::read(&path).unwrap(),
        valid,
        "displays.json is byte for byte what it was"
    );
}

/// #909 A-199: an export refuses instead of filling in defaults for any saved file that could
/// not be read at start (config, zones, effects, displays, stacks, patterns, lights, scenes,
/// fans.last).
#[cfg(windows)]
#[tokio::test]
async fn an_export_refuses_when_a_saved_file_was_locked_at_start() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use canvas_proto::api::routes;
    use std::sync::Arc;
    use tower::ServiceExt;

    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    for kind in [
        Kind::Config,
        Kind::Zones,
        Kind::Effects,
        Kind::Displays,
        Kind::FansLast,
        Kind::Lights,
        Kind::Scenes,
        Kind::Stacks,
        Kind::Patterns,
    ] {
        let home = TempHome::new(&format!("export-blocked-{kind:?}"));
        seed(kind, home.path());
        let path = home.path().join(kind.file());
        let held = hold_exclusively(&path);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Arc::new(App::new(
            Store::load_from(home.path()),
            Arc::new(crate::common::FakeEngine::default()),
            Box::new(crate::common::FakeAdapter::default()),
            token.to_string(),
            "0.1.0-test".to_string(),
            tx,
        ));
        let router = canvas_daemon::api::router(app);
        drop(held);
        let request = Request::builder()
            .method("GET")
            .uri(routes::CONFIG_EXPORT)
            .header("host", "127.0.0.1:9430")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap();
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{kind:?} blocked the export");
        let text = String::from_utf8_lossy(&axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap()).into_owned();
        assert!(text.contains("nothing was exported"), "{kind:?}: {text}");
    }
}

/// Files in the released 0.24.0 format (the base commit's writers) still load, save and delete.
#[test]
fn files_written_by_the_released_version_still_load_save_and_delete() {
    let home = TempHome::new("released");
    let path = |name: &str| home.path().join(name);

    // config.toml: an older file with none of the later additive fields.
    std::fs::write(path(CONFIG_FILE), "schema_version = 1\n").unwrap();
    let mut store = Store::load_from(home.path());
    assert_eq!(store.config.schema_version, CONFIG_SCHEMA);
    assert_eq!(
        store.config.settings.fps,
        ConfigFile::default().settings.fps
    );
    store.config.settings.fps = 45;
    store.save_config().expect("the old config saves");

    // stacks.json and patterns.json: literal released shapes (no `rev`, no later frame fields).
    std::fs::write(
        path(STACKS_FILE),
        r#"{"schema_version":1,"stacks":[{"id":"stack:Old","layers":[{"id":"l1","name":"Base","effect":"solid","area":{"kind":"canvas"},"blend":"normal","opacity":100,"visible":true}]}]}"#,
    )
    .unwrap();
    let stacks = Stacks::new(home.path());
    let known = known_effects();
    stacks.reload_with(&known);
    assert!(stacks.get("stack:Old").is_some(), "a released stack loads");
    let saved = stacks.put(
        Stack {
            rev: 0,
            id: "stack:New".into(),
            layers: vec![stack_layer()],
            extra: Default::default(),
        },
        &known,
    );
    assert!(saved.is_ok(), "a released stacks file saves: {saved:?}");
    assert!(
        stacks.delete("stack:Old").expect("delete writes").is_some(),
        "a released stack deletes"
    );
    assert!(stacks.delete("stack:New").expect("delete writes").is_some());

    std::fs::write(
        path(PATTERNS_FILE),
        r##"{"schema_version":1,"patterns":[{"id":"pattern:Old","built_on":{"led_count":2,"arrangement":"ring"},"frames":[{"colors":["#ff0000","#00ff00"]}]}]}"##,
    )
    .unwrap();
    let patterns = Patterns::new(home.path());
    patterns.reload();
    assert!(
        patterns.get("pattern:Old").is_some(),
        "a released pattern loads"
    );
    let new_pattern: PatternsFile = serde_json::from_slice(&pattern_file("New", 12, 1)).unwrap();
    patterns
        .put(new_pattern.patterns[0].clone())
        .expect("a released patterns file saves");
    assert!(
        patterns
            .delete("pattern:Old")
            .expect("delete writes")
            .is_some(),
        "a released pattern deletes"
    );

    // displays.json and peripherals.json: released shapes.
    let display = default_config(DeviceId("openrgb:board".into()));
    std::fs::write(
        path(DISPLAYS_FILE),
        format!(
            r#"{{"schema_version":1,"displays":[{}]}}"#,
            serde_json::to_string(&display).unwrap()
        ),
    )
    .unwrap();
    std::fs::write(
        path(PERIPHERALS_FILE),
        r#"{"schema_version":1,"peripherals":{"fake:pad":{"reads":true,"writes":false}}}"#,
    )
    .unwrap();
    let mut store = Store::load_from(home.path());
    assert_eq!(store.displays.displays, vec![display.clone()]);
    assert!(store.peripherals.access(&DeviceId("fake:pad".into())).reads);
    store.displays.displays.clear();
    store
        .save_displays()
        .expect("a released displays file saves");
    store
        .peripherals
        .set(&DeviceId("fake:pad".into()), PeripheralAccess::default());
    store
        .save_peripherals()
        .expect("a released peripherals file saves");
    assert_eq!(
        Store::load_from(home.path()).displays.displays.len(),
        0,
        "the display delete sticks"
    );

    // lights.json and scenes.json: released shapes.
    let (lights, scenes) = scene_pair();
    std::fs::write(path(LIGHTS_FILE), serde_json::to_vec(&lights).unwrap()).unwrap();
    std::fs::write(path(SCENES_FILE), serde_json::to_vec(&scenes).unwrap()).unwrap();
    let mut store = Store::load_from(home.path());
    assert_eq!(store.lights, lights);
    assert_eq!(store.scenes, scenes);
    store.lights.lights[0].name = Some("Renamed".into());
    store
        .save_lights_and_scenes()
        .expect("released lights and scenes save");

    // chain-restore.json and chain-intent.json: released shapes without any later field.
    std::fs::write(
        path(CHAIN_RESTORE_FILE),
        r#"{"device_id":"openrgb:board","zone_index":0,"leds":48}"#,
    )
    .unwrap();
    std::fs::write(
        path(CHAIN_INTENT_FILE),
        r#"{"device_id":"openrgb:board","zone_index":0,"restore_leds":48,"final_leds":120,"snapshot":"20260101T120000-before-chain-setup"}"#,
    )
    .unwrap();
    let restore = read_restore(home.path()).expect("a released restore record loads");
    let intent = read_intent(home.path()).expect("a released intent record loads");
    assert_eq!(restore.leds, 48);
    assert_eq!(intent.final_leds, 120);
    let restore_new = RestoreRecord {
        leds: 60,
        ..restore
    };
    write_restore(home.path(), &restore_new).expect("a released restore record saves");
    let intent_new = IntentRecord {
        final_leds: 100,
        ..intent
    };
    write_intent(home.path(), &intent_new).expect("a released intent record saves");

    // agent-runs/<run>.json: a released record with its optional lists absent.
    std::fs::create_dir_all(path("agent-runs")).unwrap();
    std::fs::write(
        path("agent-runs/run1.json"),
        r#"{"run":"run1","prior_active":"gaming","before":{"active":"gaming","scenes":[]}}"#,
    )
    .unwrap();
    let record = read_file_at(home.path(), "run1")
        .expect("read")
        .expect("a released run record loads");
    assert_eq!(record.prior_active, "gaming");
    record
        .save_at(home.path())
        .expect("a released run record saves");
    assert_eq!(
        record_path_in(home.path(), "run1"),
        path("agent-runs/run1.json")
    );
}

/// #913 (A-208): a field this build does not know survives a load, a change and a save, at the
/// top of the file and inside an entry, the way `patterns.json` already keeps them. Files from
/// the released version (nothing unknown in them) save byte for byte as before.
fn read_text(home: &Path, file: &str) -> String {
    std::fs::read_to_string(home.join(file)).unwrap()
}

#[test]
fn unknown_fields_survive_a_change_and_save_in_config_toml() {
    let home = TempHome::new("unknown-config");
    // One white-balance entry holding a kept field of its own (#913 nested), beside the
    // top-level and settings kept fields.
    let mut with_balance = ConfigFile::default();
    with_balance.settings.fps = 45;
    with_balance.white_balance.insert(
        DeviceId("openrgb:board".to_string()),
        canvas_proto::color::WhiteBalance { red: 0.5, green: 1.0, blue: 1.0, extra: Default::default() },
    );
    let mut text = toml::to_string_pretty(&with_balance).unwrap();
    let first_newline = text.find('\n').unwrap();
    text.insert_str(first_newline + 1, "future_top = \"kept\"\n");
    text = text.replacen("[settings]\n", "[settings]\nfuture_setting = 913\n", 1);
    let header = text.find("[white_balance.").expect("the white-balance table is written");
    let newline = text[header..].find('\n').unwrap() + header + 1;
    text.insert_str(newline, "future_wb = 913\n");
    std::fs::write(home.path().join(CONFIG_FILE), &text).unwrap();
    let mut store = Store::load_from(home.path());
    assert_eq!(store.config.settings.fps, 45, "the released fields load");
    store.config.settings.brightness = 90;
    store.save_config().unwrap();
    let saved = read_text(home.path(), CONFIG_FILE);
    assert!(saved.contains("future_top = \"kept\""), "top-level kept: {saved}");
    assert!(saved.contains("future_setting = 913"), "settings kept: {saved}");
    assert!(saved.contains("future_wb = 913"), "white-balance entry kept: {saved}");
    assert!(saved.contains("brightness = 90"), "the change landed: {saved}");
}

#[test]
fn unknown_top_level_fields_survive_a_change_and_save_in_zones_effects_displays_and_peripherals() {
    // zones.json: a top-level key (its entries are counts, with no object of their own).
    let home = TempHome::new("unknown-zones");
    std::fs::write(
        home.path().join(ZONES_FILE),
        r#"{"schema_version":1,"future913":"top","sizes":{"openrgb:board":{"0":77}}}"#,
    )
    .unwrap();
    let mut store = Store::load_from(home.path());
    store
        .zones
        .sizes
        .entry("openrgb:board".to_string())
        .or_default()
        .insert(1, 88);
    store.save_zones().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), ZONES_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "zones top kept: {saved}");
    assert_eq!(saved["sizes"]["openrgb:board"]["1"], 88, "the change landed: {saved}");

    // effects.json: a top-level key and one inside a preset.
    let home = TempHome::new("unknown-effects");
    std::fs::write(
        home.path().join(EFFECTS_FILE),
        r#"{"schema_version":1,"future913":"top","saved":{},"presets":{"aurora":[{"name":"p","props":{},"future_preset":1}]},"favorites":[]}"#,
    )
    .unwrap();
    let mut store = Store::load_from(home.path());
    store.effects.favorites.push("aurora".to_string());
    store.save_effects().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), EFFECTS_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "effects top kept: {saved}");
    assert_eq!(saved["presets"]["aurora"][0]["future_preset"], 1, "preset kept: {saved}");
    assert_eq!(saved["favorites"][0], "aurora", "the change landed: {saved}");

    // displays.json: a top-level key and one inside a display config.
    let home = TempHome::new("unknown-displays");
    let mut file = serde_json::to_value(DisplaysFile {
        schema_version: DISPLAYS_SCHEMA,
        displays: vec![default_config(DeviceId("openrgb:board".into()))],
        extra: Default::default(),
    })
    .unwrap();
    file["future913"] = serde_json::json!("top");
    file["displays"][0]["future_config"] = serde_json::json!(1);
    std::fs::write(home.path().join(DISPLAYS_FILE), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
    let mut store = Store::load_from(home.path());
    store.displays.displays[0].decimals = 0;
    store.save_displays().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), DISPLAYS_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "displays top kept: {saved}");
    assert_eq!(saved["displays"][0]["future_config"], 1, "config kept: {saved}");
    assert_eq!(saved["displays"][0]["decimals"], 0, "the change landed: {saved}");

    // peripherals.json: a top-level key and one inside a device's access. The change adds
    // another device, so the first entry is carried, not rewritten.
    let home = TempHome::new("unknown-peripherals");
    std::fs::write(
        home.path().join(PERIPHERALS_FILE),
        r#"{"schema_version":1,"future913":"top","peripherals":{"fake:pad":{"reads":true,"writes":false,"future_access":1}}}"#,
    )
    .unwrap();
    let mut store = Store::load_from(home.path());
    store.peripherals.set(
        &DeviceId("fake:other".into()),
        PeripheralAccess { reads: true, writes: false, extra: Default::default() },
    );
    store.save_peripherals().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), PERIPHERALS_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "peripherals top kept: {saved}");
    assert_eq!(
        saved["peripherals"]["fake:pad"]["future_access"], 1,
        "access kept: {saved}"
    );
    assert_eq!(saved["peripherals"]["fake:other"]["reads"], true, "the change landed: {saved}");
}

#[test]
fn unknown_fields_survive_a_change_and_save_in_lights_scenes_and_stacks() {
    let home = TempHome::new("unknown-lights-scenes");
    let (lights, scenes) = scene_pair();
    let mut lights = serde_json::to_value(&lights).unwrap();
    lights["future913"] = serde_json::json!("top");
    lights["lights"][0]["future_light"] = serde_json::json!(1);
    // Nested inside a light and beside the lights (#913 nested): the slice the light owns
    // and one chain record.
    lights["lights"][0]["leds"] = serde_json::json!({"start": 0, "count": 4, "future_slice": 1});
    let chain_device = lights["lights"][0]["device_id"].clone();
    lights["chains"] = serde_json::json!([
        {"device_id": chain_device, "zone_index": 0, "state": "empty", "future_chain": 1}
    ]);
    let mut scenes = serde_json::to_value(&scenes).unwrap();
    scenes["future913"] = serde_json::json!("top");
    scenes["scenes"][0]["future_scene"] = serde_json::json!(1);
    scenes["scenes"][0]["groups"][0]["future_group"] = serde_json::json!(1);
    std::fs::write(home.path().join(LIGHTS_FILE), serde_json::to_vec_pretty(&lights).unwrap()).unwrap();
    std::fs::write(home.path().join(SCENES_FILE), serde_json::to_vec_pretty(&scenes).unwrap()).unwrap();
    let mut store = Store::load_from(home.path());
    store.lights.lights[0].name = Some("Renamed light".into());
    store.save_lights().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), LIGHTS_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "lights top kept: {saved}");
    assert_eq!(saved["lights"][0]["future_light"], 1, "light kept: {saved}");
    assert_eq!(saved["lights"][0]["leds"]["future_slice"], 1, "the slice's kept field survives: {saved}");
    assert_eq!(saved["chains"][0]["future_chain"], 1, "the chain record's kept field survives: {saved}");

    store.scenes.scenes[0].name = "Renamed scene".into();
    store.save_scenes().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), SCENES_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "scenes top kept: {saved}");
    assert_eq!(saved["scenes"][0]["future_scene"], 1, "scene kept: {saved}");
    assert_eq!(saved["scenes"][0]["groups"][0]["future_group"], 1, "group kept: {saved}");

    // stacks.json, through the stacks store's own load and save.
    let home = TempHome::new("unknown-stacks");
    let mut file: serde_json::Value = serde_json::from_slice(&stack_file()).unwrap();
    file["future913"] = serde_json::json!("top");
    file["stacks"][0]["future_stack"] = serde_json::json!(1);
    file["stacks"][0]["layers"][0]["future_layer"] = serde_json::json!(1);
    file["stacks"][0]["layers"][0]["mask"] = serde_json::json!({
        "effect": "solid", "props": {}, "source": "luma", "invert": false, "amount": 100,
        "future_mask": 1
    });
    std::fs::write(home.path().join(STACKS_FILE), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
    let stacks = Stacks::new(home.path());
    let known = known_effects();
    stacks.reload_with(&known);
    assert!(stacks.get("stack:Marker").is_some(), "the stack loads");
    stacks
        .put(
            Stack { rev: 0, id: "stack:Saved".into(), layers: vec![stack_layer()], extra: Default::default() },
            &known,
        )
        .unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), STACKS_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "stacks top kept: {saved}");
    let marker = saved["stacks"].as_array().unwrap().iter().find(|s| s["id"] == "stack:Marker").unwrap();
    assert_eq!(marker["future_stack"], 1, "stack kept: {saved}");
    assert_eq!(marker["layers"][0]["future_layer"], 1, "layer kept: {saved}");
    assert_eq!(marker["layers"][0]["mask"]["future_mask"], 1, "mask kept: {saved}");
}

#[test]
fn unknown_fields_survive_a_change_and_save_in_a_patterns_nested_records() {
    // patterns.json: one pattern a later version wrote fields into built_on, its grid, a
    // frame's transition and its playback, carried while another pattern is saved (#913 nested).
    let home = TempHome::new("unknown-pattern-nested");
    let marker = r##"{
        "schema_version":1,"future913":"top",
        "patterns":[{
          "id":"pattern:Marker","rev":1,"future_pattern":1,
          "built_on":{"led_count":4,"arrangement":"ring",
                      "grid":{"width":2,"height":2,"future_grid":1},"future_built":1},
          "frames":[{"colors":["#ff0000","#ff0000","#ff0000","#ff0000"],"hold":10,
                     "transition":{"kind":"fade","ms":100,"easing":"linear","future_transition":1},
                     "future_frame":1}],
          "motion":{"type":"none"},
          "playback":{"loop":false,"future_playback":1}
        }]
    }"##;
    std::fs::write(home.path().join(PATTERNS_FILE), marker).unwrap();
    let patterns = Patterns::new(home.path());
    patterns.reload();
    assert!(patterns.get("pattern:Marker").is_some(), "the pattern loads");
    let other: PatternsFile =
        serde_json::from_slice(&pattern_file("Other", 4, 1)).unwrap();
    patterns.put(other.patterns.into_iter().next().unwrap()).unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), PATTERNS_FILE)).unwrap();
    assert_eq!(saved["future913"], "top", "patterns top kept: {saved}");
    let marker = saved["patterns"].as_array().unwrap().iter().find(|p| p["id"] == "pattern:Marker").unwrap();
    assert_eq!(marker["future_pattern"], 1, "pattern kept: {saved}");
    assert_eq!(marker["built_on"]["future_built"], 1, "built_on kept: {saved}");
    assert_eq!(marker["built_on"]["grid"]["future_grid"], 1, "grid kept: {saved}");
    assert_eq!(marker["frames"][0]["future_frame"], 1, "frame kept: {saved}");
    assert_eq!(marker["frames"][0]["transition"]["future_transition"], 1, "transition kept: {saved}");
    assert_eq!(marker["playback"]["future_playback"], 1, "playback kept: {saved}");
}

#[test]
fn a_copy_and_a_rename_keep_a_scenes_unknown_fields_and_a_delete_takes_them() {
    let home = TempHome::new("unknown-copy-delete");
    let (lights, scenes) = scene_pair();
    let mut scenes = serde_json::to_value(&scenes).unwrap();
    scenes["scenes"][0]["future_scene"] = serde_json::json!(1);
    std::fs::write(home.path().join(LIGHTS_FILE), serde_json::to_vec_pretty(&lights).unwrap()).unwrap();
    std::fs::write(home.path().join(SCENES_FILE), serde_json::to_vec_pretty(&scenes).unwrap()).unwrap();
    let mut store = Store::load_from(home.path());
    let mut copy = store.scenes.scenes[0].clone();
    copy.id = "copy".into();
    copy.name = "Copy".into();
    store.scenes.scenes.push(copy);
    store.scenes.scenes[0].name = "Renamed".into();
    store.save_scenes().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), SCENES_FILE)).unwrap();
    let kept = saved["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["future_scene"] == 1)
        .count();
    assert_eq!(kept, 2, "the rename and the copy both keep the key: {saved}");

    store.scenes.scenes.retain(|s| s.id != "copy");
    store.save_scenes().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&read_text(home.path(), SCENES_FILE)).unwrap();
    let kept = saved["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["future_scene"] == 1)
        .count();
    assert_eq!(saved["scenes"].as_array().unwrap().len(), 1, "the copy is gone: {saved}");
    assert_eq!(kept, 1, "the deleted copy took its key with it: {saved}");
}

#[test]
fn released_saved_files_save_byte_for_byte_as_before() {
    for kind in [
        Kind::Config,
        Kind::Zones,
        Kind::Effects,
        Kind::Displays,
        Kind::Peripherals,
        Kind::Lights,
        Kind::Scenes,
    ] {
        let home = TempHome::new("released-bytes");
        let before = seed(kind, home.path());
        let mut store = Store::load_from(home.path());
        match kind {
            Kind::Config => store.save_config().unwrap(),
            Kind::Zones => store.save_zones().unwrap(),
            Kind::Effects => store.save_effects().unwrap(),
            Kind::Displays => store.save_displays().unwrap(),
            Kind::Peripherals => store.save_peripherals().unwrap(),
            Kind::Lights => store.save_lights().unwrap(),
            Kind::Scenes => store.save_scenes().unwrap(),
            _ => unreachable!(),
        }
        let after = std::fs::read(home.path().join(kind.file())).unwrap();
        assert_eq!(after, before, "{} saves byte for byte what it loaded", kind.file());
        let _ = &mut store;
    }
}

/// #913: a kept unknown field goes out in every GET, and a client that
/// sends the whole answer back must not be refused for it. At the top level the body cannot
/// rewrite a kept field, and a field the saved entry does not hold is still refused by name.
/// Inside a nested record (a group, a layer, a mask, a pattern's `built_on`, grid, playback
/// or transition) the rule is the lenient one patterns always had: the body carries what it
/// carries and a save keeps it — echoed values, typos and fields on duplicated or restored
/// records included — while a field the body left out is merged back where the record has
/// an id or a single place. Through the router, one type at a time: load a file holding an
/// unknown field, GET, PUT the answer back with one change, and the change lands.
#[cfg(windows)]
#[tokio::test]
async fn echoed_saved_unknown_fields_are_accepted_typos_refused_and_saved_values_kept() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use canvas_proto::api::routes;
    use std::sync::Arc;
    use tower::ServiceExt;

    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let app_at = |home: &Path| {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Arc::new(App::new(
            Store::load_from(home),
            Arc::new(crate::common::FakeEngine::default()),
            Box::new(crate::common::FakeAdapter::default()),
            token.to_string(),
            "0.1.0-test".to_string(),
            tx,
        ));
        canvas_daemon::api::router(app)
    };
    let call = |router: &axum::Router, method: &str, path: String, body: Option<serde_json::Value>| {
        let token = token.to_string();
        let method = method.to_string();
        let router = router.clone();
        async move {
            let mut builder = Request::builder()
                .method(method.as_str())
                .uri(path)
                .header("host", "127.0.0.1:9430")
                .header("authorization", format!("Bearer {token}"));
            let text = body.map(|value| value.to_string());
            if text.is_some() {
                builder = builder.header("content-type", "application/json");
            }
            let request = builder
                .body(text.map_or_else(Body::empty, Body::from))
                .unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
            (status, value)
        }
    };
    let file_json = |home: &Path, file: &str| -> serde_json::Value {
        serde_json::from_str(&read_text(home, file)).unwrap()
    };
    let rewrite_json = |home: &Path, file: &str, edit: &dyn Fn(&mut serde_json::Value)| {
        let mut value = file_json(home, file);
        edit(&mut value);
        std::fs::write(home.join(file), serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    };

    // Settings: the editor's whole-object write (`SettingsView` puts `{...base, ...patch}`).
    {
        let home = TempHome::new("echo-settings");
        let mut config = ConfigFile::default();
        config.settings.fps = 45;
        let text = toml::to_string_pretty(&config).unwrap().replacen(
            "[settings]\n",
            "[settings]\nfuture_setting = 913\n",
            1,
        );
        std::fs::write(home.path().join(CONFIG_FILE), &text).unwrap();
        let router = app_at(home.path());
        let (status, shown) = call(&router, "GET", routes::SETTINGS.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(shown["future_setting"], 913, "the kept field is in the GET answer: {shown}");
        let rev = shown["rev"].as_u64().unwrap();

        let mut body = shown.clone();
        body["brightness"] = serde_json::json!(42);
        let (status, _) = call(&router, "PUT", format!("{}?expected_rev={rev}", routes::SETTINGS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the echoed settings save");
        let saved = read_text(home.path(), CONFIG_FILE);
        assert!(saved.contains("future_setting = 913"), "kept: {saved}");
        assert!(saved.contains("brightness = 42"), "the change landed: {saved}");

        // The body may not rewrite the kept field.
        let (status, shown) = call(&router, "GET", routes::SETTINGS.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let rev = shown["rev"].as_u64().unwrap();
        let mut body = shown;
        body["future_setting"] = serde_json::json!(999);
        body["brightness"] = serde_json::json!(43);
        let (status, _) = call(&router, "PUT", format!("{}?expected_rev={rev}", routes::SETTINGS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "a tampered echo still saves");
        let saved = read_text(home.path(), CONFIG_FILE);
        assert!(saved.contains("future_setting = 913") && !saved.contains("999"), "saved value kept: {saved}");

        // A write whose body does not mention the kept field at all (an older client) keeps it.
        let (status, shown) = call(&router, "GET", routes::SETTINGS.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let rev = shown["rev"].as_u64().unwrap();
        let mut body = shown;
        body.as_object_mut().unwrap().remove("future_setting");
        body["brightness"] = serde_json::json!(44);
        let (status, _) = call(&router, "PUT", format!("{}?expected_rev={rev}", routes::SETTINGS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "a write silent about the kept field saves");
        let saved = read_text(home.path(), CONFIG_FILE);
        assert!(saved.contains("future_setting = 913"), "kept: {saved}");

        // A typo is still refused by name.
        let (status, shown) = call(&router, "GET", routes::SETTINGS.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let rev = shown["rev"].as_u64().unwrap();
        let mut body = shown;
        body["brightnes"] = serde_json::json!(1);
        let (status, refused) = call(&router, "PUT", format!("{}?expected_rev={rev}", routes::SETTINGS), Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains("brightnes"), "{refused}");
    }

    // Displays: the whole saved config echoed back with one change.
    {
        let home = TempHome::new("echo-displays");
        seed(Kind::Displays, home.path());
        rewrite_json(home.path(), DISPLAYS_FILE, &|file| {
            file["displays"][0]["future_config"] = serde_json::json!(1);
        });
        let router = app_at(home.path());
        let (status, listed) = call(&router, "GET", routes::DISPLAYS.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut config = listed[0]["config"].clone();
        assert_eq!(config["future_config"], 1, "the kept field is in the GET answer: {listed}");
        config["decimals"] = serde_json::json!(0);
        config["future_config"] = serde_json::json!(999);
        let (status, answer) = call(&router, "PUT", format!("{}/openrgb:board", routes::DISPLAYS), Some(config)).await;
        assert_eq!(status, StatusCode::OK, "the echoed display config saves");
        assert_eq!(answer["future_config"], 1, "the PUT answers what was stored, kept field included: {answer}");
        let saved = file_json(home.path(), DISPLAYS_FILE);
        assert_eq!(saved["displays"][0]["future_config"], 1, "saved value kept: {saved}");
        assert_eq!(saved["displays"][0]["decimals"], 0, "the change landed: {saved}");

        let (status, listed) = call(&router, "GET", routes::DISPLAYS.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut config = listed[0]["config"].clone();
        config["decimal"] = serde_json::json!(1);
        let (status, refused) = call(&router, "PUT", format!("{}/openrgb:board", routes::DISPLAYS), Some(config)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains("decimal"), "{refused}");
    }

    // Peripheral access: echoed with the kept field, tampered value not trusted.
    {
        let home = TempHome::new("echo-peripherals");
        let mut peripherals = PeripheralsFile::default();
        peripherals.set(
            &DeviceId("fake:pad".into()),
            PeripheralAccess { reads: true, writes: false, extra: Default::default() },
        );
        let mut file = serde_json::to_value(&peripherals).unwrap();
        file["peripherals"]["fake:pad"]["future_access"] = serde_json::json!(1);
        std::fs::write(home.path().join(PERIPHERALS_FILE), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
        let router = app_at(home.path());
        let body = serde_json::json!({"reads": true, "writes": true, "future_access": 999});
        let (status, answer) = call(&router, "PUT", format!("{}/fake:pad/access", routes::PERIPHERALS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the echoed access saves");
        assert_eq!(answer["future_access"], 1, "the PUT answers what was stored, kept field included: {answer}");
        let saved = file_json(home.path(), PERIPHERALS_FILE);
        assert_eq!(saved["peripherals"]["fake:pad"]["future_access"], 1, "saved value kept: {saved}");
        assert_eq!(saved["peripherals"]["fake:pad"]["writes"], true, "the change landed: {saved}");

        let body = serde_json::json!({"reads": true, "writs": true});
        let (status, refused) = call(&router, "PUT", format!("{}/fake:pad/access", routes::PERIPHERALS), Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains("writs"), "{refused}");
    }

    // One scene (`PUT /scenes/{id}`) and the bulk write (`PUT /scenes`): nested scene echo.
    for bulk in [false, true] {
        let home = TempHome::new(&format!("echo-scene-{bulk}"));
        seed(Kind::Scenes, home.path());
        rewrite_json(home.path(), SCENES_FILE, &|file| {
            file["scenes"][0]["future_scene"] = serde_json::json!(1);
            file["scenes"][0]["groups"][0]["future_group"] = serde_json::json!(1);
        });
        let router = app_at(home.path());
        let (status, listed) = call(&router, "GET", routes::SCENES.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut scene = listed["scenes"][0].clone();
        assert_eq!(scene["future_scene"], 1, "the kept field is in the GET answer: {listed}");
        assert_eq!(scene["groups"][0]["future_group"], 1, "the group's kept field is in the GET answer: {listed}");
        let rev = scene["rev"].as_u64().unwrap();
        scene["name"] = serde_json::json!("Renamed scene");
        scene["future_scene"] = serde_json::json!(999);
        scene["groups"][0]["future_group"] = serde_json::json!(999);
        let (path, body) = if bulk {
            (routes::SCENES.to_string(), serde_json::json!({"scenes": [{"scene": scene, "expected_rev": rev}]}))
        } else {
            (format!("{}/everything", routes::SCENES), serde_json::json!({"scene": scene, "expected_rev": rev}))
        };
        let (status, answer) = call(&router, "PUT", path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the echoed scene saves (bulk={bulk}): {answer}");
        let saved = file_json(home.path(), SCENES_FILE);
        assert_eq!(saved["scenes"][0]["future_scene"], 1, "saved value kept (bulk={bulk}): {saved}");
        assert_eq!(saved["scenes"][0]["groups"][0]["future_group"], 999, "the group's body value kept whole (bulk={bulk}): {saved}");
        assert_eq!(saved["scenes"][0]["name"], "Renamed scene", "the change landed: {saved}");

        // A write silent about the group's kept field (an older client) keeps it too.
        let (status, listed) = call(&router, "GET", routes::SCENES.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut scene = listed["scenes"][0].clone();
        let rev = scene["rev"].as_u64().unwrap();
        scene["groups"][0].as_object_mut().unwrap().remove("future_group");
        let (path, body) = if bulk {
            (routes::SCENES.to_string(), serde_json::json!({"scenes": [{"scene": scene, "expected_rev": rev}]}))
        } else {
            (format!("{}/everything", routes::SCENES), serde_json::json!({"scene": scene, "expected_rev": rev}))
        };
        let (status, answer) = call(&router, "PUT", path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "a silent write saves (bulk={bulk}): {answer}");
        let saved = file_json(home.path(), SCENES_FILE);
        assert_eq!(saved["scenes"][0]["groups"][0]["future_group"], 999, "the silent write kept the group's field (bulk={bulk}): {saved}");

        let (status, listed) = call(&router, "GET", routes::SCENES.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut scene = listed["scenes"][0].clone();
        let rev = scene["rev"].as_u64().unwrap();
        scene["future_typo"] = serde_json::json!(1);
        let (path, body) = if bulk {
            (routes::SCENES.to_string(), serde_json::json!({"scenes": [{"scene": scene, "expected_rev": rev}]}))
        } else {
            (format!("{}/everything", routes::SCENES), serde_json::json!({"scene": scene, "expected_rev": rev}))
        };
        let (status, refused) = call(&router, "PUT", path, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "bulk={bulk}: {refused}");
        assert!(refused.to_string().contains("future_typo"), "{refused}");

        // A field inside a group that no saved entry holds is kept whole, never refused:
        // refusing a save over it would lose the owner's work (#913 nested).
        let (status, listed) = call(&router, "GET", routes::SCENES.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut scene = listed["scenes"][0].clone();
        let rev = scene["rev"].as_u64().unwrap();
        scene["groups"][0]["future_typo"] = serde_json::json!(1);
        let (path, body) = if bulk {
            (routes::SCENES.to_string(), serde_json::json!({"scenes": [{"scene": scene, "expected_rev": rev}]}))
        } else {
            (format!("{}/everything", routes::SCENES), serde_json::json!({"scene": scene, "expected_rev": rev}))
        };
        let (status, answer) = call(&router, "PUT", path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "group typo kept (bulk={bulk}): {answer}");
        let saved = file_json(home.path(), SCENES_FILE);
        assert_eq!(saved["scenes"][0]["groups"][0]["future_typo"], 1, "the group's field is in the file (bulk={bulk}): {saved}");
    }

    // A copy made with `copy_of` keeps the source scene's kept fields, as the store's own
    // copy does.
    {
        let home = TempHome::new("echo-scene-copy");
        seed(Kind::Scenes, home.path());
        rewrite_json(home.path(), SCENES_FILE, &|file| {
            file["scenes"][0]["future_scene"] = serde_json::json!(1);
            file["scenes"][0]["groups"][0]["future_group"] = serde_json::json!(1);
        });
        let router = app_at(home.path());
        let (status, answer) = call(
            &router,
            "POST",
            routes::SCENES.to_string(),
            Some(serde_json::json!({"name": "Copy of everything", "copy_of": "everything"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "the copy saves: {answer}");
        assert_eq!(answer["future_scene"], 1, "the copy answers with the source's kept field: {answer}");
        assert_eq!(answer["groups"][0]["future_group"], 1, "the copy answers with the group's kept field: {answer}");
        let saved = file_json(home.path(), SCENES_FILE);
        let copy = saved["scenes"].as_array().unwrap().iter().find(|s| s["name"] == "Copy of everything").expect("the copy is saved");
        assert_eq!(copy["future_scene"], 1, "the copy holds the kept field in the file: {saved}");
        assert_eq!(copy["groups"][0]["future_group"], 1, "the copy's group holds the kept field in the file: {saved}");
    }

    // Stacks: the whole saved stack echoed back.
    {
        let home = TempHome::new("echo-stacks");
        seed(Kind::Stacks, home.path());
        rewrite_json(home.path(), STACKS_FILE, &|file| {
            file["stacks"][0]["future_stack"] = serde_json::json!(1);
            file["stacks"][0]["layers"][0]["future_layer"] = serde_json::json!(1);
            file["stacks"][0]["layers"][0]["mask"] = serde_json::json!({
                "effect": "solid", "props": {}, "source": "luma", "invert": false, "amount": 100,
                "future_mask": 1
            });
        });
        let router = app_at(home.path());
        let (status, shown) = call(&router, "GET", format!("{}/stack:Marker", routes::STACKS), None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        assert_eq!(shown["stack"]["future_stack"], 1, "the kept field is in the GET answer: {shown}");
        assert_eq!(shown["stack"]["layers"][0]["future_layer"], 1, "the layer's kept field is in the GET answer: {shown}");
        assert_eq!(shown["stack"]["layers"][0]["mask"]["future_mask"], 1, "the mask's kept field is in the GET answer: {shown}");
        let mut body = shown["stack"].clone();
        body["layers"][0]["opacity"] = serde_json::json!(50);
        body["future_stack"] = serde_json::json!(999);
        body["layers"][0]["future_layer"] = serde_json::json!(999);
        body["layers"][0]["mask"]["future_mask"] = serde_json::json!(999);
        let (status, _) = call(&router, "PUT", format!("{}/stack:Marker", routes::STACKS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the echoed stack saves");
        let saved = file_json(home.path(), STACKS_FILE);
        let marker = saved["stacks"].as_array().unwrap().iter().find(|s| s["id"] == "stack:Marker").unwrap();
        assert_eq!(marker["future_stack"], 1, "saved value kept: {saved}");
        assert_eq!(marker["layers"][0]["future_layer"], 999, "the layer's body value kept whole: {saved}");
        assert_eq!(marker["layers"][0]["mask"]["future_mask"], 999, "the mask's body value kept whole: {saved}");
        assert_eq!(marker["layers"][0]["opacity"], 50, "the change landed: {saved}");

        // A write silent about the layer's and the mask's kept fields keeps them.
        let (status, shown) = call(&router, "GET", format!("{}/stack:Marker", routes::STACKS), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut body = shown["stack"].clone();
        body["layers"][0].as_object_mut().unwrap().remove("future_layer");
        body["layers"][0]["mask"].as_object_mut().unwrap().remove("future_mask");
        body["layers"][0]["opacity"] = serde_json::json!(60);
        let (status, _) = call(&router, "PUT", format!("{}/stack:Marker", routes::STACKS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the silent stack saves");
        let saved = file_json(home.path(), STACKS_FILE);
        let marker = saved["stacks"].as_array().unwrap().iter().find(|s| s["id"] == "stack:Marker").unwrap();
        assert_eq!(marker["layers"][0]["future_layer"], 999, "the silent write kept the layer's field: {saved}");
        assert_eq!(marker["layers"][0]["mask"]["future_mask"], 999, "the silent write kept the mask's field: {saved}");

        let (status, shown) = call(&router, "GET", format!("{}/stack:Marker", routes::STACKS), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut body = shown["stack"].clone();
        body["future_typo"] = serde_json::json!(1);
        let (status, refused) = call(&router, "PUT", format!("{}/stack:Marker", routes::STACKS), Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains("future_typo"), "{refused}");

        // Fields inside a layer and inside its mask that no saved entry holds are kept
        // whole, never refused (#913 nested).
        for nested in ["layer", "mask"] {
            let (status, shown) = call(&router, "GET", format!("{}/stack:Marker", routes::STACKS), None).await;
            assert_eq!(status, StatusCode::OK);
            let mut body = shown["stack"].clone();
            if nested == "mask" {
                body["layers"][0]["mask"]["future_typo"] = serde_json::json!(1);
            } else {
                body["layers"][0]["future_typo"] = serde_json::json!(1);
            }
            let (status, _) = call(&router, "PUT", format!("{}/stack:Marker", routes::STACKS), Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{nested} typo kept");
            let saved = file_json(home.path(), STACKS_FILE);
            let marker = saved["stacks"].as_array().unwrap().iter().find(|s| s["id"] == "stack:Marker").unwrap();
            let held = if nested == "mask" {
                marker["layers"][0]["mask"]["future_typo"].clone()
            } else {
                marker["layers"][0]["future_typo"].clone()
            };
            assert_eq!(held, 1, "the {nested}'s field is in the file: {saved}");
        }
    }

    // Presets, through the whole-effect write: the GET document echoed back.
    {
        let home = TempHome::new("echo-presets");
        std::fs::write(
            home.path().join(EFFECTS_FILE),
            r#"{"schema_version":1,"saved":{},"presets":{"solid":[{"name":"p","props":{},"future_preset":1}]},"favorites":[]}"#,
        )
        .unwrap();
        let router = app_at(home.path());
        let (status, shown) = call(&router, "GET", format!("{}/solid", routes::EFFECTS), None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        assert_eq!(shown["user_presets"][0]["future_preset"], 1, "the kept field is in the GET answer: {shown}");
        let mut body = shown.clone();
        body["user_presets"][0]["future_preset"] = serde_json::json!(999);
        body["favorite"] = serde_json::json!(true);
        let (status, _) = call(&router, "PUT", format!("{}/solid", routes::EFFECTS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the echoed effect document saves");
        let saved = file_json(home.path(), EFFECTS_FILE);
        assert_eq!(saved["presets"]["solid"][0]["future_preset"], 1, "saved value kept: {saved}");
        assert_eq!(saved["favorites"][0], "solid", "the change landed: {saved}");

        let (status, shown) = call(&router, "GET", format!("{}/solid", routes::EFFECTS), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut body = shown;
        body["user_presets"][0]["future_typo"] = serde_json::json!(1);
        let (status, refused) = call(&router, "PUT", format!("{}/solid", routes::EFFECTS), Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains("future_typo"), "{refused}");
    }

    // Light patch: a saved-extra field in the patch body is not trusted as new data.
    {
        let home = TempHome::new("echo-light");
        seed(Kind::Lights, home.path());
        rewrite_json(home.path(), LIGHTS_FILE, &|file| {
            file["lights"][0]["future_light"] = serde_json::json!(1);
        });
        let router = app_at(home.path());
        let path = routes::LIGHT.replace("{id}", &"fake:x#z0".replace('#', "%23"));
        let body = serde_json::json!({"name": "Desk 2", "future_light": 999});
        let (status, _) = call(&router, "PATCH", path.clone(), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the saved field in a patch saves");
        let saved = file_json(home.path(), LIGHTS_FILE);
        assert_eq!(saved["lights"][0]["future_light"], 1, "saved value kept: {saved}");
        assert_eq!(saved["lights"][0]["name"], "Desk 2", "the change landed: {saved}");

        let body = serde_json::json!({"nme": "Desk 3"});
        let (status, refused) = call(&router, "PATCH", path, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains("nme"), "{refused}");
    }

    // White balance: the entry saved in `config.toml` echoes whole through GET and PUT.
    // A kept field echoed with a JSON null is the one way a null could reach the TOML
    // file (#913 nested); the saved value is kept instead, so the file still writes.
    {
        let home = TempHome::new("echo-white-balance");
        let mut config = ConfigFile::default();
        config.white_balance.insert(
            DeviceId("openrgb:board".to_string()),
            canvas_proto::color::WhiteBalance { red: 0.5, green: 1.0, blue: 1.0, extra: Default::default() },
        );
        let mut text = toml::to_string_pretty(&config).unwrap();
        let header = text.find("[white_balance.").expect("the white-balance table is written");
        let newline = text[header..].find('\n').unwrap() + header + 1;
        text.insert_str(newline, "future_wb = 913\n");
        std::fs::write(home.path().join(CONFIG_FILE), &text).unwrap();
        let router = app_at(home.path());
        let (status, shown) = call(&router, "GET", routes::WHITE_BALANCE.to_string(), None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        assert_eq!(shown["devices"]["openrgb:board"]["future_wb"], 913, "the kept field is in the GET answer: {shown}");
        let path = routes::DEVICE_WHITE_BALANCE.replace("{id}", "openrgb:board");
        for echoed in [serde_json::json!(999), serde_json::Value::Null] {
            let body = serde_json::json!({"red": 0.25, "green": 1.0, "blue": 1.0, "future_wb": echoed});
            let (status, _) = call(&router, "PUT", path.clone(), Some(body)).await;
            assert_eq!(status, StatusCode::OK, "the echoed white balance saves");
            let saved = read_text(home.path(), CONFIG_FILE);
            assert!(saved.contains("future_wb = 913"), "saved value kept, written to TOML: {saved}");
            assert!(!saved.contains("999"), "the body's value is not trusted: {saved}");
        }
        // Silent about the kept field: the merge keeps it.
        let body = serde_json::json!({"red": 0.75, "green": 1.0, "blue": 1.0});
        let (status, _) = call(&router, "PUT", path.clone(), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the silent white balance saves");
        let saved = read_text(home.path(), CONFIG_FILE);
        assert!(saved.contains("future_wb = 913") && saved.contains("red = 0.75"), "kept and changed: {saved}");

        let body = serde_json::json!({"red": 0.25, "green": 1.0, "blue": 1.0, "future_typo": 1});
        let (status, refused) = call(&router, "PUT", path, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(refused.to_string().contains("future_typo"), "{refused}");
    }

    // Patterns: built_on, a frame's transition and the playback echo whole through GET and PUT.
    {
        let home = TempHome::new("echo-patterns");
        seed(Kind::Patterns, home.path());
        rewrite_json(home.path(), PATTERNS_FILE, &|file| {
            file["patterns"][0]["built_on"]["future_built"] = serde_json::json!(1);
            file["patterns"][0]["frames"][0]["transition"] = serde_json::json!({
                "kind": "fade", "ms": 100, "easing": "linear", "future_transition": 1
            });
            file["patterns"][0]["playback"] = serde_json::json!({"loop": false, "future_playback": 1});
        });
        let router = app_at(home.path());
        let path = format!("{}/pattern:Marker", routes::PATTERNS);
        let (status, shown) = call(&router, "GET", path.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        assert_eq!(shown["built_on"]["future_built"], 1, "built_on kept field in the GET answer: {shown}");
        assert_eq!(shown["frames"][0]["transition"]["future_transition"], 1, "transition kept field in the GET answer: {shown}");
        assert_eq!(shown["playback"]["future_playback"], 1, "playback kept field in the GET answer: {shown}");
        let mut body = shown.clone();
        body["frames"][0]["hold"] = serde_json::json!(5);
        body["built_on"]["future_built"] = serde_json::json!(999);
        body["frames"][0]["transition"]["future_transition"] = serde_json::json!(999);
        body["playback"]["future_playback"] = serde_json::json!(999);
        let (status, _) = call(&router, "PUT", path.clone(), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the echoed pattern saves");
        let saved = file_json(home.path(), PATTERNS_FILE);
        let saved = &saved["patterns"][0];
        assert_eq!(saved["built_on"]["future_built"], 999, "built_on body value kept whole: {saved}");
        assert_eq!(saved["frames"][0]["transition"]["future_transition"], 999, "transition body value kept whole: {saved}");
        assert_eq!(saved["playback"]["future_playback"], 999, "playback body value kept whole: {saved}");
        assert_eq!(saved["frames"][0]["hold"], 5, "the change landed: {saved}");

        // Silent about the nested kept fields: `built_on` and the playback (each has
        // one place) keep theirs through the save's merge; a transition has no id and
        // no single place, so a silent body loses its field rather than borrowing
        // another frame's (#913 nested).
        let (status, shown) = call(&router, "GET", path.clone(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut body = shown;
        body["built_on"].as_object_mut().unwrap().remove("future_built");
        body["frames"][0]["transition"].as_object_mut().unwrap().remove("future_transition");
        body["playback"].as_object_mut().unwrap().remove("future_playback");
        let (status, _) = call(&router, "PUT", path.clone(), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the silent pattern saves");
        let saved = file_json(home.path(), PATTERNS_FILE);
        let saved = &saved["patterns"][0];
        assert_eq!(saved["built_on"]["future_built"], 999, "the silent save kept built_on's field: {saved}");
        assert_eq!(saved["frames"][0]["transition"]["future_transition"], serde_json::Value::Null, "the silent save dropped the transition's field: {saved}");
        assert_eq!(saved["playback"]["future_playback"], 999, "the silent save kept the playback's field: {saved}");

        // Fields inside built_on and inside a transition that no saved entry holds are
        // kept whole, never refused (#913 nested).
        for nested in ["built_on", "transition"] {
            let (status, shown) = call(&router, "GET", path.clone(), None).await;
            assert_eq!(status, StatusCode::OK);
            let mut body = shown;
            if nested == "transition" {
                body["frames"][0]["transition"]["future_typo"] = serde_json::json!(1);
            } else {
                body["built_on"]["future_typo"] = serde_json::json!(1);
            }
            let (status, _) = call(&router, "PUT", path.clone(), Some(body)).await;
            assert_eq!(status, StatusCode::OK, "{nested} typo kept");
            let saved = file_json(home.path(), PATTERNS_FILE);
            let saved = &saved["patterns"][0];
            let held = if nested == "transition" {
                saved["frames"][0]["transition"]["future_typo"].clone()
            } else {
                saved["built_on"]["future_typo"].clone()
            };
            assert_eq!(held, 1, "the {nested} field is in the file: {saved}");
        }
    }
}

/// #913 nested: the saves strict matching refused, through the router, on files
/// holding kept nested fields. Refusing a save there is worse than the silent drop
/// this replaces, so every one of these is a 200 and the field lands in the file:
/// a group deleted, saved, then sent back whole (undo); a layer duplicated under a
/// new id; a stack and a pattern saved under a new name; two pattern frames swapped,
/// each keeping its own transition's field; and a body silent about the fields,
/// which keeps the saved ones where the record has an id or a single place.
#[cfg(windows)]
#[tokio::test]
async fn nested_kept_fields_survive_delete_duplicate_rename_and_swap() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use canvas_proto::api::routes;
    use std::sync::Arc;
    use tower::ServiceExt;

    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let app_at = |home: &Path| {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Arc::new(App::new(
            Store::load_from(home),
            Arc::new(crate::common::FakeEngine::default()),
            Box::new(crate::common::FakeAdapter::default()),
            token.to_string(),
            "0.1.0-test".to_string(),
            tx,
        ));
        canvas_daemon::api::router(app)
    };
    let call = |router: &axum::Router, method: &str, path: String, body: Option<serde_json::Value>| {
        let token = token.to_string();
        let method = method.to_string();
        let router = router.clone();
        async move {
            let mut builder = Request::builder()
                .method(method.as_str())
                .uri(path)
                .header("host", "127.0.0.1:9430")
                .header("authorization", format!("Bearer {token}"));
            let text = body.map(|value| value.to_string());
            if text.is_some() {
                builder = builder.header("content-type", "application/json");
            }
            let request = builder.body(text.map_or_else(Body::empty, Body::from)).unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
            (status, value)
        }
    };
    let file_json = |home: &Path, file: &str| -> serde_json::Value {
        serde_json::from_str(&read_text(home, file)).unwrap()
    };
    let rewrite_json = |home: &Path, file: &str, edit: &dyn Fn(&mut serde_json::Value)| {
        let mut value = file_json(home, file);
        edit(&mut value);
        std::fs::write(home.join(file), serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    };
    let put_scene = |body: serde_json::Value| {
        let rev = body["rev"].clone();
        serde_json::json!({"scene": body, "expected_rev": rev})
    };

    // Delete a group, save, then undo by sending the group back whole.
    {
        let home = TempHome::new("nested-group-undo");
        seed(Kind::Scenes, home.path());
        rewrite_json(home.path(), SCENES_FILE, &|file| {
            file["scenes"][0]["groups"][0]["future_group"] = serde_json::json!(1);
        });
        let router = app_at(home.path());
        let (status, listed) = call(&router, "GET", routes::SCENES.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut scene = listed["scenes"][0].clone();
        let deleted = scene["groups"][0].clone();
        scene["groups"] = serde_json::json!([]);
        let (status, answer) = call(&router, "PUT", format!("{}/everything", routes::SCENES), Some(put_scene(scene))).await;
        assert_eq!(status, StatusCode::OK, "the delete saves: {answer}");

        let (status, listed) = call(&router, "GET", routes::SCENES.to_string(), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut scene = listed["scenes"][0].clone();
        scene["groups"].as_array_mut().unwrap().push(deleted);
        let (status, answer) = call(&router, "PUT", format!("{}/everything", routes::SCENES), Some(put_scene(scene))).await;
        assert_eq!(status, StatusCode::OK, "the undo sends the group back: {answer}");
        let saved = file_json(home.path(), SCENES_FILE);
        let restored = saved["scenes"][0]["groups"].as_array().unwrap().iter().find(|group| group["id"] == "g").expect("the group is back");
        assert_eq!(restored["future_group"], 1, "the restored group's field is in the file: {saved}");
    }

    // Duplicate a layer under a new id; a later silent write keeps both layers' fields.
    {
        let home = TempHome::new("nested-layer-duplicate");
        seed(Kind::Stacks, home.path());
        rewrite_json(home.path(), STACKS_FILE, &|file| {
            file["stacks"][0]["layers"][0]["future_layer"] = serde_json::json!(1);
            file["stacks"][0]["layers"][0]["mask"] = serde_json::json!({
                "effect": "solid", "props": {}, "source": "luma", "invert": false, "amount": 100,
                "future_mask": 1
            });
        });
        let router = app_at(home.path());
        let (status, shown) = call(&router, "GET", format!("{}/stack:Marker", routes::STACKS), None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        let mut body = shown["stack"].clone();
        let mut duplicate = body["layers"][0].clone();
        duplicate["id"] = serde_json::json!("l2");
        body["layers"].as_array_mut().unwrap().push(duplicate);
        let (status, answer) = call(&router, "PUT", format!("{}/stack:Marker", routes::STACKS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the duplicated layer saves: {answer}");
        let saved = file_json(home.path(), STACKS_FILE);
        let marker = saved["stacks"].as_array().unwrap().iter().find(|s| s["id"] == "stack:Marker").unwrap();
        assert_eq!(marker["layers"].as_array().unwrap().len(), 2, "both layers saved: {saved}");
        assert_eq!(marker["layers"][1]["id"], "l2", "the duplicate is second: {saved}");
        assert_eq!(marker["layers"][1]["future_layer"], 1, "the duplicate kept the layer field: {saved}");
        assert_eq!(marker["layers"][1]["mask"]["future_mask"], 1, "the duplicate kept the mask field: {saved}");

        let (status, shown) = call(&router, "GET", format!("{}/stack:Marker", routes::STACKS), None).await;
        assert_eq!(status, StatusCode::OK);
        let mut body = shown["stack"].clone();
        for layer in body["layers"].as_array_mut().unwrap() {
            layer.as_object_mut().unwrap().remove("future_layer");
            layer["mask"].as_object_mut().unwrap().remove("future_mask");
        }
        let (status, _) = call(&router, "PUT", format!("{}/stack:Marker", routes::STACKS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the silent stack saves");
        let saved = file_json(home.path(), STACKS_FILE);
        let marker = saved["stacks"].as_array().unwrap().iter().find(|s| s["id"] == "stack:Marker").unwrap();
        for layer in marker["layers"].as_array().unwrap() {
            assert_eq!(layer["future_layer"], 1, "the silent write kept the layer field: {saved}");
            assert_eq!(layer["mask"]["future_mask"], 1, "the silent write kept the mask field: {saved}");
        }
    }

    // A stack and a pattern saved under a new name keep their nested fields.
    {
        let home = TempHome::new("nested-new-names");
        seed(Kind::Stacks, home.path());
        rewrite_json(home.path(), STACKS_FILE, &|file| {
            file["stacks"][0]["future_stack"] = serde_json::json!(1);
            file["stacks"][0]["layers"][0]["future_layer"] = serde_json::json!(1);
            file["stacks"][0]["layers"][0]["mask"] = serde_json::json!({
                "effect": "solid", "props": {}, "source": "luma", "invert": false, "amount": 100,
                "future_mask": 1
            });
        });
        seed(Kind::Patterns, home.path());
        rewrite_json(home.path(), PATTERNS_FILE, &|file| {
            file["patterns"][0]["built_on"]["future_built"] = serde_json::json!(1);
            file["patterns"][0]["frames"][0]["transition"] = serde_json::json!({
                "kind": "fade", "ms": 100, "easing": "linear", "future_transition": 1
            });
            file["patterns"][0]["playback"] = serde_json::json!({"loop": false, "future_playback": 1});
        });
        let router = app_at(home.path());

        let (status, shown) = call(&router, "GET", format!("{}/stack:Marker", routes::STACKS), None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        let mut body = shown["stack"].clone();
        body["id"] = serde_json::json!("stack:Copied");
        body.as_object_mut().unwrap().remove("future_stack");
        let (status, answer) = call(&router, "PUT", format!("{}/stack:Copied", routes::STACKS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the stack under a new name saves: {answer}");
        let saved = file_json(home.path(), STACKS_FILE);
        let copied = saved["stacks"].as_array().unwrap().iter().find(|s| s["id"] == "stack:Copied").expect("the copy is saved");
        assert_eq!(copied["layers"][0]["future_layer"], 1, "the copy kept the layer field: {saved}");
        assert_eq!(copied["layers"][0]["mask"]["future_mask"], 1, "the copy kept the mask field: {saved}");

        let path = format!("{}/pattern:Marker", routes::PATTERNS);
        let (status, shown) = call(&router, "GET", path, None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        let mut body = shown;
        body["id"] = serde_json::json!("pattern:Copied");
        let (status, answer) = call(&router, "PUT", format!("{}/pattern:Copied", routes::PATTERNS), Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the pattern under a new name saves: {answer}");
        let saved = file_json(home.path(), PATTERNS_FILE);
        let copied = saved["patterns"].as_array().unwrap().iter().find(|p| p["id"] == "pattern:Copied").expect("the copy is saved");
        assert_eq!(copied["built_on"]["future_built"], 1, "the copy kept built_on's field: {saved}");
        assert_eq!(copied["frames"][0]["transition"]["future_transition"], 1, "the copy kept the transition's field: {saved}");
        assert_eq!(copied["playback"]["future_playback"], 1, "the copy kept the playback's field: {saved}");
    }

    // Two frames swapped keep each its own transition's field.
    {
        let home = TempHome::new("nested-frame-swap");
        std::fs::write(home.path().join(PATTERNS_FILE), pattern_file("Marker", 4, 2)).unwrap();
        rewrite_json(home.path(), PATTERNS_FILE, &|file| {
            file["patterns"][0]["frames"][0]["transition"] = serde_json::json!({
                "kind": "fade", "ms": 100, "easing": "linear", "future_transition": 1
            });
            file["patterns"][0]["frames"][1]["transition"] = serde_json::json!({
                "kind": "fade", "ms": 200, "easing": "linear", "future_transition": 2
            });
        });
        let router = app_at(home.path());
        let path = format!("{}/pattern:Marker", routes::PATTERNS);
        let (status, shown) = call(&router, "GET", path.clone(), None).await;
        assert_eq!(status, StatusCode::OK, "{shown}");
        let mut body = shown;
        body["frames"].as_array_mut().unwrap().reverse();
        let (status, answer) = call(&router, "PUT", path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "the swapped pattern saves: {answer}");
        let saved = file_json(home.path(), PATTERNS_FILE);
        let saved = &saved["patterns"][0];
        assert_eq!(saved["frames"][0]["transition"]["future_transition"], 2, "the frame now first kept its own field: {saved}");
        assert_eq!(saved["frames"][1]["transition"]["future_transition"], 1, "the frame now second kept its own field: {saved}");
        assert_eq!(saved["frames"][0]["transition"]["ms"], 200, "and its own transition: {saved}");
    }
}

/// #913: an export from a file holding a kept unknown field imports
/// into this version without refusal, and the field lands in the imported file. A field at
/// the bundle's top level is not part of any saved file: it is dropped at import, named here
/// so the behavior is a stated fact, not a surprise.
#[cfg(windows)]
#[tokio::test]
async fn an_export_holding_a_kept_field_imports_without_refusal() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use canvas_proto::api::routes;
    use std::sync::Arc;
    use tower::ServiceExt;

    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let app_at = |home: &Path| {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Arc::new(App::new(
            Store::load_from(home),
            Arc::new(crate::common::FakeEngine::default()),
            Box::new(crate::common::FakeAdapter::default()),
            token.to_string(),
            "0.1.0-test".to_string(),
            tx,
        ));
        canvas_daemon::api::router(app)
    };
    let call = |router: &axum::Router, method: &str, path: &str, body: Option<serde_json::Value>| {
        let token = token.to_string();
        let method = method.to_string();
        let path = path.to_string();
        let router = router.clone();
        async move {
            let mut builder = Request::builder()
                .method(method.as_str())
                .uri(path)
                .header("host", "127.0.0.1:9430")
                .header("authorization", format!("Bearer {token}"));
            let text = body.map(|value| value.to_string());
            if text.is_some() {
                builder = builder.header("content-type", "application/json");
            }
            let request = builder.body(text.map_or_else(Body::empty, Body::from)).unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 8 << 20).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
            (status, value)
        }
    };

    let home = TempHome::new("echo-export");
    let mut config = ConfigFile::default();
    config.settings.fps = 45;
    let text = toml::to_string_pretty(&config).unwrap().replacen(
        "[settings]\n",
        "[settings]\nfuture_setting = 913\n",
        1,
    );
    std::fs::write(home.path().join(CONFIG_FILE), &text).unwrap();
    seed(Kind::Displays, home.path());
    rewrite_json_display(home.path());
    let router = app_at(home.path());
    let (status, mut bundle) = call(&router, "GET", routes::CONFIG_EXPORT, None).await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
    assert_eq!(bundle["settings"]["future_setting"], 913, "the export carries the kept field: {bundle}");
    bundle["future_top_level"] = serde_json::json!(1);

    let target = TempHome::new("echo-import");
    let router = app_at(target.path());
    let (status, answer) = call(&router, "POST", routes::CONFIG_IMPORT, Some(bundle)).await;
    assert_eq!(status, StatusCode::OK, "the import is not refused: {answer}");
    let saved = read_text(target.path(), CONFIG_FILE);
    assert!(saved.contains("future_setting = 913"), "the kept field landed: {saved}");
    assert!(!saved.contains("future_top_level"), "a bundle-level field is dropped, as stated: {saved}");
    let displays: serde_json::Value =
        serde_json::from_str(&read_text(target.path(), DISPLAYS_FILE)).unwrap();
    assert_eq!(displays["displays"][0]["future_config"], 1, "the display field landed: {displays}");
}

/// #913: a newer version's export can hold a kept field whose value is
/// `null` — JSON has a null and TOML has no way to write one. Such a bundle still imports:
/// the unknown nulls are dropped on the way in (nested ones too), and the rest of the kept
/// fields land.
#[cfg(windows)]
#[tokio::test]
async fn an_export_holding_a_null_kept_field_imports_with_the_nulls_dropped() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use canvas_proto::api::routes;
    use std::sync::Arc;
    use tower::ServiceExt;

    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let app_at = |home: &Path| {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Arc::new(App::new(
            Store::load_from(home),
            Arc::new(crate::common::FakeEngine::default()),
            Box::new(crate::common::FakeAdapter::default()),
            token.to_string(),
            "0.1.0-test".to_string(),
            tx,
        ));
        canvas_daemon::api::router(app)
    };
    let call = |router: &axum::Router, method: &str, path: &str, body: Option<serde_json::Value>| {
        let token = token.to_string();
        let method = method.to_string();
        let path = path.to_string();
        let router = router.clone();
        async move {
            let mut builder = Request::builder()
                .method(method.as_str())
                .uri(path)
                .header("host", "127.0.0.1:9430")
                .header("authorization", format!("Bearer {token}"));
            let text = body.map(|value| value.to_string());
            if text.is_some() {
                builder = builder.header("content-type", "application/json");
            }
            let request = builder.body(text.map_or_else(Body::empty, Body::from)).unwrap();
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 8 << 20).await.unwrap();
            let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
            (status, value)
        }
    };

    let home = TempHome::new("null-export");
    let mut config = ConfigFile::default();
    config.settings.fps = 45;
    let text = toml::to_string_pretty(&config).unwrap().replacen(
        "[settings]\n",
        "[settings]\nfuture_setting = 913\n",
        1,
    );
    std::fs::write(home.path().join(CONFIG_FILE), &text).unwrap();
    let router = app_at(home.path());
    let (status, mut bundle) = call(&router, "GET", routes::CONFIG_EXPORT, None).await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
    bundle["settings"]["future_setting"] = serde_json::Value::Null;
    bundle["settings"]["future_nested"] = serde_json::json!({
        "inner": null,
        "keep": 1,
        "list": [null, { "deep": null, "x": 2 }],
    });

    let target = TempHome::new("null-import");
    let router = app_at(target.path());
    let (status, answer) = call(&router, "POST", routes::CONFIG_IMPORT, Some(bundle)).await;
    assert_eq!(status, StatusCode::OK, "the import is not refused: {answer}");
    let saved: toml::Value = toml::from_str(&read_text(target.path(), CONFIG_FILE)).expect("the imported config.toml parses");
    let settings = saved["settings"].as_table().expect("the settings table landed");
    assert!(!settings.contains_key("future_setting"), "the null field is dropped: {settings:?}");
    let nested = settings["future_nested"].as_table().expect("the nested kept field landed");
    assert!(!nested.contains_key("inner"), "the nested null is dropped: {nested:?}");
    assert_eq!(nested["keep"], toml::Value::Integer(1), "the kept sibling lands: {nested:?}");
    let list = nested["list"].as_array().expect("the kept list lands");
    assert_eq!(list.len(), 1, "the null element is dropped: {list:?}");
    assert_eq!(list[0]["x"], toml::Value::Integer(2), "the kept element lands: {list:?}");
    assert!(list[0].as_table().is_some_and(|t| !t.contains_key("deep")), "the deep null is dropped: {list:?}");
}

#[cfg(windows)]
fn rewrite_json_display(home: &Path) {
    let mut file: serde_json::Value =
        serde_json::from_str(&read_text(home, DISPLAYS_FILE)).unwrap();
    file["displays"][0]["future_config"] = serde_json::json!(1);
    std::fs::write(home.join(DISPLAYS_FILE), serde_json::to_vec_pretty(&file).unwrap()).unwrap();
}
