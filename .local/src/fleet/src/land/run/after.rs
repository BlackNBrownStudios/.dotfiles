//! What a merge leaves to do once its change is live: the body's "After deploy:" steps and the repo's own after-merge
//! steps, each added as an item of its own. The merge stands whatever happens here, so a step not added is said with
//! the add to run by hand, and never fails the landing.

use std::process::Command;

use super::Land;
use crate::json;
use crate::kept::Ran;
use crate::land::body;
use crate::land::gate::ctx::{git, last, piped, run};
use crate::land::plumb::lastline;
use crate::queue::takes::{slugify, SLUG_MAX};

/// The steps a repo leaves for every merge to some paths, one `<path>[,<path>...] <step>` a line on its base.
const AFTER_MERGE_FILE: &str = ".agent-land/after-merge";
/// The command that says which hosts and tags a changed role reaches.
const ROLE_TARGETS_FILE: &str = ".agent-land/role-targets";
/// What a step says where it wants the roles the merge changed.
const ROLE: &str = "{role}";
/// The role a change no single role's stands for: every play of the repo.
const ALL_ROLES: &str = "all";
/// ssh(1)'s option letters that take a value.
const SSH_VALUED: &str = "BbcDEeFIiJLlmOoPpQRSWw";

/// One item a merge leaves behind.
struct Step {
    /// What said it, which opens each line about it: `deploy` or `after-merge`.
    label: &'static str,
    slug: String,
    tags: String,
    /// "" for a deploy step's own.
    title: String,
    step: String,
    body: String,
    /// `deploy-step <slug>` when the step is one command, which the runner runs with no session.
    job: bool,
    /// The item slugs a job waits on (`--after`), dropped when it goes in as a session.
    after: String,
}

/// How a step goes into the queue: a job with its runner and the items it waits on, or a session.
struct Mode {
    job: bool,
    run: String,
    after: String,
}

impl Mode {
    /// The add's flags for it.
    fn flags(&self) -> Vec<&str> {
        let mut f = Vec::new();
        if self.job {
            f.extend(["--mode", "job", "--run", self.run.as_str()]);
            if !self.after.is_empty() {
                f.extend(["--after", self.after.as_str()]);
            }
        }
        f
    }

    /// A refusal the add goes around, read from its last line L, never losing the step: a wait the queue refuses (an
    /// apply reaped since it was read) costs the wait, and a runner it refuses makes it a session (ar-10744). The
    /// warning, or None when the result stands.
    fn step_back(&mut self, l: &str) -> Option<&'static str> {
        if !self.job {
            return None;
        }
        if !self.after.is_empty()
            && (l.starts_with("agent-queue: --after ") || l.contains("would never start"))
        {
            self.after.clear();
            return Some("goes in waiting on nothing");
        }
        if l.starts_with("agent-queue: --run ") {
            (self.job, self.after) = (false, String::new());
            return Some("goes in as a session, not a job");
        }
        None
    }

    /// What the added line says of it; SESSION when a refused runner made it one.
    fn form(&self, session: bool) -> String {
        match (self.job, self.after.is_empty()) {
            (true, false) => format!(" as a job ({}), after {}", self.run, self.after),
            (true, true) => format!(" as a job ({})", self.run),
            _ if session => " as a session".into(),
            _ => String::new(),
        }
    }

    /// Its flags as the add to run by hand spells them.
    fn shown(&self) -> String {
        let mut s = String::new();
        if self.job {
            s = format!(" --mode job --run '{}'", self.run);
            if !self.after.is_empty() {
                s += &format!(" --after '{}'", self.after);
            }
        }
        s
    }
}

/// `after-deploy-<pr>-<hash of the key>-<repo>`, as a slug: the PR, the step and the repo name it, so a re-run of the
/// landing adds none twice, even after the body was edited.
fn deploy_slug(pr: &str, key: &str, repo: &str) -> String {
    let name = repo.rsplit('/').next().unwrap_or("");
    let raw = format!("after-deploy-{pr}-{}-{name}", hash(key, 7));
    let mut slug = String::new();
    for c in raw.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    slug[..slug.len().min(40)].trim_end_matches('-').to_string()
}

fn hash(text: &str, n: usize) -> String {
    crate::sha1::hex(text.as_bytes())[..n].to_string()
}

/// A step `ssh [opts] <host> <cmd> ... '<arg>'`, with a quote in its remote command after the first word and before any
/// `|`, `&`, `;`, `<` or `>` (from there it is local). ssh joins its args into one string that the remote shell parses
/// again, so the quotes are lost and a `?`, `*`, `[` or `{}` globs: zsh exits 1 "no matches found" on a healthy host
/// (home-config#2368, #2514; ar-10258). The remote command as one quoted word is safe.
fn ssh_quote(step: &str) -> bool {
    fn next(s: &str) -> (&str, &str) {
        let end = s.find(char::is_whitespace).unwrap_or(s.len());
        (&s[..end], s[end..].trim_start())
    }
    let assigns = |w: &str| {
        w.split_once('=').is_some_and(|(k, _)| {
            k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
    };
    let (mut w, mut rest) = next(step);
    while assigns(w) {
        (w, rest) = next(rest);
    }
    if w != "ssh" {
        return false;
    }
    (w, rest) = next(rest);
    while let Some(o) = w.strip_prefix('-') {
        if o.len() == 1 && SSH_VALUED.contains(o) {
            (_, rest) = next(rest);
        }
        (w, rest) = next(rest);
    }
    // W is the host, REST the remote command.
    let local = |c: char| "|&;<>".contains(c);
    let remote = &rest[..rest.find(local).unwrap_or(rest.len())];
    let first = remote.find(char::is_whitespace);
    !w.is_empty()
        && !remote.starts_with(['\'', '"'])
        && first.is_some_and(|i| i > 0 && remote[i..].contains(['\'', '"']))
}

/// A role's own doc, a `.md` at the role's top: no host reads it, so it asks for no apply.
fn role_doc(path: &str, file: &str) -> bool {
    let f = file.to_lowercase();
    let Some(under) = f
        .strip_prefix("roles/")
        .or_else(|| f.split_once("/roles/").map(|(_, u)| u))
    else {
        return false;
    };
    path.ends_with('/') && f.ends_with(".md") && under.matches('/').count() <= 1
}

fn covers(path: &str, file: &str) -> bool {
    file == path || path.ends_with('/') && file.starts_with(path)
}

/// The roles the merged files change under PATHS, sorted; `all` when a file changes one that is no single role's.
fn roles_of(files: &str, paths: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for f in files.lines().filter(|f| !f.is_empty()) {
        for p in paths.iter().filter(|p| f.starts_with(**p)) {
            if role_doc(p, f) {
                break;
            }
            let dir = p.strip_suffix('/').unwrap_or("");
            let (above, name) = dir.rsplit_once('/').unwrap_or(("", dir));
            let role = if name == "roles" {
                f[p.len()..].split_once('/').map(|(r, _)| r)
            } else if above == "roles" || above.ends_with("/roles") {
                Some(name)
            } else if covers(p, f) {
                None
            } else {
                continue;
            };
            match role {
                Some(r) => out.push(r.to_string()),
                None => return vec![ALL_ROLES.into()],
            }
            break;
        }
    }
    out.sort();
    out.dedup();
    out
}

/// What role-targets printed of a role: the command that applies it, or why it reaches no host.
enum Target {
    Cmd(String),
    NoHost(String),
}

/// `# <role>: <why>` for a role that reaches no host, `<command>  # <role>` for one that does.
fn targets(out: &str) -> Vec<(String, Target)> {
    let line = |l: &str| match l.strip_prefix("# ") {
        Some(rest) if rest.contains(": ") => rest
            .split_once(": ")
            .map(|(r, w)| (r.to_string(), Target::NoHost(w.to_string()))),
        _ => l
            .rsplit_once("  # ")
            .filter(|(_, r)| !r.is_empty() && !r.contains(' '))
            .map(|(c, r)| (r.to_string(), Target::Cmd(c.to_string()))),
    };
    out.lines().filter_map(line).collect()
}

/// The roles ROLES names that no still-queued apply of the step covers, and the items that cover the rest.
fn uncovered(
    roles: &[String],
    queued: &[(String, String)],
    sha: &str,
) -> (Vec<String>, Vec<String>) {
    let (mut left, mut by) = (roles.to_vec(), Vec::new());
    let head = format!("after-merge-{sha}-");
    let of_step = |q: &str| {
        q.strip_prefix(&head)
            .and_then(|r| r.split_once('-'))
            .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    for (q, have) in queued.iter().filter(|(q, _)| of_step(q)) {
        if have == ALL_ROLES {
            return (Vec::new(), vec![q.clone()]);
        }
        let before = left.len();
        left.retain(|r| r == ALL_ROLES || !have.split_whitespace().any(|h| h == r));
        if left.len() < before {
            by.push(q.clone());
        }
    }
    (left, by)
}

/// One merge's pass over AFTER_MERGE_FILE.
struct AfterMerge<'a> {
    land: &'a Land,
    repo: String,
    project: String,
    /// The paths the PR changed, one a line.
    files: String,
    /// Each queued item that never started, with the roles it applies.
    queued: Vec<(String, String)>,
    /// What role-targets says of each role, read once a step needs it.
    known: Option<Vec<(String, Target)>>,
    /// The items in the queue that apply this merge: added, already queued, or an earlier merge's that covers a role.
    applies: Vec<String>,
    /// The all items that only check (a Roles: all with a Command:, ar-10930): they carry the merge but apply nothing,
    /// so no After deploy: job waits on them. A dirty host makes one FAILED, and a wait on a failed item is dead.
    checks: Vec<String>,
}

impl AfterMerge<'_> {
    /// The items of STEP, when the PR changed one of PATHS.
    fn line(&mut self, paths: &str, step: &str) {
        let (land, repo) = (self.land, self.repo.clone());
        let ps: Vec<&str> = paths.split(',').collect();
        let hit = ps
            .iter()
            .find_map(|p| self.files.lines().find(|f| !role_doc(p, f) && covers(p, f)));
        let Some(hit) = hit else { return };
        let (sha, pr) = (hash(step, 7), &land.c.pr);
        let task = format!("{} (merge {}) changed {hit}, and {repo}'s {AFTER_MERGE_FILE} leaves this step for every merge that changes {paths}:", land.c.pr_ref, json::head(&land.oid, 12));
        let Some(roles) = self.roles(&ps, step, &sha) else {
            return;
        };
        if roles.is_empty() || roles == [ALL_ROLES] {
            let (role, slug) = (roles.join(" "), format!("after-merge-{sha}-{pr}-{repo}"));
            // ar-10930: the all item checks every host with the command role-targets gives `all`, when it gives one.
            let cmd = match roles.is_empty() {
                true => None,
                false => self.target(ALL_ROLES),
            };
            let cmd = match cmd {
                Some(Target::Cmd(c)) => c.clone(),
                _ => String::new(),
            };
            let step = step.replace(ROLE, &role);
            let added = land.add_after_merge(&self.project, slug, &step, &task, &role, &cmd);
            if !cmd.is_empty() {
                self.checks.extend(added.iter().cloned());
            }
            self.applies.extend(added);
            return;
        }
        for r in &roles {
            self.role(r, &sha, step, &task);
        }
    }

    /// The roles of STEP no queued item applies: none for a step with no {role}, and None when queued items carry all.
    fn roles(&mut self, paths: &[&str], step: &str, sha: &str) -> Option<Vec<String>> {
        if !step.contains(ROLE) {
            return Some(Vec::new());
        }
        let changed = Some(roles_of(&self.files, paths))
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| vec![ALL_ROLES.into()]);
        let (left, by) = uncovered(&changed, &self.queued, sha);
        self.applies.extend(by.iter().cloned());
        if !left.is_empty() {
            return Some(left);
        }
        let (all, pr) = (changed.join(" "), &self.land.c.pr);
        println!(
            "after-merge: {} still queued, applying {all}, so it carries #{pr} too: {}",
            by.join(" "),
            step.replace(ROLE, &all)
        );
        None
    }

    /// The item that applies role R alone, with the command role-targets gives it.
    fn role(&mut self, r: &str, sha: &str, step: &str, task: &str) {
        let (land, repo, pr) = (self.land, &self.repo, &self.land.c.pr);
        let slug = format!("after-merge-{sha}-{pr}-{}-{repo}", hash(r, 5));
        let cmd = match self.target(r) {
            Some(Target::NoHost(why)) => {
                println!("after-merge: {r} reaches no host ({why}), so #{pr} adds no item for it");
                return;
            }
            Some(Target::Cmd(c)) => c.clone(),
            None => String::new(),
        };
        let added =
            land.add_after_merge(&self.project, slug, &step.replace(ROLE, r), task, r, &cmd);
        self.applies.extend(added);
    }

    /// What role-targets says of role R, run once a step needs it.
    fn target(&mut self, r: &str) -> Option<&Target> {
        let land = self.land;
        let known = self
            .known
            .get_or_insert_with(|| land.role_targets(&self.files));
        known.iter().find(|(n, _)| n == r).map(|(_, t)| t)
    }
}

impl Land {
    /// Each "After deploy: <step>" line of the merged PR's body is a step the PR leaves for once its change is live (a
    /// migration of the live store, a restart, a re-seed). Each is added as its own item on the landed item's project,
    /// so the step has an owner: #3249 left `notes projects --migrate unity-core-playground` in a sentence, nobody ran
    /// it, and from 09:06 to 13:30 on 2026-11-23 no board view or dispatch pass read a unity sprint (ar-4887). It goes
    /// into the queue as agent-land's own pull (never held by the cap): a board-only add from a dispatched session goes
    /// to the outbox, where no step ran (ar-5865). High, since main's change is only half applied until it runs.
    ///
    /// A step that leads with an `at:` tag is held until then: the tag goes on the item, not in its step (ar-8144). A
    /// step that is a command goes in as a job the deploy-step runner runs on the tools host with no Claude session, and
    /// reap files one session with its output only when it fails: each step was a full session, about half of them one
    /// command (ar-10195). The deploy-cmd gate refuses a prose step before an agent-land merge (ar-12004), so one reaches
    /// here only from a PR merged outside it; run as shell it would do something nobody wrote, and the queue refuses an
    /// after-deploy session (ar-12015), so it is a board row of its own (deploy_row).
    ///
    /// A job waits (`--after`) on AFTER, the items this merge's after-merge steps are in: deploy-step runs one job at a
    /// time, so a check started before its own apply polls for a value only that apply sets and holds the runner the
    /// apply needs. Filing order alone does not do it: queued: is in whole seconds. A step in prose takes none (a gated
    /// session add goes to a board row, and these items have none); its session does not hold the runner. Why:
    /// home-config#2684's shard check held the runner 40 minutes and timed out, and its helm upgrade ran 2 minutes later
    /// (2026-12-22, hc-2345).
    pub(super) fn deploy_steps(&self, after: &[String]) {
        let (pr, pr_ref) = (&self.c.pr, &self.c.pr_ref);
        let text = match self.c.op("pr-view", &[], &["body", ".body"]) {
            Ok(t) => t,
            Err(e) => return eprintln!("deploy: no After deploy: step read ({} pr view: {e}); re-run agent-land {pr} to add them", self.api()),
        };
        let project = self.c.of("project");
        for line in body::steps(&text) {
            let mut parts = line.splitn(3, '\x1f');
            let mut part = || parts.next().unwrap_or("").to_string();
            let (at, key, step) = (part(), part(), part());
            let mut body = format!(
                "{pr_ref} (merge {}) left this step for once its change is live: {step}\n",
                json::head(&self.oid, 12)
            );
            let tags = format!("needs:cluster{}", crate::land::gate::ctx::opt(" ", &at));
            let slug = deploy_slug(pr, &key, self.c.nwo().unwrap_or(""));
            if !body::is_cmd(&step) {
                self.deploy_row(&slug, &tags, &step, "is no one command line");
                continue;
            }
            body += "deploy-step runs it as soon as the checkout of the repo on the tools host holds the merge and the merge's after-merge items closed ok, before any other rollout: a step that needs one waits on it in its own command. ";
            body += "Check the change is live first (a dotfiles merge: the main checkout is at or past the merge; a service: its rollout finished), then run it and prove what it changed.";
            if ssh_quote(&step) {
                let warn = "It passes a quoted arg after ssh <host>: ssh joins its args into one string the remote shell parses again, so the quotes are lost and a ? * [ or {} in it globs (no matches found on a healthy host, home-config#2514). Safe form: the whole remote command as one quoted word, ssh <host> \"<cmd with inner 'quotes'>\".";
                eprintln!("deploy: warning: {step}: {warn}");
                body += &format!("\n{warn}");
            }
            self.add_step(
                &project,
                Step {
                    label: "deploy",
                    slug,
                    tags,
                    title: String::new(),
                    step,
                    body,
                    job: true,
                    after: after.join(" "),
                },
            );
        }
    }

    /// `--outage` merged past the gate, so the workflow it went past runs once GitHub is back.
    pub(super) fn outage_record(&self) {
        let mut said = self.outage_steps(&self.oid).into_iter();
        let mut next = || said.next().unwrap_or_default();
        let (slug, tags, step, title) = (next(), next(), next(), next());
        let body = said.collect::<Vec<_>>().join("\n");
        self.add_step(
            &self.c.of("project"),
            Step {
                label: "outage",
                slug,
                tags,
                title,
                step,
                body,
                job: false,
                after: String::new(),
            },
        );
    }

    /// AFTER_MERGE_FILE on the base: each step whose paths the merged PR changed is added as an item on the repo's
    /// project, one item each merge, even with one from an earlier merge still queued: the <project>/after-merge lock
    /// (fleet-dispatch merge_keys) runs them one at a time, so a later one that finds its merge already live reads no
    /// change. Why: home-config#2535's helm upgrade was skipped because #2527's was queued and never started, and
    /// #2535's values never went live until a hand upgrade (ar-10388); before the file, 23 ansible role changes merged
    /// in two days reached no host until ConvergenceDrift fired on five (ar-5861).
    ///
    /// A step with {role} names what to apply: the item's task carries a "Roles:" line, and a queued item that never
    /// started carries this merge only when its Roles cover every role it changed (one queued again after a start may
    /// have read an older base, hc-1875); otherwise a new item names the roles not yet covered (ar-5918). Each such role
    /// gets its own item, with the command role-targets gives it, so each apply names its hosts and tags and closes on
    /// its own (hc-1185); "all" stays one item, a check-only job when role-targets prints a command for `all`
    /// (ar-10930), else a session.
    ///
    /// Returns the items in the queue that apply this merge, each once, for deploy_steps to wait on; an all item that
    /// only checks is none of them.
    pub(super) fn after_merge_steps(&self) -> Vec<String> {
        let (pr, repo) = (
            &self.c.pr,
            self.c
                .nwo()
                .unwrap_or("")
                .rsplit('/')
                .next()
                .unwrap_or("")
                .to_string(),
        );
        let text =
            git(&["show", &format!("{}:{AFTER_MERGE_FILE}", self.c.onto())]).unwrap_or_default();
        if text.is_empty() {
            return Vec::new();
        }
        let files = match self.c.files_kept() {
            Ok(f) => f,
            Err(e) => {
                eprintln!("after-merge: no step added, {} could not list #{pr}'s files ({}); re-run agent-land {pr}", self.api(), lastline(&e));
                return Vec::new();
            }
        };
        let project = super::place::registry().map_or(repo.clone(), |r| r.canonical(&repo));
        let (queued, checks) = self.queued_roles(&project);
        let mut after = AfterMerge {
            land: self,
            queued,
            checks,
            repo,
            project,
            files,
            known: None,
            applies: Vec::new(),
        };
        for line in text.lines().map(|l| l.trim_end_matches('\r')) {
            let said = line.trim();
            if said.is_empty() || said.starts_with('#') {
                continue;
            }
            let Some((paths, step)) = said
                .split_once(char::is_whitespace)
                .map(|(p, s)| (p, s.trim_start()))
            else {
                eprintln!("after-merge: {AFTER_MERGE_FILE} line '{line}' names no step, skipped");
                continue;
            };
            after.line(paths, step);
        }
        after.applies.retain(|a| !after.checks.contains(a));
        crate::queue::takes::word_list(&after.applies.join(" "))
    }

    /// Each queued item of PROJECT that never started, with the roles its task says it applies, and the slugs of
    /// those that are all items which only check (a Command: line).
    fn queued_roles(&self, project: &str) -> (Vec<(String, String)>, Vec<String>) {
        let r = self.c.aq(&["list", "--json", "--state", "queued"]);
        if r.rc != 0 {
            eprintln!("after-merge: could not read the queue, so a {ROLE} step still queued may be added again");
            return (Vec::new(), Vec::new());
        }
        let fresh = |i: &json::Value| {
            let at = |k: &str| i.str_at(k).is_empty();
            i.str_at("project") == project && !at("slug") && at("requeued") && at("first_started")
        };
        let items = json::values(&r.out);
        let (mut of, mut checks) = (Vec::new(), Vec::new());
        for i in items.iter().filter(|i| fresh(i)) {
            let task = i.str_at("task");
            let roles = task
                .lines()
                .find_map(|l| l.strip_prefix("Roles: "))
                .unwrap_or("");
            let slug = i.str_at("slug").to_string();
            if roles == ALL_ROLES && task.lines().any(|l| l.starts_with("Command: ")) {
                checks.push(slug.clone());
            }
            of.push((slug, roles.to_string()));
        }
        (of, checks)
    }

    /// An item with a command is a deploy-step job: the runner fast-forwards the checkout on the tools host to the
    /// base's tip, runs it with --check --diff and, only when that exits 0, without; a failed run files one session with
    /// its output. The all item's command is checked only, and a session is filed for the hosts it would change
    /// (ar-10930): an apply of every play from a job would reach hosts nobody read the diff of. With no command and no roles, a step that is itself one command line is a job too, run once as
    /// written, so it carries its own check. Any other stays a session, which works out what to apply (ar-10524,
    /// ar-10657). The slug is put in the form the queue files it (a repo name with a dot), so `--run` and `--after` find
    /// it; returns it when the item is in the queue.
    fn add_after_merge(
        &self,
        project: &str,
        slug: String,
        step: &str,
        task: &str,
        role: &str,
        cmd: &str,
    ) -> Option<String> {
        let slug = slugify(&slug, SLUG_MAX);
        let mut body = format!(
            "{task} {step}{}",
            crate::land::gate::ctx::opt("\nRoles: ", role)
        );
        if role == ALL_ROLES && !cmd.is_empty() {
            body += &format!("\nCommand: {cmd}\n({ROLE_TARGETS_FILE} at {} printed it for all. Check only: deploy-step runs it with --check --diff on every host and applies nothing; a host its PLAY RECAP shows changed, failed or unreachable is a session's to apply, with --limit)", json::head(&self.oid, 12));
        } else if !cmd.is_empty() {
            body += &format!("\nCommand: {cmd}\n({ROLE_TARGETS_FILE} at {} printed it; run it with --check --diff first, and again at the base's tip if site.yml or the inventory moved since)", json::head(&self.oid, 12));
        }
        body += &format!("\nRun it at the base's tip when you start, so it carries every merge since, and prove what it changed.\nIf it carries a cause: tag (a red handed to it), close it ok only after `agent-queue set {slug} proves_at=<UTC the red's probe next reads the hosts>`, or triage queues a retry first (ar-8336).");
        let plain = !role.is_empty()
            && role
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
        let job = if cmd.is_empty() {
            role.is_empty() && body::is_cmd(step)
        } else {
            plain && body::is_cmd(cmd)
        };
        let queued = self.add_step(
            project,
            Step {
                label: "after-merge",
                slug: slug.clone(),
                tags: "needs:cluster".into(),
                title: String::new(),
                step: step.into(),
                body,
                job,
                after: String::new(),
            },
        );
        queued.then_some(slug)
    }

    /// Add S at high priority from the landed item, and say what became of it. Its title's kind is check, whose exit is
    /// report, so a clean run reads unrated, not no-pr (queue/outcome.rs), and its area is deploy: `notes ptask` links a
    /// row to its area system's standing epic, and after-merge is no system (hc-1842). A job the queue refuses for its
    /// runner (this host's stowed confs lag a runner conf that just merged) is never lost: #6480 landed on hp-victus 13
    /// minutes after deploy-step.conf merged and its step was (ar-10744). An after-merge one goes in again as a session,
    /// a deploy one becomes a row (deploy_row), since the queue takes an after-deploy slug only as a job (ar-12015). True
    /// when the item is in the queue, added now or before, or the deploy step has its row.
    fn add_step(&self, project: &str, s: Step) -> bool {
        let Step {
            label,
            slug,
            tags,
            mut title,
            step,
            body,
            job,
            after,
        } = s;
        if title.is_empty() {
            title = format!("check(deploy): {step} (left by {})", self.c.pr_ref);
        }
        let from = format!("item:{}", self.c.item);
        let text = format!("{title}\n\n{body}");
        let mut mode = Mode {
            job,
            run: format!("deploy-step {slug}"),
            after,
        };
        let base = [
            "add",
            "--project",
            project,
            "--priority",
            "high",
            "--from",
            &from,
            "--slug",
            &slug,
            "--tags",
            &tags,
        ];
        let Some((r, session)) = self.add_tries(label, &slug, &base, &text, &mut mode) else {
            return self.deploy_row(
                &slug,
                &tags,
                &step,
                "is a job the queue refused for its runner",
            );
        };
        let form = mode.form(session);
        match r.rc {
            0 => println!("{label}: added {slug}{form}: {step}"),
            5 => println!("{label}: {slug} filed on the {project} board, the queue takes it from there: {step}"),
            4 => println!("{label}: {slug} already ran: {step}"),
            _ if format!("{}{}", r.out, r.err).contains("already in the queue") => {
                println!("{label}: {slug} already queued: {step}");
                return true;
            }
            _ => eprintln!("{label}: not added ({}): agent-queue add --project {project} --priority high --from {from} --slug {slug} --tags '{tags}'{} '{title}'", last(&r), mode.shown()),
        }
        r.rc == 0
    }

    /// The add of BASE, MODE's flags and TEXT, tried again as step_back says: its result and whether a refused runner
    /// made it a session, or None for a deploy job the queue refused for its runner, which is a row's (deploy_row),
    /// since the queue takes an after-deploy slug only as a job (ar-12015).
    fn add_tries(
        &self,
        label: &str,
        slug: &str,
        base: &[&str],
        text: &str,
        mode: &mut Mode,
    ) -> Option<(Ran, bool)> {
        let mut session = false;
        loop {
            let mut args = base.to_vec();
            args.extend(mode.flags());
            args.push(text);
            let r = self.c.aq(&args);
            let l = last(&r);
            if label == "deploy" && l.starts_with("agent-queue: --run ") {
                eprintln!("{label}: warning: {slug}: {l}");
                return None;
            }
            let Some(warn) = mode.step_back(&l) else {
                return Some((r, session));
            };
            session |= !mode.job;
            eprintln!("{label}: warning: {slug} {warn}: {l}");
        }
    }

    /// A deploy step no job runs (WHY: prose, or a runner the queue refuses) is a row of its own on the project's agent
    /// board, its `at:` hold an `#at/` gate there and its cluster need `#needs/cluster`: the queue refuses a session
    /// under an after-deploy slug, since each one took a session slot past the cap (ar-12015). A row waits its turn like
    /// any work; a project with no agent board gets an outbox line instead (deploy_outbox). True when the step has a row,
    /// added now, waiting in the outbox, or already open; otherwise the add to run by hand is said.
    fn deploy_row(&self, slug: &str, tags: &str, step: &str, why: &str) -> bool {
        let gate: String = tags
            .split_whitespace()
            .filter_map(|t| crate::queue::tags::board_tag(t, None))
            .map(|t| format!(" #{t}"))
            .collect();
        let text = format!(
            "check(deploy): {step} (left by {}) #high #size/s #needs/cluster{gate}",
            self.c.pr_ref
        );
        let Some(row) = self.agent_board() else {
            return self.deploy_outbox(slug, why, &text);
        };
        let detail = format!(
            "{} (merge {}) left this step for once its change is live; {why}, so no job runs it",
            self.c.pr_ref,
            json::head(&self.oid, 12)
        );
        let (rc, out) = row.add(&detail, &text);
        let (board, id) = (&row.board, super::record::marker_id(&out).unwrap_or("?"));
        match rc {
            0 => println!("deploy: {slug} {why}, so it is row {board}:{id}: {step}"),
            3 => {
                println!("deploy: {slug} {why}, and open row {board}:{id} already says it: {step}")
            }
            4 => println!("deploy: {slug} {why}, so its row went to the outbox: {step}"),
            _ => {
                eprintln!("deploy: {slug} {why}, and no row was added ({}); by hand: notes {} add -- \"{text}\"", lastline(&out), row.sheet().join(" "));
                return false;
            }
        }
        true
    }

    /// The step's row TEXT for a project with no agent board, as an outbox line the inbox sweep routes (`#p:` and
    /// `#agent`), so the step is never only a stderr line. True when the line is in the outbox.
    fn deploy_outbox(&self, slug: &str, why: &str, text: &str) -> bool {
        let p = self.c.of("project");
        let line = format!("#agent #p:{p} {text}");
        let (rc, out) = super::record::notes(&["outbox", "add", "--", &line]);
        if rc != 0 {
            eprintln!("deploy: {slug} {why}, project {p} has no agent board, and the outbox add failed ({}); by hand: notes outbox add -- \"{line}\"", lastline(&out));
            return false;
        }
        println!("deploy: {slug} {why}, and project {p} has no agent board, so it went to the outbox: {line}");
        true
    }

    /// The command each changed role is applied with, from the repo's own ROLE_TARGETS_FILE at the merge, run over an
    /// unpacked tree of it: its first line that is no comment, with the changed files on stdin.
    fn role_targets(&self, files: &str) -> Vec<(String, Target)> {
        let merged = &self.oid;
        let text = git(&["show", &format!("{merged}:{ROLE_TARGETS_FILE}")]).unwrap_or_default();
        let Some(cmd) = text
            .lines()
            .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        else {
            return Vec::new();
        };
        let dir = format!("{}/role-targets", self.c.scratch);
        let tar = format!("{dir}.tar");
        let lost = "so its roles' items carry no command";
        let unpacked = std::fs::create_dir_all(&dir).is_ok()
            && git(&["archive", "--format=tar", "-o", &tar, merged]).is_ok()
            && run(Command::new("tar").args(["-xf", &tar, "-C", &dir])).0 == 0;
        let _ = std::fs::remove_file(&tar);
        let mut out = Vec::new();
        if unpacked {
            let mut call = Command::new("timeout");
            // mechanism: a read of an inventory, seconds
            call.args(["120", "bash", "-c", cmd])
                .current_dir(&dir)
                .env("PWD", &dir);
            match piped(&mut call, &format!("{files}\n")) {
                (0, said, _) => out = targets(&said),
                (rc, _, err) => eprintln!(
                    "after-merge: {ROLE_TARGETS_FILE} exited {rc} ({}), {lost}",
                    lastline(&err)
                ),
            }
        } else {
            eprintln!(
                "after-merge: could not unpack {} for {ROLE_TARGETS_FILE}, {lost}",
                json::head(merged, 12)
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steps_slug_names_the_pr_the_step_and_the_repo() {
        let s = deploy_slug("7", "x", "o/.dotfiles");
        assert_eq!(s, format!("after-deploy-7-{}-dotfiles", hash("x", 7)));
        assert!(deploy_slug("7", "x", "o/a-very-long-repository-name-here").len() <= 40);
    }

    #[test]
    fn a_quoted_arg_after_the_remote_command_is_seen() {
        for bad in [
            "ssh h curl -s 'http://x/?a=1'",
            "A=1 ssh -o ConnectTimeout=5 -p22 -t h grep \"x\" f",
            "ssh -i key h ls 'a b' | wc -l",
        ] {
            assert!(ssh_quote(bad), "{bad}");
        }
        for ok in [
            "ssh h 'curl x'",
            "ssh h ls | grep 'x'",
            "ssh h uptime",
            "echo ssh h ls 'x'",
            "ssh -i h",
        ] {
            assert!(!ssh_quote(ok), "{ok}");
        }
    }

    #[test]
    fn the_roles_are_the_changed_ones() {
        let r = |f: &str, p: &[&str]| roles_of(f, p).join(" ");
        assert_eq!(
            r(
                "a/roles/x/t.yml\na/roles/w/u.yml\na/roles/x/v.yml",
                &["a/roles/"]
            ),
            "w x"
        );
        assert_eq!(r("a/roles/x/README.md", &["a/roles/"]), "");
        assert_eq!(r("a/roles/site.yml", &["a/roles/"]), "all");
        assert_eq!(r("a/roles/x/t.yml", &["a/roles/x/"]), "x");
        assert_eq!(
            r("site.yml\na/roles/x/t.yml", &["a/roles/", "site.yml"]),
            "all"
        );
        assert_eq!(r("site.yml.bak", &["site.yml"]), "");
    }

    #[test]
    fn a_queued_apply_covers_its_roles() {
        let q = |s: &str, r: &str| (s.to_string(), r.to_string());
        let roles = crate::call::strs(&["a", "b"]);
        let (left, by) = uncovered(
            &roles,
            &[
                q("after-merge-abc-12-r", "a"),
                q("after-merge-abc-x-r", "b"),
            ],
            "abc",
        );
        assert_eq!(
            (left.join(" "), by.join(" ")),
            ("b".into(), "after-merge-abc-12-r".into())
        );
        assert!(uncovered(&roles, &[q("after-merge-abc-3-r", "all")], "abc")
            .0
            .is_empty());
        assert_eq!(
            uncovered(
                &crate::call::strs(&["all"]),
                &[q("after-merge-abc-3-r", "a")],
                "abc"
            )
            .0,
            ["all"]
        );
    }

    #[test]
    fn role_targets_lines_are_read() {
        let t = targets("# x: no host has it\nansible-playbook -l h --tags y  # y\nnoise\n");
        assert!(matches!(&t[0], (r, Target::NoHost(w)) if r == "x" && w == "no host has it"));
        assert!(matches!(&t[1], (r, Target::Cmd(c)) if r == "y" && c.ends_with("--tags y")));
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn a_refused_wait_or_runner_costs_the_wait_or_the_job_never_the_step() {
        let job = |after: &str| Mode {
            job: true,
            run: "deploy-step s".into(),
            after: after.into(),
        };
        let mut m = job("a b");
        assert_eq!(
            m.flags(),
            ["--mode", "job", "--run", "deploy-step s", "--after", "a b"]
        );
        assert_eq!(m.form(false), " as a job (deploy-step s), after a b");
        assert_eq!(m.step_back("agent-queue: s: added"), None);
        assert!(m
            .step_back("agent-queue: --after a: no item has that slug")
            .is_some());
        assert_eq!((m.job, m.after.as_str()), (true, ""));
        assert_eq!(m.shown(), " --mode job --run 'deploy-step s'");
        let mut m = job("a");
        assert!(m
            .step_back("agent-queue: s would never start: a failed")
            .is_some());
        assert!(m.after.is_empty());
        let mut m = job("a");
        assert!(m
            .step_back("agent-queue: --run names no agentctl runner")
            .is_some());
        assert!(!m.job && m.flags().is_empty());
        assert_eq!(m.form(true), " as a session");
        // NEGATIVE CONTROL: a session add goes around nothing
        assert_eq!(
            m.step_back("agent-queue: --after a: no item has that slug"),
            None
        );
    }
}
