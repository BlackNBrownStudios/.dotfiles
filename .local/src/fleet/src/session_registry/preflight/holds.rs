//! The fleet holds (agent-hold) that bind this session, first in turn 1 because they say what not
//! to start: the coordinator's messages reach only sessions already running. Read off the hold
//! files, so a missing agent-hold cannot hide one. A load hold binds every session; a hold whose
//! resource or reason names this project, its repo or its lab projects binds; so does a resource
//! hold naming no registered project (a workflow pause like dispatch). A hold naming another
//! registered project, and a claim, are one count line. Holds carry no project field, so the name
//! match is the scope.

use super::Ctx;
use fleet_base::json::Value;

/// The holds block with its trailing blank line, or nothing when the hold store is empty.
pub(super) fn block(c: &Ctx) -> String {
    let Ok(rd) = std::fs::read_dir(&c.holds) else {
        return String::new();
    };
    // A dotfile (agent-hold's `.lock`) is the store's own bookkeeping, never a hold.
    let mut files: Vec<_> = rd
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .collect();
    if files.is_empty() {
        return String::new();
    }
    files.sort();
    let (ours, all) = names(c);
    let (mut shown, mut other) = (Vec::new(), 0);
    for f in files.iter().filter(|f| f.is_file()) {
        let text = std::fs::read_to_string(f).unwrap_or_default();
        let res = f.file_name().unwrap_or_default().to_string_lossy();
        let Some(h) = Hold::read(&text, &res, c.now) else {
            continue;
        };
        if h.binds(&ours, &all) {
            shown.push(h.line(c));
        } else {
            other += 1;
        }
    }
    let mut out = String::new();
    if !shown.is_empty() {
        out.push_str(if fleet_base::var("CLAUDE_CODE_SESSION_ATTENDED") == "1" && c.item.is_empty() {
            // The human opened this session and works on their own word; dispatch's gate, which a
            // hold's grants narrow, is the one that stops work.
            "Active holds (a warning: the human opened this session; if the work asked is what a hold stops, ask before starting it):\n"
        } else {
            "STOP: Active holds - do not start work on these until released (GO):\n"
        });
        for l in shown {
            out.push_str(&l);
            out.push('\n');
        }
    }
    if other > 0 {
        out.push_str(&format!("  +{other} hold(s) for other projects or claims - `agent-hold list`; how to honor one: the fleet-comms skill\n"));
    }
    out.push('\n');
    out
}

/// This session's names (project, repo, lab projects) and every registered one.
fn names(c: &Ctx) -> (Vec<String>, Vec<String>) {
    let mut ours = vec![c.project.clone()];
    if !c.parent.is_empty() {
        ours.push(c.parent.clone());
    }
    let mut all = Vec::new();
    if let Some(r) = &c.reg {
        ours.extend(r.lab_names(&c.project));
        all.extend(r.trackers().map(|(k, _)| k.to_string()));
        all.extend(r.path_projects());
    }
    (ours, all)
}

struct Hold {
    res: String,
    kind: String,
    reason: String,
    since: String,
    granted: String,
    by: String,
    now: i64,
}

impl Hold {
    /// The hold, or None once past its `until` (or one no date reads), as agent-hold's expired reads it.
    fn read(text: &str, res: &str, now: i64) -> Option<Hold> {
        let key = |k: &str| {
            let p = format!("{k}: ");
            text.lines()
                .find_map(|l| l.strip_prefix(&p))
                .unwrap_or("")
                .to_string()
        };
        let until = key("until");
        if !until.is_empty() && fleet_base::clock::epoch_of(&until).is_none_or(|u| u <= now) {
            return None;
        }
        let mut kind = key("kind");
        if kind.is_empty() {
            // agent-hold's default_kind
            kind = if res == "dispatch" {
                "resource"
            } else {
                "load"
            }
            .into();
        }
        Some(Hold {
            res: res.into(),
            kind,
            reason: key("reason"),
            since: key("since"),
            granted: key("granted"),
            by: key("by"),
            now,
        })
    }

    fn binds(&self, ours: &[String], all: &[String]) -> bool {
        let hay = format!("{} {}", self.res, self.reason).to_lowercase();
        let named = |ns: &[String]| {
            ns.iter()
                .filter(|n| n.chars().count() >= 4)
                .any(|n| fleet_base::ere::has_word(&hay, &n.to_lowercase()))
        };
        self.kind == "load" || named(ours) || (self.kind != "claim" && !named(all))
    }

    fn line(&self, c: &Ctx) -> String {
        let granted = if self.granted.is_empty() {
            String::new()
        } else {
            format!(" (granted: {})", self.granted)
        };
        format!(
            "  {} since {}{} by {}: {}{granted}{}",
            self.res,
            self.since,
            self.age(),
            self.by,
            cut_reason(&self.reason),
            setter_live(c, &self.by)
        )
    }

    /// " (held 3h)", " (held 2d)" as [`agent_core::fmt::age`]; nothing for a since no date reads or one
    /// ahead of the clock.
    fn age(&self) -> String {
        match fleet_base::clock::epoch_of(&self.since).map(|s| self.now - s) {
            Some(s) if s >= 0 && !self.since.is_empty() => {
                format!(" (held {})", agent_core::fmt::age(s))
            }
            _ => String::new(),
        }
    }
}

/// A reason over 200 chars, cut at the last sentence end in its first 300 (one at least 40 chars
/// in), else at a word.
fn cut_reason(r: &str) -> String {
    let chars: Vec<char> = r.chars().collect();
    if chars.len() <= 200 {
        return r.into();
    }
    let head: String = chars[..chars.len().min(300)].iter().collect();
    if let Some(i) = head.rfind(". ") {
        if head[..i].chars().count() >= 39 {
            return format!("{}.", &head[..i]);
        }
    }
    let cut: String = chars[..chars.len().min(297)].iter().collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a);
    format!("{cut}...")
}

/// " (setter live: <targets> ...)" when a hold's `by` is a live Claude session on this host: a tmux
/// target (with or without its server), a session id or a label. Rows are read as the open-session
/// count reads them; a stale or missing document says nothing, so a stale row never claims a setter.
fn setter_live(c: &Ctx, by: &str) -> String {
    if by.is_empty() || by == "human" {
        return String::new();
    }
    let Some(doc) = c.fresh_state() else {
        return String::new();
    };
    let gone = gone(&doc);
    let live: Vec<&str> = doc
        .at("sessions")
        .items()
        .iter()
        .filter(|s| {
            let t = s.str_at("target");
            matches!(
                s.get("harness").and_then(Value::as_str),
                None | Some("claude")
            ) && s.at("host").is_null()
                && s.str_at("session_id") != c.sid
                && matches!(s.at("target"), Value::Str(_))
                && !gone.contains(&s.str_at("bucket"))
                && (s.str_at("session_id") == by
                    || t == by
                    || t.split_once('/').map_or(t, |(_, r)| r) == by
                    || s.at("labels")
                        .items()
                        .iter()
                        .any(|l| l.as_str() == Some(by)))
        })
        .map(|s| s.str_at("target"))
        .take(3)
        .collect();
    if live.is_empty() {
        return String::new();
    }
    format!(
        " (setter live: {} - message it with SendMessage; ListAgents shows its name)",
        live.join(", ")
    )
}

/// The buckets a row is gone in: the document's finished vocabulary, and PARKED.
pub(super) fn gone(doc: &Value) -> Vec<&str> {
    let mut g: Vec<&str> = doc
        .dig(&["vocab", "finished"])
        .items()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    g.push("PARKED");
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_reason_is_cut_at_a_sentence_end_else_at_a_word() {
        let s = format!("{}. {}", "a".repeat(60), "b ".repeat(200));
        assert_eq!(cut_reason(&s), format!("{}.", "a".repeat(60)));
        let w = "word ".repeat(80);
        let got = cut_reason(&w);
        assert!(got.ends_with("word..."), "{got}");
        assert!(got.chars().count() <= 300);
        assert_eq!(cut_reason("short"), "short");
        // 201 to 296 chars with no sentence end: cut at its last word, never past its end.
        let mid = "word ".repeat(50);
        assert_eq!(
            cut_reason(mid.trim_end()),
            format!("{}...", "word ".repeat(49).trim_end())
        );
    }
}
