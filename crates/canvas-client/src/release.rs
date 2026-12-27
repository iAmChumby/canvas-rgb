//! Where a release may be downloaded from and how its signature is checked. The tray's update,
//! `canvas-rgb rollback` and the background service's install all use these.

use base64::Engine;
use minisign_verify::{PublicKey, Signature};
use url::Url;

/// Hosts a release download may come from: the release page and GitHub's asset hosts.
pub const ALLOWED_HOSTS: &[&str] = &[
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// Where a download may come from. Production: `https` on [`ALLOWED_HOSTS`], default port.
/// The tests widen it to a loopback server.
#[derive(Debug, Clone)]
pub struct DownloadPolicy {
    pub https_only: bool,
    pub hosts: Vec<String>,
}

impl DownloadPolicy {
    pub fn production() -> Self {
        DownloadPolicy {
            https_only: true,
            hosts: ALLOWED_HOSTS.iter().map(|h| h.to_string()).collect(),
        }
    }

    /// `Err` names why the address is refused.
    pub fn check(&self, url: &Url) -> Result<(), String> {
        if self.https_only {
            if url.scheme() != "https" {
                return Err(format!("the download address is not https: {url}"));
            }
            if url.port().is_some() {
                return Err(format!("the download address names a port: {url}"));
            }
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(format!("the download address carries a login: {url}"));
        }
        let host = url.host_str().unwrap_or("").to_ascii_lowercase();
        if self.hosts.contains(&host) {
            Ok(())
        } else {
            Err(format!("the download host {host:?} is not on the list"))
        }
    }
}

/// Why a signature does not vouch for a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureError {
    /// The release key itself is unreadable: this build is broken.
    Key(String),
    /// The signature is unreadable, does not match the file or names no version.
    Signature(String),
}

impl std::fmt::Display for SignatureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Key(e) => write!(f, "the release key is unreadable: {e}"),
            Self::Signature(why) => f.write_str(why),
        }
    }
}

fn b64_to_string(text: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| "it is not text".to_string())
}

/// The `version:` field of a minisign trusted comment, which the Tauri CLI writes as tab-separated
/// `key:value` pairs (`timestamp:..\tfile:..\tversion:0.1.1`).
pub fn signed_version(trusted_comment: &str) -> Option<&str> {
    trusted_comment.split('\t').find_map(|field| field.strip_prefix("version:"))
}

/// Checks `bytes` against `signature_text` (the `.sig` file's text: base64 of a minisign signature
/// file) under `pubkey` (base64 of a minisign public key file) and returns the signed version.
/// The trusted comment is read only after the signature, which covers it, has verified.
pub fn verified_version(pubkey: &str, bytes: &[u8], signature_text: &str) -> Result<String, SignatureError> {
    let key_text = b64_to_string(pubkey.trim()).map_err(SignatureError::Key)?;
    let key = PublicKey::decode(&key_text).map_err(|e| SignatureError::Key(e.to_string()))?;
    let bad = SignatureError::Signature;
    let sig_text = b64_to_string(signature_text.trim())
        .map_err(|e| bad(format!("the signature is not base64 text: {e}")))?;
    let signature = Signature::decode(&sig_text).map_err(|e| bad(format!("the signature is unreadable: {e}")))?;
    key.verify(bytes, &signature, true)
        .map_err(|e| bad(format!("the signature does not match the installer under the release key: {e}")))?;
    signed_version(signature.trusted_comment())
        .map(str::to_string)
        .ok_or_else(|| bad("the signature carries no version, so it cannot be checked against the installed one".into()))
}
