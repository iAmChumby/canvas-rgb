//! Daemon ↔ service named pipe `\\.\pipe\canvas-rgb-svc`.
//!
//! ACL: the interactive user and SYSTEM only. Framing: each message is a `u32`
//! little-endian byte length followed by that many bytes of JSON. One request, one
//! response, in order. Messages over [`MAX_FRAME`] are a protocol error.

use crate::color::Rgb8;
use crate::fans::{FanMode, FanProfile, FanTestAction, FansStatus, HeaderId, TempSource};
use crate::config::FansFile;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub const PIPE_NAME: &str = r"\\.\pipe\canvas-rgb-svc";
pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_FRAME: u32 = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "op")]
pub enum PipeRequest {
    Hello { protocol: u32, daemon_pid: u32 },
    /// Sent every second; the service supervises the daemon by it (G3).
    Heartbeat,
    FanStatus,
    SetHeaderMode { header: HeaderId, mode: FanMode },
    /// Issue #146: the owner's word on whether a header is on this board. `Some(false)` is
    /// "Not on my board" (the header is released to BIOS and never written), `Some(true)` is
    /// "Show anyway", `None` clears the override so the board table decides again. Saved in
    /// `chip.toml` `header_overrides`; an unknown header is a validation error.
    SetHeaderAvailability { header: HeaderId, available: Option<bool> },
    /// Issue #925: the advanced setting that lets the graphics fans be controlled with no
    /// motherboard fan chip. Saved in `chip.toml`; off hands them back to automatic. An older
    /// service does not know this request and refuses it.
    SetGpuFansWithoutBoard { enabled: bool },
    SetProfile { name: String },
    PutProfile { profile: FanProfile },
    /// Refused with `conflict` for the active profile or the last one.
    DeleteProfile { name: String },
    /// Issue #295: the fan config the service holds (`fans.toml` as loaded and corrected), answered
    /// with [`PipeResponse::FanConfig`]. The daemon starts every whole-config push from it, so a
    /// push never carries a stale or default copy, and the daemon never reads the service's file.
    GetFanConfig,
    /// Replaces `%ProgramData%\canvas-rgb\fans.toml` (daemon is the writer).
    PutFanConfig { config: FansFile },
    OpenRgbState,
    RestartOpenRgb,
    /// G5: static color the service writes per device until the daemon connects.
    SetBootColor { color: Rgb8 },
    /// Diagnostics: treat this source as failed (safety test, `diag fail-sensor`).
    FailSensor { source: TempSource, failed: bool },
    /// Daemon is quitting on purpose; do not restart it (G3).
    DaemonQuitting,
    /// The tray asks the service to start the daemon again after a quit (#949, A-022): the
    /// person opened the app, so they want it running. Admitted from any client in the
    /// console session, once no launched daemon is running — the same rule as every other
    /// non-daemon request. It ends a quit only: a crash stop is not cleared by it, and a
    /// running daemon makes it a no-op. An older service answers with a validation error.
    StartDaemon,
    /// The owner chose safe start (#577). Admitted only from the daemon this service launched,
    /// like `DaemonQuitting`. The service records it, holds the fans on BIOS, and restarts the
    /// daemon in safe start with a planned kill.
    EnterSafeStart,
    /// The owner chose Start normally (#577). Admitted like `EnterSafeStart`. The service resets
    /// the streak, ends the fan hold, and restarts the daemon normally.
    LeaveSafeStart,
    /// Install a signed canvas-rgb installer as SYSTEM, with no permission prompt (#43). The
    /// service reads `installer` as the pipe client (impersonating it, never as SYSTEM), stages a
    /// copy in [`crate::consts::update_staging_dir`], checks `signature` (the `.sig` file's text)
    /// against [`crate::consts::UPDATE_PUBKEY`] on the staged bytes, refuses a signed version that
    /// is not newer than its own, and runs it with [`crate::consts::SERVICE_SETUP_ARGS`].
    /// Answered with `UpdateStarted` once setup is running; every refusal is `Error` with code
    /// `validation` (bad file, bad signature, old version), or `conflict` (an install is running).
    InstallUpdate { installer: String, signature: String },
    /// Drives the fan test (#1146, #1173). Admitted only from the daemon this service launched
    /// (`admit_daemon`); `Start` also requires a fresh, single-use administrator ticket written by
    /// `canvas-rgb-svc.exe --allow-fan-test`.
    FanTest { action: FanTestAction },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OpenRgbServerState {
    NotStarted,
    Starting,
    Running,
    Crashed,
    /// The service will not run OpenRGB at all (its machine home could not be secured, or
    /// the server exe is outside the install directory): the daemon starts its own (#948).
    /// An older daemon reads this as an unknown state and starts its own too.
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "result")]
pub enum PipeResponse {
    Hello {
        protocol: u32,
        service_version: String,
        /// The mode this daemon run starts in (#577). An older service sends none: Normal.
        #[serde(default)]
        start_mode: crate::api::SafeStartMode,
        /// How the previous daemon run ended (#577). An older service sends none: Unknown.
        #[serde(default)]
        last_exit: crate::api::LastExit,
        /// The service's safe-start record for this run (#577): why safe start is on, the crash
        /// streak and since when. `fans_on_bios` is not set here; the daemon measures it from the
        /// fan status. `None` when the mode is Normal, and from an older service.
        #[serde(default)]
        safe_start: Option<crate::api::SafeStart>,
    },
    Ok,
    FanStatus { status: FansStatus },
    /// The answer to [`PipeRequest::GetFanConfig`].
    FanConfig { config: FansFile },
    OpenRgb { state: OpenRgbServerState, port: u16 },
    /// `InstallUpdate` passed every check and setup is running. `version` is the signed one.
    UpdateStarted { version: String },
    /// `code` uses [`crate::api::error_codes`].
    Error { code: String, message: String },
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("frame of {0} bytes exceeds the limit")]
    TooLarge(u32),
    #[error("truncated frame")]
    Truncated,
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

/// Encodes one message as length-prefixed JSON.
pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, FrameError> {
    let body = serde_json::to_vec(msg)?;
    let len = u32::try_from(body.len()).map_err(|_| FrameError::TooLarge(u32::MAX))?;
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Reads the length prefix. Callers then read exactly that many bytes and call [`decode_body`].
pub fn decode_len(prefix: [u8; 4]) -> Result<u32, FrameError> {
    let len = u32::from_le_bytes(prefix);
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge(len));
    }
    Ok(len)
}

pub fn decode_body<T: DeserializeOwned>(body: &[u8]) -> Result<T, FrameError> {
    Ok(serde_json::from_slice(body)?)
}

/// Decodes one whole frame (prefix + body) from a buffer.
pub fn decode<T: DeserializeOwned>(buf: &[u8]) -> Result<T, FrameError> {
    let prefix: [u8; 4] = buf.get(..4).ok_or(FrameError::Truncated)?.try_into().unwrap();
    let len = decode_len(prefix)? as usize;
    let body = buf.get(4..4 + len).ok_or(FrameError::Truncated)?;
    decode_body(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let req = PipeRequest::SetProfile { name: "Quiet".into() };
        let bytes = encode(&req).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize, bytes.len() - 4);
        assert_eq!(decode::<PipeRequest>(&bytes).unwrap(), req);
        assert!(matches!(decode::<PipeRequest>(&bytes[..6]), Err(FrameError::Truncated)));
    }

    #[test]
    fn header_availability_wire_shape() {
        let set = PipeRequest::SetHeaderAvailability { header: "sys_fan5".into(), available: Some(false) };
        assert_eq!(
            serde_json::to_value(&set).unwrap(),
            serde_json::json!({ "op": "set_header_availability", "header": "sys_fan5", "available": false })
        );
        let clear = PipeRequest::SetHeaderAvailability { header: "sys_fan5".into(), available: None };
        assert_eq!(
            serde_json::to_value(&clear).unwrap(),
            serde_json::json!({ "op": "set_header_availability", "header": "sys_fan5", "available": null })
        );
        assert_eq!(decode::<PipeRequest>(&encode(&clear).unwrap()).unwrap(), clear);
        // The API body is strict, and an old status without the field reads as no override.
        assert!(serde_json::from_str::<crate::api::PutFanHeaderAvailability>(r#"{"available":true,"x":1}"#).is_err());
        let old: crate::fans::FanHeaderStatus = serde_json::from_str(
            r#"{"id":"sys_fan5","label":"System fan 5","rpm":null,"pwm_percent":null,"mode":{"mode":"bios"},"on_bios":true,"override_reason":null}"#,
        )
        .unwrap();
        assert_eq!(old.override_available, None);
        assert!(old.available);
    }

    #[test]
    fn start_daemon_wire_shape() {
        // The tray's ask after a quit (#949): a plain op the console session may send.
        let req = PipeRequest::StartDaemon;
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["op"], "start_daemon");
        assert_eq!(decode::<PipeRequest>(&encode(&req).unwrap()).unwrap(), req);
    }

    #[test]
    fn openrgb_disabled_wire_shape() {
        // The service has given up running OpenRGB for good (#948): the daemon reads this
        // and starts its own server.
        let res = PipeResponse::OpenRgb { state: OpenRgbServerState::Disabled, port: 6742 };
        let json = serde_json::to_value(&res).unwrap();
        assert_eq!(json["state"], "disabled");
        assert_eq!(decode::<PipeResponse>(&encode(&res).unwrap()).unwrap(), res);
    }

    #[test]
    fn install_update_wire_shape() {
        let req = PipeRequest::InstallUpdate { installer: r"C:\x\setup.exe".into(), signature: "c2ln".into() };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["op"], "install_update");
        assert_eq!(decode::<PipeRequest>(&encode(&req).unwrap()).unwrap(), req);
        let res = PipeResponse::UpdateStarted { version: "0.2.1".into() };
        assert_eq!(serde_json::to_value(&res).unwrap()["result"], "update_started");
    }

    #[test]
    fn fan_test_wire_shape() {
        use crate::fans::{FanTestAction, FanTestAnswer};
        for (action, expected) in [
            (FanTestAction::Start, serde_json::json!({ "op": "fan_test", "action": { "action": "start" } })),
            (FanTestAction::RunNext, serde_json::json!({ "op": "fan_test", "action": { "action": "run_next" } })),
            (
                FanTestAction::Answer { answer: FanTestAnswer::PumpOrRadiator },
                serde_json::json!({ "op": "fan_test", "action": { "action": "answer", "answer": "pump_or_radiator" } }),
            ),
            (FanTestAction::Cancel, serde_json::json!({ "op": "fan_test", "action": { "action": "cancel" } })),
        ] {
            let req = PipeRequest::FanTest { action };
            assert_eq!(serde_json::to_value(&req).unwrap(), expected);
            assert_eq!(decode::<PipeRequest>(&encode(&req).unwrap()).unwrap(), req);
        }
    }
}
