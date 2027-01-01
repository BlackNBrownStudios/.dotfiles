//! The overlay gate over two sandbox repos, real git and the in-process agent-core forge fetch. These were agent_land_overlay.bats
//! cases. The public repo's queue-doc.yml names one suite, ids.bats, a shell script that prints TAP (a fake bats runs it):
//! every id the public code names is a row of the private repo, and with a `both` file every row an id (a fact checked
//! both ways). Main names id a and private main has row a; the PR head names b too, and the private PR #7 adds row b.
//! The forge search and gh answer from the test; the gate builds nothing, so no cargo or build-scope stands in.

use super::*;
use crate::land::gate::Stop;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;
use std::rc::Rc;

/// A gate's conf with every default and no override: its checkout DIR, the private checkout PRIVATE, its clones under
/// ROOT, the public repo o/r, and a search that finds no private PR.
pub(super) fn conf(dir: &str, private: &str, root: PathBuf) -> Conf {
    Conf {
        repo: "o/r".into(),
        private: private.into(),
        dir: dir.into(),
        root,
        vendor: String::new(),
        fetch_timeout: FETCH_TIMEOUT.into(),
        suite_timeout: SUITE_TIMEOUT.into(),
        search: Box::new(|_, _| Ok(None)),
        queued: Box::new(|_| Ok(false)),
        said: RefCell::default(),
        building: RefCell::default(),
    }
}

/// The suite queue-doc.yml names, as TAP.
const IDS: &str = r##"top=$(dirname "$0")/../..
named() { for id in $(cat "$top/code.ids"); do grep -qx "$id" "$DOTFILES_PRIVATE/rows" || { echo "no row: $id"; return 1; }; done; }
listed() { [ -f "$top/both" ] || return 0; for id in $(cat "$DOTFILES_PRIVATE/rows"); do grep -qx "$id" "$top/code.ids" || { echo "no id: $id"; return 1; }; done; }
check() { if why=$($2); then echo "ok $1 $3"; else echo "not ok $1 $3"; echo "# $why"; fi; }
echo 1..2
check 1 named 'every id the code names is a private row'
check 2 listed 'every private row is an id the code names'
"##;

/// A bats that runs a suite as a shell script.
const BATS: &str = "#!/bin/sh\n[ \"$1\" = --tap ] && shift\nexec sh \"$1\"\n";

/// The private checkout's origin, which the forge search reads its owner from.
const ORIGIN: &str = "https://forge.example/kblack0610/.dotfiles-private.git";

pub(super) fn put(path: &str, body: &str) {
    fleet_base::test_util::write(Path::new(path), body);
}

fn exe(path: &str, body: &str) {
    agent_core::exec_stub::write_exec(Path::new(path), body);
}

/// `git -C DIR ARGS` as a test user, its stdout.
pub(super) fn g(dir: &str, args: &[&str]) -> String {
    let mut all = vec!["-C", dir, "-c", "user.name=t", "-c", "user.email=t@t"];
    all.extend(args);
    git(&all).unwrap_or_else(|e| panic!("git {}: {e}", args.join(" ")))
}

/// A script for one case: a call through `fleet_base::output` to the sandbox repos' git, the in-process forge fetch, the
/// CI agent-core the gate copied in or the suite under its `timeout` guard runs for real, as in the cases that hold no script.
pub(super) fn script() -> Script {
    let s = Script::new();
    s.real("git")
        .real("agent-core forge ")
        .real("agent-core")
        .real("timeout");
    s
}

fn short(sha: &str) -> &str {
    &sha[..8]
}

pub(super) struct Fx {
    pub(super) s: Scratch,
    c: Ctx,
    /// The PR's checkout, on its head.
    pub(super) public: String,
    /// The private checkout, on main.
    private: String,
    /// What the forge search finds.
    found: Rc<RefCell<Option<String>>>,
    /// The owners it was asked for.
    owners: Rc<RefCell<Vec<String>>>,
    repo: String,
    tweak: fn(&mut Conf),
    /// The base tip the gate last refused on while a run builds it.
    building: Option<String>,
}

/// A bare repo at TOP/NAME.git, cloned to TOP/NAME with FILE holding BODY pushed as main; the clone's path.
fn repo(top: &str, name: &str, file: &str, body: &str) -> String {
    let (bare, dir) = (format!("{top}/{name}.git"), format!("{top}/{name}"));
    git(&["init", "-q", "--bare", "-b", "main", &bare]).unwrap();
    git(&["clone", "-q", &bare, &dir]).unwrap();
    put(&format!("{dir}/{file}"), body);
    g(&dir, &["add", "-A"]);
    g(&dir, &["commit", "-qm", "base"]);
    g(&dir, &["push", "-q", "origin", "HEAD:main"]);
    dir
}

/// The public repo: main names id a, and the PR's branch pr-42 names b too.
fn public_repo(top: &str) -> String {
    let public = repo(top, "pub", "code.ids", "a\n");
    put(
        &format!("{public}/{WORKFLOW}"),
        "jobs:\n  run: bats public/tests/unit/ids.bats\n",
    );
    put(&format!("{public}/tests/unit/ids.bats"), IDS);
    g(&public, &["add", "-A"]);
    g(&public, &["commit", "-qm", "the suite"]);
    g(&public, &["push", "-q", "origin", "HEAD:main"]);
    g(&public, &["checkout", "-qb", "pr-42"]);
    put(&format!("{public}/code.ids"), "a\nb\n");
    g(&public, &["commit", "-qam", "names b"]);
    public
}

/// The private repo: main has row a, and PR #7 adds row b. Its origin reads as ORIGIN.
fn private_repo(top: &str) -> String {
    let private = repo(top, "priv", "rows", "a\n");
    let to = format!("url.{top}/priv.git.insteadOf");
    g(&private, &["config", &to, ORIGIN]);
    g(&private, &["remote", "set-url", "origin", ORIGIN]);
    g(&private, &["checkout", "-qb", "row-b"]);
    put(&format!("{private}/rows"), "a\nb\n");
    g(&private, &["commit", "-qam", "row b"]);
    g(&private, &["push", "-q", "origin", "HEAD:refs/pull/7/head"]);
    g(&private, &["checkout", "-q", "main"]);
    private
}

/// The vendored bats beside agent-land.
fn tools(top: &str) {
    exe(&format!("{top}/vendor/bats-core/bin/bats"), BATS);
    for d in ["bats-support", "bats-assert"] {
        std::fs::create_dir_all(format!("{top}/vendor/{d}")).unwrap();
    }
}

impl Fx {
    pub(super) fn new(name: &str) -> Fx {
        let s = Scratch::new(name);
        let top = s.0.display().to_string();
        let (public, private) = (public_repo(&top), private_repo(&top));
        tools(&top);
        let c = Ctx {
            pr: "42".into(),
            item: "hc-x".into(),
            base: "main".into(),
            remote: "origin".into(),
            land_bin: format!("{top}/bin"),
            hold_bin: "true".into(),
            ..Ctx::default()
        };
        Fx {
            s,
            c,
            public,
            private,
            found: Rc::default(),
            owners: Rc::default(),
            repo: "o/r".into(),
            tweak: |_| {},
            building: None,
        }
    }

    fn at(&self, sub: &str) -> String {
        format!("{}/{sub}", self.s.0.display())
    }

    fn root(&self) -> PathBuf {
        self.s.0.join("cache/agent-land")
    }

    /// The forge search finds the open private PR #N naming the item.
    fn private_pr(&self, n: u32) {
        *self.found.borrow_mut() = Some(format!("kblack0610/.dotfiles-private#{n}"));
    }

    /// Private main takes ROWS.
    fn private_main(&self, rows: &str) {
        put(&format!("{}/rows", self.private), rows);
        g(&self.private, &["commit", "-qam", "rows"]);
        g(&self.private, &["push", "-q", "origin", "HEAD:main"]);
    }

    /// The PR head takes BODY in FILE.
    fn head_has(&self, file: &str, body: &str) {
        put(&format!("{}/{file}", self.public), body);
        g(&self.public, &["add", "-A"]);
        g(&self.public, &["commit", "-qm", file]);
    }

    /// Public main and the PR head take FILE, executable and holding BODY, then the head deletes it, as #7484 deleted
    /// agentctl-inbox-triage.
    fn head_deletes(&self, file: &str, body: &str) {
        let (p, bin) = (&self.public, file);
        g(p, &["checkout", "-q", "main"]);
        // git sets the exec bit (the index, then the checkout from it); the file is never run, and BODY may be data (canary.py)
        put(&format!("{p}/{bin}"), body);
        g(p, &["add", "-A"]);
        g(p, &["update-index", "--chmod=+x", bin]);
        g(p, &["checkout", "--", bin]);
        g(p, &["commit", "-qm", "the tool"]);
        g(p, &["push", "-q", "origin", "HEAD:main"]);
        g(p, &["checkout", "-q", "pr-42"]);
        g(p, &["merge", "-q", "--no-edit", "main"]);
        g(p, &["rm", "-q", bin]);
        g(p, &["commit", "-qm", "deletes the tool"]);
    }

    /// Private main takes FILE holding BODY.
    fn private_main_has(&self, file: &str, body: &str) {
        put(&format!("{}/{file}", self.private), body);
        g(&self.private, &["add", "-A"]);
        g(&self.private, &["commit", "-qm", file]);
        g(&self.private, &["push", "-q", "origin", "HEAD:main"]);
    }

    /// The overlay gate alone on the PR's head, and what it said.
    fn land(&mut self) -> (Gate, Vec<String>) {
        self.c.head = g(&self.public, &["rev-parse", "HEAD"]);
        if self.c.pr_ref.is_empty() {
            self.c.pr_ref = format!("{}#42", self.repo);
        }
        let mut conf = conf(&self.public, &self.private, self.root());
        conf.repo = self.repo.clone();
        conf.vendor = self.at("vendor");
        let (found, owners) = (Rc::clone(&self.found), Rc::clone(&self.owners));
        conf.search = Box::new(move |_, owner| {
            owners.borrow_mut().push(owner.to_string());
            Ok(found.borrow().clone())
        });
        (self.tweak)(&mut conf);
        let got = checked(&self.c, &conf);
        self.building = conf.building.take();
        (got, conf.said())
    }

    /// The gate's refusal, which changed nothing.
    pub(super) fn refused(&mut self) -> String {
        match self.land().0 {
            Err(Stop::Die(why)) => why,
            other => panic!("not a refusal: {other:?}"),
        }
    }

    /// The gate passed; what it said.
    fn passed(&mut self) -> String {
        let (got, said) = self.land();
        assert_eq!(got, Ok(()), "said: {said:?}");
        said.join("\n")
    }

    /// Nothing the gate made outlives it.
    fn clones_gone(&self) -> bool {
        std::fs::read_dir(self.root()).map_or(true, |mut d| d.next().is_none())
    }
}

const RED: &str = "tests/unit/ids.bats: every id the code names is a private row";

#[test]
fn a_head_red_against_private_main_with_no_private_pr_naming_its_item_is_refused_naming_the_case() {
    let mut f = Fx::new("ov-no-pr");
    let why = f.refused();
    assert!(why.contains(RED), "{why}");
    assert!(
        why.contains("no open Forgejo .dotfiles-private PR names hc-x"),
        "{why}"
    );
}

#[test]
fn the_default_overlay_repo_is_the_public_repos_current_slug_so_its_pr_is_gated_with_no_override() {
    let mut f = Fx::new("ov-default");
    f.private_pr(7);
    f.repo = REPO.into();
    assert_eq!(REPO, "BlackNBrownStudios/.dotfiles");
    assert!(f
        .refused()
        .contains("until kblack0610/.dotfiles-private#7 lands"));
}

#[test]
fn a_gate_killed_past_its_trap_leaves_nothing_a_dead_gates_dir_and_any_other_overlay_entry_go_a_live_gates_stays(
) {
    let mut f = Fx::new("ov-sweep");
    f.private_main("a\nb\n");
    let mut gone = fleet_base::spawn(&mut Command::new("true")).unwrap();
    let dead = gone.id();
    gone.wait().unwrap();
    let mut live = fleet_base::spawn(Command::new("tail").args(["-f", "/dev/null"])).unwrap();
    let root = f.root();
    let (dead_dir, other, live_dir) = (
        root.join(format!("overlay.{dead}")),
        root.join("overlay-target"),
        root.join(format!("overlay.{}", live.id())),
    );
    for d in [
        dead_dir.join("target/debug"),
        other.join("debug"),
        live_dir.clone(),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let got = f.land().0;
    let _ = live.kill();
    let _ = live.wait();
    assert_eq!(got, Ok(()));
    assert!(!dead_dir.exists() && !other.exists());
    assert!(live_dir.is_dir());
}

#[test]
fn a_head_red_against_private_main_is_refused_naming_the_open_private_pr_to_land_first_with_partial(
) {
    let mut f = Fx::new("ov-first");
    f.private_pr(7);
    let why = f.refused();
    assert!(
        why.contains("until kblack0610/.dotfiles-private#7 lands"),
        "{why}"
    );
    assert!(
        why.contains("agent-land 7 --repo kblack0610/.dotfiles-private --item hc-x --partial"),
        "{why}"
    );
}

#[test]
fn the_private_pr_is_searched_under_the_owner_of_the_private_checkouts_origin_not_the_public_prs_org(
) {
    let mut f = Fx::new("ov-owner");
    f.private_pr(7);
    f.repo = REPO.into();
    assert!(f
        .refused()
        .contains("until kblack0610/.dotfiles-private#7 lands"));
    assert_eq!(*f.owners.borrow(), ["kblack0610"]);
}

#[test]
fn a_private_checkout_whose_origin_names_no_owner_refuses_the_search_never_the_public_prs_org() {
    let mut f = Fx::new("ov-no-owner");
    f.private_pr(7);
    let to = f.at("priv.git");
    g(
        &f.private,
        &["remote", "set-url", "origin", "origin-without-owner"],
    );
    g(
        &f.private,
        &[
            "config",
            &format!("url.{to}.insteadOf"),
            "origin-without-owner",
        ],
    );
    f.repo = REPO.into();
    // A dotfiles landing whose search failed reads the pair hold first: no grant names, and no hold stands.
    let s = script();
    s.on("grant-names", 1, "", "").ok("check forgejo", "");
    let why = f.refused();
    assert!(why.contains("names no owner"), "{why}");
    assert!(f.owners.borrow().is_empty());
}

#[test]
fn a_head_still_red_with_the_private_pr_applied_is_refused_naming_both() {
    let mut f = Fx::new("ov-still");
    f.private_pr(9);
    g(&f.private, &["checkout", "-qb", "wrong"]);
    put(&format!("{}/rows", f.private), "a\nc\n");
    g(&f.private, &["commit", "-qam", "row c, not b"]);
    g(
        &f.private,
        &["push", "-q", "origin", "HEAD:refs/pull/9/head"],
    );
    g(&f.private, &["checkout", "-q", "main"]);
    let why = f.refused();
    assert!(
        why.contains("still red with kblack0610/.dotfiles-private#9 applied"),
        "{why}"
    );
}

#[test]
fn once_the_private_row_is_on_private_main_the_head_lands_and_the_clones_are_gone() {
    let mut f = Fx::new("ov-lands");
    f.private_main("a\nb\n");
    let said = f.passed();
    assert!(
        said.contains("the queue doc suites pass with #42 against private main"),
        "{said}"
    );
    assert!(f.clones_gone());
}

/// A runner conf that runs `tool` from its COMMAND, the private half #7484 needed on main first.
const CONF: &str = ".config/agentctl/agents/tool.conf";

#[test]
fn a_head_that_deletes_a_command_a_private_conf_and_script_still_run_is_refused_naming_both() {
    // ar-12262
    let mut f = Fx::new("ov-calls");
    f.private_main("a\nb\n");
    f.private_main_has(
        CONF,
        "# tool runs the sweep\nCOMMAND=\"$HOME/.local/bin/tool --watch\"\n",
    );
    f.private_main_has(
        ".local/bin/caller",
        "#!/bin/sh\n\"$HOME/.local/bin/tool\" --backlog || true\n",
    );
    f.head_deletes(".local/bin/tool", TOOL);
    let why = f.refused();
    for caller in [CONF, ".local/bin/caller"] {
        assert!(
            why.contains(&format!("calls: private {caller} runs .local/bin/tool")),
            "{why}"
        );
    }
    assert!(
        why.contains("no open Forgejo .dotfiles-private PR names hc-x"),
        "{why}"
    );
}

#[test]
fn a_head_that_deletes_a_shared_hooks_script_a_private_conf_still_runs_is_refused() {
    // ar-12479: #7562 deleted archive-stale-plans.sh while plan-archive.conf ran it, and the 04:15 run exited 127.
    let mut f = Fx::new("ov-calls-hooks");
    f.private_main("a\nb\n");
    f.private_main_has(CONF, "COMMAND=\"$HOME/.config/shared-hooks/tool --yes\"\n");
    // Review of ar-12479: a skill script and a systemd unit source shared-hooks scripts too.
    let (skill, unit) = (
        ".claude/skills/lab/regen",
        ".config/systemd/user/agentctl@.service",
    );
    f.private_main_has(skill, "#!/bin/sh\n. \"$HOME/.config/shared-hooks/tool\"\n");
    f.private_main_has(
        unit,
        "ExecStart=/bin/bash -c '. %h/.config/shared-hooks/tool; exec x'\n",
    );
    f.head_deletes(".config/shared-hooks/tool", TOOL);
    let why = f.refused();
    for caller in [CONF, skill, unit] {
        assert!(
            why.contains(&format!(
                "calls: private {caller} runs .config/shared-hooks/tool"
            )),
            "{why}"
        );
    }
}

#[test]
fn a_head_that_deletes_a_lib_a_private_script_still_sources_is_refused() {
    // ar-13155: #8026 deleted .local/lib/forge-pr.sh while the private watch-companion-loop sourced it.
    let mut f = Fx::new("ov-calls-lib");
    f.private_main("a\nb\n");
    f.private_main_has(
        ".local/bin/caller",
        "#!/usr/bin/env bash\n( . \"$HOME/.local/lib/tool\" || exit 1; tool_view )\n",
    );
    // Its review: the private model-lane, a Python script, runs bash that sources a lib by its path.
    f.private_main_has(
        ".claude/skills/lane/lane",
        "#!/usr/bin/env python3\nrun([\"bash\", \"-c\", '. \"$HOME/.local/lib/tool\" && tool_view'])\n",
    );
    // A bare name in Python is data, not a call.
    f.private_main_has(
        ".local/bin/names",
        "#!/usr/bin/env python3\nNAMES = [\"tool\"]\n",
    );
    f.head_deletes(".local/lib/tool", TOOL);
    let why = f.refused();
    for caller in [".local/bin/caller", ".claude/skills/lane/lane"] {
        assert!(
            why.contains(&format!("calls: private {caller} runs .local/lib/tool")),
            "{why}"
        );
    }
    assert!(!why.contains("private .local/bin/names"), "{why}");
}

#[test]
fn the_same_deletion_lands_once_the_private_half_is_on_main() {
    let mut f = Fx::new("ov-calls-landed");
    f.private_main("a\nb\n");
    // The private half: the conf runs the new verb, and only a comment still names the old command.
    f.private_main_has(
        CONF,
        "# was .local/bin/tool\nCOMMAND=\"$HOME/.local/bin/notes sweep --watch\"\n",
    );
    f.head_deletes(".local/bin/tool", TOOL);
    assert!(f.passed().contains("the queue doc suites pass with #42"));
}

#[test]
fn a_deletion_whose_private_pr_calls_the_replacement_the_head_adds_lands_public_first() {
    // Review of ar-12262: the private half calls the new command, so it cannot go first onto a public main without it.
    let mut f = Fx::new("ov-calls-both");
    f.private_main("a\nb\n");
    f.private_main_has(CONF, "COMMAND=\"$HOME/.local/bin/tool --watch\"\n");
    f.head_deletes(".local/bin/tool", TOOL);
    f.head_has(".local/bin/tool2", "#!/bin/sh\n");
    g(&f.private, &["checkout", "-qb", "to-tool2"]);
    put(
        &format!("{}/{CONF}", f.private),
        "COMMAND=\"$HOME/.local/bin/tool2 --watch\"\n",
    );
    g(&f.private, &["commit", "-qam", "runs tool2"]);
    g(
        &f.private,
        &["push", "-q", "origin", "HEAD:refs/pull/11/head"],
    );
    g(&f.private, &["checkout", "-q", "main"]);
    f.private_pr(11);
    let s = script();
    private_ready(&s);
    let said = f.passed();
    assert!(said.contains("each need the other"), "{said}");
    assert!(
        said.contains("agent-land 11 --repo kblack0610/.dotfiles-private"),
        "{said}"
    );
}

#[test]
fn a_deleted_command_the_private_bin_still_has_holds_nothing() {
    let mut f = Fx::new("ov-calls-private-bin");
    f.private_main("a\nb\n");
    f.private_main_has(CONF, "COMMAND=\"$HOME/.local/bin/tool --watch\"\n");
    f.private_main_has(".local/bin/tool", "#!/bin/sh\n");
    f.head_deletes(".local/bin/tool", TOOL);
    assert!(f.passed().contains("the queue doc suites pass with #42"));
}

/// A tool's body, and a library that defines canary_top_up, which #7368 deleted.
const TOOL: &str = "#!/bin/sh\n";
const LIB: &str = ".local/lib/canary.py";
const TOP_UP: &str = "def canary_top_up():\n    pass\n";
const QUEUE: &str = ".config/agentctl/QUEUE.md";

#[test]
fn a_head_that_deletes_a_function_a_private_doc_still_names_is_refused_naming_the_line() {
    // ar-12484: the replay of #7368, which deleted canary_top_up while private QUEUE.md still named it.
    let mut f = Fx::new("ov-docs");
    f.private_main("a\nb\n");
    f.private_main_has(QUEUE, "# Queue\nA pass runs `canary_top_up` nightly.\n");
    f.head_deletes(LIB, TOP_UP);
    let why = f.refused();
    assert!(
        why.contains("docs: private .config/agentctl/QUEUE.md:2 names `canary_top_up`, which this landing deletes"),
        "{why}"
    );
    assert!(
        why.contains("no open Forgejo .dotfiles-private PR names hc-x"),
        "{why}"
    );
}

#[test]
fn a_deletion_no_doc_names_in_a_code_span_lands() {
    // The negative control: prose about the function, and a longer name in a span, name nothing it deletes.
    let mut f = Fx::new("ov-docs-prose");
    f.private_main("a\nb\n");
    f.private_main_has(
        QUEUE,
        "canary_top_up ran nightly; `canary_top_up_v2` runs now.\n",
    );
    f.head_deletes(LIB, TOP_UP);
    assert!(f.passed().contains("the queue doc suites pass with #42"));
}

#[test]
fn a_head_that_deletes_a_file_a_public_doc_still_names_is_refused_with_no_private_pr_asked_for() {
    let mut f = Fx::new("ov-docs-public");
    f.private_main("a\nb\n");
    f.head_has(
        "docs/run.md",
        "Run:\n\n```\npython3 ~/.local/lib/canary.py --once\n```\n",
    );
    f.head_deletes(LIB, "pass\n");
    let why = f.refused();
    assert!(
        why.contains("deletes what a public doc still names"),
        "{why}"
    );
    assert!(
        why.contains("docs: public docs/run.md:4 names `.local/lib/canary.py`"),
        "{why}"
    );
    // ar-12879: a plain stem is a name other tools share, so the path names the file, never `canary.py` alone.
    assert!(!why.contains("names `canary.py`"), "{why}");
    assert!(!why.contains("Forgejo"), "{why}");
}

#[test]
fn a_private_pr_that_drops_the_mention_lands_first() {
    let mut f = Fx::new("ov-docs-private-pr");
    f.private_main("a\nb\n");
    f.private_main_has(QUEUE, "A pass runs `canary_top_up` nightly.\n");
    f.head_deletes(LIB, TOP_UP);
    g(&f.private, &["checkout", "-qb", "drop-mention"]);
    put(
        &format!("{}/{QUEUE}", f.private),
        "A pass tops nothing up.\n",
    );
    g(&f.private, &["commit", "-qam", "drops the mention"]);
    g(
        &f.private,
        &["push", "-q", "origin", "HEAD:refs/pull/12/head"],
    );
    g(&f.private, &["checkout", "-q", "main"]);
    f.private_pr(12);
    let why = f.refused();
    assert!(
        why.contains("until kblack0610/.dotfiles-private#12 lands"),
        "{why}"
    );
    assert!(why.contains("--partial"), "{why}");
}

#[test]
fn a_case_already_red_at_the_base_is_not_the_heads_it_does_not_hold_the_landing() {
    let mut f = Fx::new("ov-base-red");
    f.private_main("z\n");
    assert!(f.passed().contains("the queue doc suites pass with #42"));
}

#[test]
fn a_case_already_red_at_the_base_that_the_head_fails_differently_holds_the_landing() {
    // ar-11865
    let mut f = Fx::new("ov-base-red-differs");
    f.private_main("z\n");
    f.head_has("code.ids", "b\na\n");
    let why = f.refused();
    assert!(why.contains(&format!("{RED} [detail ")), "{why}");
}

/// The private PR #N's checks, each `(context, state)`, as pr-head-checks prints them.
fn statuses(all: &[(&str, &str)]) -> String {
    let one = |(name, state): &(&str, &str)| {
        format!(
            r#"{{"state":"{state}","name":"{name}","context":"{name}","detailsUrl":"https://forge.example/o/r/actions/runs/1/jobs/0"}}"#
        )
    };
    format!("[{}]", all.iter().map(one).collect::<Vec<_>>().join(","))
}

/// The private PR can land now: it changes no protected file and its checks are green.
fn private_ready(s: &Script) {
    s.ok("protected-gate", "protected: no protected file changed\n");
    s.ok(
        "pr-head-checks",
        &statuses(&[("tests / uncovered (pull_request)", "SUCCESS")]),
    );
}

/// The head names c and private PR #8 adds row c, with a `both` file on public main: each needs the other. The private
/// PR's head, which carries the private queue doc workflow.
fn both_ways(f: &Fx) -> String {
    f.private_pr(8);
    f.head_has("both", "");
    g(&f.public, &["push", "-q", "origin", "HEAD:main"]);
    g(&f.public, &["fetch", "-q", "origin"]);
    f.head_has("code.ids", "a\nb\nc\n");
    f.private_main("a\nb\n");
    g(&f.private, &["checkout", "-qb", "row-c"]);
    put(&format!("{}/rows", f.private), "a\nb\nc\n");
    put(
        &format!("{}/.forgejo/workflows/queue-doc.yml", f.private),
        "name: queue doc\n\non:\n  pull_request:\n",
    );
    g(&f.private, &["add", "-A"]);
    g(&f.private, &["commit", "-qm", "row c"]);
    g(
        &f.private,
        &["push", "-q", "origin", "HEAD:refs/pull/8/head"],
    );
    let head = g(&f.private, &["rev-parse", "HEAD"]);
    g(&f.private, &["checkout", "-q", "main"]);
    head
}

#[test]
fn a_fact_checked_both_ways_lands_the_head_first_with_a_line_naming_the_private_pr_to_land_next() {
    let mut f = Fx::new("ov-both");
    let head = both_ways(&f);
    let s = script();
    // Its queue doc check reads public main, which lacks the head, so it is red until the head lands: not the PR's own.
    let checks = statuses(&[
        ("queue doc / queue doc (pull_request)", "FAILURE"),
        ("tests / uncovered (pull_request)", "SUCCESS"),
    ]);
    s.ok("pr-head-checks", &checks);
    private_ready(&s);
    let said = f.passed();
    assert!(said.contains("each need the other"), "{said}");
    assert!(
        said.contains(
            "land it next (agent-land 8 --repo kblack0610/.dotfiles-private --item hc-x)"
        ),
        "{said}"
    );
    // ar-12342: both asked about the private PR at its own head, the protected files against private main.
    let them = "--pr 8 --repo kblack0610/.dotfiles-private --fj forge.example/kblack0610/.dotfiles-private --pr-ref kblack0610/.dotfiles-private#8";
    let asked = format!("protected-gate {them} --base main --remote overlay --item hc-x");
    assert_eq!(s.count(&asked), 1, "{:?}", s.log());
    assert_eq!(
        s.count(&format!("pr-head-checks {them} -- {head}")),
        1,
        "{:?}",
        s.log()
    );
}

#[test]
fn a_fact_checked_both_ways_whose_private_pr_waits_on_the_humans_yes_to_a_protected_file_is_refused_naming_the_ask(
) {
    // ar-12342: public #7484 merged on this pass while dotfiles-private#801 waited on the human's yes to factory.json.
    let mut f = Fx::new("ov-both-protected");
    both_ways(&f);
    let s = script();
    s.on(
        "protected-gate",
        3,
        "#8 changes .config/agentctl/factory/factory.json, which only the human may approve: ask Ab12Cd is waiting on them. Nothing merged; re-run once they answer\n",
        "",
    );
    let why = f.refused();
    assert!(
        why.contains("#42 and kblack0610/.dotfiles-private#8 each need the other"),
        "{why}"
    );
    assert!(why.contains("ask Ab12Cd is waiting on them"), "{why}");
    assert_eq!(s.count("pr-head-checks"), 0);
    assert!(f.clones_gone());
}

#[test]
fn a_fact_checked_both_ways_whose_private_pr_has_a_red_check_of_its_own_is_refused_naming_it() {
    let mut f = Fx::new("ov-both-red");
    both_ways(&f);
    let s = script();
    s.ok("protected-gate", "protected: no protected file changed\n");
    let red = statuses(&[
        ("queue doc / queue doc (pull_request)", "FAILURE"),
        ("tests / uncovered (pull_request)", "FAILURE"),
    ]);
    s.ok("pr-head-checks", &red);
    let why = f.refused();
    assert!(
        why.contains("it cannot now: its checks are red: tests / uncovered (pull_request);"),
        "{why}"
    );
    assert!(!why.contains("queue doc / queue doc"), "{why}");
}

#[test]
fn a_fact_checked_both_ways_whose_private_pr_is_behind_private_main_is_refused_before_its_checks_are_read(
) {
    // ar-13057: public #7589 landed on dotfiles-private#877's checks from a head seven hours behind private main.
    let mut f = Fx::new("ov-both-behind");
    both_ways(&f);
    f.private_main_has("other", "x\n");
    let s = script();
    private_ready(&s);
    let why = f.refused();
    assert!(why.contains("it cannot now: its head "), "{why}");
    assert!(why.contains("does not hold private main"), "{why}");
    assert_eq!(s.count("pr-head-checks"), 0, "{:?}", s.log());
}

#[test]
fn a_head_behind_main_is_checked_merged_with_main_so_a_row_private_main_dropped_with_it_gives_no_land_first_advice(
) {
    // ar-11510: #6823 and dotfiles-private#670. The head drops id a and its private PR row a, while public main and
    // private main both dropped o after the head was cut. Read at the merge base, o was red on both sides and hid that #8
    // needs the head.
    let mut f = Fx::new("ov-behind");
    f.private_pr(8);
    let (public, private) = (f.public.clone(), f.private.clone());
    g(&public, &["checkout", "-q", "main"]);
    put(&format!("{public}/code.ids"), "a\nc\nd\ne\no\n");
    put(&format!("{public}/both"), "");
    g(&public, &["add", "-A"]);
    g(&public, &["commit", "-qm", "names o, both ways"]);
    g(&public, &["push", "-q", "origin", "main"]);
    g(&public, &["checkout", "-qB", "pr-42"]);
    put(&format!("{public}/code.ids"), "c\nd\ne\no\n");
    g(&public, &["commit", "-qam", "drops a"]);
    g(&public, &["checkout", "-q", "main"]);
    put(&format!("{public}/code.ids"), "a\nc\nd\ne\n");
    g(&public, &["commit", "-qam", "drops o"]);
    g(&public, &["push", "-q", "origin", "main"]);
    g(&public, &["checkout", "-q", "pr-42"]);
    g(&public, &["fetch", "-q", "origin"]);
    f.private_main("a\nc\nd\ne\no\n");
    f.private_main("a\nc\nd\ne\n");
    g(&private, &["checkout", "-qb", "drop-a"]);
    put(&format!("{private}/rows"), "c\nd\ne\n");
    g(&private, &["commit", "-qam", "drops a"]);
    g(&private, &["push", "-q", "origin", "HEAD:refs/pull/8/head"]);
    g(&private, &["checkout", "-q", "main"]);
    let main = g(&public, &["rev-parse", "origin/main"]);
    let s = script();
    private_ready(&s);
    let said = f.passed();
    let behind = format!(
        "overlay: #42 is behind origin/main, so the gate checks it merged with {}",
        short(&main)
    );
    assert!(said.contains(&behind), "{said}");
    assert!(said.contains("each need the other"), "{said}");
    assert!(!said.contains("land it first"), "{said}");
}

#[test]
fn a_pr_in_any_other_repo_runs_nothing() {
    let mut f = Fx::new("ov-other");
    std::fs::remove_dir_all(&f.private).unwrap();
    f.c.pr_ref = "Kblack0610/other#42".into();
    let (got, said) = f.land();
    assert_eq!(got, Ok(()));
    assert!(said.is_empty(), "{said:?}");
    assert!(!f.root().exists());
}

/// The private checkout's origin cannot be reached, as the private forge's 403 from 2026-12-12 to 12-14 (ar-9726).
fn forge_down(f: &Fx) {
    g(
        &f.private,
        &["remote", "set-url", "origin", &f.at("unreachable.git")],
    );
}

#[test]
fn the_private_forge_unreachable_the_gate_reads_the_cached_origin_main_not_the_local_main_and_the_head_lands(
) {
    let mut f = Fx::new("ov-down-cached");
    f.private_main("a\nb\n");
    let cached = g(&f.private, &["rev-parse", "origin/main"]);
    g(&f.private, &["reset", "-q", "--hard", "HEAD~1"]);
    forge_down(&f);
    let said = f.passed();
    assert!(said.contains("fetching private main failed ("), "{said}");
    let reads = format!(
        "so the gate reads the cached origin/main {}, committed 20",
        short(&cached)
    );
    assert!(said.contains(&reads), "{said}");
    let pass = format!(
        "the queue doc suites pass with #42 against private main {}",
        short(&cached)
    );
    assert!(said.contains(&pass), "{said}");
}

#[test]
fn the_private_forge_unreachable_a_head_red_against_the_cached_main_is_still_refused() {
    let mut f = Fx::new("ov-down-red");
    forge_down(&f);
    let (got, said) = f.land();
    let Err(Stop::Die(why)) = got else {
        panic!("not a refusal: {got:?}")
    };
    assert!(why.contains(RED), "{why}");
    assert!(
        said.join("\n")
            .contains("so the gate reads the cached origin/main"),
        "{said:?}"
    );
}

#[test]
fn the_private_forge_unreachable_and_no_cached_origin_main_refuses_nothing_touched() {
    let mut f = Fx::new("ov-down-no-cache");
    forge_down(&f);
    g(
        &f.private,
        &["update-ref", "-d", "refs/remotes/origin/main"],
    );
    let why = f.refused();
    assert!(
        why.contains("has no cached origin/main, nothing touched"),
        "{why}"
    );
    assert!(f.clones_gone());
}

#[test]
fn a_private_fetch_that_hangs_is_cut_at_the_fetch_guard_and_falls_back_to_the_cached_main() {
    let mut f = Fx::new("ov-fetch-hangs");
    f.private_main("a\nb\n");
    g(
        &f.private,
        &[
            "config",
            "remote.origin.uploadpack",
            "sleep 5; git-upload-pack",
        ],
    );
    f.tweak = |conf| conf.fetch_timeout = "1".into();
    let said = f.passed();
    assert!(
        said.contains("fetching private main failed (timed out after 1s)"),
        "{said}"
    );
}

/// Private main gets row b, and the head adds a fleet crate, the checkout's .local/bin/agent-core link into its workspace
/// target/release, and a suite that runs that link, as the settings callers do since P170 (ar-10754).
pub(super) fn core_head(f: &Fx) {
    f.private_main("a\nb\n");
    let public = &f.public;
    put(
        &format!("{public}/.local/src/fleet/Cargo.toml"),
        "[package]\n",
    );
    std::fs::create_dir_all(format!("{public}/.local/bin")).unwrap();
    std::os::unix::fs::symlink(
        "../src/target/release/agent-core",
        format!("{public}/.local/bin/agent-core"),
    )
    .unwrap();
    put(
        &format!("{public}/{WORKFLOW}"),
        "jobs:\n  run: bats public/tests/unit/ids.bats public/tests/unit/core.bats\n",
    );
    put(
        &format!("{public}/tests/unit/core.bats"),
        r#"top=$(dirname "$0")/../..
echo 1..1
core=$top/.local/src/target/release/agent-core
if [ ! -L "$core" ] && [ "$("$top/.local/bin/agent-core" settings get x)" = "core settings get x" ]; then echo "ok 1 a copy runs"; else echo "not ok 1 a copy runs"; fi
"#,
    );
    g(public, &["add", "-A"]);
    g(public, &["commit", "-qm", "the suite runs agent-core"]);
}

/// No tests.yml run on any sha: GitHub's empty list.
fn no_ci(s: &Script) {
    s.ok("actions/workflows/tests.yml", "");
}

/// The gate's refusal for REV, whose agent-core no CI build fits for WHY: it names the remedy and built nothing.
fn no_build(rev: &str, why: &str) -> String {
    format!("overlay: agent-core at {} has no CI build of the same inputs ({why}), and the gate builds none here, nothing touched: re-run agent-land once tests.yml has built the head and, for a head behind origin/main, its tip", short(rev))
}

#[test]
fn a_head_whose_suite_runs_agent_core_with_no_ci_build_of_it_is_refused_naming_the_remedy_and_builds_nothing(
) {
    // ar-12458: the gate ran cargo on the landing host when CI had no build that fit.
    let mut f = Fx::new("ov-core");
    core_head(&f);
    let s = script();
    no_ci(&s);
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let (got, said) = f.land();
    let why = format!(
        "no tests.yml run on {}, the base tip or the PR's head kept a fleet-bin artifact",
        short(&head)
    );
    assert_eq!(got, Err(Stop::Die(no_build(&head, &why))));
    assert!(!said.join("\n").contains("suites pass"));
    assert!(!said.join("\n").contains("builds here"));
}

#[test]
fn a_head_with_no_run_of_its_own_takes_an_earlier_green_main_build_of_the_same_inputs_and_lands() {
    // ar-13170: main moved faster than tests.yml, so each tip's run was cancelled and nothing fit.
    let mut f = Fx::new("ov-main-run");
    core_head(&f);
    let s = script();
    let fleet = g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]);
    s.ok("runs?status=success&per_page=40", "33");
    s.ok("runs/33/artifacts", "5");
    s.effect("run download 33 ", move |args| {
        artifact(args.last().unwrap(), &fleet);
    });
    s.ok("actions/workflows/tests.yml", "");
    let said = f.passed();
    assert!(
        said.contains("is tests.yml run 33's build of the same inputs, so it builds nothing here"),
        "{said}"
    );
    assert_eq!(s.count("dispatches"), 0);
}

#[test]
fn an_earlier_main_build_of_other_inputs_fits_nothing_and_the_head_is_still_refused() {
    let mut f = Fx::new("ov-main-run-other");
    core_head(&f);
    let s = script();
    s.ok("runs?status=success&per_page=40", "33");
    s.ok("runs/33/artifacts", "5");
    s.effect("run download 33 ", |args| {
        artifact(
            args.last().unwrap(),
            "0000000000000000000000000000000000000000",
        );
    });
    s.ok("actions/workflows/tests.yml", "");
    let why = f.refused();
    assert!(why.contains("run 33:"), "{why}");
}

/// A head whose suite runs agent-core (`core_head`), behind main by one commit, with no CI build of any tree.
fn core_head_behind(f: &Fx) -> Script {
    core_head(f);
    let public = &f.public;
    g(public, &["checkout", "-q", "main"]);
    put(&format!("{public}/later"), "x\n");
    g(public, &["add", "-A"]);
    g(public, &["commit", "-qm", "main moves on"]);
    g(public, &["push", "-q", "origin", "main"]);
    g(public, &["checkout", "-q", "pr-42"]);
    g(public, &["fetch", "-q", "origin"]);
    let s = script();
    no_ci(&s);
    s
}

#[test]
fn a_queued_head_behind_main_is_not_checked_again_and_an_unqueued_one_still_is() {
    // ar-12802: #7884 waited in main's merge queue, and a re-run refused it at this gate, though the run that enqueued it
    // had gated that head and the queue's branch lock refuses any push to it.
    let mut f = Fx::new("ov-queued");
    let _s = core_head_behind(&f);
    f.tweak = |c| c.queued = Box::new(|_| Ok(true));
    let said = f.passed();
    assert_eq!(said, "overlay: #42 is in the merge queue, which a run gated at this head and which builds it merged with origin/main itself, so it is not checked again");
    assert!(!f.root().exists());
    f.tweak = |_| {};
    let why = f.refused();
    assert!(why.contains("has no CI build of the same inputs"), "{why}");
}

#[test]
fn a_queue_read_that_fails_runs_the_gate() {
    let mut f = Fx::new("ov-queue-read");
    let _s = core_head_behind(&f);
    f.tweak = |c| c.queued = Box::new(|_| Err("HTTP 502".into()));
    let (got, said) = f.land();
    assert!(
        matches!(got, Err(Stop::Die(ref why)) if why.contains("has no CI build of the same inputs")),
        "{got:?}"
    );
    assert_eq!(
        said[0],
        "overlay: whether #42 is in the merge queue could not be read (HTTP 502), so the gate runs"
    );
}

#[test]
fn a_github_read_that_fails_is_said_as_the_failed_read_never_as_a_run_ci_did_not_make() {
    // ar-12458 review: a 502 read as "no tests.yml run" blamed CI for an outage.
    let mut f = Fx::new("ov-ci-502");
    core_head(&f);
    let s = script();
    s.on("actions/workflows/tests.yml", 1, "", "HTTP 502");
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let why = f.refused();
    assert!(
        why.contains(&format!(
            "reading the tests.yml runs on {}: HTTP 502",
            short(&head)
        )),
        "{why}"
    );
    assert!(why.contains("nothing touched: re-run agent-land"), "{why}");
}

/// gh finds tests.yml run 11 on the head, whose fleet-bin artifact holds an agent-core and the git ids of the inputs it
/// was built from: the head's fleet crate (or FLEET when given) and fleet-bin.sh, which the sandbox lacks.
fn ci_build(f: &Fx, s: &Script, fleet: Option<&str>) {
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let fleet = fleet.map_or_else(
        || g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]),
        str::to_string,
    );
    ci_run_on(s, &head, "11", fleet);
    s.ok("actions/workflows/tests.yml", "");
}

/// tests.yml run ID on SHA kept a fleet-bin artifact built from FLEET, the git id of `.local/src/fleet`.
fn ci_run_on(s: &Script, sha: &str, id: &str, fleet: String) {
    s.ok(&format!("runs?head_sha={sha}"), id);
    s.ok(&format!("runs/{id}/artifacts"), "5");
    s.effect(&format!("run download {id} "), move |args| {
        artifact(args.last().unwrap(), &fleet);
    });
}

/// A fleet-bin artifact in D: an agent-core and the git ids it was built from, FLEET for `.local/src/fleet`.
fn artifact(d: &str, fleet: &str) {
    exe(&format!("{d}/agent-core"), "#!/bin/sh\necho core \"$@\"\n");
    let ids = format!(
        "{}\n.github/actions/fleet-bin/fleet-bin.sh missing\n.local/src/fleet {fleet}\n",
        std::env::consts::ARCH
    );
    put(&format!("{d}/fleet-bin.ids"), &ids);
}

#[test]
fn a_head_whose_ci_run_built_agent_core_from_its_inputs_takes_that_build_builds_nothing_here_and_lands(
) {
    // ar-11875
    let mut f = Fx::new("ov-ci");
    core_head(&f);
    let s = script();
    ci_build(&f, &s, None);
    let said = f.passed();
    assert!(
        said.contains("is tests.yml run 11's build of the same inputs, so it builds nothing here"),
        "{said}"
    );
    assert!(
        said.contains("the queue doc suites pass with #42"),
        "{said}"
    );
    assert_eq!(s.count("run download 11 -R o/r -n fleet-bin -D "), 1);
}

#[test]
fn the_fleet_bin_download_stages_its_zip_in_a_per_run_cache_dir_that_is_gone_once_the_gate_ends() {
    // ar-13054: gh left gh-artifact.*.zip in the tmpfs /tmp, 6.6G of them, and #8020 failed with ENOSPC
    let mut f = Fx::new("ov-ci-tmp");
    core_head(&f);
    let s = script();
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let fleet = g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]);
    s.ok(&format!("runs?head_sha={head}"), "11");
    s.ok("runs/11/artifacts", "5");
    s.ok("actions/workflows/tests.yml", "");
    let root = f.root();
    let staged = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&staged);
    s.effect("run download 11 ", move |args| {
        let d = args.last().unwrap();
        let tmp = Path::new(d).parent().unwrap().join("tmp.11");
        assert!(tmp.is_dir(), "no per-run tmp dir {} for gh", tmp.display());
        assert!(
            tmp.starts_with(&root),
            "{} is not under the cache {}",
            tmp.display(),
            root.display()
        );
        let zip = tmp.join("gh-artifact.123.zip");
        put(&zip.display().to_string(), "zip");
        *seen.borrow_mut() = Some(zip);
        artifact(d, &fleet);
    });
    f.passed();
    let zip = staged.borrow().clone().expect("the download ran");
    assert!(!zip.exists(), "{} outlived the gate", zip.display());
    assert!(f.clones_gone());
}

#[test]
fn the_download_command_sets_gh_s_tmpdir_to_the_dir_given() {
    let cmd = gh_cmd(
        Some(Path::new("/c/agent-land/overlay.9/tmp.11")),
        &["run", "download", "11"],
    );
    let env: Vec<_> = cmd.get_envs().collect();
    assert_eq!(
        env,
        [(
            std::ffi::OsStr::new("TMPDIR"),
            Some(std::ffi::OsStr::new("/c/agent-land/overlay.9/tmp.11"))
        )]
    );
    assert_eq!(gh_cmd(None, &["api", "x"]).get_envs().count(), 0);
}

#[test]
fn a_ci_build_of_other_inputs_is_never_taken_the_gate_refuses_saying_why() {
    // ar-11875, ar-12458
    let mut f = Fx::new("ov-ci-other");
    core_head(&f);
    let s = script();
    let zeros = "0".repeat(40);
    ci_build(&f, &s, Some(&zeros));
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let fleet = g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]);
    let (got, _) = f.land();
    let why = format!("run 11: .local/src/fleet is {fleet} here, CI built {zeros}");
    assert_eq!(got, Err(Stop::Die(no_build(&head, &why))));
}

#[test]
fn a_head_behind_main_lands_the_base_tips_ci_build_when_its_inputs_are_the_merged_trees_and_builds_nothing(
) {
    // ar-12467: #7631, #7639 and #7644 built the merged tree here under the rust-builds hold, since it has no run of
    // its own and the head's run built the head with an older base.
    let mut f = Fx::new("ov-ci-merged");
    core_head(&f);
    let public = f.public.clone();
    let base = main_takes(
        &f,
        &[
            (".local/src/fleet/Cargo.toml", "[package]\n"),
            ("other", "main moves\n"),
        ],
    );
    let head = g(&public, &["rev-parse", "HEAD"]);
    let fleet = g(&public, &["rev-parse", "origin/main:.local/src/fleet"]);
    let s = script();
    ci_run_on(&s, &base, "12", fleet);
    ci_run_on(&s, &head, "11", "0".repeat(40));
    s.ok("actions/workflows/tests.yml", "");
    let said = f.passed();
    assert!(said.contains("is behind origin/main"), "{said}");
    assert_eq!(
        said.matches("is tests.yml run 12's build of the same inputs, so it builds nothing here")
            .count(),
        2,
        "{said}"
    );
    assert!(!said.contains("builds here"), "{said}");
    assert_eq!(s.count("run download 11 "), 0);
}

/// The head adds `.local/src/fleet/head.rs` and main, moved on since, adds `main.rs` beside it, so the fleet tree of
/// the tree that lands is neither side's (#7854 against a main that kept touching fleet, ar-12798). It returns the base
/// tip, the head and the fleet ids of the base tip and the head.
/// Public main, pushed from the PR's clone, takes each FILE with its body, as landings ahead of the PR do, and the clone
/// is back on the PR with origin/main fetched. It returns the new base tip.
fn main_takes(f: &Fx, files: &[(&str, &str)]) -> String {
    let public = &f.public;
    g(public, &["checkout", "-q", "main"]);
    for (file, body) in files {
        put(&format!("{public}/{file}"), body);
    }
    g(public, &["add", "-A"]);
    g(public, &["commit", "-qm", "main moves"]);
    g(public, &["push", "-q", "origin", "main"]);
    g(public, &["checkout", "-q", "pr-42"]);
    g(public, &["fetch", "-q", "origin"]);
    g(public, &["rev-parse", "origin/main"])
}

fn both_touch_fleet(f: &Fx) -> (String, String, String, String) {
    core_head(f);
    let public = f.public.clone();
    f.head_has(".local/src/fleet/head.rs", "head\n");
    let base = main_takes(
        f,
        &[
            (".local/src/fleet/Cargo.toml", "[package]\n"),
            (".local/src/fleet/main.rs", "main\n"),
        ],
    );
    let head = g(&public, &["rev-parse", "HEAD"]);
    let ids = |rev: &str| g(&public, &["rev-parse", &format!("{rev}:.local/src/fleet")]);
    (ids(&base), ids(&head), base, head)
}

#[test]
fn a_head_behind_a_main_that_moved_fleet_again_lands_on_the_heads_run_when_the_base_tips_own_build_fits(
) {
    // ar-12798: #7854 failed 3 runs, each merge-up stale again by the time CI built it.
    let mut f = Fx::new("ov-ci-stale");
    let (base_fleet, head_fleet, base, head) = both_touch_fleet(&f);
    let s = script();
    ci_run_on(&s, &base, "12", base_fleet);
    ci_run_on(&s, &head, "11", head_fleet);
    s.ok("actions/workflows/tests.yml", "");
    let said = f.passed();
    assert!(said.contains("is behind origin/main"), "{said}");
    assert!(
        said.contains("is tests.yml run 12's build of the same inputs"),
        "{said}"
    );
    assert!(
        said.contains(&format!("and at the base tip {} is the head's tests.yml run 11, built before main's newest commits", short(&base))),
        "{said}"
    );
    assert!(
        said.contains("the queue doc suites pass with #42"),
        "{said}"
    );
    assert_eq!(s.count("run download 11 "), 1);
}

#[test]
fn a_head_behind_main_whose_base_tip_has_no_build_of_its_own_is_still_refused() {
    // ar-12798: the head's run stands in only for main's commits that a fitting build of the base tip covers. Main moves
    // without the fleet crate, so the base tip needs no build and none fit it; the head's run fetches but built other
    // inputs.
    let mut f = Fx::new("ov-ci-stale-nobase");
    core_head(&f);
    main_takes(&f, &[("other", "main moves\n")]);
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let s = script();
    ci_run_on(&s, &head, "11", "0".repeat(40));
    s.ok("actions/workflows/tests.yml", "");
    let why = f.refused();
    assert!(
        why.contains("has no CI build of the same inputs (run 11: .local/src/fleet is"),
        "{why}"
    );
    assert!(!why.contains("the head's tests.yml run"), "{why}");
    assert_eq!(s.count("run download 11 "), 1);
}

/// The runs API's answer for a base tip's tests.yml runs, newest first: (id, event, status, conclusion, "" for null).
fn tip_runs(runs: &[(u64, &str, &str, &str)]) -> String {
    let runs: Vec<String> = runs
        .iter()
        .map(|(id, event, status, conclusion)| {
            let conclusion = if conclusion.is_empty() {
                "null".to_string()
            } else {
                format!("\"{conclusion}\"")
            };
            format!(
                r#"{{"id":{id},"event":"{event}","status":"{status}","conclusion":{conclusion}}}"#
            )
        })
        .collect();
    format!(
        r#"{{"total_count":{},"workflow_runs":[{}]}}"#,
        runs.len(),
        runs.join(",")
    )
}

#[test]
fn a_main_tip_with_no_build_of_its_own_gets_tests_yml_started_on_main_or_its_running_build_named() {
    // ar-12958: main's tip merged around the queue had no tests.yml run when main-fronts.yml found its fronts cached, and
    // the gate refused #7809 three times asking for a merge queue build that nothing starts. Once that run is green it
    // fits the tip, and the head behind lands on it (`a_head_behind_main_lands_the_base_tips_ci_build_...`).
    let pr = (7, "pull_request", "completed", "success");
    let started = "the gate started tests.yml on main (workflow_dispatch), which builds its tip {t}: re-run agent-land once it is green (`gh run list -R o/r -w tests.yml -b main`)";
    for (runs, remedy) in [
        (vec![], started),
        // A pull request's run built a merge with main, never the tip, so it is skipped.
        (vec![pr], started),
        // A schedule run building the tip is named past the newer pull request's, and none is started.
        (vec![pr, (31, "schedule", "in_progress", "")], "tests.yml run 31 on main is building its tip {t} (in_progress): re-run agent-land once it is green"),
        // A green run whose fleet-bin fits nothing is named with a rerun, never a second dispatch on each re-run.
        (vec![(31, "workflow_dispatch", "completed", "success")], "tests.yml run 31 on main built its tip {t} green but left no fleet-bin that fits: `gh run rerun 31 -R o/r`, then re-run agent-land once it is green"),
    ] {
        let answer = tip_runs(&runs);
        let mut f = Fx::new("ov-main-nobuild");
        core_head(&f);
        let base = main_takes(
            &f,
            &[
                (".local/src/fleet/Cargo.toml", "[package]\n"),
                ("other", "main moves\n"),
            ],
        );
        let s = script();
        s.ok("runs?branch=", &answer).ok("runs/31/artifacts", "");
        s.ok("tests.yml/dispatches", "");
        no_ci(&s);
        let t = short(&base);
        let want = format!(
            "overlay: agent-core at {t} has no CI build of the same inputs (no tests.yml run on {t}, the base tip or the PR's head kept a fleet-bin artifact), and the gate builds none here, nothing touched: {}",
            remedy.replace("{t}", t)
        );
        assert_eq!(f.refused(), want);
        // The landing waits on a run that builds the tip, and on no run that ended.
        let waits = remedy == started || remedy.contains("is building");
        assert_eq!(f.building, waits.then(|| base.clone()));
        assert_eq!(
            s.count("api -X POST repos/o/r/actions/workflows/tests.yml/dispatches -f ref=main"),
            usize::from(remedy == started)
        );
        assert!(f.clones_gone());
    }
}

/// The PR goes onto port/x, a port branch that holds the fleet crate and the suite that runs agent-core (`core_head`),
/// and the head is one commit on from its tip, which it returns. The first rule added answers, so a test adds the
/// branch's run read before the tip's runs (`port_runs`).
fn onto_port(f: &mut Fx) -> String {
    core_head(f);
    g(&f.public, &["push", "-q", "origin", "HEAD:port/x"]);
    let tip = g(&f.public, &["rev-parse", "HEAD"]);
    f.head_has("other", "the head moves\n");
    f.c.base = "port/x".into();
    tip
}

/// The port tip's only tests.yml run with a fleet-bin is 21, its own PR's, which built it merged with main (#7745);
/// the head has none, and a workflow_dispatch the gate starts is answered.
fn port_runs(s: &Script, tip: &str) {
    ci_run_on(s, tip, "21", "0".repeat(40));
    s.ok("tests.yml/dispatches", "");
    s.ok("actions/workflows/tests.yml", "");
}

/// The refusal for the port tip TIP, which run 21 does not fit, naming REMEDY.
fn port_refusal(f: &Fx, tip: &str, remedy: &str) -> String {
    let fleet = g(
        &f.public,
        &["rev-parse", &format!("{tip}:.local/src/fleet")],
    );
    format!(
        "overlay: agent-core at {t} has no CI build of the same inputs (run 21: .local/src/fleet is {fleet} here, CI built {z}), and the gate builds none here, nothing touched: {remedy}",
        t = short(tip),
        z = "0".repeat(40)
    )
}

#[test]
fn a_pr_onto_a_port_branch_whose_tip_has_only_its_own_prs_run_starts_tests_yml_on_it_and_names_that_run(
) {
    // ar-12663: tests.yml has no push trigger, so port/dispatch-switch's tip had only its PR's run, merged with main,
    // and every PR onto it was refused with no remedy that could work.
    let mut f = Fx::new("ov-port");
    let tip = onto_port(&mut f);
    let s = script();
    s.ok("runs?branch=", &tip_runs(&[]));
    port_runs(&s, &tip);
    let remedy = format!("the gate started tests.yml on port/x (workflow_dispatch), which builds its tip {}: re-run agent-land once it is green (`gh run list -R o/r -w tests.yml -b port/x`)", short(&tip));
    assert_eq!(f.refused(), port_refusal(&f, &tip, &remedy));
    assert_eq!(
        s.count("api -X POST repos/o/r/actions/workflows/tests.yml/dispatches -f ref=port/x"),
        1
    );
    assert!(f.clones_gone());
}

#[test]
fn a_port_tip_whose_dispatched_run_is_building_or_failed_is_named_and_none_is_started_again() {
    for (run, remedy) in [
        ((31, "workflow_dispatch", "in_progress", ""), "tests.yml run 31 on port/x is building its tip {t} (in_progress): re-run agent-land once it is green"),
        ((31, "workflow_dispatch", "completed", "failure"), "tests.yml run 31 on port/x built its tip {t} and ended failure: fix it or `gh run rerun 31 -R o/r`, then re-run agent-land once it is green"),
    ] {
        let mut f = Fx::new("ov-port-run");
        let tip = onto_port(&mut f);
        let s = script();
        s.ok("runs?branch=", &tip_runs(&[run]))
            .ok("runs/31/artifacts", "");
        port_runs(&s, &tip);
        let remedy = remedy.replace("{t}", short(&tip));
        assert_eq!(f.refused(), port_refusal(&f, &tip, &remedy));
        assert_eq!(s.count("tests.yml/dispatches"), 0);
    }
}

#[test]
fn a_pr_onto_a_port_branch_lands_on_the_dispatched_build_of_its_tip_and_builds_nothing() {
    // ar-12663: once the run the gate started is green, its build fits the tip and the head that changes no input.
    let mut f = Fx::new("ov-port-built");
    let tip = onto_port(&mut f);
    let s = script();
    let fleet = g(
        &f.public,
        &["rev-parse", &format!("{tip}:.local/src/fleet")],
    );
    ci_run_on(&s, &tip, "22", fleet);
    s.ok("actions/workflows/tests.yml", "");
    let said = f.passed();
    assert_eq!(
        said.matches("is tests.yml run 22's build of the same inputs, so it builds nothing here")
            .count(),
        2,
        "{said}"
    );
    assert_eq!(s.count("dispatches"), 0);
}

#[test]
fn a_private_row_that_lands_while_the_gate_fetches_agent_core_counts_private_main_is_read_after_it()
{
    // ar-11171: the cores are read before private main, so a row that lands meanwhile counts.
    let mut f = Fx::new("ov-row-lands");
    core_head(&f);
    f.private_main("a\n");
    g(&f.private, &["checkout", "-q", "--detach"]);
    put(&format!("{}/rows", f.private), "a\nb\n");
    g(&f.private, &["commit", "-qam", "row b lands"]);
    let landed = g(&f.private, &["rev-parse", "HEAD"]);
    let s = script();
    let (head, fleet) = (
        g(&f.public, &["rev-parse", "HEAD"]),
        g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]),
    );
    s.ok(&format!("runs?head_sha={head}"), "11");
    s.ok("runs/11/artifacts", "5");
    let (private, push) = (f.private.clone(), format!("{landed}:refs/heads/main"));
    s.effect("run download 11 ", move |args| {
        artifact(args.last().unwrap(), &fleet);
        g(&private, &["push", "-q", "origin", &push]);
    });
    s.ok("actions/workflows/tests.yml", "");
    let said = f.passed();
    let pass = format!(
        "the queue doc suites pass with #42 against private main {}",
        short(&landed)
    );
    assert!(said.contains(&pass), "{said}");
}

#[test]
fn another_fetch_in_the_private_checkout_after_the_gates_own_leaves_the_gate_reading_the_heads_it_fetched(
) {
    // ar-11558: a fetch in the shared private checkout by another landing (dotfiles-autopull, wt) rewrites its FETCH_HEAD
    // between the gate's fetch and its read. The script replays that interleave with no timing: right after each
    // gate fetch there, it fetches the other ref, main after the PR head and the PR head after main. Read from FETCH_HEAD,
    // private main reads as #7's head and the red head passes, or #7's head reads as main and it is "still red with #7
    // applied".
    let mut f = Fx::new("ov-interleave");
    f.private_pr(7);
    let private = f.private.clone();
    // Every other call runs for real, as in the cases that hold no script.
    let s = Script::new();
    s.real("");
    let then = |after: &'static str| {
        let private = private.clone();
        move |args: &[String]| {
            // The gate's own fetch, `timeout SECS git -C DIR fetch ...`, then the other landing's.
            let own = fleet_base::status(std::process::Command::new("timeout").args(args));
            assert!(
                own.is_ok_and(|st| st.success()),
                "the gate's fetch: {args:?}"
            );
            g(&private, &["fetch", "-q", "origin", after]);
        }
    };
    s.effect("fetch -q origin +refs/pull/7/head:", then("main"))
        .effect("fetch -q origin +main:", then("refs/pull/7/head"));
    let why = f.refused();
    assert!(!why.contains("still red with"), "{why}");
    assert!(
        why.contains("until kblack0610/.dotfiles-private#7 lands"),
        "{why}"
    );
    // The gate's own ref was read and dropped.
    assert_eq!(g(&f.private, &["for-each-ref", "refs/agent-land"]), "");
}
