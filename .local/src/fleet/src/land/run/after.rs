//! What a merge leaves to do once its change is live: the body's "After deploy:" steps and the repo's own after-merge
//! steps, each added as an item of its own. The merge stands whatever happens here, so a step not added is said with
//! the add to run by hand, and never fails the landing.

use std::process::Command;

use super::Land;
use crate::land::body;
use crate::land::gate::ctx::{git, last, piped, run};
use crate::land::plumb::lastline;
use crate::queue::takes::{slugify, SLUG_MAX};
use fleet_base::json;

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
    /// The hold as the PR body writes it (body::at_hold), "" for none: a row in the job's place is gated and recorded by it.
    at: String,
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

    /// A refusal the add goes around, read from its last line L: a wait the queue refuses (an apply reaped since it
    /// was read) costs the wait. A runner it refuses stands (add_step keeps a deploy step as a row): as a session
    /// the step took a slot for one command (ar-10744, ar-12015). The warning, or None when the result stands.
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
        None
    }

    /// What the added line says of it.
    fn form(&self) -> String {
        match (self.job, self.after.is_empty()) {
            (true, false) => format!(" as a job ({}), after {}", self.run, self.after),
            (true, true) => format!(" as a job ({})", self.run),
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

/// The `agent-queue add` words every step's add starts with.
fn add_args<'a>(project: &'a str, from: &'a str, slug: &'a str, tags: &'a str) -> Vec<&'a str> {
    let p = [
        "add",
        "--project",
        project,
        "--priority",
        "high",
        "--from",
        from,
    ];
    let mut a = p.to_vec();
    a.extend(["--slug", slug, "--tags", tags]);
    a
}

/// The board gate of a body hold (body::at_hold): `at/<date>/<HHMM>` for `at:<date>T<HH:MM>`, `at/<HHMM>` for a time
/// of day `at:<HH:MM>`, None for no hold. The item's tag and the row's hashtag both.
fn at_gate(at: &str) -> Option<String> {
    crate::queue::tags::time_gate(at.strip_prefix("at:")?)
}

/// The tags of a deploy step's job held until AT, its gate when it has one.
fn job_tags(at: &str) -> String {
    let gate = at_gate(at).map(|g| format!(" {g}")).unwrap_or_default();
    format!("needs:cluster{gate}")
}

/// What the steps below a step that already ran wait on, from the add's refusal OUT (exit 4): the -fix session of one
/// that failed, which owns its work (settleafter.rs job_fix), else nothing, as a step that passed holds none up.
fn ran_wait(out: &str, slug: &str) -> Option<String> {
    out.contains(&format!("{slug} already ran (failed "))
        .then(|| crate::queue::settleafter::job_fix(slug))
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
    fleet_base::sha1::hex(text.as_bytes())[..n].to_string()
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
    /// here only from a PR merged outside it. Run as shell it would do something nobody wrote, and as a session item it
    /// took a slot ahead of the board (ar-12015, which agent-queue's deploy_job now refuses), so it goes to the outbox as
    /// a row, its hold its `#at/` gate (deploy_row).
    ///
    /// A job waits (`--after`) on AFTER, the items this merge's after-merge steps are in: deploy-step runs one job at a
    /// time, so a check started before its own apply polls for a value only that apply sets and holds the runner the
    /// apply needs. Filing order alone does not do it: queued: is in whole seconds. Why:
    /// home-config#2684's shard check held the runner 40 minutes and timed out, and its helm upgrade ran 2 minutes later
    /// (2026-12-22, hc-2345). It also waits on each earlier command step of the same body that went into the queue with no
    /// at: hold, so the steps run in the order the body gives them (a failed one hands its waiters to its -fix session): the runner takes same-second items in slug order, a hash of the
    /// step. Why: #7474's closing `hub releases check` ran before the `kblab land merge` re-run above it that files
    /// the row it checks for, and failed (2026-12-30).
    pub(super) fn deploy_steps(&self, after: &[String]) {
        let mut waits = after.to_vec();
        let (pr, pr_ref) = (&self.c.pr, &self.c.pr_ref);
        let text = match self.c.view("body", ".body") {
            Ok(t) => t,
            Err(e) => return eprintln!("deploy: no After deploy: step read ({} pr view: {e}); re-run agent-land {pr} to add them", self.api()),
        };
        let project = self.c.of("project");
        let mut rows = std::collections::HashSet::new();
        for line in body::steps(&text) {
            let mut parts = line.splitn(3, '\x1f');
            let mut part = || parts.next().unwrap_or("").to_string();
            let (at, key, step) = (part(), part(), part());
            if !body::is_cmd(&step) {
                // the same line twice is one row, as the same job slug is one item
                if rows.insert(key) {
                    self.deploy_row(&project, &at, &step, "a step in words");
                }
                continue;
            }
            // a job refused for its runner is a row already (runner_row): the runner being there now makes no second one
            if self.row_known(&at, &step) {
                continue;
            }
            let mut body = format!(
                "{pr_ref} (merge {}) left this step for once its change is live: {step}\n",
                json::head(&self.oid, 12)
            );
            // the branch it merged into, which may not be the one the checkout tracks (deploy_step LIVE_BASE)
            body += &format!("{}{}\n", crate::deploy_step::BASE, self.c.base);
            body += "deploy-step runs it as soon as the checkout of the repo on the tools host holds the merge and the merge's after-merge items and the steps above it in the body closed ok, before any other rollout: a step that needs one waits on it in its own command. ";
            body += "Check the change is live first (a dotfiles merge: the main checkout is at or past the merge; a service: its rollout finished), then run it and prove what it changed.";
            if ssh_quote(&step) {
                let warn = "It passes a quoted arg after ssh <host>: ssh joins its args into one string the remote shell parses again, so the quotes are lost and a ? * [ or {} in it globs (no matches found on a healthy host, home-config#2514). Safe form: the whole remote command as one quoted word, ssh <host> \"<cmd with inner 'quotes'>\".";
                eprintln!("deploy: warning: {step}: {warn}");
                body += &format!("\n{warn}");
            }
            let wait = self.add_step(
                &project,
                Step {
                    label: "deploy",
                    slug: deploy_slug(pr, &key, self.c.nwo().unwrap_or("")),
                    tags: job_tags(&at),
                    title: String::new(),
                    step,
                    body,
                    job: true,
                    after: waits.join(" "),
                    at: at.clone(),
                },
            );
            // a held step is no wait: the steps below it would sit until its hold
            if let Some(w) = wait.filter(|w| at.is_empty() && !waits.contains(w)) {
                waits.push(w);
            }
        }
    }

    /// A STEP of PROJECT the queue takes as no job (WHY: a step in words, or a runner it refused), held until AT when
    /// set, as an outbox row: inbox-triage files it on the project's board (a line whose row is open joins it), where a
    /// session takes it in its turn, never ahead of the board as a session item would (deploy_steps). Each row filed is
    /// recorded on the item (`deploy_rows:`, a hash of the PR, merge, hold and step each), and one recorded is not filed
    /// again: a merged PR's landing that ended on a fault runs again (dispatch/headless.rs land_merged), and the outbox
    /// knows a line only until it is triaged.
    fn deploy_row(&self, project: &str, at: &str, step: &str, why: &str) {
        if self.row_known(at, step) {
            return;
        }
        let gate = at_gate(at).map(|g| format!(" #{g}")).unwrap_or_default();
        let row = format!(
            "#agent #p:{project} check(deploy): {step} (left by {} merge {}) #high #size/s #needs/cluster{gate}",
            self.c.pr_ref,
            json::head(&self.oid, 12)
        );
        match super::record::notes(&["outbox", "add", "--", &row]) {
            (0, _) => {
                println!("deploy: {why}, so a row, not a session: {row}");
                self.row_filed(at, step);
            }
            (rc, out) => eprintln!("deploy: {why}, not filed (notes exit {rc}: {}); file it by hand: notes outbox add -- '{row}'", out.lines().last().unwrap_or("")),
        }
    }

    /// The item's `deploy_rows:` as the queue holds it now, since this landing may have just filed one;
    /// None for no item, or one the queue does not show.
    fn rows_filed(&self) -> Option<String> {
        if self.c.item.is_empty() {
            return None;
        }
        let it = self.c.show(&self.c.item)?;
        Some(it.at("deploy_rows").as_str().unwrap_or("").to_string())
    }

    /// The key `deploy_rows:` holds a row of STEP held until AT under.
    fn row_id(&self, at: &str, step: &str) -> String {
        hash(&format!("{} {} {at} {step}", self.c.pr_ref, self.oid), 12)
    }

    /// Whether an earlier landing of this merge filed STEP as a row, said when so. An item that cannot be read knows none:
    /// a step filed twice is seen on the board, one never filed is not.
    fn row_known(&self, at: &str, step: &str) -> bool {
        let id = self.row_id(at, step);
        let known = self
            .rows_filed()
            .is_some_and(|f| f.split(' ').any(|k| k == id));
        if known {
            println!("deploy: row already filed: {step}");
        }
        known
    }

    /// Record STEP's row beside the ones filed, never over ones that could not be read.
    fn row_filed(&self, at: &str, step: &str) {
        if self.c.item.is_empty() {
            return;
        }
        let id = self.row_id(at, step);
        let set = match self.rows_filed() {
            Some(filed) => {
                let field = format!("deploy_rows={}", format!("{filed} {id}").trim());
                self.c.aq_do(&["set", &self.c.item, &field])
            }
            None => Err("the item could not be read".into()),
        };
        if let Err(e) = set {
            eprintln!("deploy: row not recorded on {} ({e}): a second landing of this merge may file it again", self.c.item);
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
                at: String::new(),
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
        let project = crate::registry().map_or(repo.clone(), |r| r.canonical(&repo));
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
        let r = self.c.aq(&["list", "--json", "--state", "queued,held"]);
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
                at: String::new(),
            },
        );
        queued.map(|_| slug)
    }

    /// Add S at high priority from the landed item, and say what became of it. Its title's kind is check, whose exit is
    /// report, so a clean run reads unrated, not no-pr (queue/outcome.rs), and its area is deploy: `notes ptask` links a
    /// row to its area system's standing epic, and after-merge is no system (hc-1842). A job the queue refuses for its
    /// runner (this host's stowed confs lag a runner conf that just merged, ar-10744) never goes in again as a session,
    /// which took a slot for one command (ar-12015): a deploy step is kept as an outbox row (deploy_row), an after-merge
    /// one said with the add to run by hand. The slug the steps below it wait on: its own when the item is in the
    /// queue, added now or before; its -fix session's when it already ran and failed (agent-queue add refuses it, exit 4),
    /// so a re-run of the landing keeps the body's order behind the session that owns the failure.
    fn add_step(&self, project: &str, s: Step) -> Option<String> {
        let Step {
            label,
            slug,
            tags,
            mut title,
            step,
            body,
            job,
            after,
            at,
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
        let r = loop {
            let mut args = add_args(project, &from, &slug, &tags);
            args.extend(mode.flags());
            args.push(&text);
            let r = self.c.aq(&args);
            let l = last(&r);
            let Some(warn) = mode.step_back(&l) else {
                break r;
            };
            eprintln!("{label}: warning: {slug} {warn}: {l}");
        };
        let form = mode.form();
        match r.rc {
            0 => println!("{label}: added {slug}{form}: {step}"),
            5 => println!("{label}: {slug} filed on the {project} board, the queue takes it from there: {step}"),
            4 => {
                println!("{label}: {slug} already ran: {step}");
                return ran_wait(&format!("{}{}", r.out, r.err), &slug);
            }
            _ if format!("{}{}", r.out, r.err).contains("already in the queue") => {
                println!("{label}: {slug} already queued: {step}");
                return Some(slug);
            }
            _ if label == "deploy" && self.runner_row(project, &at, &step, &slug, &last(&r)) => {}
            _ => eprintln!("{label}: not added ({}): agent-queue add --project {project} --priority high --from {from} --slug {slug} --tags '{tags}'{} '{title}'", last(&r), mode.shown()),
        }
        (r.rc == 0).then_some(slug)
    }

    /// A deploy step's job the queue refused for its runner, L its last line, kept as an outbox row: ar-10744, a host
    /// whose stowed confs lag a runner conf that just merged. False for any other refusal.
    fn runner_row(&self, project: &str, at: &str, step: &str, slug: &str, l: &str) -> bool {
        if !l.starts_with("agent-queue: --run ") {
            return false;
        }
        eprintln!("deploy: warning: {slug} refused for its runner: {l}");
        self.deploy_row(project, at, step, "a job the queue refused for its runner");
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
    use super::super::tests::scripted;
    use super::*;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_holds_board_gate_is_its_date_and_time() {
        assert_eq!(
            at_gate("at:2027-01-21T09:30").as_deref(),
            Some("at/2027-01-21/0930")
        );
        assert_eq!(
            at_gate("at:2027-01-21T00:00").as_deref(),
            Some("at/2027-01-21/0000")
        );
        // NEGATIVE CONTROL: no hold, no gate
        assert_eq!(at_gate("at:18:30").as_deref(), Some("at/1830"));
        assert_eq!(at_gate(""), None);
    }

    #[test]
    fn a_step_that_ran_and_failed_holds_the_steps_below_on_its_fix_session() {
        // ar-12442: #7619's landing re-ran after its step failed and filed it again beside its -fix session.
        let s = "after-deploy-7619-102672d-dotfiles";
        let said = |status: &str| {
            format!("agent-queue: {s} already ran ({status} 2026-12-30T15:57:45Z): an After deploy: step runs once a merge")
        };
        assert_eq!(
            ran_wait(&said("failed"), s).as_deref(),
            Some("after-deploy-7619-102672d-dotfiles-fix")
        );
        assert_eq!(
            ran_wait(&said("ok"), s),
            None,
            "a step that passed holds none up"
        );
        assert_eq!(ran_wait("agent-queue: store locked", s), None);
    }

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
        let roles = fleet_base::call::strs(&["a", "b"]);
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
                &fleet_base::call::strs(&["all"]),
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
    fn a_refused_wait_costs_the_wait_and_a_refused_runner_stands() {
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
        assert_eq!(m.form(), " as a job (deploy-step s), after a b");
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
        // ar-12015: a refused runner stands, the job said with its add to run by hand, never turned into a session
        let mut m = job("a");
        assert_eq!(
            m.step_back("agent-queue: --run names no agentctl runner"),
            None
        );
        assert!(m.job);
        assert_eq!(m.shown(), " --mode job --run 'deploy-step s' --after 'a'");
        // NEGATIVE CONTROL: a session add goes around nothing
        m.job = false;
        assert_eq!(
            m.step_back("agent-queue: --after a: no item has that slug"),
            None
        );
    }

    const FILE: &str = "show origin/main:.agent-land/after-merge";
    const TARGETS: &str = ":.agent-land/role-targets";

    /// The merged landing of o/r#42 for item ship of project game, its After deploy: commands all ones bash knows.
    fn merged(s: &Script) -> Land {
        let mut l = scripted(s, "");
        l.c.item = "ship".into();
        l.c.it = json::parse(r#"{"project":"game"}"#).unwrap();
        l.c.pr_ref = "o/r#42".into();
        l.oid = "fedcba9876543210".into();
        l
    }

    /// The adds made, in order.
    fn adds(s: &Script) -> Vec<String> {
        let log = s.log();
        log.into_iter()
            .filter(|l| l.starts_with("agent-queue add "))
            .collect()
    }

    /// The slug an add names.
    fn slug_of(add: &str) -> String {
        let (_, rest) = add.split_once("--slug ").unwrap();
        crate::land::gate::ctx::word(rest, 0).to_string()
    }

    #[test]
    fn a_merge_that_changes_a_named_path_adds_its_step_and_waits_on_it() {
        let run = |files: &str| {
            let s = Script::new();
            s.ok(
                FILE,
                "# a comment\n\nansible/,site.yml make apply\ndocs/ make docs\nlonely/\n",
            )
            .ok("gh-files", files)
            .ok("agent-queue list", "")
            .ok("bash -c", "")
            .ok("agent-queue add", "");
            (merged(&s).after_merge_steps(), adds(&s))
        };
        let (applies, added) = run("ansible/x.yml\nREADME.md");
        let slug = format!("after-merge-{}-42-r", hash("make apply", 7));
        assert_eq!(applies, [slug.as_str()]);
        assert_eq!(added.len(), 1, "{added:?}");
        assert!(
            added[0].contains(&format!("--mode job --run deploy-step {slug} ")),
            "one command is a job: {}",
            added[0]
        );
        assert!(added[0].contains("o/r#42 (merge fedcba987654) changed ansible/x.yml"));
        // NEGATIVE CONTROL: a file outside every named path, or sharing only a name's prefix, adds nothing
        assert_eq!(run("ansible2/x.yml\nsite.yml.bak"), (vec![], vec![]));
    }

    #[test]
    fn a_base_with_no_after_merge_file_or_a_pr_whose_files_cannot_be_read_adds_nothing() {
        let s = Script::new();
        s.on(FILE, 128, "", "fatal: path does not exist");
        assert!(merged(&s).after_merge_steps().is_empty());
        let s = Script::new();
        s.ok(FILE, "docs/ make docs")
            .on("gh-files", 1, "", "HTTP 502");
        assert!(merged(&s).after_merge_steps().is_empty());
        assert!(adds(&s).is_empty());
    }

    #[test]
    fn each_changed_role_gets_its_own_item_with_its_command_and_one_that_reaches_no_host_none() {
        let dir = Scratch::new("land-after-roles");
        let s = Script::new();
        s.ok(FILE, "a/roles/ apply {role}")
            .ok(TARGETS, "# says which hosts\n\n./targets --all\n")
            .ok(
                "gh-files",
                "a/roles/x/t.yml\na/roles/w/u.yml\na/roles/v/u.yml\na/roles/z/README.md",
            )
            .ok("agent-queue list", "")
            .ok("archive --format=tar", "")
            .ok("tar -xf", "")
            .ok(
                "timeout 120 bash -c ./targets --all",
                "# w: no host has it\nplay --tags x  # x\n",
            )
            .ok("bash -c", "")
            .ok("agent-queue add", "");
        let mut l = merged(&s);
        l.c.scratch = dir.0.display().to_string();
        let slug = |r: &str| {
            format!(
                "after-merge-{}-42-{}-r",
                hash("apply {role}", 7),
                hash(r, 5)
            )
        };
        assert_eq!(l.after_merge_steps(), [slug("v"), slug("x")]);
        let added = adds(&s);
        assert_eq!(added.len(), 2, "{added:?}");
        // role-targets names no v, so a session works out its hosts; x's command is the runner's
        assert!(added[0].contains("apply v\nRoles: v\n") && !added[0].contains("--mode job"));
        assert!(added[1].contains("apply x\nRoles: x\nCommand: play --tags x\n"));
        assert!(added[1].contains("--mode job"));
        assert!(
            !dir.0.join("role-targets").exists(),
            "the unpacked tree is gone"
        );
    }

    #[test]
    fn a_change_no_single_role_owns_is_one_all_item_and_a_check_only_one_holds_no_deploy_step() {
        let run = |said: &str| {
            let dir = Scratch::new("land-after-all");
            let s = Script::new();
            s.ok(FILE, "a/roles/ apply {role}")
                .ok(TARGETS, "./targets")
                .ok("gh-files", "a/roles/site.yml")
                .ok("agent-queue list", "")
                .ok("archive --format=tar", "")
                .ok("tar -xf", "")
                .ok("timeout 120", said)
                .ok("bash -c", "")
                .ok("agent-queue add", "");
            let mut l = merged(&s);
            l.c.scratch = dir.0.display().to_string();
            (l.after_merge_steps(), adds(&s))
        };
        let (applies, added) = run("play  # all\n");
        assert!(applies.is_empty(), "{applies:?}");
        assert_eq!(added.len(), 1);
        assert!(
            added[0].contains("Roles: all\nCommand: play\n") && added[0].contains("Check only")
        );
        // NEGATIVE CONTROL: with no command for all, a session applies it, and a deploy step waits on that
        let (applies, added) = run("");
        assert_eq!(applies, [slug_of(&added[0])]);
        assert!(!added[0].contains("--mode job"));
    }

    #[test]
    fn a_queued_apply_that_never_started_carries_this_merge_and_a_started_one_does_not() {
        let sha = hash("apply {role}", 7);
        let run = |project: &str, more: &str| {
            let s = Script::new();
            let item = format!(
                r#"{{"slug":"after-merge-{sha}-7-r","project":"{project}","task":"x\nRoles: x y"{more}}}"#
            );
            s.ok(FILE, "a/roles/ apply {role}")
                .on(TARGETS, 128, "", "fatal: no such path")
                .ok("gh-files", "a/roles/x/t.yml")
                .ok("agent-queue list", &item)
                .ok("agent-queue add", "");
            (merged(&s).after_merge_steps(), adds(&s).len())
        };
        let carried = format!("after-merge-{sha}-7-r");
        assert_eq!(run("r", ""), (vec![carried.clone()], 0));
        for (project, more) in [
            ("r", r#","first_started":"2026-12-30T10:00:00Z""#),
            ("r", r#","requeued":"1""#),
            ("other", ""),
        ] {
            let (applies, added) = run(project, more);
            assert_eq!(added, 1, "{project} {more}");
            assert!(!applies.contains(&carried));
        }
    }

    #[test]
    fn a_queued_item_checks_only_when_it_is_all_with_a_command() {
        let s = Script::new();
        s.ok(
            "agent-queue list",
            concat!(
                r#"{"slug":"c","project":"r","task":"t\nRoles: all\nCommand: play"}"#,
                "\n",
                r#"{"slug":"s","project":"r","task":"t\nRoles: all"}"#,
                "\n",
                r#"{"slug":"x","project":"r","task":"t\nRoles: x\nCommand: play"}"#,
                "\n",
                r#"{"slug":"n","project":"r","task":"t"}"#
            ),
        );
        let (of, checks) = merged(&s).queued_roles("r");
        let of: Vec<(&str, &str)> = of.iter().map(|(s, r)| (s.as_str(), r.as_str())).collect();
        assert_eq!(of, [("c", "all"), ("s", "all"), ("x", "x"), ("n", "")]);
        assert_eq!(checks, ["c"]);
        // a queue that cannot be read covers nothing, so the step is added again rather than lost
        let s = Script::new();
        s.on("agent-queue list", 1, "", "no store");
        assert!(merged(&s).queued_roles("r").0.is_empty());
    }

    #[test]
    fn an_add_is_waited_on_only_when_its_item_is_in_the_queue() {
        let add = |label: &'static str, rc: i32, err: &str| {
            let s = Script::new();
            s.on("agent-queue add", rc, "", err)
                .ok("agent-queue show", "{}")
                .ok("agent-queue set", "")
                .ok("notes outbox add", "");
            let got = merged(&s).add_step(
                "game",
                Step {
                    label,
                    slug: "s".into(),
                    tags: job_tags("at:2027-01-21T09:30"),
                    title: String::new(),
                    step: "make a".into(),
                    body: "b".into(),
                    job: true,
                    after: String::new(),
                    at: "at:2027-01-21T09:30".into(),
                },
            );
            (
                got,
                s.count("notes outbox add"),
                s.count("#at/2027-01-21/0930"),
            )
        };
        let here = Some("s".to_string());
        assert_eq!(add("deploy", 0, ""), (here.clone(), 0, 0));
        assert_eq!(
            add("deploy", 1, "agent-queue: s is already in the queue"),
            (here, 0, 0)
        );
        assert_eq!(
            add("deploy", 5, ""),
            (None, 0, 0),
            "on the board, not in the queue"
        );
        assert_eq!(
            add(
                "deploy",
                4,
                "agent-queue: s already ran (failed 2026-12-30T15:57:45Z)"
            )
            .0,
            Some(crate::queue::settleafter::job_fix("s"))
        );
        // ar-12015: a deploy step refused for its runner is kept as a held row; any other refusal files none
        let runner = "agent-queue: --run names no agentctl runner";
        assert_eq!(add("deploy", 2, runner), (None, 1, 1));
        assert_eq!(add("deploy", 1, "agent-queue: disk full"), (None, 0, 0));
        assert_eq!(add("after-merge", 2, runner), (None, 0, 0));
    }

    #[test]
    fn a_refused_wait_is_added_again_waiting_on_nothing() {
        let s = Script::new();
        s.on(
            "agent-queue add",
            2,
            "",
            "agent-queue: --after gone: no item has that slug",
        )
        .ok("agent-queue add", "");
        let got = merged(&s).add_step(
            "game",
            Step {
                label: "deploy",
                slug: "s".into(),
                tags: "needs:cluster".into(),
                title: String::new(),
                step: "make a".into(),
                body: "b".into(),
                job: true,
                after: "gone".into(),
                at: String::new(),
            },
        );
        assert_eq!(got.as_deref(), Some("s"));
        let added = adds(&s);
        assert_eq!(added.len(), 2);
        assert!(added[0].contains("--after gone") && !added[1].contains("--after"));
    }

    #[test]
    fn deploy_steps_wait_on_the_applies_and_the_unheld_steps_above_and_words_are_one_row() {
        let s = Script::new();
        s.ok(
            "pr-view",
            "After deploy: make x\nAfter deploy: at:2027-01-21T09:30 make b\nAfter deploy: make c\nAfter deploy: tell the team\nAfter deploy: tell the team\n",
        )
        .ok("agent-queue show", r#"{"deploy_rows":"old"}"#)
        .ok("agent-queue set", "")
        .ok("agent-queue add", "")
        .ok("bash -c", "")
        .ok("notes outbox add", "");
        let l = merged(&s);
        l.deploy_steps(&["up".into()]);
        let added = adds(&s);
        assert_eq!(added.len(), 3, "{added:?}");
        let a = slug_of(&added[0]);
        assert!(added[0].contains("--after up check(deploy): make x "));
        assert!(added[1].contains("--tags needs:cluster at/2027-01-21/0930 "));
        for add in &added[1..] {
            assert!(
                add.contains(&format!("--after up {a} check(deploy)")),
                "a held step holds none below it: {add}"
            );
        }
        assert_eq!(s.count("notes outbox add"), 1);
        assert_eq!(
            s.count(&format!(
                "agent-queue set ship deploy_rows=old {}",
                l.row_id("", "tell the team")
            )),
            1
        );
    }

    /// ar-12177: the row's hold was read back from the item's at/ tag, which the row writer finds no gate in, so the
    /// row could start at once, under a key the next landing did not know.
    #[test]
    fn a_held_step_refused_for_its_runner_is_a_row_with_its_gate_recorded_by_the_bodys_hold() {
        for (hold, gate) in [
            ("at:2027-01-21T09:30", "#at/2027-01-21/0930"),
            ("at:18:30", "#at/1830"),
        ] {
            let s = Script::new();
            s.ok("pr-view", &format!("After deploy: {hold} make b\n"))
                .ok("agent-queue show", "{}")
                .ok("agent-queue set", "")
                .on(
                    "agent-queue add",
                    2,
                    "",
                    "agent-queue: --run names no agentctl runner",
                )
                .ok("bash -c", "")
                .ok("notes outbox add", "");
            let l = merged(&s);
            l.deploy_steps(&[]);
            assert_eq!(s.count("notes outbox add"), 1, "{hold}");
            assert_eq!(s.count(&format!("#needs/cluster {gate}")), 1, "{hold}");
            let id = l.row_id(hold, "make b");
            let set = format!("agent-queue set ship deploy_rows={id}");
            assert_eq!(s.count(&set), 1, "{hold}");
        }
    }

    #[test]
    fn a_step_an_earlier_landing_filed_as_a_row_is_neither_added_nor_filed_again() {
        let s = Script::new();
        let l = merged(&s);
        let known = format!(
            "{} {}",
            l.row_id("", "make x"),
            l.row_id("", "tell the team")
        );
        s.ok(
            "pr-view",
            "After deploy: make x\nAfter deploy: tell the team\n",
        )
        .ok(
            "agent-queue show",
            &format!(r#"{{"deploy_rows":"{known}"}}"#),
        )
        .ok("bash -c", "");
        l.deploy_steps(&[]);
        assert!(adds(&s).is_empty());
        assert_eq!(s.count("notes outbox add"), 0);
    }
}
