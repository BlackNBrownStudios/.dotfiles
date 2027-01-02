//! A project's open window on the board, and the rule that reads it: nothing, not ready, early, the
//! #urgent patch or on time (stages.md "Release windows", Cut).

use super::{json, notes_json, run, say, trim, Cut, Opt, Value};
use crate::ask::answer::key_value;

/// Why the board cannot be read, None when it can. A notes binary older than `.windows` would read
/// as every window gone and cut nothing quietly; dotfiles-autopull publishes the new one after the
/// pull that brings this bin. A window's closed_uncommitted decides whether a due window that
/// committed no rows cuts; a binary older than it would read as 0 and leave that version's done work
/// uncut (ar-8891).
pub(super) fn board_lacks(board: &Value) -> Option<String> {
    let Some(windows) = board.get("windows") else {
        return Some("notes board --json has no .windows: the notes binary predates it".into());
    };
    let field = ".windows[].closed_uncommitted";
    let all = match windows {
        Value::Arr(_) | Value::Obj(_) => json::each(windows),
        _ => {
            return Some(format!(
                "cannot read {field} from notes board --json (jq exit 5)"
            ))
        }
    };
    for w in all {
        match w {
            Value::Obj(_) if w.get("closed_uncommitted").is_none() => {
                return Some(format!(
                    "notes board --json has no {field}: the notes binary predates it"
                ));
            }
            Value::Obj(_) => {}
            _ => {
                return Some(format!(
                    "cannot read {field} from notes board --json (jq exit 5)"
                ))
            }
        }
    }
    None
}

/// The window's closed rows FILTER holds for, with the merge commit agent-land stamped, as
/// `id=commit`, space-separated. A row whose PR landed in another repo (`pr_repo`) ships nothing here:
/// this repo's green run can never contain it. Repos match on the lowercased name alone, as notes'
/// shipped.rs `repo_name` does (a marker may be `pr:game#4`).
pub(super) fn landed_rows(sp: &Value, repo: &str, filter: impl Fn(&Value) -> bool) -> String {
    let nm = |r: &str| r.rsplit('/').next().unwrap_or(r).to_ascii_lowercase();
    let sha = |c: &str| {
        c.len() >= 7
            && c.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let rows = json::each(sp.at("tasks"))
        .into_iter()
        .filter(|t| t.at("state").as_str() == Some("done") && filter(t));
    let rows = rows.filter(|t| {
        let commit = t.at("commit").as_str().unwrap_or("");
        let pr = json::text_at(t, "pr_repo");
        sha(commit) && nm(if pr.is_empty() { repo } else { &pr }) == nm(repo)
    });
    let rows: Vec<String> = rows
        .map(|t| {
            format!(
                "{}={}",
                json::or_alt(t.at("id"), "-"),
                t.at("commit").text()
            )
        })
        .collect();
    rows.join(" ")
}

/// Epic rows closed on landed work alone, not on proof of their outcome: the window's done rows whose
/// id the project's stats list as an epic with `verified: false`, comma-separated. Err where the jq it
/// replaced failed: then no early cut.
pub(super) fn unverified(
    stats: &Value,
    sp: &Value,
    profile: &str,
    name: &str,
) -> Result<String, ()> {
    let mut ep: Vec<(String, &Value)> = vec![];
    for s in stats.items() {
        let (p, n) = (
            json::index(s, "profile").map_err(drop)?,
            json::index(s, "name").map_err(drop)?,
        );
        if p.as_str() != Some(profile) || n.as_str() != Some(name) {
            continue;
        }
        for e in json::each(json::index(s, "epics").map_err(drop)?) {
            let id = json::index(e, "id").map_err(drop)?;
            ep.push((id.text(), e.at("verified")));
        }
    }
    let tasks = match sp.at("tasks") {
        t @ (Value::Arr(_) | Value::Obj(_)) => json::each(t),
        _ => return Err(()),
    };
    let mut ids = vec![];
    for t in tasks {
        if json::index(t, "state").map_err(drop)?.as_str() != Some("done") {
            continue;
        }
        let id = match t.at("id") {
            Value::Null => continue,
            Value::Str(s) => s,
            _ => return Err(()),
        };
        let v = ep.iter().rev().find(|(k, _)| k == id).map(|(_, v)| *v);
        if v == Some(&Value::Bool(false)) {
            ids.push(id.as_str());
        }
    }
    Ok(ids.join(", "))
}

/// The window's cut time: its `cut`, else its `due` (a bare day takes the config's cut_hour), empty
/// when it has none. Err is a time not of the zero-padded local minute's shape, which a string compare
/// against NOW cannot read.
pub(super) fn cut_time(sp: &Value, hour: &Value) -> Result<String, String> {
    let shape = |s: &str, p: &str| {
        s.len() == p.len()
            && s.bytes().zip(p.bytes()).all(|(c, m)| {
                if m == b'd' {
                    c.is_ascii_digit()
                } else {
                    c == m
                }
            })
    };
    let mut at = json::text_at(sp, "cut");
    if at.is_empty() {
        at = json::text_at(sp, "due");
    }
    if shape(&at, "dddd-dd-dd") {
        at = format!("{at}T{}", hour.text());
    }
    if at.is_empty() || shape(&at, "dddd-dd-ddTdd:dd") {
        Ok(at)
    } else {
        Err(at)
    }
}

/// What the window rule reads of a window: its committed and closed-uncommitted counts (as JSON), its
/// open rows (count and listing), ` (#urgent: ids)` for its open #urgent rows, and the `id=commit` fixes
/// a patch cut ships.
struct Tally {
    committed: String,
    closed: String,
    n_open: usize,
    open_rows: String,
    tagged: String,
    fixes: String,
}

impl Tally {
    /// The tally of window SP, whose fixes landed in REPO.
    fn of(sp: &Value, repo: &str) -> Tally {
        let open: Vec<&Value> = json::each(sp.at("tasks"))
            .into_iter()
            .filter(|t| matches!(t.at("state").as_str(), Some("open" | "doing")))
            .collect();
        let rows = open.iter().map(|t| {
            let (id, state) = (json::or_alt(t.at("id"), "-"), t.at("state").text());
            format!("  {id} [{state}] {}", t.at("text").text())
        });
        let urgent: Vec<String> = open
            .iter()
            .filter(|t| t.at("priority").as_str() == Some("urgent"))
            .map(|t| json::join_cell(t.or("id", t.at("text"))))
            .collect();
        Tally {
            committed: json::num(sp.at("tasks").len()),
            // The version's closed rows the window does not hold: work that closed before its snapshot.
            closed: sp.at("closed_uncommitted").to_json(),
            n_open: open.len(),
            open_rows: rows.collect::<Vec<_>>().join("\n"),
            tagged: if urgent.is_empty() {
                String::new()
            } else {
                format!(" (#urgent: {})", urgent.join(", "))
            },
            // Closed #urgent rows that entered after the window opened: the fixes a patch cut ships.
            fixes: landed_rows(sp, repo, |t| {
                t.at("interrupt") == &Value::Bool(true)
                    && t.at("priority").as_str() == Some("urgent")
            }),
        }
    }
}

impl Cut {
    /// Read the project's open window and cut, hold or say why not. True when promote follows.
    pub(super) fn window(&mut self) -> bool {
        let Some(sp) = self.open_window() else {
            return true;
        };
        let nv = self.nv();
        let t = Tally::of(&sp, &self.repo);
        // Epic rows closed on landed work alone, not on proof of their outcome, keep an early cut off.
        let Ok(unverified) = unverified(&self.stats, &sp, &self.profile, &self.name) else {
            self.fail(&format!(
                "{nv}: cannot read its epics' proof from the stats, so no early cut"
            ));
            return false;
        };
        let at = match cut_time(&sp, self.cfg.at("cut_hour")) {
            Ok(at) => at,
            Err(at) => {
                self.fail(&format!("{nv}: cut time '{at}' is not YYYY-MM-DD[THH:MM]"));
                return false;
            }
        };
        // The rows a cut before its time is made for, which on_main wants on OWNER_BRANCH. At its time none hold it.
        self.need.clear();
        self.decide(&sp, &t, &unverified, &at);
        true
    }

    /// The project's window for its open version, with `profile` and `ver` set; None when it has
    /// none (said, or failed while opening one), so nothing cuts.
    fn open_window(&mut self) -> Option<Value> {
        let name = self.name.clone();
        // `.windows`, not `.sprints`: every project's open window, focus or not. `.sprints` lists a
        // #prio/focus project's alone, so a project out of focus went uncut (ar-6978).
        let first = json::each(self.board.at("windows"))
            .into_iter()
            .find(|w| w.at("project").as_str() == Some(&name))
            .map(|w| json::text_at(w, "profile"));
        self.profile = match first.filter(|p| !p.is_empty()) {
            Some(p) => p,
            None => self.open_missing_window()?,
        };
        let args = [
            "notes",
            "--profile",
            &self.profile,
            "projects",
            "--version-of",
            &name,
        ];
        self.ver = trim(&run(&args, &Opt::quiet()).out);
        let sp = json::each(self.board.at("windows")).into_iter().find(|w| {
            w.at("project").as_str() == Some(&name) && w.at("version").as_str() == Some(&self.ver)
        });
        if sp.is_none() {
            let v = if self.ver.is_empty() { "?" } else { &self.ver };
            say(&format!(
                "{name}: open version {v} has no window, nothing to cut"
            ));
        }
        sp.cloned()
    }

    /// The window rule on the window SP, its tally T, its epics closed without proof (UNVERIFIED) and
    /// its cut time AT: cut on time, early or as a patch, or say why not yet.
    fn decide(&mut self, sp: &Value, t: &Tally, unverified: &str, at: &str) {
        let (nv, committed, closed, n_open) = (self.nv(), &t.committed, &t.closed, t.n_open);
        let due = !at.is_empty() && self.now.as_str() >= at;
        let when = if at.is_empty() { "no cut time" } else { at };
        let carried = format!("carried to the next sprint:\n{}\n", t.open_rows);
        let carry = || {
            if n_open > 0 {
                fleet_base::text::say(&carried);
            }
        };
        if committed == "0" && closed == "0" {
            say(&format!("{nv}: the window commits no rows, nothing to cut"));
        } else if committed == "0" {
            // The snapshot is the score, never the gate on what ships: a version whose rows closed
            // before it was recorded cuts at its cut time, never early, so a fresh empty window does
            // not cut on its first closed row. Why: black-dev v1.0.3 recorded an empty window over 69
            // done rows (ar-8891).
            if due {
                self.cut_release(&format!(
                    "on time: cut time {at}, no row committed, {closed} closed in the version"
                ));
            } else {
                say(&format!("{nv}: not ready: the window commits no rows, {closed} closed in the version; cuts at {when}"));
            }
        } else if n_open == 0 && unverified.is_empty() {
            if !due {
                self.need = landed_rows(sp, &self.repo, |_| true);
            }
            self.cut_release(&format!("early: all {committed} committed rows closed"));
        } else if t.tagged.is_empty() && !t.fixes.is_empty() && self.patch_ready(&t.fixes) {
            if !due {
                self.need.clone_from(&t.fixes);
            }
            let ids: Vec<&str> = t.fixes.split(' ').map(|f| key_value(f).0).collect();
            self.cut_release(&format!(
                "patch: #urgent fix(es) {} on a green full run, carrying {n_open} open row(s)",
                ids.join(" ")
            ));
            carry();
        } else if due {
            // On time no row holds the cut, an #urgent one included: it carries, and ships in the next
            // cut. Why: an #urgent row stuck in review held v0.5.5 for a day and parked the board (2026-11-22).
            let tagged = &t.tagged;
            self.cut_release(&format!(
                "on time: cut time {at}, carrying {n_open} open row(s){tagged}"
            ));
            carry();
        } else if n_open == 0 {
            say(&format!("{nv}: not ready: every row closed, but epic(s) {unverified} closed without proof of the outcome; cuts at {when}"));
        } else {
            let tagged = &t.tagged;
            say(&format!("{nv}: not ready: {n_open} of {committed} committed rows open{tagged}; cuts at {when}"));
            fleet_base::text::say(format!("{}\n", t.open_rows));
        }
    }

    /// A project with no window on the board gets its open version's window recorded (`notes projects
    /// --commit` with no hours: due its last cut plus the cadence, the record a cut makes for the next
    /// version) and the board re-read; Some is the window's profile. Only a cut opens the next window,
    /// so a project whose last cut came before it had one waited on a cut that never came
    /// (kenneth-black-portfolio and bnb-studios, uncut since 2026-11, ar-9113). Fails, cutting
    /// nothing, when it cannot open one.
    fn open_missing_window(&mut self) -> Option<String> {
        let name = self.name.clone();
        let entry = self
            .stats
            .items()
            .iter()
            .find(|s| s.at("name").as_str() == Some(&name));
        let p = entry
            .map(|s| json::text_at(s, "profile"))
            .unwrap_or_default();
        if p.is_empty() {
            say(&format!(
                "{name}: no window on the board and no stats to open one from, nothing to cut"
            ));
            return None;
        } else if self.dry {
            say(&format!(
                "{name}: no window on the board, would open its window, nothing to cut"
            ));
            return None;
        }
        let o = Opt {
            capture_err: true,
            ..Opt::default()
        };
        let r = run(
            &["notes", "--profile", &p, "projects", "--commit", &name],
            &o,
        );
        let out = trim(&if r.ok() {
            r.err.clone() + &r.out
        } else {
            r.out.clone() + &r.err
        });
        let last = out.rsplit('\n').next().unwrap_or("");
        if !r.ok() {
            self.fail(&format!("{name}: no window on the board, and notes projects --commit could not open one: {last}"));
            return None;
        }
        self.log(&format!(
            "{name}: no window on the board, opened one: {last}"
        ));
        match notes_json(&["board", "--json"], false) {
            Some(b) => self.board = b,
            None => {
                self.board = Value::Null;
                self.fail(&format!(
                    "{name}: notes board --json gave no board after opening its window"
                ));
                return None;
            }
        }
        Some(p)
    }
}
