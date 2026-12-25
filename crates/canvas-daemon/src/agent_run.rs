//! The run record: what one agent run made, and the copy of a scene taken before the run
//! changes or deletes it (#377).
//!
//! A run is named by `canvas-rgb ... --run <run>`: 1 to 64 of `A-Z`, `a-z`, `0-9`, `.`, `_` and
//! `-`, never `..`, never a leading or trailing `.`, never a Windows device name (`con`, `nul`,
//! `com0`...), checked before it is ever joined to a path. The record is
//! `<home>/agent-runs/<run>.json`, where `<home>` is [`crate::paths::home`], so
//! `CANVAS_RGB_HOME` moves it. Every scene an `edit` or a `delete` is about to change is
//! written whole, first, to `<home>/agent-runs/<run>/<scene>.rev<rev>.json` (an id that is no
//! plain file name gets a hashed ASCII name there instead, see [`scene_copy_path`]): that copy is
//! the undo.
//!
//! Both files are written with [`crate::storage::write_json`] (a temporary file, then a rename),
//! so a crash leaves the file it had and never half of a new one.

use std::path::PathBuf;

use canvas_proto::scene::Scene;
use serde::{Deserialize, Serialize};

/// The folder of the run records, under the daemon's user tree.
pub const RUNS_DIR: &str = "agent-runs";

/// The most characters a run id holds.
pub const RUN_ID_MAX: usize = 64;

/// True when `run` is a run id: 1 to [`RUN_ID_MAX`] of `A-Z a-z 0-9 . _ -`, no `..`, no leading
/// or trailing `.` (Windows drops a trailing dot, so `x.` and `x` would share a folder), and
/// not a Windows device name.
pub fn is_run_id(run: &str) -> bool {
    !run.is_empty()
        && run.chars().count() <= RUN_ID_MAX
        && run
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !run.contains("..")
        && !run.starts_with('.')
        && !run.ends_with('.')
        && !is_device_name(run)
}

/// True when the part of `name` before its first dot is a Windows device name (`con`, `prn`,
/// `aux`, `nul`, `com0`-`com9`, `lpt0`-`lpt9`), in any case: `con.json` is the console too.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ["com", "lpt"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"))
        })
}

/// The refusal a bad run id gets: the rule, so the caller can fix it.
pub fn bad_run_id(run: &str) -> String {
    format!(
        "{run:?} is not a run id: use 1 to {RUN_ID_MAX} characters of A-Z, a-z, 0-9, '.', '_' or '-', with no '..', no '.' first or last, and not a Windows device name such as con or nul"
    )
}

/// Checks a run id before it is joined to any path.
pub fn check_run_id(run: &str) -> Result<(), String> {
    if is_run_id(run) {
        Ok(())
    } else {
        Err(bad_run_id(run))
    }
}

/// The folder of the run records: `<home>/agent-runs`.
pub fn runs_dir() -> PathBuf {
    crate::paths::home().join(RUNS_DIR)
}

/// One run's record in a given home: `<home>/agent-runs/<run>.json`.
pub fn record_path_in(home: &std::path::Path, run: &str) -> PathBuf {
    home.join(RUNS_DIR).join(format!("{run}.json"))
}

/// One run's record: `<home>/agent-runs/<run>.json`.
pub fn record_path(run: &str) -> PathBuf {
    record_path_in(&crate::paths::home(), run)
}

/// One run's folder of scene copies: `<home>/agent-runs/<run>`.
pub fn run_dir(run: &str) -> PathBuf {
    runs_dir().join(run)
}

/// The copy of one scene taken before a write:
/// `<home>/agent-runs/<run>/<id>.rev<rev>.json`.
///
/// That plain name is kept for the ids it always worked for — a run id in lower case — so
/// copies the released version wrote are still found. Any other id the daemon can mint (the
/// slug of "Café lights" is `café-lights`; "日本" slugs to itself) or hold gets
/// `<hash>.<stem>.rev<rev>.json` instead (#946, A-211): ASCII, in the same folder, unique
/// per id (the hash covers the whole id, so ids that differ only in their letters, or only
/// past the stem's length, are still two files), and never a device name, because it starts
/// with the hash. The scene inside carries its own id, so the name need not be reversible.
pub fn scene_copy_path(run: &str, id: &str, rev: u64) -> PathBuf {
    if is_run_id(id) && id == id.to_ascii_lowercase() {
        return run_dir(run).join(format!("{id}.rev{rev}.json"));
    }
    let hash = fnv1a(id);
    let stem = safe_stem(id);
    let stem = if stem.is_empty() { "scene" } else { stem.as_str() };
    run_dir(run).join(format!("{hash:016x}.{stem}.rev{rev}.json"))
}

/// True when a `changed_by_other` is false: the flag is left out of the record then, so a
/// record of a run nobody else has touched reads as it always did.
fn is_false(flag: &bool) -> bool {
    !*flag
}

/// One scene the run made, and the `rev` it was at when the run last wrote it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeScene {
    pub id: String,
    pub name: String,
    pub rev: u64,
    /// What the scene held when the run last saved it, over its content but not its `rev`
    /// ([`fingerprint_value`]): a recreated scene at the same `rev` is another scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Someone else changed the scene after the run saved it and the run then saved over it:
    /// the run may never delete it again, whatever the `rev` or the content say now.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_by_other: bool,
}

/// One user preset the run saved: the effect it belongs to and its name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadePreset {
    /// The effect's id, as the daemon names it.
    pub effect: String,
    /// The preset's name, as the daemon stored it.
    pub name: String,
    /// What the preset's props held when the run last saved it ([`fingerprint_value`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Someone else changed the preset after the run saved it: the run may not delete it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_by_other: bool,
}

/// One user effect the run imported: its id (`html:` and the file's stem).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeEffect {
    pub id: String,
    /// What the effect's source held when the run imported it: the text it sent
    /// ([`fingerprint_text`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Someone else changed the effect after the run imported it: the run may not delete it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_by_other: bool,
}

/// One stack or pattern the run made, and the `rev` it was at when the run last wrote it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeNamed {
    /// `stack` or `pattern`.
    pub kind: String,
    /// `stack:<name>` or `pattern:<name>`.
    pub id: String,
    /// The id without its prefix, as the daemon has it.
    pub name: String,
    /// The `rev` the run's last write saved at.
    pub rev: u64,
    /// What the stack or pattern held when the run last saved it, over its content but not
    /// its `rev` ([`fingerprint_value`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Someone else changed it after the run saved it and the run then saved over it: the
    /// run may never delete it again, whatever the `rev` or the content say now.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_by_other: bool,
}

/// One fan profile the run saved, with the `rev` and content it last saved it at: what the
/// name-only [`RunRecord::fan_profiles`] list cannot say (#856). An older record has no
/// details, and deletes by name alone, as before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MadeFanProfile {
    /// The profile's name, as the service holds it.
    pub name: String,
    /// The `rev` the run's last write saved at, when the daemon's answer carried one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
    /// What the profile held when the run last saved it, over its content but not its `rev`
    /// ([`fingerprint_value`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Someone else changed it after the run saved it and the run then saved over it: the
    /// run may never delete it again, whatever the `rev` or the content say now.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_by_other: bool,
}

/// A write that was about to be sent, or was sent and not yet noted: saved to the record before
/// the request goes out and removed once the record has its own update, so a crash in between
/// leaves a visible trace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pending {
    /// `create`, `edit` or `delete` for a scene; `preset-save`, `preset-delete`, `import` or
    /// `effect-delete` for the effects and presets; `stack-save`, `stack-delete`,
    /// `pattern-save` or `pattern-delete` for a stack or a pattern.
    pub op: String,
    /// What the write is about: the new scene's name for a `create`, the scene's id for an
    /// `edit` or a `delete`, `<effect>/<name>` for a preset, the file name for an `import`, the
    /// effect's id for an `effect-delete`, the stack's or pattern's id for its own writes.
    pub scene: String,
}

/// The record of one run: `agent-runs/<run>.json`. It is written as:
///
/// ```json
/// {
///   "run": "agent-20261115-1530",
///   "prior_active": "gaming",
///   "before": { "active": "gaming", "scenes": [], "group_states": [] },
///   "scenes": [{ "id": "night", "name": "Night", "rev": 1 }],
///   "presets": [{ "effect": "html:ink-drop", "name": "Night ink" }],
///   "effects": [{ "id": "html:night-ink" }],
///   "pending": [{ "op": "create", "scene": "Day" }]
/// }
/// ```
///
/// `pending`, `presets` and `effects` are left out when empty (an older record has none, and
/// still loads). `before` is the `scenes list --json` answer the run read at its first write, and
/// `scenes`, `presets` and `effects` are what the run made, in the order it made them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    /// The run's id, as `--run` gave it.
    pub run: String,
    /// The active scene when the run first wrote, so an undo knows what to switch back to.
    pub prior_active: String,
    /// The `scenes list --json` answer at the run's first write.
    pub before: serde_json::Value,
    /// What the run made, and where each scene stood at the run's last write.
    #[serde(default)]
    pub scenes: Vec<MadeScene>,
    /// The user presets the run saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub presets: Vec<MadePreset>,
    /// The user effects the run imported.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<MadeEffect>,
    /// The stacks and patterns the run made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named: Vec<MadeNamed>,
    /// The fan profiles the run saved (#831).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fan_profiles: Vec<String>,
    /// The same profiles with the `rev` and content each was last saved at (#856). Additive:
    /// the names stay in [`fan_profiles`](Self::fan_profiles) for a reader that knows no more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fan_profile_details: Vec<MadeFanProfile>,
    /// Writes sent, or about to be sent, that the record has not caught up with. An entry that
    /// stays is a write whose outcome this CLI never saw.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<Pending>,
}

impl RunRecord {
    /// A record for a run that has not written yet, from the scenes answer it read.
    pub fn start(run: &str, before: &serde_json::Value) -> Self {
        Self {
            run: run.to_string(),
            prior_active: active_of(before).to_string(),
            before: before.clone(),
            scenes: Vec::new(),
            presets: Vec::new(),
            effects: Vec::new(),
            named: Vec::new(),
            fan_profiles: Vec::new(),
            fan_profile_details: Vec::new(),
            pending: Vec::new(),
        }
    }

    /// Notes that a write is about to be sent. [`save`](Self::save) it before sending.
    pub fn begin(&mut self, op: &str, scene: &str) {
        self.pending.push(Pending { op: op.to_string(), scene: scene.to_string() });
    }

    /// Removes the first pending entry for this write: the record has caught up with it.
    pub fn finish(&mut self, op: &str, scene: &str) {
        if let Some(at) = self.pending.iter().position(|p| p.op == op && p.scene == scene) {
            self.pending.remove(at);
        }
    }

    /// What the record says about one scene, if the run made it.
    pub fn made(&self, id: &str) -> Option<&MadeScene> {
        self.scenes.iter().find(|scene| scene.id == id)
    }

    /// Notes a scene the run just made or saved: its `id`, its `name` and the `rev` it is at now.
    pub fn note(&mut self, scene: &Scene) {
        let value = serde_json::to_value(scene).unwrap_or(serde_json::Value::Null);
        self.note_value(&value);
    }

    /// Notes a scene from the document as the daemon answered it, fingerprint included. A
    /// `changed_by_other` the entry already carries survives: more saves by the run do not
    /// give a delete back once someone else is in the scene's history.
    pub fn note_value(&mut self, scene: &serde_json::Value) {
        let id = scene
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let changed_by_other = self.made(&id).is_some_and(|old| old.changed_by_other);
        let made = MadeScene {
            id,
            name: scene.get("name").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
            rev: scene.get("rev").and_then(|v| v.as_u64()).unwrap_or_default(),
            fingerprint: Some(fingerprint_value(scene)),
            changed_by_other,
        };
        match self.scenes.iter().position(|old| old.id == made.id) {
            Some(at) => self.scenes[at] = made,
            None => self.scenes.push(made),
        }
    }

    /// Marks the scene `id` as changed by someone else since the run saved it. Saved with the
    /// write that goes out next, so it stands even if that write fails.
    pub fn mark_scene_changed(&mut self, id: &str) {
        if let Some(old) = self.scenes.iter_mut().find(|scene| scene.id == id) {
            old.changed_by_other = true;
        }
    }

    /// Drops a scene the run just deleted: it is not a scene the run made any more.
    pub fn forget(&mut self, id: &str) {
        self.scenes.retain(|scene| scene.id != id);
    }

    /// The preset of `effect` named `name`, if the run saved it. Both match without regard to
    /// case: the daemon keeps one preset per name whatever its case.
    pub fn made_preset(&self, effect: &str, name: &str) -> Option<&MadePreset> {
        self.presets
            .iter()
            .find(|p| p.effect.eq_ignore_ascii_case(effect) && p.name.eq_ignore_ascii_case(name))
    }

    /// Notes a preset the run just saved, with the fingerprint of what the daemon answered
    /// (`None` when the answer carried no such preset). An entry already there takes the new
    /// fingerprint and keeps its `changed_by_other`.
    pub fn note_preset(&mut self, effect: &str, name: &str, fingerprint: Option<String>) {
        let at = self
            .presets
            .iter()
            .position(|p| p.effect.eq_ignore_ascii_case(effect) && p.name.eq_ignore_ascii_case(name));
        match at {
            Some(at) => {
                let changed_by_other = self.presets[at].changed_by_other;
                self.presets[at] = MadePreset {
                    effect: effect.to_string(),
                    name: name.to_string(),
                    fingerprint,
                    changed_by_other,
                };
            }
            None => self.presets.push(MadePreset {
                effect: effect.to_string(),
                name: name.to_string(),
                fingerprint,
                changed_by_other: false,
            }),
        }
    }

    /// Drops a preset the run just deleted.
    pub fn forget_preset(&mut self, effect: &str, name: &str) {
        self.presets
            .retain(|p| !(p.effect.eq_ignore_ascii_case(effect) && p.name.eq_ignore_ascii_case(name)));
    }

    /// Drops every preset of an effect the run just deleted along with its presets.
    pub fn forget_presets_of(&mut self, effect: &str) {
        self.presets.retain(|p| !p.effect.eq_ignore_ascii_case(effect));
    }

    /// The effect with this id (case aside), if the run imported it.
    pub fn made_effect(&self, id: &str) -> Option<&MadeEffect> {
        self.effects.iter().find(|e| e.id.eq_ignore_ascii_case(id))
    }

    /// Notes an effect the run just imported, with the fingerprint of the source it sent
    /// (`None` when there is none). An entry already there takes the
    /// new fingerprint and keeps its `changed_by_other`.
    pub fn note_effect(&mut self, id: &str, fingerprint: Option<String>) {
        let at = self.effects.iter().position(|e| e.id.eq_ignore_ascii_case(id));
        match at {
            Some(at) => {
                let changed_by_other = self.effects[at].changed_by_other;
                self.effects[at] = MadeEffect { id: id.to_string(), fingerprint, changed_by_other };
            }
            None => self.effects.push(MadeEffect {
                id: id.to_string(),
                fingerprint,
                changed_by_other: false,
            }),
        }
    }

    /// Drops an effect the run just deleted.
    pub fn forget_effect(&mut self, id: &str) {
        self.effects.retain(|e| !e.id.eq_ignore_ascii_case(id));
    }

    /// The stack or pattern of this `kind` (`stack` or `pattern`) and id, if the run made it.
    pub fn made_named(&self, kind: &str, id: &str) -> Option<&MadeNamed> {
        self.named.iter().find(|made| made.kind == kind && made.id == id)
    }

    /// Notes a stack or pattern the run just made or saved: its `kind`, its id, its name, the
    /// `rev` it is at now and the fingerprint of the document the daemon answered. A
    /// `changed_by_other` the entry already carries survives.
    pub fn note_named(&mut self, kind: &str, id: &str, name: &str, rev: u64, fingerprint: Option<String>) {
        let changed_by_other = self
            .made_named(kind, id)
            .is_some_and(|old| old.changed_by_other);
        let made = MadeNamed {
            kind: kind.to_string(),
            id: id.to_string(),
            name: name.to_string(),
            rev,
            fingerprint,
            changed_by_other,
        };
        match self.named.iter().position(|old| old.kind == kind && old.id == id) {
            Some(at) => self.named[at] = made,
            None => self.named.push(made),
        }
    }

    /// Marks the stack or pattern `id` as changed by someone else since the run saved it.
    /// Saved with the write that goes out next, so it stands even if that write fails.
    pub fn mark_named_changed(&mut self, kind: &str, id: &str) {
        if let Some(old) = self.named.iter_mut().find(|made| made.kind == kind && made.id == id) {
            old.changed_by_other = true;
        }
    }

    /// Drops a stack or pattern the run just deleted: it is not one the run made any more.
    pub fn forget_named(&mut self, kind: &str, id: &str) {
        self.named.retain(|made| !(made.kind == kind && made.id == id));
    }

    /// True when the run saved the fan profile `name`. Fan profile names are matched exactly, as
    /// the service matches them. An older record lists the name alone; a newer one has the
    /// detail to match.
    pub fn made_fan_profile(&self, name: &str) -> bool {
        self.fan_profiles.iter().any(|p| p == name)
            || self.fan_profile_details.iter().any(|d| d.name == name)
    }

    /// What the record says, beyond the name, about the fan profile `name`, if it has a detail.
    pub fn made_fan_profile_detail(&self, name: &str) -> Option<&MadeFanProfile> {
        self.fan_profile_details.iter().find(|d| d.name == name)
    }

    /// Notes a fan profile the run just saved: its name in the old list, and its `rev` and
    /// fingerprint in the detail. A `changed_by_other` the detail already carries survives.
    pub fn note_fan_profile(&mut self, name: &str, rev: Option<u64>, fingerprint: Option<String>) {
        if !self.fan_profiles.iter().any(|p| p == name) {
            self.fan_profiles.push(name.to_string());
        }
        let changed_by_other = self
            .made_fan_profile_detail(name)
            .is_some_and(|old| old.changed_by_other);
        let detail = MadeFanProfile {
            name: name.to_string(),
            rev,
            fingerprint,
            changed_by_other,
        };
        match self.fan_profile_details.iter().position(|d| d.name == name) {
            Some(at) => self.fan_profile_details[at] = detail,
            None => self.fan_profile_details.push(detail),
        }
    }

    /// Marks the fan profile `name` as changed by someone else since the run saved it. Saved
    /// with the write that goes out next, so it stands even if that write fails.
    pub fn mark_fan_profile_changed(&mut self, name: &str) {
        if let Some(old) = self.fan_profile_details.iter_mut().find(|d| d.name == name) {
            old.changed_by_other = true;
        }
    }

    /// Drops a fan profile the run just deleted.
    pub fn forget_fan_profile(&mut self, name: &str) {
        self.fan_profiles.retain(|p| p != name);
        self.fan_profile_details.retain(|d| d.name != name);
    }

    /// Writes the record where [`read`] looks for it, refusing a record that exists but cannot
    /// be read and copying a damaged one aside first.
    pub fn save(&self) -> Result<PathBuf, String> {
        self.save_at(&crate::paths::home())
    }

    /// [`RunRecord::save`] in a given home.
    pub fn save_at(&self, home: &std::path::Path) -> Result<PathBuf, String> {
        let path = record_path_in(home, &self.run);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("record.json");
        crate::storage::check_before_replace(&path, name, |body| {
            serde_json::from_slice::<RunRecord>(body).is_ok()
        })
        .map_err(|e| format!("could not write the run record at {}: {e}", path.display()))?;
        crate::storage::write_json(&path, self)
            .map_err(|e| format!("could not write the run record at {}: {e}", path.display()))?;
        Ok(path)
    }
}

/// The active scene id in a scenes answer.
fn active_of(answer: &serde_json::Value) -> &str {
    answer.get("active").and_then(|v| v.as_str()).unwrap_or_default()
}

/// How long a command waits for another command that holds the same run's record.
#[cfg(windows)]
const HOLD_WAIT_MS: u32 = 60_000;

/// Takes the run's record for this command, until the process ends: a command reads the record,
/// sends its write and saves the record, and a second command doing the same in between would
/// save its own copy over the first one's entry. The lock is a named mutex and not a file, so a
/// dry run leaves nothing behind, and Windows frees it when a command dies.
#[cfg(windows)]
fn hold(run: &str) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};

    thread_local! {
        static HELD: std::cell::RefCell<std::collections::HashSet<String>> = Default::default();
    }
    // The path as the file system compares it: two spellings of one run share a record.
    let path = record_path(run).to_string_lossy().to_lowercase();
    let name = format!("Local\\canvas-rgb-run-{}", sha256_hex(path.as_bytes()));
    if HELD.with(|held| held.borrow().contains(&name)) {
        return Ok(());
    }
    let failed = |e: String| format!("could not take the record of run {run}: {e}; nothing was sent");
    // SAFETY: the name is a valid string for the call. The handle stays open for the life of the
    // process, which is what keeps the mutex held.
    let handle = unsafe { CreateMutexW(None, false, &HSTRING::from(&name)) }.map_err(|e| failed(e.to_string()))?;
    // SAFETY: `handle` is the open mutex from the line above.
    let waited = unsafe { WaitForSingleObject(handle, HOLD_WAIT_MS) };
    if waited != WAIT_OBJECT_0 && waited != WAIT_ABANDONED {
        return Err(failed("another command is still using it".to_string()));
    }
    HELD.with(|held| held.borrow_mut().insert(name));
    Ok(())
}

#[cfg(not(windows))]
fn hold(_run: &str) -> Result<(), String> {
    Ok(())
}

/// The record of one run, or `Ok(None)` when the run has not written one yet. A record that is
/// there and cannot be read is an error: a create must not write over a record it cannot see.
pub fn read(run: &str) -> Result<Option<RunRecord>, String> {
    check_run_id(run)?;
    hold(run)?;
    read_file(run)
}

/// The record of one run, or the refusal an `edit` or a `delete` gives. A record that is not
/// there and one that cannot be read refuse the same way: either way this run has nothing to
/// show for the scene, so it may not change or remove it.
pub fn load(run: &str) -> Result<RunRecord, String> {
    check_run_id(run)?;
    hold(run)?;
    match read_file(run) {
        Ok(Some(record)) => Ok(record),
        _ => Err(no_record(run)),
    }
}

/// The refusal for a run this CLI has no record of.
pub fn no_record(run: &str) -> String {
    format!("no record of run {run}; nothing changed")
}

/// Reads the record's file, with no check of the run id: `Ok(None)` when it is not there.
fn read_file(run: &str) -> Result<Option<RunRecord>, String> {
    read_file_at(&crate::paths::home(), run)
}

/// [`read_file`] in a given home: the one load rule for a run record (missing, empty and
/// unreadable are told apart; a byte-order mark is skipped; a file over the cap is refused before
/// it is read).
pub fn read_file_at(home: &std::path::Path, run: &str) -> Result<Option<RunRecord>, String> {
    let path = record_path_in(home, run);
    // The record is a file under the user's home, so it goes through the daemon's one read
    // path: a file over the cap is refused before it is read, and a read error is never
    // treated as a missing record (#626, #635, #656).
    let bytes = match crate::paths::read_checked(&path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(None),
        Err(e) => return Err(format!("the run record at {} cannot be read: {e}", path.display())),
    };
    let bytes = crate::storage::without_bom(&bytes);
    if crate::storage::is_blank(bytes) {
        tracing::warn!(path = %path.display(), "the run record is empty; nothing is treated as held");
        return Ok(None);
    }
    serde_json::from_slice::<RunRecord>(bytes)
        .map(Some)
        .map_err(|e| format!("the run record at {} cannot be read: {e}", path.display()))
}

/// Writes the whole scene, as the daemon answered it, to its copy in the run's folder; the
/// path is returned. A scene is written before it is changed or deleted, and nothing is sent to
/// the daemon until this has returned `Ok`.
pub fn save_scene_copy(run: &str, scene: &serde_json::Value) -> Result<PathBuf, String> {
    check_run_id(run)?;
    let id = scene
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "the scene has no id, so it cannot be copied".to_string())?;
    // Any id the daemon minted can be copied: `scene_copy_path` gives an id that is no
    // plain file name a hashed ASCII one instead of refusing the scene (#946, A-211).
    let rev = scene
        .get("rev")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| format!("the scene {id} has no rev, so it cannot be copied"))?;
    let path = scene_copy_path(run, id, rev);
    crate::storage::write_json(&path, scene)
        .map_err(|e| format!("could not save the scene to {}: {e}", path.display()))?;
    Ok(path)
}

/// The FNV-1a lives in [`crate::faults::fnv1a`] now (#580 R7): the same stable hash names a run's
/// copies and a hardware note's dismissal key.
use crate::faults::fnv1a;

/// `text` as a piece of a file name: at most 40 of `A-Z a-z 0-9 - _`, anything else an `_`.
/// A copy's name starts with its hash, so no piece can make a Windows device name.
fn safe_stem(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .take(40)
        .collect()
}

/// The copy of one user preset taken before it is deleted:
/// `<home>/agent-runs/<run>/presets/<hash>.<effect>.<name>.json`. The hash covers the effect, the
/// name and the whole preset, so a preset saved again with other props is a new file.
pub fn preset_copy_path(run: &str, effect: &str, name: &str, content: &str) -> PathBuf {
    let hash = fnv1a(&format!("{effect}\0{name}\0{content}"));
    run_dir(run)
        .join("presets")
        .join(format!("{hash:016x}.{}.{}.json", safe_stem(effect), safe_stem(name)))
}

/// The copy of one user effect taken before it is deleted or written over:
/// `<home>/agent-runs/<run>/effects/<hash>.<id>.json`.
pub fn effect_copy_path(run: &str, id: &str, content: &str) -> PathBuf {
    let hash = fnv1a(&format!("{id}\0{content}"));
    run_dir(run).join("effects").join(format!("{hash:016x}.{}.json", safe_stem(id)))
}

/// Writes the whole preset, as the daemon answered it, with the effect it belongs to, to its copy
/// in the run's folder; the path is returned. Nothing is sent to the daemon until this has
/// returned `Ok`.
pub fn save_preset_copy(run: &str, effect: &str, preset: &serde_json::Value) -> Result<PathBuf, String> {
    check_run_id(run)?;
    let name = preset
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "the preset has no name, so it cannot be copied".to_string())?;
    let content = serde_json::to_string(preset).map_err(|e| e.to_string())?;
    let path = preset_copy_path(run, effect, name, &content);
    let doc = serde_json::json!({ "effect": effect, "preset": preset });
    crate::storage::write_json(&path, &doc)
        .map_err(|e| format!("could not save the preset to {}: {e}", path.display()))?;
    Ok(path)
}

/// Writes a fan profile, as the daemon answered it, to its copy in the run's folder,
/// `<home>/agent-runs/<run>/fan-profiles/<hash>.<name>.json`; the path is returned. The file is
/// the API's own document, so `fans profile-save <name> --from` reads it back (without its `rev`).
pub fn save_fan_profile_copy(run: &str, name: &str, profile: &serde_json::Value) -> Result<PathBuf, String> {
    check_run_id(run)?;
    let content = serde_json::to_string(profile).map_err(|e| e.to_string())?;
    let hash = fnv1a(&format!("{name}\0{content}"));
    let path = run_dir(run).join("fan-profiles").join(format!("{hash:016x}.{}.json", safe_stem(name)));
    crate::storage::write_json(&path, profile)
        .map_err(|e| format!("could not save the fan profile to {}: {e}", path.display()))?;
    Ok(path)
}

/// Writes a user effect's whole content (its id, its file name, its source and, for a delete, its
/// presets) to its copy in the run's folder; the path is returned. Nothing is sent to the daemon
/// until this has returned `Ok`.
pub fn save_effect_copy(run: &str, doc: &serde_json::Value) -> Result<PathBuf, String> {
    check_run_id(run)?;
    let id = doc
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "the effect has no id, so it cannot be copied".to_string())?;
    let content = serde_json::to_string(doc).map_err(|e| e.to_string())?;
    let path = effect_copy_path(run, id, &content);
    crate::storage::write_json(&path, doc)
        .map_err(|e| format!("could not save the effect to {}: {e}", path.display()))?;
    Ok(path)
}

/// The copy of one stack or pattern taken before a run changes or deletes it:
/// `<home>/agent-runs/<run>/<kind>s/<hash>.<id>.json`. The hash covers the kind, the id and the
/// whole document, so a document saved again with other content is a new file.
pub fn named_copy_path(run: &str, kind: &str, id: &str, content: &str) -> PathBuf {
    let hash = fnv1a(&format!("{kind}\0{id}\0{content}"));
    run_dir(run)
        .join(format!("{kind}s"))
        .join(format!("{hash:016x}.{}.json", safe_stem(id)))
}

/// Writes the whole stack or pattern, as the daemon answered it, to its copy in the run's
/// folder; the path is returned. Nothing is sent to the daemon until this has returned `Ok`.
pub fn save_named_copy(
    run: &str,
    kind: &str,
    id: &str,
    doc: &serde_json::Value,
) -> Result<PathBuf, String> {
    check_run_id(run)?;
    let content = serde_json::to_string(doc).map_err(|e| e.to_string())?;
    let path = named_copy_path(run, kind, id, &content);
    crate::storage::write_json(&path, doc)
        .map_err(|e| format!("could not save the {kind} to {}: {e}", path.display()))?;
    Ok(path)
}

/// What a thing held when the run last saved it, as a SHA-256 hex digest over its canonical
/// JSON: object keys sorted at every level, arrays in order, and the top-level `rev` left
/// out, so a `rev` bump with the same content is the same fingerprint and other content at
/// the same `rev` is not. The digest is over the document the daemon answered, never over
/// what a command meant to send.
pub fn fingerprint_value(value: &serde_json::Value) -> String {
    let mut text = String::new();
    canonical_into(value, true, &mut text);
    sha256_hex(text.as_bytes())
}

/// The fingerprint of an effect's source: the digest of its bytes.
pub fn fingerprint_text(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

/// Canonical JSON into `out`, as [`fingerprint_value`] describes it. `top` is the document
/// itself, whose own `rev` is left out.
fn canonical_into(value: &serde_json::Value, top: bool, out: &mut String) {
    match value {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(true) => out.push_str("true"),
        serde_json::Value::Bool(false) => out.push_str("false"),
        serde_json::Value::Number(number) => out.push_str(&number.to_string()),
        serde_json::Value::String(text) => {
            out.push_str(&serde_json::to_string(text).unwrap_or_default())
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                canonical_into(item, false, out);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            let mut first = true;
            for key in keys {
                if top && key == "rev" {
                    continue;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                out.push_str(&serde_json::to_string(key).unwrap_or_default());
                out.push(':');
                canonical_into(map.get(key).unwrap_or(&serde_json::Value::Null), false, out);
            }
            out.push('}');
        }
    }
}

/// The round constants of SHA-256 (FIPS 180-4): the fractional parts of the cube roots of the
/// first sixty-four primes. Hand-rolled so the record needs no new dependency.
const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 of `bytes`, as lowercase hex (FIPS 180-4).
fn sha256_hex(bytes: &[u8]) -> String {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut message = bytes.to_vec();
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    // The padding above makes the length a whole number of 64-byte blocks.
    for chunk in message.chunks(64) {
        let mut words = [0u32; 64];
        for (at, word) in words.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                chunk[4 * at],
                chunk[4 * at + 1],
                chunk[4 * at + 2],
                chunk[4 * at + 3],
            ]);
        }
        for at in 16..64 {
            let s0 = words[at - 15].rotate_right(7) ^ words[at - 15].rotate_right(18) ^ (words[at - 15] >> 3);
            let s1 = words[at - 2].rotate_right(17) ^ words[at - 2].rotate_right(19) ^ (words[at - 2] >> 10);
            words[at] = words[at - 16]
                .wrapping_add(s0)
                .wrapping_add(words[at - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
            state[0], state[1], state[2], state[3], state[4], state[5], state[6], state[7],
        );
        for at in 0..64 {
            let sum1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(sum1)
                .wrapping_add(choose)
                .wrapping_add(SHA256_K[at])
                .wrapping_add(words[at]);
            let sum0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = sum0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *slot = slot.wrapping_add(value);
        }
    }
    state.iter().map(|word| format!("{word:08x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_id_is_one_to_sixty_four_of_the_safe_characters_and_never_dot_dot() {
        let longest = "a".repeat(RUN_ID_MAX);
        let too_long = "a".repeat(RUN_ID_MAX + 1);
        for good in ["a", "agent-20261115-1530", "Agent_1.2", "_", "-", "console", "com10", "a.b", longest.as_str()] {
            assert!(is_run_id(good), "{good:?} is a run id");
        }
        for bad in [
            "", "..", "../x", "a/b", r"a\b", "a b", too_long.as_str(), "a..b", "café", "a:b",
            ".", ".x", "x.", "con", "CON", "Nul", "aux", "prn", "com1", "COM9", "lpt1", "LPT9", "con.json",
            "nul.x.y", "com0", "COM0", "lpt0", "Lpt0.txt", "conin$", "conout$", "con$",
        ] {
            assert!(!is_run_id(bad), "{bad:?} is not a run id");
        }
        assert!(check_run_id("../x").unwrap_err().contains("is not a run id"));
        assert!(check_run_id("agent-1").is_ok());
    }

    #[test]
    fn a_record_without_pending_loads_and_saves_without_it() {
        let old = r#"{ "run": "r", "prior_active": "a", "before": {}, "scenes": [] }"#;
        let mut record: RunRecord = serde_json::from_str(old).expect("an old record loads");
        assert!(record.pending.is_empty());
        assert!(!serde_json::to_string(&record).unwrap().contains("pending"));
        record.begin("create", "Night");
        record.begin("delete", "night");
        record.finish("create", "Night");
        assert_eq!(record.pending, vec![Pending { op: "delete".into(), scene: "night".into() }]);
        assert!(serde_json::to_string(&record).unwrap().contains("\"pending\""));
    }

    #[test]
    fn a_record_without_presets_or_effects_loads_and_saves_without_them() {
        let old = r#"{ "run": "r", "prior_active": "a", "before": {}, "scenes": [] }"#;
        let mut record: RunRecord = serde_json::from_str(old).expect("an old record loads");
        assert!(record.presets.is_empty() && record.effects.is_empty(), "the lists default to empty");
        let text = serde_json::to_string(&record).unwrap();
        assert!(!text.contains("presets") && !text.contains("effects"), "empty lists are left out: {text}");

        record.note_preset("html:ink", "Night", None);
        record.note_preset("HTML:INK", "NIGHT", None);
        record.note_effect("html:ink", None);
        record.note_effect("HTML:Ink", None);
        assert_eq!(record.presets.len(), 1, "one preset, whatever the case: {:?}", record.presets);
        assert_eq!(record.effects.len(), 1, "one effect, whatever the case: {:?}", record.effects);
        assert!(record.made_preset("html:INK", "night").is_some());
        assert!(record.made_preset("html:ink", "Day").is_none());
        assert!(record.made_preset("html:other", "Night").is_none());
        assert!(record.made_effect("HTML:ink").is_some());
        assert!(record.made_effect("html:other").is_none());
        let text = serde_json::to_string(&record).unwrap();
        assert!(text.contains("\"presets\"") && text.contains("\"effects\""), "{text}");
        let back: RunRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back, record, "a record with the lists reads back the same");

        record.note_preset("html:ink", "Day", None);
        record.note_preset("html:other", "Day", None);
        record.forget_preset("html:ink", "night");
        assert_eq!(record.presets.len(), 2, "only Night of html:ink went: {:?}", record.presets);
        record.forget_presets_of("HTML:ink");
        assert_eq!(
            record.presets,
            vec![MadePreset {
                effect: "html:other".into(),
                name: "Day".into(),
                fingerprint: None,
                changed_by_other: false,
            }]
        );
        record.forget_effect("html:INK");
        assert!(record.effects.is_empty());
    }

    #[test]
    fn a_copy_is_named_by_its_content_and_never_by_a_path_a_name_can_steer() {
        let first = preset_copy_path("r", "html:ink", "a/../b", "{\"props\":1}");
        let second = preset_copy_path("r", "html:ink", "a/../b", "{\"props\":2}");
        let other_name = preset_copy_path("r", "html:ink", "a_.._b", "{\"props\":1}");
        assert_ne!(first, second, "other props are another file");
        assert_ne!(first, other_name, "two names that read alike are two files");
        for path in [&first, &second, &other_name] {
            assert_eq!(path.parent().unwrap(), run_dir("r").join("presets"), "{path:?} stays in the run's folder");
            let file = path.file_name().unwrap().to_string_lossy();
            assert!(
                !file.contains('/') && !file.contains('\\') && !file.contains("..") && !file.contains(':'),
                "{file}"
            );
        }
        let a = effect_copy_path("r", "html:con", "x");
        let b = effect_copy_path("r", "html:con", "y");
        assert_ne!(a, b);
        assert_eq!(a.parent().unwrap(), run_dir("r").join("effects"));
        let file = a.file_name().unwrap().to_string_lossy().into_owned();
        assert!(file.ends_with(".html_con.json"), "{file}");
    }

    #[test]
    fn a_scene_copy_name_works_for_the_ids_the_daemon_mints() {
        // A plain id keeps the released name, so copies already on disk are still found.
        let plain = scene_copy_path("r", "movie", 7);
        assert_eq!(plain.file_name().unwrap().to_string_lossy(), "movie.rev7.json");

        // The daemon slugs "Café lights" to "café-lights" and "日本" to itself: neither is
        // a run id, and both must still copy under an ASCII name in the run's folder.
        for id in ["café-lights", "日本", "con", "CON"] {
            let path = scene_copy_path("r", id, 7);
            assert_eq!(path.parent().unwrap(), run_dir("r"), "{id}: stays in the run's folder");
            let file = path.file_name().unwrap().to_string_lossy();
            assert!(file.is_ascii(), "{id}: {file} works as a file name");
            assert!(file.ends_with(".rev7.json"), "{id}: {file} keeps the rev");
            assert!(!is_device_name(&file), "{id}: {file} is no device name");
            assert!(!file.contains(".."), "{id}: {file}");
        }

        // Two ids that differ only in their letters are two copies, even read case-blind
        // (Windows file names are): "Night" must not land on "night"'s file.
        let lower = scene_copy_path("r", "night", 7).file_name().unwrap().to_string_lossy().into_owned();
        let upper = scene_copy_path("r", "Night", 7).file_name().unwrap().to_string_lossy().into_owned();
        assert_ne!(lower.to_lowercase(), upper.to_lowercase(), "{lower} vs {upper}");
        let cafe_lower = scene_copy_path("r", "café", 7).file_name().unwrap().to_string_lossy().into_owned();
        let cafe_upper = scene_copy_path("r", "Café", 7).file_name().unwrap().to_string_lossy().into_owned();
        assert_ne!(cafe_lower.to_lowercase(), cafe_upper.to_lowercase(), "{cafe_lower} vs {cafe_upper}");
        assert_ne!(scene_copy_path("r", "café-lights", 7), scene_copy_path("r", "cafe-lights", 7));
    }

    #[test]
    fn sha256_matches_the_published_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn a_fingerprint_ignores_the_rev_and_the_key_order_but_not_the_content() {
        let first: serde_json::Value = serde_json::from_str(r#"{"id":"s","rev":3,"layers":[{"opacity":70,"id":"l2"}]}"#).unwrap();
        let same: serde_json::Value = serde_json::from_str(r#"{"layers":[{"id":"l2","opacity":70}],"rev":9,"id":"s"}"#).unwrap();
        let other: serde_json::Value = serde_json::from_str(r#"{"id":"s","rev":3,"layers":[{"id":"l2","opacity":60}]}"#).unwrap();
        assert_eq!(fingerprint_value(&first), fingerprint_value(&same), "the rev and the key order are not content");
        assert_ne!(fingerprint_value(&first), fingerprint_value(&other), "other content at the same rev is not the same thing");
        // A nested rev is content: only the document's own is left out.
        let nested: serde_json::Value = serde_json::from_str(r#"{"id":"s","rev":3,"layer":{"rev":1}}"#).unwrap();
        let nested_other: serde_json::Value = serde_json::from_str(r#"{"id":"s","rev":3,"layer":{"rev":2}}"#).unwrap();
        assert_ne!(fingerprint_value(&nested), fingerprint_value(&nested_other));
    }

    #[test]
    fn a_record_without_fingerprints_loads_and_a_changed_flag_survives_a_later_note() {
        let old = r#"{
            "run": "r", "prior_active": "a", "before": {},
            "scenes": [{ "id": "night", "name": "Night", "rev": 4 }],
            "presets": [{ "effect": "html:ink", "name": "Night" }],
            "effects": [{ "id": "html:ink" }],
            "named": [{ "kind": "stack", "id": "stack:x", "name": "x", "rev": 2 }],
            "fan_profiles": ["Night"]
        }"#;
        let mut record: RunRecord = serde_json::from_str(old).expect("an old record loads");
        assert!(record.scenes[0].fingerprint.is_none() && !record.scenes[0].changed_by_other);
        assert!(record.presets[0].fingerprint.is_none() && !record.presets[0].changed_by_other);
        assert!(record.effects[0].fingerprint.is_none() && !record.effects[0].changed_by_other);
        assert!(record.named[0].fingerprint.is_none() && !record.named[0].changed_by_other);
        assert!(record.made_fan_profile("Night"), "a name-only record still lists its profiles");
        assert!(record.made_fan_profile_detail("Night").is_none(), "but has no detail to check against");
        let text = serde_json::to_string(&record).unwrap();
        assert!(!text.contains("fingerprint") && !text.contains("changed_by_other"), "defaults are left out: {text}");
        assert!(!text.contains("fan_profile_details"), "{text}");

        record.mark_scene_changed("night");
        record.mark_named_changed("stack", "stack:x");
        record.note_value(&serde_json::json!({ "id": "night", "name": "Night", "rev": 5, "groups": [] }));
        record.note_named("stack", "stack:x", "x", 3, Some("fp".into()));
        assert!(record.scenes[0].changed_by_other, "a later note does not clear the flag");
        assert!(record.scenes[0].fingerprint.is_some(), "and the note still records the content");
        assert!(record.named[0].changed_by_other);

        record.note_fan_profile("Night", Some(1), Some("fp".into()));
        assert_eq!(record.fan_profiles, ["Night"], "the name is listed once");
        let detail = record.made_fan_profile_detail("Night").expect("a detail");
        assert_eq!((detail.rev, detail.fingerprint.as_deref()), (Some(1), Some("fp")));
        record.mark_fan_profile_changed("Night");
        record.note_fan_profile("Night", Some(2), Some("fp2".into()));
        assert!(record.made_fan_profile_detail("Night").expect("a detail").changed_by_other);
        record.forget_fan_profile("Night");
        assert!(!record.made_fan_profile("Night") && record.fan_profile_details.is_empty());
    }
}
