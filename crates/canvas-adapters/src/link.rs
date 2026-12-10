//! A failed HID call, as opposed to a request the device refused.
//!
//! A replugged or unplugged device fails every call on its old handle (on Windows: os error 1167,
//! "The device is not connected"). That is a link failure, [`AdapterError::Io`], and not a
//! protocol refusal: the hub closes and reopens a device on `Io` or `NotConnected`
//! (`device_failure` in `crates/canvas-daemon/src/peripherals.rs`), while a `Protocol` refusal
//! keeps the connection. Reporting a dead handle as `Protocol` kept it for 17 hours (#568), and
//! the ROYUAN keyboard and the CHIONE display had the same mistake (#570).
//!
//! A real protocol error stays `Protocol`: a reply with the wrong bytes or the wrong length, a
//! checksum that does not match, or a request the device answered and refused.

use canvas_proto::traits::AdapterError;

/// A HID call that failed: the link is gone, so the caller must close the device and reopen it.
pub(crate) fn io_failure(message: impl Into<String>) -> AdapterError {
    AdapterError::Io(std::io::Error::other(message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_hid_call_is_a_link_failure_not_a_refusal() {
        let error = io_failure("the colour report failed: The device is not connected. (os error 1167)");
        assert!(
            matches!(
                &error,
                AdapterError::Io(cause)
                    if cause.to_string() == "the colour report failed: The device is not connected. (os error 1167)"
            ),
            "{error:?}"
        );
    }
}
