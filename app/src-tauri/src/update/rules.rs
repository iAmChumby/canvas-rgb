//! What may be offered and downloaded: the version rule, the download address rule, and the
//! constants that name the release feed and its signing key.

use semver::Version;

/// GitHub's `latest` never points at a pre-release, so this feed carries stable releases only.
pub const ENDPOINT: &str = "https://github.com/iAmChumby/canvas-rgb/releases/latest/download/latest.json";

/// The release signing key (minisign public key, as `tauri signer generate` writes it). The
/// private half is the `UPDATE_SIGNING_KEY` Actions secret. The service checks installers against
/// the same constant. `plugins.updater.pubkey` in `tauri.conf.json` repeats it for the plugin's own
/// config; a test keeps the two equal.
pub const PUBKEY: &str = canvas_proto::consts::UPDATE_PUBKEY;

/// The manifest key of our one build (`platforms` in `latest.json`).
pub const TARGET: &str = "windows-x86_64";

/// The download rules `canvas-rgb rollback` shares.
pub use canvas_client::release::DownloadPolicy;

/// A release is an update when it is strictly newer than the running version and is not a
/// pre-release. Build metadata (`+abc`) never counts toward the order.
pub fn is_update(current: &Version, release: &Version) -> bool {
    release.pre.is_empty() && core(release) > core(current)
}

/// The running version again, only when setup reported that its install did not finish: never
/// an older one. The signature check is the same as for any update.
pub fn is_repair(current: &Version, release: &Version, failed: Option<&Version>) -> bool {
    core(release) == core(current) && failed.is_some_and(|f| core(f) == core(current))
}

fn core(v: &Version) -> Version {
    Version {
        build: semver::BuildMetadata::EMPTY,
        ..v.clone()
    }
}

/// The installer's file name for a version: `canvas-rgb-setup-0.1.1.exe`. Only the three numbers
/// are used, so nothing in a version string can reach the path.
pub fn installer_file_name(version: &Version) -> String {
    format!("canvas-rgb-setup-{}.{}.{}.exe", version.major, version.minor, version.patch)
}
