//! The PRs a plan says its approval is the merge yes for (its `merges:` line), and how that yes is recorded: where each
//! PR was as the plan went to the human (`show`, PreToolUse), copied to the plan's line in the ledger once they approve
//! it (`shown`, PostToolUse). What the PR became while the plan waited on them is not what they said yes to.
//! ask/earlier.rs reads the line, and takes it only with the session's own record that they approved that plan.

use super::{fence, records};
use crate::forge_pr::heads::at_heads;
use fleet_base::json::{self, Value};
use std::path::PathBuf;

/// The approved-plan ledger.
pub fn ledger() -> PathBuf {
    crate::env_set("PLAN_LEDGER").map_or_else(
        || agent_core::store::path("plans").join("approved.jsonl"),
        PathBuf::from,
    )
}

/// What a plan's `merges:` lines say (planning.md, Merges:).
#[derive(Debug, Default, PartialEq)]
pub struct Merges {
    /// Each PR they name, `<owner>/<repo>#<N>`, once.
    pub prs: Vec<String>,
    /// Their words that are no such PR.
    pub odd: Vec<String>,
}

/// The `merges:` lines of a plan outside code fences, None when it has none. `none` names no PR.
pub fn merges(text: &str) -> Option<Merges> {
    let (mut f, mut out) = (false, None);
    for l in records(text) {
        if fence(l) {
            f = !f;
        } else if let Some(r) = l.strip_prefix("merges:").filter(|_| !f) {
            let m: &mut Merges = out.get_or_insert_default();
            for w in r.split([' ', '\t', ',', '`']).filter(|w| !w.is_empty()) {
                let to = if agent_core::md::is_pr_ref(w) {
                    &mut m.prs
                } else {
                    &mut m.odd
                };
                if w != "none" && !to.iter().any(|h| h == w) {
                    to.push(w.to_string());
                }
            }
        }
    }
    out
}

/// The session and the call a hook's input is for.
fn call_of(hook: &Value) -> (&str, &str) {
    let s = |k: &str| hook.at(k).as_str().unwrap_or("");
    (s("session_id"), s("tool_use_id"))
}

/// Keep where each PR the plan names is, as the plan goes to the human: HOOK is the PreToolUse input of its
/// ExitPlanMode. Nothing for a plan that names none. What cannot be written is no yes, so the merge gate asks.
pub fn show(hook: &Value, project: &str) {
    let text = hook.at("tool_input").at("plan").as_str().unwrap_or("");
    let prs = merges(text).unwrap_or_default().prs;
    if !prs.is_empty() {
        kept_dir().keep(hook, at_heads(&prs, project));
    }
}

/// The ledger's `merges` and `call` for an approval: what `show` kept for this very call, HOOK its PostToolUse input. No
/// PR is a field too: a plan approved again without one names it no more.
pub fn shown(hook: &Value) -> [(&'static str, Value); 2] {
    kept_dir().take(hook)
}

/// Where each session's last shown plan that names a PR is kept until they answer it.
struct Kept(PathBuf);

fn kept_dir() -> Kept {
    Kept(agent_core::store::path("plans").join(".shown"))
}

impl Kept {
    /// The session's file, none for an id that is no file name.
    fn file(&self, sid: &str) -> Option<PathBuf> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        (!sid.is_empty() && sid.chars().all(plain)).then(|| self.0.join(format!("{sid}.json")))
    }

    fn keep(&self, hook: &Value, at: Vec<String>) {
        let (sid, call) = call_of(hook);
        let Some(file) = self.file(sid) else { return };
        let kept = Value::obj(vec![
            ("call", Value::Str(call.into())),
            (
                "merges",
                Value::Arr(at.into_iter().map(Value::Str).collect()),
            ),
        ]);
        let _ = std::fs::create_dir_all(&self.0);
        agent_core::files::report_write(&file, std::fs::write(&file, kept.to_json()));
    }

    fn take(&self, hook: &Value) -> [(&'static str, Value); 2] {
        let (sid, call) = call_of(hook);
        let kept = self.file(sid).and_then(|f| {
            let text = std::fs::read_to_string(&f).ok()?;
            let _ = std::fs::remove_file(&f);
            json::parse(&text)
        });
        let merges = kept
            .filter(|k| !call.is_empty() && k.at("call").as_str() == Some(call))
            .map_or(Value::Arr(vec![]), |k| k.at("merges").clone());
        [("merges", merges), ("call", Value::Str(call.into()))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merges_line_gives_each_pr_once_and_the_words_that_are_none() {
        let t = "```\nmerges: o/r#1\n```\nmerges: o/r#7, `k/.i#8` o/r#7\n  merges: o/r#2\nmerges: none\nmerges: r#9 #3 o/r#4x\n";
        let m = merges(t).unwrap();
        assert_eq!(m.prs, ["o/r#7", "k/.i#8"]);
        assert_eq!(m.odd, ["r#9", "#3", "o/r#4x"]);
        assert_eq!(merges("merges: none\n"), Some(Merges::default()));
        assert_eq!(merges("it merges: o/r#7\n"), None);
    }

    #[test]
    fn an_approval_takes_the_prs_as_its_own_call_showed_them_once() {
        let s = fleet_base::test_util::Scratch::new("shown-plan");
        let kept = Kept(s.0.join("shown"));
        let hook = |sid: &str, call: &str| {
            let text = format!(r#"{{"session_id":"{sid}","tool_use_id":"{call}"}}"#);
            json::parse(&text).unwrap()
        };
        let take = |sid: &str, call: &str| kept.take(&hook(sid, call))[0].1.to_json();
        kept.keep(&hook("s1", "c1"), vec!["o/r#7@abc:main".into()]);
        assert_eq!(take("s2", "c1"), "[]");
        assert_eq!(take("s1", "c1"), r#"["o/r#7@abc:main"]"#);
        assert_eq!(take("s1", "c1"), "[]");
        // the plan they turned down, then one that named no PR
        kept.keep(&hook("s1", "c1"), vec!["o/r#7@abc:main".into()]);
        assert_eq!(take("s1", "c2"), "[]");
        kept.keep(&hook("s1", ""), vec!["o/r#7@abc:main".into()]);
        assert_eq!(take("s1", ""), "[]");
        assert!(kept.file("../s1").is_none() && kept.file("").is_none());
    }
}
