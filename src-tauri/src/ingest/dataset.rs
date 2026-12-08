// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether a directory's file names say it holds a generated dataset (frames, exports, cache
//! blobs) rather than documents a person made. Pure, so the rule is tested on names alone.

use std::collections::HashMap;

/// Fewer files than this are never a dataset.
pub const MIN_FILES: usize = 300;
/// Share of machine-made names, in percent, at or above which the directory is a dataset.
const MACHINE_PERCENT: usize = 80;
/// Share of camera or scanner names, in percent, at or above which it is a personal set.
const PERSONAL_PERCENT: usize = 50;

/// `stems` are the file names of one directory's own files, without extensions. True when
/// there are at least `MIN_FILES`, most are machine-made (a shared prefix plus a counter, a
/// hash, a UUID), and they do not look like a camera roll or scans.
pub fn is_machine_named_set(stems: &[&str]) -> bool {
    let n = stems.len();
    if n < MIN_FILES {
        return false;
    }
    let personal = stems.iter().filter(|s| personal_name(s)).count();
    if personal * 100 >= n * PERSONAL_PERCENT {
        return false;
    }
    let counter_prefix = dominant_counter_prefix(stems);
    let machine = stems
        .iter()
        .filter(|s| {
            uuid(s) || hash(s) || counter_prefix.is_some_and(|p| counter_split(s) == Some(p))
        })
        .count();
    machine * 100 >= n * MACHINE_PERCENT
}

/// Camera, phone, and scanner names: IMG_0001, PXL_20240101_..., DSC01234, Scan 3,
/// Screenshot 2024-..., 20240101_123456.
fn personal_name(stem: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "img_",
        "img-",
        "pxl_",
        "dsc",
        "mvimg",
        "vid_",
        "scan",
        "screenshot",
        "screen shot",
        "photo",
    ];
    let lower = stem.to_ascii_lowercase();
    PREFIXES.iter().any(|p| lower.starts_with(p)) || date_stamped(stem)
}

/// Starts with a date: YYYYMMDD or YYYY-MM-DD, year 19xx or 20xx.
fn date_stamped(stem: &str) -> bool {
    let b = stem.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    let century = b.starts_with(b"19") || b.starts_with(b"20");
    century
        && digits(0..4)
        && ((digits(4..8) && !b.get(8).is_some_and(u8::is_ascii_digit))
            || (b.get(4) == Some(&b'-')
                && digits(5..7)
                && b.get(7) == Some(&b'-')
                && digits(8..10)))
}

/// 8-4-4-4-12 hex digits.
fn uuid(stem: &str) -> bool {
    stem.len() == 36
        && stem.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// 16 or more hex digits, such as a content hash.
fn hash(stem: &str) -> bool {
    stem.len() >= 16 && stem.chars().all(|c| c.is_ascii_hexdigit())
}

/// `frame_0012` → `frame_`: the stem without its trailing digits, if it has any.
fn counter_split(stem: &str) -> Option<&str> {
    let prefix = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    (prefix.len() < stem.len()).then_some(prefix)
}

/// The prefix most counter-named stems share.
fn dominant_counter_prefix<'a>(stems: &[&'a str]) -> Option<&'a str> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    for p in stems.iter().filter_map(|s| counter_split(s)) {
        *seen.entry(p).or_default() += 1;
    }
    seen.into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))
        .map(|(p, _)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: usize, f: impl Fn(usize) -> String) -> Vec<String> {
        (0..n).map(f).collect()
    }

    #[test]
    fn the_dataset_rule() {
        let hex = |i: usize| format!("{:016x}", i.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let uuid = |i: usize| format!("{:08x}-0000-4000-8000-{:012x}", i, i * 7);
        let mixed = |i: usize| match i % 5 {
            0 => format!("Meeting notes {i}a"),
            _ => format!("frame_{i:05}"),
        };
        let cases: Vec<(&str, Vec<String>, bool)> = vec![
            (
                "counter at the threshold",
                names(300, |i| format!("frame_{i:05}")),
                true,
            ),
            (
                "one file short",
                names(299, |i| format!("frame_{i:05}")),
                false,
            ),
            ("bare numbers", names(400, |i| i.to_string()), true),
            ("hashes", names(300, hex), true),
            ("uuids", names(300, uuid), true),
            ("80% counter", names(500, mixed), true),
            (
                "79% counter",
                names(500, |i| match i % 100 {
                    0..=20 => format!("Notes {i}a"),
                    _ => format!("row{i}"),
                }),
                false,
            ),
            (
                "two prefixes split the counter",
                names(400, |i| {
                    format!("{}{i}", if i % 2 == 0 { "a_" } else { "b_" })
                }),
                false,
            ),
            ("iPhone roll", names(600, |i| format!("IMG_{i:04}")), false),
            (
                "Pixel roll",
                names(600, |i| format!("PXL_20240101_{i:09}")),
                false,
            ),
            ("Sony roll", names(600, |i| format!("DSC{i:05}")), false),
            ("scans", names(600, |i| format!("Scan {i}")), false),
            (
                "dated camera",
                names(600, |i| format!("20240101_{i:06}")),
                false,
            ),
            (
                "dated with dashes",
                names(600, |i| format!("2024-01-{:02} {i}", i % 28 + 1)),
                false,
            ),
            (
                "prose names",
                names(600, |i| format!("Report on topic {i}a")),
                false,
            ),
            ("empty", Vec::new(), false),
        ];
        for (name, stems, want) in cases {
            let stems: Vec<&str> = stems.iter().map(String::as_str).collect();
            assert_eq!(is_machine_named_set(&stems), want, "{name}");
        }
    }

    #[test]
    fn name_shapes() {
        assert!(uuid("123e4567-e89b-12d3-a456-426614174000"));
        assert!(!uuid("123e4567-e89b-12d3-a456-42661417400g"));
        assert!(hash("da39a3ee5e6b4b0d3255bfef95601890afd80709"));
        assert!(!hash("da39a3ee5e6b4b0"));
        assert_eq!(counter_split("frame_0012"), Some("frame_"));
        assert_eq!(counter_split("0012"), Some(""));
        assert_eq!(counter_split("frame"), None);
        assert!(date_stamped("20240101_101010"));
        assert!(date_stamped("2024-01-01 notes"));
        assert!(!date_stamped("202401011"));
        assert!(!date_stamped("30240101"));
    }
}
