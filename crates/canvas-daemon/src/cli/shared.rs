//! Helpers more than one area uses.

use super::*;

/// `on` or `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Switch {
    /// On.
    On,
    /// Off.
    Off,
}

impl Switch {
    /// True for `on`.
    pub fn is_on(self) -> bool {
        matches!(self, Switch::On)
    }
}

pub(super) fn str_of<'a>(value: &'a serde_json::Value, key: &str) -> &'a str {
    value.get(key).and_then(|v| v.as_str()).unwrap_or("?")
}

/// True when an answer says, in so many words, that the daemon did not save.
pub(super) fn says_not_saved(answer: &serde_json::Value) -> bool {
    answer.get("saved").and_then(|v| v.as_bool()) == Some(false)
}

/// The parts of a version `major.minor.patch`, with a leading `v` and any `-pre` or `+build`
/// tail dropped. Anything else cannot be compared and answers `None`.
pub(super) fn version_parts(text: &str) -> Option<(u64, u64, u64)> {
    let core = text.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Asks the daemon its version (the `version` of the status the `status` command prints) and
/// refuses when it is older than `own`, this command line's version, or cannot be read. A
/// daemon older than the command ignores `groups` and `dry_run` and WRITES, and a check after
/// the answer is too late, so this runs before any write is sent.
pub(super) fn check_daemon_version(api: &dyn Api, own: &str) -> Result<(), CliError> {
    let status = api.call("GET", canvas_proto::api::routes::STATUS, None)?;
    let reported = status.get("version").and_then(|v| v.as_str());
    let tail = "restart canvas-rgb, then try again; nothing was changed.";
    let Some(reported) = reported else {
        return Err(CliError::Other(format!(
            "the running canvas-rgb reported no version, and this command line is version {own}: {tail}"
        )));
    };
    let (Some(daemon), Some(ours)) = (version_parts(reported), version_parts(own)) else {
        return Err(CliError::Other(format!(
            "the running canvas-rgb reported version \"{reported}\", which cannot be read, and this command line is version {own}: {tail}"
        )));
    };
    if daemon < ours {
        return Err(CliError::Other(format!(
            "the running canvas-rgb is version {reported}, older than this command line's {own}: {tail}"
        )));
    }
    Ok(())
}

// Effects and presets (#377).
//
// None of these commands needs [`check_daemon_version`]: the version gate exists for a request
// whose body carries a field an older daemon would ignore and then write without. Every request
// here is one the daemon has served since 0.10 (a preset POST and DELETE, an effect DELETE and its
// `keep_presets` query, an import and its `replace`, the source route), and an older daemon that
// lacks a route answers 404, loudly, with nothing written.

/// `text` as one path segment: everything but `A-Z a-z 0-9 - . _ ~` is percent-encoded, so an
/// effect id like `html:my effect` or a preset name with a `/` in it cannot change the route.
pub(super) fn path_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The most a `--from` document file may hold: 1 MiB.
pub(super) const DOCUMENT_FILE_MAX: u64 = 1024 * 1024;

/// Reads a JSON document from `file`, for a `--from` flag. A file over [`DOCUMENT_FILE_MAX`] is
/// refused without being read whole.
pub(super) fn read_json_document(file: &str) -> Result<serde_json::Value, CliError> {
    use std::io::Read as _;
    let unreadable = |e: std::io::Error| CliError::Other(format!("could not read {file}: {e}"));
    let mut text = String::new();
    std::fs::File::open(file)
        .map_err(unreadable)?
        .take(DOCUMENT_FILE_MAX + 1)
        .read_to_string(&mut text)
        .map_err(unreadable)?;
    if text.len() as u64 > DOCUMENT_FILE_MAX {
        return Err(CliError::Other(format!(
            "{file} is over 1 MiB, more than a document file may hold"
        )));
    }
    serde_json::from_str(&text).map_err(|e| CliError::Other(format!("{file} is not valid JSON: {e}")))
}

/// A session epoch: 16 hexadecimal characters, drawn from the operating system's random
/// source, as a page makes one.
pub(super) fn new_epoch() -> String {
    use rand::rngs::SysRng;
    use rand::TryCryptoRng;

    fn fill<R: TryCryptoRng>(rng: &mut R, bytes: &mut [u8]) -> Result<(), R::Error> {
        rng.try_fill_bytes(bytes)
    }

    let mut bytes = [0u8; 8];
    fill(&mut SysRng, &mut bytes).expect("OS random source must fill an epoch");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Writes `bytes` to a file that does not exist yet.
pub(super) fn write_new_file(path: &str, bytes: &[u8]) -> Result<(), CliError> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                CliError::Other(format!("{path} already exists; pick another file name"))
            } else {
                CliError::Other(format!("could not create {path}: {e}"))
            }
        })?;
    file.write_all(bytes)
        .map_err(|e| CliError::Other(format!("could not write {path}: {e}")))
}

/// Refuses saving a document that carries a `rev` when the target does not exist yet: sending
/// `?expected_rev=` would make the daemon answer "removed in another window".
pub(super) fn refuse_rev_on_missing(what: &str, file_rev: Option<u64>) -> Result<(), CliError> {
    if let Some(rev) = file_rev {
        return Err(CliError::Other(format!(
            "{what} does not exist, and the file carries rev {rev}; remove rev from the file to create it"
        )));
    }
    Ok(())
}
