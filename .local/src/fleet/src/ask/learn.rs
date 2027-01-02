//! What the judge learns from the human's answers, computed from the ask files and never stored:
//! the precedents it reads with each ask, and the standing orders the human's repeats propose.

use super::cli::picks;
use super::sys::{self, Env};
use crate::child;
use agent_core::asks::{files, Ask, Scope};
use fleet_base::clock;
use std::collections::HashMap;
use std::path::Path;

/// The shape of a question, so two asks that differ only in a quoted title, an id or a number are
/// one: lowercased, each quoted or backticked span `Q`, each token that opens with a digit `N`.
pub fn shape(q: &str) -> String {
    let low = q.to_ascii_lowercase();
    let chars: Vec<char> = low.chars().collect();
    let mut spans = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let close = (c == '"' || c == '`')
            .then(|| chars[i + 1..].iter().position(|x| *x == c))
            .flatten();
        match close {
            Some(n) => {
                spans.push('Q');
                i += n + 2;
            }
            None => {
                spans.push(c);
                i += 1;
            }
        }
    }
    let chars: Vec<char> = spans.chars().collect();
    let mut tokens = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            tokens.push('N');
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || chars[i].is_ascii_lowercase()
                    || matches!(chars[i], '.' | '_' | ':' | '-'))
            {
                i += 1;
            }
        } else {
            tokens.push(chars[i]);
            i += 1;
        }
    }
    let mut out = String::new();
    let mut blank = false;
    for c in tokens.chars() {
        if matches!(c, ' ' | '\t' | '\n') {
            if !blank {
                out.push(' ');
            }
            blank = true;
        } else {
            out.push(c);
            blank = false;
        }
    }
    out
}

/// The epoch of an ISO stamp as the asks hold it; a stamp with no offset reads as UTC, one whose
/// first 19 characters are no date and time as None.
pub fn epoch(s: &str) -> Option<i64> {
    if s.is_empty() {
        return None;
    }
    clock::stamp_epoch(s).or_else(|| clock::stamp_epoch(&format!("{}Z", s.get(..19)?)))
}

/// Every ask in the store, with its file.
pub(super) fn all(env: &Env) -> Vec<Ask> {
    files(&env.root, Scope::All)
        .iter()
        .filter_map(|f| Ask::read(f))
        .collect()
}

/// {ask id: option} for each answer to an ask with options that names exactly one of them
/// (agent-core's named_option): the rest carry no label, and a reader treats such an ask as
/// unscorable rather than comparing its text.
pub fn answer_picks(asks: &[&Ask]) -> HashMap<String, String> {
    let rows: String = asks
        .iter()
        .filter(|a| !a.get("answer").is_empty() && !a.get("options").is_empty())
        .map(|a| {
            let said = a.get("answer").replace(['\t', '\n'], " ");
            format!("{}\t{}\t{said}\n", a.get("id"), a.get("options"))
        })
        .collect();
    picks(&rows)
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(id, o)| (id.to_string(), o.to_string()))
        .collect()
}

/// One line of an option and its note: `a (note)` when the ask's `option_notes` has one for it.
fn noted(ask: &Ask, option: &str) -> String {
    let at = ask.options().iter().position(|o| *o == option);
    let note = ask
        .notes()
        .get(at.unwrap_or(99))
        .copied()
        .unwrap_or_default();
    if note.is_empty() {
        option.to_string()
    } else {
        format!("{option} ({note})")
    }
}

/// What the human disagreed on in one answered ask: (the recommendation or live answer they
/// overrode, what they chose, when). None for an ask they agreed with or the judge answered.
fn disagreement<'a>(
    a: &'a Ask,
    picks: &'a HashMap<String, String>,
) -> Option<(String, String, &'a str)> {
    let over = a.get("judge_override");
    if !over.is_empty() && over != "none" && over != "kept" {
        let said = match a.get("assume_answer") {
            "" => a.get("answer"),
            s => s,
        };
        return Some((
            said.to_string(),
            over.to_string(),
            a.get("judge_override_at"),
        ));
    }
    if a.get("answered_by") == "judge"
        || a.all("answered_by").first().is_some_and(|b| *b != "human")
    {
        return None;
    }
    let h = picks
        .get(a.get("id"))
        .map_or(a.get("answer"), String::as_str);
    let named = a.options().contains(&h);
    if !named || h.to_lowercase() == a.get("recommend").to_lowercase() {
        return None;
    }
    Some((
        a.get("recommend").to_string(),
        h.to_string(),
        a.get("answered_at"),
    ))
}

/// An answered ask with options and a recommendation, but never an approval only the human answers: the judge
/// could not have given it an answer, so the human's pick against its recommendation teaches it nothing.
fn counts_as_precedent(a: &Ask) -> bool {
    a.get("status") == "answered"
        && !a.get("options").is_empty()
        && !a.get("recommend").is_empty()
        && super::judge::human_approval(a).is_none()
}

/// The human's disagreements decided before `before` (an ISO time), newest first, at most `cap`,
/// one line each: an ask they answered with another option than the recommendation, or a live
/// answer they overrode. Only earlier ones count, so a re-judged ask never reads its own answer.
pub fn precedents(env: &Env, before: &str, cap: usize) -> Vec<String> {
    let Some(before) = epoch(before) else {
        return Vec::new();
    };
    let asks: Vec<Ask> = all(env).into_iter().filter(counts_as_precedent).collect();
    let picks = answer_picks(&asks.iter().collect::<Vec<_>>());
    let mut rows: Vec<(i64, String)> = Vec::new();
    for a in &asks {
        let Some((said, chose, at)) = disagreement(a, &picks) else {
            continue;
        };
        let Some(t) = epoch(at).filter(|t| *t < before) else {
            continue;
        };
        rows.push((
            t,
            format!(
                "{} ({}): {} | recommended: {} | the human chose: {}",
                a.get("id"),
                a.get("project"),
                a.get("question"),
                noted(a, &said),
                noted(a, &chose)
            ),
        ));
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    rows.into_iter().take(cap).map(|r| r.1).collect()
}

/// The rows of standing-orders.conf, `<project>/<kind>/<shape>=<answer>` a line, comments and
/// blanks dropped. A plain file, not ask-judge.conf (which is sourced): a shape holds quotes and `$`.
pub fn standing_orders(file: &str) -> Vec<String> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// One ask shape the human answered the same way, enough times running.
#[derive(Debug, PartialEq)]
pub struct Standing {
    pub project: String,
    pub kind: String,
    pub shape: String,
    pub answer: String,
    pub n: usize,
    pub ids: String,
}

/// The ask shapes the human answered the same way the last `bar` times within `days` days, none
/// already a row of `orders`. Only the human's own answers count (never the judge's or an
/// agent's), of asks with no resume or audit of their own and no approval only the human answers, which
/// no order settles (`route::standing_order_for`), and an option answer counts by the option it names.
pub fn standing_rows(
    asks: &[Ask],
    bar: usize,
    days: i64,
    orders: &[String],
    now: i64,
) -> Vec<Standing> {
    let asks: Vec<&Ask> = asks
        .iter()
        .filter(|a| {
            a.get("status") == "answered"
                && matches!(a.get("answered_by"), "" | "human")
                && matches!(a.get("kind"), "question" | "gate" | "approval")
                && a.get("audit_of").is_empty()
                && a.get("resume").is_empty()
                && !a.get("answer").is_empty()
                && !super::consent::asks_for_one(a)
                && super::judge::human_approval(a).is_none()
        })
        .collect();
    let picks = answer_picks(&asks);
    let have: Vec<&str> = orders
        .iter()
        .map(|o| o.rsplit_once('=').map_or(o.as_str(), |(k, _)| k))
        .collect();
    let bar = bar.max(1);
    let mut out = Vec::new();
    for ((project, kind, shape), mut g) in answer_groups(&asks, &picks, days, now) {
        g.sort_by_key(|r| r.0);
        if g.len() < bar {
            continue;
        }
        let last = &g[g.len() - bar..];
        let mut picked: Vec<String> = last.iter().map(|r| r.1.to_lowercase()).collect();
        picked.sort();
        picked.dedup();
        if picked.len() != 1 || have.contains(&format!("{project}/{kind}/{shape}").as_str()) {
            continue;
        }
        out.push(Standing {
            project,
            kind,
            shape,
            answer: last[last.len() - 1].1.clone(),
            n: last.len(),
            ids: last
                .iter()
                .map(|r| r.2.as_str())
                .collect::<Vec<_>>()
                .join(","),
        });
    }
    out
}

/// One group's answers, `(answered epoch, option picked, ask id)`.
type Answers = Vec<(i64, String, String)>;

/// The answers within `days` days that name one option, by `(project, kind, shape)`.
fn answer_groups(
    asks: &[&Ask],
    picks: &HashMap<String, String>,
    days: i64,
    now: i64,
) -> std::collections::BTreeMap<(String, String, String), Answers> {
    let mut groups: std::collections::BTreeMap<(String, String, String), Answers> =
        std::collections::BTreeMap::new();
    for a in asks {
        let Some(t) = epoch(a.get("answered_at")).filter(|t| *t >= now - days * 86400) else {
            continue;
        };
        let Some(pick) = picks.get(a.get("id")) else {
            continue;
        };
        groups
            .entry((
                a.get("project").to_string(),
                a.get("kind").to_string(),
                shape(a.get("question")),
            ))
            .or_default()
            .push((t, pick.clone(), a.get("id").to_string()));
    }
    groups
}

/// `agent-ask standing [--propose]`: the shapes as TSV rows `project kind shape answer n ids`,
/// or, with `--propose`, each filed as one agent-propose, verb queue, so accepting it queues the
/// row's PR and rejecting it is remembered: nothing is added to the conf without the human's accept.
pub fn standing(env: &Env, words: &[String]) -> (String, i32) {
    let propose = match words.first().map(String::as_str) {
        Some("--propose") => true,
        None => false,
        Some(_) => {
            eprintln!("usage: agent-ask standing [--propose]");
            return (String::new(), 2);
        }
    };
    let bar = env.ctx.conf("STANDING_BAR", "3").parse().unwrap_or(3);
    let days = env.ctx.conf("STANDING_DAYS", "60").parse().unwrap_or(60);
    let orders = standing_orders(env.ctx.s("AGENT_ASK_STANDING_FILE"));
    let rows = standing_rows(&all(env), bar, days, &orders, env.now());
    let mut out = String::new();
    for r in rows {
        if !propose {
            out.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                r.project, r.kind, r.shape, r.answer, r.n, r.ids
            ));
            continue;
        }
        propose_row(env, &r);
    }
    (out, 0)
}

/// File one standing row as an agent-propose, verb queue.
fn propose_row(env: &Env, r: &Standing) {
    let sha = child::run(
        &["sha256sum"],
        &child::Opt {
            stdin: Some(&r.shape),
            quiet: true,
            ..child::Opt::default()
        },
    );
    let key = format!(
        "standing/{}/{}/{}",
        r.project,
        r.kind,
        sha.out.chars().take(12).collect::<String>()
    );
    let row = format!("{}/{}/{}={}", r.project, r.kind, r.shape, r.answer);
    let title = format!(
        "Standing order: answer '{}' to {} {} asks like '{}'",
        r.answer, r.project, r.kind, r.shape
    );
    let why = format!("The human answered the same way {} times running (asks {}). Accepting queues one PR adding the row to standing-orders.conf in the private repo; later asks of this shape then settle with '{}' at post, never one with a resume of its own, a critical one or one at the human floor. Delete the row to undo.", r.n, r.ids, r.answer);
    let arg = format!("feat(asks): add the standing order `{row}` to standing-orders.conf in the private repo, .config/agentctl, not its agents dir (the human accepted it after {} same answers: asks {}) #size/s", r.n, r.ids);
    let mut words = sys::words(env.ctx.s("AGENT_ASK_PROPOSE_CMD"));
    words.extend([
        "add",
        "--stream",
        "standing-orders",
        "--project",
        "agent-runtime",
        "--verb",
        "queue",
        "--key",
        &key,
        "--why",
        &why,
        "--evidence",
        &r.ids,
        "--arg",
        &arg,
        &title,
    ]);
    let filed = child::run(
        &words,
        &child::Opt {
            mute: true,
            ..child::Opt::default()
        },
    );
    if !filed.ok() {
        eprintln!(
            "agent-ask standing: could not file the proposal for '{}/{}/{}'",
            r.project, r.kind, r.shape
        );
    }
}

/// `standing --propose` at most once an hour, from each assume-due pass. It reads every ask file,
/// so a pass each minute would repeat that read for nothing new: precedents grow by answers.
pub fn standing_pass(env: &Env) {
    const HOUR: std::time::Duration = std::time::Duration::from_secs(3600); // mechanism: one pass an hour
    let stamp = Path::new(env.ctx.s("AGENT_ASK_STANDING_STAMP"));
    let fresh = std::fs::metadata(stamp)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < HOUR);
    if fresh {
        return;
    }
    if let Some(dir) = stamp.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    if std::fs::File::create(stamp).is_err() {
        return;
    }
    let _ = standing(env, &["--propose".to_string()]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_the_judge_could_answer_is_a_precedent_and_a_human_only_one_is_not() {
        let base =
            "status: answered\noptions: yes|no\nrecommend: yes\nanswer: no\nkind: approval\n";
        assert!(counts_as_precedent(&ask(base)));
        assert!(!counts_as_precedent(&ask(&format!(
            "{base}human_yes: yes\n"
        ))));
        assert!(!counts_as_precedent(&ask(&format!("{base}audit_of: q1\n"))));
    }

    #[test]
    fn a_shape_folds_quotes_numbers_and_blanks() {
        assert_eq!(
            shape("Merge PR #1036 \"Fix the thing\" now?\tOK 2fa-v2 `x y`"),
            "merge pr #N Q now? ok N Q"
        );
        assert_eq!(shape("an \"open quote stays"), "an \"open quote stays");
        assert_eq!(shape("v1.2.3-rc and 7"), "vN and N");
    }

    #[test]
    fn an_epoch_reads_an_offset_or_none_as_utc() {
        assert_eq!(epoch("2026-12-08T00:00:00Z"), Some(1796688000));
        assert_eq!(epoch("2026-12-08T00:00:00"), Some(1796688000));
        assert_eq!(epoch("2026-12-07T16:00:00-0800"), Some(1796688000));
        assert_eq!(epoch(""), None);
        assert_eq!(epoch("later"), None);
    }

    fn ask(s: &str) -> Ask {
        Ask::parse(s)
    }

    #[test]
    fn a_shape_the_human_answered_the_same_way_enough_times_is_standing() {
        let mk = |id: &str, at: &str, ans: &str| {
            ask(&format!(
                "id: {id}\nproject: p\nkind: question\nstatus: answered\nquestion: Merge PR #{id}?\noptions: yes|no\nanswer: {ans}\nanswered_at: {at}\n"
            ))
        };
        let asks = vec![
            mk("1", "2026-12-01T00:00:00Z", "yes"),
            mk("2", "2026-12-02T00:00:00Z", "Yes"),
            mk("3", "2026-12-03T00:00:00Z", "yes"),
        ];
        let now = epoch("2026-12-05T00:00:00Z").unwrap();
        let rows = standing_rows(&asks, 3, 60, &[], now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].shape, "merge pr #N?");
        assert_eq!(
            (rows[0].answer.as_str(), rows[0].n, rows[0].ids.as_str()),
            ("yes", 3, "1,2,3")
        );
        let have = vec!["p/question/merge pr #N?=yes".to_string()];
        assert!(standing_rows(&asks, 3, 60, &have, now).is_empty());
        assert!(standing_rows(&asks, 4, 60, &[], now).is_empty());
        assert!(
            standing_rows(&asks, 3, 1, &[], now).is_empty(),
            "outside the window"
        );
        let consent = |end: &str| {
            let at = |a: &Ask| {
                ask(&format!("id: {}\nproject: p\nkind: approval\nstatus: answered\nquestion: Merge?\noptions: yes|no\nrecommend: yes\nanswer: yes\nanswered_at: {}\ncontext: x {end}\n", a.get("id"), a.get("answered_at")))
            };
            standing_rows(&asks.iter().map(at).collect::<Vec<_>>(), 3, 60, &[], now).len()
        };
        assert_eq!(consent(""), 1);
        assert_eq!(
            consent("(change 0123456789ab of o/r#7)"),
            0,
            "asked each time"
        );
        assert_eq!(consent("\nhuman_yes: yes"), 0, "no order settles it");
        let mut mixed = asks;
        mixed.push(mk("4", "2026-12-04T00:00:00Z", "no"));
        assert!(
            standing_rows(&mixed, 3, 60, &[], now).is_empty(),
            "the last three differ"
        );
    }

    #[test]
    fn a_standing_orders_file_drops_comments_and_blanks() {
        let dir = std::env::temp_dir().join(format!("learn-orders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("standing-orders.conf");
        std::fs::write(&f, "# c\n\n  p/q/x=y  \n").unwrap();
        assert_eq!(standing_orders(f.to_str().unwrap()), ["p/q/x=y"]);
        assert!(standing_orders("/no/such/file").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_disagreement_is_the_humans_pick_of_another_option() {
        let picks = HashMap::new();
        let of = |answer: &str| {
            let a = ask(&format!("id: a\noptions: go|hold\nrecommend: go\nanswer: {answer}\nanswered_by: human\nanswered_at: T\n"));
            disagreement(&a, &picks).map(|(rec, said, at)| (rec, said, at.to_string()))
        };
        assert_eq!(of("hold"), Some(("go".into(), "hold".into(), "T".into())));
        assert_eq!(of("go"), None);
        assert_eq!(of("something else"), None);
    }
}
