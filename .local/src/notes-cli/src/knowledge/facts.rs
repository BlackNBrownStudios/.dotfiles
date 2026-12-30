//! what an update drops: the facts on the old page that no page of the batch takes over

use super::*;

/// An update that drops this many facts, and more than [`MAX_LOST_PCT`] of the page's, is refused.
/// measured: over the vault's 769 page updates of 2026-11-20 to 2026-12-23, 575 dropped no fact
/// and 18 are refused, among them every rewrite known to have cut a page's claims.
// mechanism: a data-loss line set by that measurement, not an operator choice
const MIN_LOST: usize = 10;
// limit(fact): over it an update cut claims, by that measurement; it says so and passes
const MAX_LOST_PCT: usize = 10;
/// A shorter page that also drops over [`MAX_LOST_PCT`] of its facts, or has too few to judge by,
/// is refused under this share of its bytes, however few facts went.
// mechanism: the byte half of the same data-loss line, not an operator choice
const MIN_KEEP_PCT: usize = 60;
/// How many dropped facts a message names, and how much of each: the log is never edited, so a
/// long value (a pasted key) is cut in it.
// mechanism: a message's length, not an operator choice
const NAMED: usize = 12;
// mechanism: a message's length, not an operator choice
const NAMED_CHARS: usize = 24;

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
    /// The quote, when it is on the old page and has a why.
    fn said<'a>(&'a self, old: &str) -> Option<&'a str> {
        let text = self.text.trim();
        (!text.is_empty() && !self.why.trim().is_empty() && old.contains(text)).then_some(text)
    }

    /// Its line in the day's log: where the text was on the old page, and why it went. The text
    /// is not copied, so a secret taken off a page does not land in the log.
    fn log_line(&self, old: &str) -> Option<String> {
        let text = self.said(old)?;
        let from = old[..old.find(text)?].matches('\n').count() + 1;
        let to = from + text.matches('\n').count();
        let why = self.why.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(if from == to {
            format!("  - dropped old line {from}: {why}")
        } else {
            format!("  - dropped old lines {from}-{to}: {why}")
        })
    }
}

/// The log lines of what an update to `file`, not written yet, removes on purpose.
pub(super) fn log_lines(op: &Op, file: &Path) -> Vec<String> {
    let old = fs::read_to_string(file).unwrap_or_default();
    op.dropped.iter().filter_map(|d| d.log_line(&old)).collect()
}

/// The lines that can hold a fact, each with whether it is in a code fence: no front matter, no
/// `## Sources` section, no generated repo doc link (`knowledge_hubs.rs` writes those).
fn lines(content: &str) -> Vec<(&str, bool)> {
    let text = content
        .strip_prefix("---\n")
        .and_then(|r| r.split_once("\n---"))
        .map_or(content, |(_, b)| b);
    let (mut out, mut fence, mut sources) = (Vec::new(), false, false);
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") {
            fence = !fence;
            continue;
        }
        if !fence && line.starts_with("## ") {
            sources = line == "## Sources";
        }
        if !sources && !line.starts_with("- [[.repos/") {
            out.push((line, fence));
        }
    }
    out
}

/// The checkable facts of a page: lines of a code fence, code spans, `#123` refs, and words with
/// a digit or all in capitals (numbers with their unit, versions, names, variables). Rewording
/// keeps them, so one that is gone is a claim that is gone.
fn facts(content: &str) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    for (line, fenced) in lines(content) {
        if fenced {
            out.insert(line);
            continue;
        }
        // Odd pieces of a split on backticks are inside a span; an unclosed one is no span.
        let parts: Vec<&str> = line.split('`').collect();
        for (i, span) in parts.iter().enumerate() {
            if i % 2 == 1 && i + 1 < parts.len() {
                out.insert(span.trim());
            }
        }
        let word = |c: char| c.is_alphanumeric() || matches!(c, '#' | '.' | ',' | '%' | '_' | '-');
        for w in line.split(|c: char| !word(c)) {
            let w = w.trim_matches(|c| matches!(c, '.' | ',' | '-' | '_'));
            let digit = w.contains(|c: char| c.is_ascii_digit());
            let name = w.chars().all(|c| c.is_ascii_uppercase() || c == '_');
            if digit || name {
                out.insert(w);
            }
        }
    }
    out.retain(|f| f.len() >= 3);
    out
}

/// Whether `line` states `fact` as a whole word: `300` is not in `3000`, nor `flag-1` in
/// `flag-1-old`.
fn states(line: &str, fact: &str) -> bool {
    let alnum = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    // The word goes on past `edge` when the next char is a word char, or joins one on.
    let goes_on = |edge: Option<char>, mut rest: Box<dyn Iterator<Item = char> + '_>| {
        let next = rest.next();
        alnum(edge)
            && (alnum(next)
                || matches!(next, Some('_' | '#'))
                || (matches!(next, Some('.' | ',' | '-')) && alnum(rest.next())))
    };
    line.match_indices(fact).any(|(i, _)| {
        !goes_on(fact.chars().next(), Box::new(line[..i].chars().rev()))
            && !goes_on(
                fact.chars().next_back(),
                Box::new(line[i + fact.len()..].chars()),
            )
    })
}

/// Whether a page states `fact`.
fn holds(content: &str, fact: &str) -> bool {
    lines(content).iter().any(|(l, _)| states(l, fact))
}

/// A page the batch will write: its text now (empty for a new page) and after.
struct Page {
    path: String,
    old: String,
    new: String,
}

/// The facts of `page` that its new text does not hold and no other page of the batch gains. A
/// page that already held one says it about its own topic, so it is no new home.
fn lost<'a>(page: &'a Page, pages: &[Page]) -> Vec<&'a str> {
    let gains = |p: &Page, f: &str| p.path != page.path && holds(&p.new, f) && !holds(&p.old, f);
    facts(&page.old)
        .into_iter()
        .filter(|f| !holds(&page.new, f) && !pages.iter().any(|p| gains(p, f)))
        .collect()
}

fn named(facts: &[&str]) -> String {
    let cut = |f: &str| match f.char_indices().nth(NAMED_CHARS) {
        Some((i, _)) => format!("`{}...`", &f[..i]),
        None => format!("`{f}`"),
    };
    let first: Vec<String> = facts.iter().take(NAMED).map(|f| cut(f)).collect();
    let mut s = first.join(", ");
    if facts.len() > NAMED {
        s.push_str(&format!(" and {} more", facts.len() - NAMED));
    }
    s
}

/// Check an update against the page it replaces. Err = it drops too much with no `dropped` line
/// saying why. Ok = a warning naming the few facts it drops unsaid, if any.
fn check_loss(page: &Page, pages: &[Page], dropped: &[Dropped]) -> Result<Option<String>, String> {
    let said: Vec<&str> = dropped.iter().filter_map(|d| d.said(&page.old)).collect();
    let total = facts(&page.old).len();
    let gone: Vec<&str> = lost(page, pages)
        .into_iter()
        .filter(|f| !said.iter().any(|t| t.lines().any(|l| states(l, f))))
        .collect();
    let many = gone.len() * 100 > total * MAX_LOST_PCT;
    let (was, now) = (page.old.len(), page.new.len());
    let kept = now + said.iter().map(|t| t.len()).sum::<usize>();
    if (many || total < MIN_LOST) && kept * 100 < was * MIN_KEEP_PCT {
        return Err(format!(
            "shrinks the article from {was} to {now} bytes with no `dropped` line for what went"
        ));
    }
    if gone.is_empty() {
        return Ok(None);
    }
    let what = format!(
        "drops {} of {total} facts unsaid: {}",
        gone.len(),
        named(&gone)
    );
    if many && gone.len() >= MIN_LOST {
        return Err(what);
    }
    Ok(Some(what))
}

/// Turn every accepted update that drops facts unsaid into a refusal, and return the warnings of
/// the rest. Only pages the batch will write count as a fact's new home, so a refusal here is
/// checked again: a page that moved its facts to a refused one has lost them too.
pub(super) fn refuse_losses(checked: &mut [(&Op, Result<PathBuf, String>)]) -> Vec<String> {
    for (op, verdict) in checked.iter_mut().filter(|(op, _)| op.op == "update") {
        if let Some(e) = verdict.as_ref().ok().and_then(|f| fs::read(f).err()) {
            *verdict = Err(format!("cannot read `{}`: {e}", op.path));
        }
    }
    loop {
        let pages: Vec<Page> = checked
            .iter()
            .filter_map(|(op, v)| {
                Some(Page {
                    path: op.path.clone(),
                    old: fs::read_to_string(v.as_ref().ok()?).unwrap_or_default(),
                    new: op.content.clone(),
                })
            })
            .collect();
        let mut warnings = Vec::new();
        let mut refused = false;
        for (op, verdict) in checked.iter_mut().filter(|(op, _)| op.op == "update") {
            let Some(page) = pages.iter().find(|p| verdict.is_ok() && p.path == op.path) else {
                continue;
            };
            match check_loss(page, &pages, &op.dropped) {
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
