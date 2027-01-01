//! The attach steps every pass runs once, moved or not: each says one line when it changed something
//! or failed, and nothing otherwise; a failure's whole report goes to the log.

use std::path::PathBuf;

use agent_core::paths::executable;

use super::super::ai_sync;
use super::{capped, quiet, units, Ctx, DEPLOY_SECS};
use crate::joined;

/// The step names `attach` takes, in the order a pass runs them.
pub(super) const STEPS: &[&str] = &[
    "missing",
    "wanted",
    "skills",
    "runners",
    "timers",
    "ai-config",
];

pub(super) fn step(c: &Ctx, name: &str) {
    match name {
        "missing" => missing(c),
        "wanted" => {
            units::wanted(c, "timers.target", ".timer");
            // Path units only from default.target.wants: a wanted service there (llama-server) is
            // heavy and may be down on purpose.
            units::wanted(c, "default.target", ".path");
        }
        "skills" => skills(c),
        "runners" => units::runners(c),
        "timers" => timers(c),
        "ai-config" => ai_config(c, &ai_sync::Paths::from_env()),
        _ => {}
    }
}

/// `$<var>`, else the public checkout's own copy of `rel`, so a pull that changed it runs the new one.
fn tool(c: &Ctx, var: &str, rel: &str) -> PathBuf {
    fleet_base::env_set(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| c.public.join(rel))
}

/// Lines of `out` starting with any of `heads`.
fn count(out: &str, heads: &[&str]) -> usize {
    out.lines()
        .filter(|l| heads.iter().any(|h| l.starts_with(h)))
        .count()
}

/// What `dotfiles-deploy --apply --missing` linked or pruned, as the line says it.
fn missing_what(n: usize, m: usize) -> String {
    let linked = (n > 0).then(|| format!("linked {n} missing file(s) into $HOME"));
    let pruned = (m > 0).then(|| format!("pruned {m} dangling link(s)"));
    [linked, pruned]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

/// A move can add a tracked file and stow never runs on pull, so link every deploy path (both
/// checkouts) that resolves to nothing; then the user manager reload and the units whose file is back.
/// The bash runs this step at a build's priority (idle), so the deploy yields to sessions.
fn missing(c: &Ctx) {
    let deploy = tool(c, "DOTFILES_DEPLOY", ".local/bin/dotfiles-deploy");
    // The manager check needs no deploy, so a host without one still reloads a stale unit.
    if !executable(&deploy) {
        units::manager(c, "");
        return;
    }
    let (rc, out) = joined(&mut capped(
        DEPLOY_SECS,
        &deploy.to_string_lossy(),
        &["--apply", "--missing"],
    ));
    let n = count(&out, &["  linked ", "  relinked "]);
    let m = count(&out, &["  pruned "]);
    if rc != 0 {
        c.report("dotfiles-deploy --apply --missing", rc, &out);
        c.announce(&format!(
            "~: linked {n} missing file(s), then dotfiles-deploy --apply --missing failed (exit {rc}); {}",
            c.report_in()
        ));
    } else if n > 0 || m > 0 {
        c.announce(&format!(
            "~: {} (dotfiles-deploy --apply --missing)",
            missing_what(n, m)
        ));
    }
    units::manager(c, &out);
    // After the reload: a unit a pull stopped, its file back since (it moved between the checkouts).
    units::back_units(c);
}

/// Stow ignores .claude/skills, so skill-deploy runs beside the deploy. Idempotent and quiet, so a
/// skill a hand pull left unlinked heals too. A failure names its skills, a CONFLICT skill-deploy
/// will not resolve for us.
fn skills(c: &Ctx) {
    let sd = tool(c, "DOTFILES_SKILL_DEPLOY", ".local/bin/skill-deploy");
    if !executable(&sd) {
        return;
    }
    let (rc, out) = joined(&mut capped(
        DEPLOY_SECS,
        &sd.to_string_lossy(),
        &["--quiet"],
    ));
    let n = count(&out, &["LINKED ", "RELINKED ", "REMOVED "]);
    if rc != 0 {
        c.report("skill-deploy --quiet", rc, &out);
        let names: Vec<&str> = out
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                matches!(f.next(), Some("CONFLICT" | "FAILED"))
                    .then(|| f.next())
                    .flatten()
            })
            .collect();
        let on = if names.is_empty() {
            String::new()
        } else {
            format!(" on: {}", names.join(" "))
        };
        c.announce(&format!(
            "~: updated {n} skill link(s), then skill-deploy failed (exit {rc}){on}; {}",
            c.report_in()
        ));
    } else if n > 0 {
        c.announce(&format!(
            "~: updated {n} skill link(s) in ~/.claude/skills (skill-deploy)"
        ));
    }
}

/// A conf that lands is not armed until `agentctl reload` writes its timer, and nothing else in a
/// landing runs one: mkt-drafts and store-sales merged and never fired (2026-11-17). `reload
/// --if-stale` owns which timer lags and is silent when none does. It waits while a tracked front has
/// no binary still to be built: agentctl runs on the fleet fronts, so the after round that builds it
/// reloads. A host with no systemctl (macOS) has no timer to arm, and the reload there died at its
/// daemon-reload, exit 127, every pass (mac-mini, ar-11534).
fn timers(c: &Ctx) {
    if !units::has_systemctl() || fleet_base::which("agentctl").is_none() {
        return;
    }
    if let Some(front) = dangling_front(c) {
        c.log(&format!(
            "agentctl reload --if-stale waits: the front {front} has no binary yet, the after round that builds it reloads"
        ));
        return;
    }
    let (rc, out) = joined(&mut capped(
        DEPLOY_SECS,
        "agentctl",
        &["reload", "--if-stale"],
    ));
    if rc == 0 && out.is_empty() {
        return;
    }
    c.report("agentctl reload --if-stale", rc, &out);
    if rc == 0 {
        let first = out
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("agentctl: "))
            .unwrap_or("");
        c.announce(&format!("~: {first}, reloaded"));
    } else {
        c.announce(&format!(
            "~: agentctl reload --if-stale failed (exit {rc}), a timer may lag its conf; {}",
            c.report_in()
        ));
    }
}

/// The shared AI config (`agent-core ai-sync`) after a pull that moved one of its inputs: a stow pull
/// writes no tool's own config, so a rules or MCP change reached Codex, Gemini, agy and opencode only
/// when someone ran the sync. Its stamp sits beside the log; a failed run is stamped too, so it is
/// said once and tried again when an input moves or by hand. Each child it starts runs under
/// [`DEPLOY_SECS`], so a hung one is a failure here (exit 124) and the pass goes on.
fn ai_config(c: &Ctx, p: &ai_sync::Paths) {
    let stamp = c.log.with_file_name("ai-sync.stamp");
    let Some(said) = ai_sync::if_changed(p, &stamp) else {
        return;
    };
    if said.failed {
        let out: Vec<&str> = said.lines.iter().map(|(_, l)| l.as_str()).collect();
        c.report("agent-core ai-sync run", 1, &out.join("\n"));
        c.announce(&format!(
            "~: agent-core ai-sync run failed: {}; {}",
            said.first_err(),
            c.report_in()
        ));
        return;
    }
    for (_, l) in &said.lines {
        c.log(l);
    }
    if said.ran {
        c.announce("~: synced the shared AI rules and MCP config into Codex, Gemini, agy and opencode (agent-core ai-sync)");
    }
}

/// Whether a failed file's row says `bin` failed at `rev`: "<rev> <when> <bin>...".
fn failed_at(rows: &str, rev: &str, bin: &str) -> bool {
    rows.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.first() == Some(&rev) && f.iter().skip(2).any(|b| *b == bin)
    })
}

/// The first tracked `.local/bin` front, at the public checkout's HEAD, whose binary is missing and
/// still to be built. A front whose build failed at HEAD (a staged or after round's failed file) or a
/// host with no cargo builds nothing to wait for, so it never holds the reload.
fn dangling_front(c: &Ctx) -> Option<String> {
    let mut git = agent_core::forge::remote::git_cmd(
        &c.public,
        &["rev-parse", "-q", "--verify", "HEAD^{commit}"],
    );
    let (ok, rev) = quiet(&mut git);
    let rev = rev.trim();
    if !ok || rev.is_empty() {
        return None;
    }
    if fleet_base::which("cargo").is_none() && !executable(&c.home.join(".cargo/bin/cargo")) {
        return None;
    }
    let rows: String = [c.build_dir.join("failed"), c.build_dir.join("after/failed")]
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .collect::<Vec<_>>()
        .join("\n");
    crate::deploy::stow::crate_links_at(&c.public, rev)
        .into_iter()
        .find(|(_, t)| !t.exists() && { !failed_at(&rows, rev, &super::base(t)) })
        .map(|(name, _)| name)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn the_missing_line_names_what_it_linked_and_pruned() {
        assert_eq!(missing_what(2, 0), "linked 2 missing file(s) into $HOME");
        assert_eq!(
            missing_what(1, 3),
            "linked 1 missing file(s) into $HOME, pruned 3 dangling link(s)"
        );
        assert_eq!(missing_what(0, 1), "pruned 1 dangling link(s)");
    }

    #[test]
    fn counts_read_line_heads_only() {
        let out = "  linked ~/a\n  linked ~/b\nnot   linked\n  pruned ~/c";
        assert_eq!(count(out, &["  linked "]), 2);
        assert_eq!(
            count(
                "LINKED a\nRELINKED b\nREMOVED c\nOK d",
                &["LINKED ", "RELINKED ", "REMOVED "]
            ),
            3
        );
    }

    #[test]
    fn a_front_failed_at_this_rev_holds_nothing() {
        let rows = "abc 1700000000 agent-queue hub\ndef 1700000001 agentctl";
        assert!(failed_at(rows, "abc", "hub"));
        assert!(!failed_at(rows, "abc", "agentctl"));
        assert!(!failed_at(rows, "abc", "1700000000"));
        assert!(failed_at(rows, "def", "agentctl"));
    }

    const SPLICE: &str = "dots/.config/codex/splice-shared-rules.py";

    /// A host with Codex alone, whose splice script, rulesync and codex each work at once, except
    /// `hung`, a stub that outlives the 1 s cap.
    fn host_with(t: &Path, hung: &str) -> ai_sync::Paths {
        use agent_core::exec_stub::write_exec;
        for (rel, body) in [
            ("rulesync/.rulesync/rules/overview.md", "# rules\n"),
            ("dots/.config/codex/hooks.json", "{}"),
            ("home/.codex/keep", ""),
            (
                "home/.claude/settings.json",
                r#"{"permissions": {"deny": ["Bash(sudo *)"]}}"#,
            ),
            (SPLICE, "import time\ntime.sleep(60)\n"),
        ] {
            std::fs::create_dir_all(t.join(rel).parent().unwrap()).unwrap();
            std::fs::write(t.join(rel), body).unwrap();
        }
        write_exec(
            &t.join("bin/rulesync"),
            "#!/bin/sh\nmkdir -p .codex\necho rules > AGENTS.md\necho '{}' > opencode.jsonc\n: > .codex/config.toml\n",
        );
        write_exec(&t.join("bin/codex"), "#!/bin/sh\nexit 0\n");
        if hung != SPLICE {
            std::fs::write(t.join(SPLICE), "").unwrap();
            write_exec(&t.join(hung), "#!/bin/sh\nexec sleep 60\n");
        }
        let mut p = ai_sync::Paths::from(&|k| {
            let rel = match k {
                "HOME" => "home",
                "DOTFILES" => "dots",
                "RULESYNC_ROOT" => "rulesync",
                "RULESYNC_BIN" => "bin/rulesync",
                "CODEX_BIN" => "bin/codex",
                _ => return None,
            };
            Some(t.join(rel).to_string_lossy().into_owned())
        });
        p.child_secs = 1;
        p
    }

    #[test]
    fn a_hung_ai_config_child_is_a_failed_step_with_exit_124() {
        if fleet_base::which("timeout").is_none() {
            return; // capped runs the program bare there
        }
        for (hung, says) in [
            (SPLICE, "splice-shared-rules.py failed (exit 124)"),
            ("bin/rulesync", "generate failed (exit 124)"),
            ("bin/codex", "execpolicy check timed out (exit 124)"),
        ] {
            let t = fleet_base::test_util::Scratch::new("ai-config-hung");
            let p = host_with(&t.join(""), hung);
            let c = Ctx {
                home: t.join("home"),
                public: t.join("dots"),
                bin_dir: t.join("bin"),
                build_dir: t.join("build"),
                log: t.join("cache/autopull.log"),
            };
            ai_config(&c, &p);
            let log = std::fs::read_to_string(&c.log).unwrap();
            assert!(
                log.contains("agent-core ai-sync run exited 1, its report:"),
                "{hung}: {log}"
            );
            let page = log
                .lines()
                .find(|l| l.contains("~: agent-core ai-sync run failed: "));
            assert!(page.is_some_and(|l| l.contains(says)), "{hung}: {log}");
            // The parts run apart: a hung rules child leaves the Codex rules written.
            let rules = t.join("home/.codex/rules/claude-deny.rules");
            assert_eq!(rules.is_file(), hung != "bin/codex", "{hung}: {log}");
        }
    }
}
