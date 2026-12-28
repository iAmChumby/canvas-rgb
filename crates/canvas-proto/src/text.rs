//! Text that comes from outside, such as the name a device gives itself.

/// Invisible format characters (bidirectional controls, zero-width marks, the soft hyphen,
/// the byte order mark). `char::is_control` does not see them; in a name they can make two
/// things look the same or reorder the text around them.
pub fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// The longest device name that is kept.
pub const DEVICE_NAME_MAX: usize = 120;

/// The name a device gives itself, safe to print, show and send: control characters become a
/// space, invisible format characters go, runs of spaces become one, and the length is capped.
pub fn device_name(raw: &str) -> String {
    let visible: String = raw
        .chars()
        .filter(|c| !is_format_char(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let joined = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(DEVICE_NAME_MAX).collect::<String>().trim_end().to_string()
}

/// Text for a terminal: every character a terminal obeys instead of showing is left out, except
/// the line break and the tab. A name from a device or an imported file can then not move the
/// cursor, rewrite a line or change the window's title.
pub fn for_terminal(text: &str) -> String {
    text.chars()
        .filter(|c| matches!(c, '\n' | '\t') || !(c.is_control() || is_format_char(*c)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_text_keeps_lines_and_tabs_only() {
        assert_eq!(for_terminal("1. Käse\t✓\r\n2. x\n"), "1. Käse\t✓\n2. x\n");
        assert_eq!(for_terminal("a\u{1b}[2J\rb\u{9b}1A\u{202E}c\u{8}"), "a[2Jb1Ac");
    }

    #[test]
    fn a_device_name_keeps_its_words_and_loses_what_a_terminal_would_obey() {
        assert_eq!(device_name("  Glow  Board Pro "), "Glow Board Pro");
        assert_eq!(device_name("Tastatur für Jürgen 键盘"), "Tastatur für Jürgen 键盘");
        assert_eq!(device_name("Key\u{1b}[2Jboard\r\nPro\u{9b}31m"), "Key [2Jboard Pro 31m");
        assert_eq!(device_name("Al\u{200B}ice\u{202E} Board"), "Alice Board");
        assert_eq!(device_name("\u{7}\u{200B} \0"), "");
        assert_eq!(device_name(&"键".repeat(500)).chars().count(), DEVICE_NAME_MAX);
    }
}
