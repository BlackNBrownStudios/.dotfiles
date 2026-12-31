//! The forge adapter's PR reads and writes, as `agent-land store` ops. GitHub is read
//! through gh, Forgejo through agent-core's client (`forge::client_for`, the token on stdin or the landing's own).
//! Every op takes the landing as `--pr N --repo OWNER/REPO --fj HOST/OWNER/REPO --pr-ref OWNER/REPO#N`
//! (`--repo` is gh's `-R`, empty for the checkout's own; `--fj` empty on a GitHub landing), and every
//! failure is exit 1 with the forge's reason last on stderr, never a usage exit, so the caller reads it as
//! the op's own "no".
//!
//! - `fj-detect`: `REMOTE HOST/OWNER/REPO` when this checkout lands on Forgejo, nothing for GitHub, exit 1
//!   with the line saying why for a Forgejo-canonical checkout with no remote on a listed host.
//! - `pr-edit-body`: stdin (after the token line) becomes the PR body.
//! - `pr-post-status -- SHA STATE CONTEXT DESCRIPTION`: one commit status on SHA.
//! - `branch-policy -- REPO BASE`: `KEY VALUE` lines for what BASE asks of a head's checks (strict,
//!   required, required_names, queue), only those it sets.
//! - `mirror-sync --tries N --poll S -- OWNER/REPO MERGED BASE`: the line saying whether the mirror has
//!   the merge; always exit 0.
//!
//! The PR's reads are functions a landing calls (`gate::facts`), not ops, each returning what a call left (`Ran`):
//! - `view FIELDS JQ`: `gh pr view --json FIELDS -q JQ`; on Forgejo the API's PR in gh's field names
//!   (agent-core `forge::api::Pr`, the shape fleet-forge's pr prints too), so one query reads both
//!   (`read_query`); a PR the forge lost exits 3, as fleet-forge's pr does.
//! - `files`: the PR's changed paths on Forgejo, one a line, a rename's old path too (GitHub stays
//!   forge_pr gh-files, which reads a diff too big for GitHub from the checkout).
//! - `statuses SHA`: the commit's statuses as one JSON array, every page.
//! - `head_checks SHA`: Forgejo's statuses on SHA in gh's check shape.
//!
//! Why each piece is here:
//! - Forgejo's mergeable reads false while it is still checking a pushed head, so false is UNKNOWN:
//!   catch_up polls it out, and the merge step names a real conflict.
//! - A refusal ends stderr with Forgejo's reason (a protected branch, a 409 stale head), or the
//!   client's line naming the proxy that refused it before Forgejo saw it, which fail prints last.
//! - A rename's old path is listed: moving a file out of a Judge authority name is critical
//!   (validate gate).
//! - Statuses are read on every page, since CI statuses posted after a verdict would push it off the
//!   first one; Forgejo's own list, not head_checks, which reads a warning as a pass.
//! - gh from a checkout reaped under a running landing runs from /, with the PR's repo in GH_REPO, as
//!   the checkout named it (ar-9819).
//! - Branch policy on Forgejo is the protection rule named BASE: enable_status_check refuses a head
//!   without passing statuses (required), block_on_outdated_branch a head that is behind (strict).
//!   Reading the rules takes repo admin, which a fleet token lacks (a 403 on home-config, ar-10593), so
//!   an unread rule falls back to BASE's own branch read: its enable_status_check gives required, and
//!   strict is no, since Forgejo's merge itself refuses a head block_on_outdated_branch finds behind.
//! - The mirror is a project-map key of its own (a tracker's forgejo_mirror on forges.forgejo), since a
//!   tracker's forgejo slug marks the repo Forgejo-canonical (session_outcomes `mapped`).
//! - After a GitHub merge the mirror is asked to sync, so a job that reads it sees the merge now, not
//!   at its next pull, up to 10 minutes on: the private repo's queue-doc reads public main there
//!   (.dotfiles-private#358 after #5320, ar-8672). The POST only queues the pull, so the mirror is read
//!   for the merge commit, `--tries` times `--poll` seconds apart. The landing is done, so a refusal or
//!   a slow pull is a line, never a failure, and a proxy refusal is tried once.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use agent_core::forge::api::{self, Client, Fail, Net};
use agent_core::forge::remote::{self, Hosts, NotForgejo};

use super::cli::NO_ANSWER;
use super::plumb::lastline;
use crate::kept::Ran;
use fleet_base::call::{emit, strs, whole, Call};
use fleet_base::json::{self, Value};

/// The landing flags every PR op takes.
pub(super) const PR_FLAGS: [&str; 4] = ["--pr", "--repo", "--fj", "--pr-ref"];

/// The ops this module answers, each with the words it takes.
pub(super) const OPS: [(&str, usize); 5] = [
    ("fj-detect", 0),
    ("pr-edit-body", 0),
    ("pr-post-status", 4),
    ("branch-policy", 2),
    ("mirror-sync", 3),
];

/// The flags OP takes.
pub(super) fn takes(op: &str, k: &str) -> bool {
    match op {
        "fj-detect" => false,
        "mirror-sync" => k == "--tries" || k == "--poll",
        _ => super::cli::arity(&OPS, op).is_some() && PR_FLAGS.contains(&k),
    }
}

/// The landing's PR.
pub(super) struct Pr {
    pub(super) n: String,
    pub(super) repo: String,
    pub(super) fj: String,
    pub(super) pr_ref: String,
}

impl Pr {
    pub(super) fn of(c: &Call) -> Pr {
        let flag = |k: &str| c.flag(k).unwrap_or("").to_string();
        Pr {
            n: flag("--pr"),
            repo: flag("--repo"),
            fj: flag("--fj"),
            pr_ref: flag("--pr-ref"),
        }
    }

    /// `OWNER/REPO` of `--pr-ref`.
    pub(super) fn owner_repo(&self) -> &str {
        self.pr_ref
            .rsplit_once('#')
            .map_or(&self.pr_ref, |(r, _)| r)
    }

    /// gh's `-R OWNER/REPO` when the landing names one.
    pub(super) fn r(&self) -> Vec<String> {
        if self.repo.is_empty() {
            vec![]
        } else {
            vec!["-R".into(), self.repo.clone()]
        }
    }
}

/// A failed forge check: its why on stderr, exit 1.
fn no(f: Fail) -> i32 {
    crate::forge::fail(f);
    NO_ANSWER
}

/// A failed gh: its stdout and its stderr, each for its own stream.
pub(super) struct GhFail {
    pub(super) out: Vec<u8>,
    pub(super) err: String,
}

impl GhFail {
    /// Both, stdout first, as one text to match on.
    pub(super) fn text(&self) -> String {
        format!("{}{}", String::from_utf8_lossy(&self.out), self.err)
    }

    /// Each on its own stream, exit 1, as a read leaves them.
    fn ran(self) -> Ran {
        Ran {
            rc: NO_ANSWER,
            out: String::from_utf8_lossy(&self.out).into_owned(),
            err: self.err,
        }
    }

    /// Each on its own stream; exit 1.
    fn show(self) -> i32 {
        let _ = std::io::stdout().write_all(&self.out);
        eprint!("{}", self.err);
        NO_ANSWER
    }
}

/// CMD, a gh call, from / when this cwd was reaped under the landing: every sh or bash started in a
/// deleted cwd prints a "shell-init: ... getcwd" warning, which a failed call's last line named in place
/// of the error (ar-9819). The PR's repo is in GH_REPO for it, as the checkout named it before, unless
/// one is set (`-R`, when the caller passes it, still wins).
pub(super) fn reaped(cmd: &mut Command, pr: &Pr) {
    from_root(cmd, pr, std::env::current_dir().is_err());
}

/// [`reaped`] of a cwd that is GONE or not.
fn from_root(cmd: &mut Command, pr: &Pr, gone: bool) {
    if gone {
        cmd.current_dir("/");
        if let Some(repo) = gh_repo(pr) {
            cmd.env("GH_REPO", repo);
        }
    }
}

/// [`reaped`] of an in-process `agent-core forge` call: its children run from `/`, GH_REPO set.
pub(super) fn reaped_sys(sys: &mut crate::forge_pr::Sys, pr: &Pr) {
    if std::env::current_dir().is_err() {
        sys.cwd = Some("/".into());
        if let Some(repo) = gh_repo(pr) {
            sys.env.push(("GH_REPO".into(), repo));
        }
    }
}

/// The GH_REPO a reaped call sets: the PR's repo, unless one is set or the ref names none.
fn gh_repo(pr: &Pr) -> Option<String> {
    let held = !fleet_base::var("GH_REPO").is_empty();
    (pr.owner_repo().contains('/') && pr.pr_ref.contains('#') && !held)
        .then(|| pr.owner_repo().to_string())
}

/// CMD's output with INPUT on its stdin. A program that exits before it reads its input (gh on a 403)
/// breaks the pipe: its own exit and stderr are the answer then, not the write's error.
fn fed(cmd: &mut Command, input: &[u8]) -> std::io::Result<std::process::Output> {
    let mut child = fleet_base::spawn(cmd.stdin(Stdio::piped()))?;
    let wrote = child
        .stdin
        .take()
        .map_or(Ok(()), |mut w| w.write_all(input));
    let out = child.wait_with_output()?;
    match wrote {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e),
        _ => Ok(out),
    }
}

/// gh, its stdout on success (a warning on stderr is dropped), else what
/// it printed. From a reaped cwd it runs from /, with the PR's repo in GH_REPO unless one is set.
pub(super) fn gh(args: &[String], input: Option<&[u8]>, pr: &Pr) -> Result<Vec<u8>, GhFail> {
    #[cfg(test)]
    if let Some(r) = fleet_base::test_util::calls::answer_in("gh", args, input) {
        return match r.rc {
            0 => Ok(r.out.into_bytes()),
            _ => Err(GhFail {
                out: r.out.into_bytes(),
                err: r.err,
            }),
        };
    }
    let mut cmd = Command::new("gh");
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    reaped(&mut cmd, pr);
    let out = match input {
        None => fleet_base::output(cmd.stdin(Stdio::null())),
        Some(b) => fed(&mut cmd, b),
    };
    match out {
        Ok(o) if o.status.success() => Ok(o.stdout),
        Ok(o) => Err(GhFail {
            out: o.stdout,
            err: String::from_utf8_lossy(&o.stderr).into_owned(),
        }),
        Err(e) => Err(GhFail {
            out: vec![],
            err: format!("gh: {e}\n"),
        }),
    }
}

/// A gh call whose answer is its exit: stdout as is (dropped unless `show`), a failure's output on
/// its own streams and exit 1.
pub(super) fn gh_out(args: &[String], input: Option<&[u8]>, pr: &Pr, show: bool) -> i32 {
    match gh(args, input, pr) {
        Ok(out) => {
            if show {
                let _ = std::io::stdout().write_all(&out);
            }
            0
        }
        Err(f) => f.show(),
    }
}

/// A client for the PR's Forgejo repo with the token on stdin.
fn client(fj: &str) -> Result<Client<api::Curl>, Fail> {
    client_with(fj, &crate::forge::held_token())
}

/// A client for the PR's Forgejo repo with TOKEN, the one a landing holds.
fn client_with(fj: &str, token: &str) -> Result<Client<api::Curl>, Fail> {
    crate::forge::client_for(fj, token)
}

/// A fact that reads only Forgejo, asked of a GitHub landing (no --fj): the read's own "no", not a refusal.
fn forgejo_only(read: &str) -> Ran {
    Ran {
        rc: NO_ANSWER,
        out: String::new(),
        err: format!("{read} reads Forgejo: a GitHub landing (no --fj) has no answer\n"),
    }
}

/// A fact read: LINE on stdout, exit 0.
fn said(line: String) -> Ran {
    said_lines([line])
}

/// A fact read: each of LINES on stdout, exit 0.
fn said_lines(lines: impl IntoIterator<Item = String>) -> Ran {
    Ran {
        rc: 0,
        out: lines.into_iter().map(|l| format!("{l}\n")).collect(),
        err: String::new(),
    }
}

/// A failed forge read: its why on stderr, newline-ended, exit RC.
fn missed(f: Fail, rc: i32) -> Ran {
    let end = if f.err.is_empty() || f.err.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    Ran {
        rc,
        out: String::new(),
        err: format!("{}{end}", f.err),
    }
}

/// A one-line forge read, or the why of its failure.
fn reply(r: Result<String, Fail>) -> Ran {
    r.map_or_else(|f| missed(f, NO_ANSWER), said)
}

/// A gh read: its stdout as is, else what it printed on its own streams.
fn gh_read(args: &[String], pr: &Pr) -> Ran {
    match gh(args, None, pr) {
        Ok(out) => Ran {
            rc: 0,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::new(),
        },
        Err(f) => f.ran(),
    }
}

/// Forgejo's reason in a refused reply's body: `.message`, nothing for a body with none, the body
/// itself when it is not a JSON object.
fn reason(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    match json::parse(&text) {
        Some(v @ Value::Obj(_)) => Some(v.at("message"))
            .filter(|m| m.truthy())
            .map(Value::text)
            .unwrap_or_default(),
        Some(Value::Null) => String::new(),
        _ => text.trim_end_matches('\n').to_string(),
    }
}

/// One authed write: the client's stderr, `Ok` when Forgejo took it, else with `Forgejo: REASON` last.
fn send<N: Net>(
    cl: &mut Client<N>,
    fj: &str,
    method: &str,
    path: &str,
    data: &str,
) -> Result<String, String> {
    let args = strs(&[
        "-X",
        method,
        "-H",
        "Content-Type: application/json",
        "--data-binary",
        data,
    ]);
    let r = cl.get(fj, path, &args);
    let mut err = String::from_utf8_lossy(&r.err).into_owned();
    if r.rc == 0 {
        return Ok(err);
    }
    let why = reason(&r.body);
    if !why.is_empty() {
        err.push_str(&format!("Forgejo: {why}\n"));
    }
    Err(err)
}

/// One authed write to the PR's Forgejo repo, its stderr printed; its exit.
pub(super) fn fj_send(fj: &str, method: &str, path: &str, data: &str) -> i32 {
    let mut cl = match client(fj) {
        Ok(cl) => cl,
        Err(f) => return no(f),
    };
    match send(&mut cl, fj, method, path, data) {
        Ok(err) => {
            eprint!("{err}");
            0
        }
        Err(err) => {
            eprint!("{err}");
            NO_ANSWER
        }
    }
}

/// The Forgejo PR as gh's `pr view` prints it (agent-core `forge::api::Pr`, headRefName the branch
/// agent-land checks out), one JSON line. A PR the forge lost is Client::pr's rc 3, its line said.
fn fj_pr<N: Net>(cl: &mut Client<N>, fj: &str, n: &str) -> Result<String, Fail> {
    let (pr, err) = cl.pr(fj, n).map_err(|mut f| {
        if f.rc == 3 {
            f.err = format!("Forgejo: {fj} has no PR #{n} (a 404 while its pull list reads)\n");
        }
        f
    })?;
    eprint!("{err}");
    api::json_line(&pr.with_branch())
}

/// What QUERY, one a landing gives `gh pr view -q`, reads of a PR, as `jq -r` prints it: `.a.b` paths
/// joined by ` + " " + ` (one that is no string through `(... | tostring)`), the labels' names, or
/// `{a, b} | tojson`. None for a query of any other shape.
fn read_query(pr: &Value, query: &str) -> Option<String> {
    if query == r#"[.labels[].name] | join(" ")"# {
        let labels = pr.at("labels").items();
        let names: Vec<String> = labels.iter().map(|l| l.at("name").text()).collect();
        return Some(names.join(" "));
    }
    let word = |k: &str| !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric());
    let object = query
        .strip_prefix('{')
        .and_then(|q| q.strip_suffix("} | tojson"));
    if let Some(keys) = object {
        let keys: Vec<&str> = keys.split(", ").collect();
        return keys
            .iter()
            .all(|k| word(k))
            .then(|| pr.fields(&keys).to_json());
    }
    let terms: Vec<&str> = query.split(r#" + " " + "#).collect();
    let mut out = Vec::new();
    for term in &terms {
        let shown = term
            .strip_prefix('(')
            .and_then(|t| t.strip_suffix(" | tostring)"));
        let path: Vec<&str> = shown
            .unwrap_or(term)
            .strip_prefix('.')?
            .split('.')
            .collect();
        if !path.iter().all(|k| word(k)) {
            return None;
        }
        out.push(match pr.dig(&path) {
            // jq adds null to a string as nothing
            Value::Null if shown.is_none() && terms.len() > 1 => String::new(),
            v => v.text(),
        });
    }
    Some(out.join(" "))
}

/// pr-view on Forgejo: the PR shaped as gh's, read as QUERY asks.
fn fj_view(pr: &Pr, token: &str, query: &str) -> Ran {
    let raw = match client_with(&pr.fj, token).and_then(|mut cl| fj_pr(&mut cl, &pr.fj, &pr.n)) {
        Ok(raw) => raw,
        Err(f) => {
            let rc = if f.rc == 3 { 3 } else { NO_ANSWER };
            return missed(f, rc);
        }
    };
    match json::parse(&raw).and_then(|v| read_query(&v, query)) {
        Some(text) => said(text),
        None => Ran {
            rc: NO_ANSWER,
            out: String::new(),
            err: format!("agent-land: pr-view reads no '{query}' on Forgejo\n"),
        },
    }
}

/// GitHub's statuses, every page of `gh api --paginate` (a stream of arrays), as one array.
fn joined(pages: &str) -> Value {
    Value::Arr(
        json::values(pages)
            .iter()
            .flat_map(|p| p.items().to_vec())
            .collect(),
    )
}

/// What a base asks of a head's checks, each `None` where the read sets nothing.
#[derive(Debug, Default, PartialEq)]
struct Policy {
    strict: Option<&'static str>,
    required: Option<&'static str>,
    required_names: Option<String>,
    queue: Option<&'static str>,
}

impl Policy {
    fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (k, v) in [
            ("strict", self.strict.map(str::to_string)),
            ("required", self.required.map(str::to_string)),
            ("required_names", self.required_names.clone()),
            ("queue", self.queue.map(str::to_string)),
        ] {
            if let Some(v) = v {
                out.push(format!("{k} {v}"));
            }
        }
        out
    }
}

fn is_rule(r: &Value, base: &str) -> bool {
    r.at("rule_name") == &Value::Str(base.to_string())
}

/// Forgejo's protection rules (`branch_protections`), as read: the rule named BASE.
fn fj_rules(out: &str, base: &str) -> Policy {
    let rules = json::parse(out).unwrap_or(Value::Null);
    let has = |k: &str| {
        rules
            .items()
            .iter()
            .any(|r| is_rule(r, base) && r.at(k).truthy())
    };
    Policy {
        required: has("enable_status_check").then_some("yes"),
        strict: (!has("block_on_outdated_branch")).then_some("no"),
        ..Policy::default()
    }
}

/// BASE's own branch read, when its rules are not readable.
fn fj_branch(out: &str) -> Policy {
    let b = json::parse(out).unwrap_or(Value::Null);
    Policy {
        required: (b.at("enable_status_check") == &Value::Bool(true)).then_some("yes"),
        strict: Some("no"),
        ..Policy::default()
    }
}

fn rsc(r: &Value) -> bool {
    r.at("type") == &Value::Str("required_status_checks".into())
}

/// GitHub's rules on BASE (`rules/branches/BASE`), and whether the classic protection is still to read:
/// it is, unless a required-checks rule is strict.
fn gh_rules(out: &str) -> (Policy, bool) {
    let Some(Value::Arr(rules)) = json::parse(out) else {
        return (
            Policy {
                required_names: Some("[]".into()),
                queue: Some("unread"),
                ..Policy::default()
            },
            false,
        );
    };
    let checks = |r: &Value| {
        r.at("parameters")
            .at("required_status_checks")
            .items()
            .to_vec()
    };
    let queue = rules
        .iter()
        .any(|r| r.at("type") == &Value::Str("merge_queue".into()));
    let required = rules.iter().any(|r| rsc(r) && !checks(r).is_empty());
    let names: Vec<Value> = rules
        .iter()
        .filter(|r| rsc(r))
        .flat_map(|r| {
            checks(r)
                .iter()
                .map(|c| c.at("context").clone())
                .collect::<Vec<_>>()
        })
        .collect();
    let strict = rules.iter().any(|r| {
        rsc(r)
            && r.at("parameters")
                .at("strict_required_status_checks_policy")
                == &Value::Bool(true)
    });
    let p = Policy {
        queue: queue.then_some("yes"),
        required: required.then_some("yes"),
        required_names: Some(Value::Arr(names).to_json()),
        ..Policy::default()
    };
    (p, !strict)
}

/// The check names GitHub's rules on BASE require (`rules/branches/BASE`), None when OUT is no such answer.
pub(super) fn gh_required(out: &str) -> Option<Vec<String>> {
    let (p, _) = gh_rules(out);
    let names = json::parse(&p.required_names?)?;
    let names = names.items().iter().filter_map(Value::as_str);
    (p.queue != Some("unread")).then(|| names.map(String::from).collect())
}

/// GitHub's classic protection on BASE (`branches/BASE/protection`) over the rules' policy: its
/// contexts join the names, and a 404 (no protection) is not strict.
fn gh_protection(mut p: Policy, read: Result<&str, &str>) -> Policy {
    let out = match read {
        Ok(out) => out,
        Err(e) => {
            if e.contains("(HTTP 404)") {
                p.strict = Some("no");
            }
            return p;
        }
    };
    let Some(v @ Value::Obj(_)) = json::parse(out) else {
        p.required_names = Some("[]".into());
        p.strict = Some("no");
        return p;
    };
    let rsc = v.at("required_status_checks");
    let contexts = rsc.at("contexts").items();
    let checks = rsc.at("checks").items();
    if !contexts.is_empty() || !checks.is_empty() {
        p.required = Some("yes");
    }
    let prev = p.required_names.as_deref().and_then(json::parse);
    let mut names: Vec<Value> = prev.as_ref().map_or(&[][..], Value::items).to_vec();
    names.extend(contexts.iter().cloned());
    names.extend(checks.iter().map(|c| c.at("context").clone()));
    names.sort_by(json::cmp);
    names.dedup_by(|a, b| json::cmp(a, b) == std::cmp::Ordering::Equal);
    p.required_names = Some(Value::Arr(names).to_json());
    if rsc.at("strict") != &Value::Bool(true) {
        p.strict = Some("no");
    }
    p
}

/// branch-policy: the base's policy on the PR's forge; a read that fails sets nothing but `queue unread`
/// on GitHub, so agent-land's exit still disarms a PR there (`disarm` in queue.rs).
fn branch_policy(pr: &Pr, repo: &str, base: &str) -> Policy {
    if !pr.fj.is_empty() {
        let Ok(mut cl) = client(&pr.fj) else {
            return Policy::default();
        };
        return fj_policy(&mut cl, &pr.fj, base);
    }
    let rules = format!("repos/{repo}/rules/branches/{base}");
    let Ok(out) = gh(&strs(&["api", &rules]), None, pr) else {
        return Policy {
            queue: Some("unread"),
            ..Policy::default()
        };
    };
    let (p, more) = gh_rules(&String::from_utf8_lossy(&out));
    if !more {
        return p;
    }
    let prot = format!("repos/{repo}/branches/{base}/protection");
    match gh(&strs(&["api", &prot]), None, pr) {
        Ok(out) => gh_protection(p, Ok(&String::from_utf8_lossy(&out))),
        Err(f) => gh_protection(p, Err(&f.text())),
    }
}

fn fj_policy<N: Net>(cl: &mut Client<N>, fj: &str, base: &str) -> Policy {
    let r = cl.get(fj, "branch_protections", &[]);
    if r.rc == 0 {
        return fj_rules(&String::from_utf8_lossy(&r.body), base);
    }
    let r = cl.get(fj, &format!("branches/{base}"), &[]);
    if r.rc == 0 {
        fj_branch(&String::from_utf8_lossy(&r.body))
    } else {
        Policy::default()
    }
}

/// `HOST/OWNER/REPO` of REPO's Forgejo pull mirror in the project map.
fn mirror_in(map: &Value, repo: &str) -> Option<String> {
    let host = map.at("forges").at("forgejo").as_str().unwrap_or("");
    if host.is_empty() {
        return None;
    }
    let Value::Obj(trackers) = map.at("trackers") else {
        return None;
    };
    let named = |t: &Value| {
        t.at("github")
            .as_str()
            .is_some_and(|g| g.to_lowercase() == repo.to_lowercase())
    };
    let m = trackers
        .iter()
        .map(|(_, t)| t)
        .find(|t| matches!(t, Value::Obj(_)) && named(t) && t.at("forgejo_mirror").truthy())?;
    Some(format!("{host}/{}", m.at("forgejo_mirror").text()))
}

/// The project map the forge reads use: SO_PROJECT_MAP, else the stowed one.
pub(super) fn so_map() -> String {
    let home = fleet_base::var("HOME");
    crate::var_or(
        "SO_PROJECT_MAP",
        &format!("{home}/.config/shared-hooks/project-map.json"),
    )
}

/// `HOST/OWNER/REPO` of the repo's Forgejo pull mirror, by [`so_map`].
pub(super) fn mirror_of(repo: &str) -> Option<String> {
    let map = json::parse(&std::fs::read_to_string(so_map()).ok()?)?;
    mirror_in(&map, repo)
}

/// mirror-sync on mirror M: POST mirror-sync, then read M for MERGED up to `tries` times, `wait`
/// between reads. The line saying how it went.
fn sync<N: Net>(
    cl: Result<Client<N>, Fail>,
    m: &str,
    merged: &str,
    base: &str,
    (tries, poll): (u32, u64),
    mut wait: impl FnMut(u64),
) -> String {
    let short = json::head(merged, 8);
    let why = match cl {
        Err(f) => f.err.trim_end().to_string(),
        Ok(mut cl) => {
            cl.gate_tries = 1;
            let r = cl.get(m, "mirror-sync", &strs(&["-X", "POST"]));
            if r.rc == 0 {
                let mut try_ = 1;
                while cl.get(m, &format!("git/commits/{merged}"), &[]).rc != 0 {
                    if try_ >= tries {
                        let s = u64::from(tries.saturating_sub(1)) * poll;
                        return format!("mirror: asked {m} to sync, and it still lacks {short} after {s}s; a job that reads it may see the old {base}");
                    }
                    wait(poll);
                    try_ += 1;
                }
                return format!("mirror: {m} has {short}");
            }
            let msg = json::parse(&String::from_utf8_lossy(&r.body))
                .map(|v| v.at("message").clone())
                .filter(|v| v.truthy())
                .map(|v| v.text());
            msg.unwrap_or_else(|| lastline(&String::from_utf8_lossy(&r.err)).to_string())
        }
    };
    let why = if why.is_empty() { "no answer" } else { &why };
    format!("mirror: {m} not synced ({why}); it pulls on its own interval")
}

/// fj-detect: the Forgejo remote of the checkout, nothing on GitHub.
fn detect() -> i32 {
    let state = remote::state_dir();
    let hosts = Hosts::from_env();
    match remote::forge_remote(".", &hosts, &state) {
        Ok((name, repo)) => {
            emit(format!("{name} {repo}"));
            0
        }
        Err(NotForgejo::GitHub) => 0,
        Err(NotForgejo::Unlisted) => {
            let top = remote::git(".", &["rev-parse", "--show-toplevel"]).unwrap_or_default();
            emit(format!("{top} is Forgejo-canonical, but none of its remotes is on a host SO_FORGEJO_HOSTS lists ({}): add the Forgejo remote, or list its host in nightly-measure.conf", hosts.0));
            NO_ANSWER
        }
    }
}

/// The PR's body on either forge (Forgejo reads the held token on stdin), else the last line of why not.
pub(super) fn body_of(pr: &Pr) -> Result<String, String> {
    let why = |text: &str| lastline(text.trim_end_matches('\n')).to_string();
    if !pr.fj.is_empty() {
        let raw = client(&pr.fj)
            .and_then(|mut cl| fj_pr(&mut cl, &pr.fj, &pr.n))
            .map_err(|f| why(&f.err))?;
        return match json::parse(&raw).as_ref().map(|v| v.at("body")) {
            Some(Value::Str(body)) => Ok(body.clone()),
            Some(_) => Ok(String::new()),
            None => Err(why(&raw)),
        };
    }
    gh_text(&pr_args(pr, "view", &["--json", "body", "-q", ".body"]), pr)
}

/// `gh pr VERB <n>` on the landing's repo, then TAIL.
pub(super) fn pr_args(pr: &Pr, verb: &str, tail: &[&str]) -> Vec<String> {
    let mut a = strs(&["pr", verb, &pr.n]);
    a.extend(pr.r());
    a.extend(strs(tail));
    a
}

/// gh's stdout without the trailing newlines, else the last line it printed.
pub(super) fn gh_text(a: &[String], pr: &Pr) -> Result<String, String> {
    match gh(a, None, pr) {
        Ok(out) => Ok(String::from_utf8_lossy(&out)
            .trim_end_matches('\n')
            .to_string()),
        Err(f) => Err(lastline(f.text().trim_end_matches('\n')).to_string()),
    }
}

/// The PR's FIELDS read as QUERY asks: `gh pr view --json FIELDS -q QUERY`, on Forgejo the API's PR in gh's field
/// names.
pub(super) fn view(pr: &Pr, token: &str, fields: &str, query: &str) -> Ran {
    if !pr.fj.is_empty() {
        return fj_view(pr, token, query);
    }
    gh_read(&pr_args(pr, "view", &["--json", fields, "-q", query]), pr)
}

/// pr-edit-body: the body is stdin after the token line.
fn edit_body(c: &Call, pr: &Pr) -> Result<i32, String> {
    // The token line first on either forge, so the body is the rest of stdin.
    let token = crate::forge::held_token();
    let body = c.stdin_bytes()?;
    if pr.fj.is_empty() {
        let a = pr_args(pr, "edit", &["--body-file", "-"]);
        return Ok(gh_out(&a, Some(&body), pr, true));
    }
    let mut cl = match crate::forge::client_for(&pr.fj, &token) {
        Ok(cl) => cl,
        Err(f) => return Ok(no(f)),
    };
    let data = Value::obj(vec![(
        "body",
        Value::Str(String::from_utf8_lossy(&body).into_owned()),
    )]);
    let sent = send(
        &mut cl,
        &pr.fj,
        "PATCH",
        &format!("pulls/{}", pr.n),
        &data.to_json(),
    );
    let (Ok(err) | Err(err)) = &sent;
    eprint!("{err}");
    Ok(if sent.is_ok() { 0 } else { NO_ANSWER })
}

/// The PR's changed paths on Forgejo, one a line.
pub(super) fn files(pr: &Pr, token: &str) -> Ran {
    if pr.fj.is_empty() {
        return forgejo_only("pr-files");
    }
    match client_with(&pr.fj, token).and_then(|mut cl| cl.pr_files(&pr.fj, &pr.n)) {
        Ok(files) => said_lines(files),
        Err(f) => missed(f, NO_ANSWER),
    }
}

/// Every commit status on SHA, one JSON array.
pub(super) fn statuses(pr: &Pr, token: &str, sha: &str) -> Ran {
    if !pr.fj.is_empty() {
        return reply(
            client_with(&pr.fj, token)
                .and_then(|mut cl| cl.statuses(&pr.fj, sha))
                .and_then(|all| api::json_line(&all)),
        );
    }
    let path = format!(
        "repos/{}/commits/{sha}/statuses?per_page=100",
        pr.owner_repo()
    );
    match gh(&strs(&["api", &path, "--paginate"]), None, pr) {
        Ok(out) => said(joined(&String::from_utf8_lossy(&out)).to_json()),
        Err(f) => f.ran(),
    }
}

/// pr-post-status SHA STATE CONTEXT DESCRIPTION.
fn post_status(pr: &Pr, sha: &str, fields: [(&str, &str); 3]) -> i32 {
    if !pr.fj.is_empty() {
        let data = Value::obj(
            fields
                .iter()
                .map(|(k, v)| (*k, Value::Str((*v).into())))
                .collect(),
        );
        return fj_send(&pr.fj, "POST", &format!("statuses/{sha}"), &data.to_json());
    }
    let path = format!("repos/{}/statuses/{sha}", pr.owner_repo());
    let mut a = strs(&["api", &path, "-X", "POST"]);
    for (k, v) in fields {
        a.extend(["-f".to_string(), format!("{k}={v}")]);
    }
    gh_out(&a, None, pr, false)
}

/// The head SHA's checks on Forgejo, one JSON array.
pub(super) fn head_checks(pr: &Pr, token: &str, sha: &str) -> Ran {
    if pr.fj.is_empty() {
        return forgejo_only("pr-head-checks");
    }
    let all = client_with(&pr.fj, token).and_then(|mut cl| cl.statuses(&pr.fj, sha));
    reply(all.and_then(|all| {
        api::checks(&all)
            .map_err(|e| Fail { rc: 1, err: e })
            .and_then(|ch| api::json_line(&ch))
    }))
}

/// Wait `secs`: agent-land's one sleep. `AGENT_LAND_SLEEP` is a test's program run with them in its place, so a
/// suite reads the waits and moves AGENT_LAND_CLOCK without spending them. A signal the landing catches ends it.
pub(super) fn pause(secs: u64) {
    #[cfg(test)]
    if fleet_base::test_util::calls::napped(secs) {
        return;
    }
    match fleet_base::var("AGENT_LAND_SLEEP") {
        stand_in if stand_in.is_empty() => fleet_base::signals::sleep(Duration::from_secs(secs)),
        stand_in => {
            let _ = fleet_base::status(Command::new(stand_in).arg(secs.to_string()));
        }
    }
    fleet_base::signals::stop_if_caught();
}

/// mirror-sync REPO SHA BASE: wait for the tracker's mirror to hold the merge.
fn mirror_sync(c: &Call, repo: &str, sha: &str, base: &str) -> Result<i32, String> {
    let Some(m) = mirror_of(repo) else {
        return Ok(0);
    };
    let tries: u32 = whole(c, "--tries")?;
    let poll: u64 = whole(c, "--poll")?;
    // Forgejo sends no event when a queued mirror pull ends, so the mirror is read again after
    // a wait.
    emit(sync(client(&m), &m, sha, base, (tries, poll), pause));
    Ok(0)
}

/// One op of this module.
pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    let n = super::cli::arity(&OPS, &c.op).unwrap_or(0);
    super::cli::words(c, n)?;
    let w = |i: usize| c.words[i].as_str();
    let pr = Pr::of(c);
    Ok(match c.op.as_str() {
        "fj-detect" => detect(),
        "pr-edit-body" => edit_body(c, &pr)?,
        "pr-post-status" => post_status(
            &pr,
            w(0),
            [("state", w(1)), ("context", w(2)), ("description", w(3))],
        ),
        "branch-policy" => {
            for l in branch_policy(&pr, w(0), w(1)).lines() {
                emit(l);
            }
            0
        }
        "mirror-sync" => mirror_sync(c, w(0), w(1), w(2))?,
        op => return Err(format!("no op {op}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::fake::{client as fake, reply};

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    /// Where CMD runs and its GH_REPO, as `from_root` left it.
    fn placed(gone: bool, pr_ref: &str) -> (Option<String>, Option<String>) {
        let pr = Pr {
            n: "42".into(),
            repo: String::new(),
            fj: String::new(),
            pr_ref: pr_ref.into(),
        };
        let mut cmd = Command::new("gh");
        from_root(&mut cmd, &pr, gone);
        let dir = cmd.get_current_dir().map(|d| d.display().to_string());
        let repo = cmd
            .get_envs()
            .find(|(k, _)| *k == "GH_REPO")
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()));
        (dir, repo)
    }

    /// ar-9819: every sh or bash gh starts in a cwd reaped under the landing (the fleet's gh wrapper, an rm guard on
    /// PATH) prints a "shell-init: ... getcwd" warning, which a failed read's last line named in place of gh's error and a
    /// good read's parse choked on (#5627's landing). The checks watch's `timeout gh` goes through the same `reaped`.
    #[test]
    fn gh_from_a_reaped_cwd_runs_from_root_with_the_prs_repo_unless_gh_repo_is_set_ar_9819() {
        let s = fleet_base::test_util::calls::Script::new();
        // with no -R the repo comes from the PR's ref, since / has no checkout for gh to read it from
        assert_eq!(
            placed(true, "o/r#42"),
            (Some("/".into()), Some("o/r".into()))
        );
        // a set GH_REPO wins, and a ref with no repo names none
        s.env("GH_REPO", "x/y");
        assert_eq!(placed(true, "o/r#42"), (Some("/".into()), None));
        s.env("GH_REPO", "");
        assert_eq!(placed(true, "42"), (Some("/".into()), None));
        // NEGATIVE CONTROL: a live cwd is left alone
        assert_eq!(placed(false, "o/r#42"), (None, None));
    }

    #[test]
    fn a_program_that_exits_before_its_input_gives_its_own_error() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "echo 'HTTP 403' >&2; exit 1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // More than a pipe holds, so the write always meets the closed end.
        let out = fed(&mut cmd, &vec![b'x'; 4 << 20]).unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(String::from_utf8_lossy(&out.stderr), "HTTP 403\n");
    }

    #[test]
    fn a_forgejo_pr_reads_in_ghs_field_names() {
        let api = r#"{"number":4,"merged":false,"state":"open","base":{"ref":"main","repo":{"full_name":"o/r"}},
            "head":{"sha":"abc","ref":"b","repo":{"full_name":"f/r"}},"html_url":"u","body":null,
            "mergeable":false,"created_at":"t","merged_at":null,"labels":[{"name":"x","id":1}],
            "merge_commit_sha":null}"#;
        let mut cl = fake(vec![reply(0, api, "")]);
        let got = v(&fj_pr(&mut cl, "h/o/r", "4").unwrap());
        assert!(cl.net.1[0].last().unwrap().ends_with("/pulls/4"));
        // Every field agent-land reads, as the shape this replaced gave it (land/pr.rs `shape`); the
        // one change is an unmerged mergeCommit, null as gh prints it, where `shape` gave {"oid":""}.
        let was = v(
            r#"{"state":"OPEN","baseRefName":"main","url":"u","headRefOid":"abc","headRefName":"b","isCrossRepository":true,"body":"","mergeable":"UNKNOWN","createdAt":"t","mergedAt":null,"labels":[{"name":"x"}]}"#,
        );
        for k in [
            "state",
            "baseRefName",
            "url",
            "headRefOid",
            "headRefName",
            "isCrossRepository",
            "body",
            "mergeable",
            "createdAt",
            "mergedAt",
            "labels",
        ] {
            assert_eq!(got.at(k), was.at(k), "{k}");
        }
        assert_eq!(got.at("mergeCommit"), &Value::Null);
        let merged = r#"{"merged":true,"state":"closed","mergeable":true,"merge_commit_sha":"m"}"#;
        let got = v(&fj_pr(&mut fake(vec![reply(0, merged, "")]), "h/o/r", "5").unwrap());
        assert_eq!(got.at("state").text(), "MERGED");
        assert_eq!(got.at("mergeable").text(), "MERGEABLE");
        assert_eq!(got.at("mergeCommit").at("oid").text(), "m");
        assert_eq!(got.at("isCrossRepository"), &Value::Bool(false));
        // NEGATIVE CONTROL: a PR the forge lost (a JSON 404 while the pull list reads) is rc 3, said
        let gone = reply(
            22,
            r#"{"message":"not found"}"#,
            "curl: (22) The requested URL returned error: 404\n",
        );
        let f = fj_pr(&mut fake(vec![gone, reply(0, "[]", "")]), "h/o/r", "9").unwrap_err();
        assert_eq!(f.rc, 3);
        assert!(f.err.contains("h/o/r has no PR #9"), "{}", f.err);
        // and any other refusal stays the forge's own failure
        let f = fj_pr(&mut fake(vec![reply(22, "", "boom\n")]), "h/o/r", "9").unwrap_err();
        assert_eq!((f.rc, f.err.as_str()), (1, "boom\n"));
    }

    #[test]
    fn a_query_a_landing_asks_reads_as_jq_read_it() {
        let pr = v(
            r#"{"state":"OPEN","headRefOid":"abc","isCrossRepository":true,"body":"a \"b\"\nc","mergedAt":null,"labels":[{"name":"x"},{"name":"y z"}],"mergeCommit":null}"#,
        );
        for (query, want) in [
            (".state", Some("OPEN")),
            (".body", Some("a \"b\"\nc")),
            (".mergedAt", Some("null")),
            (".mergeCommit.oid", Some("null")),
            (r#"[.labels[].name] | join(" ")"#, Some("x y z")),
            (
                r#".state + " " + .headRefOid + " " + (.isCrossRepository | tostring) + " " + .mergedAt"#,
                Some("OPEN abc true "),
            ),
            (
                "{state, body, mergedAt} | tojson",
                Some(r#"{"state":"OPEN","body":"a \"b\"\nc","mergedAt":null}"#),
            ),
            (".labels | length", None),
            (".state // .body", None),
            (".", None),
            ("state", None),
            ("{} | tojson", None),
        ] {
            assert_eq!(read_query(&pr, query).as_deref(), want, "{query}");
        }
    }

    #[test]
    fn a_refusal_names_forgejos_reason_or_the_body() {
        assert_eq!(
            reason(br#"{"message":"branch is protected"}"#),
            "branch is protected"
        );
        assert_eq!(reason(br#"{"message":null}"#), "");
        assert_eq!(reason(b"null"), "");
        assert_eq!(reason(b"Forbidden\n"), "Forbidden");
        assert_eq!(reason(br#"["x"]"#), r#"["x"]"#);
        let mut cl = fake(vec![reply(
            22,
            r#"{"message":"stale head"}"#,
            "curl: (22) 409\n",
        )]);
        let err = send(&mut cl, "h/o/r", "PATCH", "pulls/1", "{}").unwrap_err();
        assert_eq!(err, "curl: (22) 409\nForgejo: stale head\n");
        let args = &cl.net.1[0];
        assert!(args.windows(2).any(|a| a == ["-X", "PATCH"]));
        assert!(args.windows(2).any(|a| a == ["--data-binary", "{}"]));
        let mut cl = fake(vec![reply(0, "{}", "")]);
        assert_eq!(
            send(&mut cl, "h/o/r", "POST", "statuses/s", "{}"),
            Ok(String::new())
        );
    }

    #[test]
    fn ghs_status_pages_join_into_one_list() {
        assert_eq!(
            joined("[{\"a\":1}]\n[{\"b\":2}]").to_json(),
            r#"[{"a":1},{"b":2}]"#
        );
        assert_eq!(joined("").to_json(), "[]");
        assert_eq!(joined("[][]").to_json(), "[]");
    }

    #[test]
    fn forgejo_policy_reads_the_rule_named_base_else_the_branch() {
        let rules = r#"[{"rule_name":"dev","enable_status_check":true,"block_on_outdated_branch":true},
            {"rule_name":"main","enable_status_check":true,"block_on_outdated_branch":false}]"#;
        assert_eq!(
            fj_rules(rules, "main").lines(),
            ["strict no", "required yes"]
        );
        assert_eq!(fj_rules(rules, "dev").lines(), ["required yes"]);
        assert_eq!(fj_rules("[]", "main").lines(), ["strict no"]);
        assert_eq!(fj_rules("junk", "main").lines(), ["strict no"]);
        assert_eq!(
            fj_branch(r#"{"enable_status_check":true}"#).lines(),
            ["strict no", "required yes"]
        );
        assert_eq!(
            fj_branch(r#"{"enable_status_check":1}"#).lines(),
            ["strict no"]
        );
        // An admin-only rules read refused (ar-10593) falls back to the branch; both refused, nothing.
        let mut cl = fake(vec![
            reply(22, "{}", ""),
            reply(0, r#"{"enable_status_check":true}"#, ""),
        ]);
        assert_eq!(
            fj_policy(&mut cl, "h/o/r", "main").lines(),
            ["strict no", "required yes"]
        );
        assert_eq!(
            cl.net.1[1].last().unwrap(),
            "https://h/api/v1/repos/o/r/branches/main"
        );
        let mut cl = fake(vec![reply(22, "", ""), reply(7, "", "")]);
        assert_eq!(fj_policy(&mut cl, "h/o/r", "main"), Policy::default());
    }

    #[test]
    fn github_policy_reads_rules_then_the_classic_protection() {
        let rules = r#"[{"type":"merge_queue"},{"type":"required_status_checks","parameters":
            {"required_status_checks":[{"context":"b"},{"integration_id":1}],"strict_required_status_checks_policy":false}}]"#;
        let (p, more) = gh_rules(rules);
        assert!(more);
        assert_eq!(
            p.lines(),
            ["required yes", r#"required_names ["b",null]"#, "queue yes"]
        );
        let p = gh_protection(
            p,
            Ok(
                r#"{"required_status_checks":{"strict":true,"contexts":["a","b"],"checks":[{"context":"c"}]}}"#,
            ),
        );
        assert_eq!(
            p.lines(),
            [
                "required yes",
                r#"required_names [null,"a","b","c"]"#,
                "queue yes"
            ]
        );
        let (p, more) = gh_rules(
            r#"[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":true}}]"#,
        );
        assert!(!more);
        assert_eq!(p.lines(), ["required_names []"]);
        assert_eq!(gh_rules("junk"), (gh_rules("{}").0, false));
        let none = gh_rules("[]").0;
        assert_eq!(
            gh_protection(none, Err("gh: Branch not protected (HTTP 404)")).lines(),
            ["strict no", "required_names []"]
        );
        assert_eq!(
            gh_protection(gh_rules("[]").0, Err("timeout")).lines(),
            ["required_names []"]
        );
        assert_eq!(
            gh_protection(gh_rules("[]").0, Ok(r#"{"required_status_checks":null}"#)).lines(),
            ["strict no", "required_names []"]
        );
        assert_eq!(
            gh_protection(gh_rules("[]").0, Ok("junk")).lines(),
            ["strict no", "required_names []"]
        );
    }

    #[test]
    fn the_mirror_is_the_trackers_forgejo_mirror_on_the_forgejo_host() {
        let map = v(
            r#"{"forges":{"forgejo":"fj.example"},"trackers":{"a":"str","b":{"github":"O/R"},
            "c":{"github":"o/r","forgejo_mirror":"o/r-mirror"},"d":{"github":"o/r","forgejo_mirror":"later"}}}"#,
        );
        assert_eq!(
            mirror_in(&map, "o/r").as_deref(),
            Some("fj.example/o/r-mirror")
        );
        assert_eq!(
            mirror_in(&map, "O/r").as_deref(),
            Some("fj.example/o/r-mirror")
        );
        assert_eq!(mirror_in(&map, "x/y"), None);
        assert_eq!(
            mirror_in(
                &v(r#"{"trackers":{"c":{"github":"o/r","forgejo_mirror":"m"}}}"#),
                "o/r"
            ),
            None
        );
    }

    #[test]
    fn a_sync_reads_the_mirror_until_it_has_the_merge() {
        let sha = "fedcba9876543210";
        let mut waits = vec![];
        let cl = fake(vec![
            reply(0, "", ""),
            reply(22, "", ""),
            reply(22, "", ""),
            reply(0, "{}", ""),
        ]);
        let line = sync(Ok(cl), "h/o/r", sha, "main", (7, 5), |s| waits.push(s));
        assert_eq!(line, "mirror: h/o/r has fedcba98");
        assert_eq!(waits, [5, 5]);
        let replies = std::iter::once(reply(0, "", ""))
            .chain((0..3).map(|_| reply(22, "", "")))
            .collect();
        let line = sync(Ok(fake(replies)), "h/o/r", sha, "main", (3, 5), |_| {});
        assert_eq!(line, "mirror: asked h/o/r to sync, and it still lacks fedcba98 after 10s; a job that reads it may see the old main");
        let refused = fake(vec![reply(
            22,
            r#"{"message":"user should have a permission to write to a repo"}"#,
            "",
        )]);
        assert_eq!(
            sync(Ok(refused), "h/o/r", sha, "main", (7, 5), |_| {}),
            "mirror: h/o/r not synced (user should have a permission to write to a repo); it pulls on its own interval"
        );
        let proxy = fake(vec![reply(1, "", "h: the proxy refused\n")]);
        assert_eq!(
            sync(Ok(proxy), "h/o/r", sha, "main", (7, 5), |_| {}),
            "mirror: h/o/r not synced (h: the proxy refused); it pulls on its own interval"
        );
        let unlisted: Result<Client<crate::land::fake::Net1>, Fail> = Err(Fail {
            rc: 2,
            err: "h is not in SO_FORGEJO_HOSTS, h/o/r unread\n".into(),
        });
        assert_eq!(
            sync(unlisted, "h/o/r", sha, "main", (7, 5), |_| {}),
            "mirror: h/o/r not synced (h is not in SO_FORGEJO_HOSTS, h/o/r unread); it pulls on its own interval"
        );
        let silent = fake(vec![reply(7, "", "")]);
        assert_eq!(
            sync(Ok(silent), "h/o/r", sha, "main", (7, 5), |_| {}),
            "mirror: h/o/r not synced (no answer); it pulls on its own interval"
        );
    }

    #[test]
    fn each_op_takes_its_own_flags_and_words() {
        let call = |a: &[&str]| {
            Call::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap()
        };
        assert!(takes("pr-post-status", "--pr") && takes("branch-policy", "--fj"));
        assert!(!takes("fj-detect", "--fj"));
        assert!(takes("mirror-sync", "--tries") && !takes("mirror-sync", "--pr"));
        assert!(dispatch(&call(&["pr-post-status", "--", "state"])).is_err());
        assert!(dispatch(&call(&["fj-detect", "--", "x"])).is_err());
        let gh_landing = Pr::of(&call(&["fj-detect", "--pr", "7"]));
        assert_eq!(files(&gh_landing, "").rc, NO_ANSWER);
        assert_eq!(head_checks(&gh_landing, "", "abc").rc, NO_ANSWER);
        assert!(dispatch(&call(&["pr-view", "--", "state", ".state"])).is_err());
    }
}
