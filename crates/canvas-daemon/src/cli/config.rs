//! `canvas-rgb config ...`

use super::*;

/// `canvas-rgb config ...`
#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Export everything as one JSON file.
    Export {
        /// Where to write the export. The file must not exist yet; an existing file is not overwritten.
        file: String,
    },
    /// Import a file that `config export` wrote.
    Import {
        /// The file to read.
        file: String,
    },
}

/// `canvas-rgb config export <file>`.
///
/// Writes a new file only: an existing file is never written over.
pub fn config_export(api: &dyn Api, file: &str, json: bool) -> Result<Output, CliError> {
    let answer = api.call("GET", canvas_proto::api::routes::CONFIG_EXPORT, None)?;
    let text = serde_json::to_string_pretty(&answer)
        .map_err(|e| CliError::Other(format!("could not format the export: {e}")))?;
    let bytes = text.len();
    write_new_file(file, text.as_bytes())?;
    Ok(if json {
        Output::Json(serde_json::json!({ "file": file, "bytes": bytes }))
    } else {
        Output::Text(format!("wrote {file}\n"))
    })
}

/// `canvas-rgb config import <file>`.
pub fn config_import(api: &dyn Api, file: &str, json: bool) -> Result<Output, CliError> {
    // The bundle is a daemon config file: read through the daemon's one read path, so a file
    // over the size cap for a bundle is refused instead of read whole (#635).
    let bytes = crate::paths::read_checked_up_to(std::path::Path::new(file), crate::paths::MAX_BUNDLE_BYTES)
        .map_err(|e| CliError::Other(format!("could not read {file}: {e}")))?
        .ok_or_else(|| CliError::Other(format!("could not read {file}: it does not exist")))?;
    let text = String::from_utf8(bytes)
        .map_err(|_| CliError::Other(format!("{file} is not text (UTF-8)")))?;
    // Check it parses before sending it, so the error is clear.
    serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|e| CliError::Other(format!("{file} is not valid JSON: {e}")))?;
    let answer = api.call("POST", canvas_proto::api::routes::CONFIG_IMPORT, Some(&text))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let fans = match (answer["fans"]["restored"].as_bool(), answer["fans"]["reason"].as_str()) {
            (Some(true), _) => "the fan profiles were restored\n".to_string(),
            (_, Some(reason)) => format!("the fan profiles were not restored: {reason}\n"),
            // A daemon from before #862 says nothing about the fans.
            _ => String::new(),
        };
        Output::Text(format!("imported {file}\n{fans}"))
    })
}

/// Runs one `canvas-rgb config` command.
pub fn run_config(api: &dyn Api, command: &ConfigCommand, json: bool) -> Result<Output, CliError> {
    match command {
        ConfigCommand::Export { file } => config_export(api, file, json),
        ConfigCommand::Import { file } => config_import(api, file, json),
    }
}
