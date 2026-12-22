//! What other stores say of a due session: the app each merged PR is credited to, its delivery from the
//! bench and the runner it was. One that cannot be read leaves its field null and a note.

use crate::ask::sys::{run, Opt};
use crate::dispatch::sys::var;
use crate::json::{self, Value};
use crate::jsonl;
use crate::session_outcomes::env::Env;
use crate::session_outcomes::inputs::prs::{Merged, Prs};
use project_map::Registry;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

/// The most of the bench's error a note repeats.
const NOTE_CHARS: usize = 120; // mechanism: one clause of the run's line, never a cut of a row

/// The project of each merged PR (`repo#N`), and of each repo its name resolves to.
#[derive(Default)]
pub struct Credit {
    pub prs: HashMap<String, String>,
    pub repos: HashMap<String, String>,
}

impl Credit {
    /// What each merged PR changed, from its merge commit in the clone (which rework fetched), credited
    /// to an app by `agent-queue credit-of`, the queue's own rule; a PR no app wins is its repo's. No
    /// clone, or a commit the clone does not have, leaves the PR's project unknown.
    pub fn read(env: &Env, merged: &[Merged], prs: &Prs) -> (Credit, Option<String>) {
        let mut note = None;
        let repos = repo_projects(env, prs).unwrap_or_else(|| {
            note = Some("repo projects unread".to_string());
            HashMap::new()
        });
        let mut credit = Credit {
            prs: HashMap::new(),
            repos,
        };
        let queue = var("SO_QUEUE").unwrap_or_else(|| "agent-queue".into());
        let map = env.map.display().to_string();
        for m in merged {
            let (Some(dir), Some(own)) = (prs.clone_of(&m.repo), credit.repos.get(&m.repo)) else {
                continue;
            };
            let Some(files) = changed(dir, &m.commit) else {
                continue;
            };
            let got = run(
                &[&queue, "credit-of", own],
                &Opt {
                    stdin: Some(&files),
                    env: &[("AGENT_QUEUE_PROJECT_MAP", &map)],
                    ..Opt::quiet()
                },
            );
            if !got.ok() {
                note = Some("credit-of unread".to_string());
                continue;
            }
            let won = got.out.trim_end_matches('\n').split('\t').next();
            let won = won.filter(|w| !w.is_empty()).unwrap_or(own).to_string();
            credit.prs.insert(format!("{}#{}", m.repo, m.number), won);
        }
        (credit, note)
    }
}

/// The paths a merge commit changed, against its first parent.
fn changed(dir: &str, commit: &str) -> Option<String> {
    let parent = format!("{commit}^1");
    let quote = "core.quotepath=off";
    let diff = [
        "git",
        "-C",
        dir,
        "-c",
        quote,
        "diff",
        "--name-only",
        &parent,
        commit,
    ];
    let got = run(&diff, &Opt::quiet());
    got.ok().then_some(got.out)
}

/// The project each repo's name resolves to in the project map; none when the map does not read.
fn repo_projects(env: &Env, prs: &Prs) -> Option<HashMap<String, String>> {
    let map = Registry::from_path(&env.map)?;
    let project = |repo: &String| {
        let name = repo.rsplit('/').next().unwrap_or(repo);
        (repo.clone(), map.canonical(name))
    };
    Some(prs.repos.iter().map(project).collect())
}

/// Each due session's delivery, from `fleet-bench stats`.
pub fn bench(due: &[Value]) -> (HashMap<String, Value>, Option<String>) {
    let program = var("SO_BENCH").unwrap_or_else(|| "fleet-bench".into());
    let got = run(
        &[&program, "stats", "--json"],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if !got.ok() {
        let why = json::head(got.err.trim_end(), NOTE_CHARS);
        let note = format!("fleet-bench stats failed: {why}");
        return (HashMap::new(), Some(note));
    }
    let Ok(rows) = json::slurp(&got.out, "fleet-bench stats") else {
        let note = "fleet-bench stats unreadable".to_string();
        return (HashMap::new(), Some(note));
    };
    let due: HashSet<&str> = due
        .iter()
        .filter_map(|r| r.at("session_id").as_str())
        .collect();
    let keep = |row: Value| {
        let sid = row.at("session_id").as_str()?.to_string();
        let own = |(k, _): &(String, Value)| k != "session_id" && k != "project";
        let of = row.entries().iter().filter(|kv| own(kv)).cloned().collect();
        due.contains(sid.as_str()).then_some((sid, Value::Obj(of)))
    };
    (rows.into_iter().filter_map(keep).collect(), None)
}

/// Which runner a headless session was: calls.jsonl names the agent of every call that went through
/// agentctl-run, by its session id. A ledger with a line that does not read names none.
pub fn agents() -> HashMap<String, Value> {
    let mut out = HashMap::new();
    let mut whole = true;
    let read = jsonl::lines(&crate::calls::path(), |line| {
        if line.trim().is_empty() {
            return ControlFlow::Continue(());
        }
        let Some(row) = json::parse(line) else {
            whole = false;
            return ControlFlow::Break(());
        };
        if row.at("session_id").truthy() && row.at("agent").truthy() {
            out.insert(row.at("session_id").text(), row.at("agent").clone());
        }
        ControlFlow::Continue(())
    });
    if read.is_ok() && whole {
        out
    } else {
        HashMap::new()
    }
}
