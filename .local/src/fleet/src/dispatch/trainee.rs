//! What a trainee run is made of: the kind of no-diff a run declared, a run's brief and the pairs a
//! route offers. Which rows a run takes is trainee_gate's; its verbs are trainee_verbs'.

use fleet_base::json::Value;
use fleet_store::lane_runs::lane_runs_each;
use std::collections::{BTreeSet, HashMap};

/// The kind of no-diff a trainee declared on the first line of its worktree's .no-diff (`first`,
/// that line's bytes; the trainee brief): already-fixed, blocked, or other for a line whose first word
/// is neither. Its first word reads in lower case with `_` as `-`, and "already fixed" as
/// already-fixed. The kind is a word the run chose from the brief, never read out of its message.
pub fn no_diff_kind(first: &[u8]) -> &'static str {
    let line: Vec<u8> = first
        .iter()
        .map(|b| {
            if *b == b'_' {
                b'-'
            } else {
                b.to_ascii_lowercase()
            }
        })
        .skip_while(|b| b.is_ascii_whitespace() || *b == 0x0b)
        .collect();
    let mut line = line.as_slice();
    let fixed;
    if let Some(rest) = line.strip_prefix(b"already") {
        let gap = rest
            .iter()
            .take_while(|b| b.is_ascii_whitespace() || **b == 0x0b)
            .count();
        if gap > 0 && rest[gap..].starts_with(b"fixed") {
            fixed = [b"already-fixed".as_slice(), &rest[gap + 5..]].concat();
            line = &fixed;
        }
    }
    let word = &line[..line
        .iter()
        .take_while(|b| b.is_ascii_lowercase() || **b == b'-')
        .count()];
    match word {
        b"already-fixed" => "already-fixed",
        b"blocked" => "blocked",
        _ => "other",
    }
}

/// A trainee's run: the task, done in its worktree and left there. The sandbox lets it neither commit
/// nor reach the queue, gh or the human, so direct-land opens its PR for review. `trees` names the directories
/// holding a crate's Cargo.toml (one with a [package] table) or a package.json (trainee_gate::manifests), comma-joined.
pub fn brief(it: &Value, trees: &str) -> String {
    let trees = if trees.is_empty() {
        String::new()
    } else {
        format!(" ({trees})")
    };
    // direct-land rejects a diff that touches any other file (trainee_verbs::unbuildable): the third line says so
    // before the run, not after it (ar-5117: six rejects on 11-23 to 11-25 had edited Rust, CSS, jq,
    // an svg or a scratch json).
    format!(
        "{}\n\n\
You run in a sandbox that sees this worktree alone: no skills, agent-queue, gh, push or human. Ignore any step above that needs one.\n\
Do the whole task in this worktree: fix the cause in the module that owns it and touch nothing the task does not need. Run the repo's own tests for what you changed where they run here, and stop.\n\
Edit only markdown files (anywhere) and shell or bats scripts (.sh, .bash, .zsh, .bats, or no extension with a shell shebang) in no directory holding a crate's Cargo.toml (one with a [package] table) or a package.json{trees}, and leave no scratch file: the sandbox builds nothing else, and a diff touching any other file is rejected, however right it is. If the task needs another file, change nothing and write blocked in .no-diff.\n\
Do not commit, push or open a pull request: leave your edits in the working tree. They are checked and landed, or the task is sent back, after you stop.\n\
Before you stop, the worktree holds one of two things: your edits, or a file named .no-diff whose first line is already-fixed (the code already does what the task asks) or blocked (the task cannot be done without a decision from the human or access you lack). Your final message is thrown away: a run that stops with neither is rejected as a failure, even when its message says the task is done or cannot be done. Run each command in the foreground and wait for it: the run ends when you stop replying, so a test left running, or a check you plan to make later, is lost.\n",
        it.at("task").text()
    )
}

/// The candidates `cands` with a trainee row's trainee pairs ahead of them at fit -1, one per harness
/// in a lane sandbox (`hs`, the harness map's harnesses), none the verdict runs direct or holds. Of a
/// harness's pairs short of the promotion bar's sample (`conf.sample`) in the verdict's class, the one
/// with the most rated units in the run log takes it, so one pair reaches the bar rather than each
/// sharing a few landings a day (ar-10652); ties, and a harness whose every pair is past the bar, go
/// by `n` (the slug's cksum). A unit is an item's task (a run with no item is its own), as
/// model-lane's unit_stats counts: rated when it has an outcome, landed when an ok one.
pub fn offer(conf: &Value, hs: &Value, v: &Value, runs: &str, n: i64, cands: &Value) -> Value {
    let class = v.at("class").as_str().filter(|c| !c.is_empty());
    let mut units: HashMap<String, [BTreeSet<[String; 2]>; 2]> = HashMap::new();
    for r in lane_runs_each(runs) {
        let s = |k: &str| r.at(k).as_str().unwrap_or("").to_string();
        let (pair, o) = (format!("{}:{}", s("harness"), s("ran")), s("outcome"));
        if s("lane") != "trainee" || class != Some(s("class").as_str()) || o.is_empty() {
            continue;
        }
        let id = if s("item").is_empty() { "id" } else { "task" };
        let e = units.entry(pair).or_default();
        e[usize::from(o == "ok")].insert([s("item"), s(id)]);
        e[0].insert([s("item"), s(id)]);
    }
    let key = |c: &Value| format!("{}:{}", c.at("harness").text(), c.at("model").text());
    let got = |c: &Value, i: usize| units.get(&key(c)).map_or(0, |e| e[i].len());
    let bar = conf.at("sample");
    let below = |c: &Value, i, f| bar.at(f).as_f64().is_some_and(|b| (got(c, i) as f64) < b);
    let short = |c: &Value| below(c, 0, "min_rated") || below(c, 1, "min_landed");
    // a pair short of the bar ranks by its rated units, ahead of every pair past it
    let rank = |c: &&Value| usize::from(short(c)) * (got(c, 0) + 1);
    let held = [v.at("direct").items(), v.at("held").items()].concat();
    let trains = |c: &&Value| {
        let sb = hs.at(&c.at("harness").text()).at("sandbox").as_str();
        sb.is_some_and(|s| !s.is_empty()) && !held.contains(&Value::Str(key(c)))
    };
    let all = conf.at("candidates").items();
    let pool: Vec<&Value> = all.iter().filter(trains).collect();
    let mut out: Vec<Value> = Vec::new();
    for g in fleet_base::json::group_by(pool, |c| c.at("harness").clone()) {
        let most = g.iter().map(rank).max();
        let pick: Vec<&Value> = g.into_iter().filter(|c| Some(rank(c)) == most).collect();
        let mut c = pick[n.rem_euclid(pick.len() as i64) as usize].clone();
        c.put("fit", Value::Num(-1.0));
        out.push(c);
    }
    out.extend(cands.items().iter().cloned());
    Value::Arr(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn no_diff_kind_reads_the_first_word() {
        assert_eq!(
            no_diff_kind(b"  Already Fixed: #6123 did it"),
            "already-fixed"
        );
        assert_eq!(no_diff_kind(b"already_fixed"), "already-fixed");
        assert_eq!(no_diff_kind(b"BLOCKED on the gate"), "blocked");
        // NEGATIVE CONTROL: any other word, a longer one or none is other
        assert_eq!(no_diff_kind(b"blocked-ish"), "other");
        assert_eq!(no_diff_kind(b"already fixedly"), "other");
        assert_eq!(no_diff_kind(b"done"), "other");
        assert_eq!(no_diff_kind(b""), "other");
    }

    /// The models `offer` puts first and their fits, for a row of `class` and a log of harness g's
    /// runs: pair a's outcomes, then pair b's, one item each; h has no sandbox, `direct` a pair it runs.
    fn offered(class: &str, direct: &str, a: &[&str], b: &[&str], n: i64) -> String {
        offered_past(class, direct, "", a, b, n)
    }

    /// `offered` where the verdict holds the pairs `held`.
    fn offered_past(
        class: &str,
        direct: &str,
        held: &str,
        a: &[&str],
        b: &[&str],
        n: i64,
    ) -> String {
        let conf = v(
            r#"{"candidates":[{"harness":"g","model":"a"},{"harness":"g","model":"b"},{"harness":"h","model":"x"}],"sample":{"min_rated":3,"min_landed":2}}"#,
        );
        let map = v(r#"{"harnesses":{"g":{"sandbox":"lane"},"h":{"sandbox":""}}}"#);
        let run = |m: &str, i: usize, o: &&str| {
            format!(
                r#"{{"ts":"1","lane":"trainee","class":"fix/s","harness":"g","ran":"{m}","item":"i{i}","task":"t","outcome":"{o}"}}"#
            )
        };
        let mut log: Vec<String> = a.iter().enumerate().map(|(i, o)| run("a", i, o)).collect();
        log.extend(b.iter().enumerate().map(|(i, o)| run("b", i, o)));
        let vd = v(&format!(
            r#"{{"class":"{class}","direct":[{direct}],"held":[{held}]}}"#
        ));
        let cands = v(r#"[{"harness":"claude","model":"s","fit":0}]"#);
        let o = offer(&conf, map.at("harnesses"), &vd, &log.join("\n"), n, &cands);
        let pairs = o
            .items()
            .iter()
            .map(|c| format!("{}:{}", c.at("model").text(), c.at("fit").text()));
        pairs.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn offer_takes_the_pair_nearest_the_sample_bar_in_the_class() {
        // a, two rated and one landed, is nearer the bar than b at one: it takes the class's row whatever the slug
        let (near, one) = (["ok", "bad"], ["bad"]);
        assert_eq!(offered("fix/s", "", &near, &one, 0), "a:-1 s:0");
        assert_eq!(offered("fix/s", "", &near, &one, 1), "a:-1 s:0");
        // a past both counts rotates out of the lead: b, still short, takes it; another class goes by the slug
        assert_eq!(
            offered("fix/s", "", &["ok", "ok", "bad"], &one, 0),
            "b:-1 s:0"
        );
        assert_eq!(offered("feat/s", "", &near, &one, 1), "b:-1 s:0");
        // NEGATIVE CONTROL: rated past the bar but landed short stays in the lead; both past goes by the slug
        assert_eq!(
            offered("fix/s", "", &["ok", "bad", "bad"], &one, 1),
            "a:-1 s:0"
        );
        let both = ["ok", "ok", "bad"];
        assert_eq!(offered("fix/s", "", &both, &both, 0), "a:-1 s:0");
        assert_eq!(offered("fix/s", "", &both, &both, 1), "b:-1 s:0");
        // a pair the verdict runs direct is no trainee: the harness's other pair is offered
        assert_eq!(offered("fix/s", r#""g:a""#, &near, &one, 0), "b:-1 s:0");
        // nor is one the verdict holds; with both held the row goes to the verdict's own candidate
        let past = |held: &str| offered_past("fix/s", "", held, &near, &one, 0);
        assert_eq!(past(r#""g:a""#), "b:-1 s:0");
        assert_eq!(past(r#""g:a","g:b""#), "s:0");
    }

    #[test]
    fn offer_counts_a_run_rated_again_by_its_newest_rating() {
        let conf = v(
            r#"{"candidates":[{"harness":"g","model":"a"},{"harness":"g","model":"b"}],"sample":{"min_rated":1,"min_landed":1}}"#,
        );
        let map = v(r#"{"g":{"sandbox":"lane"}}"#);
        let row = |o: &str, at: &str| {
            format!(
                r#"{{"id":"r1","ts":"1","lane":"trainee","class":"fix/s","harness":"g","ran":"a","item":"i","task":"t","outcome":"{o}","rated":"{at}"}}"#
            )
        };
        let lead = |log: &str| {
            let o = offer(&conf, &map, &v(r#"{"class":"fix/s"}"#), log, 0, &v("[]"));
            o.items()[0].at("model").text()
        };
        // a's one landing was sent back since, so a is still short and leads; were it landed, b would.
        let (ok, redo) = (row("ok", "1"), row("redo", "2"));
        assert_eq!(lead(&format!("{ok}\n{redo}")), "a");
        assert_eq!(lead(&ok), "b");
    }

    #[test]
    fn brief_leads_with_the_task_and_names_the_trees() {
        let b = brief(&v(r#"{"task":"fix x\nsecond line"}"#), "a, b");
        assert!(b.starts_with("fix x\nsecond line\n\nYou run in a sandbox"));
        assert!(b.contains("holding a crate's Cargo.toml (one with a [package] table) or a package.json (a, b), and leave"));
        assert_eq!(b.lines().count(), 8);
        // NEGATIVE CONTROL: no trees adds no parenthesis; no task prints null as jq -r did
        let b = brief(&v("{}"), "");
        assert!(b.starts_with("null\n\n"));
        assert!(b.contains("package.json, and leave"));
    }
}
