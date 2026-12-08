// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Text that is shown as now-playing or album information (docs/ARCHITECTURE.md,
//! "Offline-first and network policy").
//!
//! Album, artist and track names come from local tags and folders; a live station adds its
//! stream title. None of it is trusted to be short or tidy, so everything shown passes
//! through here: one line of plain text, no control or invisible formatting characters, a
//! length cap, and remote text that does not look like a title (a paragraph, a page of
//! prose, a key="value" dump) is dropped rather than shown.

/// Album, artist and track names.
pub const TITLE_MAX: usize = 200;
/// A station's own name (icy-name).
pub const NAME_MAX: usize = 120;
/// A live stream title ("Artist - Title").
pub const LIVE_MAX: usize = 160;
/// Text longer than this is not a name or a title; it is dropped, not cut.
pub const BLOB_MAX: usize = 400;

/// One line of plain text: control characters and newlines become spaces, invisible format
/// characters (zero-width, bidi overrides) are removed, runs of white space collapse, and
/// at most `max` characters are kept (an ellipsis marks a cut).
pub fn line(s: &str, max: usize) -> String {
    let mut out: Vec<char> = Vec::with_capacity(max.min(s.len()) + 1);
    let mut space = false;
    for c in s.chars() {
        if invisible(c) {
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
        if out.len() > max {
            break;
        }
    }
    if out.len() > max {
        out.truncate(max.saturating_sub(1));
        while out.last() == Some(&' ') {
            out.pop();
        }
        out.push('…');
    }
    out.into_iter().collect()
}

fn invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{00AD}')
}

/// True for text that is a paragraph or more rather than a name: several lines with content,
/// many sentences, or longer than [`BLOB_MAX`].
pub fn is_blob(s: &str) -> bool {
    if s.chars().count() > BLOB_MAX {
        return true;
    }
    if s.lines().filter(|l| !l.trim().is_empty()).count() > 1 {
        return true;
    }
    s.matches(". ").count() + s.matches("? ").count() + s.matches("! ").count() >= 3
}

/// A name from a file's tags (title, artist, album, genre). Empty when the tag is a blob,
/// so the caller's folder or file-name fallback is used.
pub fn tag(s: &str) -> String {
    if is_blob(s) {
        return String::new();
    }
    line(s, TITLE_MAX)
}

/// A station's own name, from the stream (icy-name). Empty when it is not a name.
pub fn station_name(s: &str) -> String {
    if is_blob(s) {
        return String::new();
    }
    line(s, NAME_MAX)
}

/// A live stream title (ICY StreamTitle, Ogg or HLS title), as "Artist - Title" or empty.
///
/// Some broadcasters pack a key="value" list into the title (`Artist - text="Song"
/// song_spot="M" MediaBaseId="..." amgArtworkURL="http://..."`); the `text` value is kept
/// and the rest is dropped. A bare URL, a paragraph or anything longer than [`BLOB_MAX`] is
/// not shown.
pub fn stream_title(raw: &str) -> String {
    if raw.len() > 8 * BLOB_MAX {
        return String::new();
    }
    let mut t = raw.trim().to_string();
    if let Some(i) = t.find("text=\"") {
        let rest = &t[i + 6..];
        let song = rest.split('"').next().unwrap_or("");
        let head = t[..i].trim().trim_end_matches('-').trim();
        t = match (head.is_empty(), song.trim().is_empty()) {
            (_, true) => head.to_string(),
            (true, false) => song.trim().to_string(),
            (false, false) => format!("{head} - {}", song.trim()),
        };
    } else if let Some(i) = first_attr(&t) {
        t = t[..i].trim().to_string();
    }
    if is_blob(&t) {
        return String::new();
    }
    let t = line(&t, LIVE_MAX);
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.") {
        return String::new();
    }
    t.trim_matches(|c: char| c == '-' || c.is_whitespace()).to_string()
}

/// Byte index of the first ` key="` attribute in `s`, if any.
fn first_attr(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while let Some(off) = s[i..].find("=\"") {
        let eq = i + off;
        let mut k = eq;
        while k > 0 && (b[k - 1].is_ascii_alphanumeric() || b[k - 1] == b'_') {
            k -= 1;
        }
        if k < eq && (k == 0 || b[k - 1] == b' ') {
            return Some(k);
        }
        i = eq + 2;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESSAY: &str = "Executive Summary\n\nFor a Raspberry Pi 5 audio system, splitting your DSP architecture into two specialized parametric equalizer (PEQ) engines yields the best combination of audiophile transparency and real-time stability:\n\n1. Engine A (Static Room, Speaker & Headphone Correction): A 2x-4x Oversampled 64-bit Transposed Direct Form II (TDF-II) Biquad Cascade.\n2. Engine B: A 1x-rate 64-bit Topology-Preserving Transform (TPT) State Variable Filter.\n\nWould you like the complete Rust code for Engine A? Let me know which module to build out first.";

    #[test]
    fn an_essay_is_never_a_title() {
        assert_eq!(stream_title(ESSAY), "");
        assert_eq!(tag(ESSAY), "");
        assert_eq!(station_name(ESSAY), "");
        let one_line = ESSAY.replace('\n', " ");
        assert_eq!(stream_title(&one_line), "");
        assert_eq!(tag(&one_line), "");
        assert_eq!(stream_title(&"word ".repeat(2000)), "");
    }

    #[test]
    fn iheart_style_titles() {
        let raw = r#"Aerosmith - text="Rag Doll" song_spot="M" MediaBaseId="1087416" itunesTrackId="0" amgArtworkURL="http://assets.iheart.com/images/1080/MI0003824145" length="00:04:15""#;
        assert_eq!(stream_title(raw), "Aerosmith - Rag Doll");
        assert_eq!(stream_title(r#"text="Spot Block" song_spot="T""#), "Spot Block");
        assert_eq!(stream_title(r#"Lit - My Own Worst Enemy length="00:03:00""#), "Lit - My Own Worst Enemy");
    }

    #[test]
    fn plain_titles_pass() {
        assert_eq!(stream_title("  Miles Davis - So What "), "Miles Davis - So What");
        assert_eq!(stream_title("Bach: Goldberg Variations, BWV 988"), "Bach: Goldberg Variations, BWV 988");
        assert_eq!(tag("Kind of Blue (Legacy Edition)"), "Kind of Blue (Legacy Edition)");
        assert_eq!(stream_title(""), "");
        assert_eq!(stream_title("https://station.example/now"), "");
    }

    #[test]
    fn plain_text_one_line() {
        assert_eq!(line("A\tB\u{0007}C\r\nD", 50), "A B C D");
        assert_eq!(line("Right\u{202E}to\u{200B}left", 50), "Righttoleft");
        assert_eq!(line("<b>bold</b>", 50), "<b>bold</b>", "markup stays text; the page renders it as text");
    }

    #[test]
    fn length_caps() {
        let long = "x".repeat(300);
        let t = line(&long, TITLE_MAX);
        assert_eq!(t.chars().count(), TITLE_MAX);
        assert!(t.ends_with('…'));
        assert_eq!(line("short", TITLE_MAX), "short");
        let live = stream_title(&"La ".repeat(70));
        assert!(live.chars().count() <= LIVE_MAX);
        assert_eq!(line(&"é".repeat(10), 10), "é".repeat(10));
    }
}
