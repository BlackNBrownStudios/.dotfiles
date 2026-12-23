//! The PRs a session or its items hold, read from the PR store (fills::repo_prs, once per repo a
//! pass): each PR's state (pr_states), a session's claimed PRs joined with them (session_prs), the
//! open PR it made in a repo other than its checkout's (sibling_pr), the done items whose phases
//! still ride an open PR (inflight_done), and the open PRs that carry its running items
//! (item_open_prs, session_carried).

use super::fills::repo_prs;
use super::git::{self, age_secs, land, pass_fill};
use super::handoffs;
use super::pass::Pass;
use crate::json::{self, Value};
use agent_core::files::nonempty;
use agent_core::forge::remote::{self, Hosts};
use agent_core::transcript::prs::Claim;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::process::{Command, Stdio};

/// The repo's PRs as `{number, state, mergedAt}` objects. It keys on the repo the PR is in, not the
/// cwd, since one session lands PRs in several. None for a repo the store cannot answer for.
pub fn pr_states(p: &Pass, repo: &str) -> Option<Vec<Value>> {
    let out = repo_prs(p, repo).ok().filter(|o| !o.trim().is_empty())?;
    let Some(Value::Arr(rows)) = json::parse(&out) else {
        return None;
    };
    let one = |r: &Value| {
        Value::obj(vec![
            ("number", r.at("number").clone()),
            ("state", r.at("state").clone()),
            ("mergedAt", r.at("merged_at").clone()),
        ])
    };
    Some(rows.iter().map(one).collect())
}

/// `<owner/repo>#<n>`: a ref as an item's `pr:` records it (`^[^#]+#[0-9]+$`).
pub(super) fn is_ref(s: &str) -> bool {
    s.split_once('#').is_some_and(|(r, n)| {
        !r.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The repo of a ref: its text before the last `#`.
pub(super) fn ref_repo(r: &str) -> &str {
    r.rsplit_once('#').map_or(r, |(repo, _)| repo)
}

/// The OPEN PRs of each of `refs`' repos, as refs.
fn open_refs<'a>(p: &Pass, refs: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    let repos: BTreeSet<&str> = refs.map(ref_repo).collect();
    let mut open = BTreeSet::new();
    for repo in repos {
        for pr in pr_states(p, repo).unwrap_or_default() {
            if pr.at("state").as_str() == Some("OPEN") {
                open.insert(format!("{repo}#{}", pr.at("number").text()));
            }
        }
    }
    open
}

/// The PRs the session of transcript `tx` opened or merged, as `session_prs` joins them: `[]` for
/// no transcript file, and `[]` with the pass named unreadable and the row blind when its claims or
/// the project map cannot be read, so tick keeps the row's last cells.
pub fn transcript_prs(p: &Pass, tx: &str) -> String {
    let path = Path::new(tx);
    if !path.is_file() {
        return "[]".into();
    }
    let joined = match agent_core::transcript::prs::session_prs(path) {
        Err(e) => {
            eprintln!("fleet-sessions: session-prs: {e}");
            Err("PR claims")
        }
        Ok(claims) => session_prs(p, &claims, &Hosts::from_env()).ok_or("PR claims (project map)"),
    };
    joined.unwrap_or_else(|what| {
        p.unreadable(what);
        p.blind_row();
        "[]".into()
    })
}

/// A session's claimed PRs (agent_core::transcript::prs) with each one's `state` and `merged_at`
/// from its repo's store; null for a PR the store's list does not reach.
/// One compact JSON array. A Forgejo claim's repo is keyed `host/owner/repo` by the host that
/// serves html_url, the public ROOT_URL, while the store holds it under the project map's
/// `forges.forgejo` host, so a claim on any host `hosts` lists is read under the store's
/// (remote::store_key). None, the row blind, when the map exists and cannot be read (ar-2786).
pub fn session_prs(p: &Pass, claims: &[Claim], hosts: &Hosts) -> Option<String> {
    let store = remote::store_host_read(Path::new(p.map))?;
    let keyed: Vec<(String, u64)> = claims
        .iter()
        .map(|c| (remote::store_key(&c.repo, &store, hosts), c.number))
        .collect();
    let mut states: HashMap<&str, HashMap<String, Value>> = HashMap::new();
    for (repo, _) in &keyed {
        states.entry(repo).or_insert_with(|| {
            pr_states(p, repo)
                .unwrap_or_default()
                .into_iter()
                .map(|s| (s.at("number").text(), s))
                .collect()
        });
    }
    let joined = keyed.iter().map(|(repo, n)| {
        let s = states
            .get(repo.as_str())
            .and_then(|m| m.get(&n.to_string()));
        let field = |k: &str| s.map_or(Value::Null, |s| s.at(k).clone());
        Value::obj(vec![
            ("repo", Value::Str(repo.clone())),
            ("number", Value::Num(*n as f64)),
            ("state", field("state")),
            ("merged_at", field("mergedAt")),
        ])
    });
    Some(Value::Arr(joined.collect()).to_json())
}

/// `repo \t number \t ci \t head_oid` of the last OPEN PR of `prs` (session_prs JSON) in a repo
/// other than `dir`'s origin, or None: a session that works in one clone can open its PR from
/// another (ar-349). A Forgejo PR (host/owner/repo) is skipped: gh cannot read its CI. Its CI is one
/// `gh pr view` reused for `p.ttl` seconds across passes; a failed call (or an answer that is not a
/// PR) adopts the PR with CI unknown (`-`), is not cached nor retried this pass, and is named
/// unreadable so tick does not log the blink.
pub fn sibling_pr(p: &Pass, dir: &str, prs: &str) -> Option<String> {
    let own = git::origin_repo(dir).to_lowercase();
    let parsed = json::parse(prs)?;
    let pr = parsed.items().iter().rev().find(|r| {
        let repo = r.at("repo").as_str().unwrap_or("");
        r.at("state").as_str() == Some("OPEN")
            && repo.split('/').count() == 2
            && !repo.starts_with('/')
            && !repo.ends_with('/')
            && repo.to_lowercase() != own
    })?;
    let (repo, n) = (pr.at("repo").text(), pr.at("number").text());
    if n.is_empty() || n == "null" {
        return None;
    }
    let flat = repo.replace('/', "_");
    let file = Path::new(p.main_cache).join(format!("view_{flat}_{n}.json"));
    let failed = p.file(&format!("view_failed_{flat}_{n}"));
    let fresh = nonempty(&file) && age_secs(&file).is_some_and(|a| a < p.ttl);
    let view = if fresh {
        std::fs::read_to_string(&file).ok()
    } else if failed.is_file() {
        None
    } else {
        gh_view(&repo, &n).inspect(|v| {
            let _ = std::fs::create_dir_all(p.main_cache);
            land(&file, &format!("{v}\n"));
        })
    };
    let Some(view) = view else {
        if !failed.is_file() {
            let _ = std::fs::write(&failed, "");
            p.unreadable(&format!("gh pr view {repo}#{n}"));
        }
        p.blind_row();
        return Some(format!("{repo}\t{n}\t-\t-"));
    };
    let oid = json::parse(&view)
        .map(|v| v.at("headRefOid").clone())
        .filter(Value::truthy)
        .map_or("-".to_string(), |o| o.text());
    Some(format!("{repo}\t{n}\t{}\t{oid}", ci_of(p.lib_dir, &view)))
}

/// `gh pr view N --repo R --json statusCheckRollup,headRefOid`, when it answers with a PR.
fn gh_view(repo: &str, n: &str) -> Option<String> {
    let o = crate::output(
        Command::new("gh")
            .args(["pr", "view", n, "--repo", repo])
            .args(["--json", "statusCheckRollup,headRefOid"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()
    .filter(|o| o.status.success())?;
    let view = String::from_utf8_lossy(&o.stdout)
        .trim_end_matches('\n')
        .to_string();
    json::parse(&view)?.get("headRefOid")?;
    Some(view)
}

/// pr-ci.sh's CI_JQ `ci` of a `gh pr view` answer: PASS, FAIL, PENDING or NONE. A bridge until that
/// lib is ported: the verdict rule stays in the one place every bash tool reads it from.
fn ci_of(lib_dir: &str, view: &str) -> String {
    let mut child = match crate::spawn(
        Command::new("bash")
            .args([
                "-c",
                r#". "$1/pr-ci.sh" && jq -r "$CI_JQ ci""#,
                "_",
                lib_dir,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    ) {
        Ok(c) => c,
        Err(_) => return "-".into(),
    };
    if let Some(mut i) = child.stdin.take() {
        let _ = std::io::Write::write_all(&mut i, view.as_bytes());
    }
    child
        .wait_with_output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string()
        })
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "-".into())
}

/// `\bphases? <word> of ` in a task, case-blind: the item holds a phase of a plan.
fn names_a_phase(task: &str) -> bool {
    let t = task.to_lowercase();
    t.match_indices("phase").any(|(at, _)| {
        let start_ok = t[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
        let rest = &t[at + 5..];
        let rest = rest.strip_prefix('s').unwrap_or(rest);
        let Some(rest) = rest.strip_prefix(' ') else {
            return false;
        };
        let word = rest
            .find(|c: char| c.is_whitespace() || c == ':' || c == ',')
            .unwrap_or(rest.len());
        start_ok && word > 0 && rest[word..].starts_with(" of ")
    })
}

/// A done item that can hold a phase: a `plan:` or a "Phase N of" task.
fn held(item: &Value) -> bool {
    let plan = item.at("plan");
    let has_plan = plan.truthy() && plan.as_str() != Some("");
    item.at("state").as_str() == Some("done")
        && (has_plan || item.at("task").as_str().is_some_and(names_a_phase))
}

/// The refs of an item's `pr:`.
fn pr_refs(item: &Value) -> Vec<String> {
    let pr = item.at("pr");
    let text = if pr.truthy() {
        pr.text()
    } else {
        String::new()
    };
    text.split(' ')
        .filter(|r| is_ref(r))
        .map(str::to_string)
        .collect()
}

/// The done items of the pass's queue (`qall`) whose recorded PRs include one still OPEN in the
/// store, one JSON line each, for the phase holders beside the live items: their phases are in
/// flight elsewhere (ar-1429). A repo the store cannot answer for holds nothing. Err for a queue
/// that cannot be read.
fn inflight_done_items(p: &Pass) -> Result<String, ()> {
    let q = std::fs::read_to_string(p.file("qall")).map_err(|_| ())?;
    let mut items = Vec::new();
    for v in json::stream(&q) {
        let (item, _) = v.map_err(|_| ())?;
        if held(&item) {
            items.push(item);
        }
    }
    let refs: Vec<Vec<String>> = items.iter().map(pr_refs).collect();
    let open = open_refs(p, refs.iter().flatten().map(String::as_str));
    Ok(items
        .iter()
        .zip(&refs)
        .filter(|(_, r)| r.iter().any(|r| open.contains(r)))
        .map(|(i, _)| format!("{}\n", i.to_json()))
        .collect())
}

/// inflight_done_items, read once a run into `inflight_done`; a queue it cannot read is named
/// unreadable and the row blind, so the phase reads as next, never as queued.
pub fn inflight_done(p: &Pass) -> String {
    pass_fill(&p.file("inflight_done"), || {
        inflight_done_items(p).unwrap_or_else(|()| {
            p.unreadable("done items' open PRs");
            p.blind_row();
            String::new()
        })
    })
}

/// The refs recorded (`open_pr:`, which agent-land sets before its checks, or `pr:`) on the running
/// items of `own` (a comma list of slugs) that are not landers (`pr_owner: land`, ar-9777), sorted.
fn own_item_refs(q: &str, own: &str) -> BTreeSet<String> {
    let own = format!(",{own},");
    let mut refs = BTreeSet::new();
    for (item, _) in json::stream(q).map_while(Result::ok) {
        let slug = item.at("slug").as_str().unwrap_or("");
        let text = |k: &str| {
            let v = item.at(k);
            if v.truthy() {
                v.text()
            } else {
                String::new()
            }
        };
        if item.at("state").as_str() != Some("running")
            || text("pr_owner") == "land"
            || slug.is_empty()
            || !own.contains(&format!(",{slug},"))
        {
            continue;
        }
        let both = format!("{} {}", text("open_pr"), text("pr"));
        refs.extend(both.split(' ').filter(|r| is_ref(r)).map(str::to_string));
    }
    refs
}

/// Minutes a green PR out of the merge queue may sit untouched and still carry its item. A landing
/// touches its PR inside the hour (agent-land edits the body, a train merges it); 4h is past any
/// live one.
const GREEN_IDLE_MIN: i64 = 240; // mechanism: a bound past any live landing

/// The comma list of the refs on `own`'s running items that are OPEN in the store with CI not red,
/// or `-`: the PR rides another session's branch or a landing train, so its owner lands it and the
/// item's idle session has nothing to do (ar-3580). A red PR is nobody's landing. A green PR
/// untouched for `GREEN_IDLE_MIN` and not in the merge queue carries nothing either: a lander touches
/// its PR well inside that, so no one is landing it (2026-12-15: 17 green PRs sat 2 days).
pub fn item_open_prs(p: &Pass, q: &str, own: &str, now: i64) -> String {
    let refs = own_item_refs(q, own);
    let repos: BTreeSet<&str> = refs.iter().map(|r| ref_repo(r)).collect();
    let mut live = BTreeSet::new();
    for repo in repos {
        let rows = repo_prs(p, repo).ok().and_then(|o| json::parse(&o));
        for r in rows.iter().flat_map(Value::items) {
            let ci = r.at("ci").as_str().unwrap_or("");
            let touched = r
                .at("updated_at")
                .as_str()
                .and_then(crate::clock::epoch)
                .unwrap_or(now);
            let carried = r.at("state").as_str() == Some("OPEN")
                && ci != "FAIL"
                && (ci != "PASS"
                    || r.at("merge_queue") == &Value::Bool(true)
                    || touched > now - GREEN_IDLE_MIN * 60);
            if carried {
                live.insert(format!("{repo}#{}", r.at("number").text()));
            }
        }
    }
    let out: Vec<&str> = refs
        .iter()
        .filter(|r| live.contains(*r))
        .map(String::as_str)
        .collect();
    if out.is_empty() {
        "-".into()
    } else {
        out.join(",")
    }
}

/// What carries a session's own running items: the live items filed from them (carried_by) and,
/// for an `own:` answer, the open PRs they record (item_open_prs), one comma list, or `-`.
pub fn session_carried(p: &Pass, q: &str, w: [&str; 4], now: i64) -> String {
    let [sid, answer, me, own] = w;
    let by = handoffs::carried_by(q, sid, answer, me, now);
    let mut out = by.strip_prefix('-').unwrap_or(&by).to_string();
    if answer.starts_with("own:") {
        let prs = item_open_prs(p, q, own, now);
        if prs != "-" {
            if !out.is_empty() {
                out.push(',');
            }
            out.push_str(&prs);
        }
    }
    if out.is_empty() {
        "-".into()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::fills::tests::{calls, clone_of, pass, sync};
    use super::*;
    use crate::test_util::Scratch;

    #[test]
    fn a_phase_task_is_held_and_a_phrase_that_only_looks_like_one_is_not() {
        assert!(names_a_phase("Phase 105 of the plan /x.md: do"));
        assert!(names_a_phase("do phases 2 of it"));
        assert!(!names_a_phase("subphase 2 of it"));
        assert!(!names_a_phase("phase 2: of it"));
        assert!(!names_a_phase("phase of it"));
    }

    #[test]
    fn session_prs_joins_each_claim_with_its_repos_state_and_leaves_the_unknown_null() {
        let s = Scratch::new("own-session-prs");
        let ss = sync(
            &s.0,
            r#"case "$2" in o/r) echo '[{"number":5,"state":"MERGED","merged_at":"t"}]' ;; *) exit 1 ;; esac"#,
        );
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, &ss);
        let none = Hosts::default();
        let out = session_prs(&p, &claims(&[("o/r", 5), ("o/r", 6), ("o/x", 1)]), &none);
        assert_eq!(
            out.as_deref(),
            Some(
                r#"[{"repo":"o/r","number":5,"state":"MERGED","merged_at":"t"},{"repo":"o/r","number":6,"state":null,"merged_at":null},{"repo":"o/x","number":1,"state":null,"merged_at":null}]"#
            )
        );
        assert_eq!(session_prs(&p, &[], &none).as_deref(), Some("[]"));
    }

    fn claims(v: &[(&str, u64)]) -> Vec<Claim> {
        v.iter()
            .map(|(r, n)| Claim {
                repo: r.to_string(),
                number: *n,
            })
            .collect()
    }

    // The store-key cases session outcomes' run also reads (its inputs tests).
    #[test]
    fn a_claim_on_a_listed_alias_host_is_read_under_the_stores_host_and_a_broken_map_is_none() {
        let s = Scratch::new("own-session-canon");
        let ss = sync(&s.0, "exit 1");
        let c = s.0.to_string_lossy().into_owned();
        let map = s.0.join("map.json");
        std::fs::write(&map, r#"{"forges":{"forgejo":"git.example.test"}}"#).unwrap();
        let map_s = map.to_string_lossy().into_owned();
        let p = Pass {
            map: &map_s,
            ..pass(&c, &ss)
        };
        let hosts = Hosts("git.example.test GIT.public.test".into());
        let claims = &claims(&[
            ("git.public.test/o/r", 1),
            ("o/r", 2),
            ("git.other.test/o/r", 3),
        ]);
        let repos = |out: Option<String>| -> Vec<String> {
            match json::parse(&out.unwrap()) {
                Some(Value::Arr(v)) => v.iter().map(|c| c.at("repo").text()).collect(),
                _ => Vec::new(),
            }
        };
        assert_eq!(
            repos(session_prs(&p, claims, &hosts)),
            ["git.example.test/o/r", "o/r", "git.other.test/o/r"]
        );
        // NEGATIVE CONTROL: no alias list, or no map, rewrites nothing; a broken map is no answer
        assert_eq!(
            repos(session_prs(&p, claims, &Hosts::default()))[0],
            "git.public.test/o/r"
        );
        std::fs::remove_file(&map).unwrap();
        assert_eq!(
            repos(session_prs(&p, claims, &hosts))[0],
            "git.public.test/o/r"
        );
        std::fs::write(&map, "{not json").unwrap();
        assert_eq!(session_prs(&p, claims, &hosts), None);
    }

    #[test]
    fn inflight_done_keeps_a_done_phase_item_whose_pr_is_still_open() {
        let s = Scratch::new("own-inflight");
        let ss = sync(
            &s.0,
            r#"echo '[{"number":7,"state":"OPEN"},{"number":8,"state":"MERGED"}]'"#,
        );
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, &ss);
        std::fs::write(
            s.0.join("qall"),
            concat!(
                r#"{"slug":"a","state":"done","plan":"p.md","pr":"o/r#7"}"#,
                "\n",
                r#"{"slug":"b","state":"done","plan":"p.md","pr":"o/r#8"}"#,
                "\n",
                r#"{"slug":"c","state":"done","pr":"o/r#7"}"#,
                "\n",
                r#"{"slug":"d","state":"running","plan":"p.md","pr":"o/r#7"}"#,
                "\n"
            ),
        )
        .unwrap();
        assert_eq!(
            inflight_done(&p),
            "{\"slug\":\"a\",\"state\":\"done\",\"plan\":\"p.md\",\"pr\":\"o/r#7\"}\n"
        );
        // a queue that cannot be read is named and blinds the row
        let t = Scratch::new("own-inflight-noq");
        let c = t.0.to_string_lossy().into_owned();
        assert_eq!(inflight_done(&pass(&c, &ss)), "");
        assert!(std::fs::read_to_string(t.0.join("unreadable"))
            .unwrap()
            .contains("done items' open PRs"));
    }

    #[test]
    fn item_open_prs_carries_an_open_pr_that_is_not_red_or_idle_green() {
        let s = Scratch::new("own-item-prs");
        let ss = sync(
            &s.0,
            r#"echo '[{"number":1,"state":"OPEN","ci":"PENDING"},{"number":2,"state":"OPEN","ci":"FAIL"},{"number":3,"state":"OPEN","ci":"PASS","updated_at":"2026-12-18T00:00:00Z"},{"number":4,"state":"OPEN","ci":"PASS","updated_at":"2026-12-10T00:00:00Z"},{"number":5,"state":"MERGED","ci":"PASS"}]'"#,
        );
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, &ss);
        let q = r#"{"slug":"a","state":"running","pr":"o/r#1 o/r#2 o/r#3 o/r#4 o/r#5"}
{"slug":"b","state":"running","pr":"o/r#1","pr_owner":"land"}"#;
        let now = crate::clock::epoch("2026-12-18T01:00:00Z").unwrap();
        assert_eq!(item_open_prs(&p, q, "a", now), "o/r#1,o/r#3");
        assert_eq!(
            item_open_prs(&p, q, "b", now),
            "-",
            "a lander carries nothing"
        );
        assert_eq!(item_open_prs(&p, q, "x", now), "-");
    }

    #[test]
    fn session_carried_joins_the_items_filed_from_it_with_its_own_open_prs() {
        let s = Scratch::new("own-carried");
        let ss = sync(
            &s.0,
            r#"echo '[{"number":1,"state":"OPEN","ci":"PENDING"}]'"#,
        );
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, &ss);
        let q = r#"{"slug":"a","state":"running","sessions":"sidA","pr":"o/r#1"}
{"slug":"fix-1","state":"running","from":"item:a","sessions":"sidB"}
{"slug":"l","state":"running","sessions":"sidA","pr":"o/r#1","pr_owner":"land"}"#;
        let now = crate::clock::epoch("2026-12-18T01:00:00Z").unwrap();
        assert_eq!(
            session_carried(&p, q, ["sidA", "own:a", "lab:me", "a"], now),
            "fix-1,o/r#1"
        );
        assert_eq!(
            session_carried(
                &p,
                q,
                ["sidA", "moved:a moved on (done)", "lab:me", "a"],
                now
            ),
            "-",
            "only an own: answer reads the store, and a moved item files nothing live"
        );
        assert_eq!(
            session_carried(&p, q, ["sidA", "own:l", "lab:me", "l"], now),
            "-",
            "a lander's own PR is its own landing, not a carrier"
        );
    }

    /// A transcript at `dir/t.jsonl` of `(command, result)` Bash calls.
    fn transcript(dir: &Path, calls: &[(&str, &str)]) -> String {
        let mut t = String::new();
        for (i, (cmd, out)) in calls.iter().enumerate() {
            let tool = Value::obj(vec![
                ("type", Value::Str("tool_use".into())),
                ("id", Value::Str(i.to_string())),
                ("name", Value::Str("Bash".into())),
                (
                    "input",
                    Value::obj(vec![("command", Value::Str(cmd.to_string()))]),
                ),
            ]);
            let res = Value::obj(vec![
                ("type", Value::Str("tool_result".into())),
                ("tool_use_id", Value::Str(i.to_string())),
                ("content", Value::Str(out.to_string())),
            ]);
            for (role, c) in [("assistant", tool), ("user", res)] {
                let msg = Value::obj(vec![("content", Value::Arr(vec![c]))]);
                let line = Value::obj(vec![("type", Value::Str(role.into())), ("message", msg)]);
                t.push_str(&format!("{}\n", line.to_json()));
            }
        }
        let f = dir.join("t.jsonl");
        std::fs::write(&f, t).unwrap();
        f.to_string_lossy().into_owned()
    }

    /// A session that made o/one#7 and merged o/two#9, and only viewed o/three#3, which must not count.
    fn made_two(dir: &Path) -> String {
        transcript(
            dir,
            &[
                ("gh pr create -t x", "https://github.com/o/one/pull/7"),
                ("gh pr merge 9", "Merged pull request o/two#9"),
                ("gh pr view 3", "https://github.com/o/three/pull/3"),
            ],
        )
    }

    /// A store holding o/one#7 open and o/two#9 merged; o/two fails while `dir/fail` exists.
    fn two_repo_store(dir: &Path) -> String {
        let fail = dir.join("fail");
        sync(
            dir,
            &format!(
                r#"case "$2" in o/one) echo '[{{"number":7,"state":"OPEN"}}]' ;; o/two) [ -e '{}' ] && exit 1; echo '[{{"number":9,"state":"MERGED","merged_at":"2026-10-30T12:00:00Z"}}]' ;; *) exit 1 ;; esac"#,
                fail.display()
            ),
        )
    }

    fn reads(dir: &Path, prefix: &str) -> usize {
        calls(dir).lines().filter(|l| l.starts_with(prefix)).count()
    }

    // The session_prs, repo-prs, sibling_pr and Forgejo tests below were fleet_sessions_prs.bats
    // tests of store ops that only those tests called (ar-10985).
    #[test]
    fn transcript_prs_joins_the_prs_made_once_a_pass_and_no_transcript_is_none() {
        let s = Scratch::new("own-transcript-prs");
        let ss = two_repo_store(&s.0);
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, &ss);
        let tx = made_two(&s.0);
        let want = r#"[{"repo":"o/one","number":7,"state":"OPEN","merged_at":null},{"repo":"o/two","number":9,"state":"MERGED","merged_at":"2026-10-30T12:00:00Z"}]"#;
        assert_eq!(transcript_prs(&p, &tx), want);
        assert_eq!(transcript_prs(&p, &tx), want);
        assert_eq!(
            reads(&s.0, "prs "),
            2,
            "the second call in the pass reuses both"
        );
        assert_eq!(transcript_prs(&p, &format!("{c}/no-such-file")), "[]");
    }

    #[test]
    fn a_repo_the_store_cannot_answer_reads_null_once_a_pass_and_again_the_next() {
        let s = Scratch::new("own-transcript-fail");
        let ss = two_repo_store(&s.0);
        std::fs::write(s.0.join("fail"), "").unwrap();
        let tx = made_two(&s.0);
        let pass1 = s.0.join("pass1");
        std::fs::create_dir_all(&pass1).unwrap();
        let c = pass1.to_string_lossy().into_owned();
        let states = |out: String| -> Vec<String> {
            json::parse(&out)
                .unwrap()
                .items()
                .iter()
                .map(|r| r.at("state").to_json())
                .collect()
        };
        assert_eq!(
            states(transcript_prs(&pass(&c, &ss), &tx)),
            [r#""OPEN""#, "null"]
        );
        assert_eq!(
            states(transcript_prs(&pass(&c, &ss), &tx)),
            [r#""OPEN""#, "null"]
        );
        assert_eq!(reads(&s.0, "prs o/two"), 1);
        // the next pass reads again, and the answer is now known
        std::fs::remove_file(s.0.join("fail")).unwrap();
        let pass2 = s.0.join("pass2");
        std::fs::create_dir_all(&pass2).unwrap();
        let c = pass2.to_string_lossy().into_owned();
        assert_eq!(
            states(transcript_prs(&pass(&c, &ss), &tx)),
            [r#""OPEN""#, r#""MERGED""#]
        );
    }

    #[test]
    fn a_forgejo_pr_is_read_from_the_store_under_its_host_and_is_never_a_sibling() {
        let s = Scratch::new("own-transcript-forgejo");
        let ss = sync(
            &s.0,
            r#"case "$2" in git.example.test/o/audio) echo '[{"number":12,"state":"MERGED","merged_at":"2026-10-30T12:00:00Z"}]' ;; *) exit 1 ;; esac"#,
        );
        let c = s.0.to_string_lossy().into_owned();
        let p = pass(&c, &ss);
        let tx = transcript(
            &s.0,
            &[(
                "curl -s -X POST -d @pr.json https://git.example.test/api/v1/repos/o/audio/pulls",
                "https://git.example.test/o/audio/pulls/12",
            )],
        );
        assert_eq!(
            transcript_prs(&p, &tx),
            r#"[{"repo":"git.example.test/o/audio","number":12,"state":"MERGED","merged_at":"2026-10-30T12:00:00Z"}]"#
        );
        assert_eq!(calls(&s.0), "prs git.example.test/o/audio --checks\n");
        // gh cannot read a Forgejo PR's CI: it is never adopted as a sibling, so never viewed
        let prs = r#"[{"repo":"git.example.test/o/audio","number":13,"state":"OPEN"}]"#;
        assert_eq!(sibling_pr(&p, &format!("{c}/one-missing"), prs), None);
        assert!(!s.0.join("view_failed_git.example.test_o_audio_13").exists());
    }

    #[test]
    fn a_listed_alias_claim_takes_the_state_the_store_holds_under_its_host() {
        let s = Scratch::new("own-session-alias-state");
        let ss = sync(
            &s.0,
            r#"case "$2" in store.example/o/r) echo '[{"number":12,"state":"MERGED","merged_at":"t"}]' ;; *) exit 1 ;; esac"#,
        );
        let c = s.0.to_string_lossy().into_owned();
        let map = s.0.join("map.json");
        std::fs::write(&map, r#"{"forges":{"forgejo":"store.example"}}"#).unwrap();
        let map_s = map.to_string_lossy().into_owned();
        let p = Pass {
            map: &map_s,
            ..pass(&c, &ss)
        };
        let hosts = Hosts("store.example alias.example".into());
        assert_eq!(
            session_prs(&p, &claims(&[("alias.example/o/r", 12)]), &hosts).as_deref(),
            Some(r#"[{"repo":"store.example/o/r","number":12,"state":"MERGED","merged_at":"t"}]"#)
        );
    }

    #[test]
    fn a_project_map_that_cannot_be_read_blinds_the_row_not_a_session_with_no_prs() {
        let s = Scratch::new("own-transcript-map");
        let ss = sync(&s.0, "exit 1");
        let c = s.0.to_string_lossy().into_owned();
        let map = s.0.join("map.json");
        std::fs::write(&map, "{not json").unwrap();
        let map_s = map.to_string_lossy().into_owned();
        let p = Pass {
            map: &map_s,
            ..pass(&c, &ss)
        };
        let tx = made_two(&s.0);
        assert_eq!(transcript_prs(&p, &tx), "[]");
        let unread = std::fs::read_to_string(s.0.join("unreadable")).unwrap();
        assert_eq!(unread, "PR claims (project map)\n");
        assert!(s.0.join("blind_row").exists());
    }

    #[test]
    fn repo_prs_and_pr_states_share_one_read_under_a_cache_path_with_capitals() {
        let s = Scratch::new("own-repo-prs-caps");
        let ss = sync(&s.0, r#"echo '[{"number":11,"state":"OPEN"}]'"#);
        let cache = s.0.join("PassCache");
        std::fs::create_dir_all(&cache).unwrap();
        let c = cache.to_string_lossy().into_owned();
        let p = pass(&c, &ss);
        let rows = json::parse(&repo_prs(&p, "o/r").unwrap()).unwrap();
        assert_eq!(rows.items()[0].at("number").text(), "11");
        assert_eq!(pr_states(&p, "o/r").unwrap()[0].at("number").text(), "11");
        repo_prs(&p, "o/r").unwrap();
        assert_eq!(reads(&s.0, "prs "), 1);
    }

    #[test]
    fn sibling_pr_takes_the_last_open_pr_of_another_repo_with_ci_from_its_cached_view() {
        let s = Scratch::new("own-sibling-pr");
        let ss = sync(&s.0, "exit 1");
        let pass_dir = s.0.join("pass");
        let main = s.0.join("main");
        std::fs::create_dir_all(&pass_dir).unwrap();
        std::fs::create_dir_all(&main).unwrap();
        // a stand-in for pr-ci.sh's CI_JQ: the last check's state, so the view is what it reads
        std::fs::write(
            s.0.join("pr-ci.sh"),
            "CI_JQ='def ci: .statusCheckRollup[-1].state; '\n",
        )
        .unwrap();
        let view = r#"{"headRefOid":"abc123","statusCheckRollup":[{"conclusion":"SUCCESS"},{"state":"PENDING"}]}"#;
        std::fs::write(main.join("view_o_three_3.json"), view).unwrap();
        let (c, m, l) = (
            pass_dir.to_string_lossy().into_owned(),
            main.to_string_lossy().into_owned(),
            s.0.to_string_lossy().into_owned(),
        );
        let p = Pass {
            main_cache: &m,
            lib_dir: &l,
            ..pass(&c, &ss)
        };
        let one = clone_of(&s.0, "one", "git@github.com:o/One.git");
        // o/one is this clone's own repo (GitHub names are case-blind), and o/two's PR is not open
        let prs = r#"[{"repo":"o/one","number":5,"state":"OPEN"},{"repo":"o/three","number":3,"state":"OPEN"},{"repo":"o/two","number":9,"state":"MERGED"}]"#;
        let want = Some("o/three\t3\tPENDING\tabc123".to_string());
        assert_eq!(
            sibling_pr(&p, &one, prs),
            want,
            "a fresh view is reused, never asked"
        );
        let own = r#"[{"repo":"o/one","number":5,"state":"OPEN"}]"#;
        assert_eq!(sibling_pr(&p, &one, own), None);
        // the store's state decides what is open: a merged or closed PR is never adopted
        let shut = r#"[{"repo":"o/three","number":3,"state":"MERGED"},{"repo":"o/four","number":4,"state":"CLOSED"}]"#;
        assert_eq!(sibling_pr(&p, &one, shut), None);
        // a view that failed this pass is not asked again: CI unknown (-), the row blind
        std::fs::write(pass_dir.join("view_failed_o_three_3"), "").unwrap();
        let stale = Pass { ttl: 0, ..p };
        let unknown = Some("o/three\t3\t-\t-".to_string());
        assert_eq!(sibling_pr(&stale, &one, prs), unknown);
        assert!(pass_dir.join("blind_row").exists());
        assert!(
            !pass_dir.join("unreadable").exists(),
            "named once, by the failed view"
        );
    }
}
