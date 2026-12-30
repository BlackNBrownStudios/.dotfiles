//! The PR store fills of a pass: a repo's rows read once a pass (`prsraw_<key>` and its `.rc`), the
//! whole store read once for every repo (prefetch), the catch-up a close --self pass asks first
//! (`refreshed_<key>`), the rows and files of a checkout's store key (`<prs_key>`, with its
//! `.failed` and prs_store's files beside it), the landing line of a gate's repo (`gate_<repo>`)
//! and the board (`board.json`). The file names are the bash libs' own, so a file a bash step
//! filled is read here and the reverse; the readers of the files are prs.rs and landing.rs.

use super::git::{self, pass_fill};
use super::pass::Pass;
use super::{prs, prs_store, runs};
use agent_core::forge::remote::{self, state_dir, Hosts};
use fleet_base::json::{self, Value};
use std::path::Path;
use std::process::{Command, Stdio};

/// A store key as a file name part: `/` as `_`, lowercased, so one repo is one file in any case.
fn file_key(key: &str) -> String {
    key.replace('/', "_").to_lowercase()
}

fn stdout(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// close --self only: the store is polled every 10 minutes, so a PR merged since the last poll
/// still reads OPEN with its CI running and holds a session that landed it (hc-658, tc-24). Ask the
/// store to read the forge now, as agent-land does after a merge, with --wait, since a poll
/// mid-read holds the store lock and its read is the answer wanted. Once a pass per repo
/// (case-blind). A repo the store does not list (rc 3) is no fault; any other failure leaves the
/// store stale, so every row on that repo is blind, never a stale OPEN taken as fact.
pub fn store_refresh(p: &Pass, key: &str) {
    if !p.close_self {
        return;
    }
    let f = p.file(&format!("refreshed_{}", file_key(key)));
    let failed = p.file(&format!("refreshed_{}.failed", file_key(key)));
    if !f.exists() {
        let _ = std::fs::write(&f, "");
        let out = fleet_base::output(
            Command::new(p.sync)
                .args(["sync-prs", "--wait", key])
                .stdin(Stdio::null()),
        );
        let (ok, said) = match &out {
            Ok(o) => (
                matches!(o.status.code(), Some(0 | 3)),
                format!("{}{}", stdout(o), String::from_utf8_lossy(&o.stderr)),
            ),
            Err(e) => (false, e.to_string()),
        };
        if !ok {
            let _ = std::fs::write(&failed, "");
            let last = said
                .trim_end_matches('\n')
                .rsplit('\n')
                .next()
                .unwrap_or("");
            p.unreadable(&format!("PR store refresh ({key}): {last}"));
        }
    }
    if failed.exists() {
        p.blind_row();
    }
}

/// The repo's PR store rows, JSON with checks: the one `prs --checks` read per repo per pass
/// (case-blind), which prs_fill, pr_states and item_open_prs take their columns from, after
/// store_refresh. Err as main-state.sh pr_store: 1 unreadable, 3 not listed.
pub fn repo_prs(p: &Pass, key: &str) -> Result<String, i32> {
    let f = p.file(&format!("prsraw_{}", file_key(key)));
    store_refresh(p, key);
    let rc = pass_fill(&p.file(&format!("prsraw_{}.rc", file_key(key))), || {
        format!("{}\n", repo_prs_fill(p.sync, key, &f))
    });
    match rc.trim().parse::<i32>().unwrap_or(1) {
        0 => Ok(std::fs::read_to_string(&f).unwrap_or_default()),
        rc => Err(rc),
    }
}

/// repo_prs's read into `f` (empty unless it answered), and its rc as pr_store returns it.
fn repo_prs_fill(sync: &str, key: &str, f: &Path) -> i32 {
    let out = fleet_base::output(
        Command::new(sync)
            .args(["prs", key, "--checks"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    let (rc, body) = match out {
        Ok(o) if o.status.success() => (0, format!("{}\n", stdout(&o).trim_end_matches('\n'))),
        Ok(o) if o.status.code() == Some(3) => (3, String::new()),
        _ => (1, String::new()),
    };
    let _ = std::fs::write(f, body);
    rc
}

/// The pass's PR reads in one: `prs all --checks --by-repo` reads the run ledger and the job archive
/// once for every repo, then each repo's rows land in the file repo_prs reads (rc 0), where a
/// `prs --checks` per repo read both again (11.8 of the 12.2 s of a per-repo `all`, ar-7952). A repo
/// the answer lacks is left for repo_prs's own read, which names its rc, and so is every repo of a
/// close --self pass: its store_refresh asks the store to catch up first, which a prefetch skips.
pub fn prs_prefetch(p: &Pass) {
    if p.close_self {
        return;
    }
    let Ok(o) = fleet_base::output(
        Command::new(p.sync)
            .args(["prs", "all", "--checks", "--by-repo"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    ) else {
        return;
    };
    let Some(Value::Obj(repos)) = json::parse(&stdout(&o)) else {
        return;
    };
    for (name, rows) in repos {
        let f = p.file(&format!("prsraw_{}", file_key(&name)));
        let _ = std::fs::write(&f, format!("{}\n", rows.to_json()));
        let _ = std::fs::write(p.file(&format!("prsraw_{}.rc", file_key(&name))), "0\n");
    }
}

/// Fill the pass cache `key` (prs_key) of `dir`'s PRs and its files beside it: one TSV line per PR
/// ("branch, number, state, ci, head_oid, red job ids", newest first) of the repo the checkout
/// lands on (remote::checkout_store_key: a Forgejo host's or a Forgejo-canonical clone's
/// host/owner/repo, ar-2786, ar-2587). A failed read marks the row blind.
pub fn prs_fill(p: &Pass, dir: &str, key: &str) {
    let hosts = Hosts::from_env();
    pass_fill(Path::new(key), || {
        match remote::checkout_store_key(dir, &hosts, &state_dir(), Path::new(p.map)) {
            Some(repo) => store_fill(p, &repo, key, Some(dir)),
            None => String::new(),
        }
    });
    if Path::new(&format!("{key}.failed")).is_file() {
        p.blind_row();
    }
}

/// The rows (each with its newline) and files beside `key` of the repo the store lists as `repo`
/// (prs_store::fill: the open trains, the landing queue, the slot holders, GitHub's merge queue and
/// each open PR's first `Item:` slug; a file it could not read is named unreadable). `dir` is a
/// checkout of it, which may say a repo the store does not list is no fault: a Forgejo key, a
/// Forgejo-canonical clone, or an origin not on GitHub (~/.agent on forge-primary, ar-1116). With
/// no `dir` (landing_of) a failed read names nothing: the counts only describe a wait, and an
/// unreadable PR store blocks a held session's close.
fn store_fill(p: &Pass, repo: &str, key: &str, dir: Option<&str>) -> String {
    let rc = match repo_prs(p, repo) {
        Ok(out) => match prs_store::fill(key, &out, &p.labels()) {
            Ok((rows, unread)) => {
                for w in unread {
                    p.unreadable(&format!("PR store {w} ({repo})"));
                }
                return rows.iter().map(|r| format!("{r}\n")).collect();
            }
            Err(_) => 1,
        },
        Err(rc) => rc,
    };
    let Some(dir) = dir else {
        return String::new();
    };
    let not_listed_ok = rc == 3
        && (repo.matches('/').count() >= 2
            || remote::canonical(dir, &state_dir())
            || !git::origin_on_github(dir));
    if !not_listed_ok {
        let _ = std::fs::write(format!("{key}.failed"), "");
        p.unreadable(&format!("PR store ({repo})"));
    }
    String::new()
}

/// `<depth>\t<slot>` of the landing line a gate waits in (prs::landing), each `-` when the store
/// cannot say. The repo is `repo` when it is not `-` (the gate lands in a repo other than the
/// session's checkout), read by its store key into `gate_<repo>`, else `dir`'s. Why: unity-core
/// sessions landing unity-core-playground PRs read unity-core's empty queue (ar-10111).
pub fn landing_of(p: &Pass, dir: &str, repo: &str) -> String {
    let key = if !repo.is_empty() && repo != "-" {
        let key = p.file(&format!("gate_{}", file_key(repo)));
        let k = key.to_string_lossy().into_owned();
        pass_fill(&key, || store_fill(p, repo, &k, None));
        k
    } else {
        let Some(key) = runs::prs_key(dir, p.cache) else {
            return "-\t-".into();
        };
        prs_fill(p, dir, &key);
        key
    };
    prs::landing(&key)
}

/// `notes board --json`, read once a pass into `board.json` of `cache`; empty when the board cannot
/// be read.
pub fn board_feed(cache: &str) -> String {
    pass_fill(&Path::new(cache).join("board.json"), || {
        fleet_base::output(
            Command::new("notes")
                .args(["board", "--json"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()
        .filter(|o| o.status.success())
        .map(|o| stdout(&o))
        .unwrap_or_default()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    pub(crate) fn pass<'a>(cache: &'a str, sync: &'a str) -> Pass<'a> {
        Pass {
            cache,
            main_cache: cache,
            shard: "",
            sync,
            close_self: false,
            gate_workflows: "",
            gate_steps: "",
            train_branch: "train/",
            slot_label: "landing-slot",
            queue_label: "landing-queue",
            map: "",
            worktrees: "",
            gated_re: "^(after|pr)/",
        }
    }

    /// A schedules-sync stand-in at `dir/ss` running `body`, each call's words logged in `dir/calls`.
    pub(crate) fn sync(dir: &Path, body: &str) -> String {
        let f = dir.join("ss");
        let log = dir.join("calls");
        std::fs::write(
            &f,
            format!("#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n", log.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        f.to_string_lossy().into_owned()
    }

    pub(crate) fn calls(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("calls")).unwrap_or_default()
    }

    /// A git checkout at `dir/name` whose origin is `origin`.
    pub(crate) fn clone_of(dir: &Path, name: &str, origin: &str) -> String {
        let g = dir.join(name).to_string_lossy().into_owned();
        assert!(fleet_base::status(Command::new("git").args(["init", "-q", &g])).is_ok());
        let add = ["-C", &g, "remote", "add", "origin", origin];
        assert!(fleet_base::status(Command::new("git").args(add)).is_ok());
        g
    }

    #[test]
    fn repo_prs_reads_a_repo_once_a_pass_in_any_case_and_keeps_its_rc() {
        let s = Scratch::new("fills-repo-prs");
        let ss = sync(
            &s.0,
            r#"case "$2" in O/R) echo '[{"number":11}]' ;; *) exit 3 ;; esac"#,
        );
        let c = &s.0.to_string_lossy().into_owned();
        let p = pass(c, &ss);
        assert_eq!(repo_prs(&p, "O/R").unwrap(), "[{\"number\":11}]\n");
        assert_eq!(repo_prs(&p, "o/r").unwrap(), "[{\"number\":11}]\n");
        assert_eq!(calls(&s.0).lines().count(), 1, "one read a pass");
        assert_eq!(repo_prs(&p, "o/other"), Err(3));
        assert_eq!(repo_prs(&p, "o/other"), Err(3));
        assert_eq!(calls(&s.0).lines().count(), 2, "an rc is kept too");
    }

    #[test]
    fn a_close_self_pass_refreshes_once_and_a_failed_refresh_blinds_the_row() {
        let s = Scratch::new("fills-refresh");
        let ss = sync(
            &s.0,
            r#"[ "$1" = sync-prs ] && { echo "$3: forge unreachable" >&2; exit 1; }; echo '[]'"#,
        );
        let c = &s.0.to_string_lossy().into_owned();
        let mut p = pass(c, &ss);
        p.close_self = true;
        repo_prs(&p, "o/r").unwrap();
        repo_prs(&p, "o/r").unwrap();
        assert_eq!(calls(&s.0).matches("sync-prs --wait o/r").count(), 1);
        let unread = std::fs::read_to_string(s.0.join("unreadable")).unwrap();
        assert_eq!(unread, "PR store refresh (o/r): o/r: forge unreachable\n");
        assert!(&s.0.join("blind_row").exists());
        // a later read of the same repo in the pass is blind too, with no second refresh
        std::fs::remove_file(s.0.join("blind_row")).unwrap();
        repo_prs(&p, "o/r").unwrap();
        assert!(&s.0.join("blind_row").exists());
        assert_eq!(calls(&s.0).matches("sync-prs").count(), 1);
        // a repo the store does not list (rc 3) is no fault
        let u = Scratch::new("fills-refresh-unlisted");
        let ss = sync(&u.0, r#"[ "$1" = sync-prs ] && exit 3; echo '[]'"#);
        let c = &u.0.to_string_lossy().into_owned();
        let mut p = pass(c, &ss);
        p.close_self = true;
        repo_prs(&p, "o/r").unwrap();
        assert!(!u.0.join("blind_row").exists());
        // negative control: outside close --self nothing is refreshed
        let t = Scratch::new("fills-refresh-off");
        let ss = sync(&t.0, "echo '[]'");
        let c = &t.0.to_string_lossy().into_owned();
        repo_prs(&pass(c, &ss), "o/r").unwrap();
        assert!(!calls(&t.0).contains("sync-prs"));
    }

    #[test]
    fn a_prefetch_fills_every_repo_and_repo_prs_takes_it_without_a_call() {
        let s = Scratch::new("fills-prefetch");
        let ss = sync(
            &s.0,
            r#"[ "$2" = all ] && { echo '{"O/R":[{"number":11}],"h.example/o/x":[]}'; exit 0; }; echo '[]'"#,
        );
        let c = &s.0.to_string_lossy().into_owned();
        let p = pass(c, &ss);
        prs_prefetch(&p);
        assert_eq!(repo_prs(&p, "o/r").unwrap(), "[{\"number\":11}]\n");
        assert_eq!(repo_prs(&p, "h.example/o/x").unwrap(), "[]\n");
        assert_eq!(calls(&s.0).lines().count(), 1);
        repo_prs(&p, "o/other").unwrap();
        assert_eq!(
            calls(&s.0).lines().count(),
            2,
            "a repo it lacks reads its own"
        );
    }

    #[test]
    fn a_list_that_is_not_the_stores_marks_the_key_failed_and_names_the_store() {
        // with a checkout it is named; with none (landing_of) it says nothing
        let s = Scratch::new("fills-store-fill");
        let ss = sync(&s.0, "echo '\"x\"'");
        let c = &s.0.to_string_lossy().into_owned();
        let p = pass(c, &ss);
        let key = format!("{c}/k");
        assert_eq!(store_fill(&p, "O/R", &key, Some(c)), "");
        assert!(Path::new(&format!("{key}.failed")).exists());
        let unread = std::fs::read_to_string(s.0.join("unreadable")).unwrap();
        assert_eq!(unread, "PR store (O/R)\n");
        let gate = format!("{c}/g");
        assert_eq!(store_fill(&p, "O/R", &gate, None), "");
        assert!(!Path::new(&format!("{gate}.failed")).exists());
    }

    #[test]
    fn an_unlisted_forgejo_key_is_no_fault_and_an_unlisted_github_repo_is() {
        let s = Scratch::new("fills-unlisted");
        let ss = sync(&s.0, "exit 3");
        let c = &s.0.to_string_lossy().into_owned();
        let p = pass(c, &ss);
        let key = format!("{c}/k");
        store_fill(&p, "h.example/o/r", &key, Some(c));
        assert!(!Path::new(&format!("{key}.failed")).exists());
        let gh = &s.0.join("gh");
        std::fs::create_dir_all(gh).unwrap();
        let g = gh.to_string_lossy().into_owned();
        assert!(fleet_base::status(Command::new("git").args(["init", "-q", &g])).is_ok());
        assert!(fleet_base::status(Command::new("git").args([
            "-C",
            &g,
            "remote",
            "add",
            "origin",
            "git@github.com:o/r.git"
        ]))
        .is_ok());
        store_fill(&p, "o/r", &key, Some(&g));
        assert!(Path::new(&format!("{key}.failed")).exists());
    }

    /// Was fleet_sessions_prs.bats "end to end: a clone whose origin is on neither GitHub nor a
    /// listed Forgejo host has no PRs, never an unreadable store (~/.agent)".
    #[test]
    fn a_clone_whose_origin_is_on_neither_github_nor_a_listed_forgejo_host_has_no_prs_never_an_unreadable_store(
    ) {
        let s = Scratch::new("fills-offgh");
        let ss = sync(&s.0, "exit 3");
        let c = &s.0.to_string_lossy().into_owned();
        let p = pass(c, &ss);
        let key = format!("{c}/k");
        let wt = s.0.join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        let w = wt.to_string_lossy().into_owned();
        let origin = |url: &str| {
            assert!(fleet_base::status(Command::new("git").args(["init", "-q", &w])).is_ok());
            let _ = fleet_base::status(
                Command::new("git").args(["-C", &w, "remote", "remove", "origin"]),
            );
            assert!(fleet_base::status(
                Command::new("git").args(["-C", &w, "remote", "add", "origin", url])
            )
            .is_ok());
        };
        origin("ssh://git@forge-primary.example.lan:2222/o/.agent.git");
        assert_eq!(store_fill(&p, "o/.agent", &key, Some(&w)), "");
        assert!(!Path::new(&format!("{key}.failed")).exists());
        // NEGATIVE CONTROL: the same repo on github.com the store does not list is named
        origin("git@github.com:o/.agent.git");
        store_fill(&p, "o/.agent", &key, Some(&w));
        assert!(Path::new(&format!("{key}.failed")).exists());
    }

    // Was fleet_sessions_prs.bats "prs_prefetch" (ar-7952), the store op it ran gone (ar-10985).
    #[test]
    fn a_prefetch_is_one_by_repo_read_and_none_on_a_close_self_pass_or_a_stale_store() {
        let s = Scratch::new("fills-prefetch-one");
        let ss = sync(&s.0, "echo '{}'");
        let c = &s.0.to_string_lossy().into_owned();
        prs_prefetch(&pass(c, &ss));
        assert_eq!(calls(&s.0), "prs all --checks --by-repo\n");
        // a close --self pass reads each repo after its store_refresh, so it prefetches nothing
        let t = Scratch::new("fills-prefetch-self");
        let ss = sync(&t.0, "echo '{\"o/r\":[]}'");
        let c = &t.0.to_string_lossy().into_owned();
        let p = Pass {
            close_self: true,
            ..pass(c, &ss)
        };
        prs_prefetch(&p);
        assert_eq!(calls(&t.0), "");
        // a stale store lists nothing: every repo keeps its own read
        let u = Scratch::new("fills-prefetch-stale");
        let ss = sync(&u.0, "exit 1");
        let c = &u.0.to_string_lossy().into_owned();
        prs_prefetch(&pass(c, &ss));
        let raw = std::fs::read_dir(&u.0)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("prsraw_")
            })
            .count();
        assert_eq!(raw, 0);
    }

    // Was fleet_sessions_prs.bats "landing_of" (ar-10111), the store op it ran gone (ar-10985).
    // 2026-12-16 unity-core sessions landing unity-core-playground PRs read unity-core's empty
    // queue while playground had #3978 in the slot and 2 queued.
    #[test]
    fn landing_of_reads_the_gate_repos_line_and_nothing_of_a_repo_it_cannot_read() {
        let s = Scratch::new("fills-landing-of");
        let pg = r#"[{"branch":"a","number":3978,"state":"OPEN","labels":["landing-slot"]},{"branch":"b","number":3979,"state":"OPEN","labels":["landing-queue"]},{"branch":"c","number":3980,"state":"OPEN","labels":["landing-queue","landing-urgent"]},{"branch":"d","number":3970,"state":"MERGED","labels":["landing-queue"]}]"#;
        let body = format!(
            "case \"$2\" in O/unity-core-playground) echo '{pg}' ;; O/unity-core) echo '[]' ;; O/unlisted) exit 3 ;; *) exit 1 ;; esac"
        );
        let ss = sync(&s.0, &body);
        let cache = s.0.join("PassCache");
        std::fs::create_dir_all(&cache).unwrap();
        let c = &cache.to_string_lossy().into_owned();
        let p = pass(c, &ss);
        let uc = clone_of(&s.0, "uc", "git@github.com:O/unity-core.git");
        assert_eq!(landing_of(&p, &uc, "O/unity-core-playground"), "2\t3978");
        // negative control: with no gate repo the checkout's own repo answers, none queued, no slot
        assert_eq!(landing_of(&p, &uc, "-"), "0\t-");
        // a gate repo the store cannot read, or does not list, says nothing, never the checkout's
        // counts, and names no unreadable PR store (a held session's close would refuse on it)
        assert_eq!(landing_of(&p, &uc, "O/other"), "-\t-");
        assert_eq!(landing_of(&p, &uc, "O/unlisted"), "-\t-");
        let unread = std::fs::read_to_string(cache.join("unreadable")).unwrap_or_default();
        assert!(!unread.contains("PR store"), "{unread}");
        assert!(!cache.join("blind_row").exists());
    }
}
