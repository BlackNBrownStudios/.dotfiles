//! The forge reads a cut makes, each with a GitHub branch (gh, whose `--jq` programs stay as the
//! bash wrote them, so the paced gh wrapper and its stub apply them) and a Forgejo one (the client).

use super::{json, read_words, run, trim, Cut, Opt, Value, BUDGETS, CUT_WAIT_FACTOR, STORE_SECS};
use crate::ask::sys::Ran;
use agent_core::forge::api::Reply;
use std::io::Write;

/// The Accept header that has GitHub's contents API answer the file itself.
pub(super) const RAW: &str = "Accept: application/vnd.github.raw";

/// A Forgejo repo, which repo_of gives as HOST/OWNER/REPO (gh's own form for another host).
pub(super) fn fj(repo: &str) -> bool {
    repo.matches('/').count() >= 2
}

pub(super) fn gh(args: &[&str], o: &Opt) -> Ran {
    run(&[&["gh"], args].concat(), o)
}

/// Stderr kept apart, so a tag read can name the forge's cause.
fn kept() -> Opt<'static> {
    Opt {
        capture_err: true,
        ..Opt::default()
    }
}

impl Cut {
    /// One Forgejo call on the project's repo, its stderr in the reply.
    fn fj_get(&mut self, path: &str, extra: &[String]) -> Reply {
        let repo = self.repo.clone();
        match self.fj.as_mut() {
            Some(c) => c.get(&repo, path, extra),
            None => Reply {
                rc: 1,
                body: vec![],
                err: vec![],
            },
        }
    }

    /// One Forgejo call: its exit and body, its stderr shown unless `quiet`.
    pub(super) fn fget(&mut self, path: &str, extra: &[String], quiet: bool) -> (i32, String) {
        let r = self.fj_get(path, extra);
        if !quiet {
            let _ = std::io::stderr().write_all(&r.err);
        }
        (r.rc, String::from_utf8_lossy(&r.body).into_owned())
    }

    /// Whether TAG is on origin: 0 it is, 1 not, 2 the forge could not say, 75 gh deferred the read.
    pub(super) fn tag_on_origin(&mut self, tag: &str) -> i32 {
        self.forge_err.clear();
        if fj(&self.repo) {
            // curl's own error line carries the status
            let r = self.fj_get(&format!("tags/{tag}"), &[]);
            let err = String::from_utf8_lossy(&r.err).into_owned();
            if r.rc == 0 {
                return 0;
            } else if err.contains("returned error: 404") {
                return 1;
            }
            self.forge_err = err;
            return 2;
        }
        let q = format!("[.[] | select(.ref == \"refs/tags/{tag}\")] | length");
        let r = gh(
            &[
                "api",
                &format!("repos/{}/git/matching-refs/tags/{tag}", self.repo),
                "--jq",
                &q,
            ],
            &kept(),
        );
        // the whole message still reaches the journal; the FAILED line keeps its first line
        eprint!("{}", r.err);
        self.forge_err = r.err;
        match r.code {
            0 => r.out.trim().parse::<i64>().map_or(2, |n| i32::from(n <= 0)),
            75 => 75,
            _ => 2,
        }
    }

    /// The tags VER's cut put on origin (VER and each VER-<game><n>); gh's exit when GitHub could not
    /// say (75: deferred), its stderr in forge_err.
    pub(super) fn cut_tags(&mut self, ver: &str) -> Result<Vec<String>, i32> {
        let r = gh(
            &[
                "api",
                &format!("repos/{}/git/matching-refs/tags/{ver}", self.repo),
            ],
            &kept(),
        );
        eprint!("{}", r.err);
        self.forge_err = r.err.clone();
        if !r.ok() {
            return Err(r.code);
        } else if r.out.trim().is_empty() {
            return Ok(vec![]);
        }
        let refs = json::parse(&r.out).ok_or(2)?;
        let tags = json::each(&refs)
            .into_iter()
            .filter_map(|x| x.at("ref").as_str());
        let tags = tags.map(|s| s.strip_prefix("refs/tags/").unwrap_or(s));
        let dash = format!("{ver}-");
        Ok(tags
            .filter(|t| *t == ver || t.starts_with(&dash))
            .map(String::from)
            .collect())
    }

    /// The commit the newest green full run on BRANCH tested. The run is the config's
    /// `tests.workflow` whose title is `tests.title` (any title when it has none). With `tests.tested:
    /// "head"` the run tested its own head (a push run on the branch, platform's ci.yml). Otherwise it
    /// is the run's tested-sha-<sha> artifact (a pinned night) in the project's home artifact store,
    /// through the artifactStore lister its project-map tracker declares in its clone, else its head
    /// (playground scripts/ci/tested-runs.py). A store that is not declared or cannot be read is no
    /// green run: GitHub holds no tested-sha artifact since playground #3063, so the head alone may be
    /// untested. A run at a head SKIP lists (one sha a line, the unpromoted commits) is passed over. A
    /// head-tested run is a push run: a release PR's check runs on the same branch and head, and a cut
    /// workflow that wants a push run refuses it. A run list gh cannot give is gh's exit (75:
    /// deferred). On Forgejo the run is the newest successful one of that workflow on BRANCH, and it
    /// needs `tests.tested: "head"`: no store there holds a tested-sha; a list Forgejo cannot give is 1.
    pub(super) fn green_sha(&mut self, skip: &str) -> Result<String, i32> {
        let tests = self.cfg.at("tests");
        let (wf, title, tested) = (
            tests.at("workflow").text(),
            json::text_at(tests, "title"),
            json::text_at(tests, "tested"),
        );
        let skip: Vec<&str> = skip.split('\n').collect();
        let pass = |sha: &Value| !sha.as_str().is_some_and(|s| skip.contains(&s));
        let repo = self.repo.clone();
        if fj(&repo) {
            return self.fj_green(&wf, &title, &tested, pass);
        }
        let mut args = vec![
            "run",
            "list",
            "-R",
            &repo,
            "--workflow",
            &wf,
            "--branch",
            &self.branch,
        ];
        args.extend(["--status", "success", "-L", "50"]);
        if tested == "head" {
            args.extend(["--event", "push"]);
        }
        args.extend(["--json", "databaseId,displayTitle,headSha"]);
        let r = gh(&args, &Opt::default());
        if !r.ok() {
            return Err(r.code);
        }
        let runs = json::parse(&r.out).ok_or(1)?;
        let hit = runs.items().iter().find(|x| {
            (title.is_empty() || x.at("displayTitle").as_str() == Some(&title))
                && pass(x.at("headSha"))
        });
        let hit = hit.ok_or(1)?;
        let (id, head) = (hit.at("databaseId").text(), hit.at("headSha").text());
        if tested == "head" {
            return Ok(head);
        }
        self.store_sha(&id, head)
    }

    /// green_sha on Forgejo: the head of the newest successful WF run on BRANCH, of TITLE when set,
    /// that PASS keeps; 1 when TESTED is not `head` or Forgejo cannot list the runs.
    fn fj_green(
        &mut self,
        wf: &str,
        title: &str,
        tested: &str,
        pass: impl Fn(&Value) -> bool,
    ) -> Result<String, i32> {
        if tested != "head" {
            eprintln!("release-cut: {}: a Forgejo repo has no tested-sha store, so its tests need \"tested\": \"head\"", self.name);
            return Err(1);
        }
        let path = format!(
            "actions/runs?workflow_id={wf}&status=success&ref=refs/heads/{}&limit=50&page=1",
            self.branch
        );
        let (rc, body) = self.fget(&path, &[], false);
        let runs = json::parse(&body).filter(|_| rc == 0).ok_or(1)?;
        let hit = json::each(runs.at("workflow_runs")).into_iter().find(|r| {
            let id = r.at("workflow_id");
            (!id.truthy() || id.as_str() == Some(wf))
                && (title.is_empty() || r.at("title").as_str() == Some(title))
                && pass(r.at("commit_sha"))
        });
        Ok(hit.map_or(String::new(), |r| json::text_at(r, "commit_sha")))
    }

    /// The tested sha the artifact store pinned on GitHub run ID, HEAD when it pinned none; 1 when the
    /// project declares no store or its lister fails.
    fn store_sha(&self, id: &str, head: String) -> Result<String, i32> {
        let name = &self.name;
        let store = self.reg.field(name, "artifactStore");
        if store.is_empty() {
            eprintln!("release-cut: {name}: declares no artifactStore in project-map.json, so its tested sha cannot be read");
            return Err(1);
        }
        let store = format!("{}/{store}", super::scope::repo_path(&self.reg, name));
        let env = [("GITHUB_REPOSITORY", self.repo.as_str())];
        let o = Opt {
            env: &env,
            ..Opt::default()
        };
        let r = run(
            &[
                "timeout",
                STORE_SECS,
                "python3",
                "-I",
                &store,
                "ls",
                "tested-sha-",
                "--run",
                id,
            ],
            &o,
        );
        if !r.ok() {
            eprintln!("release-cut: {name}: artifact store ls tested-sha- --run {id} failed");
            return Err(1);
        }
        let first = r
            .out
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().next())
            .unwrap_or("");
        let pinned = first.strip_prefix("tested-sha-").unwrap_or(first);
        Ok(if pinned.is_empty() {
            head
        } else {
            pinned.to_string()
        })
    }

    /// "<runs in flight> <the first one's id or 0> <newest head> <newest id or 0> <newest conclusion>"
    /// of WF's last 20 runs (the conclusion last: it is empty for a run in flight); gh's exit when it
    /// cannot list them (75: deferred), which is also how a workflow not on the branch yet answers. On
    /// Forgejo the id is the run's number (index_in_repo, what gh-run-wait reads), its commit the head,
    /// its ended status the conclusion; a list Forgejo cannot give is 1.
    pub(super) fn cut_runs(&mut self, wf: &str) -> Result<Vec<String>, i32> {
        if !fj(&self.repo) {
            let q = r#""\([.[] | select(.status != "completed")] | length) \((first(.[] | select(.status != "completed")) | .databaseId) // 0) \(.[0].headSha // "-") \(.[0].databaseId // 0) \(.[0].conclusion // "")""#;
            let r = gh(
                &[
                    "run",
                    "list",
                    "-R",
                    &self.repo,
                    "--workflow",
                    wf,
                    "-L",
                    "20",
                    "--json",
                    "databaseId,status,conclusion,headSha",
                    "--jq",
                    q,
                ],
                &Opt::default(),
            );
            return match r.ok() {
                true => Ok(read_words(r.out.lines().next().unwrap_or(""), 5)),
                false => Err(r.code),
            };
        }
        self.fj_runs(wf)
    }

    /// cut_runs on Forgejo: the id is the run's number (index_in_repo), its commit the head, its ended
    /// status the conclusion; 1 when Forgejo cannot list them.
    fn fj_runs(&mut self, wf: &str) -> Result<Vec<String>, i32> {
        let (rc, body) = self.fget(
            &format!("actions/runs?workflow_id={wf}&limit=20&page=1"),
            &[],
            false,
        );
        let v = json::parse(&body).filter(|_| rc == 0).ok_or(1)?;
        let runs: Vec<&Value> = json::each(v.at("workflow_runs"))
            .into_iter()
            .filter(|r| {
                let id = r.at("workflow_id");
                !id.truthy() || id.as_str() == Some(wf)
            })
            .collect();
        // a Forgejo run's status once it ended; its status is its result, and it has no conclusion
        let done = |r: &Value| {
            matches!(
                r.at("status").as_str(),
                Some("success" | "failure" | "cancelled" | "skipped")
            )
        };
        let live: Vec<&&Value> = runs.iter().filter(|r| !done(r)).collect();
        let n = runs.first().copied().unwrap_or(&Value::Null);
        let first = live.first().map_or(&Value::Null, |r| r.at("index_in_repo"));
        let end = if done(n) {
            n.at("status").text()
        } else {
            String::new()
        };
        let line = format!(
            "{} {} {} {} {end}",
            live.len(),
            json::or_alt(first, "0"),
            json::or_alt(n.at("commit_sha"), "-"),
            json::or_alt(n.at("index_in_repo"), "0")
        );
        Ok(read_words(&line, 5))
    }

    /// Send WF on BRANCH with inputs version and sha: the id of the run it created (gh's run URL;
    /// Forgejo's run_number, from return_run_info), empty when the forge named none. On a failure the
    /// forge's exit, and Forgejo's message.
    pub(super) fn dispatch_cut(
        &mut self,
        wf: &str,
        ver: &str,
        sha: &str,
    ) -> Result<String, (i32, String)> {
        let v = fleet_base::text::unprefix(ver, 'v');
        if fj(&self.repo) {
            let inputs = Value::obj(vec![("version", json::text(v)), ("sha", json::text(sha))]);
            let body = Value::obj(vec![
                ("ref", json::text(&self.branch)),
                ("inputs", inputs),
                ("return_run_info", Value::Bool(true)),
            ]);
            let extra = [
                "-X",
                "POST",
                "-H",
                "Content-Type: application/json",
                "-d",
                &body.to_json(),
            ]
            .map(String::from);
            let (rc, out) = self.fget(&format!("actions/workflows/{wf}/dispatches"), &extra, false);
            // A failed POST names its cause: Forgejo's message, else the body's first line (a proxy page).
            let said = match json::parse(&out) {
                Some(j @ (Value::Obj(_) | Value::Null)) => {
                    json::text_at(&j, if rc == 0 { "run_number" } else { "message" })
                }
                _ if rc != 0 => out.lines().next().unwrap_or("").to_string(),
                _ => String::new(),
            };
            return if rc == 0 { Ok(said) } else { Err((rc, said)) };
        }
        let (version, sha) = (format!("version={v}"), format!("sha={sha}"));
        let r = gh(
            &[
                "workflow",
                "run",
                wf,
                "-R",
                &self.repo,
                "--ref",
                &self.branch,
                "-f",
                &version,
                "-f",
                &sha,
            ],
            &Opt::default(),
        );
        if !r.ok() {
            return Err((r.code, String::new()));
        }
        Ok(run_id(&r.out))
    }

    /// The budgets file on BRANCH, empty when it cannot be read; Err when gh deferred the read.
    pub(super) fn budgets(&mut self) -> Result<String, ()> {
        if fj(&self.repo) {
            let (rc, b) = self.fget(&format!("raw/{BUDGETS}?ref={}", self.branch), &[], true);
            return Ok(if rc == 0 { b } else { String::new() });
        }
        let path = format!("repos/{}/contents/{BUDGETS}?ref={}", self.repo, self.branch);
        let r = gh(&["api", &path, "-H", RAW], &Opt::quiet());
        if r.code == 75 {
            Err(())
        } else {
            Ok(r.out)
        }
    }

    /// The files BRANCH changed since HEAD (the BRANCH commit a failed cut run read) under what the cut
    /// reads from BRANCH: its workflow file (.github/workflows/WF, on Forgejo .forgejo/workflows/WF)
    /// and the config's `cut_inputs` prefixes, space-separated. Empty when none changed, HEAD is
    /// unknown or the forge cannot say, so a failed cut then waits for a newer green run as before;
    /// Err when gh deferred the compare, so the caller holds the pass. It reads the compare's first
    /// page (300 files on GitHub): a fix past it is missed.
    pub(super) fn cut_inputs_changed(&mut self, wf: &str, head: &str) -> Result<String, ()> {
        if head.is_empty() || head == "-" {
            return Ok(String::new());
        }
        let on_fj = fj(&self.repo);
        let dir = if on_fj { ".forgejo" } else { ".github" };
        let mut pre = vec![json::text(&format!("{dir}/workflows/{wf}"))];
        pre.extend(json::each(self.cfg.at("cut_inputs")).into_iter().cloned());
        let path = format!("compare/{head}...{}", self.branch);
        if on_fj {
            let (rc, body) = self.fget(&path, &[], false);
            if let Some(files) = json::parse(&body)
                .filter(|_| rc == 0)
                .and_then(|v| changed_files(&v, &pre))
            {
                return Ok(files);
            }
        } else {
            let pre = Value::Arr(pre).to_json();
            let sel = format!(
                r#"[.files[]?.filename | select(. as $f | {pre} | any(. as $p | $f | startswith($p)))] | join(" ")"#
            );
            let r = gh(
                &["api", &format!("repos/{}/{path}", self.repo), "--jq", &sel],
                &Opt::default(),
            );
            match r.code {
                0 => return Ok(trim(&r.out)),
                75 => return Err(()),
                _ => {}
            }
        }
        let msg = format!(
            "cannot compare {} {head}...{}, so no re-send of the failed cut",
            self.repo, self.branch
        );
        self.record(&msg);
        eprintln!("{msg}");
        Ok(String::new())
    }

    /// Whether the green commit SHA has the fix COMMIT: "ahead" or "identical" when it does. GitHub's
    /// compare status; Forgejo's compare has none, so the green commit has the fix when the fix adds
    /// no commit to it. Err is the read's exit.
    pub(super) fn compare(&mut self, sha: &str, commit: &str) -> Result<String, i32> {
        if !fj(&self.repo) {
            let r = gh(
                &[
                    "api",
                    &format!("repos/{}/compare/{commit}...{sha}", self.repo),
                    "--jq",
                    ".status",
                ],
                &Opt::default(),
            );
            return if r.ok() {
                Ok(trim(&r.out))
            } else {
                Err(r.code)
            };
        }
        let (rc, body) = self.fget(&format!("compare/{sha}...{commit}"), &[], false);
        let n = json::parse(&body).filter(|_| rc == 0).and_then(|v| {
            json::index(&v, "total_commits")
                .ok()
                .and_then(Value::as_f64)
        });
        n.map(|n| if n == 0.0 { "identical" } else { "behind" }.to_string())
            .ok_or(1)
    }
}

/// The seconds to wait on one run of the workflow STEM: CUT_WAIT_FACTOR times the sum of its jobs'
/// p90 minutes in the budgets text; None when it has no row with a number.
pub(super) fn budget_secs(text: &str, stem: &str) -> Option<i64> {
    let b = json::parse(text)?;
    let jobs = json::index(
        json::index(json::index(&b, "workflows").ok()?, stem).ok()?,
        "jobs",
    )
    .ok()?;
    let mut sum: Option<f64> = None;
    for j in json::each(jobs) {
        if let Some(p) = json::index(j, "p90").ok()?.as_f64() {
            *sum.get_or_insert(0.0) += p;
        }
    }
    #[allow(clippy::cast_possible_truncation)] // bounded: a numeric setting
    sum.map(|s| (s * 60.0 * CUT_WAIT_FACTOR as f64).ceil() as i64)
}

/// The compare's changed files under one of the prefixes, space-separated; None where jq would fail.
pub(super) fn changed_files(v: &Value, pre: &[Value]) -> Option<String> {
    let pre: Vec<&str> = pre.iter().map(Value::as_str).collect::<Option<_>>()?;
    let mut out = vec![];
    for f in json::each(json::index(v, "files").ok()?) {
        let file = json::index(f, "filename").ok()?.as_str()?;
        if pre.iter().any(|p| file.starts_with(p)) {
            out.push(file);
        }
    }
    Some(out.join(" "))
}

/// The run id in gh workflow run's output (its `/actions/runs/<id>` URL), empty when it printed none.
pub(super) fn run_id(out: &str) -> String {
    let ids = out.match_indices("/actions/runs/").map(|(i, m)| {
        out[i + m.len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
    });
    ids.into_iter().find(|d| !d.is_empty()).unwrap_or_default()
}
