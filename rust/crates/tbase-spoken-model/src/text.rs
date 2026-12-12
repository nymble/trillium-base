// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Text keys shared by every Spoken library view: the one sort key, natural file order, and the
//! diacritic table both use. Moved here unchanged from `tbase-music`.

/// The one sort key for names and titles in Trillium Base (music and spoken): case-insensitive,
/// ignores a leading "The " (same rule as the ZPOD player), and folds accented Latin letters
/// with the same table the title matcher uses ([`strip_diacritic`]), so "Ånne" sorts with "A".
pub fn sort_key(s: &str) -> String {
    let l: String = s
        .trim()
        .to_lowercase()
        .chars()
        .map(strip_diacritic)
        .collect();
    l.strip_prefix("the ").map(str::to_string).unwrap_or(l)
}

/// Natural order for file and folder names: "2" before "10", case-insensitive.
pub fn natural_key(s: &str) -> Vec<(u64, String)> {
    let mut out = vec![];
    let mut num = String::new();
    let mut txt = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            if !txt.is_empty() {
                out.push((u64::MAX, std::mem::take(&mut txt).to_lowercase()));
            }
            num.push(ch);
        } else {
            if !num.is_empty() {
                out.push((num.parse().unwrap_or(0), String::new()));
                num.clear();
            }
            txt.push(ch);
        }
    }
    if !num.is_empty() {
        out.push((num.parse().unwrap_or(0), String::new()));
    }
    if !txt.is_empty() {
        out.push((u64::MAX, txt.to_lowercase()));
    }
    out
}

/// Fold one character to plain ASCII where a common Latin letter has a diacritic; combining marks
/// are dropped. Other characters pass through unchanged.
pub fn strip_diacritic(c: char) -> String {
    // Common Latin letters and a few others, then drop combining marks.
    const PAIRS: &[(char, &str)] = &[
        ('à', "a"),
        ('á', "a"),
        ('â', "a"),
        ('ã', "a"),
        ('ä', "a"),
        ('å', "a"),
        ('æ', "ae"),
        ('ç', "c"),
        ('è', "e"),
        ('é', "e"),
        ('ê', "e"),
        ('ë', "e"),
        ('ì', "i"),
        ('í', "i"),
        ('î', "i"),
        ('ï', "i"),
        ('ñ', "n"),
        ('ò', "o"),
        ('ó', "o"),
        ('ô', "o"),
        ('õ', "o"),
        ('ö', "o"),
        ('ø', "o"),
        ('œ', "oe"),
        ('ù', "u"),
        ('ú', "u"),
        ('û', "u"),
        ('ü', "u"),
        ('ý', "y"),
        ('ÿ', "y"),
        ('ß', "ss"),
        ('À', "a"),
        ('Á', "a"),
        ('Â', "a"),
        ('Ã', "a"),
        ('Ä', "a"),
        ('Å', "a"),
        ('Æ', "ae"),
        ('Ç', "c"),
        ('È', "e"),
        ('É', "e"),
        ('Ê', "e"),
        ('Ë', "e"),
        ('Ì', "i"),
        ('Í', "i"),
        ('Î', "i"),
        ('Ï', "i"),
        ('Ñ', "n"),
        ('Ò', "o"),
        ('Ó', "o"),
        ('Ô', "o"),
        ('Õ', "o"),
        ('Ö', "o"),
        ('Ø', "o"),
        ('Œ', "oe"),
        ('Ù', "u"),
        ('Ú', "u"),
        ('Û', "u"),
        ('Ü', "u"),
        ('Ý', "y"),
        ('ł', "l"),
        ('Ł', "l"),
        ('ø', "o"),
    ];
    if let Some((_, r)) = PAIRS.iter().find(|(k, _)| *k == c) {
        return (*r).to_string();
    }
    if is_combining(c) {
        return String::new();
    }
    c.to_string()
}

fn is_combining(c: char) -> bool {
    let u = c as u32;
    (0x0300..=0x036F).contains(&u)
        || (0x1AB0..=0x1AFF).contains(&u)
        || (0x1DC0..=0x1DFF).contains(&u)
        || (0x20D0..=0x20FF).contains(&u)
        || (0xFE20..=0xFE2F).contains(&u)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_and_natural_keys() {
        assert_eq!(sort_key("The Beatles"), "beatles");
        assert_eq!(sort_key("  Ånne "), "anne");
        assert_eq!(sort_key("Æsop"), "aesop");
        assert!(natural_key("Part 2") < natural_key("Part 10"));
        assert_eq!(
            natural_key("a1b"),
            vec![
                (u64::MAX, "a".to_string()),
                (1, String::new()),
                (u64::MAX, "b".to_string())
            ]
        );
    }
}
