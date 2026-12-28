//! One conflict check for whole-document writes (#473, the Conflicts flow).
//!
//! Stacks, patterns, fan profiles and the settings each carry a `rev` that the daemon bumps on every
//! saved change, the way a [`crate::scene::Scene`] does. A write names the `rev` it was made from
//! in [`WriteQuery`] (`?expected_rev=N`), and the daemon runs [`check_rev`] before it saves:
//!
//! - **No `expected_rev`** (the CLI, a script, an editor older than #473): no check. The write
//!   wins, as every write did before, and the saved `rev` still goes up by one.
//! - **`expected_rev` equals the saved `rev`**: the write goes ahead and saves at `rev` + 1.
//! - **`expected_rev` differs**, or the document was **removed** since it was read: `409` with
//!   [`crate::api::error_codes::STALE`] and a [`StaleWrite`] body whose `current` is the document
//!   as it is now (`null` when it was removed). Nothing is saved. The editor says "changed in
//!   another window" and shows `current`.
//!
//! A `rev` inside a written body is ignored: the daemon sets it. A document saved before #473 has
//! no `rev` and loads as `0`. A new document (nothing saved under its id) saves at `rev` 1; a
//! write that names an `expected_rev` for an id with nothing saved is stale (removed), never a
//! create.
//!
//! `409` with [`crate::api::error_codes::STALE`] means only this. The other `409`s (a name taken,
//! in use, busy) keep [`crate::api::error_codes::CONFLICT`], so a client tells them apart by the
//! `error` code, not the status.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The query of a `PUT` on [`crate::api::routes::STACK`], [`crate::api::routes::PATTERN`],
/// [`crate::api::routes::FAN_PROFILES`] and [`crate::api::routes::SETTINGS`]: the `rev` the
/// written document was made from. Absent means "no check" (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WriteQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub expected_rev: Option<u64>,
}

/// The `409` body of a stale write (`error` is [`crate::api::error_codes::STALE`]): what the
/// written document is now, so the editor can show it without another read. `current` is `None`
/// when the document was removed in another window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StaleWrite<T> {
    pub error: String,
    pub message: String,
    pub current: Option<T>,
}

/// Why [`check_rev`] refused a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stale {
    /// Saved since it was read: the saved `rev` is `now`.
    Changed { now: u64 },
    /// Removed since it was read.
    Removed,
}

/// The shared conflict check. `expected` is the write's [`WriteQuery::expected_rev`]; `saved` is
/// the saved document's `rev`, or `None` when nothing is saved under that id. `Ok` holds the `rev`
/// the write saves at.
pub fn check_rev(expected: Option<u64>, saved: Option<u64>) -> Result<u64, Stale> {
    match (expected, saved) {
        (None, None) => Ok(1),
        (None, Some(now)) => Ok(now.saturating_add(1)),
        (Some(_), None) => Err(Stale::Removed),
        (Some(e), Some(now)) if e == now => Ok(now.saturating_add(1)),
        (Some(_), Some(now)) => Err(Stale::Changed { now }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_without_expected_rev_always_goes_ahead() {
        assert_eq!(check_rev(None, None), Ok(1));
        assert_eq!(check_rev(None, Some(0)), Ok(1));
        assert_eq!(check_rev(None, Some(7)), Ok(8));
    }

    #[test]
    fn a_write_from_the_saved_rev_saves_one_higher() {
        assert_eq!(check_rev(Some(0), Some(0)), Ok(1));
        assert_eq!(check_rev(Some(4), Some(4)), Ok(5));
        assert_eq!(check_rev(Some(u64::MAX), Some(u64::MAX)), Ok(u64::MAX));
    }

    #[test]
    fn a_write_from_an_older_or_newer_rev_is_stale() {
        assert_eq!(check_rev(Some(3), Some(4)), Err(Stale::Changed { now: 4 }));
        assert_eq!(check_rev(Some(5), Some(4)), Err(Stale::Changed { now: 4 }));
    }

    #[test]
    fn a_write_to_a_removed_document_is_stale_not_a_create() {
        assert_eq!(check_rev(Some(2), None), Err(Stale::Removed));
    }

    #[test]
    fn the_query_parses_with_and_without_expected_rev() {
        let q: WriteQuery = serde_json::from_str(r#"{"expected_rev":3}"#).unwrap();
        assert_eq!(q.expected_rev, Some(3));
        let q: WriteQuery = serde_json::from_str("{}").unwrap();
        assert_eq!(q.expected_rev, None);
    }

    #[test]
    fn the_stale_body_carries_the_current_document_or_null() {
        let b = StaleWrite { error: "stale".into(), message: "m".into(), current: Some(5u32) };
        assert_eq!(serde_json::to_string(&b).unwrap(), r#"{"error":"stale","message":"m","current":5}"#);
        let b: StaleWrite<u32> = StaleWrite { error: "stale".into(), message: "m".into(), current: None };
        assert_eq!(serde_json::to_string(&b).unwrap(), r#"{"error":"stale","message":"m","current":null}"#);
    }

    #[test]
    fn documents_saved_before_revs_load_at_rev_zero() {
        let s: crate::stack::Stack = serde_json::from_str(r#"{"id":"stack:a","layers":[]}"#).unwrap();
        assert_eq!(s.rev, 0);
        let p: crate::fans::FanProfile = serde_json::from_str(r#"{"name":"Quiet","headers":{}}"#).unwrap();
        assert_eq!(p.rev, 0);
        let c: crate::config::Settings = serde_json::from_str(
            r#"{"fps":30,"black_on_lock":false,"on_quit":"black","boot_color":null,"brightness":100,"power":"running"}"#,
        )
        .unwrap();
        assert_eq!(c.rev, 0);
        let mut pattern = serde_json::to_value(crate::pattern::Pattern { rev: 9, ..sample_pattern() }).unwrap();
        pattern.as_object_mut().unwrap().remove("rev");
        let back: crate::pattern::Pattern = serde_json::from_value(pattern).unwrap();
        assert_eq!(back.rev, 0);
        assert!(back.extra.is_empty(), "rev is a field, never an unknown one kept in `extra`");
        let display: crate::display::DisplayConfig = serde_json::from_str(
            r#"{"device":"chione:1b80:b53c","source":{"kind":"cpu_temp"},"unit":"celsius","decimals":1,"blink_above":null}"#,
        )
        .unwrap();
        assert_eq!(display.rev, 0, "a display saved before revisions loads at rev 0");
        assert!(display.extra.is_empty(), "rev is a field, never an unknown one kept in `extra`");
        let fans: crate::config::FansFile = serde_json::from_str(
            r#"{"schema_version":1,"floor_percent":20,"active_profile":"Default","profiles":[],"boot_color":null,"hot_limits":{"cpu_c":null,"gpu_c":null,"board_c":null}}"#,
        )
        .unwrap();
        assert_eq!(fans.hot_limits_rev, 0, "a fans file saved before revisions loads at rev 0");
    }

    fn sample_pattern() -> crate::pattern::Pattern {
        serde_json::from_value(serde_json::json!({
            "id": "pattern:a", "built_on": {"led_count": 1, "arrangement": "single"}, "frames": [{"colors": ["#000000"]}]
        }))
        .unwrap_or_else(|e| panic!("sample pattern: {e}"))
    }
}
