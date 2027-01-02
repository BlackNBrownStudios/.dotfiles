//! The resume of sessions parked on a PR, in Rust (P237e; lib/adopt.sh unpark_pr_waits, which only P237 and
//! P238 call): a pass and each kick round wake a session once its PR merged, closed or went red.

use super::ledgers::{ledger_value, parked_by};
use super::restorepull::wake_take;
use super::switch::Pass;
use super::sys::{self, last_line, TOOL};
use super::verbs;
use fleet_base::call::say;
use fleet_base::json::{self, Value};
use std::io::Write;

/// lib/adopt.sh:109 `unpark_pr_waits` -- resume each session parked on its PR (ledger why=pr, claude-acct park
/// --why pr), oldest park first, once pr_event reads its PR merged, closed or red, and at no other time; the
/// resume prompt names the event (claude-acct unpark --event). Every other why is left alone: park, budget and
/// human are never this pass's. A dispatch hold holds it, and each resume takes one from the shared wake budget
/// (agent-core wake), the rest waiting for a later pass; a failed resume is noted in PR_WAIT_FAILED and not
/// retried for the same park and event. It runs in each pass and in each kick round (kick_start), which
/// schedules-sync wakes on a PR's merge, close or red head (`agent-core dispatch-wake`).
pub fn unpark_pr_waits(pass: &mut Pass) -> Result<i32, String> {
    let ledgers = parked_by(&pass.parked_dir, "pr");
    if ledgers.is_empty() || verbs::held("dispatch") {
        return Ok(0);
    }
    let failed = pass.dir.join("pr-wait-failed");
    for line in &ledgers {
        let Some((_, path)) = line.split_once('\t') else {
            continue;
        };
        let key = path.rsplit('/').next().unwrap_or(path);
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let pr = ledger_value(&text, "pr").unwrap_or("");
        let ev = pr_event(pr);
        if ev == "wait" {
            continue;
        }
        // A resume that failed on this park and event (its pane gone, a claude live in it) is tried again only
        // on a new event or a new park, so one stuck ledger spends no wake on every kick.
        let parked = ledger_value(&text, "parked").unwrap_or("");
        let tried = format!("{key} {parked} {ev}");
        let seen = std::fs::read_to_string(&failed).unwrap_or_default();
        if seen.lines().any(|l| l == tried) {
            continue;
        }
        if pass.dry {
            say(TOOL, &format!("would unpark {key}: PR {pr} {ev}"));
            continue;
        }
        if !wake_take(pass, "pr", key) {
            say(
                TOOL,
                &format!("unpark {key} (PR {pr} {ev}) {}", pass.wake_refused),
            );
            break;
        }
        let r = sys::acct(&["unpark", key, "--event", ev]);
        if r.ok() {
            say(TOOL, &format!("unparked {key}: PR {pr} {ev}"));
            continue;
        }
        say(
            TOOL,
            &format!("unpark {key} (PR {pr} {ev}) failed: {}", last_line(&r)),
        );
        let _ = std::fs::create_dir_all(&pass.dir);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&failed);
        if let Ok(mut f) = file {
            let _ = writeln!(f, "{tried}");
        }
    }
    Ok(0)
}

/// lib/adopt.sh:85 `pr_event` <ref> -> merged, closed or red for a PR (`<owner>/<repo>#<n>`) in that state in the
/// PR store, else wait: an open PR whose checks pass or run, a ref it cannot read.
fn pr_event(pr: &str) -> &'static str {
    let Some((repo, n)) = pr_ref(pr) else {
        return "wait";
    };
    match pr_field(&["schedules-sync", "prs", repo], n, "state").as_str() {
        "MERGED" => "merged",
        "CLOSED" => "closed",
        "OPEN" => {
            let words = ["schedules-sync", "prs", repo, "--state", "open", "--checks"];
            if pr_field(&words, n, "ci") == "FAIL" {
                "red"
            } else {
                "wait"
            }
        }
        _ => "wait",
    }
}

/// `<repo>#<n>`, split; None for a ref that is not one.
fn pr_ref(pr: &str) -> Option<(&str, f64)> {
    let (repo, n) = pr.rsplit_once('#')?;
    let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    (!repo.is_empty() && digits).then(|| (repo, n.parse().unwrap_or(-1.0)))
}

/// The <key> of PR <n> in the store's list the words read, or nothing.
fn pr_field(words: &[&str], n: f64, key: &str) -> String {
    let r = sys::read(words, None);
    let Some(Value::Arr(prs)) = json::parse(r.out.trim()) else {
        return String::new();
    };
    prs.iter()
        .find(|p| p.at("number").as_f64() == Some(n))
        .map(|p| p.str_at(key).to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pr_ref_is_a_repo_and_a_number() {
        assert_eq!(pr_ref("o/r#12"), Some(("o/r", 12.0)));
        assert_eq!(pr_ref("a#b#7"), Some(("a#b", 7.0)));
        assert_eq!(pr_ref("o/r#"), None);
        assert_eq!(pr_ref("#5"), None);
        assert_eq!(pr_ref("o/r#1a"), None);
        assert_eq!(pr_ref(""), None);
        assert_eq!(pr_event("not a ref"), "wait");
    }

    #[test]
    fn a_field_is_the_numbered_prs_own_and_empty_when_the_list_does_not_read() {
        let field = |out: &str, n: f64| {
            let s = fleet_base::test_util::calls::Script::new();
            s.ok("gh pr list", out);
            pr_field(&["gh", "pr", "list"], n, "title")
        };
        let prs = r#"[{"number":1,"title":"one"},{"number":2,"title":"two"}]"#;
        assert_eq!(field(prs, 2.0), "two");
        // NEGATIVE CONTROL
        assert_eq!(field(prs, 3.0), "");
        assert_eq!(field("rate limited", 1.0), "");
        assert_eq!(field(r#"{"number":1,"title":"one"}"#, 1.0), "");
    }
}
