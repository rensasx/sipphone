//! Text that somebody else has written: names, notes and reasons from the network.

/// The most of a name or number of the far end that is shown and kept. A header may be as long as a
/// whole message.
pub(crate) const MAX_NAME_CHARS: usize = 128;

/// Changes the direction of the text around it, or is not seen at all: with these a caller can make a
/// number look like another one.
fn misleads(c: char) -> bool {
    matches!(
        c,
        '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'
            ..='\u{202e}' | '\u{2060}'
            ..='\u{206f}' | '\u{feff}'
    )
}

/// One line of at most `most` characters that is safe to show, to keep and to send.
pub(crate) fn one_line(text: &str, most: usize) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c.is_control());
    let mut line = String::new();
    let mut left = most;
    for word in words {
        let word = word.chars().filter(|c| !misleads(*c)).take(left);
        let word: String = word.collect();
        if word.is_empty() {
            continue;
        }
        if !line.is_empty() {
            line.push(' ');
        }
        left = left.saturating_sub(word.chars().count() + 1);
        line.push_str(&word);
    }
    line.chars().take(most).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatever_comes_becomes_one_short_line() {
        assert_eq!(one_line("  back\r\n at\t14:00 \u{7}", 60), "back at 14:00");
        assert_eq!(one_line("\u{1b}[31mBoss", 60), "[31mBoss");
        for most in [0, 1, 9, 10, 11] {
            assert_eq!(one_line(&"ą".repeat(200), most), "ą".repeat(most));
            assert!(one_line(&"ab ".repeat(200), most).chars().count() <= most);
        }
    }

    /// The first would be seen as `sip:1002`, the second as the same number twice.
    #[test]
    fn a_number_cannot_be_made_to_look_like_another_one() {
        assert_eq!(one_line("\u{202e}2001:pis", 60), "2001:pis");
        assert_eq!(one_line("10\u{200b}01\u{2066}", 60), "1001");
        // An emoji of several characters and a name written from right to left stay as they are.
        assert_eq!(one_line("👨‍👩‍👧 שלום", 60), "👨‍👩‍👧 שלום");
    }
}
