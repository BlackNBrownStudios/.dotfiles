//! `rules --changed <since>`: each rule line a PR merged since then added or removed. A rule written from
//! one session's own review of its own answer landed with no review and reached no human for two weeks
//! ("never explain how a piece of the system works unless asked", 2026-11-06), so the briefing lists each
//! one the next morning. The PRs come from the PR store under the forge each repo lands on; their files
//! and diffs are that forge's, never a local log: the private clone is shallow, and its oldest commit looks
//! like it adds every file.

use super::{conf, io, review};
use crate::ask::sys::{run, Opt};
use crate::schedules;
use agent_core::forge::remote::{self, Hosts};
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::HashSet;

/// GitHub lists only a PR's first 100 files, so one that changed as many is read whole.
const FILES_MAX: f64 = 100.0; // limit(fact): what GitHub returns

/// Which paths are rule files, and which of their lines are not rule text.
struct Rules {
    path: Ere,
    skip: Ere,
    noise: Ere,
}

impl Rules {
    fn of_conf() -> Rules {
        let re = |k: &str| Ere::new(&conf::get(k));
        Rules {
            path: re("RULES_CHANGED_ERE"),
            skip: re("RULES_CHANGED_SKIP_ERE"),
            noise: re("RULES_CHANGED_NOISE_ERE"),
        }
    }

    fn holds(&self, path: &str) -> bool {
        self.path.is_match(path) && !self.skip.is_match(path)
    }

    /// `<file> <+ or -> <line>`, tab-separated, per rule line the diff changed. A file is named by its new
    /// path (the last ` b/`), so a rename into a rule file is read.
    fn lines(&self, diff: &str) -> Vec<String> {
        let (mut file, mut hunk, mut out) = ("", false, Vec::new());
        for l in diff.lines() {
            if l.starts_with("diff --git ") {
                file = l.rsplit_once(" b/").map_or(l, |(_, f)| f);
                hunk = false;
            } else if l.starts_with("@@") {
                hunk = true;
            } else if hunk && l.starts_with(['-', '+']) && self.holds(file) {
                let text = l[1..].trim_matches([' ', '\t']);
                if text.chars().count() >= 3 && !self.noise.is_match(text) {
                    out.push(format!("{file}\t{}\t{text}", &l[..1]));
                }
            }
        }
        out
    }
}

/// A merged PR: its number and title.
struct Pr {
    n: String,
    title: String,
}

/// The repo's PRs merged from `iso` on, oldest first. The store is refreshed first, so a merge since the
/// last pass is in the window; a refresh that fails says why and leaves the store's own check to decide.
fn merged(key: &str, iso: &str) -> Result<Vec<Pr>, String> {
    let ss = schedules::program();
    let refresh = Opt {
        err_out: true,
        ..Opt::default()
    };
    run(&[&ss, "sync-prs", "--wait", key], &refresh);
    let got = run(
        &[&ss, "prs", key, "--state", "merged", "--since", iso],
        &Opt::default(),
    );
    if !got.ok() {
        let rc = if got.code == schedules::EX_UNLISTED {
            schedules::EX_UNLISTED
        } else {
            1
        };
        return Err(format!("the PR store cannot answer for {key} (rc {rc})"));
    }
    let Some(Value::Arr(prs)) = json::parse(&got.out) else {
        return Err(format!("the PR store's answer for {key} is not a PR list"));
    };
    Ok(json::sort_by(prs, |p| p.at("merged_at").clone())
        .iter()
        .filter(|p| p.str_at("merged_at") >= iso)
        .map(|p| Pr {
            n: p.at("number").text(),
            title: json::tsv_escape(&p.str_at("title").replace('\t', " ")),
        })
        .collect())
}

/// The numbers whose PR changed a rule file, or too many files to list, in one GraphQL answer. A PR
/// GitHub answers null (a partial error) fails the read: it would drop out of the list unseen.
fn with_rules(answer: &str, rules: &Rules) -> Option<Vec<String>> {
    let v = json::parse(answer)?;
    let Value::Obj(prs) = v.at("data").at("repository") else {
        return None;
    };
    let mut kept = Vec::new();
    for (_, p) in prs {
        if *p == Value::Null {
            return None;
        }
        let files = p.at("files");
        let paths = files.at("nodes").items();
        if files.at("totalCount").f() >= FILES_MAX
            || paths.iter().any(|f| rules.holds(f.str_at("path")))
        {
            kept.push(p.at("number").text());
        }
    }
    Some(kept)
}

/// The GitHub PRs that changed a rule file, read RULES_CHANGED_BATCH a call, as a day can merge 300.
fn rule_prs(key: &str, prs: Vec<Pr>, rules: &Rules, limit: &str) -> Result<Vec<Pr>, String> {
    let batch = usize::try_from(conf::whole("RULES_CHANGED_BATCH")?)
        .unwrap_or(1)
        .max(1);
    let (owner, name) = key.split_once('/').unwrap_or((key, ""));
    let (owner, name) = (format!("owner={owner}"), format!("name={name}"));
    let mut kept = HashSet::new();
    for some in prs.chunks(batch) {
        let asks: String = some
            .iter()
            .map(|p| {
                let n = &p.n;
                format!(" p{n}: pullRequest(number: {n}) {{ number files(first: 100) {{ totalCount nodes {{ path }} }} }}")
            })
            .collect();
        let query = format!("query=query($owner: String!, $name: String!) {{ repository(owner: $owner, name: $name) {{{asks} }} }}");
        let got = run(
            &[
                "timeout", limit, "gh", "api", "graphql", "-f", &owner, "-f", &name, "-f", &query,
            ],
            &Opt::default(),
        );
        if !got.ok() {
            return Err(format!("reading the files of {key}'s merged PRs failed"));
        }
        kept.extend(with_rules(&got.out, rules).ok_or_else(|| {
            format!("the files of {key}'s merged PRs are not JSON, or GitHub left one out")
        })?);
    }
    Ok(prs.into_iter().filter(|p| kept.contains(&p.n)).collect())
}

/// One repo's lines on stdout. A Forgejo repo's diffs (read on the LAN) all decide for themselves.
fn repo(key: &str, iso: &str, rules: &Rules) -> Result<(), String> {
    let limit = conf::get("RULES_CHANGED_GH_TIMEOUT");
    let name = key.rsplit('/').next().unwrap_or(key);
    let name = name.strip_prefix('.').unwrap_or(name);
    let mut prs = merged(key, iso)?;
    let mut forge = None;
    if key.matches('/').count() < 2 {
        prs = rule_prs(key, prs, rules, &limit)?;
    } else if !prs.is_empty() {
        let client = crate::forge::client_for(key, "")
            .map_err(|f| f.err.trim_end_matches('\n').to_string())?;
        forge = Some(client);
    }
    for p in prs {
        let diff = match &mut forge {
            Some(c) => {
                let r = c.get(key, &format!("pulls/{}.diff", p.n), &[]);
                crate::bench::stream::err(&String::from_utf8_lossy(&r.err));
                (r.rc == 0).then(|| String::from_utf8_lossy(&r.body).into_owned())
            }
            None => {
                let got = run(
                    &["timeout", &limit, "gh", "pr", "diff", &p.n, "-R", key],
                    &Opt::default(),
                );
                got.ok().then_some(got.out)
            }
        }
        .ok_or_else(|| format!("the diff of {key}#{} could not be read", p.n))?;
        for l in rules.lines(&diff) {
            io::out(&format!("{name}\t{}\t{}\t{l}\n", p.n, p.title));
        }
    }
    Ok(())
}

pub(super) fn verb(since: &str) -> i32 {
    let Some(at) = io::epoch(since) else {
        io::say(&format!("rules --changed: not a time: {since}"));
        return 2;
    };
    let (iso, rules) = (clock::utc_z(at), Rules::of_conf());
    let (hosts, state) = (Hosts::from_env(), remote::state_dir());
    for dir in conf::get("BENCH_CONFIG_REPOS").split(':') {
        let done = remote::checkout_store_key(dir, &hosts, &state, &review::map_file())
            .ok_or_else(|| format!("{dir} lands on no repo the PR store keys"))
            .and_then(|key| repo(&key, &iso, &rules));
        if let Err(e) = done {
            io::say(&format!("rules --changed: {e}"));
            return 1;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIFF: &str = "diff --git a/x b/docs/standards.md\n--- a/x\n+++ b/docs/standards.md\n@@ -1 +1,3 @@\n-  old rule \n+new rule\n+ab\n+reviewed: 2026-12-01\n+++ marked\ndiff --git a/src/a.rs b/src/a.rs\n@@ -1 +1 @@\n+not a rule\n";

    #[test]
    fn only_a_rule_files_changed_lines_are_listed() {
        assert_eq!(
            Rules::of_conf().lines(DIFF),
            [
                "docs/standards.md\t-\told rule",
                "docs/standards.md\t+\tnew rule",
                "docs/standards.md\t+\t++ marked"
            ]
        );
    }

    #[test]
    fn a_pr_github_left_out_fails_the_read() {
        let r = Rules::of_conf();
        let answer = |prs: &str| format!(r#"{{"data":{{"repository":{{{prs}}}}}}}"#);
        let pr = |n: u32, total: u32, path: &str| {
            format!(
                r#""p{n}":{{"number":{n},"files":{{"totalCount":{total},"nodes":[{{"path":"{path}"}}]}}}}"#
            )
        };
        let some = answer(&[pr(1, 1, "AGENTS.md"), pr(2, 1, "a.rs"), pr(3, 100, "a.rs")].join(","));
        assert_eq!(with_rules(&some, &r), Some(vec!["1".into(), "3".into()]));
        let one_null = answer(&format!(r#"{},"p2":null"#, pr(1, 1, "AGENTS.md")));
        assert_eq!(with_rules(&one_null, &r), None);
        assert_eq!(with_rules("nope", &r), None);
    }
}
