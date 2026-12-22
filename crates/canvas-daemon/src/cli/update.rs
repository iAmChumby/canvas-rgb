//! `canvas-rgb update`.

use super::*;

/// `canvas-rgb update --file <installer> --sig <installer.sig>`
#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// The installer (`canvas-rgb-<version>-setup.exe`).
    #[arg(long)]
    pub file: String,
    /// The installer's `.sig` file from the release.
    #[arg(long)]
    pub sig: String,
}

impl UpdateArgs {
    /// Builds the request body: the installer as an absolute path and the text of the `.sig`
    /// file. The service checks the signature itself; this only fails on a missing file.
    pub fn request(&self) -> Result<canvas_proto::api::InstallUpdateRequest, String> {
        let installer = std::path::absolute(&self.file)
            .map_err(|e| format!("could not resolve {}: {e}", self.file))?;
        if !installer.is_file() {
            return Err(format!("{} is not a file", installer.display()));
        }
        let signature = std::fs::read_to_string(&self.sig)
            .map_err(|e| format!("could not read the signature file {}: {e}", self.sig))?;
        Ok(canvas_proto::api::InstallUpdateRequest {
            installer: installer.to_string_lossy().into_owned(),
            signature: signature.trim().to_string(),
        })
    }
}

/// `canvas-rgb update --file <installer> --sig <sig file>`.
///
/// The service runs setup as SYSTEM, so there is no permission prompt. Any refusal (a bad
/// signature, an older version, an install already running, the service down) exits non-zero
/// with the service's message.
pub fn update(api: &dyn Api, args: &UpdateArgs, json: bool) -> Result<Output, CliError> {
    let request = args.request()?;
    let body = serde_json::to_string(&request)
        .map_err(|e| CliError::Other(format!("could not build the request: {e}")))?;
    let answer = api.call("POST", canvas_proto::api::routes::UPDATE_INSTALL, Some(&body))?;
    Ok(if json {
        Output::Json(answer)
    } else {
        let version = answer.get("version").and_then(|v| v.as_str()).unwrap_or("?");
        Output::Text(format!("the service started the update to {version}\n"))
    })
}
