//! Whether the tray and the daemon may run under the current token (#949).
//!
//! They must not run as an administrator the person chose with "Run as administrator". An elevated
//! token alone does not say that was chosen: with UAC off, and under the built-in Administrator
//! account, every program gets one, and refusing it there left no way to run the app at all.
//!
//! Windows tells the two apart by the token's elevation type. While UAC splits an administrator's
//! token, "Run as administrator" gives type 2 and a normal start type 3. Without a split there is
//! only type 1: a standard user (not elevated), UAC off, the built-in Administrator, and SYSTEM
//! (Microsoft's reference for security event 4688 lists them).
//!
//! The Windows reads stay in the tray's and the daemon's elevation modules; this is the decision
//! they share.

/// What Windows says about the token a process runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    /// `TokenElevationType`: 1 has no linked token, 2 is the elevated half of a split one, 3 the
    /// limited half.
    pub kind: u32,
    /// `TokenElevation`: the token has administrator rights.
    pub elevated: bool,
    /// `EnableLUA`. A failed read counts as on.
    pub uac_on: bool,
    /// The user is the built-in Administrator account.
    pub built_in_administrator: bool,
    /// The user is SYSTEM.
    pub system: bool,
}

/// Whether the app must refuse to run. `None` is a token that could not be read: never guess.
pub fn must_refuse(token: Option<Token>) -> bool {
    let Some(token) = token else { return true };
    match token.kind {
        2 => true,
        3 => false,
        1 => token.elevated && (token.system || (token.uac_on && !token.built_in_administrator)),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::{must_refuse, Token};

    #[test]
    fn only_a_chosen_administrator_and_system_are_refused() {
        // (who and how, kind, elevated, uac_on, built in, system, refused)
        let table = [
            ("administrator, normal start", 3, false, true, false, false, false),
            ("administrator, Run as administrator", 2, true, true, false, false, true),
            ("standard user, normal start", 1, false, true, false, false, false),
            ("UAC off, administrator", 1, true, false, false, false, false),
            ("UAC off, standard user", 1, false, false, false, false, false),
            ("built-in Administrator", 1, true, true, true, false, false),
            ("built-in Administrator with UAC off", 1, true, false, true, false, false),
            ("built-in Administrator with UAC on for it, normal start", 3, false, true, true, false, false),
            ("built-in Administrator with UAC on for it, Run as administrator", 2, true, true, true, false, true),
            ("UAC switched off, before the restart, Run as administrator", 2, true, false, false, false, true),
            ("SYSTEM", 1, true, true, false, true, true),
            ("SYSTEM with UAC off", 1, true, false, false, true, true),
            ("a remote administrator's unsplit token", 1, true, true, false, false, true),
            ("a type Windows does not have", 0, false, false, false, false, true),
        ];
        for (who, kind, elevated, uac_on, built_in_administrator, system, refused) in table {
            let token = Token { kind, elevated, uac_on, built_in_administrator, system };
            assert_eq!(must_refuse(Some(token)), refused, "{who}");
        }
        assert!(must_refuse(None), "a token that cannot be read");
    }
}
