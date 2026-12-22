//! canary harvest [--days N] [--dry-run]: grows the canary set from real work, so every lane is
//! graded on the same tasks in volume. For each project in the harvest config (content as data:
//! per_week, per_run, retries, days, max_chars, pts, projects {project: stack}, stacks {stack:
//! {tests, lay, skip, name, cmd}}, each regex POSIX ERE), it reads the commits on the checkout's
//! main line in the last `days` whose subject ends in a PR number, newest first, and makes each a
//! task: base its first parent, merge the commit, accept the test names it added (group 1 of the
//! stack's `name` over the added lines of its `tests` files, less any it removed), oracle.paths
//! every file it added or changed that `lay` (and not `skip`) or `tests` matches, oracle.cmd the
//! stack's `cmd` with "{tests}" the test files and "{filter}" an anchored regex of the names, task
//! the PR's title and body (BENCH_PR_VIEW_CMD), pts by its non-test lines changed. A PR with no
//! test file, no new test, no other change, or past the last size is skipped. A task is kept only
//! when verify passes on it, at most `per_week` a week and `per_run` verify runs a pass, into the
//! harvest dir. Each PR decided on is one row in the harvest log and is never looked at again,
//! except a verify that failed for any reason but a test passing at base (retry), tried `retries`
//! times; a PR whose text could not be read is left for the next pass. --dry-run prints each
//! decision and verifies, writes and logs nothing.

use super::{say, tree, Env};
use crate::bench::harvest;
use crate::bench::records::{self, Harvest};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: fleet-bench canary harvest [--days N] [--dry-run]";

/// A stack's regexes, compiled.
struct Stack {
    tests: Ere,
    lay: Ere,
    skip: Option<Ere>,
    name: Ere,
    cmd: Vec<String>,
}

impl Stack {
    /// The stack of a config, or why it is none; a regex that does not compile is none.
    fn of(st: &Value) -> Option<Stack> {
        let re = |k: &str| st.at(k).as_str().map(Ere::new).filter(Ere::ok);
        let skip = match st.at("skip") {
            Value::Null => None,
            _ => Some(re("skip")?),
        };
        Some(Stack {
            tests: re("tests")?,
            lay: re("lay")?,
            skip,
            name: re("name")?,
            cmd: match st.at("cmd") {
                Value::Arr(a) => a
                    .iter()
                    .map(|x| x.as_str().unwrap_or("").to_string())
                    .collect(),
                _ => Vec::new(),
            },
        })
    }

    fn lays(&self, f: &str) -> bool {
        self.lay.is_match(f) && !self.skip.as_ref().is_some_and(|s| s.is_match(f))
    }

    /// A file the oracle lays: a test file or one `lay` matches.
    fn oracle_path(&self, f: &str) -> bool {
        self.lays(f) || self.tests.is_match(f)
    }
}

/// The config, when it is one: projects and stacks, numeric per_week and per_run, every stack's
/// tests, lay, skip and name compiling.
fn config(f: &Path) -> Option<Value> {
    let cfg = json::parse(&std::fs::read_to_string(f).ok()?)?;
    let num = |k: &str| matches!(cfg.at(k), Value::Num(_) | Value::Lit(..));
    let Value::Obj(stacks) = cfg.at("stacks") else {
        return None;
    };
    let ok = cfg.at("projects").truthy()
        && num("per_week")
        && num("per_run")
        && stacks.iter().all(|(_, s)| Stack::of(s).is_some());
    ok.then_some(cfg)
}

/// The pass's counts, which say its last line.
#[derive(Default)]
struct Pass {
    kept: u64,
    ran: u64,
    skip: u64,
}

pub(super) fn verb(env: &Env, args: &[String]) -> i32 {
    let Some((days, dry)) = parse(args) else {
        say(USAGE);
        return 2;
    };
    let file = env.harvest_cfg.display().to_string();
    let Some(cfg) = config(&env.harvest_cfg) else {
        say(&format!(
            "harvest: {file} is unreadable or not a harvest config"
        ));
        env.report("FAILED", &format!("{file} unreadable"));
        return 1;
    };
    let week = env.week();
    let log = std::fs::read(&env.harvest_log).unwrap_or_default();
    let plan = Plan::read(&cfg, &String::from_utf8_lossy(&log), &week);
    let at = |k: &str| plan.at.get(k).cloned().unwrap_or_default();
    let days = days.unwrap_or_else(|| at("days").parse::<f64>().unwrap_or(7.0) as u64);
    let kept: f64 = at("kept").parse().unwrap_or(0.0);
    let left: f64 = at("left").parse().unwrap_or(0.0);
    if !dry && left <= 0.0 {
        let (pw, pr) = (at("per_week"), at("per_run"));
        env.report(
            "NOOP",
            &format!(
                "nothing to verify: week {week} has {kept} of per_week {pw} kept, per_run {pr}"
            ),
        );
        return 0;
    }
    if !dry && env.harvest_dir == env.tasks_dir {
        env.report("FAILED", "the harvest dir is the hand-made set's");
        return 1;
    }
    let pass = walk(env, &cfg, &plan, &week, days, (!dry).then_some(left));
    if dry {
        return 0;
    }
    let total = kept + pass.kept as f64;
    let line = format!(
        "kept {} of {} verified, {} skipped (week {week}: {} of {})",
        pass.kept,
        pass.ran,
        pass.skip,
        json::num(total),
        at("per_week")
    );
    say(&format!("harvest: {line}"));
    env.report(if pass.kept > 0 { "WORKED" } else { "NOOP" }, &line);
    0
}

/// `[--days N] [--dry-run]`: the days (none: the config's) and whether dry; none on a bad word.
fn parse(args: &[String]) -> Option<(Option<u64>, bool)> {
    let (mut days, mut dry) = (None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--days" => {
                let d = it.next()?;
                let n = d.parse::<u64>().ok();
                days = Some(n.filter(|&n| n > 0 && !d.starts_with('0') && !d.starts_with('+'))?);
            }
            "--dry-run" => dry = true,
            _ => return None,
        }
    }
    Some((days, dry))
}

/// harvest::plan's answer: its settings, the ids already decided, and each project with its stack.
struct Plan {
    at: BTreeMap<String, String>,
    seen: BTreeSet<String>,
    projects: Vec<(String, String)>,
}

impl Plan {
    fn read(cfg: &Value, log: &str, week: &str) -> Plan {
        let mut p = Plan {
            at: BTreeMap::new(),
            seen: BTreeSet::new(),
            projects: Vec::new(),
        };
        for line in harvest::plan(cfg, log, week).lines() {
            let mut f = line.split('\t');
            match (f.next(), f.next(), f.next()) {
                (Some("seen"), Some(id), _) => {
                    p.seen.insert(id.to_string());
                }
                (Some("project"), Some(pj), Some(s)) => {
                    p.projects.push((pj.to_string(), s.to_string()))
                }
                (Some(k), Some(v), _) => {
                    p.at.insert(k.to_string(), v.to_string());
                }
                _ => {}
            }
        }
        p
    }
}

/// Each project's new merged PRs decided on, newest first, until `left` (none when dry) have run.
fn walk(env: &Env, cfg: &Value, plan: &Plan, week: &str, days: u64, left: Option<f64>) -> Pass {
    let mut pass = Pass::default();
    for (proj, stack) in &plan.projects {
        let Some(repo) = env.repo_mapped(proj) else {
            say(&format!(
                "harvest: no checkout of {proj} in {}",
                env.project_map.display()
            ));
            continue;
        };
        for (sha, num) in candidates(env, &repo, days) {
            if left.is_some_and(|l| pass.ran as f64 >= l) {
                return pass;
            }
            let id = format!("{proj}-pr{num}");
            let known =
                super::task_files(&env.tasks_dir, &env.harvest_dir, std::slice::from_ref(&id))
                    .is_ok();
            if plan.seen.contains(&id) || known {
                continue;
            }
            let pr = PrRef {
                proj,
                stack,
                repo: &repo,
                sha: &sha,
                num: &num,
                id: &id,
                week,
            };
            one(env, cfg, &pr, left.is_none(), &mut pass);
        }
    }
    pass
}

/// harvest_candidates: `(sha, pr number)` of each commit on the checkout's main line (its merge
/// proof ref, else HEAD) in the last `days` whose subject ends in "(#N)", a squash merge's, newest first.
fn candidates(env: &Env, repo: &Path, days: u64) -> Vec<(String, String)> {
    let dir = repo.to_string_lossy();
    let (remote, branch) = (
        super::var("MERGE_PROOF_REMOTE"),
        super::var("MERGE_PROOF_BRANCH"),
    );
    let r = agent_core::merge_proof::merge_proof_ref(&dir, &remote, &branch)
        .unwrap_or_else(|| "HEAD".into());
    let since = format!("--since={}", env.now - (days as i64) * 86400);
    let until = format!("--until={}", env.now);
    let log = agent_core::forge::remote::git(
        &dir,
        &[
            "log",
            "--first-parent",
            &since,
            &until,
            "--format=%H %s",
            &r,
        ],
    );
    let re = Ere::new("^([0-9a-f]{40}) .*\\(#([0-9]+)\\)$");
    log.unwrap_or_default()
        .lines()
        .filter(|l| re.is_match(l))
        .map(|l| (re.group(l, 1), re.group(l, 2)))
        .collect()
}

/// The PR a harvest decides on.
struct PrRef<'a> {
    proj: &'a str,
    stack: &'a str,
    repo: &'a Path,
    sha: &'a str,
    num: &'a str,
    id: &'a str,
    week: &'a str,
}

/// harvest_one: the task built and decided on: a skip is logged (said when dry), a task verified and
/// kept or logged BAD.
fn one(env: &Env, cfg: &Value, pr: &PrRef, dry: bool, pass: &mut Pass) {
    let id = pr.id;
    let git_half = match git_half(cfg, pr) {
        Ok(t) => t,
        Err(why) => {
            pass.skip += 1;
            if dry {
                println!("skip {id}: {why}");
            } else {
                log_row(env, pr, &format!("#{}", pr.num), false, &why, false);
            }
            return;
        }
    };
    let repo = pr.repo.to_string_lossy();
    let text = super::stdout_ok(super::cmd(
        &env.pr_view,
        &[
            pr.num,
            &repo,
            "title,body,url",
            "[.title, .body, .url] | @json",
        ],
    ))
    .filter(|t| !t.trim().is_empty());
    let Some(text) = text else {
        say(&format!(
            "harvest: {id}: its PR could not be read, left for the next pass"
        ));
        return;
    };
    let task = json::values(&text)
        .into_iter()
        .next()
        .and_then(|v| harvest::task(&git_half, &v, id, pr.proj, pr.week, cfg).ok());
    let Some(task) = task else {
        say(&format!(
            "harvest: {id}: its PR text is not usable, left for the next pass"
        ));
        return;
    };
    if dry {
        match harvest::dry(&task) {
            Ok(l) => println!("would verify {id}: {l}"),
            Err(e) => say(&format!("harvest: {id}: {e}")),
        }
        return;
    }
    pass.ran += 1;
    let (why, kept) = keep(env, id, &task);
    if kept {
        pass.kept += 1;
    }
    // Only a test that passes at base is a final BAD; any other (a timeout, no worktree, the vendor
    // link) is tried again.
    let retry = !kept && !why.contains(": base exit 0,");
    let tpr = task.at("pr").as_str().unwrap_or("").to_string();
    log_row(env, pr, &tpr, kept, &why, retry);
}

/// harvest_keep: the task verified and, when it passes, written into the harvest dir; verify's line.
fn keep(env: &Env, id: &str, task: &Value) -> (String, bool) {
    let (line, ok) = tree::verify_task(env, task);
    if !ok {
        return (line, false);
    }
    let file = env.harvest_dir.join(format!("{id}.json"));
    // Written beside its name and moved in, so a killed pass never leaves a part-file every reader would refuse.
    let tmp = PathBuf::from(format!("{}.tmp", file.display()));
    let wrote = std::fs::create_dir_all(&env.harvest_dir).is_ok()
        && std::fs::write(&tmp, task.to_json() + "\n").is_ok()
        && std::fs::rename(&tmp, &file).is_ok();
    if !wrote {
        return (line, false);
    }
    // canary_tasks is the one check of a task's shape: a file every reader would refuse is not kept.
    if super::read_tasks(std::slice::from_ref(&file)).is_err() {
        let _ = std::fs::remove_file(&file);
        return (format!("BAD {id}: not a task canary_tasks reads"), false);
    }
    (line, true)
}

/// harvest_log: one decision row in the harvest log.
fn log_row(env: &Env, pr: &PrRef, prk: &str, kept: bool, why: &str, retry: bool) {
    let rec = records::harvest(Harvest {
        epoch: Value::Num(env.now as f64),
        week: pr.week,
        id: pr.id,
        project: pr.proj,
        pr: prk,
        kept: Value::Bool(kept),
        why,
        retry,
    });
    let _ = std::fs::create_dir_all(&env.dir);
    if let Err(e) = agent_core::files::append(&env.harvest_log, &(rec.to_json() + "\n")) {
        say(&format!("harvest: {}: {e}", env.harvest_log.display()));
    }
}

/// harvest_task: the task's git half {base, merge, pts, accept, oracle}, or why the commit is no task.
fn git_half(cfg: &Value, pr: &PrRef) -> Result<Value, String> {
    let st = cfg.at("stacks").at(pr.stack);
    let have = ["tests", "lay", "name", "cmd"]
        .iter()
        .all(|k| st.at(k).truthy());
    let stack = Stack::of(st)
        .filter(|_| have)
        .ok_or_else(|| format!("no stack {} in the harvest config", pr.stack))?;
    let dir = pr.repo.to_string_lossy();
    let git = |args: &[&str]| agent_core::forge::remote::git(&dir, args);
    let base =
        git(&["rev-parse", "-q", "--verify", &format!("{}^1", pr.sha)]).ok_or("no parent")?;
    let files = git(&[
        "diff",
        "--no-renames",
        "--diff-filter=d",
        "--name-only",
        &base,
        pr.sha,
    ])
    .ok_or("no diff")?;
    let files: Vec<&str> = files.lines().filter(|f| !f.is_empty()).collect();
    let tf: Vec<&str> = files
        .iter()
        .copied()
        .filter(|f| stack.tests.is_match(f))
        .collect();
    if tf.is_empty() {
        return Err("no test file changed".into());
    }
    let mut args = vec!["diff", "-U0", "--no-renames", &base, pr.sha, "--"];
    args.extend(&tf);
    let names = added_names(&git(&args).unwrap_or_default(), &stack.name);
    if names.is_empty() {
        return Err("no new test".into());
    }
    let numstat = git(&["diff", "--numstat", "--no-renames", &base, pr.sha]).unwrap_or_default();
    let pts = pts_of(cfg, &stack, &numstat)?;
    let tests: BTreeSet<&str> = names.iter().map(|(f, _)| f.as_str()).collect();
    let n: Vec<&str> = names.iter().map(|(_, n)| n.as_str()).collect();
    let paths: BTreeSet<&str> = files
        .iter()
        .copied()
        .filter(|f| stack.oracle_path(f))
        .collect();
    let strs = |v: Vec<&str>| Value::Arr(v.into_iter().map(|s| Value::Str(s.into())).collect());
    Ok(Value::obj(vec![
        ("base", Value::Str(base.clone())),
        ("merge", Value::Str(pr.sha.into())),
        ("pts", pts),
        ("accept", strs(n.clone())),
        (
            "oracle",
            Value::obj(vec![
                ("paths", strs(paths.into_iter().collect())),
                ("cmd", Value::Arr(oracle_cmd(&stack, &tests, &n))),
            ]),
        ),
    ]))
}

/// The task's size: the first `pts` band whose `lines` holds the lines changed outside its tests.
fn pts_of(cfg: &Value, stack: &Stack, numstat: &str) -> Result<Value, String> {
    let lines: f64 = numstat
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|c| c.len() == 3 && !stack.oracle_path(c[2]))
        .map(|c| c[0].parse::<f64>().unwrap_or(0.0) + c[1].parse::<f64>().unwrap_or(0.0))
        .sum();
    if lines <= 0.0 {
        return Err("no change outside its tests".into());
    }
    let pts = match cfg.at("pts") {
        Value::Arr(a) => a
            .iter()
            .find(|b| b.at("lines").as_f64().is_some_and(|m| lines <= m))
            .map(|b| b.at("pts").clone()),
        _ => None,
    };
    pts.filter(|p| !matches!(p, Value::Null)).ok_or_else(|| {
        format!(
            "{} lines changed outside its tests, past the last size",
            json::num(lines)
        )
    })
}

/// The stack's command with `{tests}` the test files and `{filter}` the added names' filter.
fn oracle_cmd(stack: &Stack, tests: &BTreeSet<&str>, names: &[&str]) -> Vec<Value> {
    let mut cmd = Vec::new();
    for c in &stack.cmd {
        match c.as_str() {
            "{tests}" => cmd.extend(tests.iter().map(|t| Value::Str(t.to_string()))),
            "{filter}" => cmd.push(Value::Str(filter(names))),
            _ => cmd.push(Value::Str(c.clone())),
        }
    }
    cmd
}

/// Each test name the diff adds (`+`) and does not remove (`-`), with the file it was added in, one
/// per name (the first file by name order), sorted by name: group 1 of `name` over each line.
fn added_names(diff: &str, name: &Ere) -> Vec<(String, String)> {
    let (mut f, mut added, mut gone) = (String::new(), Vec::new(), BTreeSet::new());
    for x in diff.lines() {
        if let Some(p) = x.strip_prefix("+++ b/") {
            f = p.to_string();
        } else if x.starts_with("+++ ") || x.starts_with("--- ") {
        } else if let Some(body) = x.strip_prefix('+').or_else(|| x.strip_prefix('-')) {
            let Some(g) = name.captures(body) else {
                continue;
            };
            let Some((a, b)) = g.get(1).copied().flatten() else {
                continue;
            };
            let n = body[a..b].to_string();
            match x.starts_with('+') {
                true => added.push((f.clone(), n)),
                false => {
                    gone.insert(n);
                }
            }
        }
    }
    let mut out: Vec<(String, String)> = added
        .into_iter()
        .filter(|(_, n)| !gone.contains(n))
        .collect();
    // jq's unique_by(.n): sorted by name, the first of each kept.
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out.dedup_by(|b, a| a.1 == b.1);
    out
}

/// "{filter}": an anchored regex of the names, each with its regex characters escaped.
fn filter(names: &[&str]) -> String {
    let esc = |n: &str| {
        n.chars().fold(String::new(), |mut o, c| {
            if "][\\.(){}*+?^$|".contains(c) {
                o.push('\\');
            }
            o.push(c);
            o
        })
    };
    format!(
        "^({})$",
        names.iter().map(|n| esc(n)).collect::<Vec<_>>().join("|")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_adds_the_names_it_does_not_also_remove() {
        let diff = "--- a/tests/a.bats\n+++ b/tests/a.bats\n@@ -1 +1 @@\n-@test \"old\" {\n+@test \"new one\" {\n+@test \"old\" {\n--- /dev/null\n+++ b/tests/b.bats\n+@test \"b test\" {\n+@test \"new one\" {\n";
        let name = Ere::new("^@test \"([^\"$`\\\\]+)\" \\{");
        assert!(name.ok());
        let got = added_names(diff, &name);
        assert_eq!(
            got,
            [
                ("tests/b.bats".to_string(), "b test".to_string()),
                ("tests/a.bats".into(), "new one".into())
            ]
        );
    }

    #[test]
    fn the_filter_escapes_regex_characters() {
        assert_eq!(filter(&["a (b)", "c.d|e"]), "^(a \\(b\\)|c\\.d\\|e)$");
    }

    #[test]
    fn the_shipped_config_compiles_and_skips_the_vendor_tree() {
        let f = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.config/fleet-bench/canary-harvest.json");
        let cfg = config(&f).expect("canary-harvest.json is a harvest config");
        let st = Stack::of(cfg.at("stacks").at("bats")).unwrap();
        assert!(st.oracle_path("tests/unit/x.bats"));
        assert!(st.lays("tests/fixtures/y.json"));
        assert!(!st.lays("tests/vendor/bats-core/bin/bats"));
        assert!(!st.oracle_path(".local/bin/z"));
    }
}
