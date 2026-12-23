//! The open rows an inbox line is shown as its dup candidates (`notes ptask <p> similar`).
//!
//! A session's follow-up is a paragraph; the row triage files for it is a title of about eight
//! words, with the paragraph kept under it. Scored title against title ([`share`]), a paragraph
//! never reaches [`MIN_SIMILAR`] of the row it repeats, so triage was shown no candidate for 288 of
//! the 313 follow-ups it filed on 2026-12-20 to 12-22 and filed one fault up to seven times
//! (ar-11563). So a row is read whole here, and a word counts by how few rows hold it.

use super::*;
use std::collections::HashMap;

/// The least [`alike`], in percent, at which [`closest`] lists a row. Read off 40 follow-ups of
/// 2026-12-20 to 12-22 whose twin was open when they were filed: 10 lists it for 37, 15 for 31, and
/// the median line of the 313 filed is shown 3 rows, the longest list 10 (ar-11563).
pub(super) const ALIKE_MIN: usize = 10;

/// The words of `text` that can tell one row from another, lower-cased: runs of 3 or more letters,
/// digits and `_`, tags and stamps aside, so `cmd_reload's` and `(cmd_reload)` are one word.
fn body_words(text: &str) -> Words {
    crate::propose::bare_words(text)
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_string)
        .collect()
}

/// How alike two word sets are, in percent: the cosine of their words, each weighted by `weight`.
fn alike(a: &Words, b: &Words, weight: impl Fn(&str) -> f64) -> usize {
    let sum = |w: &mut dyn Iterator<Item = &String>| w.map(|w| weight(w).powi(2)).sum::<f64>();
    let norm = (sum(&mut a.iter()) * sum(&mut b.iter())).sqrt();
    if norm == 0.0 {
        return 0;
    }
    (100.0 * sum(&mut a.intersection(b)) / norm) as usize
}

/// The open rows of `content` closest to the line `text`, best first, at most `top`, each with its
/// percent: the higher of its title [`share`] (so every row [`similar`] lists is listed, and with
/// it every [`near_twin`] the writer would refuse) and how [`alike`] the line is to the whole row,
/// title and the lines under it (`was:`, `goal:`, `check:`). A word weighs by how rare it is among
/// the open rows. No [`sibling`] of the line's own `#from/` item is listed, nor a row it [`waits_on`].
pub(super) fn closest<'a>(content: &'a str, text: &str, top: usize) -> Vec<(usize, &'a str)> {
    let lines: Vec<&str> = content.lines().collect();
    let rows: Vec<(usize, Words)> = (0..lines.len())
        .filter(|&i| md::is_open_task(lines[i]))
        .map(|i| {
            let mut words = body_words(&md::task_text(lines[i]));
            for d in md::row_details(&lines, i) {
                words.extend(body_words(&d));
            }
            (i, words)
        })
        .collect();
    let mut held: HashMap<&str, usize> = HashMap::new();
    for w in rows.iter().flat_map(|(_, words)| words) {
        *held.entry(w).or_default() += 1;
    }
    let total = rows.len() as f64 + 1.0;
    let weight = |w: &str| (total / (held.get(w).copied().unwrap_or(0) as f64 + 1.0)).ln();
    let titled: HashMap<&str, usize> = similar(content, text, usize::MAX)
        .into_iter()
        .map(|(pct, l)| (l, pct))
        .collect();
    let want = body_words(text);
    let mut hits: Vec<(usize, &str)> = rows
        .iter()
        .filter_map(|(i, have)| {
            let line = lines[*i];
            let whole = Some(alike(&want, have, weight)).filter(|p| *p >= ALIKE_MIN);
            let pct = whole.max(titled.get(line).copied())?;
            (!sibling(&lines, *i, text) && !waits_on(text, line)).then_some((pct, line))
        })
        .collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.truncate(top);
    hits
}
