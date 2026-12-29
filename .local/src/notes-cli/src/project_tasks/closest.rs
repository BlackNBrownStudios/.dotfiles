//! The open rows an inbox line is shown as its dup candidates (`notes ptask <p> similar`).
//!
//! A session's follow-up is a paragraph; the row triage files for it is a title of about eight
//! words, with the paragraph kept under it. Scored title against title ([`share`]), a paragraph
//! never reaches [`MIN_SIMILAR`] of the row it repeats, so triage was shown no candidate for 288 of
//! the 313 follow-ups it filed on 2026-12-20 to 12-22 and filed one fault up to seven times
//! (ar-11563). So a row's own lines are read too, and a word counts by how few rows hold it. The
//! floor is the same [`MIN_SIMILAR`]: of 40 follow-ups of those days whose twin was open when they
//! were filed it lists the twin for 36 (2 by title alone), and the median line is shown 1 row.

use super::*;
use std::collections::{BTreeSet, HashMap};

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
/// percent: the higher of its title [`share`] (so every row with an id that [`similar`] lists is
/// listed, and with it every [`near_twin`] the writer would refuse) and how [`alike`] the line is to
/// the row's title or to one line under it (`was:`, `goal:`, `check:`), whichever is closest. Each is
/// scored on its own, so a row is as easy to find however long its brief grows. A word weighs by how
/// rare it is among the rows, and never nothing: a board of one row still finds it. A line with no
/// id is no candidate, so what waits in the Inbox takes no place. No [`sibling`] of the line's own
/// `#from/` item is listed, nor a row it [`waits_on`].
pub(super) fn closest<'a>(content: &'a str, text: &str, top: usize) -> Vec<(usize, &'a str)> {
    closest_where(content, text, top, MIN_SIMILAR, |_, _| true)
}

/// [`closest`] over only the rows `keep` takes (given the sheet's lines and the row's index), at
/// or above `floor`. A word still weighs by how rare it is among all the rows, so a row scores the
/// same however few `keep` takes.
pub(super) fn closest_where<'a>(
    content: &'a str,
    text: &str,
    top: usize,
    floor: usize,
    keep: impl Fn(&[&str], usize) -> bool,
) -> Vec<(usize, &'a str)> {
    let lines: Vec<&str> = content.lines().collect();
    let rows: Vec<(usize, &str, Vec<Words>)> = crate::sheet::identity_rows(content)
        .into_iter()
        .filter(|(_, l)| md::row_id(l).is_some())
        .map(|(n, l)| {
            let under = md::row_details(&lines, n - 1);
            let parts = std::iter::once(md::task_text(l)).chain(under);
            (n - 1, l, parts.map(|p| body_words(&p)).collect())
        })
        .collect();
    let mut held: HashMap<&str, usize> = HashMap::new();
    for (_, _, parts) in &rows {
        for w in parts.iter().flatten().collect::<BTreeSet<_>>() {
            *held.entry(w).or_default() += 1;
        }
    }
    let total = rows.len() as f64 + 1.0;
    let weight = |w: &str| (1.0 + total / (held.get(w).copied().unwrap_or(0) as f64 + 1.0)).ln();
    let titled: HashMap<&str, usize> = similar(content, text, usize::MAX)
        .into_iter()
        .map(|(pct, l)| (l, pct))
        .collect();
    let want = body_words(text);
    let mut hits: Vec<(usize, &str)> = rows
        .iter()
        .filter(|(i, _, _)| keep(&lines[..], *i))
        .filter_map(|(i, line, parts)| {
            let part = parts.iter().map(|p| alike(&want, p, weight)).max();
            let pct = part.max(titled.get(line).copied())?;
            (pct >= floor && !sibling(&lines, *i, text) && !waits_on(text, line))
                .then_some((pct, *line))
        })
        .collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.truncate(top);
    hits
}
