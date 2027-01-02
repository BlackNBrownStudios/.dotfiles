//! The gates that read the PR's diff against its base, and the merge method the head's history needs.

use std::process::{Command, Stdio};

use super::ctx::{cut, git, git_for, git_ok, piped, run, text, word, Ctx};
use super::pair_cut::Pair;
use super::{fail, item, Gate};
use crate::land::body;
use crate::land::plumb::lastline;
use crate::land::pr::gh_text;
use agent_core::settings::Settings;
use agent_core::sheet_rows;
use fleet_base::call::strs;
use fleet_base::json::{self, Value};

/// shape-grow (its header holds the rules: no function or file over its cap grows, no copy is added). A repo whose CI
/// runs it (a GitHub or Forgejo workflow at HEAD names it; dotfiles: lint, under gate; home-config: copies) gets its
/// verdict from the checks the landing waits for, so it does not run here; elsewhere, and under --outage, it runs here,
/// from the merge-base, so what the base changed since never reads as this PR's. Both accept a body line "Dup: <row id>
/// <name>..." as covering the copies it lists (a grown function or file has no escape since ar-6688 P11), and only
/// this gate reads the boards: body::escapes holds the row rules.
// gate: al-shape-gate
pub fn shape(c: &Ctx) -> Gate {
    let onto = c.onto();
    let notes = sheet_rows::notes_dir();
    body::escapes(&c.body, &notes).or_else(|e| fail("shape", e))?;
    let named = [
        "grep",
        "-qF",
        "shape-grow",
        "HEAD",
        "--",
        ".github/workflows",
        ".forgejo/workflows",
    ];
    if !c.outage && git_ok(&named) {
        println!("shape: CI runs shape-grow, so the checks carry its verdict");
        return Ok(());
    }
    let mb = git_for("shape", &["merge-base", "HEAD", &onto])?;
    let bin = crate::var_or("SHAPE_GROW", &format!("{}/shape-grow", c.land_bin));
    let mut cmd = Command::new(bin);
    let (rc, out, err) = piped(
        cmd.args(["--body", "-", &mb, "HEAD"]),
        &format!("{}\n", c.body),
    );
    let out = format!("{out}\n{err}");
    let list = shape_list(&out);
    match rc {
        0 if list.is_empty() => println!("shape: clean"),
        0 => println!("shape: clean, covered: {list}"),
        1 => {
            let fix = out.lines().find(|l| l.starts_with("shape-grow: fix"));
            let fix = fix.unwrap_or("").trim_start_matches("shape-grow: ");
            // gate: al-shape-gate
            return fail("shape", format!("{list}. {fix}"));
        }
        _ => {
            return fail(
                "shape",
                format!("shape-grow {mb} HEAD: {}", lastline(out.trim_end())),
            )
        }
    }
    Ok(())
}

/// shape-grow's findings on one line, less its own notes.
fn shape_list(out: &str) -> String {
    let own = |l: &&str| !l.is_empty() && !l.starts_with("shape-grow: ");
    out.lines().filter(own).collect::<Vec<_>>().join("; ")
}

/// The body's one "Removed:" line names in backticks what the change deleted, each name on a line or file the diff from
/// the merge-base deletes, or says "Removed: none, <why>"; with none, a diff that adds a code file needs a "Cleanup:" line,
/// whose row is none this landing closes (Subtract First, the global CLAUDE.md; body::removed holds the
/// rules and their why). Only review held it before, and ports landed the new code beside the old (fleet-dispatch's
/// dispatch PRs, 2026-12-20).
// gate: al-subtract-gate
pub fn subtract(c: &Ctx) -> Gate {
    let (closes, notes) = (item::closing_rows(c).join(" "), sheet_rows::notes_dir());
    let gone =
        body::removed(&c.body, &c.onto(), &closes, &notes).or_else(|e| fail("subtract", e))?;
    println!("subtract: {gone}");
    Ok(())
}

/// Each "After deploy:" line of the body is one shell command (body::deploy_cmds holds the rule and its why), so
/// deploy_steps files it as a deploy-step job: a prose line went in as a session item that took a slot (ar-12004).
/// And each dated `at:` hold is still ahead (body::past_holds): a past one holds nothing, so its step would run at the
/// merge, before what it waits on (ar-11811).
// gate: al-deploy-cmd-gate
pub fn deploy_cmd(c: &Ctx) -> Gate {
    // gate: al-deploy-cmd-gate
    let n = body::deploy_cmds(&c.body).or_else(|e| fail("deploy-cmd", e))?;
    if n == 0 {
        return Ok(());
    }
    let watch =
        crate::triage_files::setting("TRIAGE_ALERT_WATCH", &crate::triage_files::process_env)
            .unwrap_or_default();
    let agg = body::alert_watch_steps(&c.body, &watch);
    if !agg.is_empty() {
        // gate: al-deploy-cmd-gate
        return fail(
            "deploy-cmd",
            format!(
                "\"After deploy: {}\" reads {watch}, the aggregate alert watch, which trips while any fleet=fix alert fires, so the step fails on any other alert's red and proves nothing about this change. A red alert item is proven on its own cause (agent-land sets its proves_at, triage reads that cause); a change to the watch's probe is proven by a step that runs the probe and tests its own output. Drop the line, then edit the PR body (gh pr edit <N> --body-file <file>; no new commit) and re-run agent-land",
                agg.join("\"; \"After deploy: ")
            ),
        );
    }
    human_keys(&c.body, fleet_base::checkout::settings)?;
    let past = body::past_holds(&c.body, fleet_base::clock::now());
    if !past.is_empty() {
        // gate: al-deploy-cmd-gate
        return fail(
            "deploy-cmd",
            format!(
                "an After deploy: hold is already past, so its step would run at the merge: {}. Set each at: to when the step can first run, counted from now, then edit the PR body (gh pr edit <N> --body-file <file>; no new commit) and re-run agent-land",
                past.join("; ")
            ),
        );
    }
    println!("deploy-cmd: {n} After deploy: step(s), each a command, no hold past");
    Ok(())
}

/// No After deploy: step sets or promotes a `who: human` key, and each names its key as plain text: a `$k`, an
/// expansion or an xargs hides which key it is (body::setting_changes). REGISTRY is read only for a body with such a
/// call, and one that cannot be read fails the gate: the key could be the human's. A plain key REGISTRY has no row for
/// passes, since the PR may add it; `Settings::refusal` still decides when the step runs.
// gate: al-deploy-cmd-gate
fn human_keys(body: &str, registry: impl FnOnce() -> Result<Settings, String>) -> Gate {
    let calls = body::setting_changes(body);
    if calls.is_empty() {
        return Ok(());
    }
    let s = registry().or_else(|e| {
        // gate: al-deploy-cmd-gate
        fail("deploy-cmd", format!("an After deploy: step sets a setting, and whether the key is the human's cannot be read: {e}"))
    })?;
    let plain = |k: &String| {
        k.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
    };
    let bad: Vec<String> = calls
        .iter()
        .filter_map(|(step, words)| {
            if let Some(key) = words.iter().find(|w| s.who_human(w)) {
                return Some(format!("\"After deploy: {step}\" changes {key}, a who: human key"));
            }
            (!words.first().is_some_and(plain)).then(|| {
                format!("\"After deploy: {step}\" does not write its key out right after set or promote, so it could be a who: human key")
            })
        })
        .collect();
    if bad.is_empty() {
        return Ok(());
    }
    // gate: al-deploy-cmd-gate
    fail(
        "deploy-cmd",
        format!(
            "{}. Only the human sets or promotes a who: human key; a step may end one (`settings end <key>`). Write the key out, or for a who: human key drop the line and ask with kblab ask add --set '<key>=<value>|', then edit the PR body (gh pr edit <N> --body-file <file>; no new commit) and re-run agent-land",
            bad.join("; ")
        ),
    )
}

/// The dotfiles repos whose docs skill-drift can score.
pub const DUPS_REPOS: &str = ".dotfiles .dotfiles-private";

/// A dotfiles PR (a repo DUPS_REPOS names) adds no line that restates another home's instruction, the pairs
/// fleet-bench's dup_pairs KPI counts against a bar of 0. Why: every chain-dup_pairs red since ar-6519 was a
/// restated line an agent PR merged (#5594 wrote one line into five skills, private #429 one into release-coordinator),
/// and the edit-time warning (agent-core context-guard) is advisory and saw one file at a time (ar-9115). skill-drift --dups
/// reads each changed doc of this checkout in place of its stowed twin; a pair stops the landing only when its line on
/// this PR's side is one the PR added, so a pair main already has never blocks an unrelated PR, nor one whose
/// other side the item's open PR in the pair repo deletes (`pair_cut`, ar-13163). A checkout skill-drift
/// cannot swap in (a plain clone, not the stowed checkout or a worktree of it) and a scorer that cannot run (no corpus, no
/// homes file) refuse, never pass unchecked: from a plain clone every changed doc reads as outside the corpus, so #5594
/// would have scored 0 pairs.
// gate: al-dups-gate
pub fn dups(c: &Ctx) -> Gate {
    let me = c.nwo().and_then(|r| r.rsplit('/').next()).unwrap_or("");
    if me.is_empty() || !DUPS_REPOS.split_whitespace().any(|r| r == me) {
        return Ok(());
    }
    let mb = git_for("dups", &["merge-base", "HEAD", &c.onto()])?;
    let top = git_for("dups", &["rev-parse", "--show-toplevel"])?;
    let common = |dir: &str| {
        git(&[
            "-C",
            dir,
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ])
        .ok()
    };
    let here = common(".");
    let [a, b] = &c.stowed;
    if here.is_none() || ![a, b].iter().any(|d| common(d) == here) {
        // gate: al-dups-gate
        return fail("dups", format!("{top} is neither {a}, {b} nor a worktree of one, so skill-drift cannot read its docs in place of the stowed ones. Nothing merged: land it from such a checkout"));
    }
    let added = added_lines(&mb, &top)?;
    if added.is_empty() {
        println!("dups: no doc line added");
        return Ok(());
    }
    let mut hits = restated(&scores(c, &added)?, &added);
    if let Some(pair) = Pair::of(c, me) {
        let found = said(&hits);
        // gate: al-dups-gate
        hits = pair.spare(hits).or_else(|e| fail("dups", format!("{found}, and whether the item's open pair PR deletes the other side could not be read: {e}. Nothing merged: re-run once it can")))?;
    }
    if !hits.is_empty() {
        // gate: al-dups-gate
        return fail("dups", format!("{}. Nothing merged: keep the fact in its one home and make the added line a link to it (skill-drift --dups names the winner), push and re-run", said(&hits)));
    }
    println!("dups: no added line restates another home");
    Ok(())
}

/// Each line the PR adds to a doc, role or prompt (the kinds the dups corpus reads), as (absolute path, line). A rename
/// is followed, so a moved doc adds only the lines it changed; quotePath is off, so the path is the file's own.
fn added_lines(mb: &str, top: &str) -> Gate<Vec<(String, usize)>> {
    let mut args = vec!["-c", "core.quotePath=false", "diff", "-U0", "-M"];
    args.extend(["--diff-filter=AMR", mb, "HEAD", "--", "*.md", "*.role"]);
    Ok(added_in(&git_for("dups", &args)?, top))
}

fn added_in(diff: &str, top: &str) -> Vec<(String, usize)> {
    let (mut file, mut out) = (String::new(), Vec::new());
    for l in diff.lines() {
        if let Some(f) = l.strip_prefix("+++ b/") {
            // git ends a name with a space in it with a tab.
            file = format!("{top}/{}", f.strip_suffix('\t').unwrap_or(f));
        } else if l.starts_with("@@") {
            let new = word(l, 2).trim_start_matches('+');
            let (at, n) = new.split_once(',').unwrap_or((new, "1"));
            let (at, n) = (at.parse().unwrap_or(0), n.parse().unwrap_or(0));
            out.extend((at..at + n).map(|i| (file.clone(), i)));
        }
    }
    out
}

/// skill-drift's pairs for the docs ADDED names.
fn scores(c: &Ctx, added: &[(String, usize)]) -> Gate<Value> {
    let mut files: Vec<&str> = added.iter().map(|(f, _)| f.as_str()).collect();
    files.sort_unstable();
    files.dedup();
    let mut cmd = Command::new(crate::var_or(
        "SKILL_DRIFT",
        &format!("{}/skill-drift", c.land_bin),
    ));
    cmd.args(["--dups", "--json"]);
    for f in files {
        cmd.args(["--file", f]);
    }
    let (rc, out, err) = run(cmd.stdin(Stdio::null()));
    // 1 is its own "there are pairs".
    if let Some(v) = json::parse(&out).filter(|v| rc <= 1 && v.at("items").truthy()) {
        return Ok(v);
    }
    let why = lastline(if err.is_empty() { &out } else { &err });
    // gate: al-dups-gate
    fail("dups", format!("skill-drift --dups could not score the change (exit {rc}): {why}. Nothing merged: land it from a machine with both dotfiles checkouts stowed"))
}

/// A scored pair with a side the PR added: that line, and the other home's it restates, each (absolute path, line).
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Hit {
    pub(super) mine: (String, String),
    pub(super) theirs: (String, String),
}

/// `<file>:<line> restates <file>:<line>` for each of HITS.
fn said(hits: &[Hit]) -> String {
    let one = |h: &Hit| {
        let ((f, l), (of, ol)) = (&h.mine, &h.theirs);
        format!("{f}:{l} restates {of}:{ol}")
    };
    hits.iter().map(one).collect::<Vec<_>>().join("; ")
}

/// Each scored pair with a side ADDED holds.
fn restated(scored: &Value, added: &[(String, usize)]) -> Vec<Hit> {
    let home = agent_core::session::home().to_string_lossy().to_string();
    let at = |s: &Value| {
        let file = text(s, "file");
        let full = file.strip_prefix('~').map(|r| format!("{home}{r}"));
        (full.unwrap_or(file), text(s, "line"))
    };
    let new = |(file, line): &(String, String)| {
        added
            .iter()
            .any(|(f, n)| f == file && n.to_string() == *line)
    };
    let mut out: Vec<Hit> = Vec::new();
    for pair in scored.at("items").items() {
        let (a, b) = (at(pair.at("a")), at(pair.at("b")));
        let (mine, theirs) = if new(&a) {
            (a, b)
        } else if new(&b) {
            (b, a)
        } else {
            continue;
        };
        out.push(Hit { mine, theirs });
    }
    out.sort();
    out.dedup();
    out
}

/// The merge method. A squash lands only the head's tree, so it drops every parent the head merged in. A
/// merge on the head's first-parent line whose first parent is on the base and whose second is not is another history
/// merged onto the base (a Forgejo catch-up of the GitHub mirror's main), so it lands as a merge commit, which keeps that
/// parent: .dotfiles-private#3 was squashed and the mirror's push stayed non-fast-forward (ar-7535). A merge-up of the
/// base (second parent on it) or a `git pull` of the PR's own branch (first parent off it) still squashes. Only the
/// first-parent line: a merge inside a side branch is that branch's own history, which a squash is meant to fold. A
/// second parent off the base is checked again after a fetch, so a base that moved on since catch_up's fetch never reads
/// a merge-up as foreign. Nor is the branch of a PR that already landed on the base (`in_landed_pr`).
pub fn merge_method(c: &Ctx) -> Gate<String> {
    let method = if c.method == "--squash" {
        foreign(c)?
    } else {
        None
    };
    Ok(method.unwrap_or(&c.method).to_string())
}

fn foreign(c: &Ctx) -> Gate<Option<&'static str>> {
    let onto = c.onto();
    let merges = git(&[
        "rev-list",
        "--first-parent",
        "--merges",
        &format!("{onto}..HEAD"),
    ])
    // gate: none
    .or_else(|e| fail("merge", format!("listing the head's merges on {onto}: {e}")))?;
    let mut fetched = false;
    for m in merges.lines() {
        let (first, second) = (format!("{m}^1"), format!("{m}^2"));
        if !on_base(&onto, &first)? || on_base(&onto, &second)? {
            continue;
        }
        if !fetched {
            c.fetch(".", &[&c.remote]).or_else(|e| {
                // gate: none
                fail(
                    "merge",
                    format!(
                        "fetching {} before reading {}'s parents: {e}",
                        c.remote,
                        cut(m)
                    ),
                )
            })?;
            fetched = true;
            if on_base(&onto, &second)? {
                continue;
            }
        }
        if in_landed_pr(c, &second)? {
            continue;
        }
        eprintln!("merge: {} merges a history from outside {onto} onto it, so #{} lands as a merge commit, which keeps that parent, not a squash", cut(m), c.pr);
        return Ok(Some("--merge"));
    }
    Ok(None)
}

/// REV is a commit of a PR that merged into the base, its head or an earlier one. That PR's squash put its work on the
/// base, so a PR stacked on it drops nothing when it squashes too; read as foreign, #8177 could never land, since the
/// queue refuses a merge commit and its ruleset has no bypass actor. GitHub only: a Forgejo base has no merge queue, so
/// a merge commit lands there. A failed read fails the merge step, as `on_base`'s does.
fn in_landed_pr(c: &Ctx, rev: &str) -> Gate<bool> {
    let (true, Some(repo)) = (c.fj.is_empty(), c.nwo()) else {
        return Ok(false);
    };
    let sha = git_for("merge", &["rev-parse", rev])?;
    let path = format!("repos/{repo}/commits/{sha}/pulls?per_page=100");
    let each = ".[] | select(.merged_at != null) | .base.ref";
    let prs = gh_text(&strs(&["api", &path, "--jq", each]), &c.as_pr())
        // gate: none
        .or_else(|e| fail("merge", format!("reading the PRs of {}: {e}", cut(&sha))))?;
    Ok(prs.lines().any(|base| base == c.base))
}

/// REV is on ONTO. A git error (a missing ref or object) fails the merge step: read as either answer, it would pick the
/// merge method from a fault.
fn on_base(onto: &str, rev: &str) -> Gate<bool> {
    let args = ["merge-base", "--is-ancestor", rev, onto];
    match run(agent_core::forge::remote::git_cmd("", &args).stdin(Stdio::null())) {
        (0, ..) => Ok(true),
        (1, ..) => Ok(false),
        // gate: none
        (_, _, err) => fail(
            "merge",
            format!("reading whether {rev} is on {onto}: {}", lastline(&err)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::gate::Stop;
    use agent_core::settings::Paths;
    use fleet_base::test_util::calls::Script;

    /// ar-12004: a prose After deploy: line went in as a session item that took a slot; the gate refuses it before the
    /// checks, naming the word, and lets command lines, a fenced line and a placeholder through.
    #[test]
    fn deploy_cmd_refuses_a_prose_step_and_takes_command_lines() {
        let gate = |body: &str| {
            deploy_cmd(&Ctx {
                body: body.into(),
                ..Ctx::default()
            })
        };
        let body = "x\nAfter deploy: true\nAfter deploy: confirm the alert resolves\n";
        match gate(body) {
            Err(Stop::Fail("deploy-cmd", why)) => assert!(
                why.starts_with(
                    "\"After deploy: confirm the alert resolves\": 'confirm' reads as prose"
                ) && !why.contains("\"After deploy: true\""),
                "{why}"
            ),
            other => panic!("not a deploy-cmd failure: {other:?}"),
        }
        // NEGATIVE CONTROL: commands, a fenced example and a placeholder land
        let ok = "After deploy: true\nAfter deploy: at:09:30 true\n```\nAfter deploy: confirm it\n```\nAfter deploy: <command>\n";
        assert_eq!(gate(ok), Ok(()));
        assert_eq!(gate("no steps\n"), Ok(()));
    }

    /// ar-13590: a step that sets a human key runs with no human, so the landing refuses it; an end of one passes.
    #[test]
    fn human_keys_refuses_a_set_or_promote_of_a_human_key_and_takes_an_end() {
        let dir = fleet_base::test_util::Scratch::new("land-human-keys");
        let registry = dir.join("settings.json");
        std::fs::write(
            &registry,
            r#"{"window_max_days": 7, "confs": {}, "settings": [
              {"key": "cap.HUMAN", "label": "Cap", "type": "int", "min": 0, "max": 9, "default": 3, "who": "human"},
              {"key": "cap.ANY", "label": "Size", "type": "int", "min": 0, "max": 9, "default": 3, "who": "any"}
            ]}"#,
        )
        .unwrap();
        let gate = |step: &str| {
            human_keys(&format!("The change.\n\nAfter deploy: {step}\n"), || {
                Settings::load(Paths {
                    registry: registry.clone(),
                    overrides: dir.join("overrides"),
                    repo: dir.to_path_buf(),
                    now: 0,
                })
            })
        };
        for step in [
            "settings set cap.HUMAN 5",
            "kblab setting set cap.HUMAN value=5 --yes",
            "settings promote cap.HUMAN",
        ] {
            match gate(step) {
                Err(Stop::Fail("deploy-cmd", why)) => assert!(
                    why.starts_with(&format!(
                        "\"After deploy: {step}\" changes cap.HUMAN, a who: human key"
                    )),
                    "{why}"
                ),
                other => panic!("not a deploy-cmd failure: {other:?}"),
            }
        }
        for step in [
            "k=cap.HUMAN; settings set $k 5",
            "settings set cap.{HUMAN,ANY} 5",
            "settings promote $(echo cap.HUMAN)",
            "echo cap.HUMAN 5 | xargs settings set",
        ] {
            assert!(
                matches!(gate(step), Err(Stop::Fail("deploy-cmd", why)) if why.contains("does not write its key out")),
                "{step}"
            );
        }
        // NEGATIVE CONTROL: an end of it, a set of a who: any key, a value from the shell, and a key the PR adds, land
        assert_eq!(gate("settings end cap.HUMAN"), Ok(()));
        assert_eq!(gate("settings set cap.ANY 5"), Ok(()));
        assert_eq!(gate("settings set cap.ANY $n"), Ok(()));
        assert_eq!(gate("settings set cap.NEW 5"), Ok(()));
        // A registry that cannot be read refuses a set, and is not read for a body with none.
        let unread = |body: &str| human_keys(body, || Err("no registry".into()));
        assert!(matches!(
            unread("After deploy: settings set cap.ANY 5\n"),
            Err(Stop::Fail("deploy-cmd", why)) if why.ends_with("cannot be read: no registry")
        ));
        assert_eq!(unread("After deploy: settings end cap.HUMAN\n"), Ok(()));
    }

    #[test]
    fn deploy_cmd_refuses_a_dated_hold_already_past_and_takes_one_ahead() {
        let gate = |body: &str| {
            deploy_cmd(&Ctx {
                body: body.into(),
                ..Ctx::default()
            })
        };
        let body = "After deploy: at:2020-01-01T00:00 true\nAfter deploy: at:2099-01-01T00:00 false\nAfter deploy: at:04:30 true\n";
        match gate(body) {
            Err(Stop::Fail("deploy-cmd", why)) => assert!(
                why.starts_with("an After deploy: hold is already past, so its step would run at the merge: at:2020-01-01T00:00 true. Set each at:")
                    && !why.contains("2099"),
                "{why}"
            ),
            other => panic!("not a deploy-cmd failure: {other:?}"),
        }
        // NEGATIVE CONTROL: a dated hold ahead and a clock hold land
        assert_eq!(
            gate("After deploy: at:2099-01-01T00:00 true\nAfter deploy: at:04:30 true\n"),
            Ok(())
        );
    }

    /// A squash landing of PR 42 onto origin/main whose head's first-parent merges are MERGES, each rev of OFF off
    /// the base and every other on it. These were agent_land_forgejo.bats cases.
    fn method_of(merges: &str, off: &[&str]) -> (Script, Gate<String>) {
        let s = Script::new();
        for rev in off {
            s.on(&format!("--is-ancestor {rev} origin/main"), 1, "", "");
        }
        s.ok("git merge-base --is-ancestor", "")
            .ok("agent-core forge fetch", "");
        s.ok(
            "git rev-list --first-parent --merges origin/main..HEAD",
            merges,
        );
        let c = Ctx {
            pr: "42".into(),
            remote: "origin".into(),
            base: "main".into(),
            method: "--squash".into(),
            ..Ctx::default()
        };
        let got = merge_method(&c);
        (s, got)
    }

    /// ar-7535: a merge whose first parent is on the base and whose second is not (a Forgejo catch-up of the GitHub
    /// mirror's main) lands as a merge commit, so the mirror's push stays a fast-forward; a `git pull` of the PR's own
    /// branch before it (first parent off the base) does not count, and the second parent is read again after a fetch.
    #[test]
    fn a_foreign_history_merged_onto_the_base_lands_as_a_merge_commit() {
        let (s, got) = method_of(
            "aaaa1111\ncafe2222cafe2222\n",
            &["aaaa1111^1", "cafe2222cafe2222^2"],
        );
        assert_eq!(got, Ok("--merge".into()));
        assert_eq!(s.count("agent-core forge fetch . 0 origin"), 1);
        assert_eq!(s.count("--is-ancestor cafe2222cafe2222^2"), 2);
        // NEGATIVE CONTROL: a merge-up of the base (second parent on it) squashes
        let (_, got) = method_of("cafe2222cafe2222\n", &[]);
        assert_eq!(got, Ok("--squash".into()));
    }

    /// A landing of o/r#42 whose head merged d00d onto the base, where GitHub's read of d00d's merged PRs exits RC with PRS.
    fn stacked_on(rc: i32, prs: &str) -> Gate<String> {
        let s = Script::new();
        s.on("--is-ancestor cafe2222^2 origin/main", 1, "", "");
        s.ok("git merge-base --is-ancestor", "")
            .ok("agent-core forge fetch", "")
            .ok("git rev-list --first-parent --merges", "cafe2222\n")
            .ok("git rev-parse cafe2222^2", "d00d\n");
        s.on("gh api repos/o/r/commits/d00d/pulls", rc, prs, "HTTP 502\n");
        merge_method(&Ctx {
            pr: "42".into(),
            pr_ref: "o/r#42".into(),
            remote: "origin".into(),
            base: "main".into(),
            method: "--squash".into(),
            ..Ctx::default()
        })
    }

    /// #8177 merged #8174's branch, #8174 landed as a squash, and the landing then asked for a merge commit the queue
    /// refuses.
    #[test]
    fn a_pr_stacked_on_a_landed_pr_squashes() {
        assert_eq!(stacked_on(0, "main\n"), Ok("--squash".into()));
        // NEGATIVE CONTROL: no merged PR, and one merged into another base
        for prs in ["", "dev\n"] {
            assert_eq!(stacked_on(0, prs), Ok("--merge".into()), "{prs:?}");
        }
        assert!(matches!(stacked_on(1, ""), Err(Stop::Fail("merge", _))));
    }

    /// ar-7535: merges whose first parents are all off the base are the PR branch's own pulls, so it squashes, with no
    /// fetch.
    #[test]
    fn merges_whose_first_parents_are_off_the_base_squash() {
        let off = ["aaaa1111^1", "bbbb2222^1", "bbbb2222^2"];
        let (s, got) = method_of("aaaa1111\nbbbb2222\n", &off);
        assert_eq!(got, Ok("--squash".into()));
        assert_eq!(s.count("agent-core forge"), 0);
    }

    /// A landing that asked for a merge commit reads no merge: only a squash can drop a parent.
    #[test]
    fn a_merge_commit_asked_for_is_the_method_with_no_git_read() {
        let s = Script::new();
        let c = Ctx {
            method: "--merge".into(),
            ..Ctx::default()
        };
        assert_eq!(merge_method(&c), Ok("--merge".into()));
        assert!(s.log().is_empty());
    }

    #[test]
    fn a_diff_names_each_line_it_adds_and_none_it_deletes() {
        let diff = "--- a/x y.md\t\n+++ b/x y.md\t\n@@ -1 +3,2 @@\n+a\n+b\n@@ -9,2 +11,0 @@\n-c\n@@ -20 +20 @@\n+d\n";
        let at = |n| ("/t/x y.md".to_string(), n);
        assert_eq!(added_in(diff, "/t"), [at(3), at(4), at(20)]);
    }

    #[test]
    fn a_pair_counts_only_when_the_pr_added_one_side() {
        let v = json::parse(r#"{"items":[{"a":{"file":"/t/a.md","line":1},"b":{"file":"/t/b.md","line":2}},{"a":{"file":"/t/a.md","line":9},"b":{"file":"/t/c.md","line":9}}]}"#).unwrap();
        let hits = restated(&v, &[("/t/b.md".into(), 2)]);
        assert_eq!(said(&hits), "/t/b.md:2 restates /t/a.md:1");
        // Both sides added: the scorer's a side is named first, once.
        let both = restated(&v, &[("/t/a.md".into(), 1), ("/t/b.md".into(), 2)]);
        assert_eq!(said(&both), "/t/a.md:1 restates /t/b.md:2");
        assert!(restated(&v, &[("/t/a.md".into(), 2)]).is_empty());
    }

    #[test]
    fn shape_grows_own_notes_are_no_finding() {
        assert_eq!(
            shape_list("a grew\nshape-grow: fix it\nb copied\n"),
            "a grew; b copied"
        );
    }
}
