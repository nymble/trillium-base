// Copyright (C) 2026 Paul Lambert
// SPDX-License-Identifier: GPL-3.0-or-later OR LicenseRef-Commercial
//! Dates and timestamps as used by the catalog: `YYYY-MM-DD` and RFC 3339
//! date-times with an offset. Only day arithmetic is needed (90-day and 365-day
//! re-check windows), so timestamps are reduced to whole UTC days.

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn digits(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Parses the leading `YYYY-MM-DD` of a date or timestamp. Returns
/// `(days since epoch at 00:00 local, rest after the date)`.
fn parse_date(s: &str) -> Option<(i64, &str)> {
    let s = s.trim();
    if s.len() < 10 || s.as_bytes()[4] != b'-' || s.as_bytes()[7] != b'-' {
        return None;
    }
    let y = digits(&s[0..4])?;
    let m = digits(&s[5..7])? as u32;
    let d = digits(&s[8..10])? as u32;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((days_from_civil(y, m, d), &s[10..]))
}

/// Whole UTC days since 1970-01-01 for a `YYYY-MM-DD` date or an RFC 3339 timestamp
/// (`2026-12-15T11:00:00-08:00`, `...Z`, fractional seconds allowed). `None` when the
/// text is not a date.
pub fn utc_day(s: &str) -> Option<i64> {
    let (mut day, rest) = parse_date(s)?;
    if rest.is_empty() {
        return Some(day);
    }
    let rest = rest
        .strip_prefix('T')
        .or_else(|| rest.strip_prefix('t'))
        .or_else(|| rest.strip_prefix(' '))?;
    if rest.len() < 8 || rest.as_bytes()[2] != b':' || rest.as_bytes()[5] != b':' {
        return None;
    }
    let hh = digits(&rest[0..2])?;
    let mm = digits(&rest[3..5])?;
    let ss = digits(&rest[6..8])?;
    if hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let mut tail = &rest[8..];
    if let Some(frac) = tail.strip_prefix('.') {
        let n = frac.bytes().take_while(|b| b.is_ascii_digit()).count();
        if n == 0 {
            return None;
        }
        tail = &frac[n..];
    }
    let offset_min: i64 = match tail.as_bytes().first() {
        None => 0,
        Some(b'Z') | Some(b'z') if tail.len() == 1 => 0,
        Some(sign @ (b'+' | b'-')) if tail.len() == 6 && tail.as_bytes()[3] == b':' => {
            let oh = digits(&tail[1..3])?;
            let om = digits(&tail[4..6])?;
            let v = oh * 60 + om;
            if *sign == b'-' {
                -v
            } else {
                v
            }
        }
        _ => return None,
    };
    // Local time minus the offset is UTC; crossing midnight moves the day.
    let local_min = hh * 60 + mm - offset_min;
    if local_min < 0 {
        day -= 1;
    } else if local_min >= 24 * 60 {
        day += 1;
    }
    Some(day)
}

/// Whole days from `then` to `now` (negative when `then` is later). `None` when
/// either text is not a date.
pub fn days_between(then: &str, now: &str) -> Option<i64> {
    Some(utc_day(now)? - utc_day(then)?)
}

/// Seconds since 1970-01-01T00:00:00Z, for ordering ledger events.
pub fn unix_seconds(s: &str) -> Option<i64> {
    let day = utc_day(s)?;
    let s = s.trim();
    if s.len() < 19 {
        return Some(day * 86400);
    }
    let hh: i64 = s[11..13].parse().ok()?;
    let mm: i64 = s[14..16].parse().ok()?;
    let ss: i64 = s[17..19].parse().ok()?;
    // undo offset: recompute from the local clock
    let mut tail = &s[19..];
    if let Some(frac) = tail.strip_prefix('.') {
        let n = frac.bytes().take_while(|b| b.is_ascii_digit()).count();
        tail = &frac[n..];
    }
    let offset_min: i64 = match tail.as_bytes().first() {
        Some(b'+') | Some(b'-') if tail.len() == 6 => {
            let v: i64 = tail[1..3].parse::<i64>().ok()? * 60 + tail[4..6].parse::<i64>().ok()?;
            if tail.starts_with('-') {
                -v
            } else {
                v
            }
        }
        _ => 0,
    };
    let (y, m, d) = (
        s[0..4].parse().ok()?,
        s[5..7].parse::<u32>().ok()?,
        s[8..10].parse::<u32>().ok()?,
    );
    Some(days_from_civil(y, m, d) * 86400 + hh * 3600 + mm * 60 + ss - offset_min * 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_offsets() {
        assert_eq!(utc_day("1970-01-01"), Some(0));
        assert_eq!(utc_day("2026-12-15"), Some(20802));
        assert_eq!(utc_day("2026-12-15T11:00:00-08:00"), Some(20802));
        // 23:30 at -08:00 is the next day in UTC; 00:30 at +02:00 is the day before.
        assert_eq!(utc_day("2026-12-15T23:30:00-08:00"), Some(20803));
        assert_eq!(utc_day("2026-12-15T00:30:00+02:00"), Some(20801));
        assert_eq!(utc_day("2026-12-15T11:00:00.250Z"), Some(20802));
        assert_eq!(utc_day("not a date"), None);
        assert_eq!(utc_day("2026-13-01"), None);
        assert_eq!(
            days_between("2026-12-15T11:00:00-08:00", "2027-03-15"),
            Some(90)
        );
        assert_eq!(
            unix_seconds("2026-12-16T09:06:00-08:00").unwrap()
                - unix_seconds("2026-12-16T17:06:00Z").unwrap(),
            0
        );
    }
}
