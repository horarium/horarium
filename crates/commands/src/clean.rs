//! Cleaning of untrusted text before it leaves the command layer (I8).

/// `text` without control characters and without the characters that reorder or
/// break a line (bidirectional marks, embeddings, overrides and isolates, and
/// the line and paragraph separators), so that untrusted text cannot drive the terminal (I8).
#[must_use]
pub fn printable(text: &str) -> String {
    text.chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(
                    c,
                    '\u{061C}'
                        | '\u{200E}'
                        | '\u{200F}'
                        | '\u{2028}'
                        | '\u{2029}'
                        | '\u{202A}'..='\u{202E}'
                        | '\u{2066}'..='\u{2069}'
                )
        })
        .collect()
}

/// `text` for a reader that is a language model: [`printable`], and also
/// without the other invisible format characters (zero-width characters, the
/// soft hyphen, word joiners, byte order marks and Unicode tag characters).
/// People cannot see these, so a title can carry text to a model that nobody
/// reading the title would notice. Removing the zero-width joiner splits emoji
/// sequences into their parts, which is the price.
#[must_use]
pub fn plain(text: &str) -> String {
    printable(text)
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{00AD}'
                    | '\u{0600}'..='\u{0605}'
                    | '\u{06DD}'
                    | '\u{070F}'
                    | '\u{0890}'..='\u{0891}'
                    | '\u{08E2}'
                    | '\u{180E}'
                    | '\u{200B}'..='\u{200D}'
                    | '\u{2060}'..='\u{206F}'
                    | '\u{FEFF}'
                    | '\u{FFF9}'..='\u{FFFB}'
                    | '\u{110BD}'
                    | '\u{110CD}'
                    | '\u{13430}'..='\u{1343F}'
                    | '\u{1BCA0}'..='\u{1BCA3}'
                    | '\u{1D173}'..='\u{1D17A}'
                    | '\u{E0001}'
                    | '\u{E0020}'..='\u{E007F}'
            )
        })
        .collect()
}

/// [`plain`] text of at most `max` characters, and whether it had to be cut.
pub(crate) fn clip(text: &str, max: usize) -> (String, bool) {
    let cleaned = plain(text);
    let mut chars = cleaned.chars();
    let kept: String = chars.by_ref().take(max).collect();
    (kept, chars.next().is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_drops_what_people_cannot_see() {
        // A tag-character copy of "hi", a zero-width space, a soft hyphen.
        let text = "a\u{E0068}\u{E0069}\u{200B}b\u{00AD}c\u{FEFF}";
        assert_eq!(plain(text), "abc");
        assert_eq!(printable("a\u{200B}b"), "a\u{200B}b");
    }

    #[test]
    fn clip_counts_characters_and_says_when_it_cut() {
        assert_eq!(clip("héllo", 5), ("héllo".to_owned(), false));
        assert_eq!(clip("héllo!", 5), ("héllo".to_owned(), true));
        assert_eq!(clip("", 0), (String::new(), false));
    }
}
