//! Forgejo's API through curl: the token check and read (so_forgejo_auth), one call with the
//! proxy-refusal retry (so_forgejo_get), every page of a list, and the PR, statuses and checks reads
//! in gh's shape. The token goes to curl on its stdin (`-K -`), never in an argument or the
//! environment, so `ps` never shows it.

use crate::truthy;
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::remote::Hosts;
use super::{repo_host, repo_path, PAGE};

/// Tries of a call the proxy refuses (a plain-text 403) when `SO_FORGEJO_GATE_TRIES` does not name
/// a count, waits doubling between them.
pub const GATE_TRIES: u32 = 4; // mechanism: the retry count, which the refusal message reports
/// The first wait after a refusal when `SO_FORGEJO_GATE_WAIT` does not name one, in seconds.
pub const GATE_WAIT_SECS: f64 = 5.0; // mechanism: retry backoff, a test sets it to 0

/// What one curl run gave: its exit code, stdout and stderr.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reply {
    pub rc: i32,
    pub body: Vec<u8>,
    pub err: Vec<u8>,
}

/// A failed read: the exit code and why, for stderr.
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    pub rc: i32,
    pub err: String,
}

impl Fail {
    fn new(rc: i32, err: impl Into<String>) -> Fail {
        Fail {
            rc,
            err: err.into(),
        }
    }
}

/// The two effects a call has: running curl and waiting. Tests give a fake; [`Curl`] is the real one.
pub trait Net {
    fn curl(&mut self, args: &[String], stdin: &[u8]) -> Reply;
    fn sleep(&mut self, d: Duration);
}

/// curl itself: `$SO_CURL` (a name on PATH or a path), else `curl`.
pub struct Curl {
    pub program: OsString,
}

impl Curl {
    pub fn from_env() -> Curl {
        Curl {
            program: std::env::var_os("SO_CURL")
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "curl".into()),
        }
    }
}

/// An exit code as the shell reports it: 128 plus the signal for a killed process.
fn exit_code(st: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    st.code()
        .or_else(|| st.signal().map(|s| 128 + s))
        .unwrap_or(1)
}

impl Net for Curl {
    fn curl(&mut self, args: &[String], stdin: &[u8]) -> Reply {
        let spawned = Command::new(&self.program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(c) => c,
            Err(e) => {
                return Reply {
                    rc: 127,
                    body: vec![],
                    err: format!("{}: {e}\n", self.program.to_string_lossy()).into_bytes(),
                }
            }
        };
        // curl reads its config before it sends anything, and the config is one short line, so
        // this write never waits on the output pipes.
        if let Some(mut w) = child.stdin.take() {
            let _ = w.write_all(stdin);
        }
        match child.wait_with_output() {
            Ok(out) => Reply {
                rc: exit_code(out.status),
                body: out.stdout,
                err: out.stderr,
            },
            Err(e) => Reply {
                rc: 1,
                body: vec![],
                err: format!("{}: {e}\n", self.program.to_string_lossy()).into_bytes(),
            },
        }
    }

    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d);
    }
}

fn trim_newlines(b: &[u8]) -> &[u8] {
    let end = b.iter().rposition(|&c| c != b'\n').map_or(0, |i| i + 1);
    &b[..end]
}

/// May the token go to `repo`'s host, and which token: `have` (a token the caller already read)
/// when it is not empty, else what `bin` (forgejo-token) prints, asked with
/// `rbw` and `entry` as its rbw seams. rc 2: the host is not listed, nothing is read. rc 1: no
/// token, and why (forgejo-token's reason names every source it tried).
pub fn auth(
    repo: &str,
    hosts: &Hosts,
    have: &str,
    bin: &Path,
    rbw: &str,
    entry: &str,
) -> Result<String, Fail> {
    let host = repo_host(repo);
    if !hosts.listed(host) {
        return Err(Fail::new(
            2,
            format!("{host} is not in SO_FORGEJO_HOSTS, {repo} unread"),
        ));
    }
    if !have.is_empty() {
        return Ok(have.to_string());
    }
    if !crate::paths::executable(bin) {
        return Err(Fail::new(
            1,
            format!("no token: {} is missing, {repo} unread", bin.display()),
        ));
    }
    let out = Command::new(bin)
        .env("FORGEJO_TOKEN_RBW", rbw)
        .env("FORGEJO_TOKEN_ENTRY", entry)
        .stdin(Stdio::null())
        .output();
    let (ok, said) = match out {
        // On success forgejo-token prints only the token, on a failure only its reason.
        Ok(o) => {
            let mut all = o.stdout;
            all.extend_from_slice(&o.stderr);
            let said = String::from_utf8_lossy(trim_newlines(&all)).into_owned();
            (o.status.success(), said)
        }
        Err(e) => (false, format!("{}: {e}", bin.display())),
    };
    if ok && !said.is_empty() {
        return Ok(said);
    }
    let why = said.strip_prefix("forgejo-token: ").unwrap_or(&said);
    Err(Fail::new(1, format!("{why}, {repo} unread")))
}

/// The proxy's refusal: curl's HTTP-error exit with the bare body `Forbidden`. Forgejo's own errors
/// are JSON, so this one never reached it.
fn refused(r: &Reply) -> bool {
    r.rc == 22 && trim_newlines(&r.body) == b"Forbidden"
}

/// An API client for one token.
pub struct Client<N: Net> {
    pub net: N,
    pub token: String,
    /// The first wait after a refusal; each next one doubles.
    pub gate_wait: Duration,
    /// Tries of a refused call in all, at least 1.
    pub gate_tries: u32,
}

/// `SO_FORGEJO_GATE_TRIES`, else [`GATE_TRIES`] (also for a value that is not a count of 1 or more).
/// A caller that must not wait sets it to 1: agent-land's mirror_sync and fleet-dispatch's grant probe (grants.rs).
pub fn gate_tries_from_env() -> u32 {
    std::env::var("SO_FORGEJO_GATE_TRIES")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(GATE_TRIES)
}

/// `SO_FORGEJO_GATE_WAIT` in seconds, else [`GATE_WAIT_SECS`] (also for a value no `Duration` holds:
/// negative, NaN or past its range, such as 1e300).
pub fn gate_wait_from_env() -> Duration {
    std::env::var("SO_FORGEJO_GATE_WAIT")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .unwrap_or_else(|| Duration::from_secs_f64(GATE_WAIT_SECS))
}

impl<N: Net> Client<N> {
    /// One authed call, `https://HOST/api/v1/repos/OWNER/REPO/PATH` with `extra` curl arguments
    /// before the URL. On an HTTP error curl fails and the body still carries Forgejo's reason
    /// (`.message`). A call the proxy in front refuses (a plain-text `Forbidden`: on the home
    /// cluster the CrowdSec bouncer, home-config apps/crowdsec, a Traefik forwardAuth, which refuses
    /// a banned IP and every request while its decision sync is stale) is sent again, even a write,
    /// `gate_tries` in all; a refused try's stderr is dropped. Still refused, the reply has no
    /// body, rc 1, and stderr names the proxy.
    pub fn get(&mut self, repo: &str, path: &str, extra: &[String]) -> Reply {
        let mut args: Vec<String> = ["-sS", "--fail-with-body", "-K", "-", "--max-time", "30"]
            .map(String::from)
            .to_vec();
        args.extend(extra.iter().cloned());
        args.push(format!(
            "https://{}/api/v1/repos/{}/{path}",
            repo_host(repo),
            repo_path(repo)
        ));
        let config = format!("header = \"Authorization: token {}\"\n", self.token);
        let mut wait = self.gate_wait;
        let mut tries = 1;
        loop {
            let r = self.net.curl(&args, config.as_bytes());
            if !refused(&r) {
                return r;
            }
            if tries >= self.gate_tries {
                break;
            }
            self.net.sleep(wait);
            tries += 1;
            wait *= 2;
        }
        // agent-land's net_error matches "the proxy in front of Forgejo refused": reword both together.
        let what = path.split('?').next().unwrap_or(path);
        Reply {
            rc: 1,
            body: vec![],
            err: format!(
                "{}: the proxy in front of Forgejo refused {what} {tries} times with a plain-text 403 \"Forbidden\", not Forgejo's (the CrowdSec bouncer in home-config apps/crowdsec: a banned IP, or a stale decision sync)\n",
                repo_host(repo)
            )
            .into_bytes(),
        }
    }

    /// Every item of a list, [`PAGE`] a page, up to `max` pages (no cap with None): `limit` and
    /// `page` are appended to `path`. A failed page, or one that is not a JSON array, fails the read.
    pub fn pages(
        &mut self,
        repo: &str,
        path: &str,
        max: Option<usize>,
    ) -> Result<Vec<Value>, Fail> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut all = Vec::new();
        let mut page = 1;
        while max.is_none_or(|m| page <= m) {
            let got = self.list(repo, &format!("{path}{sep}limit={PAGE}&page={page}"))?;
            let full = got.len() >= PAGE;
            all.extend(got);
            if !full {
                break;
            }
            page += 1;
        }
        Ok(all)
    }

    /// One read of `path` that answers a JSON array; a failed read, or one that is not an array, fails.
    pub fn list(&mut self, repo: &str, path: &str) -> Result<Vec<Value>, Fail> {
        let r = self.get(repo, path, &[]);
        let err = String::from_utf8_lossy(&r.err).into_owned();
        if r.rc != 0 {
            return Err(Fail::new(1, err));
        }
        match serde_json::from_slice::<Value>(&r.body) {
            Ok(Value::Array(got)) => Ok(got),
            _ => Err(Fail::new(
                1,
                format!("{err}{}: {path} is not a JSON array\n", repo_host(repo)),
            )),
        }
    }

    /// One PR in gh's `pr view --json` shape ([`Pr`]). rc 3 when the forge says it does not
    /// exist: `pulls/N` is Forgejo's own 404 (JSON with a `.message`; a proxy's is not) while the
    /// repo's pull list still reads, since Forgejo also answers 404 for a private repo the token
    /// cannot see. The forge lost home-config ~#940-960 and bnb-game-servers #47-48 (merged
    /// 2026-11-14; the PR store still holds them), and each one failed a whole fleet-bench review
    /// (ar-5951). The stderr of a read that worked is passed on too.
    pub fn pr(&mut self, repo: &str, n: &str) -> Result<(Pr, String), Fail> {
        let r = self.get(repo, &format!("pulls/{n}"), &[]);
        let err = String::from_utf8_lossy(&r.err).into_owned();
        if r.rc != 0 {
            let gone = err.contains("returned error: 404")
                && serde_json::from_slice::<Value>(&r.body).is_ok_and(|v| truthy(v.get("message")))
                && self.get(repo, "pulls?limit=1", &[]).rc == 0;
            return Err(if gone {
                Fail::new(3, "")
            } else {
                Fail::new(1, err)
            });
        }
        let v: Value = serde_json::from_slice(&r.body).map_err(|e| {
            Fail::new(
                1,
                format!("{err}{}: pulls/{n} is not JSON: {e}\n", repo_host(repo)),
            )
        })?;
        Ok((Pr::from_api(&v), err))
    }

    /// Every path PR `n` changes, a rename's old path after its new one.
    pub fn pr_files(&mut self, repo: &str, n: &str) -> Result<Vec<String>, Fail> {
        Ok(self
            .pr_file_lines(repo, n)?
            .into_iter()
            .map(|(_, p)| p)
            .collect())
    }

    /// Every path PR `n` changes with the lines its change adds and deletes (a rename's old path
    /// after its new one, with the same count; None when the forge sends no count). A file with no
    /// name fails the read: a caller locks or gates on the list, so a short one must not read as whole.
    pub fn pr_file_lines(
        &mut self,
        repo: &str,
        n: &str,
    ) -> Result<Vec<(Option<u64>, String)>, Fail> {
        let path = format!("pulls/{n}/files");
        let mut out = Vec::new();
        for f in self.pages(repo, &path, None)? {
            let name = |k: &str| {
                let v = f.get(k).and_then(Value::as_str);
                v.filter(|s| !s.is_empty()).map(String::from)
            };
            let Some(new) = name("filename") else {
                let host = repo_host(repo);
                return Err(Fail::new(
                    1,
                    format!("{host}: {path} has a file with no name\n"),
                ));
            };
            let count = |k: &str| f.get(k).and_then(Value::as_u64);
            let lines = count("additions")
                .zip(count("deletions"))
                .map(|(a, d)| a + d);
            out.push((lines, new));
            out.extend(name("previous_filename").map(|old| (lines, old)));
        }
        Ok(out)
    }

    /// Every comment on PR `n`, oldest first ([`Comment`]), in one read: Forgejo's issue comment list
    /// takes no page or limit (only since and before, 15.0.11) and answers every comment, so a paged
    /// read of a PR with 50 or more would see a full page each time and never end.
    pub fn comments(&mut self, repo: &str, n: &str) -> Result<Vec<Comment>, Fail> {
        let all = self.list(repo, &format!("issues/{n}/comments"))?;
        Ok(all.iter().map(Comment::from_api).collect())
    }

    /// Every commit status on `sha`, all pages.
    pub fn statuses(&mut self, repo: &str, sha: &str) -> Result<Vec<Value>, Fail> {
        self.pages(repo, &format!("commits/{sha}/statuses"), None)
    }
}

/// One value as `jq -c` prints it, for the CLI's stdout.
pub fn json_line(v: &impl Serialize) -> Result<String, Fail> {
    serde_json::to_string(v).map_err(|e| Fail::new(1, format!("fleet-forge: {e}\n")))
}

fn field(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(Value::Null)
}

/// A Forgejo PR in the JSON shape gh's PR view prints for state, headRefName, headRefOid, body,
/// createdAt, mergedAt, closedAt, additions, deletions, changedFiles, mergeCommit, baseRefName, url,
/// isCrossRepository, mergeable and labels: so_pr_view's Forgejo side (fleet-forge pr) and
/// agent-land's pr-view (fleet land/pr.rs), the one copy of that shape. headRefName is `#N`, the
/// branch the run ledger files a Forgejo PR's runs under (schedules-sync forgejo_rows): the API's
/// head.ref reads refs/pull/N/head once the branch is deleted. `with_branch` gives the branch itself.
/// A body Forgejo sends as null is "" and an unmerged PR's mergeCommit null, as gh prints them.
/// mergeable false is UNKNOWN, never CONFLICTING: Forgejo reads false while it still checks a head.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pr {
    pub state: &'static str,
    pub head_ref_name: String,
    pub head_ref_oid: Value,
    pub body: Value,
    pub created_at: Value,
    pub merged_at: Value,
    pub closed_at: Value,
    pub additions: Value,
    pub deletions: Value,
    pub changed_files: Value,
    pub merge_commit: Option<Oid>,
    pub base_ref_name: Value,
    pub url: Value,
    pub is_cross_repository: bool,
    pub mergeable: &'static str,
    pub labels: Vec<Label>,
    /// head.ref, the PR's branch.
    #[serde(skip)]
    pub head_branch: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Oid {
    pub oid: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Label {
    pub name: Value,
}

impl Pr {
    pub fn from_api(v: &Value) -> Pr {
        let state = if truthy(v.get("merged")) {
            "MERGED"
        } else if v.get("state").and_then(Value::as_str) == Some("open") {
            "OPEN"
        } else {
            "CLOSED"
        };
        let number = match v.get("number") {
            Some(Value::String(s)) => s.clone(),
            Some(n) if !n.is_null() => n.to_string(),
            _ => "null".to_string(),
        };
        let sha = v.get("merge_commit_sha");
        let side = |s: &str| v.get(s).unwrap_or(&Value::Null);
        let full = |s: &str| {
            side(s)
                .get("repo")
                .map_or(Value::Null, |r| field(r, "full_name"))
        };
        let labels = v.get("labels").and_then(Value::as_array);
        Pr {
            state,
            head_ref_name: format!("#{number}"),
            head_ref_oid: field(side("head"), "sha"),
            body: match field(v, "body") {
                Value::Null => Value::String(String::new()),
                b => b,
            },
            created_at: field(v, "created_at"),
            merged_at: field(v, "merged_at"),
            closed_at: field(v, "closed_at"),
            additions: field(v, "additions"),
            deletions: field(v, "deletions"),
            changed_files: field(v, "changed_files"),
            merge_commit: truthy(sha).then(|| Oid {
                oid: sha.cloned().unwrap_or(Value::Null),
            }),
            base_ref_name: field(side("base"), "ref"),
            url: field(v, "html_url"),
            is_cross_repository: full("head") != full("base"),
            mergeable: if truthy(v.get("mergeable")) {
                "MERGEABLE"
            } else {
                "UNKNOWN"
            },
            labels: labels.map_or_else(Vec::new, |ls| {
                ls.iter()
                    .map(|l| Label {
                        name: field(l, "name"),
                    })
                    .collect()
            }),
            head_branch: side("head")
                .get("ref")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }
    }

    /// The PR with headRefName its branch, as gh's own reads it, for a caller that checks the branch
    /// out or fetches it (agent-land), where the run ledger's `#N` names no branch.
    pub fn with_branch(mut self) -> Pr {
        self.head_ref_name = std::mem::take(&mut self.head_branch);
        self
    }
}

/// One PR comment in the shape gh's `pr view --json comments` gives the fields fleet-dispatch's
/// adopt_close_decision reads: body ("" for a null one, as gh prints it) and createdAt.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub body: Value,
    pub created_at: Value,
}

impl Comment {
    pub fn from_api(v: &Value) -> Comment {
        Comment {
            body: match field(v, "body") {
                Value::Null => Value::String(String::new()),
                b => b,
            },
            created_at: field(v, "created_at"),
        }
    }
}

/// One entry of gh's statusCheckRollup, so fleet's pr_ci.rs reads it unchanged. It keeps its
/// context too, so that drops agent-land's REVIEW_CONTEXT verdict here as it does on GitHub.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Check {
    pub state: String,
    pub name: Value,
    pub context: Value,
    #[serde(rename = "detailsUrl")]
    pub details_url: Value,
}

/// The Actions run a status came from: the first `/actions/runs/<digits>` of its target_url.
fn run_of(url: &str) -> Option<String> {
    let mut rest = url;
    while let Some(at) = rest.find("/actions/runs/") {
        rest = &rest[at + "/actions/runs/".len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    None
}

/// jq's order of values: null < false < true < numbers < strings < arrays < objects; strings by
/// code point, arrays item by item, objects by their sorted keys and then their values.
fn jq_cmp(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn rank(v: &Value) -> u8 {
        match v {
            Value::Null => 0,
            Value::Bool(false) => 1,
            Value::Bool(true) => 2,
            Value::Number(_) => 3,
            Value::String(_) => 4,
            Value::Array(_) => 5,
            Value::Object(_) => 6,
        }
    }
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0));
            x.partial_cmp(&y).unwrap_or(Ordering::Equal)
        }
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Array(x), Value::Array(y)) => x
            .iter()
            .zip(y)
            .map(|(p, q)| jq_cmp(p, q))
            .find(|o| o.is_ne())
            .unwrap_or_else(|| x.len().cmp(&y.len())),
        (Value::Object(x), Value::Object(y)) => {
            // serde_json's Map keeps its keys sorted (no preserve_order), as jq compares them
            let kx: Vec<&String> = x.keys().collect();
            let ky: Vec<&String> = y.keys().collect();
            kx.cmp(&ky).then_with(|| {
                x.values()
                    .zip(y.values())
                    .map(|(p, q)| jq_cmp(p, q))
                    .find(|o| o.is_ne())
                    .unwrap_or(Ordering::Equal)
            })
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

/// A commit's statuses as gh's statusCheckRollup. A Forgejo status is pending, success, warning,
/// error or failure, and warning is a pass (Forgejo's own combined state does not fail on it).
/// Of each context and Actions run (a status with no run is one per context) it keeps the newest
/// post, the highest id; pr_ci.rs then keeps only each context's newest run. The combined
/// commits/SHA/status keeps whichever post came last, so on home-config PR #1521 (head 1fbd16c8)
/// run 5863 re-posted its red zomboid-scripts at 13:18:59, after run 5864's green at 13:14:08, and
/// agent-land refused a head whose newer run was green (2026-11-25, ar-5884). The order is jq's
/// `group_by([.context, ._run])`. Fails on a status with no string `status`.
pub fn checks(statuses: &[Value]) -> Result<Vec<Check>, String> {
    let mut keyed: Vec<(Value, &Value)> = statuses
        .iter()
        .map(|s| {
            let url = s.get("target_url").and_then(Value::as_str).unwrap_or("");
            let run = run_of(url).map_or(Value::Null, Value::String);
            (Value::Array(vec![field(s, "context"), run]), s)
        })
        .collect();
    keyed.sort_by(|a, b| jq_cmp(&a.0, &b.0));
    let mut out = Vec::new();
    let mut i = 0;
    while i < keyed.len() {
        let mut j = i;
        let mut best = keyed[i].1;
        while j < keyed.len() && jq_cmp(&keyed[j].0, &keyed[i].0).is_eq() {
            // jq's max_by keeps the last of equal maxima
            if jq_cmp(&field(keyed[j].1, "id"), &field(best, "id")).is_ge() {
                best = keyed[j].1;
            }
            j += 1;
        }
        let status = best
            .get("status")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("a commit status has no status: {best}"))?
            .to_ascii_uppercase();
        out.push(Check {
            state: if status == "WARNING" {
                "SUCCESS".into()
            } else {
                status
            },
            name: field(best, "context"),
            context: field(best, "context"),
            details_url: field(best, "target_url"),
        });
        i = j;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Replies in order, and every call and wait it was given.
    #[derive(Default)]
    struct Fake {
        replies: Vec<Reply>,
        calls: Vec<(Vec<String>, String)>,
        waits: Vec<Duration>,
    }

    impl Net for Fake {
        fn curl(&mut self, args: &[String], stdin: &[u8]) -> Reply {
            self.calls
                .push((args.to_vec(), String::from_utf8_lossy(stdin).into_owned()));
            if self.replies.is_empty() {
                return Reply::default();
            }
            self.replies.remove(0)
        }
        fn sleep(&mut self, d: Duration) {
            self.waits.push(d);
        }
    }

    fn reply(rc: i32, body: &str, err: &str) -> Reply {
        Reply {
            rc,
            body: body.into(),
            err: err.into(),
        }
    }

    fn client(replies: Vec<Reply>) -> Client<Fake> {
        Client {
            net: Fake {
                replies,
                ..Fake::default()
            },
            token: "tok".into(),
            gate_wait: Duration::from_secs(5),
            gate_tries: GATE_TRIES,
        }
    }

    const REPO: &str = "git.example.test/o/r";

    #[test]
    fn a_call_sends_the_token_on_stdin_and_the_url_last() {
        let mut c = client(vec![reply(0, "{}", "")]);
        let r = c.get(REPO, "pulls/7", &["-X".into(), "POST".into()]);
        assert_eq!(r.rc, 0);
        let (args, stdin) = &c.net.calls[0];
        assert_eq!(
            args.join(" "),
            "-sS --fail-with-body -K - --max-time 30 -X POST https://git.example.test/api/v1/repos/o/r/pulls/7"
        );
        assert_eq!(stdin, "header = \"Authorization: token tok\"\n");
        assert!(!args.iter().any(|a| a.contains("tok")), "never in argv");
    }

    #[test]
    fn a_plain_text_403_is_sent_again_with_doubling_waits_then_names_the_proxy() {
        let forbidden = || {
            reply(
                22,
                "Forbidden\n",
                "curl: (22) The requested URL returned error: 403\n",
            )
        };
        let mut c = client(vec![forbidden(), forbidden(), forbidden(), forbidden()]);
        let r = c.get(REPO, "pulls?state=all", &[]);
        assert_eq!(c.net.calls.len(), 4);
        assert_eq!(c.net.waits, [5, 10, 20].map(Duration::from_secs));
        assert_eq!((r.rc, r.body.is_empty()), (1, true));
        let err = String::from_utf8(r.err).unwrap();
        assert_eq!(
            err,
            "git.example.test: the proxy in front of Forgejo refused pulls 4 times with a plain-text 403 \"Forbidden\", not Forgejo's (the CrowdSec bouncer in home-config apps/crowdsec: a banned IP, or a stale decision sync)\n"
        );
        assert!(
            !err.contains("curl: (22)"),
            "a refused try's curl line is dropped"
        );
    }

    #[test]
    fn one_gate_try_names_the_proxy_without_a_wait() {
        let mut c = client(vec![reply(22, "Forbidden", ""), reply(0, "[]", "")]);
        c.gate_tries = 1;
        let r = c.get(REPO, "mirror-sync", &[]);
        assert_eq!((r.rc, c.net.calls.len()), (1, 1));
        assert!(c.net.waits.is_empty());
        assert!(String::from_utf8(r.err)
            .unwrap()
            .contains("refused mirror-sync 1 times"));
    }

    #[test]
    fn a_refusal_that_ends_returns_the_answer() {
        let mut c = client(vec![reply(22, "Forbidden", ""), reply(0, "[]", "")]);
        let r = c.get(REPO, "pulls", &[]);
        assert_eq!((r.rc, r.body.as_slice()), (0, b"[]".as_slice()));
        assert_eq!(c.net.waits.len(), 1);
    }

    #[test]
    fn forgejos_own_403_is_not_the_proxy() {
        // NEGATIVE CONTROL: a JSON 403 is Forgejo's answer, returned at once
        let mut c = client(vec![reply(
            22,
            r#"{"message":"Forbidden"}"#,
            "curl: (22) 403\n",
        )]);
        let r = c.get(REPO, "pulls", &[]);
        assert_eq!((r.rc, c.net.calls.len()), (22, 1));
        assert_eq!(r.err, b"curl: (22) 403\n");
    }

    #[test]
    fn pages_read_to_a_short_page_and_append_limit_and_page() {
        let full = serde_json::to_string(&vec![json!({"n": 1}); PAGE]).unwrap();
        let mut c = client(vec![reply(0, &full, ""), reply(0, r#"[{"n":2}]"#, "")]);
        let all = c.pages(REPO, "pulls?state=all", None).unwrap();
        assert_eq!(all.len(), PAGE + 1);
        let urls: Vec<&String> = c.net.calls.iter().map(|(a, _)| a.last().unwrap()).collect();
        assert!(
            urls[0].ends_with("/pulls?state=all&limit=50&page=1"),
            "{}",
            urls[0]
        );
        assert!(
            urls[1].ends_with("/pulls?state=all&limit=50&page=2"),
            "{}",
            urls[1]
        );

        let mut c = client(vec![reply(0, &full, "")]);
        assert_eq!(
            c.pages(REPO, "commits/abc/statuses", Some(1))
                .unwrap()
                .len(),
            PAGE
        );
        assert!(c.net.calls[0]
            .0
            .last()
            .unwrap()
            .ends_with("/commits/abc/statuses?limit=50&page=1"));
    }

    #[test]
    fn pr_files_lists_both_paths_of_a_rename_and_every_page() {
        let full = serde_json::to_string(&vec![json!({"filename": "a"}); PAGE]).unwrap();
        let last =
            r#"[{"filename":"b","previous_filename":"c"},{"filename":"d","previous_filename":""}]"#;
        let mut c = client(vec![reply(0, &full, ""), reply(0, last, "")]);
        let files = c.pr_files(REPO, "7").unwrap();
        assert_eq!(files.len(), PAGE + 3);
        assert_eq!(files[PAGE..], ["b", "c", "d"]);
        let url = c.net.calls[0].0.last().unwrap();
        assert!(url.ends_with("/pulls/7/files?limit=50&page=1"), "{url}");
        // NEGATIVE CONTROL: a file with no name fails the read, never a short list
        let mut c = client(vec![reply(0, r#"[{"filename":"a"},{}]"#, "")]);
        let err = c.pr_files(REPO, "7").unwrap_err().err;
        assert!(err.contains("a file with no name"), "{err}");
    }

    #[test]
    fn pr_file_lines_counts_what_each_change_adds_and_deletes() {
        let page = r#"[{"filename":"a","additions":1,"deletions":0},{"filename":"b","previous_filename":"c","additions":3,"deletions":4},{"filename":"d"}]"#;
        let mut c = client(vec![reply(0, page, "")]);
        let files = c.pr_file_lines(REPO, "7").unwrap();
        let want: [(Option<u64>, &str); 4] =
            [(Some(1), "a"), (Some(7), "b"), (Some(7), "c"), (None, "d")];
        assert_eq!(files, want.map(|(n, p)| (n, p.to_string())));
    }

    #[test]
    fn a_failed_or_non_array_page_fails_the_read() {
        let mut c = client(vec![reply(7, "", "curl: (7) refused\n")]);
        assert_eq!(
            c.pages(REPO, "pulls", None),
            Err(Fail::new(1, "curl: (7) refused\n"))
        );
        let mut c = client(vec![reply(0, r#"{"message":"x"}"#, "")]);
        let f = c.pages(REPO, "pulls", None).unwrap_err();
        assert!(
            f.err.contains("pulls?limit=50&page=1 is not a JSON array"),
            "{}",
            f.err
        );
    }

    #[test]
    fn a_pr_reads_in_ghs_shape() {
        let api = json!({"number": 12, "merged": true, "state": "closed", "head": {"sha": "abc", "ref": "refs/pull/12/head"},
            "body": "b", "created_at": "c", "merged_at": "m", "closed_at": "z", "additions": 3, "deletions": 4, "changed_files": 2, "merge_commit_sha": "def"});
        let mut c = client(vec![reply(0, &api.to_string(), "")]);
        let (pr, _) = c.pr(REPO, "12").unwrap();
        assert_eq!(
            serde_json::to_string(&pr).unwrap(),
            r##"{"state":"MERGED","headRefName":"#12","headRefOid":"abc","body":"b","createdAt":"c","mergedAt":"m","closedAt":"z","additions":3,"deletions":4,"changedFiles":2,"mergeCommit":{"oid":"def"},"baseRefName":null,"url":null,"isCrossRepository":false,"mergeable":"UNKNOWN","labels":[]}"##
        );
        let open = Pr::from_api(
            &json!({"number": 1, "merged": false, "state": "open", "merge_commit_sha": null}),
        );
        assert_eq!((open.state, open.merge_commit), ("OPEN", None));
        assert_eq!(Pr::from_api(&json!({"state": "closed"})).state, "CLOSED");
    }

    #[test]
    fn a_pr_reads_agent_lands_fields_and_its_branch() {
        // The fields agent-land's pr-view reads (land/pr.rs), from the API shape: a fork's PR, open,
        // a null body, Forgejo still checking the head.
        let api = json!({"number": 7, "merged": false, "state": "open", "html_url": "u", "body": null,
            "base": {"ref": "main", "repo": {"full_name": "o/r"}},
            "head": {"sha": "abc", "ref": "fix-x", "repo": {"full_name": "f/r"}},
            "mergeable": false, "created_at": "t", "merged_at": null, "merge_commit_sha": null,
            "labels": [{"name": "x", "id": 1}]});
        let pr = Pr::from_api(&api);
        assert_eq!(pr.head_ref_name, "#7", "fleet-forge keeps the ledger's #N");
        assert_eq!(
            serde_json::to_string(&pr.with_branch()).unwrap(),
            r#"{"state":"OPEN","headRefName":"fix-x","headRefOid":"abc","body":"","createdAt":"t","mergedAt":null,"closedAt":null,"additions":null,"deletions":null,"changedFiles":null,"mergeCommit":null,"baseRefName":"main","url":"u","isCrossRepository":true,"mergeable":"UNKNOWN","labels":[{"name":"x"}]}"#
        );
        let same = Pr::from_api(
            &json!({"merged": true, "mergeable": true, "merge_commit_sha": "m",
            "base": {"repo": {"full_name": "o/r"}}, "head": {"repo": {"full_name": "o/r"}}}),
        );
        assert_eq!(
            (same.state, same.mergeable, same.is_cross_repository),
            ("MERGED", "MERGEABLE", false)
        );
        // NEGATIVE CONTROL: no head at all is no branch, and no repos read as the same repo
        let bare = Pr::from_api(&json!({"state": "closed"})).with_branch();
        assert_eq!(
            (bare.head_ref_name.as_str(), bare.is_cross_repository),
            ("", false)
        );
    }

    #[test]
    fn comments_read_the_whole_list_in_one_call_in_ghs_shape() {
        // ar-10706: adopt_close_decision finds the close comment by body and createdAt. Forgejo answers
        // every comment at once, so a list longer than PAGE is still one call with no page in its URL.
        let mut api: Vec<Value> = (0..PAGE + 10)
            .map(|i| json!({"id": i, "body": "x", "created_at": "t", "user": {"login": "u"}}))
            .collect();
        api.push(
            json!({"id": 99, "body": "Superseded by #3608.", "created_at": "2026-11-28T14:25:04Z"}),
        );
        api.push(json!({"id": 100, "body": null, "created_at": "2026-11-28T14:25:09Z"}));
        let body = Value::Array(api).to_string();
        let mut c = client(vec![reply(0, &body, ""), reply(0, &body, "")]);
        let got = c.comments(REPO, "12").unwrap();
        assert_eq!(got.len(), PAGE + 12);
        assert_eq!(
            serde_json::to_string(&got[PAGE + 10..]).unwrap(),
            r#"[{"body":"Superseded by #3608.","createdAt":"2026-11-28T14:25:04Z"},{"body":"","createdAt":"2026-11-28T14:25:09Z"}]"#
        );
        assert_eq!(
            c.net.calls.len(),
            1,
            "a full list is no reason to read a page 2"
        );
        assert!(c.net.calls[0]
            .0
            .last()
            .unwrap()
            .ends_with("/issues/12/comments"));
        // NEGATIVE CONTROL: a failed read, or one that is no array, fails, never a short list
        let mut bad = client(vec![reply(22, "", "curl: (22) 500\n")]);
        assert_eq!(bad.comments(REPO, "12").unwrap_err().rc, 1);
        let mut odd = client(vec![reply(0, r#"{"message":"x"}"#, "")]);
        assert!(odd
            .comments(REPO, "12")
            .unwrap_err()
            .err
            .contains("is not a JSON array"));
    }

    #[test]
    fn a_pr_the_forge_lost_is_rc_3_only_while_the_list_reads() {
        let gone = || {
            reply(
                22,
                r#"{"message":"not found"}"#,
                "curl: (22) The requested URL returned error: 404\n",
            )
        };
        let mut c = client(vec![gone(), reply(0, "[]", "")]);
        assert_eq!(c.pr(REPO, "9").unwrap_err(), Fail::new(3, ""));
        assert!(c.net.calls[1].0.last().unwrap().ends_with("/pulls?limit=1"));
        // NEGATIVE CONTROL: the list does not read either (a token that cannot see the repo)
        let mut c = client(vec![gone(), reply(22, "{}", "")]);
        assert_eq!(c.pr(REPO, "9").unwrap_err().rc, 1);
        // NEGATIVE CONTROL: a proxy's 404 is not JSON
        let mut c = client(vec![reply(
            22,
            "Not Found",
            "curl: (22) The requested URL returned error: 404\n",
        )]);
        let f = c.pr(REPO, "9").unwrap_err();
        assert_eq!((f.rc, c.net.calls.len()), (1, 1));
        assert!(f.err.contains("404"));
    }

    #[test]
    fn checks_keep_the_newest_post_of_each_context_and_run_with_warning_a_pass() {
        let s = |id: u64, ctx: &str, url: &str, st: &str| json!({"id": id, "context": ctx, "target_url": url, "status": st});
        let all = vec![
            s(
                1,
                "ci / b",
                "https://f/o/r/actions/runs/5864/jobs/0",
                "success",
            ),
            s(
                3,
                "ci / b",
                "https://f/o/r/actions/runs/5863/jobs/0",
                "failure",
            ),
            s(
                2,
                "ci / b",
                "https://f/o/r/actions/runs/5864/jobs/0",
                "warning",
            ),
            s(4, "ci / a", "", "pending"),
            s(5, "ci / a", "", "error"),
        ];
        let got = checks(&all).unwrap();
        let rows: Vec<(String, String, String)> = got
            .iter()
            .map(|c| {
                (
                    c.state.clone(),
                    c.name.as_str().unwrap().into(),
                    c.details_url.to_string(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("ERROR".into(), "ci / a".into(), r#""""#.into()),
                (
                    "FAILURE".into(),
                    "ci / b".into(),
                    r#""https://f/o/r/actions/runs/5863/jobs/0""#.into()
                ),
                (
                    "SUCCESS".into(),
                    "ci / b".into(),
                    r#""https://f/o/r/actions/runs/5864/jobs/0""#.into()
                ),
            ]
        );
        assert_eq!(
            serde_json::to_string(&got[0]).unwrap(),
            r#"{"state":"ERROR","name":"ci / a","context":"ci / a","detailsUrl":""}"#
        );
        // NEGATIVE CONTROL: a status with no status field fails, as jq's ascii_upcase does
        assert!(checks(&[json!({"id": 1, "context": "x"})]).is_err());
    }

    /// A status with no Actions run (another CI posting each build at its own URL) is one per context: its newest post
    /// is its state (agent_land_forgejo.bats).
    #[test]
    fn a_status_with_no_actions_run_counts_only_its_newest_post_whatever_its_url() {
        let all = vec![
            json!({"id": 1, "status": "failure", "context": "ci/build", "target_url": "https://ci.example/builds/10"}),
            json!({"id": 2, "status": "success", "context": "ci/build", "target_url": "https://ci.example/builds/11"}),
        ];
        let got = checks(&all).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].state, "SUCCESS");
        // NEGATIVE CONTROL: two Actions runs of one context are two rows, for pr_ci.rs to pick the newest run
        let runs = vec![
            json!({"id": 1, "status": "failure", "context": "c", "target_url": "/o/r/actions/runs/10/jobs/0"}),
            json!({"id": 2, "status": "success", "context": "c", "target_url": "/o/r/actions/runs/11/jobs/0"}),
        ];
        assert_eq!(checks(&runs).unwrap().len(), 2);
    }

    #[test]
    fn jq_orders_null_first_then_strings_by_code_point() {
        let mut v = vec![json!("b"), json!(null), json!(2), json!("B"), json!(false)];
        v.sort_by(jq_cmp);
        assert_eq!(
            v,
            [json!(null), json!(false), json!(2), json!("B"), json!("b")]
        );
        assert_eq!(
            run_of("x/actions/runs/abc/actions/runs/12/jobs"),
            Some("12".into())
        );
        assert_eq!(run_of("https://f/o/r/commit/1"), None);
    }

    #[test]
    fn auth_refuses_an_unlisted_host_and_takes_a_token_already_read() {
        let hosts = Hosts("git.example.test".into());
        let none = Path::new("/nonexistent/forgejo-token");
        let f = auth("other.test/o/r", &hosts, "tok", none, "rbw", "e").unwrap_err();
        assert_eq!(
            f,
            Fail::new(
                2,
                "other.test is not in SO_FORGEJO_HOSTS, other.test/o/r unread"
            )
        );
        assert_eq!(auth(REPO, &hosts, "tok", none, "rbw", "e").unwrap(), "tok");
        let f = auth(REPO, &hosts, "", none, "rbw", "e").unwrap_err();
        assert_eq!(
            f,
            Fail::new(
                1,
                format!("no token: {} is missing, {REPO} unread", none.display())
            )
        );
    }
}
