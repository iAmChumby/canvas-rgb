//! CLI command names that tools, the installer and agentmode call. The CLI binary is
//! `canvas-rgb-cli.exe`, invoked as `canvas-rgb` through a `.cmd` shim on PATH.
//! Each command talks to the daemon API with the token file, and prints JSON with `--json`.

/// `canvas-rgb status`
pub const STATUS: &[&str] = &["status"];
/// `canvas-rgb devices list`
pub const DEVICES_LIST: &[&str] = &["devices", "list"];
/// `canvas-rgb effects list`
pub const EFFECTS_LIST: &[&str] = &["effects", "list"];
/// `canvas-rgb effects activate <Name|id> [--<prop> <value>]...`, e.g.
/// `canvas-rgb effects activate Solid --color #ff0000`. Names match case-insensitively.
pub const EFFECTS_ACTIVATE: &[&str] = &["effects", "activate"];
/// `canvas-rgb output pause|resume`
pub const OUTPUT_PAUSE: &[&str] = &["output", "pause"];
pub const OUTPUT_RESUME: &[&str] = &["output", "resume"];
/// `canvas-rgb fans status`
pub const FANS_STATUS: &[&str] = &["fans", "status"];
/// `canvas-rgb fans profile <name>`
pub const FANS_PROFILE: &[&str] = &["fans", "profile"];
/// `canvas-rgb diag readback`: colors per device as OpenRGB reports them.
pub const DIAG_READBACK: &[&str] = &["diag", "readback"];
/// `canvas-rgb diag dump-frames --effect <id> --frames <n> --out <dir>`: renders headless
/// (no devices), writing raw RGB frames for `tools/poison-compare`.
pub const DIAG_DUMP_FRAMES: &[&str] = &["diag", "dump-frames"];
/// `canvas-rgb diag bundle [--out <zip>]`: zips logs and config (G8).
pub const DIAG_BUNDLE: &[&str] = &["diag", "bundle"];
/// `canvas-rgb diag check [--problem <kind>]`: looks for the usual causes (#1126).
pub const DIAG_CHECK: &[&str] = &["diag", "check"];
/// `canvas-rgb diag fail-sensor <cpu|gpu|board:<name>> [--clear]`
pub const DIAG_FAIL_SENSOR: &[&str] = &["diag", "fail-sensor"];
/// `canvas-rgb config export <file>` / `canvas-rgb config import <file>` (G10)
pub const CONFIG_EXPORT: &[&str] = &["config", "export"];
pub const CONFIG_IMPORT: &[&str] = &["config", "import"];
/// `canvas-rgb update --file <installer> --sig <installer.sig>`: asks the service to install a
/// signed build as SYSTEM, with no permission prompt (#43). Prints the signed version it started.
pub const UPDATE: &[&str] = &["update"];
/// `canvas-rgb scenes list`: each scene's id and name, the active one marked (0.14.0).
pub const SCENES_LIST: &[&str] = &["scenes", "list"];
/// `canvas-rgb scenes set <name>`: sets a scene by name, case-insensitively; no match prints
/// the list and fails.
pub const SCENES_SET: &[&str] = &["scenes", "set"];
/// `canvas-rgb scenes order <scene>...`: names every scene once in the new order (#371).
pub const SCENES_ORDER: &[&str] = &["scenes", "order"];
/// `canvas-rgb scenes group move <group> --from <scene> --to <scene> [--copy] [--dry-run]` (#368).
pub const SCENES_GROUP_MOVE: &[&str] = &["scenes", "group", "move"];
/// `canvas-rgb effects source <id>`: prints an effect's HTML source, so a skill can read the
/// stock effects and tune them (#377).
pub const EFFECTS_SOURCE: &[&str] = &["effects", "source"];
/// `canvas-rgb scenes group order <scene> <group>...`: sets the order of a scene's groups (#384).
pub const SCENES_GROUP_ORDER: &[&str] = &["scenes", "group", "order"];
/// `--group <name>`, repeatable, on the commands that play an effect: play it on those groups
/// of the active scene only (`ActivateEffect.groups`).
pub const GROUP_FLAG: &str = "--group";
/// `canvas-rgb lights list [--json]`: every light with its id, LED count and whether it is
/// connected (#377).
pub const LIGHTS_LIST: &[&str] = &["lights", "list"];
/// `canvas-rgb scenes create <name> [--from <groups.json>] [--run <run>] [--dry-run]` (#377).
pub const SCENES_CREATE: &[&str] = &["scenes", "create"];
/// `canvas-rgb scenes edit <scene> --from <groups.json> --run <run> [--dry-run]` (#377).
pub const SCENES_EDIT: &[&str] = &["scenes", "edit"];
/// `canvas-rgb scenes delete <scene> --run <run> [--dry-run]` (#377).
pub const SCENES_DELETE: &[&str] = &["scenes", "delete"];
/// `canvas-rgb effects delete <id> [--keep-presets] --run <run>` (#377).
pub const EFFECTS_DELETE: &[&str] = &["effects", "delete"];
/// `canvas-rgb effects preset list <effect>` (#377).
pub const EFFECTS_PRESET_LIST: &[&str] = &["effects", "preset", "list"];
/// `canvas-rgb effects preset save <effect> <name> [--prop k=v]... --run <run>` (#377).
pub const EFFECTS_PRESET_SAVE: &[&str] = &["effects", "preset", "save"];
/// `canvas-rgb effects preset delete <effect> <name> --run <run>` (#377).
pub const EFFECTS_PRESET_DELETE: &[&str] = &["effects", "preset", "delete"];
