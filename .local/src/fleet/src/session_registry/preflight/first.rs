//! The first prompt's lessons, plans and hub pages. SessionStart sees only the cwd, branch and
//! queue title, so a hand session on main got lessons matched to none of its work; the first
//! prompt says what the work is. On the first UserPromptSubmit of a session only: the top 3 of
//! `lessons pick --matched` less the lines turn 1 carried, logged as delivered. State lives per
//! session under `$XDG_RUNTIME_DIR/lessons-shown` (tmpfs): `<sid>` holds turn 1's lessons until
//! this reads it, `<sid>.done` marks the first prompt seen, so a resume or compaction after it
//! records nothing, and `<sid>.retry` marks that a dispatched session's item lookup missed once.

use std::path::Path;
use std::process::Command;

use super::{answer, out_of, sections, valid_sid, Ctx, BUDGET, RESERVE};

pub(super) fn run(c: &Ctx) -> Option<String> {
    let shown = Ctx::runtime("lessons-shown")?;
    let sid = c.payload.str_at("session_id");
    if !valid_sid(sid) || shown.join(format!("{sid}.done")).exists() {
        return None;
    }
    // The ranker reads the first 12 distinct words, so 2000 chars is plenty and keeps a pasted log
    // under the argument limit. Under three words ("continue", "hi") says nothing about the work.
    let prompt: String = c.payload.str_at("prompt").chars().take(2000).collect();
    if prompt.split_whitespace().count() < 3 {
        return None;
    }
    std::fs::create_dir_all(&shown).ok()?;
    std::fs::write(shown.join(format!("{sid}.done")), "").ok()?;
    let turn1 = shown.join(sid);
    let out = pick(c, &shown, sid, &prompt);
    if out.is_some() {
        let _ = std::fs::remove_file(&turn1);
    }
    out.flatten()
}

/// The context to add; `None` when a missed item lookup leaves the prompt unspent (turn 1's
/// lessons kept for the next one).
fn pick(c: &Ctx, shown: &Path, sid: &str, prompt: &str) -> Option<Option<String>> {
    let file = c.lessons_file(&c.project);
    // A dispatched session matches its item's title, as SessionStart does: its first prompt is the
    // brief, whose first words are boilerplate (lessons by chance, 2026-12-17, ar-10246).
    let (mut query, mut on) = (prompt.to_string(), "the first prompt");
    if !c.item.is_empty() {
        if let Ok(it) = sections::item(&c.item) {
            on = "its queue item's title";
            query = it.map(|i| sections::item_title(&i)).unwrap_or_default();
            if query.is_empty() {
                // A busy queue lock leaves this prompt unspent, once; an item that never resolves
                // then gets no lessons, not the brief's.
                let retry = shown.join(format!("{sid}.retry"));
                if retry.exists() {
                    return Some(None);
                }
                // lossy: a missing marker only spends the retry again on the next prompt
                let _ = std::fs::write(retry, "");
                let _ = std::fs::remove_file(shown.join(format!("{sid}.done")));
                return None;
            }
        }
    }
    let raw = out_of(
        Command::new("lessons")
            .args(["pick", "-n", "3", "--matched"])
            .arg(&file)
            .arg(&query),
    );
    let seen = std::fs::read_to_string(shown.join(sid)).unwrap_or_default();
    let seen: Vec<&str> = seen.lines().collect();
    let body: Vec<&str> = raw.lines().skip(1).filter(|l| !seen.contains(l)).collect();
    let mut text = String::new();
    if !body.is_empty() {
        // `lessons log` counts the lines after the header, so it says how many are left.
        text = format!(
            "## Lessons for this work ({} matched on {on})\n{}",
            body.len(),
            body.join("\n")
        );
        super::log_lessons(&c.project, &file, &text);
    }
    join(&mut text, &plans(c, prompt));
    let hint = hub_pages(c, &query);
    if !hint.is_empty() && text.len() + hint.len() + 1 + RESERVE <= BUDGET {
        join(&mut text, &hint);
    } else if !hint.is_empty() {
        eprintln!("session-preflight: the first prompt's lessons and plans leave no room in the {BUDGET} B budget, so no hub page is named");
    }
    Some((!text.is_empty()).then(|| answer("UserPromptSubmit", &text)))
}

fn join(text: &mut String, more: &str) {
    if !more.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(more);
    }
}

/// The recent plans whose titles match the prompt, from any project: a status question is
/// answered from the plans that did the work (2026-11-28). Not for a dispatched session, whose
/// brief names its own plan (three unrelated plans per brief, 2026-12-17, ar-10201).
fn plans(c: &Ctx, prompt: &str) -> String {
    if !c.item.is_empty() {
        return String::new();
    }
    let p = out_of(
        Command::new("sessions").args(["plans", "--brief", "--days", "14", "-n", "3", prompt]),
    );
    let p = p.trim_end();
    if p.is_empty() {
        return String::new();
    }
    format!("## Plans whose titles match the first prompt (a question about past work: run `sessions plans <topic>` and read the Phases and Results first)\n{p}")
}

/// The knowledge-hint.conf tuning; None, said on stderr, when a key lacks a number.
struct Hint {
    min: f64,
    words: usize,
    max: usize,
    chars: usize,
    secs: String,
}

impl Hint {
    fn read(conf: &Path) -> Option<Hint> {
        let text = std::fs::read_to_string(conf).ok()?;
        let key = |k: &str| {
            text.lines()
                .filter_map(|l| l.split_once('='))
                .filter(|(a, _)| *a == k)
                .map(|(_, v)| v)
                .next_back()
                .unwrap_or("")
        };
        let decimal = |v: &str| {
            let (a, b) = v.split_once('.').unwrap_or((v, "0"));
            !a.is_empty()
                && !b.is_empty()
                && (a.to_string() + b).bytes().all(|c| c.is_ascii_digit())
        };
        let count = |v: &str| {
            v.parse::<usize>()
                .ok()
                .filter(|_| v.bytes().all(|c| c.is_ascii_digit()))
        };
        let (min, secs) = (key("MIN_SCORE"), key("TIMEOUT_S"));
        let got = (decimal(min) && decimal(secs))
            .then_some(())
            .and_then(|()| {
                Some(Hint {
                    min: min.parse().ok()?,
                    words: count(key("QUERY_WORDS"))?,
                    max: count(key("MAX_PAGES"))?,
                    chars: count(key("SUMMARY_CHARS"))?,
                    secs: secs.into(),
                })
            });
        if got.is_none() {
            eprintln!(
                "session-preflight: {} lacks a number for one of its keys, so no hub page is named",
                conf.display()
            );
        }
        got
    }

    /// `kblab knowledge <args>` under the timeout; its stdout, or the exit when it failed.
    fn kblab(&self, args: &[&str]) -> Result<String, i32> {
        match fleet_base::code_and_out(
            Command::new("timeout")
                .arg(&self.secs)
                .arg("kblab")
                .arg("knowledge")
                .args(args),
        ) {
            (0, out) => Ok(out),
            (rc, _) => Err(rc),
        }
    }
}

/// One "Hub page for this work:" line per compiled knowledge page (`kblab knowledge`) the query's
/// first words score above the bar, so a session learns one exists (3 of 1,522 sessions opened one
/// in a week). Only core/ pages and the project's own count. Tuning: knowledge-hint.conf beside the
/// shared hooks; without it, no hint. A failed or slow kblab call names nothing and says so.
fn hub_pages(c: &Ctx, query: &str) -> String {
    let conf = fleet_base::env_set("KNOWLEDGE_HINT_CONF")
        .map_or_else(|| c.hooks.join("knowledge-hint.conf"), Into::into);
    if !conf.is_file() {
        return String::new();
    }
    let Some(h) = Hint::read(&conf) else {
        return String::new();
    };
    let mut q: Vec<&str> = Vec::new();
    for w in query.split_whitespace() {
        if q.len() < h.words && !q.contains(&w) {
            q.push(w);
        }
    }
    if q.is_empty() {
        return String::new();
    }
    let own = format!("projects/{}/", c.project);
    let found = h.kblab(&["search", "--json", "-n", "20", "--", &q.join(" ")]);
    let rows = match found.as_deref().map(fleet_base::json::parse) {
        Ok(Some(v)) => v,
        Ok(None) | Err(127) => return String::new(),
        Err(rc) => {
            eprintln!("session-preflight: kblab knowledge search failed or took over {} s (exit {rc}), so no hub page is named", h.secs);
            return String::new();
        }
    };
    let mut names: Vec<&str> = Vec::new();
    for r in rows.items() {
        let n = r.str_at("name");
        if r.at("score").as_f64().is_some_and(|s| s > h.min)
            && (n.starts_with("core/") || n.starts_with(&own))
            && !names.contains(&n)
        {
            names.push(n);
        }
    }
    let lines: Vec<String> = names
        .into_iter()
        .take(h.max)
        .map(|n| page_line(&h, n))
        .collect();
    lines.join("\n")
}

/// A page's line, its summary cut at the last word end before the limit.
fn page_line(h: &Hint, name: &str) -> String {
    let dir = name.rsplit_once('/').map_or(name, |(d, _)| d);
    let summary = h
        .kblab(&["list", dir, "--json"])
        .ok()
        .and_then(|o| fleet_base::json::parse(&o))
        .map(|l| {
            l.items()
                .iter()
                .find(|p| p.str_at("name") == name)
                .map(|p| {
                    p.str_at("summary")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default()
        });
    let summary = summary.unwrap_or_else(|| {
        eprintln!("session-preflight: kblab knowledge list {dir} failed or took over {} s, so {name} is named without its summary", h.secs);
        String::new()
    });
    let summary = cut(&summary, h.chars);
    let tail = if summary.is_empty() {
        String::new()
    } else {
        format!(": {summary}")
    };
    format!("Hub page for this work: `kblab knowledge show {name}`{tail}")
}

/// `s` past `n` chars cut at the last word end within them (a cut on a word end keeps it), then "...".
fn cut(s: &str, n: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= n {
        return s.into();
    }
    let mut c: String = chars[..n].iter().collect();
    if chars[n] != ' ' {
        if let Some(i) = c.rfind(' ') {
            c.truncate(i);
        }
    }
    format!("{}...", c.strip_suffix(' ').unwrap_or(&c))
}

#[cfg(test)]
mod tests {
    use super::cut;

    #[test]
    fn a_summary_is_cut_at_a_word_end() {
        assert_eq!(cut("alpha beta gamma", 8), "alpha...");
        assert_eq!(cut("alpha beta gamma", 10), "alpha beta...");
        assert_eq!(cut("alphabetagamma", 5), "alpha...");
        assert_eq!(cut("short", 10), "short");
    }
}
