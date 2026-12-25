//! Whether the tray and the daemon may run under the current token (#949, A-181).
//!
//! Both refused every elevated token, because `TokenElevation.TokenIsElevated` is non-zero for
//! an administrator's unsplit token too. With UAC off (`EnableLUA` 0) or under the built-in
//! Administrator account (approval mode off), a *normal* launch gets that unsplit full token —
//! the person never chose "Run as administrator", and refusing it left them no way to run the
//! app at all. The decided rule: run there; refuse only a full token the person chose by
//! running as administrator, which is a full token while UAC is enabled and the account is not
//! the built-in Administrator. ("Never notify" keeps `EnableLUA` 1 and a split token: a normal
//! launch is still limited there, and only an actual elevation request — "Run as
//! administrator" — produces a full token, so it is still refused.)
//!
//! The Windows reads stay in the tray and daemon elevation modules; this is the one decision
//! they share, over the three facts those reads report.

/// The token's elevation type, as `TokenElevationType` reports it. `Unknown` is a failed read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenElevationKind {
    /// No linked token (UAC off, a standard user).
    Default,
    /// A full, elevated token.
    Full,
    /// A filtered, limited token (an administrator's normal launch, UAC on).
    Limited,
    /// The token could not be read.
    Unknown,
}

impl TokenElevationKind {
    /// Maps the `TOKEN_ELEVATION_TYPE` value (1, 2, 3) to a kind; anything else is `Unknown`.
    pub fn from_token_type(value: u32) -> Self {
        match value {
            1 => Self::Default,
            2 => Self::Full,
            3 => Self::Limited,
            _ => Self::Unknown,
        }
    }
}

/// The one decision: must the app refuse to run under this token?
///
/// `uac_enabled` is the `EnableLUA` value (a failed read counts as enabled, the safe side);
/// `built_in_administrator` is whether the token carries the built-in Administrator account
/// (SID ...-500) enabled. A full token is refused only when UAC is enabled and the account is
/// not the built-in one — the full token of a chosen "Run as administrator". An unread token
/// refuses: never guess.
pub fn must_refuse(kind: TokenElevationKind, uac_enabled: bool, built_in_administrator: bool) -> bool {
    match kind {
        TokenElevationKind::Full => uac_enabled && !built_in_administrator,
        TokenElevationKind::Default | TokenElevationKind::Limited => false,
        TokenElevationKind::Unknown => true,
    }
}

#[cfg(test)]
mod tests {
    use super::TokenElevationKind::{Default, Full, Limited, Unknown};
    use super::must_refuse;

    #[test]
    fn the_token_type_values_map() {
        assert_eq!(super::TokenElevationKind::from_token_type(1), Default);
        assert_eq!(super::TokenElevationKind::from_token_type(2), Full);
        assert_eq!(super::TokenElevationKind::from_token_type(3), Limited);
        assert_eq!(super::TokenElevationKind::from_token_type(0), Unknown);
        assert_eq!(super::TokenElevationKind::from_token_type(99), Unknown);
    }

    /// The whole table: prompts on/off, administrator / standard user / the built-in
    /// Administrator, started normally / as administrator, what the token reports, and what
    /// the app must do.
    #[test]
    fn the_table() {
        // (kind, uac_enabled, built_in_administrator, must_refuse)
        let table = [
            // Prompts on, administrator, normal launch: a limited token runs.
            (Limited, true, false, false),
            // Prompts on, administrator, "Run as administrator": a chosen full token refuses.
            (Full, true, false, true),
            // Prompts on, standard user, normal: no elevation is available to refuse.
            (Default, true, false, false),
            // Prompts off ("Never notify"), administrator, normal: still a split token, limited.
            (Limited, true, false, false),
            // Prompts off, administrator, "Run as administrator": auto-elevated without a
            // prompt, but chosen — EnableLUA is still 1, so it refuses.
            (Full, true, false, true),
            // UAC off (EnableLUA 0), administrator, normal: an unsplit full token, and no
            // choice was offered — run.
            (Full, false, false, false),
            // UAC off, administrator, "Run as administrator": the same unsplit token, and
            // there is no lesser token to run with — run (nothing distinguishes the choice).
            (Full, false, false, false),
            // UAC off, standard user, normal: a default token runs.
            (Default, false, false, false),
            // Built-in Administrator (approval mode off), normal: a full token — run.
            (Full, true, true, false),
            // Built-in Administrator, "Run as administrator": still a full built-in token —
            // run (the account has no limited mode to fall back to).
            (Full, true, true, false),
            // Built-in Administrator with UAC off, normal: run.
            (Full, false, true, false),
            // The token could not be read: refuse, whichever facts were read.
            (Unknown, true, false, true),
            (Unknown, false, false, true),
            (Unknown, true, true, true),
            (Unknown, false, true, true),
        ];
        for (kind, uac_enabled, built_in, refuse) in table {
            assert_eq!(
                must_refuse(kind, uac_enabled, built_in),
                refuse,
                "kind={kind:?} uac_enabled={uac_enabled} built_in_administrator={built_in}"
            );
        }
    }
}
