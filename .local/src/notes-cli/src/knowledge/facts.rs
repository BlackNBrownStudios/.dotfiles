//! what an update drops: the facts on the old page that no page of the batch still holds

use super::*;

/// An update that drops this many facts, and more than [`MAX_LOST_PCT`] of the page's, is refused.
/// measured: over the 382 updates of 2026-11-20 to 2026-12-23, 337 dropped no fact and 10 crossed
/// both lines, among them every rewrite that had cut a page by a fifth or more of its facts.
const MIN_LOST: usize = 10;
const MAX_LOST_PCT: usize = 10;
/// A page with fewer facts than [`MIN_LOST`] is prose, so its size is what an update may not gut:
/// it keeps at least this share of its bytes.
const MIN_KEEP_PCT: usize = 60;
/// How many dropped facts a message names.
const NAMED: usize = 12;

/// A line an update removes on purpose, and why (retired, wrong, moved to a page named here).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Dropped {
    /// the old page's own text, verbatim
    #[serde(default, deserialize_with = "null_default")]
    pub text: String,
    #[serde(default, deserialize_with = "null_default")]
    pub why: String,
}

impl Dropped {
    /// Its line in the day's log, on one line, so quoted page text never reads as a log entry.
    pub fn log_line(&self) -> String {
        let one = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        format!("  - dropped: {} ({})", one(&self.text), one(&self.why))
    }
}

/// The page without its front matter and its `## Sources` list.
fn body(content: &str) -> &str {
    let text = content
        .strip_prefix("---\n")
        .and_then(|r| r.split_once("\n---"))
        .map_or(content, |(_, b)| b);
    text.split("\n## Sources").next().unwrap_or(text)
}

/// The checkable facts of a page: code spans, `#123` refs, numbers with their unit, and
/// all-capital names. Rewording keeps them, so one that is gone is a claim that is gone.
fn facts(content: &str) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    for line in body(content).lines() {
        // Odd pieces of a split on backticks are inside a span; an unclosed one is no span.
        let parts: Vec<&str> = line.split('`').collect();
        for (i, span) in parts.iter().enumerate() {
            let span = span.trim();
            if i % 2 == 1 && i + 1 < parts.len() && (3..=60).contains(&span.len()) {
                out.insert(span);
            }
        }
        let word = |c: char| c.is_alphanumeric() || matches!(c, '#' | '.' | ',' | '%' | '_' | '-');
        for w in line.split(|c: char| !word(c)) {
            let w = w.trim_matches(|c| matches!(c, '.' | ',' | '-' | '_'));
            let digits = w.strip_prefix('#').unwrap_or(w);
            let number = digits.starts_with(|c: char| c.is_ascii_digit());
            let name = w.chars().all(|c| c.is_ascii_uppercase());
            if w.len() >= 3 && (number || name) {
                out.insert(w);
            }
        }
    }
    out
}

/// The facts of `old` that are in none of `pages`, the batch's new contents, so a fact moved to
/// another page of the batch is kept.
fn lost<'a>(old: &'a str, pages: &[&str]) -> Vec<&'a str> {
    facts(old)
        .into_iter()
        .filter(|f| !pages.iter().any(|p| body(p).contains(f)))
        .collect()
}

fn named(facts: &[&str]) -> String {
    let mut s = facts
        .iter()
        .take(NAMED)
        .map(|f| format!("`{f}`"))
        .collect::<Vec<_>>()
        .join(", ");
    if facts.len() > NAMED {
        s.push_str(&format!(" and {} more", facts.len() - NAMED));
    }
    s
}

/// Check an update against the page it replaces. Err = it drops too much with no `dropped` line
/// saying why. Ok = a warning naming the few facts it drops unsaid, if any.
fn check_loss(
    old: &str,
    new: &str,
    pages: &[&str],
    dropped: &[Dropped],
) -> Result<Option<String>, String> {
    let said: Vec<&str> = dropped
        .iter()
        .filter(|d| !d.why.trim().is_empty())
        .map(|d| d.text.trim())
        .filter(|t| !t.is_empty() && old.contains(t))
        .collect();
    let total = facts(old).len();
    if total < MIN_LOST {
        let kept = new.len() + said.iter().map(|t| t.len()).sum::<usize>();
        if kept * 100 < old.len() * MIN_KEEP_PCT {
            return Err(format!(
                "shrinks the article from {} to {} bytes with no `dropped` line for what went",
                old.len(),
                new.len()
            ));
        }
    }
    let gone: Vec<&str> = lost(old, pages)
        .into_iter()
        .filter(|f| !said.iter().any(|t| t.contains(f)))
        .collect();
    if gone.is_empty() {
        return Ok(None);
    }
    let what = format!(
        "drops {} of {total} facts unsaid: {}",
        gone.len(),
        named(&gone)
    );
    if gone.len() >= MIN_LOST && gone.len() * 100 > total * MAX_LOST_PCT {
        return Err(what);
    }
    Ok(Some(what))
}

/// Turn every accepted update that drops facts unsaid into a refusal, and return the warnings of
/// the rest. Only pages the batch will write count as a fact's new home, so a refusal here is
/// checked again: a page that moved its facts to a refused one has lost them too.
pub(super) fn refuse_losses(checked: &mut [(&Op, Result<PathBuf, String>)]) -> Vec<String> {
    loop {
        let pages: Vec<&str> = checked
            .iter()
            .filter(|(_, v)| v.is_ok())
            .map(|(op, _)| op.content.as_str())
            .collect();
        let mut warnings = Vec::new();
        let mut refused = false;
        for (op, verdict) in checked.iter_mut().filter(|(op, _)| op.op == "update") {
            let Ok(file) = verdict else { continue };
            let loss = fs::read_to_string(&file)
                .map_err(|e| format!("cannot read the page: {e}"))
                .and_then(|old| check_loss(&old, &op.content, &pages, &op.dropped));
            match loss {
                Ok(w) => warnings.extend(w.map(|w| format!("`{}`: {w}", op.path))),
                Err(why) => {
                    *verdict = Err(why);
                    refused = true;
                }
            }
        }
        if !refused {
            return warnings;
        }
    }
}
