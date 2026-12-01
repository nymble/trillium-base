// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Normalize album artist + title for duplicate matching, and peel edition suffixes.

/// Split a trailing edition suffix such as `(Remastered)` or `[Deluxe]` from a title.
/// The base title keeps its original spelling; the edition is a short display label.
pub fn split_edition(title: &str) -> (String, String) {
    let mut s = title.trim().to_string();
    let mut editions: Vec<String> = Vec::new();
    loop {
        let t = s.trim_end();
        if let Some((base, ed)) = strip_one_edition(t) {
            if !ed.is_empty() {
                editions.push(ed);
            }
            s = base;
            continue;
        }
        s = t.to_string();
        break;
    }
    editions.reverse();
    (s, editions.join(", "))
}

fn strip_one_edition(title: &str) -> Option<(String, String)> {
    let t = title.trim_end();
    // Trailing (...) or [...]
    if let Some((open, close)) = trailing_bracket(t) {
        let inner = t[open + 1..close].trim();
        if is_edition_phrase(inner) {
            let base = t[..open]
                .trim_end()
                .trim_end_matches(['-', '–', '—', ':'])
                .trim_end();
            return Some((base.to_string(), pretty_edition(inner)));
        }
    }
    // Trailing " - Remastered" / " – Deluxe Edition"
    for sep in [" - ", " – ", " — "] {
        if let Some(i) = t.rfind(sep) {
            let tail = t[i + sep.len()..].trim();
            if is_edition_phrase(tail) {
                return Some((t[..i].trim_end().to_string(), pretty_edition(tail)));
            }
        }
    }
    None
}

fn trailing_bracket(t: &str) -> Option<(usize, usize)> {
    let bytes = t.as_bytes();
    if bytes.len() < 3 {
        return None;
    }
    let close = bytes[bytes.len() - 1];
    let open_ch = match close {
        b')' => b'(',
        b']' => b'[',
        _ => return None,
    };
    let close_i = t.len() - 1;
    let open_i = t[..close_i].rfind(open_ch as char)?;
    // only a trailing group, not something in the middle with trailing junk
    if t[close_i + 1..].is_empty() {
        Some((open_i, close_i))
    } else {
        None
    }
}

fn is_edition_phrase(s: &str) -> bool {
    let f = fold_key(s);
    if f.is_empty() {
        return false;
    }
    // Bare year is the release year, not an edition.
    if f.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    const WORDS: &[&str] = &[
        "remaster",
        "remastered",
        "deluxe",
        "super deluxe",
        "expanded",
        "special edition",
        "limited edition",
        "collectors edition",
        "collector s edition",
        "anniversary",
        "anniversary edition",
        "reissue",
        "bonus tracks",
        "bonus disc",
        "bonus track",
        "explicit",
        "clean",
        "deluxe edition",
        "super deluxe edition",
        "expanded edition",
        "legacy edition",
        "bonus",
    ];
    if WORDS.iter().any(|w| f == *w) {
        return true;
    }
    // "2017 remaster", "remastered 2017", "40th anniversary edition", "deluxe edition remastered"
    let toks: Vec<&str> = f.split_whitespace().collect();
    if toks.is_empty() {
        return false;
    }
    let editionish = |w: &str| {
        matches!(
            w,
            "remaster"
                | "remastered"
                | "deluxe"
                | "expanded"
                | "edition"
                | "reissue"
                | "anniversary"
                | "limited"
                | "special"
                | "legacy"
                | "bonus"
                | "tracks"
                | "disc"
                | "explicit"
                | "clean"
                | "super"
                | "collectors"
                | "th"
                | "st"
                | "nd"
                | "rd"
        ) || w.chars().all(|c| c.is_ascii_digit())
            || (w.ends_with("th") && w.trim_end_matches("th").chars().all(|c| c.is_ascii_digit()))
    };
    toks.iter().all(|w| editionish(w))
        && toks.iter().any(|w| {
            matches!(
                *w,
                "remaster"
                    | "remastered"
                    | "deluxe"
                    | "expanded"
                    | "reissue"
                    | "anniversary"
                    | "legacy"
                    | "bonus"
                    | "explicit"
                    | "clean"
                    | "edition"
            )
        })
}

fn pretty_edition(s: &str) -> String {
    let t = s.trim();
    let mut out = String::new();
    for (i, w) in t.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let lower = w.to_lowercase();
        if lower.chars().all(|c| c.is_ascii_digit()) {
            out.push_str(&lower);
        } else if lower.len() <= 2 {
            out.push_str(&lower);
        } else {
            let mut cs = w.chars();
            if let Some(f) = cs.next() {
                out.extend(f.to_uppercase());
                out.push_str(&cs.as_str().to_lowercase());
            }
        }
    }
    out
}

/// Fold a name for matching: lowercase, strip diacritics and punctuation, collapse spaces.
pub fn fold_key(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        let base = strip_diacritic(ch);
        for c in base.chars() {
            let c = c.to_ascii_lowercase();
            if c.is_alphanumeric() {
                out.push(c);
                prev_space = false;
            } else if c == '&' {
                if !prev_space {
                    out.push(' ');
                }
                out.push_str("and");
                out.push(' ');
                prev_space = true;
            } else if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

/// A matching key: folded artist + unit separator + folded title with edition stripped.
pub fn title_key(artist: &str, title: &str) -> String {
    let (base, _) = split_edition(title);
    format!("{}\u{1f}{}", fold_key(artist), fold_key(&base))
}

/// Years may be missing (0). When both are present they must not differ by more than one.
pub fn years_compatible(a: i64, b: i64) -> bool {
    if a <= 0 || b <= 0 {
        true
    } else {
        (a - b).abs() <= 1
    }
}

pub(crate) fn strip_diacritic(c: char) -> String {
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
    fn strips_common_edition_suffixes() {
        let (t, e) = split_edition("Ambient 1: Music for Airports (Remastered)");
        assert_eq!(t, "Ambient 1: Music for Airports");
        assert_eq!(e, "Remastered");
        let (t, e) = split_edition("The Album [Deluxe]");
        assert_eq!(t, "The Album");
        assert_eq!(e, "Deluxe");
        let (t, e) = split_edition("The Album (Deluxe Edition)");
        assert_eq!(t, "The Album");
        assert!(e.to_lowercase().contains("deluxe"));
        let (t, e) = split_edition("The Album (2017 Remaster)");
        assert_eq!(t, "The Album");
        assert!(e.contains("2017"));
        let (t, e) = split_edition("The Album - Remastered");
        assert_eq!(t, "The Album");
        assert_eq!(e, "Remastered");
        let (t, e) = split_edition("Just a Title");
        assert_eq!(t, "Just a Title");
        assert_eq!(e, "");
        // bare year stays in the title
        let (t, e) = split_edition("The Album (1978)");
        assert_eq!(t, "The Album (1978)");
        assert_eq!(e, "");
        // Live is not an edition
        let (t, _) = split_edition("The Album (Live)");
        assert_eq!(t, "The Album (Live)");
    }

    #[test]
    fn fold_ignores_case_punctuation_and_diacritics() {
        assert_eq!(fold_key("Brian Eno"), fold_key("brian eno"));
        assert_eq!(fold_key("Hélène"), fold_key("helene"));
        assert_eq!(fold_key("A & B"), "a and b");
        assert_eq!(
            fold_key("Ambient 1: Music for Airports"),
            fold_key("Ambient 1 Music for Airports")
        );
        assert_eq!(
            title_key("Brian Eno", "Ambient 1: Music for Airports (Remastered)"),
            title_key("brian eno", "Ambient 1: Music for Airports")
        );
    }

    #[test]
    fn years_rule() {
        assert!(years_compatible(0, 1978));
        assert!(years_compatible(1978, 1979));
        assert!(years_compatible(1978, 1978));
        assert!(!years_compatible(1978, 1980));
        assert!(!years_compatible(2000, 1998));
    }
}
