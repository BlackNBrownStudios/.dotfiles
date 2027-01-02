//! The shepherd ledger and the session labels: which fact a session was nudged for and which went to
//! the human (one file per session id in the ledger dir), the one close claim a session is sent
//! (`.closed/<sid>`), the append-only claim log (`nudges.jsonl`), and the labels a human or a
//! session sets (`labels/<sid>`, one per line). The shepherd's own verbs claim through `Ctx::marks`, and
//! fleet-sessions, which reads them into its rows, through `Conf::ledger`.
//!
//! Labels say what git, gh and the transcript cannot: a human's `manual` (the shepherd
//! leaves that session alone and never closes it; `label self` cannot set it), a session's own
//! `stay` on the human's order to stay open (wind-down step 0, coordinate; it keeps until quiet
//! FLEET_CHAT_CLOSE_H), a session's own `quality:<step>` while a cleanup pass runs, or
//! `shepherd` on the fleet-shepherd pass itself, which is listed but left out of every count.
//! One file per session id, one label per line. Stages are derived every pass, never stored.
//!
//! mark <sid> <fact>: the claim on a nudge, taken before the message goes out. Exit 1 when the fact
//! is already nudged, whichever pass nudged it, and the ledger is left as it is (a second mark would
//! clear the escalation the first one earned).
//! mark_close(sid): the claim on the close, which only fleet-shepherd's close_sample sends (it
//! types /wind-down auto). A session is sent one for good: a coordinator that worked again after
//! /wind-down and went DONE again was typed the same close every half hour (2026-11-17:
//! hub/dotfiles:1, four times in 90 minutes). `.closed/<sid>` is the claim, apart from the fact
//! ledger: a LANDED or STALLED message held unseen for a session in another permission mode
//! (2026-11-18: hub/dotfiles:4 and :8) marked that fact, and a close keyed on it was never typed.
//! The row's `close_sent` reads the claim, and a DONE or CHAT row with one reads nudged (collect),
//! so it is escalated once if it stays.
//!
//! Every claim mark takes, one JSON line each, never rewritten: the ledger keeps only a session's
//! last fact and watch.log is keyed by tmux window, so whether a nudge moved its session (judge-eval,
//! judges.md) needs this. A `*.jsonl` in the store, so store-sync merges two machines' lines as a union.

use crate::read_text as read;
use agent_core::files;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The ledger sweep's keep in days: `FLEET_LEDGER_KEEP_D`, else defaults.conf (ar-10961).
pub fn keep_d() -> Result<i64, String> {
    days(&super::conf::value("FLEET_LEDGER_KEEP_D"))
}

/// [`keep_d`] of the conf's value `v`.
fn days(v: &str) -> Result<i64, String> {
    v.trim().parse().ok().filter(|n| *n > 0).ok_or(format!(
        "prune-ledger: FLEET_LEDGER_KEEP_D {v:?} is not a whole number above 0"
    ))
}

/// `keep_d` for a prune: a keep that is not a number is said and None, which sweeps the labels alone.
pub(crate) fn keep_d_or_say() -> Option<i64> {
    keep_d()
        .map_err(|why| {
            fleet_base::call::say(
                "fleet-sessions",
                &format!("{why}; no nudge entry or claim pruned"),
            )
        })
        .ok()
}

/// A refused call: the exit code the bash function returned, and its line for stderr.
#[derive(Debug, PartialEq)]
pub struct Refused(pub i32, pub String);

fn refused(code: i32, msg: impl Into<String>) -> Refused {
    Refused(code, msg.into())
}

/// The ledger's files and the state document (conf.rs).
pub struct Ledger<'a> {
    pub dir: &'a Path,
    pub closed: &'a Path,
    pub nudges: &'a Path,
    pub labels: &'a Path,
    pub state: &'a Path,
}

/// `<dir>/<name>` as the shell writes `"$DIR/$name"`: a name that opens with `/` stays under `dir`.
fn under(dir: &Path, name: &str) -> PathBuf {
    PathBuf::from(format!("{}/{name}", dir.display()))
}

fn valid_sid(sid: &str) -> Result<(), Refused> {
    if sid.is_empty() || sid.contains('/') || sid == "." || sid == ".." {
        Err(refused(2, "fleet-sessions: bad session id"))
    } else {
        Ok(())
    }
}

/// The lines of `text` as `grep`, `sed` and `paste` read them: a last line with no newline counts.
fn lines(text: &str) -> Vec<&str> {
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect()
}

/// What "the same fact" means. A DONE or LANDED fact is one fact while the session stays so, its
/// tail shrinking as its queued phases start (2026-11-07, ar-1576); a NEEDS fact drops the branch
/// and head, since the ask still waits whatever the session pushes (ar-233), but keeps a conflict's merge base; a NIGHTLY fact drops
/// pr_stuck's newest run id, which each PR the workflow fails to start on moves (ar-9632).
pub fn fact_key(fact: &str) -> String {
    let key = if fact.starts_with("DONE ") {
        "DONE".to_string()
    } else if fact.starts_with("LANDED ") {
        "LANDED".to_string()
    } else if fact.starts_with("NEEDS ") {
        // A conflict beside the ask keeps its merge base: a later base is a new conflict to nudge (ar-12104).
        let head = fact.split(" @").next().unwrap_or_default();
        match fact
            .rfind(" base ")
            .filter(|_| head.ends_with("conflicts with its base branch"))
        {
            Some(i) => format!("{head}{}", &fact[i..]),
            None => head.to_string(),
        }
    } else if fact.starts_with("NIGHTLY ") {
        drop_newest_run(fact)
    } else {
        fact.to_string()
    };
    key.trim_end_matches('\n').to_string()
}

/// Each `(N branches), newest run M)` in `s` as `(N branches)`.
fn drop_newest_run(s: &str) -> String {
    const MID: &str = " branches, newest run ";
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find('(') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let n = tail.bytes().take_while(u8::is_ascii_digit).count();
        let after = &tail[n..];
        let run = after
            .strip_prefix(MID)
            .map(|r| r.bytes().take_while(u8::is_ascii_digit).count());
        match run {
            Some(m) if n > 0 && m > 0 && after[MID.len() + m..].starts_with(')') => {
                out.push_str(&format!("({} branches)", &tail[..n]));
                rest = &after[MID.len() + m + 1..];
            }
            _ => {
                out.push('(');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether `fact` is the one `was` claimed: the same key, or a nightly red that shrank.
fn same_fact(was: &str, fact: &str) -> bool {
    fact_key(was) == fact_key(fact) || narrowed_red(was, fact)
}

/// Whether `fact` is a NIGHTLY `<repo> red: ` fact whose every red workflow, by name and red sha,
/// was in the `paged` one: once one of two paged reds clears, the other is still the paged red, not a
/// new one to hand a pass (2026-12-19: shell tests went green, `fleet-agent image @93587bfe` read
/// unpaged and was handed twice, ar-10615). Range words are left out, as `range not in clone` and
/// the suspects move with the clone; a new workflow or a new red sha is still a new fact. The
/// claim lasts until the repo reads green (release_green), so a red back later is new.
fn narrowed_red(paged: &str, fact: &str) -> bool {
    fn reds(fact: &str) -> Option<(&str, Vec<&str>)> {
        let (repo, wfs) = fact.strip_prefix("NIGHTLY ")?.split_once(" red: ")?;
        let wfs = wfs.trim_end_matches('\n').split(", ");
        Some((
            repo,
            wfs.map(|w| w.rsplit_once(" (").map_or(w, |(h, _)| h))
                .collect(),
        ))
    }
    match (reds(paged), reds(fact)) {
        (Some((was, paged)), Some((repo, now))) => {
            was == repo && now.iter().all(|w| paged.contains(w))
        }
        _ => false,
    }
}

impl Ledger<'_> {
    /// The values of the session's `<key>: ` lines, newline-joined; empty for no entry.
    fn entry_values(&self, sid: &str, key: &str) -> String {
        let prefix = format!("{key}: ");
        read(under(self.dir, sid))
            .map(|t| {
                lines(&t)
                    .iter()
                    .filter_map(|l| l.strip_prefix(prefix.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }

    /// Whether this fact was already nudged for this session.
    pub fn nudged(&self, sid: &str, fact: &str) -> bool {
        same_fact(&self.entry_values(sid, "fact"), fact)
    }

    /// Whether this fact is already on the human's list.
    pub fn escalated(&self, sid: &str, fact: &str) -> bool {
        same_fact(&self.entry_values(sid, "escalated"), fact)
    }

    /// Set one key, keep the other. A new nudge clears an escalation, except a NEEDS one: the ask
    /// still waits while the session works on, so an overdue nudge to it keeps the page sent once;
    /// release_left drops it when the session leaves NEEDS.
    fn write(&self, sid: &str, key: &str, fact: &str, now: i64) -> Result<(), Refused> {
        valid_sid(sid)?;
        if key == "escalated" {
            self.still_needs(sid, fact)?;
        }
        let keep = match key {
            "escalated" => "fact: ",
            _ => "escalated: NEEDS ",
        };
        let old = read(under(self.dir, sid)).unwrap_or_default();
        let mut body: String = lines(&old)
            .iter()
            .filter(|l| l.starts_with(keep))
            .map(|l| format!("{l}\n"))
            .collect();
        body.push_str(&format!("{key}: {fact}\nat: {}\n", clock::local_is(now)));
        fs::create_dir_all(self.dir)
            .and_then(|()| files::replace(&under(self.dir, sid), &body))
            .map_err(|e| {
                refused(
                    1,
                    format!(
                        "fleet-sessions: could not write {}/{sid}: {e}",
                        self.dir.display()
                    ),
                )
            })
    }

    /// A NEEDS fact goes on the human's list only while the state document's row still reads it. A
    /// pass acts on a due line minutes after `check` printed it: on 2026-12-21 a permission dialog
    /// timed out in between, the pass escalated the old line, saw the session waiting on its own
    /// subagent and reported a false NEEDS (ar-11109). A session with no row has ended: refused too.
    /// No readable document refuses nothing.
    fn still_needs(&self, sid: &str, fact: &str) -> Result<(), Refused> {
        if !fact.starts_with("NEEDS ") {
            return Ok(());
        }
        let Some(doc) = read(self.state).and_then(|t| json::parse(&t)) else {
            return Ok(());
        };
        let rows = doc.at("sessions").items();
        let now_reads = match rows
            .iter()
            .find(|r| r.at("session_id").as_str() == Some(sid))
        {
            Some(row) if same_fact(row.at("fact").as_str().unwrap_or_default(), fact) => {
                return Ok(())
            }
            Some(row) => ["bucket", "reason"]
                .map(|k| row.at(k).as_str().unwrap_or("-"))
                .join(" "),
            None => "no row".into(),
        };
        Err(refused(
            1,
            format!(
                "fleet-sessions: {sid} no longer reads that NEEDS, it reads {now_reads}: nothing to escalate"
            ),
        ))
    }

    /// Append one claim to the log, with the row's target, project and bucket from the latest state
    /// document (null for a row it no longer lists, or an unreadable one). A failed append is
    /// reported and leaves the claim standing: the message still goes out.
    fn log(&self, sid: &str, kind: &str, fact: &str, now: i64) {
        let doc = read(self.state).and_then(|t| json::parse(&t));
        let row = doc
            .as_ref()
            .and_then(|d| {
                d.at("sessions")
                    .items()
                    .iter()
                    .find(|r| r.at("session_id").as_str() == Some(sid))
            })
            .unwrap_or(&Value::Null);
        let fact = match fact {
            "" => Value::Null,
            f => Value::Str(f.into()),
        };
        let line = Value::obj(vec![
            ("at", Value::Str(clock::local_is(now))),
            ("sid", Value::Str(sid.into())),
            ("kind", Value::Str(kind.into())),
            ("fact", fact),
            ("target", row.at("target").clone()),
            ("project", row.at("project").clone()),
            ("bucket", row.at("bucket").clone()),
        ]);
        let ok = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.nudges)
            .and_then(|mut f| f.write_all(format!("{}\n", line.to_json()).as_bytes()));
        if ok.is_err() {
            eprintln!(
                "fleet-sessions: could not append the {kind} for {sid} to {}",
                self.nudges.display()
            );
        }
    }

    /// Hold `<ledger>/mark.lock` for the life of the returned file: every claim is taken under it.
    fn lock(&self) -> Result<fs::File, Refused> {
        let p = self.dir.join("mark.lock");
        fs::create_dir_all(self.dir)
            .and_then(|()| agent_core::files::flock(&p))
            .map_err(|e| refused(1, format!("fleet-sessions: {}: {e}", p.display())))
    }

    /// The claim on a nudge, taken before the message goes out. Refused (1) when the fact is already
    /// nudged, whichever pass nudged it, and the ledger is left as it is.
    pub fn mark(&self, sid: &str, fact: &str, now: i64) -> Result<(), Refused> {
        valid_sid(sid)?;
        let _held = self.lock()?;
        if self.nudged(sid, fact) {
            return Err(refused(
                1,
                format!("fleet-sessions: {sid} already nudged for this fact"),
            ));
        }
        self.write(sid, "fact", fact, now)
            .map_err(|Refused(_, m)| refused(1, m))?;
        self.log(sid, "nudge", fact, now);
        Ok(())
    }

    /// The claim on the close: one per session for good.
    pub fn mark_close(&self, sid: &str, now: i64) -> Result<(), Refused> {
        valid_sid(sid)?;
        let mk = fs::create_dir_all(self.closed);
        let _held = self.lock()?;
        mk.map_err(|e| refused(1, format!("fleet-sessions: {}: {e}", self.closed.display())))?;
        let claim = under(self.closed, sid);
        if claim.exists() {
            return Err(refused(
                1,
                format!("fleet-sessions: {sid} already sent its close nudge"),
            ));
        }
        fs::write(&claim, "")
            .map_err(|e| refused(1, format!("fleet-sessions: {}: {e}", claim.display())))?;
        self.log(sid, "close", "", now);
        Ok(())
    }

    /// Give back a close nothing was typed into, logged as close-released.
    pub fn mark_release(&self, sid: &str, now: i64) -> Result<(), Refused> {
        valid_sid(sid)?;
        let claim = under(self.closed, sid);
        if !claim.exists() {
            return Ok(());
        }
        let _held = self.lock()?;
        match fs::remove_file(&claim) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(refused(
                1,
                format!("fleet-sessions: {}: {e}", claim.display()),
            )),
            _ => {
                self.log(sid, "close-released", "", now);
                Ok(())
            }
        }
    }

    /// Put the fact on the human's list; a finding that went to the human is also a page on its
    /// episode in `bench` (the bench store), so `fleet-bench loop` tells a page from an act. That
    /// response is best effort.
    pub fn escalate(&self, sid: &str, fact: &str, bench: &Path, now: i64) -> Result<(), Refused> {
        self.write(sid, "escalated", fact, now)?;
        if let Some(key) = human_finding(sid, fact) {
            let _ = crate::bench_store::respond_in(bench, now, key, "shepherd", "paged", "");
        }
        Ok(())
    }

    /// Drop the NIGHTLY entry, nudge and page, of each `main-<slug>` id (health::green_mains: a repo
    /// whose main read green this pass), so a red back later is a new fact, even at a sha a
    /// scheduled run tests again (ar-10615).
    pub fn release_green(&self, sids: &[String]) {
        for sid in sids.iter().filter(|s| s.starts_with("main-")) {
            let p = under(self.dir, sid);
            if valid_sid(sid).is_err() {
                continue;
            }
            if let Err(e) = fs::remove_file(&p) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("fleet-sessions: could not release {}: {e}", p.display());
                }
            }
        }
    }

    /// For each row (bucket, target, sid, tab-separated) of a session that left NEEDS, drop its NEEDS
    /// escalation, so its next ask pages once. Its nudge and its close claim stay.
    pub fn release_left(&self, rows: &str) {
        for row in rows.lines() {
            let f: Vec<&str> = row.split('\t').filter(|s| !s.is_empty()).collect();
            let (Some(&b), Some(&sid)) = (f.first(), f.get(2)) else {
                continue;
            };
            let p = under(self.dir, sid);
            if b == "NEEDS" || valid_sid(sid).is_err() || !p.is_file() {
                continue;
            }
            let Some(text) = read(&p) else { continue };
            if !lines(&text)
                .iter()
                .any(|l| l.starts_with("escalated: NEEDS "))
            {
                continue;
            }
            let body: String = text
                .split_inclusive('\n')
                .filter(|l| !l.starts_with("escalated: NEEDS "))
                .collect();
            if let Err(e) = files::replace(&under(self.dir, sid), &body) {
                eprintln!("fleet-sessions: could not release {}: {e}", p.display());
            }
        }
    }

    fn label_lines(&self, sid: &str) -> Vec<String> {
        read(under(self.labels, sid))
            .map(|t| lines(&t).iter().map(|l| l.to_string()).collect())
            .unwrap_or_default()
    }

    /// The session's labels, comma-joined in the order set, or `-`.
    pub fn labels_of(&self, sid: &str) -> String {
        match self.label_lines(sid).join(",") {
            l if l.is_empty() => "-".into(),
            l => l,
        }
    }

    /// Add (`+name`), remove (`-name`) or flip (`^name`) labels, then the session's labels. `manual`
    /// is the human's and never expires, so `label self` may not add it: a session held open on the
    /// human's order takes `stay` (ar-4124). A session that left the fleet is named by its full id
    /// and takes only `-name`: the shepherd lets a gone coordinator go by removing its label, so
    /// the coordinator-gone watch clears on that decision, not at the 24h prune (ar-10529). Ops
    /// before a bad one stay applied.
    pub fn label(&self, who: &str, ops: &[String], live: &Live) -> Result<String, Refused> {
        if who.is_empty() {
            return Err(refused(
                2,
                "usage: fleet-sessions label <who> [+name|-name|^name ...]",
            ));
        }
        if who == "self" && ops.iter().any(|o| o == "+manual" || o == "^manual") {
            return Err(refused(2, "fleet-sessions: manual is the human's label; a session held open on the human's order takes +stay"));
        }
        let sid = match live.resolve(who) {
            Ok(s) => s,
            Err(_) if self.gone_labelled(who) => {
                if let Some(op) = ops.iter().find(|o| !o.starts_with('-')) {
                    return Err(refused(2, format!("fleet-sessions: {who} left the fleet; a gone session takes only -name, got '{op}'")));
                }
                who.to_string()
            }
            Err(e) => return Err(e),
        };
        valid_sid(&sid)?;
        let io = |e: std::io::Error| {
            refused(1, format!("fleet-sessions: {}: {e}", self.labels.display()))
        };
        fs::create_dir_all(self.labels).map_err(io)?;
        for op in ops {
            let name = op.get(1..).filter(|_| op.starts_with(['+', '^', '-']));
            let Some(name) = name.filter(|n| label_name(n)) else {
                return Err(refused(2, format!("fleet-sessions: label ops are +name, -name or ^name ([A-Za-z0-9:._-]), got '{op}'")));
            };
            let have = self.label_lines(&sid);
            let add =
                op.starts_with('+') || (op.starts_with('^') && !have.iter().any(|l| l == name));
            let mut body: String = have
                .iter()
                .filter(|l| *l != name)
                .map(|l| format!("{l}\n"))
                .collect();
            if add {
                body.push_str(&format!("{name}\n"));
            }
            if body.is_empty() {
                match fs::remove_file(under(self.labels, &sid)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(e)),
                    _ => {}
                }
            } else {
                files::replace(&under(self.labels, &sid), &body).map_err(io)?;
            }
        }
        if !ops.is_empty() {
            self.tmux_labels(&sid);
        }
        Ok(self.labels_of(&sid))
    }

    /// `who` is the full id of a session with a label file: one no live row names still has labels.
    fn gone_labelled(&self, who: &str) -> bool {
        who != "self"
            && !who.starts_with('.')
            && valid_sid(who).is_ok()
            && under(self.labels, who).is_file()
    }

    /// Put one session's labels on its tmux window now, so a change made from agent-panel shows on
    /// its relaunch instead of at the next tick. A session too new for the state document gets them
    /// at the next tick.
    fn tmux_labels(&self, sid: &str) {
        let doc = read(self.state).and_then(|t| json::parse(&t));
        let target = doc.as_ref().and_then(|d| {
            d.at("sessions")
                .items()
                .iter()
                .find(|r| r.at("session_id").as_str() == Some(sid))
                .map(|r| r.at("target").text())
        });
        let Some((server, win)) = target.as_deref().and_then(|t| t.split_once('/')) else {
            return;
        };
        if !win.contains(':') {
            return;
        }
        let l = self.label_lines(sid).join(",");
        let t = format!("={win}");
        let mut cmd = Command::new("tmux");
        cmd.args(["-L", server]);
        if l.is_empty() {
            cmd.args(["set-option", "-wqu", "-t", &t, "@fleet_labels"]);
        } else {
            cmd.args(["set-option", "-wq", "-t", &t, "@fleet_labels", &l]);
        }
        let _ = fleet_base::status(
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
        );
    }

    /// The tick's sweep over what the ledger keeps per session: a session with a row in `cells` (its
    /// first tab field) keeps its files. Its labels and nudge entry are touched, so their mtime is when a
    /// tick last saw it; its close claim is not, since the shepherd times the window close from the
    /// claim's mtime (close.rs WINDOW), and a touch each tick put that off for good (ar-11124). A label
    /// file unseen `grace_h` hours is removed: the grace, not one pass, decides, as a reboot or a
    /// partial read reads no rows for a while, and neither may take a `manual` hold (ar-4148). A
    /// nudge entry (`<dir>/<sid>`) unseen `keep_d` days, or a gone session's close claim
    /// (`.closed/<sid>`) made that long ago, is removed too: nothing reads a gone session's claims,
    /// and 3017 entries and 2104 claims had built up since 2026-11 (ar-10961). Only a session id's name is judged there, since the dir also holds the
    /// logs and the finding and repo keys release_green and release_left own. With no `keep_d` (an
    /// unreadable setting) only the labels are swept.
    pub fn prune_ledger(&self, cells: &Path, grace_h: i64, keep_d: Option<i64>, now: i64) {
        let seen: HashSet<String> = read(cells)
            .map(|t| {
                lines(&t)
                    .iter()
                    .map(|l| l.split('\t').next().unwrap_or_default().to_string())
                    .collect()
            })
            .unwrap_or_default();
        sweep(self.labels, &seen, true, now - grace_h * 3600, |n| {
            !n.starts_with('.')
        });
        if let Some(keep_d) = keep_d {
            let cut = now - keep_d * 86400;
            sweep(self.dir, &seen, true, cut, session_id);
            sweep(self.closed, &seen, false, cut, session_id);
        }
    }
}

/// Keep each file `judged` names in `dir` that `seen` holds, touched when `touch`, and remove each
/// other one last modified before `cut` (epoch seconds).
fn sweep(dir: &Path, seen: &HashSet<String>, touch: bool, cut: i64, judged: fn(&str) -> bool) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let p = e.path();
        if !judged(&name) || !p.is_file() {
            continue;
        }
        if seen.contains(&name) {
            if touch {
                let _ = fs::OpenOptions::new()
                    .append(true)
                    .open(&p)
                    .and_then(|f| f.set_modified(std::time::SystemTime::now()));
            }
            continue;
        }
        let m = fs::metadata(&p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        if m.is_some_and(|m| m < cut) {
            let _ = fs::remove_file(&p);
        }
    }
}

/// A session id as Claude and Codex write one: 8-4-4-4-12 hex digits.
pub(crate) fn session_id(n: &str) -> bool {
    let b = n.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// `[A-Za-z0-9][A-Za-z0-9:._-]*`
fn label_name(n: &str) -> bool {
    let ok = |c: char| c.is_ascii_alphanumeric() || ":._-".contains(c);
    n.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && n.chars().all(ok)
}

/// What names a live session: the rows `agent-panel list --json` prints, and this process's tmux
/// pane and session id.
pub struct Live {
    pub rows: Vec<Value>,
    pub tmux: Option<String>,
    pub tmux_pane: Option<String>,
    pub env_sid: Option<String>,
}

impl Live {
    /// The rows from `panel list --json` and the identity from the environment. A list that does
    /// not parse whole reads as none, as jq's `[inputs]` did.
    pub fn read(panel: &str) -> Live {
        let out = fleet_base::output(
            Command::new(panel)
                .args(["list", "--json"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
        let rows = json::stream(&out)
            .map(|r| r.map(|(v, _)| v))
            .collect::<Result<Vec<_>, _>>()
            .unwrap_or_default();
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Live {
            rows,
            tmux: env("TMUX"),
            tmux_pane: env("TMUX_PANE"),
            env_sid: env("CLAUDE_CODE_SESSION_ID"),
        }
    }

    /// A session id for `who`. `self` is the live session in this tmux pane (`<server>/$TMUX_PANE`),
    /// else the live row carrying CLAUDE_CODE_SESSION_ID; outside tmux the env id is the only
    /// identity. Not the env id first inside tmux: it can differ from the transcript id the row
    /// carries, and a label filed under it lands on no row (ar-4148). Anything else matches a live
    /// session's id, target (lab/s1:1), tmux target (s1:1) or tmux session (s1), else the one live id
    /// it starts, 8 characters or more (the short id the list views print).
    pub fn resolve(&self, who: &str) -> Result<String, Refused> {
        let (hits, pane) = if who == "self" {
            let (Some(tmux), Some(tp)) = (&self.tmux, &self.tmux_pane) else {
                return self.env_sid.clone().ok_or(refused(
                    2,
                    "fleet-sessions: self needs a tmux pane or CLAUDE_CODE_SESSION_ID",
                ));
            };
            let socket = tmux.split(',').next().unwrap_or_default();
            let server = Path::new(socket)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let pane = format!("{server}/{tp}");
            (self.in_pane(&pane), pane)
        } else {
            (self.named(who)?, String::new())
        };
        match hits.first().map(|r| r.at("session_id").text()) {
            Some(s) if !s.is_empty() => Ok(s),
            _ => Err(refused(
                2,
                format!(
                    "fleet-sessions: no live session matches '{}'",
                    if pane.is_empty() { who } else { &pane }
                ),
            )),
        }
    }

    /// The rows in `pane`, else the one carrying this process's session id.
    fn in_pane(&self, pane: &str) -> Vec<&Value> {
        let by_pane: Vec<&Value> = self
            .rows
            .iter()
            .filter(|r| r.at("pane").as_str() == Some(pane))
            .collect();
        if !by_pane.is_empty() {
            return by_pane;
        }
        self.rows
            .iter()
            .filter(|r| {
                self.env_sid.is_some() && r.at("session_id").as_str() == self.env_sid.as_deref()
            })
            .collect()
    }

    /// The rows `who` names, else the one whose id it starts (8 characters or more); two such
    /// rows are refused.
    fn named(&self, who: &str) -> Result<Vec<&Value>, Refused> {
        let named: Vec<&Value> = self.rows.iter().filter(|r| names(r, who)).collect();
        if !named.is_empty() || who.chars().count() < 8 {
            return Ok(named);
        }
        let starts: Vec<&Value> = self
            .rows
            .iter()
            .filter(|r| {
                r.at("session_id")
                    .as_str()
                    .is_some_and(|s| s.starts_with(who))
            })
            .collect();
        if starts.len() > 1 {
            return Err(refused(
                2,
                format!(
                    "fleet-sessions: '{who}' starts {} live session ids; give more of it",
                    starts.len()
                ),
            ));
        }
        Ok(starts)
    }
}

/// Whether row `r` is named by `w`: its id, its target, the target past its server, or that past
/// its window.
pub(crate) fn names(r: &Value, w: &str) -> bool {
    if r.at("session_id").as_str() == Some(w) {
        return true;
    }
    let Some(t) = r.at("target").as_str() else {
        return false;
    };
    let tm = crate::text::after_slash(t);
    let sess = tm.rsplit_once(':').map_or(tm, |(s, _)| s);
    t == w || tm == w || sess == w
}

/// The finding's fact an escalation of `sid` to the human names: `<fact> human` on a `finding-`
/// id, the key its page and its runner-capacity row are recorded on.
pub fn human_finding<'a>(sid: &str, fact: &'a str) -> Option<&'a str> {
    fact.strip_suffix(" human")
        .filter(|_| sid.starts_with("finding-"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    struct Fix {
        s: Scratch,
    }

    impl Fix {
        fn new(name: &str) -> Fix {
            Fix {
                s: Scratch::new(name),
            }
        }
        fn paths(&self) -> [PathBuf; 5] {
            let d = self.s.0.join("shepherd");
            [
                d.clone(),
                d.join(".closed"),
                d.join("nudges.jsonl"),
                d.join("labels"),
                self.s.0.join("state.json"),
            ]
        }
    }

    fn with<T>(f: &Fix, go: impl FnOnce(&Ledger) -> T) -> T {
        let [dir, closed, nudges, labels, state] = f.paths();
        go(&Ledger {
            dir: &dir,
            closed: &closed,
            nudges: &nudges,
            labels: &labels,
            state: &state,
        })
    }

    fn live(rows: &str) -> Live {
        Live {
            rows: json::stream(rows).map(|r| r.unwrap().0).collect(),
            tmux: None,
            tmux_pane: None,
            env_sid: None,
        }
    }

    const T: i64 = 1_796_731_200;

    #[test]
    fn a_fact_key_keeps_what_names_the_fact_and_drops_what_moves() {
        assert_eq!(
            fact_key("DONE clean, its next phases are queue items: p3 p4"),
            "DONE"
        );
        assert_eq!(
            fact_key("LANDED PR #9 merged, next phase: queued:p4"),
            "LANDED"
        );
        assert_eq!(
            fact_key("NEEDS 1 pending ask(s) @feat/x@0123456789ab"),
            "NEEDS 1 pending ask(s)"
        );
        // a new PR the workflow fails to start on moves the newest run, not the fact (ar-9632)
        assert_eq!(
            fact_key("NIGHTLY o PR-only workflow fails to start on PRs: Gate guard (3 branches, newest run 14)"),
            fact_key("NIGHTLY o PR-only workflow fails to start on PRs: Gate guard (3 branches, newest run 13)")
        );
        assert_eq!(
            fact_key("NIGHTLY o x (3 branches, newest run 14) y (2 branches, newest run 9)"),
            "NIGHTLY o x (3 branches) y (2 branches)"
        );
        // NEGATIVE CONTROL: a NIGHTLY fact with no run id, and a STALLED fact, are kept whole
        assert_eq!(
            fact_key("NIGHTLY o red: Tests @abcd1234 (#5)"),
            "NIGHTLY o red: Tests @abcd1234 (#5)"
        );
        assert_eq!(
            fact_key("NIGHTLY o (x branches, newest run 1)"),
            "NIGHTLY o (x branches, newest run 1)"
        );
        assert_eq!(
            fact_key("STALLED PR #9 CI red @feat/x"),
            "STALLED PR #9 CI red @feat/x"
        );
    }

    /// 2026-12-19 (ar-10615): two reds paged as one fact; shell tests went green, and the fact that
    /// was left is the paged red, not a new one to hand the 04:48 and 05:03 passes.
    #[test]
    fn a_paged_nightly_red_that_shrinks_stays_paged() {
        let f = Fix::new("ledger-narrowed");
        let sid = "main-dotfiles";
        with(&f, |l| {
            l.escalate(
                sid,
                "NIGHTLY .dotfiles red: fleet-agent image @93587bfe (7 PRs since green), shell tests @51f639bb (#6402 #6405)",
                Path::new("unused"),
                T,
            )
            .unwrap();
            assert!(l.escalated(
                sid,
                "NIGHTLY .dotfiles red: fleet-agent image @93587bfe (7 PRs since green)"
            ));
            assert!(
                l.escalated(
                    sid,
                    "NIGHTLY .dotfiles red: shell tests @51f639bb (range not in clone)"
                ),
                "range words are not the fact"
            );
            // NEGATIVE CONTROL: a new red sha, a new workflow, another repo, and a non-red NIGHTLY
            // fact are new facts
            assert!(!l.escalated(
                sid,
                "NIGHTLY .dotfiles red: fleet-agent image @f40aff09 (1 PRs since green)"
            ));
            assert!(!l.escalated(
                sid,
                "NIGHTLY .dotfiles red: fleet-agent image @93587bfe (7 PRs since green), Lint @93587bfe (#6402)"
            ));
            assert!(!l.escalated(
                sid,
                "NIGHTLY other red: fleet-agent image @93587bfe (7 PRs since green)"
            ));
            assert!(!l.escalated(
                sid,
                "NIGHTLY .dotfiles main CI unreadable (the run ledger has no fresh sync of it)"
            ));
        });
        assert!(!narrowed_red(
            "STALLED x red: a @1",
            "STALLED x red: a @1 (y)"
        ));
    }

    #[test]
    fn a_nudge_covers_a_shrunk_red_and_a_green_main_releases_its_entry() {
        let f = Fix::new("ledger-green");
        with(&f, |l| {
            // a nudge to the owners of the wide red covers the narrowed one, so no mark drops the page
            l.mark("main-o", "NIGHTLY o red: Image @a1 (#5), Tests @a1 (#5)", T)
                .unwrap();
            l.escalate(
                "main-o",
                "NIGHTLY o red: Image @a1 (#5), Tests @a1 (#5)",
                Path::new("unused"),
                T,
            )
            .unwrap();
            assert!(l.nudged("main-o", "NIGHTLY o red: Image @a1 (#5)"));
            // main reads green: the entry goes, so the same red back at that sha is new
            l.release_green(&["main-o".into(), "sid-9".into()]);
            assert!(!l.escalated("main-o", "NIGHTLY o red: Image @a1 (#5)"));
            assert!(!l.nudged("main-o", "NIGHTLY o red: Image @a1 (#5)"));
            // NEGATIVE CONTROL: only a main- entry is released
            l.escalate(
                "sid-9",
                "STALLED PR #9 CI red @feat/x",
                Path::new("unused"),
                T,
            )
            .unwrap();
            l.release_green(&["sid-9".into()]);
            assert!(l.escalated("sid-9", "STALLED PR #9 CI red @feat/x"));
        });
    }

    #[test]
    fn a_needs_conflict_fact_keeps_its_merge_base_and_drops_the_head() {
        let f = |b: &str| {
            format!("NEEDS 1 pending ask(s), PR #9 conflicts with its base branch @br base {b}")
        };
        assert_eq!(fact_key(&f("AAA")), fact_key(&f("AAA")));
        assert_ne!(fact_key(&f("AAA")), fact_key(&f("BBB")));
        assert_eq!(
            fact_key("NEEDS 1 pending ask(s) @br@abc"),
            "NEEDS 1 pending ask(s)"
        );
    }

    #[test]
    fn a_needs_nudge_keeps_its_escalation_and_a_done_claim_outlives_done() {
        let f = Fix::new("ledger-left");
        with(&f, |l| {
            // a NEEDS nudge keeps the escalation, and leaving NEEDS drops only the escalation (bd-35)
            l.escalate("sid-3", "NEEDS 1 pending ask(s)", &f.s.0.join("bench"), T)
                .unwrap();
            l.mark("sid-3", "NEEDS 1 pending ask(s) @feat/y", T)
                .unwrap();
            assert!(l.escalated("sid-3", "NEEDS 1 pending ask(s)"));
            l.release_left("WORKING\t\tt1\tsid-3\n");
            assert!(l.nudged("sid-3", "NEEDS 1 pending ask(s)"));
            assert!(!l.escalated("sid-3", "NEEDS 1 pending ask(s)"));
            // a nudge entry stays when its session leaves DONE (ar-1863)
            l.mark("sid-4", "DONE no plan open @main", T).unwrap();
            l.release_left("WORKING\t\tt1\tsid-4\n");
            assert!(l.nudged("sid-4", "DONE no plan open @main"));
        });
    }

    #[test]
    fn a_fact_is_nudged_once_and_a_new_one_clears_the_escalation_but_not_a_needs_one() {
        let f = Fix::new("ledger-mark");
        with(&f, |l| {
            assert!(!l.nudged("sid-1", "STALLED PR #9 CI red @feat/x"));
            l.mark("sid-1", "STALLED PR #9 CI red @feat/x", T).unwrap();
            assert!(l.nudged("sid-1", "STALLED PR #9 CI red @feat/x"));
            assert_eq!(
                l.mark("sid-1", "STALLED PR #9 CI red @feat/x", T),
                Err(refused(
                    1,
                    "fleet-sessions: sid-1 already nudged for this fact"
                ))
            );
            l.escalate(
                "sid-1",
                "STALLED PR #9 CI red @feat/x",
                Path::new("unused"),
                T,
            )
            .unwrap();
            assert!(l.escalated("sid-1", "STALLED PR #9 CI red @feat/x"));
            assert!(
                l.nudged("sid-1", "STALLED PR #9 CI red @feat/x"),
                "escalating keeps the nudge"
            );
            l.mark("sid-1", "STALLED PR #9 green, not merged @feat/x", T)
                .unwrap();
            assert!(
                !l.escalated("sid-1", "STALLED PR #9 CI red @feat/x"),
                "a new nudge clears it"
            );
            // a NEEDS escalation survives an overdue nudge (ar-229), and leaving NEEDS drops it
            l.escalate("sid-2", "NEEDS 1 pending ask(s)", Path::new("unused"), T)
                .unwrap();
            l.mark("sid-2", "overdue Phase 2: rollout", T).unwrap();
            assert!(l.escalated("sid-2", "NEEDS 1 pending ask(s) @feat/y"));
            l.release_left("NEEDS\tt1\tsid-2\n");
            assert!(
                l.escalated("sid-2", "NEEDS 1 pending ask(s)"),
                "still NEEDS: kept"
            );
            l.release_left("WORKING\t\tt1\tsid-2\n");
            assert!(
                !l.escalated("sid-2", "NEEDS 1 pending ask(s)"),
                "tabs collapse as read does"
            );
            assert!(
                l.nudged("sid-2", "overdue Phase 2: rollout"),
                "the nudge stays"
            );
            let at = l.entry_values("sid-2", "at");
            assert_eq!(at, clock::local_is(T));
            assert_eq!(
                l.mark("../x", "f", T),
                Err(refused(2, "fleet-sessions: bad session id"))
            );
        });
    }

    #[test]
    fn the_close_claim_is_one_per_session_and_every_claim_is_logged_with_its_row() {
        let f = Fix::new("ledger-close");
        with(&f, |l| {
            write(
                l.state,
                r#"{"sessions":[{"session_id":"sid-1","target":"lab/s1:1","project":"p","bucket":"DONE"}]}"#,
            );
            l.mark("sid-1", "DONE clean", T).unwrap();
            l.escalate("sid-1", "DONE clean", Path::new("unused"), T)
                .unwrap();
            l.mark_close("sid-1", T).unwrap();
            assert_eq!(
                l.mark_close("sid-1", T),
                Err(refused(
                    1,
                    "fleet-sessions: sid-1 already sent its close nudge"
                ))
            );
            assert!(
                l.nudged("sid-1", "DONE clean"),
                "the claim and the fact never block each other"
            );
            assert!(
                l.escalated("sid-1", "DONE clean"),
                "the claim leaves the escalation alone (ar-1848)"
            );
            l.mark_release("sid-1", T).unwrap();
            l.mark_release("sid-1", T).unwrap();
            l.mark_close("sid-gone", T).unwrap();
            let log = fs::read_to_string(l.nudges).unwrap();
            let at = clock::local_is(T);
            let want = [
                format!(
                    r#"{{"at":"{at}","sid":"sid-1","kind":"nudge","fact":"DONE clean","target":"lab/s1:1","project":"p","bucket":"DONE"}}"#
                ),
                format!(
                    r#"{{"at":"{at}","sid":"sid-1","kind":"close","fact":null,"target":"lab/s1:1","project":"p","bucket":"DONE"}}"#
                ),
                format!(
                    r#"{{"at":"{at}","sid":"sid-1","kind":"close-released","fact":null,"target":"lab/s1:1","project":"p","bucket":"DONE"}}"#
                ),
                format!(
                    r#"{{"at":"{at}","sid":"sid-gone","kind":"close","fact":null,"target":null,"project":null,"bucket":null}}"#
                ),
            ];
            assert_eq!(log.lines().collect::<Vec<_>>(), want);
        });
    }

    #[test]
    fn a_finding_escalated_to_the_human_is_paged_on_its_episode_and_no_other_is() {
        let f = Fix::new("ledger-page");
        let bench = f.s.0.join("bench");
        with(&f, |l| {
            for (sid, fact) in [
                ("finding-starved", "starved pool:other @1 human"),
                ("finding-starved", "starved pool:other @1 shepherd"),
                ("sid-2", "STALLED x human"),
            ] {
                l.escalate(sid, fact, &bench, T).unwrap();
            }
        });
        let row = r#"{"epoch":@T,"fact":"starved pool:other @1","actor":"shepherd","action":"paged","ref":""}"#;
        assert_eq!(
            fs::read_to_string(bench.join("responses.jsonl")).unwrap(),
            row.replace("@T", &T.to_string()) + "\n"
        );
    }

    #[test]
    fn labels_are_added_flipped_and_removed_and_a_bad_op_stops_the_rest() {
        let f = Fix::new("ledger-labels");
        let rows = r#"{"session_id":"a34ec339-1111","target":"lab/s1:1","pane":"lab/%3"}
{"session_id":"b0000000-2222","target":"lab/s2:4"}"#;
        with(&f, |l| {
            let lv = live(rows);
            let ops = |o: &[&str]| o.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            assert_eq!(
                l.label("s1", &ops(&["+stay", "^quality:x"]), &lv).unwrap(),
                "stay,quality:x"
            );
            assert_eq!(
                l.label("lab/s1:1", &ops(&["^quality:x"]), &lv).unwrap(),
                "stay"
            );
            assert_eq!(
                l.label("a34ec339", &[], &lv).unwrap(),
                "stay",
                "the short id the views print"
            );
            assert_eq!(
                l.label("s1", &ops(&["-stay", "+ok", "bad"]), &lv),
                Err(refused(2, "fleet-sessions: label ops are +name, -name or ^name ([A-Za-z0-9:._-]), got 'bad'"))
            );
            assert_eq!(
                l.labels_of("a34ec339-1111"),
                "ok",
                "ops before the bad one stay"
            );
            assert_eq!(l.label("s1", &ops(&["-ok"]), &lv).unwrap(), "-");
            assert!(
                !l.labels.join("a34ec339-1111").exists(),
                "an empty set leaves no file"
            );
            assert_eq!(
                l.label("self", &ops(&["+manual"]), &lv),
                Err(refused(2, "fleet-sessions: manual is the human's label; a session held open on the human's order takes +stay"))
            );
            assert_eq!(
                l.label("nobody", &ops(&["+x"]), &lv),
                Err(refused(
                    2,
                    "fleet-sessions: no live session matches 'nobody'"
                ))
            );
            assert!(
                l.label("s1", &ops(&["+-x"]), &lv).is_err(),
                "a name opens with a letter or digit"
            );
        });
    }

    #[test]
    fn self_is_the_row_in_this_pane_else_the_env_id_and_a_short_prefix_must_be_unique() {
        let rows = r#"{"session_id":"a34ec339-1","target":"lab/s1:1","pane":"lab/%3"}
{"session_id":"a34ec339-2","target":"lab/s2:1","pane":"lab/%4"}"#;
        let mut lv = live(rows);
        assert_eq!(
            lv.resolve("self"),
            Err(refused(
                2,
                "fleet-sessions: self needs a tmux pane or CLAUDE_CODE_SESSION_ID"
            ))
        );
        lv.env_sid = Some("a34ec339-2".into());
        assert_eq!(
            lv.resolve("self").unwrap(),
            "a34ec339-2",
            "outside tmux: the env id"
        );
        lv.tmux = Some("/tmp/tmux-1000/lab,123,0".into());
        lv.tmux_pane = Some("%3".into());
        assert_eq!(
            lv.resolve("self").unwrap(),
            "a34ec339-1",
            "the pane wins over the env id"
        );
        lv.tmux_pane = Some("%9".into());
        assert_eq!(
            lv.resolve("self").unwrap(),
            "a34ec339-2",
            "a pane no row holds: the env id's row"
        );
        lv.env_sid = Some("gone".into());
        assert_eq!(
            lv.resolve("self"),
            Err(refused(
                2,
                "fleet-sessions: no live session matches 'lab/%9'"
            ))
        );
        // the same pane id on another server is not this session
        lv.env_sid = None;
        lv.tmux = Some("/tmp/tmux-1000/hub,123,0".into());
        lv.tmux_pane = Some("%3".into());
        assert_eq!(
            lv.resolve("self"),
            Err(refused(
                2,
                "fleet-sessions: no live session matches 'hub/%3'"
            ))
        );
        assert_eq!(
            lv.resolve("a34ec339"),
            Err(refused(
                2,
                "fleet-sessions: 'a34ec339' starts 2 live session ids; give more of it"
            ))
        );
        assert_eq!(lv.resolve("s2:1").unwrap(), "a34ec339-2");
        // NEGATIVE CONTROL: under 8 characters is never a prefix
        assert!(lv.resolve("a34ec3").is_err());
    }

    /// Set `p`'s mtime `secs` in the past.
    fn age(p: &Path, secs: u64) {
        let t = std::time::SystemTime::now() - std::time::Duration::from_secs(secs);
        fs::OpenOptions::new()
            .append(true)
            .open(p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn the_sweep_keeps_a_seen_or_fresh_label_file_and_removes_one_unseen_past_the_grace() {
        let f = Fix::new("ledger-prune");
        with(&f, |l| {
            for sid in ["seen", "fresh", "stale"] {
                write(&l.labels.join(sid), "manual\n");
            }
            write(&l.labels.join(".tmp"), "x\n");
            for sid in ["seen", "stale", ".tmp"] {
                age(&l.labels.join(sid), 48 * 3600);
            }
            let cells = f.s.0.join("cells");
            write(&cells, "seen\tWORKING\n");
            l.prune_ledger(&cells, 24, Some(14), now());
            assert!(l.labels.join("seen").exists());
            assert!(l.labels.join("fresh").exists());
            assert!(!l.labels.join("stale").exists());
            assert!(
                l.labels.join(".tmp").exists(),
                "a dot file is not a session's"
            );
            let m = fs::metadata(l.labels.join("seen"))
                .unwrap()
                .modified()
                .unwrap();
            assert!(
                m > std::time::SystemTime::now() - std::time::Duration::from_secs(3600),
                "a seen file is touched"
            );
        });
    }

    #[test]
    fn the_sweep_removes_a_gone_sessions_nudge_entry_and_close_claim_past_keep_days_only() {
        let f = Fix::new("ledger-prune-keep");
        with(&f, |l| {
            let (seen, fresh, gone) = (
                "6139aee4-d517-40c0-8d54-5c66b698d6ae",
                "b92ceac5-044b-437a-b01d-b7658b2b22bd",
                "e771a769-45af-4e68-8e96-96ecc365031b",
            );
            let old = 15 * 86400;
            for sid in [seen, fresh, gone] {
                write(&l.dir.join(sid), "fact: DONE\n");
                write(&l.closed.join(sid), "");
            }
            // Keys that are not a session's: a finding, a repo, the logs. Never judged, however old.
            for key in ["finding-throughput-drop", "unity-core-playground", "log.md"] {
                write(&l.dir.join(key), "x\n");
                age(&l.dir.join(key), old);
            }
            for sid in [seen, gone] {
                age(&l.dir.join(sid), old);
                age(&l.closed.join(sid), old);
            }
            let cells = f.s.0.join("cells");
            write(&cells, &format!("{seen}\tWORKING\n"));
            l.prune_ledger(&cells, 24, Some(14), now());
            for d in [l.dir, l.closed] {
                assert!(d.join(seen).exists(), "a seen session keeps its claims");
                assert!(d.join(fresh).exists(), "inside keep_d stays");
                assert!(!d.join(gone).exists(), "a gone session's claims go");
            }
            let day_old = |p: PathBuf| {
                let m = fs::metadata(p).unwrap().modified().unwrap();
                m < std::time::SystemTime::now() - std::time::Duration::from_secs(86400)
            };
            assert!(!day_old(l.dir.join(seen)), "a seen nudge entry is touched");
            assert!(
                day_old(l.closed.join(seen)),
                "a seen close claim keeps the time it was made: close.rs counts from it (ar-11124)"
            );
            for key in ["finding-throughput-drop", "unity-core-playground", "log.md"] {
                assert!(l.dir.join(key).exists(), "{key} is not a session id");
            }
            // NEGATIVE CONTROL: the same gone entry inside a longer keep_d stays.
            write(&l.dir.join(gone), "fact: DONE\n");
            age(&l.dir.join(gone), old);
            l.prune_ledger(&cells, 24, Some(30), now());
            assert!(l.dir.join(gone).exists());
            // An unreadable keep (None) sweeps the labels alone.
            l.prune_ledger(&cells, 24, None, now());
            assert!(l.dir.join(gone).exists());
        });
    }

    #[test]
    fn a_session_id_is_8_4_4_4_12_hex_and_nothing_else() {
        assert!(session_id("6139aee4-d517-40c0-8d54-5c66b698d6ae"));
        assert!(!session_id("6139aee4-d517-40c0-8d54-5c66b698d6a"));
        assert!(!session_id("6139aee4_d517-40c0-8d54-5c66b698d6ae"));
        assert!(!session_id("agent-11-261115-010927"));
        assert!(!session_id("g139aee4-d517-40c0-8d54-5c66b698d6ae"));
    }

    /// ar-233: a NEEDS fact is one key across branch and head, so an escalation written with both
    /// still matches; another NEEDS reason is another fact.
    #[test]
    fn a_needs_escalation_matches_across_branch_and_head_and_no_other_needs() {
        let f = Fix::new("ledger-needs-key");
        with(&f, |l| {
            l.escalate(
                "sid-7",
                "NEEDS 1 pending ask(s) @feat/x@0123456789ab",
                Path::new("unused"),
                T,
            )
            .unwrap();
            assert!(l.escalated("sid-7", "NEEDS 1 pending ask(s)"));
            assert!(l.escalated("sid-7", "NEEDS 1 pending ask(s) @feat/y"));
            assert!(!l.escalated("sid-7", "NEEDS waiting on a prompt or permission"));
        });
    }

    /// ar-11109, 2026-12-21 dotfiles-agent-9: the dialog timed out before the pass acted on its
    /// line, and the row read WORKING. A session the document no longer lists has ended.
    #[test]
    fn a_needs_the_row_has_left_is_not_escalated() {
        let f = Fix::new("ledger-needs-left");
        let fact = "NEEDS waiting on a prompt or permission @feat/x@0123456789ab";
        with(&f, |l| {
            write(
                l.state,
                r#"{"sessions":[{"session_id":"sid-9","bucket":"WORKING","reason":"busy","fact":"WORKING busy @feat/x"}]}"#,
            );
            assert_eq!(
                l.escalate("sid-9", fact, Path::new("unused"), T),
                Err(refused(
                    1,
                    "fleet-sessions: sid-9 no longer reads that NEEDS, it reads WORKING busy: nothing to escalate"
                ))
            );
            assert!(!l.escalated("sid-9", fact));
            assert_eq!(
                l.escalate("sid-gone", fact, Path::new("unused"), T),
                Err(refused(
                    1,
                    "fleet-sessions: sid-gone no longer reads that NEEDS, it reads no row: nothing to escalate"
                ))
            );
            // CONTROL: while the row still reads it, at a newer head, it is escalated
            write(
                l.state,
                r#"{"sessions":[{"session_id":"sid-9","bucket":"NEEDS","fact":"NEEDS waiting on a prompt or permission @feat/x@ffffffffffff"}]}"#,
            );
            l.escalate("sid-9", fact, Path::new("unused"), T).unwrap();
            assert!(l.escalated("sid-9", fact));
        });
    }

    /// ar-461: an unreadable document is not a lost nudge, a log it cannot append to leaves the
    /// claim standing, and a release takes the same id check as a claim.
    #[test]
    fn a_claim_stands_without_a_readable_document_or_a_writable_log() {
        let f = Fix::new("ledger-log-gaps");
        with(&f, |l| {
            l.mark("sid-2", "STALLED PR #10 CI red @feat/y", T).unwrap();
            write(l.state, "{not json");
            l.mark("sid-3", "STALLED PR #11 CI red @feat/z", T).unwrap();
            let rows: Vec<String> = fs::read_to_string(l.nudges)
                .unwrap()
                .lines()
                .filter_map(json::parse)
                .map(|v| format!("{} {}", v.at("kind").text(), v.at("target").to_json()))
                .collect();
            assert_eq!(rows, ["nudge null", "nudge null"]);
            fs::remove_file(l.nudges).unwrap();
            fs::create_dir(l.nudges).unwrap();
            l.mark("sid-4", "STALLED PR #12 CI red @feat/w", T).unwrap();
            assert!(l.nudged("sid-4", "STALLED PR #12 CI red @feat/w"));
            let bad = Err(refused(2, "fleet-sessions: bad session id"));
            assert_eq!(l.mark_release("../x", T), bad);
            assert_eq!(l.mark_close("../x", T), bad);
        });
    }

    /// ar-10529, ffc503dc on 2026-12-18: the coordinator left the fleet, its transcript gone, and
    /// paged until the 24h prune. Its full id takes -name only, and the file goes with the last one.
    #[test]
    fn a_gone_session_takes_only_removals_and_only_by_its_full_id() {
        let f = Fix::new("ledger-gone");
        let gone = "ffc503dc-59d3-42a8-8f0c-7d6b7e13482b";
        let ops = |o: &[&str]| o.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        with(&f, |l| {
            let lv = live("");
            write(&l.labels.join(gone), "coordinator\nstay\n");
            assert_eq!(
                l.label(gone, &ops(&["+manual"]), &lv),
                Err(refused(
                    2,
                    format!("fleet-sessions: {gone} left the fleet; a gone session takes only -name, got '+manual'")
                ))
            );
            assert_eq!(l.labels_of(gone), "coordinator,stay");
            assert_eq!(l.label(gone, &ops(&["-coordinator"]), &lv).unwrap(), "stay");
            assert_eq!(l.label(gone, &ops(&["-stay"]), &lv).unwrap(), "-");
            assert!(!l.labels.join(gone).exists());
            // NEGATIVE CONTROL: with no label file the id names nothing, a short id never names a
            // gone session, and a dot file is a replace's temp
            assert!(l.label(gone, &ops(&["-coordinator"]), &lv).is_err());
            write(&l.labels.join(gone), "coordinator\n");
            write(&l.labels.join(".tmp-x"), "coordinator\n");
            assert!(l.label("ffc503dc", &ops(&["-coordinator"]), &lv).is_err());
            assert!(l.label(".tmp-x", &ops(&["-coordinator"]), &lv).is_err());
            assert_eq!(l.labels_of(gone), "coordinator");
            assert!(l.labels.join(".tmp-x").exists());
        });
    }

    fn now() -> i64 {
        agent_core::now()
    }

    #[test]
    fn a_keep_is_a_whole_number_of_days_above_zero() {
        assert_eq!(days(" 1\n"), Ok(1));
        for bad in ["0", "-3", "1.5", "", "a week"] {
            assert!(
                days(bad).unwrap_err().contains("FLEET_LEDGER_KEEP_D"),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_nightly_fact_loses_its_newest_run_and_no_other_bracket() {
        let cut = drop_newest_run;
        assert_eq!(
            cut("a (3 branches, newest run 12), b (1 PRs)"),
            "a (3 branches), b (1 PRs)"
        );
        for whole in [
            "(3 branches, newest run 12 x)",
            "(3 branches, newest run )",
            "( branches, newest run 12)",
        ] {
            assert_eq!(cut(whole), whole);
        }
    }

    #[test]
    fn a_session_may_not_give_itself_the_humans_label() {
        let f = Fix::new("ledger-self-manual");
        with(&f, |l| {
            let code = |op: &str| {
                let r = l.label("self", &[op.to_string()], &live(""));
                r.is_err_and(|e| format!("{e:?}").contains("manual is the human's label"))
            };
            assert!(code("+manual") && code("^manual"));
            assert!(!code("+stay") && !code("-manual"));
        });
    }
}
