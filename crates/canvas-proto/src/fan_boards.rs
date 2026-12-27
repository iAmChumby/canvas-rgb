//! The MSI boards whose fan headers follow the newer register layout (#1130), and which of them
//! a board name is.
//!
//! Board list: the `nct6687d` README, "Supported MSI boards for (msi_alt1 and
//! msi_fan_brute_force)" (<https://github.com/Fred78290/nct6687d#readme>). Several names share
//! one MS code, so a board is matched by its whole product string, never by the code.

/// `(name, MS code)`. A board reports itself as `<name> (<code>)`.
pub const FAN_BOARDS: &[(&str, &str)] = &[
    ("PRO B840-P WIFI", "MS-7E57"),
    ("B840M GAMING PLUS WIFI6E", "MS-7E77"),
    ("B850 GAMING PLUS WIFI", "MS-7E56"),
    ("PRO B850-P WIFI", "MS-7E56"),
    ("B850 GAMING PLUS WIFI6E", "MS-7E80"),
    ("PRO B850-S WIFI6E", "MS-7E80"),
    ("B850M GAMING PLUS WIFI6E", "MS-7E81"),
    ("PRO B850M-A WIFI", "MS-7E66"),
    ("PRO B850M-P WIFI", "MS-7E71"),
    ("MAG B850M MORTAR WIFI", "MS-7E61"),
    ("MAG B850 TOMAHAWK MAX WIFI", "MS-7E62"),
    ("MPG B850 EDGE TI WIFI", "MS-7E62"),
    ("MPG B850I EDGE TI WIFI", "MS-7E79"),
    ("B850MPOWER", "MS-7E83"),
    ("X870 GAMING PLUS WIFI", "MS-7E47"),
    ("PRO X870-P WIFI", "MS-7E47"),
    ("X870E GAMING PLUS WIFI", "MS-7E70"),
    ("PRO X870E-P WIFI", "MS-7E70"),
    ("MAG X870 TOMAHAWK WIFI", "MS-7E51"),
    ("MAG X870E TOMAHAWK WIFI", "MS-7E59"),
    ("MPG X870E EDGE TI WIFI", "MS-7E59"),
    ("MAG X870E TOMAHAWK MAX WIFI PZ", "MS-7E84"),
    ("MPG X870E CARBON WIFI", "MS-7E49"),
    ("MEG X870E GODLIKE", "MS-7E48"),
    ("MEG Z890 ACE", "MS-7E22"),
    ("MEG Z890M ACE", "MS-7E23"),
    ("MPG Z890 CARBON WIFI", "MS-7E17"),
    ("MPG Z890M CARBON WIFI", "MS-7E18"),
    ("MPG Z890 EDGE TI WIFI", "MS-7E19"),
    ("MPG Z890I EDGE TI WIFI", "MS-7E33"),
    ("Z890 GAMING PLUS WIFI", "MS-7E34"),
    ("PRO Z890-P WIFI", "MS-7E34"),
    ("MAG Z890 TOMAHAWK WIFI", "MS-7E32"),
    ("PRO Z890-A WIFI", "MS-7E32"),
    ("PRO Z890-S WIFI", "MS-7E54"),
];

/// The one board canvas-rgb's fan control has been checked on, in [`normalize_board`]'s form.
pub const OWNER_BOARD: &str = "pro b850-p wifi (ms-7e56)";

/// Trims and lowercases a board product so registry reads compare equal across casing.
pub fn normalize_board(product: &str) -> String {
    product.trim().to_ascii_lowercase()
}

/// What canvas-rgb knows about a board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardClass {
    /// [`OWNER_BOARD`].
    Owner,
    /// Another board in [`FAN_BOARDS`].
    Listed,
    /// Every other board, and a board whose name could not be read.
    Unlisted,
}

/// The class of the board that reports `product`: an exact `<name> (<code>)` match.
pub fn board_class(product: Option<&str>) -> BoardClass {
    let Some(board) = product.map(normalize_board) else { return BoardClass::Unlisted };
    if board == OWNER_BOARD {
        BoardClass::Owner
    } else if FAN_BOARDS.iter().any(|(name, code)| normalize_board(&format!("{name} ({code})")) == board) {
        BoardClass::Listed
    } else {
        BoardClass::Unlisted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn the_board_list_has_35_boards() {
        assert_eq!(FAN_BOARDS.len(), 35);
        let full: BTreeSet<String> = FAN_BOARDS.iter().map(|(n, c)| normalize_board(&format!("{n} ({c})"))).collect();
        assert_eq!(full.len(), 35, "no board twice");
        assert!(full.contains(OWNER_BOARD), "the owner's board is one of them");
    }

    #[test]
    fn a_shared_ms_code_is_not_the_owner_board() {
        assert_eq!(board_class(Some("B850 GAMING PLUS WIFI (MS-7E56)")), BoardClass::Listed);
        assert_eq!(board_class(Some("PRO B850-P WIFI (MS-7E56)")), BoardClass::Owner);
        assert_eq!(board_class(Some("  pro b850-p WIFI (ms-7e56)  ")), BoardClass::Owner);
    }

    #[test]
    fn a_name_without_its_code_or_no_name_is_unlisted() {
        assert_eq!(board_class(Some("MAG X870 TOMAHAWK WIFI")), BoardClass::Unlisted);
        assert_eq!(board_class(Some("MAG X870 TOMAHAWK WIFI (MS-7D75)")), BoardClass::Unlisted);
        assert_eq!(board_class(None), BoardClass::Unlisted);
    }
}
