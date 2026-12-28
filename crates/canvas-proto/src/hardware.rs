//! One report of what canvas-rgb found on this PC and what it can control (#1186).
//!
//! By construction these types never hold a serial number, a device path, or a Bluetooth address.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The category of one row in the hardware report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HardwareKind {
    Lights,
    Fans,
    Temperatures,
    Mouse,
    Controller,
    Keyboard,
    Display,
}

/// Whether canvas-rgb can control the item.
/// Something the app did not get an answer for is [`HardwareState::Unknown`], never "not found".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HardwareState {
    Works,
    Partly,
    ReadOnly,
    NotControlled,
    Unknown,
}

impl HardwareState {
    /// Plain words shown in the app and on the command line.
    pub const fn label(self) -> &'static str {
        match self {
            HardwareState::Works => "Works",
            HardwareState::Partly => "Partly",
            HardwareState::ReadOnly => "Read only",
            HardwareState::NotControlled => "Cannot be controlled",
            HardwareState::Unknown => "Not known",
        }
    }
}

/// One row in [`HardwareReport`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HardwareRow {
    pub kind: HardwareKind,
    pub name: String,
    pub state: HardwareState,
    /// What works right now, in one short sentence.
    pub can: String,
    /// What does not work or what to do next, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub cannot: Option<String>,
}

/// `GET /api/v1/hardware` and `canvas-rgb hardware --json` (#1186).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HardwareReport {
    /// Motherboard product name reported by Windows, when readable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub board: Option<String>,
    /// True when the command line fell back to reading Windows directly because the background
    /// service was not answering.
    #[serde(default, skip_serializing_if = "is_false")]
    #[ts(optional)]
    pub offline: bool,
    /// A note qualifying the report (for example when only Windows' listing is shown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub note: Option<String>,
    pub rows: Vec<HardwareRow>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_state_round_trips_snake_case_and_labels() {
        for (state, wire, label) in [
            (HardwareState::Works, "\"works\"", "Works"),
            (HardwareState::Partly, "\"partly\"", "Partly"),
            (HardwareState::ReadOnly, "\"read_only\"", "Read only"),
            (HardwareState::NotControlled, "\"not_controlled\"", "Cannot be controlled"),
            (HardwareState::Unknown, "\"unknown\"", "Not known"),
        ] {
            let encoded = serde_json::to_string(&state).unwrap();
            assert_eq!(encoded, wire);
            assert_eq!(serde_json::from_str::<HardwareState>(&encoded).unwrap(), state);
            assert_eq!(state.label(), label);
        }
    }

    #[test]
    fn hardware_report_omits_optional_empty_fields() {
        let report = HardwareReport {
            board: Some("PRO B850-P WIFI (MS-7E56)".into()),
            offline: false,
            note: None,
            rows: vec![HardwareRow {
                kind: HardwareKind::Fans,
                name: "PRO B850-P WIFI (MS-7E56)".into(),
                state: HardwareState::Works,
                can: "Speeds shown and fans can be controlled.".into(),
                cannot: None,
            }],
        };
        let value = serde_json::to_value(&report).unwrap();
        assert!(value.get("offline").is_none());
        assert!(value.get("note").is_none());
        assert!(value["rows"][0].get("cannot").is_none());
    }
}
