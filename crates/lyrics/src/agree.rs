//! Whether a source's timed lines are another's lyrics, timed alike: what keeps a source that
//! is preferred, but wrong for this song, from replacing lyrics that match it. Unison is timed
//! by anyone; an entry can carry another text (vandalised, or another song's) or be timed for
//! another cut of the song (a music video's longer intro), and a word-timed answer otherwise
//! wins over every answer timed by the line.
//!
//! The reference's lines are looked for in the other lyrics, not the other way round: a source
//! timed by the word often has lines the reference doesn't (ad-libs and backing vocals on
//! lines of their own, singers' names, credits, a spoken intro), and those mustn't count
//! against it. Each reference line's words are looked for in the other lyrics' text sung at
//! about the same time, run together, so lines broken differently ("I'm your number one, I'm
//! your number one" as one line or two), words split into syllables ("Scara mouche") and
//! spellings a letter apart ("living", "livin'") still match. Lyrics in another script (Hangul
//! or kana against their romanization) can't be compared at all: they agree.
//!
//! Calibrated on 35 songs (2026-12-04): every right answer from Lyrictified or Unison found 91 %
//! of the reference's lines or more; the wrong ones (timed for another cut, or vandalised and
//! timed 10 s late) 36 % or less.

use std::time::Duration;

use crate::lrc::Line;

/// How far apart in the song two sources may put the same words.
const DRIFT: Duration = Duration::from_secs(2);
/// How long the last line is taken to last.
const LAST_LINE: Duration = Duration::from_secs(10);
/// Below this many reference lines with words there is too little to judge: the lyrics agree.
const MIN_LINES: usize = 6;
/// The share of the reference's lines, in tenths, that must be found for the lyrics to agree.
const AGREE_TENTHS: usize = 8;

/// Whether `lines` are `reference`'s lyrics, timed alike: most of the reference's lines have
/// their words sung at about the same time in `lines` (see the module's notes). Lyrics too
/// short to judge, or in another script, agree.
pub fn agrees(lines: &[Line], reference: &[Line]) -> bool {
    if other_script(lines, reference) {
        return true;
    }
    let (found, of) = found(lines, reference);
    of < MIN_LINES || found * 10 >= of * AGREE_TENTHS
}

/// How many of `reference`'s lines with words have them mostly in `lines` at about the same
/// time, and how many have words.
fn found(lines: &[Line], reference: &[Line]) -> (usize, usize) {
    let mine: Vec<(Duration, Duration, String)> = spans(lines, true)
        .into_iter()
        .map(|(s, e, w)| (s, e, w.concat()))
        .collect();
    let theirs: Vec<_> = spans(reference, false)
        .into_iter()
        .map(|(s, e, w)| {
            let telling: Vec<String> = w.into_iter().filter(|w| telling(w)).collect();
            (s, e, telling)
        })
        .filter(|(_, _, w)| !w.is_empty())
        .collect();
    // The other lyrics' text near a reference line, one buffer for all of them.
    let mut near = String::new();
    let found = theirs
        .iter()
        .filter(|(start, end, words)| {
            let (from, to) = (start.saturating_sub(DRIFT), *end + DRIFT);
            near.clear();
            for (_, _, text) in mine.iter().filter(|(s, e, _)| *s <= to && *e >= from) {
                near.push_str(text);
            }
            let hits = words.iter().filter(|w| sung_in(w, &near)).count();
            2 * hits >= words.len()
        })
        .count();
    (found, theirs.len())
}

/// Each line with words: when it starts, when the next line starts, and its words (`brackets`:
/// with what's in brackets).
fn spans(lines: &[Line], brackets: bool) -> Vec<(Duration, Duration, Vec<String>)> {
    let mut out = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let w = words(&line.text, brackets);
        if w.is_empty() {
            continue;
        }
        let end = lines
            .get(i + 1)
            .map_or(line.start + LAST_LINE, |next| next.start.max(line.start));
        out.push((line.start, end, w));
    }
    out
}

/// A character of a script written without spaces (Chinese, Japanese), or Hangul: each one a
/// word of its own.
fn spaceless(c: char) -> bool {
    c.is_alphanumeric() && u32::from(c) >= 0x2E80
}

/// A word that tells lyrics apart: three letters or more, or one of a script written without
/// spaces ("a", "I", "to" are in any lyrics).
fn telling(word: &str) -> bool {
    word.chars().count() >= 3 || word.chars().any(spaceless)
}

/// Whether `word` is in `text` (words run together), or a letter short of it ("living" in
/// "livin").
fn sung_in(word: &str, text: &str) -> bool {
    if text.contains(word) {
        return true;
    }
    let mut chars = word.chars();
    let last = chars.next_back();
    word.chars().count() >= 4
        && last.is_some_and(|c| !spaceless(c))
        && text.contains(chars.as_str())
}

/// A line's words, lower case, without punctuation, and without what's in brackets (ad-libs,
/// notes) unless `brackets`.
fn words(text: &str, brackets: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut depth = 0u32;
    for c in text.chars() {
        match c {
            '(' | '[' | '（' if !brackets => depth += 1,
            ')' | ']' | '）' if !brackets => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            // An apostrophe joins a word: "it's", "livin'".
            '\'' | '’' => {}
            _ if spaceless(c) => {
                take(&mut word, &mut out);
                out.push(c.to_lowercase().collect());
            }
            _ if c.is_alphanumeric() => word.extend(c.to_lowercase()),
            _ => take(&mut word, &mut out),
        }
        if depth > 0 {
            take(&mut word, &mut out);
        }
    }
    take(&mut word, &mut out);
    out
}

fn take(word: &mut String, out: &mut Vec<String>) {
    if !word.is_empty() {
        out.push(std::mem::take(word));
    }
}

/// Whether the two lyrics are written in different scripts: their shares of letters outside
/// the Latin alphabet a tenth or more apart, or one with none and the other with some. Korean
/// lyrics with English in them came to 13-24 % against their romanization's 0 %; the same
/// lyrics from two sources within 2 % of each other.
fn other_script(a: &[Line], b: &[Line]) -> bool {
    let (a, b) = (non_latin(a), non_latin(b));
    let (low, high) = (a.min(b), a.max(b));
    high - low >= 0.1 || (low < 0.02 && high >= 0.05)
}

/// The share of the lyrics' letters outside the Latin alphabet (with its accented letters).
fn non_latin(lines: &[Line]) -> f64 {
    let (mut latin, mut other) = (0u32, 0u32);
    for c in lines
        .iter()
        .flat_map(|l| l.text.chars())
        .filter(|c| c.is_alphabetic())
    {
        let n = u32::from(c);
        if n < 0x250 || (0x1E00..0x1F00).contains(&n) {
            latin += 1;
        } else {
            other += 1;
        }
    }
    f64::from(other) / f64::from((latin + other).max(1))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn line(start_ms: u64, text: &str) -> Line {
        Line {
            start: Duration::from_millis(start_ms),
            text: text.into(),
        }
    }

    /// Made-up lyrics, a line every four seconds from `first` ms.
    fn song(first: u64) -> Vec<Line> {
        [
            "Placeholder morning over the harbour",
            "Every light along the water",
            "I'm your lantern, I'm your lantern",
            "Keep the window open (open)",
            "Paper boats are drifting slowly",
            "Nobody counts the hours",
            "I'm your lantern, yeah, I'm living that",
            "Sing it back across the river",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| line(first + 4000 * i as u64, t))
        .collect()
    }

    #[test]
    fn the_same_lyrics_from_another_source_should_agree() {
        let reference = song(500);
        // Spelt and broken into lines differently, split into syllables, an ad-lib dropped,
        // half a second later, with lines of its own: a singer's name, an ad-lib, a credit.
        let mut other = song(1000);
        other[6].text = "I'm your lan tern, yeah, I'm livin' that".into();
        other[3].text = "Keep the window open".into();
        let split = other.remove(2).start.as_millis() as u64;
        other.insert(2, line(split, "I'm your lantern"));
        other.insert(3, line(split + 2000, "I'm your lantern"));
        other.insert(0, line(0, "Lyrics by: Someone Else"));
        other.insert(1, line(200, "Singer:"));
        other.push(line(31_000, "Yes"));
        assert!(agrees(&other, &reference));
    }

    #[test]
    fn lyrics_timed_for_another_cut_or_with_lines_made_up_should_not_agree() {
        let reference = song(500);
        // Ten seconds later throughout: a music video's intro.
        assert!(!agrees(&song(10_500), &reference));
        // On time, but a third of the lines replaced.
        let mut vandalised = song(500);
        for i in [1, 4, 7] {
            vandalised[i].text = "Send a parcel to the moon tonight".into();
        }
        assert!(!agrees(&vandalised, &reference));
    }

    #[test]
    fn lyrics_too_short_or_in_another_script_should_agree() {
        let reference = song(500);
        // A reference of a few lines can't tell; lines checked against a full one can.
        assert!(agrees(&reference, &[line(0, "Something else entirely")]));
        assert!(agrees(&reference, &[]));
        assert!(!agrees(&[line(0, "Something else entirely")], &reference));
        // Hangul with some English, against its romanization: nothing to compare.
        let romanized: Vec<Line> = (0..8)
            .map(|i| {
                line(
                    500 + 4000 * i,
                    "Boran deusi muneojyeosseo, light up the sky",
                )
            })
            .collect();
        let hangul: Vec<Line> = (0..8)
            .map(|i| line(500 + 4000 * i, "보란 듯이 무너졌어 light up the sky"))
            .collect();
        assert!(agrees(&hangul, &romanized));
        assert!(
            !agrees(&song(500), &romanized),
            "the same script is compared"
        );
    }

    #[test]
    fn words_should_drop_brackets_and_punctuation_and_split_scripts_without_spaces() {
        assert_eq!(
            words("Livin' (livin') that LIFE!", false),
            ["livin", "that", "life"]
        );
        assert_eq!(words("Livin' (livin')", true), ["livin", "livin"]);
        assert_eq!(words("夜に駆ける", false), ["夜", "に", "駆", "け", "る"]);
        assert_eq!(words("[Chorus]", false), Vec::<String>::new());
    }

    proptest! {
        /// Any lyrics agree with themselves, and the check never panics on any text.
        #[test]
        fn any_lyrics_agree_with_themselves(
            lines in prop::collection::vec((0u64..300_000, ".{0,40}"), 0..60)
        ) {
            let mut lines: Vec<Line> = lines.iter().map(|(ms, t)| line(*ms, t)).collect();
            lines.sort_by_key(|l| l.start);
            prop_assert!(agrees(&lines, &lines));
        }
    }
}
