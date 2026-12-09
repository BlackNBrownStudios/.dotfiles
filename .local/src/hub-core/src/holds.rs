//! The standing holds: the `agent-hold` holds only the human ends, read from their files
//! (`~/.agent/holds`, `AGENT_HOLD_DIR`), for Alerts (one red row each) and Home's Needs you (the
//! ones the human set). A standing hold is a resource hold, or any hold `by: human`, set
//! `STANDING_SECS` ago or longer; a load hold (the shepherd lifts it) and a claim (it ends with its
//! skill) never stand, and nor does a hold with an `until:`: it ends on its own, so it never waits
//! on the human. A hold by: human with no until is one they set until released (ar-7723), so it
//! stands only after `HUMAN_STANDING_SECS`, the week the plan names as its reminder. The rule is `agent-hold aged`'s, whose `hold-age` watch pages the same holds
//! (ar-4645). A hold forgotten for days kept its resource from every session and nobody saw it.
//! A chore hold (`by: agent-ask`, set for an action) never stands while its sheet row is
//! open: the row is the chore's record (`chore_open`, agent-hold's `chore_row_open`, ar-4665).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// How long a hold stands before it is red: `agent-hold aged`'s default, one day.
pub const STANDING_SECS: i64 = 86400;

/// How long a hold the human set until released stands before it is red: `agent-hold aged`'s
/// `HUMAN_RELEASED_AGE_DAYS`, seven days.
pub const HUMAN_STANDING_SECS: i64 = 7 * 86400; // mechanism: agent-hold aged's HUMAN_RELEASED_AGE_DAYS, mirrored so Home reds what the watch pages

/// The `by:` a hold the human set carries.
pub const HUMAN: &str = "human";

/// One hold file, the fields a reader shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hold {
    pub resource: String,
    /// `load`, `resource` or `claim`; a file with no `kind:` line reads as `agent-hold set` gives
    /// it: resource for `dispatch`, else load.
    pub kind: String,
    pub by: String,
    /// When it was set, epoch seconds; none when its `since:` does not read.
    pub since: Option<i64>,
    /// It has an `until:` (`agent-hold set --until`), so it ends on its own; read or not, since
    /// agent-hold reads an until no date reads as passed.
    pub ends: bool,
    /// The `until:` as an epoch, none when it has none or does not read.
    pub until: Option<i64>,
    pub reason: String,
    /// Set by agent-ask and its sheet row is still open (`chore_open`), so it waits on the chore.
    pub chore_open: bool,
}

impl Hold {
    /// Parse one hold file, flat `key: value`, the first value of each key.
    pub fn parse(resource: &str, text: &str) -> Hold {
        let field = |k: &str| {
            text.lines()
                .find_map(|l| l.strip_prefix(k)?.strip_prefix(": "))
                .unwrap_or("")
                .trim()
                .to_string()
        };
        let kind = match field("kind") {
            k if !k.is_empty() => k,
            _ if resource == "dispatch" => "resource".into(),
            _ => "load".into(),
        };
        Hold {
            resource: resource.to_string(),
            kind,
            by: field("by"),
            since: crate::fleet::ts(&field("since")),
            ends: !field("until").is_empty(),
            until: crate::fleet::ts(&field("until")),
            reason: field("reason"),
            chore_open: false,
        }
    }

    /// Past its `until:`, so `agent-hold check` reads it released (an `until:` no date reads has
    /// passed too). A hold with no `until:` is never over by time.
    pub fn over(&self, now: i64) -> bool {
        self.ends && self.until.is_none_or(|u| now >= u)
    }

    /// Set by the human, so only the human's word ends it.
    pub fn human(&self) -> bool {
        self.by == HUMAN
    }

    /// True when only the human ends it, it has no until, and it has stood `STANDING_SECS` since
    /// it was set (`HUMAN_STANDING_SECS` for one by: human). A since that does not read stands: it is as old as anything, as `agent-hold
    /// aged` reads it.
    pub fn standing(&self, now: i64) -> bool {
        let theirs = self.kind == "resource" || (self.kind != "claim" && self.human());
        let after = if self.human() {
            HUMAN_STANDING_SECS
        } else {
            STANDING_SECS
        };
        theirs && !self.ends && !self.chore_open && self.since.is_none_or(|t| now - t >= after)
    }

    /// Whole days since it was set, none when its since does not read.
    pub fn days(&self, now: i64) -> Option<i64> {
        self.since.map(|s| (now - s).max(0) / 86400)
    }

    /// The command that prints its file, which every row of it opens to.
    pub fn show(&self) -> String {
        format!("agent-hold show {}", self.resource)
    }

    /// "held 3d by <who>", or "held since an unreadable time by <who>".
    pub fn held(&self, now: i64) -> String {
        match self.days(now) {
            Some(d) => format!("held {d}d by {}", self.by),
            None => format!("held since an unreadable time by {}", self.by),
        }
    }

    /// Home's state document row for it (`signals::join` writes, `home::needs` reads).
    pub fn json(&self, now: i64) -> Value {
        json!({
            "resource": self.resource,
            "since": self.since,
            "held": self.held(now),
            "reason": self.reason,
        })
    }
}

/// The hold directory this process's environment names.
pub fn dir() -> PathBuf {
    agent_core::store::env_dir("AGENT_HOLD_DIR", "holds")
}

/// The `by:` of a hold agent-ask set for an action, with a sheet row the human closes.
pub const CHORE_SETTER: &str = "agent-ask";

/// True while a row not ticked `[x]` carries `agent-hold release <resource>)` on a lab sheet (a
/// `README.md` under `<notes>/lab`) or in `<notes>/outbox.md`, where a row waits for inbox-triage.
/// Only those files: a doc quoting the row is no record of it. agent-hold's `chore_row_open` is the
/// same test for the `hold-age` watch.
pub fn chore_open(notes: &Path, resource: &str) -> bool {
    let needle = format!("agent-hold release {resource})");
    // A row is `- [c]` then a space or the line's end. Its indented `was:` line carries the open
    // mark of the row above: inbox-triage retitles a row and keeps the original, hold and all, there.
    // A blank, whitespace-only or unindented line ends the row; other detail lines keep it.
    let open_row = |text: &str| {
        let mut open = false;
        text.lines().any(|l| {
            let t = l.trim_start();
            let mark = t.strip_prefix("- [").and_then(|r| {
                let mut c = r.chars();
                let m = c.next()?;
                (c.next()? == ']' && matches!(c.next(), None | Some(' '))).then_some(m)
            });
            if let Some(m) = mark {
                open = !matches!(m, 'x' | 'X');
                return open && t.contains(&needle);
            }
            if t.is_empty() || t.len() == l.len() {
                open = false;
                return false;
            }
            open && t.starts_with("was: ") && t.contains(&needle)
        })
    };
    let read = |p: &Path| std::fs::read_to_string(p).is_ok_and(|t| open_row(&t));
    if read(&notes.join("outbox.md")) {
        return true;
    }
    let mut stack = vec![notes.join("lab")];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if e.file_name() == "README.md" && read(&p) {
                return true;
            }
        }
    }
    false
}

/// Every hold in `dir`, by resource. No directory is no hold (`agent-hold` makes it on the first
/// set); a directory or a hold file that cannot be read is an error, never a shorter list, since a
/// hold left out is a standing hold shown green. Dot files are `agent-hold`'s temp files mid-rename.
pub fn read(dir: &Path) -> Result<Vec<Hold>, String> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut out = vec![];
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        // Anything but a directory is a hold file, so a broken link is a hold that cannot be read.
        if name.starts_with('.') || e.path().is_dir() {
            continue;
        }
        let text = std::fs::read_to_string(e.path())
            .map_err(|err| format!("{}: {err}", e.path().display()))?;
        let mut h = Hold::parse(&name, &text);
        if h.by == CHORE_SETTER {
            let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
            h.chore_open = chore_open(&home.join(".notes"), &h.resource);
        }
        out.push(h);
    }
    out.sort_by(|a, b| a.resource.cmp(&b.resource));
    Ok(out)
}

/// The standing holds of `read`, oldest first.
pub fn standing(holds: Vec<Hold>, now: i64) -> Vec<Hold> {
    let mut out: Vec<Hold> = holds.into_iter().filter(|h| h.standing(now)).collect();
    out.sort_by_key(|h| h.since.unwrap_or(i64::MIN));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn hold(kind: &str, by: &str, age: i64) -> Hold {
        Hold {
            resource: "r".into(),
            kind: kind.into(),
            by: by.into(),
            since: Some(NOW - age),
            ends: false,
            until: None,
            reason: "why".into(),
            chore_open: false,
        }
    }

    #[test]
    fn a_hold_with_an_until_never_stands_since_it_ends_on_its_own() {
        // The human's 4-day-old lockdown with an until: it ends by itself, so it waits on nobody.
        let ends = Hold {
            ends: true,
            ..hold("resource", HUMAN, 8 * 86400)
        };
        assert!(!ends.standing(NOW));
        // Negative control: the same hold with no until stands.
        assert!(hold("resource", HUMAN, 8 * 86400).standing(NOW));
        let parse = |t: &str| {
            Hold::parse(
                "critical",
                &format!("kind: resource\nby: human\nsince: 2026-11-20T16:10:54-0800\n{t}"),
            )
        };
        assert!(parse("until: 2026-11-21T10:00:00-0800\n").ends);
        // An until no date reads still ends it, as agent-hold reads it passed.
        assert!(parse("until: soon\n").ends);
        assert!(!parse("").ends);
        assert!(!parse("until: \n").ends);
    }

    #[test]
    fn a_resource_hold_stands_after_a_day_one_the_human_set_until_released_after_a_week() {
        assert!(hold("resource", "fleet-dispatch", 2 * 86400).standing(NOW));
        assert!(!hold("resource", "fleet-dispatch", 86399).standing(NOW));
        // By: human with no until is set until released (ar-7723): its reminder is the week.
        assert!(hold("load", HUMAN, 7 * 86400).standing(NOW));
        assert!(!hold("resource", HUMAN, 2 * 86400).standing(NOW));
        assert!(!hold("resource", HUMAN, 7 * 86400 - 1).standing(NOW));
        // Negative controls: the shepherd lifts a load hold, and a claim ends with its skill.
        assert!(!hold("load", "fleet-pace", 9 * 86400).standing(NOW));
        assert!(!hold("claim", HUMAN, 9 * 86400).standing(NOW));
        // A since that does not read stands, as agent-hold aged reads it.
        let unread = Hold {
            since: None,
            ..hold("resource", "x", 0)
        };
        assert!(unread.standing(NOW));
        assert_eq!(unread.held(NOW), "held since an unreadable time by x");
    }

    #[test]
    fn a_chore_hold_never_stands_while_its_sheet_row_is_open() {
        let n = std::env::temp_dir().join(format!("hub-chore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&n);
        let sheet = n.join("lab/projects/current/demo");
        std::fs::create_dir_all(&sheet).unwrap();
        let row = |mark: &str| {
            format!("- [{mark}] chore(demo): plug in the drive? (agent-ask Ab12; when done: agent-hold release human-Ab12) <!-- id:dm-1 -->\n")
        };
        std::fs::write(sheet.join("README.md"), row(" ")).unwrap();
        assert!(chore_open(&n, "human-Ab12"));
        std::fs::write(sheet.join("README.md"), row("/")).unwrap();
        assert!(chore_open(&n, "human-Ab12"));
        // Negative controls: a ticked row is work over, another hold's row is not this one's, and
        // a doc quoting the open row is no record of it.
        std::fs::write(sheet.join("README.md"), row("x")).unwrap();
        assert!(!chore_open(&n, "human-Ab12"));
        assert!(!chore_open(&n, "human-Ab1"));
        std::fs::write(sheet.join("improvements.md"), row(" ")).unwrap();
        assert!(!chore_open(&n, "human-Ab12"));
        // A row still in the outbox is open.
        std::fs::write(n.join("outbox.md"), row(" ")).unwrap();
        assert!(chore_open(&n, "human-Ab12"));
        std::fs::remove_file(n.join("outbox.md")).unwrap();
        // A row inbox-triage retitled carries the hold only on its `was:` line, under the row's
        // own open mark; ticked, or after a blank line that ends the row, it is no open row.
        let retitled = |mark: &str, gap: &str| {
            format!("- [{mark}] run(demo): plug in the drive <!-- id:dm-1 -->\n{gap}  was: chore(demo): plug in the drive? (agent-ask Ab12; when done: agent-hold release human-Ab12) #high\n")
        };
        std::fs::write(sheet.join("README.md"), retitled(" ", "")).unwrap();
        assert!(chore_open(&n, "human-Ab12"));
        std::fs::write(sheet.join("README.md"), retitled("x", "")).unwrap();
        assert!(!chore_open(&n, "human-Ab12"));
        std::fs::write(sheet.join("README.md"), retitled(" ", "\n")).unwrap();
        assert!(!chore_open(&n, "human-Ab12"));
        std::fs::write(sheet.join("README.md"), retitled(" ", "  \n")).unwrap();
        assert!(!chore_open(&n, "human-Ab12"));
        // An indented line that is no `was:` line is no record; a bare `- [ ]` is a row, `- [ ]x` not.
        let under = |row: &str, detail: &str| {
            format!(
                "{row}\n  {detail} (agent-ask Ab12; when done: agent-hold release human-Ab12)\n"
            )
        };
        std::fs::write(sheet.join("README.md"), under("- [ ] other row", "note:")).unwrap();
        assert!(!chore_open(&n, "human-Ab12"));
        std::fs::write(sheet.join("README.md"), under("- [ ]", "was:")).unwrap();
        assert!(chore_open(&n, "human-Ab12"));
        std::fs::write(sheet.join("README.md"), under("- [ ]x", "was:")).unwrap();
        assert!(!chore_open(&n, "human-Ab12"));
        std::fs::remove_dir_all(&n).unwrap();
        let chore = Hold {
            chore_open: true,
            ..hold("resource", CHORE_SETTER, 4 * 86400)
        };
        assert!(!chore.standing(NOW));
        assert!(hold("resource", CHORE_SETTER, 4 * 86400).standing(NOW));
    }

    #[test]
    fn a_hold_file_parses_and_a_missing_kind_reads_as_agent_hold_set_gives_it() {
        let h = Hold::parse(
            "critical",
            "resource: critical\nkind: resource\nsince: 2026-11-20T21:55:45-0800\nby: human\nroster: \nreason: lockdown\n",
        );
        assert_eq!(h.kind, "resource");
        assert!(h.human());
        assert_eq!(h.since, crate::fleet::ts("2026-11-20T21:55:45-0800"));
        assert_eq!(h.reason, "lockdown");
        assert_eq!(Hold::parse("dispatch", "by: x\n").kind, "resource");
        assert_eq!(Hold::parse("unity", "by: x\n").kind, "load");
    }

    #[test]
    fn read_skips_temp_files_and_no_directory_is_no_hold() {
        let d = std::env::temp_dir().join(format!("hub-holds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(read(&d), Ok(vec![]));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("b"), "kind: resource\nby: human\n").unwrap();
        std::fs::write(d.join(".b.XXXX"), "kind: resource\n").unwrap();
        let got = read(&d).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].resource, "b");
        // A hold file that cannot be read is an error, not a hold left out: a broken link fails
        // the read for any user, root included.
        std::os::unix::fs::symlink(d.join("missing"), d.join("c")).unwrap();
        let err = read(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(err.is_err_and(|e| e.contains("/c: ")));
    }
}
