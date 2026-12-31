//! The SessionStart sections below the holds, each built alone and placed by the assembly.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::{anchor, holds, out_of, valid_sid, Ctx};
use fleet_base::json::{self, Value};

/// The anchor (the project's front door) less its decisions log and the sections placed elsewhere.
pub(super) fn facts(c: &Ctx, anchor: &Path) -> String {
    if !anchor.is_file() {
        return String::new();
    }
    format!(
        "=== Anchor: {} (project index) ===\n{}=== end anchor ===",
        c.project,
        anchor::facts(anchor)
    )
}

/// A queue item read with a 1 s wait on the queue lock: `show` queues behind writers, and a
/// dispatched start under load spent about 10 s at the default (48 of 300 starts, 2026-11-17, ar-2756).
/// `Err` when agent-queue is not installed; `Ok(None)` when it found no item.
pub(super) fn item(slug: &str) -> Result<Option<Value>, ()> {
    let mut cmd = Command::new("agent-queue");
    cmd.env("AGENT_QUEUE_LOCK_WAIT", "1")
        .args(["show", slug, "--json"]);
    match fleet_base::code_and_out(&mut cmd) {
        (127, out) if out.is_empty() => Err(()),
        (0, out) => Ok(json::parse(&out)),
        _ => Ok(None),
    }
}

/// An item's title less its "<plan> P<n>: " prefix.
pub(super) fn item_title(item: &Value) -> String {
    let t = item.str_at("title");
    let plan = t.find(' ').map_or("", |i| &t[..i]);
    let rest = &t[plan.len()..];
    let phase = rest.strip_prefix(" P").and_then(|r| {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        (n > 0).then(|| r[n..].strip_prefix(": ")).flatten()
    });
    let plan_ok = !plan.is_empty()
        && plan
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    match phase {
        Some(r) if plan_ok => r.to_string(),
        _ => t.to_string(),
    }
}

/// What the session works on, and the lessons that match it.
pub(super) struct Work {
    pub task: String,
    pub lessons: String,
    pick: String,
    parent_pick: String,
    parent_file: PathBuf,
}

/// The queue item's row with its last comments, and `lessons pick --matched` on the work: the
/// item's title, the branch and the cwd's place in the repo (SessionStart sees no prompt). An app
/// in a monorepo also gets its repo's lessons: CI, release plumbing and k8s still bind it.
pub(super) fn work(c: &Ctx) -> Work {
    let (task, text) = work_text(c);
    let pick_of = |f: &Path| {
        out_of(
            Command::new("lessons")
                .args(["pick", "--matched"])
                .arg(f)
                .arg(&text),
        )
        .trim_end()
        .to_string()
    };
    let pick = pick_of(&c.lessons_file(&c.project));
    let parent_file = c.lessons_file(&c.parent);
    let parent_pick = if !c.parent.is_empty() && parent_file.is_file() {
        pick_of(&parent_file)
    } else {
        String::new()
    };
    let lessons = join_parent(&pick, &parent_pick, &parent_file);
    Work {
        task,
        lessons,
        pick,
        parent_pick,
        parent_file,
    }
}

/// (the item's task line, the words lessons are matched on): the item's title, the branch unless
/// it names no work, and the cwd's place in the repo.
fn work_text(c: &Ctx) -> (String, String) {
    let (mut task, mut text) = (String::new(), String::new());
    let it = if c.item.is_empty() {
        Ok(None)
    } else {
        item(&c.item)
    };
    if let Ok(Some(it)) = it {
        text = item_title(&it);
        if !text.is_empty() {
            task = task_line(c, &it, &text);
        }
    }
    let git = |args: &[&str]| {
        out_of(Command::new("git").arg("-C").arg(&c.dir).args(args))
            .trim()
            .to_string()
    };
    let mut branch = git(&["branch", "--show-current"]);
    if matches!(branch.as_str(), "main" | "master" | "develop") || agent_branch(&branch) {
        branch.clear();
    }
    (
        task,
        format!("{text} {branch} {}", git(&["rev-parse", "--show-prefix"])),
    )
}

/// The project's pick, then the repo's under its own header, indented; its first line (the pick's
/// own header) dropped.
fn join_parent(pick: &str, parent_pick: &str, parent_file: &Path) -> String {
    let mut lessons = pick.to_string();
    if !parent_pick.is_empty() {
        let body = parent_pick.split_once('\n').map_or(parent_pick, |(_, b)| b);
        if !lessons.is_empty() {
            lessons.push('\n');
        }
        lessons.push_str(&format!(
            "Parent (repo-wide) lessons from {}:\n  {}",
            parent_file.display(),
            body.replace('\n', "\n  ")
        ));
    }
    lessons
}

/// `agent-[0-9]*`: a dispatched worktree's branch, which names no work.
fn agent_branch(b: &str) -> bool {
    b.strip_prefix("agent-")
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// "Your queue item: ..." and its last five comments: a resume or a compaction reads them here,
/// where the dispatch brief's own copy is gone from the context.
fn task_line(c: &Ctx, it: &Value, title: &str) -> String {
    let row = it.str_at("row");
    let row = if row.is_empty() {
        String::new()
    } else {
        format!(" (board row {row})")
    };
    let mut s = format!("Your queue item: {}{row}: {title}", c.item);
    let comments = it.at("comments").items();
    if !comments.is_empty() {
        s.push_str("\nComments on it, oldest first (no cutoff here: one you already acted on may be listed; the newest wins); a human comment is a direction to follow:");
        for k in &comments[comments.len().saturating_sub(5)..] {
            s.push_str(&format!(
                "\n  {} {}: {}",
                k.at("at").text(),
                k.at("by").text(),
                k.at("text").text()
            ));
        }
    }
    s
}

impl Work {
    /// The lessons count as delivered once in the context, and turn 1's are kept for the first
    /// prompt to leave out, until that prompt is past.
    pub(super) fn deliver(&self, c: &Ctx, file: &Path) {
        if !self.pick.is_empty() {
            super::log_lessons(&c.project, file, &self.pick);
            if let Some(shown) = Ctx::runtime("lessons-shown").filter(|_| valid_sid(&c.sid)) {
                if !shown.join(format!("{}.done", c.sid)).exists()
                    && std::fs::create_dir_all(&shown).is_ok()
                {
                    // lossy: lessons not kept here are only shown again on the first prompt
                    let _ = std::fs::write(shown.join(&c.sid), format!("{}\n", self.pick));
                }
            }
        }
        if !self.parent_pick.is_empty() {
            super::log_lessons(&c.parent, &self.parent_file, &self.parent_pick);
        }
    }
}

/// One count line for the other sessions open on this project on this host (the fleet state
/// document; `fleet-sessions` has the list), so a new session knows it is not alone. A row counts
/// by its project or by a cwd in this checkout; `_unscoped` counts by checkout only. Nothing
/// without a session id (it could not leave itself out) or a fresh document.
pub(super) fn open(c: &Ctx) -> String {
    let Some(doc) = c.fresh_state().filter(|_| !c.sid.is_empty()) else {
        return String::new();
    };
    let cwd =
        std::fs::canonicalize(&c.dir).map_or_else(|_| c.dir.clone(), |p| p.display().to_string());
    let proj = if c.project == "_unscoped" {
        ""
    } else {
        c.project.as_str()
    };
    let gone = holds::gone(&doc);
    let (mut all, mut here) = (0, 0);
    for s in doc.at("sessions").items() {
        let Value::Str(id) = s.at("session_id") else {
            continue;
        };
        if id == &c.sid || !s.at("host").is_null() || gone.contains(&s.str_at("bucket")) {
            continue;
        }
        let at = s.str_at("cwd");
        let is_here = at == cwd || at.starts_with(&format!("{cwd}/"));
        if is_here || (!proj.is_empty() && s.str_at("project") == proj) {
            all += 1;
            here += usize::from(is_here);
        }
    }
    match (all, proj) {
        (0, _) => String::new(),
        (n, "") => format!("{n} other session(s) open in this checkout - `fleet-sessions` lists them."),
        (n, p) if here > 0 => format!("{n} other session(s) open on {p} ({here} in this checkout) - `fleet-sessions` lists them."),
        (n, p) => format!("{n} other session(s) open on {p} - `fleet-sessions` lists them."),
    }
}

/// The last commits of one app of a monorepo, scoped to its subtree; Claude Code's gitStatus
/// already lists the repo's own.
pub(super) fn commits(c: &Ctx) -> String {
    let git = || {
        let mut g = Command::new("git");
        g.arg("-C").arg(&c.dir);
        g
    };
    if c.filter.is_empty()
        || fleet_base::code_and_out(git().args(["rev-parse", "--git-dir"])).0 != 0
    {
        return String::new();
    }
    // `:(top)` anchors the pathspec at the repo root, whatever the cwd.
    let log = out_of(
        git()
            .args(["log", "--oneline", "-5", "--"])
            .arg(format!(":(top){}", c.filter)),
    );
    let mut s = format!("Recent commits (last 5, {}):", c.filter);
    for l in log.lines() {
        s.push_str(&format!("\n  {l}"));
    }
    s
}

const YESTERDAY_BUDGET: usize = 900; // mechanism: its share of BUDGET, so the sections above keep their room

/// On the first hand startup of this project in a local day: the phases the newest earlier
/// day-log record (one with next rows, up to 7 back) left unfinished here, and the count of its
/// open PRs. Not for a dispatched session (it has its brief), a resume or compaction (its context)
/// or a `claude -p` run. The marker, a file per project and day beside lessons-shown, is returned
/// for the caller to write once the block is placed.
pub(super) fn yesterday(c: &Ctx) -> (String, Option<PathBuf>) {
    let entry = fleet_base::env_set("CLAUDE_CODE_ENTRYPOINT").unwrap_or_else(|| "cli".into());
    if c.source != "startup" || !c.item.is_empty() || entry != "cli" {
        return (String::new(), None);
    }
    let today = fleet_base::clock::local_day(c.now);
    let name: String = c
        .project
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || "_.-".contains(ch) {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let Some(mark) = Ctx::runtime("yesterday-shown").map(|d| d.join(format!("{name}.{today}")))
    else {
        return (String::new(), None);
    };
    if mark.exists() {
        return (String::new(), None);
    }
    let mut days: Vec<String> = std::fs::read_dir(&c.daylog)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".json")
                .map(str::to_string)
        })
        .filter(|d| fleet_base::clock::day_shape(d) && d.as_str() < today.as_str())
        .collect();
    days.sort();
    let record = days.iter().rev().take(7).find_map(|d| {
        let r = json::parse(&std::fs::read_to_string(c.daylog.join(format!("{d}.json"))).ok()?)?;
        r.at("next")
            .items()
            .iter()
            .any(|n| matches!(n, Value::Obj(_)))
            .then(|| (d.clone(), r))
    });
    let text = record.map_or_else(String::new, |(day, r)| unfinished(&c.project, &day, &r));
    (text, Some(mark))
}

/// The record's unfinished rows on `project`, at most 5, under [`YESTERDAY_BUDGET`] bytes.
fn unfinished(project: &str, day: &str, r: &Value) -> String {
    let mine = |v: &&Value| matches!(v, Value::Obj(_)) && v.str_at("project") == project;
    let rows: Vec<String> = r
        .at("next")
        .items()
        .iter()
        .filter(mine)
        .filter_map(unfinished_row)
        .take(5)
        .collect();
    if rows.is_empty() {
        return String::new();
    }
    let n = r.at("open").items().iter().filter(mine).count();
    let mut lines = vec![format!(
        "Yesterday (day-log {day}), unfinished on {project}:"
    )];
    lines.extend(rows);
    if n > 0 {
        lines.push(format!("{n} PRs open: gh pr list"));
    }
    let mut s = String::new();
    for l in lines {
        if s.len() + l.len() + 1 > YESTERDAY_BUDGET {
            break;
        }
        s.push_str(&l);
        s.push('\n');
    }
    s
}

/// "  who: phase (done/total)" for a next row with phases left, cut to 162 characters; None for a
/// finished row or one whose counts are not numbers.
fn unfinished_row(n: &Value) -> Option<String> {
    let number = |k: &str| {
        n.at(k)
            .as_f64()
            .filter(|_| matches!(n.at(k), Value::Num(_) | Value::Lit(..)))
    };
    let done = if n.at("done").is_null() {
        Some(0.0)
    } else {
        number("done")
    }?;
    let total = number("total")?;
    if done >= total {
        return None;
    }
    let text = |k: &str, none: &str| {
        let v = n.or(k, &Value::Null);
        if v.is_null() {
            none.to_string()
        } else {
            v.text()
        }
    };
    let phase = text("phase", "");
    let line = format!(
        "  {}: {} ({}/{})",
        text("who", "?"),
        phase.split_whitespace().collect::<Vec<_>>().join(" "),
        json::num(done),
        json::num(total)
    );
    Some(line.chars().take(162).collect())
}

/// A signed-out gh, before anything sends a session to work around it (ar-2876): signing it back
/// in is the human's, and gh-login-guard.py denies a session's own `gh auth login`. A file read,
/// no network, and only where gh was set up (its config dir exists).
pub(super) fn gh_signed_out(c: &Ctx) -> String {
    if fleet_base::env_set("GH_TOKEN").is_some()
        || fleet_base::env_set("GITHUB_TOKEN").is_some()
        || !c.gh
    {
        return String::new();
    }
    let dir = fleet_base::env_set("GH_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            fleet_base::env_set("XDG_CONFIG_HOME")
                .map_or_else(
                    || PathBuf::from(fleet_base::var("HOME")).join(".config"),
                    PathBuf::from,
                )
                .join("gh")
        });
    let hosts = dir.join("hosts.yml");
    let signed_in = std::fs::read_to_string(&hosts)
        .is_ok_and(|t| t.lines().any(|l| l.starts_with("github.com:")));
    if !dir.is_dir() || signed_in {
        return String::new();
    }
    let host = fleet_store::hosts::host_name();
    let host = if host.is_empty() {
        "this host".to_string()
    } else {
        host
    };
    let ask = if host == "this host" {
        "host"
    } else {
        host.as_str()
    };
    format!("gh is signed out on {host} (no github.com login in {}). Only the human signs it back in (`gh auth login`): do not rebuild the login yourself (no `gh auth login --with-token` from rbw or SOPS, no hosts.yml copied from another host, no PAT). Work that needs gh waits on one shared ask, `agent-ask post --blocker {ask}/gh:auth ...`; carry on with the rest.\n\n", hosts.display())
}

/// After a compaction the raw conversation was summarized: re-surface the durable pointers and
/// point at the transcript `agent-core compact`'s marker names (it grows in place, so the turns before
/// the compaction are still in it). The marker stays for `/compact-prep check` to clear.
pub(super) fn compacted(c: &Ctx) -> String {
    let mut s = String::from("\u{1f5dc}  Context was just compacted.\n");
    let Ok(marker) = std::fs::read_to_string(c.compact.join(format!("{}.pending", c.project)))
    else {
        s.push_str("   Durable-layer pointers re-injected below. Run /compact-prep check if unsure nothing was lost.\n\n");
        return s;
    };
    let key = |k: &str| {
        marker
            .lines()
            .find_map(|l| l.strip_prefix(k))
            .map(|v| v.split('=').next().unwrap_or("").to_string())
            .unwrap_or_default()
    };
    let reason = key("reason=");
    let transcript = key("transcript=");
    s.push_str(&format!(
        "   Trigger: {}. Durable-layer pointers are re-injected below.\n",
        if reason.is_empty() {
            "unknown"
        } else {
            &reason
        }
    ));
    s.push_str(
        "   In-flight work not written to the durable layer may have been summarized away.\n",
    );
    if transcript.is_empty() {
        s.push_str("   Run /compact-prep check to reconcile\n");
    } else {
        s.push_str(&format!("   Run /compact-prep check to reconcile against the full transcript:\n     {transcript}\n"));
    }
    s.push('\n');
    s
}
