//! The `canvas-rgb` CLI.
//!
//! Every command talks to the daemon's API with the token file, prints a readable table
//! by default and JSON with `--json`, and exits non-zero with the API's error message
//! when something fails. A refused connection prints "daemon not running".
//!
//! One module per area. A command is a variant of its area's enum and an arm of the area's
//! `run_<area>`, which answers an [`Output`]; the binary prints it.

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::collections::BTreeMap;
use std::time::Duration;

use canvas_proto::peripheral::PeripheralAccess;
use canvas_proto::traits::Effect;

use crate::peer;

mod audio;
mod chains;
mod app;
mod check;
mod client;
mod config;
mod devices;
mod diag;
mod displays;
mod effects;
mod fans;
mod hardware;
mod lights;
mod output;
mod patterns;
mod peripherals;
mod preview;
mod props;
mod rollback;
mod runs;
mod scenes;
mod shared;
mod stacks;
mod status;
mod update;
#[cfg(test)]
mod displays_tests;
#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod effects_tests;
#[cfg(test)]
mod fans_tests;
#[cfg(test)]
mod parity;
#[cfg(test)]
mod scenes_tests;
#[cfg(test)]
mod stacks_tests;
#[cfg(test)]
mod previews_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod devices_tests;
#[cfg(test)]
mod fields_tests;

pub use audio::*;
pub use chains::*;
pub use app::*;
/// One test at a time moves `CANVAS_RGB_HOME`: the variable is process-wide, so every test
/// module that sets it holds this.
#[cfg(test)]
pub(crate) static HOME_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub use check::*;
pub use client::*;
pub use config::*;
pub use devices::*;
pub use diag::*;
pub use displays::*;
pub use effects::*;
pub use fans::*;
pub use hardware::*;
pub use lights::*;
pub use output::*;
pub use patterns::*;
pub use peripherals::*;
pub use preview::*;
pub use props::*;
pub use rollback::*;
use runs::*;
pub use scenes::*;
pub use shared::*;
pub use stacks::*;
pub use status::*;
pub use update::*;

/// The CLI's commands.
#[derive(Debug, Parser)]
#[command(name = "canvas-rgb", version, about = "canvas-rgb: lighting and fan control")]
pub struct Cli {
    /// Print the answer as JSON.
    #[arg(long, global = true)]
    pub json: bool,
    /// The API's base URL. Defaults to `http://127.0.0.1:9430`.
    #[arg(long, global = true, env = "CANVAS_RGB_API")]
    pub api: Option<String>,
    /// The command.
    #[command(subcommand)]
    pub command: Command,
}

/// The command names are fixed in `canvas_proto::cli`.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Show the daemon's status.
    Status,
    /// List the devices OpenRGB found.
    #[command(subcommand)]
    Devices(DevicesCommand),
    /// Show what canvas-rgb found on this PC and what it can control. Works with the background service stopped.
    Hardware,
    /// The lights: one per device zone, and one per part of a chain.
    #[command(subcommand)]
    Lights(LightsCommand),
    /// The effect library.
    #[command(subcommand)]
    Effects(EffectsCommand),
    /// The scenes.
    #[command(subcommand)]
    Scenes(ScenesCommand),
    /// The chains: resizable headers, and setting one up.
    #[command(subcommand)]
    Chains(ChainsCommand),
    /// The saved effect stacks.
    #[command(subcommand)]
    Stacks(StacksCommand),
    /// The saved patterns.
    #[command(subcommand)]
    Patterns(PatternsCommand),
    /// The lighting output.
    #[command(subcommand)]
    Output(OutputCommand),
    /// The fans.
    #[command(subcommand)]
    Fans(FansCommand),
    /// The numeric displays.
    #[command(subcommand)]
    Displays(DisplaysCommand),
    /// The peripherals: the mouse and the controller.
    #[command(subcommand)]
    Peripherals(PeripheralsCommand),
    /// The audio source and live audio test.
    #[command(subcommand)]
    Audio(AudioCommand),
    /// The live previews: pictures and LED colors of what plays.
    #[command(subcommand)]
    Preview(PreviewCommand),
    /// Diagnostics.
    #[command(subcommand)]
    Diag(DiagCommand),
    /// The configuration.
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Install a signed build through the service, with no permission prompt.
    Update(UpdateArgs),
    /// Go back to the version before the last update. Works with the background service stopped.
    #[command(after_help = ROLLBACK_FOR_SCRIPTS)]
    Rollback(RollbackArgs),
    /// The settings.
    #[command(subcommand)]
    Settings(SettingsCommand),
    /// Show the build, the PC and the service.
    About(AboutArgs),
    /// Switch safe start on or off. The daemon restarts when that changes the mode.
    SafeStart(SafeStartArgs),
    /// Dismiss or restore a hardware note. Keys are in `status --json`, under `faults`.
    #[command(subcommand)]
    Faults(FaultsCommand),
    /// The first-run setup panels.
    #[command(subcommand)]
    Setup(SetupCommand),
    /// Quit the daemon. The daemon applies `on_quit` and ends.
    Quit,
}

/// What `--json` prints on stdout when a command that writes under a run fails (`scenes
/// create|edit|delete`, `effects import|delete`, `effects preset save|replace|delete`, `stacks
/// save|delete`, `patterns save|delete`, `fans profile-save|profile-delete`), or one of `effects
/// check`, `effects source` and `effects preset list`: one document, `{"saved": <bool>, "run":
/// <run or null>, "error": "<text>"}`, for every kind of failure. `saved` is `true` only when the
/// daemon applied the change and only the run record failed to save. When `effects check` built a
/// full report with problems, that report is returned whole instead. `details` follows when the
/// daemon sent the raw error (#794). Any other command answers `None` and keeps its own output.
pub fn failure_document(command: &Command, error: &CliError) -> Option<serde_json::Value> {
    if let (Command::Effects(EffectsCommand::Check(_)), Some(body)) = (command, error.json_body()) {
        return Some(body.clone());
    }
    let run = match command {
        Command::Scenes(ScenesCommand::Create(args)) => args.run.as_deref(),
        Command::Scenes(ScenesCommand::Edit(args)) => Some(args.run.as_str()),
        Command::Scenes(ScenesCommand::Delete(args)) => Some(args.run.as_str()),
        Command::Effects(EffectsCommand::Import(args)) => args.run.as_deref(),
        Command::Effects(EffectsCommand::Delete(args)) => Some(args.run.as_str()),
        Command::Effects(EffectsCommand::Check(_) | EffectsCommand::Source(_)) => None,
        Command::Effects(EffectsCommand::Preset(PresetCommand::List(_))) => None,
        Command::Effects(EffectsCommand::Preset(PresetCommand::Save(args))) => args.run.as_deref(),
        Command::Effects(EffectsCommand::Preset(PresetCommand::Replace(args))) => Some(args.run.as_str()),
        Command::Effects(EffectsCommand::Preset(PresetCommand::Delete(args))) => Some(args.run.as_str()),
        Command::Stacks(StacksCommand::Save(args)) => args.run.as_deref(),
        Command::Stacks(StacksCommand::Import(args)) => args.run.as_deref(),
        Command::Stacks(StacksCommand::Delete(args)) => Some(args.run.as_str()),
        Command::Patterns(PatternsCommand::Save(args)) => args.run.as_deref(),
        Command::Patterns(PatternsCommand::Delete(args)) => Some(args.run.as_str()),
        Command::Fans(FansCommand::ProfileSave(args)) => args.run.as_deref(),
        Command::Fans(FansCommand::ProfileDelete(args)) => Some(args.run.as_str()),
        _ => return None,
    };
    let mut document = serde_json::json!({
        "saved": error.is_saved(),
        "run": run,
        "error": error.to_string(),
    });
    if let Some(details) = error.details() {
        document["details"] = details.into();
    }
    Some(document)
}
