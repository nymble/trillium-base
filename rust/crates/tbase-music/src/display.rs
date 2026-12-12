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

/// A Spoken book description: a few paragraphs, in characters.
pub const DESCRIPTION_MAX: usize = 2000;

/// Openings and offers that mark a chat assistant's answer rather than a description.
const CHAT_PHRASES: &[&str] = &[
    "would you like",
    "let me know",
    "as an ai",
    "as a language model",
    "i can help",
    "i can also",
    "if you'd like",
    "if you would like",
    "i'd be happy to",
    "feel free to ask",
    "here is a summary",
    "here's a summary",
    "executive summary",
    "want me to",
];

/// True for text written by a chat assistant: it carries one of [`CHAT_PHRASES`], or it is a
/// long numbered or bulleted answer (three or more numbered items, a "Pros:" / "Cons:"
/// breakdown, or the section titles of the essay that was shown as album text).
pub fn looks_chatty(s: &str) -> bool {
    let lower = s.to_lowercase().replace(['\u{2018}', '\u{2019}'], "'");
    if CHAT_PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let lines: Vec<&str> = lower
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let numbered = lines
        .iter()
        .filter(|l| {
            l.chars().next().is_some_and(|c| c.is_ascii_digit())
                && l.find(['.', ')']).is_some_and(|i| i <= 3)
        })
        .count();
    let pros = lower.contains("pros:") || lower.contains("cons:");
    let headings = [
        "engine a:",
        "engine b:",
        "side-by-side",
        "architecture comparison",
        "recommended rust crate",
    ];
    (numbered >= 3 && lines.len() >= 6)
        || (pros && lines.len() >= 4)
        || headings.iter().any(|h| lower.contains(h))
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
    t.trim_matches(|c: char| c == '-' || c.is_whitespace())
        .to_string()
}

/// A Spoken book description, in plain text: a few paragraphs, at most
/// [`DESCRIPTION_MAX`] characters, cut back to the end of a sentence with an ellipsis. HTML
/// is removed (a `<p>`, `<br>`, `<div>` or list item ends a paragraph). Control and invisible
/// formatting characters go as for names. Text from a chat assistant ([`looks_chatty`]) or a
/// key="value" dump is dropped: the page then shows no description.
pub fn description(raw: &str) -> String {
    if looks_chatty(raw) {
        return String::new();
    }
    let stripped = strip_html(raw);
    if first_attr(&stripped).is_some() || stripped.matches("=\"").count() >= 2 {
        return String::new();
    }
    // Paragraphs: blank lines separate them; single line breaks inside one are spaces.
    let mut paras: Vec<String> = Vec::new();
    for block in stripped.replace("\r\n", "\n").split("\n\n") {
        let t = line(block, usize::MAX);
        if !t.is_empty() {
            paras.push(t);
        }
    }
    let joined = paras.join("\n\n");
    if joined.chars().count() <= DESCRIPTION_MAX {
        return joined;
    }
    let cut: Vec<char> = joined.chars().take(DESCRIPTION_MAX).collect();
    let mut end = None;
    for (i, c) in cut.iter().enumerate() {
        let next_ends = cut
            .get(i + 1)
            .map(|n| n.is_whitespace() || matches!(n, '"' | '\u{201D}' | '\u{2019}' | ')' | ']'))
            .unwrap_or(true);
        if matches!(c, '.' | '!' | '?') && next_ends {
            end = Some(i + 1);
        }
    }
    let keep = match end {
        Some(e) if e >= DESCRIPTION_MAX / 2 => e,
        // No sentence end in the second half: cut at a word boundary.
        _ => cut
            .iter()
            .rposition(|c| c.is_whitespace())
            .unwrap_or(cut.len()),
    };
    let mut out: String = cut[..keep].iter().collect();
    out = out.trim_end().to_string();
    out.push('\u{2026}');
    out
}

/// Remove HTML tags; `<p>`, `</p>`, `<br>`, `</div>`, `</li>` and headings end a paragraph.
/// A few common entities are decoded.
fn strip_html(s: &str) -> String {
    if !s.contains('<') && !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        };
        let tag = rest[i + 1..i + j].trim().to_ascii_lowercase();
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        match name {
            "script" | "style" => {
                // Drop the element's contents too.
                let close = format!("</{name}");
                let after = rest[i + j + 1..].to_ascii_lowercase();
                if let Some(k) = after.find(&close) {
                    let tail = &rest[i + j + 1 + k..];
                    rest = tail.find('>').map(|e| &tail[e + 1..]).unwrap_or("");
                    continue;
                }
            }
            "p" | "br" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "tr" => out.push_str("\n\n"),
            _ => {}
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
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
        assert_eq!(
            stream_title(r#"text="Spot Block" song_spot="T""#),
            "Spot Block"
        );
        assert_eq!(
            stream_title(r#"Lit - My Own Worst Enemy length="00:03:00""#),
            "Lit - My Own Worst Enemy"
        );
    }

    #[test]
    fn plain_titles_pass() {
        assert_eq!(
            stream_title("  Miles Davis - So What "),
            "Miles Davis - So What"
        );
        assert_eq!(
            stream_title("Bach: Goldberg Variations, BWV 988"),
            "Bach: Goldberg Variations, BWV 988"
        );
        assert_eq!(
            tag("Kind of Blue (Legacy Edition)"),
            "Kind of Blue (Legacy Edition)"
        );
        assert_eq!(stream_title(""), "");
        assert_eq!(stream_title("https://station.example/now"), "");
    }

    #[test]
    fn plain_text_one_line() {
        assert_eq!(line("A\tB\u{0007}C\r\nD", 50), "A B C D");
        assert_eq!(line("Right\u{202E}to\u{200B}left", 50), "Righttoleft");
        assert_eq!(
            line("<b>bold</b>", 50),
            "<b>bold</b>",
            "markup stays text; the page renders it as text"
        );
    }

    #[test]
    fn descriptions_keep_paragraphs_and_stay_plain() {
        let d = description(
            "<p>A boy and his dog.</p><p>Set in   rural\nGeorgia.</p><script>x()</script>",
        );
        assert_eq!(d, "A boy and his dog.\n\nSet in rural Georgia.");
        assert_eq!(description("One line."), "One line.");
        assert_eq!(description("A\u{200B}B\u{202E}C\u{0007}"), "ABC");
        assert_eq!(
            description("Fish &amp; Chips<br><br>Next"),
            "Fish & Chips\n\nNext"
        );
    }

    #[test]
    fn descriptions_trim_at_a_sentence() {
        let sentence =
            "The family moves to a small town in Georgia, where the boy meets his best friend. ";
        let long = sentence.repeat(40);
        let d = description(&long);
        assert!(
            d.chars().count() <= DESCRIPTION_MAX + 1,
            "{}",
            d.chars().count()
        );
        assert!(d.ends_with("friend.…"), "{}", &d[d.len() - 20..]);
        let d = description(&"word ".repeat(600));
        assert!(d.chars().count() <= DESCRIPTION_MAX && d.ends_with("word…"));
        let exact = "x".repeat(DESCRIPTION_MAX);
        assert_eq!(description(&exact), exact, "at the cap nothing is cut");
    }

    #[test]
    fn chat_answers_are_dropped() {
        assert_eq!(description(ESSAY), "");
        assert_eq!(
            description("A fine novel. Would you like me to suggest similar books?"),
            ""
        );
        assert_eq!(
            description("Summary of the plot. Let me know if you want more detail!"),
            ""
        );
        assert_eq!(
            description("As an AI language model, I cannot listen to audio."),
            ""
        );
        let listed =
            "Overview\n1. First part\n2. Second part\n3. Third part\nPros:\n- clear\nCons:\n- long";
        assert_eq!(description(listed), "");
        assert_eq!(
            description(r#"Lit - text="My Own Worst Enemy" song_spot="M" MediaBaseId="1""#),
            ""
        );
        assert!(!looks_chatty(
            "A moving story of two sisters in wartime France."
        ));
        assert!(!looks_chatty("Chapter 1. The Beginning"));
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
