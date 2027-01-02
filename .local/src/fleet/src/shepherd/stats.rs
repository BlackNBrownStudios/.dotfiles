//! The shepherd's read verbs: `stats` (one JSON object of its numbers, the object the MQTT feed
//! publishes and the hub reads in process through [`Reader`]), `stuck` (the Sentinel watch
//! shepherd-stuck's check), `passes [n]` and `budget <task text>`. Each reads the ledger as it is
//! and writes nothing. The debounce, the live sessions and tmux are read through their own homes:
//! the shepherd's runner conf, agent-core's `live` and the tmux server.

use super::budget::size_of;
use super::conf;
use super::ledger::die;
use super::sys::{self, cmd};
use crate::env_set;
use fleet_base::json::{count as num, str_or_null, Value};
use std::path::{Path, PathBuf};

/// Minutes a due line may wait for its pass before the shepherd reads as stuck.
const STUCK_MIN: i64 = 60; // mechanism: the watch shepherd-stuck trips past an hour with no pass

/// The due lines that start a pass on the next run, past the debounce: a red (nightly, shared,
/// infra, a tripped watch), a STALLED row (past fleet-sessions' stall threshold already) and a
/// usage-limit stop. A line the last pass left unhandled is as urgent as the line itself: on
/// 2026-11-09 any leftover skipped the debounce, which started 59 passes a day. An answered ask has
/// no line: ask-resume hands the answer to its session. A pace: machine reads HOLD line is urgent
/// too: an overloaded machine (fleet-assess HOLD) with no hold set should not wait the
/// debounce for a pass to set one (ar-3285). FLEET_SHEPHERD_URGENT_RE overrides it.
pub const URGENT_RE: &str = "^(unhandled: )?(nightly red|shared red|infra:|watch:|limit:|nudge STALLED|pace: machine reads HOLD)";

/// FLEET_SHEPHERD_URGENT_RE when set, else [`URGENT_RE`].
pub fn urgent_re() -> String {
    env_set("FLEET_SHEPHERD_URGENT_RE").unwrap_or_else(|| URGENT_RE.to_string())
}

/// The ledger a verb reads.
pub struct Reader {
    ledger: PathBuf,
}

/// `.pass`: `<id> <start epoch> <due count> <pane>`, split as `read -r` splits it.
pub(super) struct Pass {
    pub(super) id: String,
    pub(super) start: String,
    pub(super) due: String,
    pub(super) pane: String,
}

/// The ledger's `.pass`, its fields empty when it has none.
pub(super) fn read_pass(ledger: &Path) -> Pass {
    let text = sys::slurp(&ledger.join(".pass"));
    let mut w = text.lines().next().unwrap_or("").split_whitespace();
    let mut next = || w.next().unwrap_or("").to_string();
    Pass {
        id: next(),
        start: next(),
        due: next(),
        pane: next(),
    }
}

impl Reader {
    pub fn new(ledger: PathBuf) -> Reader {
        Reader { ledger }
    }

    /// The ledger the shepherd writes: FLEET_SHEPHERD_DIR, else the shepherd store
    /// ($FLEET_SHEPHERD_DIR, else the shepherd store).
    pub fn at() -> Reader {
        Reader::new(agent_core::store::env_dir("FLEET_SHEPHERD_DIR", "shepherd"))
    }

    pub fn ledger(&self) -> &Path {
        &self.ledger
    }

    fn file(&self, name: &str) -> PathBuf {
        self.ledger.join(name)
    }

    /// The debounce, the shepherd's runner conf line [`conf::DEBOUNCE`], read when a verb needs it.
    /// Its error is one line: it lands in a one-line field of the hub's shepherd card.
    fn debounce_min(&self) -> Result<i64, String> {
        let key = conf::DEBOUNCE;
        let v = agent_core::conf::runner_value("shepherd", key)
            .map_err(|e| format!("no readable value for {key}: {e}"))?;
        v.trim()
            .parse()
            .map_err(|_| format!("{key} is {v:?}, not whole minutes"))
    }

    fn pass(&self) -> Pass {
        read_pass(&self.ledger)
    }

    /// The registry file of the live claude holding session `id`, in any account; Err when the
    /// registry cannot be read, so the session is unseen, not gone.
    fn entry(&self, id: &str) -> std::io::Result<Option<Value>> {
        let row = agent_core::live::rows()?.into_iter().find(|r| r.sid == id);
        Ok(row.map(|r| fleet_base::json::parse(&sys::slurp(&r.file)).unwrap_or(Value::Null)))
    }

    /// The pass session's claude status (idle, busy, shell, waiting), `gone` when no live claude
    /// holds it, `unknown` when the registry cannot be read (readers take it for a pass still working
    /// until PASS_MAX_MIN, and `replace_pass` leaves its live pane alone), empty when its registry file reads as no object.
    pub fn status(&self, id: &str) -> String {
        status_of(self.entry(id))
    }

    /// `<session>:<window index>` of the pass's pane on `server` ([`Reader::place_row`]).
    fn place(&self, server: &str, id: &str, pane: &str) -> Option<String> {
        let row = self.place_row(server, id, pane)?;
        Some(row[1..3].join(":"))
    }

    /// The tmux row of the pass's pane on `server`: pane id, session, window index, window name,
    /// dead (0 or 1). The pane is the one the registry's `tmux` field (`<session>:@<window>.%<pane>`)
    /// names in that session, which follows a resume, else the recorded pane. Identity is the pane,
    /// never the window name: hub resumed a pass on 2026-11-04 in a window named by its session id,
    /// and every surface read "no pass running". The session has to match, because pane ids are per
    /// server. list-panes, because display-message falls back to another pane when its target is gone.
    pub fn place_row(&self, server: &str, id: &str, pane: &str) -> Option<Vec<String>> {
        let fmt = "#{pane_id}\t#{session_name}\t#{window_index}\t#{window_name}\t#{pane_dead}";
        let panes = sys::run(cmd(&["tmux", "-L", server, "list-panes", "-a", "-F", fmt])).out;
        let at = self
            .entry(id)
            .ok()
            .flatten()
            .and_then(|e| e.at("tmux").as_str().map(str::to_string))
            .unwrap_or_default();
        pane_row(&panes, &at, pane)
    }

    /// One JSON object of the shepherd's numbers, read from the ledgers as they are. A 24h count
    /// reads log.md's `- HH:MM UTC MM-DD: <verb> ...` receipts, so a pass that moved a line without
    /// logging it is not counted. The stuck minutes are read only when lines are due after a pass.
    pub fn stats(&self) -> Result<Value, String> {
        let now = sys::now();
        let pass = self.pass();
        let pstart = self.pass_start(&pass)?;
        let passes = sys::slurp(&self.file("passes.tsv"));
        let last = last_line(&passes);
        let mut lf = last.split('\t');
        let lstart = lf.next().and_then(tsv_epoch).map(|t| t as f64);
        let lid = lf.next().unwrap_or("");
        let lverdict = lf.next().unwrap_or("");
        let (st, attach) = match pass.id.as_str() {
            "" => (String::new(), Value::Null),
            id => (self.status(id), Value::Str(self.attach(&pass))),
        };
        let verbs = log_verbs(&super::ledger::log_text(&self.ledger), now);
        let n = |w: &str| num(verbs.iter().filter(|v| *v == w).count());
        let due_text = sys::slurp(&self.file(".due"));
        let due = lines(&due_text);
        let due_rows = due_rows(&due_text);
        let unhandled = due_rows
            .iter()
            .filter(|(_, l)| l.starts_with("unhandled: "))
            .count();
        let streak = crate::text::records(&sys::slurp(&self.file(".unhandled")))
            .map(|l| awk_num(l.split('\t').nth(1).unwrap_or("")))
            .fold(0.0, f64::max);
        let cut = f_hm(now - 86_400);
        let passes_24h = crate::text::records(&passes)
            .filter(|l| !l.is_empty() && l.split('\t').next().unwrap_or("") >= cut.as_str())
            .count();
        let start = pstart.or(lstart);
        let age = start.map(|s| now as f64 - s);
        let stuck_why = self.stuck_why(due, &due_rows, now as f64, start, streak)?;
        let fnum = |v: Option<f64>| v.map_or(Value::Null, Value::Num);
        Ok(Value::obj(vec![
            ("state", num(due)),
            ("due", num(due)),
            ("unhandled", num(unhandled)),
            ("unhandled_checks", Value::Num(streak)),
            ("skipped", num(lines(&sys::slurp(&self.file(".skipped"))))),
            ("paged", num(lines(&sys::slurp(&self.file(".paged"))))),
            ("nudges_24h", n("nudged")),
            ("escalations_24h", n("escalated")),
            ("skips_24h", n("skipped")),
            ("takeovers_24h", n("takeover")),
            ("takeovers_failed_24h", n("takeover-failed")),
            ("passes_24h", num(passes_24h)),
            ("pass_running", Value::Bool(!pass.id.is_empty())),
            ("pass_id", str_or_null(&pass.id)),
            ("pass_status", str_or_null(&st)),
            ("pass_age_s", fnum(pstart.map(|p| now as f64 - p))),
            ("attach", attach),
            ("last_pass_epoch", fnum(start)),
            ("last_pass_age_s", fnum(age)),
            ("last_pass_id", str_or_null(lid)),
            ("last_verdict", str_or_null(lverdict)),
            ("stuck", Value::Bool(stuck_why.is_some())),
            ("stuck_why", stuck_why.map_or(Value::Null, Value::Str)),
        ]))
    }

    /// The running pass's start epoch, None with no pass on record.
    fn pass_start(&self, pass: &Pass) -> Result<Option<f64>, String> {
        match pass.start.as_str() {
            "" => Ok(None),
            s => s
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .map(Some)
                .ok_or_else(|| {
                    format!(
                        "{}: start {s:?} is not an epoch",
                        self.file(".pass").display()
                    )
                }),
        }
    }

    /// The command that attaches to the running pass: its pane's window, else the shepherd window.
    fn attach(&self, pass: &Pass) -> String {
        let session = conf::value("FLEET_SHEPHERD_SESSION");
        let window = conf::value("FLEET_SHEPHERD_WINDOW");
        let server = conf::server(&session);
        let place = self.place(&server, &pass.id, &pass.pane);
        let target = place.unwrap_or_else(|| format!("{session}:{window}"));
        format!("tmux -L {server} attach -t {target}")
    }

    /// Why the shepherd reads as stuck: a due line past the stuck minutes with no pass started
    /// ([`Reader::late`]), or an unhandled due line at two checks in a row.
    fn stuck_why(
        &self,
        due: usize,
        rows: &[(f64, &str)],
        now: f64,
        start: Option<f64>,
        streak: f64,
    ) -> Result<Option<String>, String> {
        let late = match start {
            _ if due == 0 => false,
            None => true,
            Some(s) => self.late(rows, now, s)?,
        };
        Ok(if late {
            let when = match start {
                None => "the ledger".to_string(),
                Some(s) => format!("{}m", fleet_base::json::num(((now - s) / 60.0).floor())),
            };
            Some(format!("{due} due and no pass started in {when}"))
        } else if streak >= 2.0 {
            Some(format!(
                "an unhandled due line at {} checks in a row",
                fleet_base::json::num(streak)
            ))
        } else {
            None
        })
    }

    /// Whether a due line has waited past STUCK_MIN for its pass ([`waited`]). DEBOUNCE_MIN is read
    /// only when a line the debounce can hold is due, so nothing else needs a setting.
    fn late(&self, rows: &[(f64, &str)], now: f64, start: f64) -> Result<bool, String> {
        let urgent = fleet_base::ere::Ere::new(&urgent_re());
        let debounce = if rows.iter().all(|(_, l)| urgent.is_match(l)) {
            0
        } else {
            self.debounce_min()?
        };
        Ok(waited(rows, now, start, &urgent, debounce) > STUCK_MIN as f64 * 60.0)
    }

    /// The `stuck` verb's text and exit code: 1 naming why when the shepherd has stopped passing,
    /// with the first due lines, else 0 with how it is passing.
    pub fn stuck(&self) -> Result<(i32, String), String> {
        let s = self.stats()?;
        if s.at("stuck") != &Value::Bool(true) {
            let last = match s.at("last_pass_age_s").as_f64() {
                Some(a) => format!("{}m ago", fleet_base::json::num((a / 60.0).floor())),
                None => "none on record".into(),
            };
            return Ok((
                0,
                format!("passing: {} due, last pass {last}\n", show(s.at("due"))),
            ));
        }
        let mut out = format!("stuck: {}\n", show(s.at("stuck_why")));
        let lid = s.at("last_pass_id").as_str().unwrap_or("none");
        let verdict = s.at("last_verdict").as_str().unwrap_or("");
        out += &format!("last pass: {} {verdict}\n", head8(lid));
        if let Some(id) = s.at("pass_id").as_str() {
            let age = s.at("pass_age_s").as_f64().unwrap_or(0.0);
            out += &format!(
                "pass now: {} {}, {}m: {}\n",
                head8(id),
                show(s.at("pass_status")),
                fleet_base::json::num((age / 60.0).floor()),
                show(s.at("attach"))
            );
        }
        for l in crate::text::records(&sys::slurp(&self.file(".due"))).take(5) {
            out += cut4(l);
            out.push('\n');
        }
        Ok((1, out))
    }

    /// The pass running now, then the last `n` scored, newest first.
    pub fn passes(&self, n: usize) -> String {
        let pass = self.pass();
        let tsv = sys::slurp(&self.file("passes.tsv"));
        let mut out = String::new();
        if !pass.id.is_empty() {
            let at = pass.start.parse::<i64>().map(f_hm).unwrap_or_default();
            out += &format!(
                "{at}\t{}\tnow\t{} due, {}\n",
                pass.id,
                pass.due,
                self.status(&pass.id)
            );
        } else if tsv.is_empty() {
            return "no passes yet: the runner starts one when something is due (agentctl status shepherd)\n".into();
        }
        let rows: Vec<&str> = crate::text::records(&tsv).collect();
        for l in rows.iter().rev().take(n) {
            out += l;
            out.push('\n');
        }
        out
    }
}

/// The word [`Reader::status`] gives for what the registry holds.
fn status_of(entry: std::io::Result<Option<Value>>) -> String {
    match entry {
        Err(_) => "unknown".into(),
        Ok(None) => "gone".into(),
        Ok(Some(Value::Null)) => String::new(),
        Ok(Some(e)) => match e.at("status") {
            Value::Null | Value::Bool(false) => "idle".into(),
            Value::Str(s) => s.to_string(),
            v => v.to_json(),
        },
    }
}

/// The row of `list-panes` output that [`Reader::place_row`] picks: the pane and session the registry's
/// `tmux` field `at` names, else the recorded `pane`.
fn pane_row(panes: &str, at: &str, pane: &str) -> Option<Vec<String>> {
    let rows: Vec<Vec<&str>> = panes
        .lines()
        .map(|l| l.split('\t').collect::<Vec<_>>())
        .filter(|r| r.len() == 5)
        .collect();
    let found = if at.is_empty() {
        None
    } else {
        let p = format!("%{}", at.rsplit('%').next().unwrap_or(at));
        let s = at.split(':').next().unwrap_or(at);
        rows.iter().find(|r| r[0] == p && r[1] == s)
    };
    let row = found.or_else(|| {
        (!pane.is_empty())
            .then(|| rows.iter().find(|r| r[0] == pane))
            .flatten()
    })?;
    Some(row.iter().map(ToString::to_string).collect())
}

/// A value as jq's string interpolation writes it: a string bare, anything else as JSON.
fn show(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_json(), str::to_string)
}

fn head8(s: &str) -> String {
    s.chars().take(8).collect()
}

/// `grep -c .`: the lines with anything on them.
fn lines(text: &str) -> usize {
    crate::text::records(text).filter(|l| !l.is_empty()).count()
}

/// `tail -n 1`.
fn last_line(text: &str) -> &str {
    crate::text::records(text).last().unwrap_or("")
}

/// `cut -f4`: the fourth tab field, the whole line when it has no tab.
pub(super) fn cut4(l: &str) -> &str {
    if l.contains('\t') {
        l.split('\t').nth(3).unwrap_or("")
    } else {
        l
    }
}

/// Each `.due` row with something on it as its first-seen epoch (0 when it has none) and its line.
fn due_rows(text: &str) -> Vec<(f64, &str)> {
    crate::text::records(text)
        .filter(|l| !l.is_empty())
        .map(|l| (l.split('\t').nth(2).map_or(0.0, awk_num), cut4(l)))
        .collect()
}

/// The longest any due line has waited for its pass, in seconds: from the later of the time a
/// pass was owed it (the last pass start, DEBOUNCE_MIN after it for a line the debounce can hold)
/// and its first-due (the `.due` row's first-seen epoch, 0 when it has none). Timed from the pass
/// start alone, a watch line first due under one runner tick before the run that passed it read as
/// stuck (shepherd-stuck at 10:35 on 2026-12-18, the pass started 10:35:06).
fn waited(
    rows: &[(f64, &str)],
    now: f64,
    start: f64,
    urgent: &fleet_base::ere::Ere,
    debounce: i64,
) -> f64 {
    rows.iter()
        .map(|&(seen, l)| {
            let hold = if urgent.is_match(l) { 0 } else { debounce };
            now - (start + hold as f64 * 60.0).max(seen)
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// `date -u '+%F %H:%M'` of `t`.
fn f_hm(t: i64) -> String {
    let s = fleet_base::clock::utc_iso(t);
    format!("{} {}", &s[..10], &s[11..16])
}

/// `date -u '+%m-%d %H:%M'` of `t`.
fn md_hm(t: i64) -> String {
    let s = fleet_base::clock::utc_iso(t);
    format!("{} {}", &s[5..10], &s[11..16])
}

/// A passes.tsv start (`%F %H:%M`, seconds allowed) as UTC epoch seconds.
fn tsv_epoch(s: &str) -> Option<i64> {
    let (day, time) = s.split_once(' ')?;
    let time = if time.matches(':').count() == 1 {
        format!("{time}:00")
    } else {
        time.to_string()
    };
    fleet_base::clock::from_utc_iso(&format!("{day}T{time}Z")).ok()
}

/// awk's number of a field: its leading number after blanks, 0 when it has none.
fn awk_num(s: &str) -> f64 {
    let s = s.trim_start_matches([' ', '\t']);
    let b = s.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let at = *i;
        while b.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > at
    };
    let mut any = digits(&mut i);
    if b.get(i) == Some(&b'.') {
        let mut j = i + 1;
        if digits(&mut j) || any {
            any = true;
            i = j;
        }
    }
    if !any {
        return 0.0;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(b.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if digits(&mut j) {
            i = j;
        }
    }
    s[..i].parse().unwrap_or(0.0)
}

/// The verb of each log.md receipt (`- HH:MM UTC MM-DD: <verb> ...`, its colon dropped) stamped in
/// the 24 hours to `now`. The stamp has no year, so the window compares `MM-DD HH:MM` and wraps at
/// the new year.
fn log_verbs(log: &str, now: i64) -> Vec<String> {
    let (to, from) = (md_hm(now), md_hm(now - 86_400));
    let d = |c: u8| c.is_ascii_digit();
    crate::text::records(log)
        .filter_map(|l| {
            let b = l.as_bytes();
            let ok = b.len() >= 19
                && b.starts_with(b"- ")
                && d(b[2])
                && d(b[3])
                && b[4] == b':'
                && d(b[5])
                && d(b[6])
                && &b[7..12] == b" UTC "
                && d(b[12])
                && d(b[13])
                && b[14] == b'-'
                && d(b[15])
                && d(b[16])
                && &b[17..19] == b": ";
            if !ok {
                return None;
            }
            let k = format!("{} {}", &l[12..17], &l[2..7]);
            let (k, from, to) = (k.as_str(), from.as_str(), to.as_str());
            let out = if from <= to {
                k < from || k > to
            } else {
                k < from && k > to
            };
            if out {
                return None;
            }
            let v = l.split_whitespace().nth(4).unwrap_or("");
            let v = v.strip_suffix(':').unwrap_or(v);
            (!v.is_empty()).then(|| v.to_string())
        })
        .collect()
}

/// `fleet-shepherd stats`.
pub fn stats_verb(_: &[String]) -> i32 {
    let r = Reader::at();
    match r.stats() {
        Ok(v) => {
            println!("{}", v.to_json());
            0
        }
        Err(e) => die(&e),
    }
}

/// `fleet-shepherd stuck`: what the Sentinel watch shepherd-stuck pages with.
pub fn stuck_verb(_: &[String]) -> i32 {
    let r = Reader::at();
    match r.stuck() {
        Ok((rc, text)) => {
            print!("{text}");
            rc
        }
        Err(e) => die(&format!(
            "could not read the shepherd's ledger at {}: {e}",
            r.ledger().display()
        )),
    }
}

/// `fleet-shepherd passes [n]`.
pub fn passes_verb(words: &[String]) -> i32 {
    let n = match words {
        [] => 20,
        [n] => match n.parse() {
            Ok(n) => n,
            Err(_) => return die("usage: fleet-shepherd passes [n]"),
        },
        _ => return die("usage: fleet-shepherd passes [n]"),
    };
    print!("{}", Reader::at().passes(n));
    0
}

/// `fleet-shepherd budget <task text>`: `<size> <usd>`, for the session page.
pub fn budget_verb(words: &[String]) -> i32 {
    let [task] = words else {
        return die("usage: fleet-shepherd budget <task text>");
    };
    let (size, usd) = size_of(task);
    println!("{size} {usd}");
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn awk_reads_a_leading_number() {
        assert_eq!(awk_num("3"), 3.0);
        assert_eq!(awk_num(" 2x"), 2.0);
        assert_eq!(awk_num("x"), 0.0);
        assert_eq!(awk_num("1.5e1"), 15.0);
        assert_eq!(awk_num("-4"), -4.0);
        assert_eq!(awk_num("."), 0.0);
    }

    #[test]
    fn lines_count_like_grep_and_tail() {
        assert_eq!(lines(""), 0);
        assert_eq!(lines("a\n\nb"), 2);
        assert_eq!(last_line("a\nb\n"), "b");
        assert_eq!(last_line(""), "");
        assert_eq!(cut4("a\tb\tc\td\te"), "d");
        assert_eq!(cut4("a\tb"), "");
        assert_eq!(cut4("plain"), "plain");
        assert_eq!(
            due_rows("k\tr\t7\tx\n\nplain\n"),
            [(7.0, "x"), (0.0, "plain")]
        );
    }

    #[test]
    fn a_tsv_start_reads_as_utc() {
        assert_eq!(tsv_epoch("1970-01-01 00:01"), Some(60));
        assert_eq!(tsv_epoch("1970-01-01 00:01:05"), Some(65));
        assert_eq!(tsv_epoch("junk"), None);
        assert_eq!(f_hm(65), "1970-01-01 00:01");
    }

    #[test]
    fn log_verbs_keep_the_last_day_and_wrap_the_year() {
        let now = fleet_base::clock::from_utc_iso("2027-01-01T00:30:00Z").unwrap();
        let log = "- 00:10 UTC 01-01: nudged a\n\
                   - 23:50 UTC 12-31: takeover-failed: b\n\
                   - 00:20 UTC 12-31: skipped old\n\
                   - 00:40 UTC 01-01: nudged later\n\
                   - 01:00 UTC 01-01 nudged no colon\n\
                   ## heading";
        assert_eq!(log_verbs(log, now), ["nudged", "takeover-failed"]);
    }

    #[test]
    fn a_line_waits_from_its_first_due_not_the_last_pass() {
        let re = fleet_base::ere::Ere::new(URGENT_RE);
        let (start, now, stuck) = (0.0, 70.0 * 60.0, 60.0 * 60.0);
        // the last pass 70m ago, a watch line first due 50s ago, under one tick before the run
        // that starts its pass: 0 minutes waited, so STUCK_MIN 60 trips no shepherd-stuck
        let fresh = [(now - 50.0, "watch: x tripped (high)")];
        let w = waited(&fresh, now, start, &re, 30);
        assert_eq!((w / 60.0).floor(), 0.0);
        assert!(w <= stuck);
        // Negative control: due since before that pass, it waits from the pass start and trips
        let old = [(start - 600.0, "watch: x tripped (high)")];
        assert_eq!(waited(&old, now, start, &re, 30), now);
        assert!(waited(&old, now, start, &re, 30) > stuck);
        // a held line is owed its pass DEBOUNCE_MIN after the last one started, or at its first-due
        let held = [(start - 600.0, "escalate NEEDS: a")];
        assert_eq!(waited(&held, now, start, &re, 30), 40.0 * 60.0);
        let later = [(now - 60.0, "escalate NEEDS: a"), (now - 50.0, "watch: y")];
        assert_eq!(waited(&later, now, start, &re, 30), 60.0);
    }

    #[test]
    fn the_urgent_default_matches_its_lines() {
        let re = fleet_base::ere::Ere::new(URGENT_RE);
        assert!(re.is_match("unhandled: watch: x tripped (high)"));
        assert!(re.is_match("nightly red: y"));
        assert!(!re.is_match("held: z"));
    }

    /// A Reader on an empty ledger; the Scratch keeps its directory for the test.
    fn on_ledger(name: &str) -> (Scratch, Reader) {
        let d = Scratch::new(name);
        let r = Reader::new(d.0.clone());
        (d, r)
    }

    #[test]
    fn a_pass_pane_is_the_registrys_in_its_session_else_the_recorded_one() {
        let panes = "%1\thub\t1\tshepherd\t0\n%2\tlab\t2\tx\t0\n%3\thub\t3\tresumed\t1\nshort\trow";
        let row = |at: &str, pane: &str| pane_row(panes, at, pane).map(|r| r.join(" "));
        assert_eq!(
            row("hub:@9.%3", "%1").as_deref(),
            Some("%3 hub 3 resumed 1")
        );
        assert_eq!(
            row("hub:@9.%2", "%1").as_deref(),
            Some("%1 hub 1 shepherd 0"),
            "pane 2 is another session's"
        );
        assert_eq!(row("", "%2").as_deref(), Some("%2 lab 2 x 0"));
        assert_eq!(row("", ""), None);
        assert_eq!(row("hub:@9.%7", "%8"), None);
    }

    #[test]
    fn a_pass_the_registry_cannot_show_is_unknown_not_gone() {
        let entry = |t: &str| Ok(Some(fleet_base::json::parse(t).unwrap()));
        assert_eq!(status_of(Err(std::io::Error::other("x"))), "unknown");
        assert_eq!(status_of(Ok(None)), "gone");
        assert_eq!(status_of(Ok(Some(Value::Null))), "");
        assert_eq!(status_of(entry("{}")), "idle");
        assert_eq!(status_of(entry(r#"{"status":"busy"}"#)), "busy");
    }

    #[test]
    fn the_pass_file_is_four_words_and_its_start_a_number() {
        let (d, r) = on_ledger("stats-pass");
        assert_eq!(r.pass_start(&r.pass()), Ok(None));
        std::fs::write(d.0.join(".pass"), "sid 1700000000 3 %5\nmore\n").unwrap();
        let p = r.pass();
        assert_eq!(
            [&p.id, &p.start, &p.due, &p.pane],
            ["sid", "1700000000", "3", "%5"]
        );
        assert_eq!(r.pass_start(&p), Ok(Some(1_700_000_000.0)));
        for bad in ["soon", "inf"] {
            std::fs::write(d.0.join(".pass"), format!("sid {bad}")).unwrap();
            assert!(r.pass_start(&r.pass()).unwrap_err().contains(bad));
        }
    }

    #[test]
    fn stuck_is_a_due_line_an_hour_old_or_left_twice() {
        let (_d, r) = on_ledger("stats-why");
        let now = 100_000.0;
        let rows = [(0.0, "nightly red: a")];
        let why = |due, start, streak| r.stuck_why(due, &rows, now, start, streak).unwrap();
        assert_eq!(why(0, None, 0.0), None);
        assert_eq!(
            why(2, None, 0.0).as_deref(),
            Some("2 due and no pass started in the ledger")
        );
        assert_eq!(
            why(1, Some(now - 3600.0), 0.0),
            None,
            "the hour itself is in time"
        );
        assert_eq!(
            why(1, Some(now - 3660.0), 0.0).as_deref(),
            Some("1 due and no pass started in 61m")
        );
        assert_eq!(why(0, None, 1.0), None);
        assert_eq!(
            why(0, None, 2.0).as_deref(),
            Some("an unhandled due line at 2 checks in a row")
        );
    }

    #[test]
    fn stats_count_the_ledger_and_its_last_day() {
        let (d, r) = on_ledger("stats-all");
        let now = sys::now();
        let put = |name: &str, text: &str| std::fs::write(d.0.join(name), text).unwrap();
        let (old, new) = (f_hm(now - 90_000), f_hm(now - 1_200));
        put(
            "passes.tsv",
            &format!("{old}\tp1\tok\n{new}\tp2\tpartial\n"),
        );
        put(
            ".due",
            &format!("k1\tr\t{now}\tnightly red: a\nk2\tr\t{now}\tunhandled: limit: b\n"),
        );
        put(".unhandled", "k1\t1\nk2\t1\n");
        put(".skipped", "a\nb\nc\n");
        put(".paged", "a\n");
        let s = r.stats().unwrap();
        let num = |k: &str| s.at(k).as_f64();
        assert_eq!(num("due"), Some(2.0));
        assert_eq!(num("unhandled"), Some(1.0));
        assert_eq!(num("unhandled_checks"), Some(1.0));
        assert_eq!(num("skipped"), Some(3.0));
        assert_eq!(num("paged"), Some(1.0));
        assert_eq!(num("passes_24h"), Some(1.0));
        assert_eq!(s.at("last_pass_id").as_str(), Some("p2"));
        assert_eq!(s.at("last_verdict").as_str(), Some("partial"));
        assert_eq!(s.at("pass_running"), &Value::Bool(false));
        assert_eq!(s.at("pass_age_s"), &Value::Null);
        let age = num("last_pass_age_s").unwrap();
        assert!((1_200.0..1_300.0).contains(&age), "{age}");
        assert_eq!(s.at("stuck"), &Value::Bool(false));
        let (rc, text) = r.stuck().unwrap();
        assert_eq!(
            (rc, text.starts_with("passing: 2 due, last pass 2")),
            (0, true),
            "{text}"
        );
    }

    #[test]
    fn stuck_exits_1_and_names_why_and_the_first_five_lines() {
        let (d, r) = on_ledger("stats-stuck");
        let due: String = (1..=6)
            .map(|i| format!("k{i}\tr\t5\tnightly red: {i}\n"))
            .collect();
        std::fs::write(d.0.join(".due"), due).unwrap();
        assert_eq!(
            r.stuck().unwrap(),
            (
                1,
                "stuck: 6 due and no pass started in the ledger\nlast pass: none \nnightly red: 1\nnightly red: 2\nnightly red: 3\nnightly red: 4\nnightly red: 5\n"
                    .to_string()
            )
        );
        std::fs::write(d.0.join(".due"), "").unwrap();
        assert_eq!(
            r.stuck().unwrap(),
            (0, "passing: 0 due, last pass none on record\n".to_string())
        );
    }

    #[test]
    fn passes_lists_the_newest_first() {
        let (d, r) = on_ledger("stats-passes");
        assert!(r.passes(5).starts_with("no passes yet"));
        std::fs::write(d.0.join("passes.tsv"), "a\nb\nc\n").unwrap();
        assert_eq!(r.passes(2), "c\nb\n");
        assert_eq!(r.passes(0), "");
    }

    #[test]
    fn a_number_ends_where_awk_ends_it() {
        for (text, n) in [
            ("+7", 7.0),
            (".5", 0.5),
            ("3.", 3.0),
            ("2e", 2.0),
            ("2e+1x", 20.0),
            ("2e-1", 0.2),
            ("1.5.5", 1.5),
            ("-", 0.0),
            ("", 0.0),
        ] {
            assert_eq!(awk_num(text), n, "{text:?}");
        }
    }

    #[test]
    fn a_receipt_counts_only_with_its_whole_stamp() {
        let now = fleet_base::clock::from_utc_iso("2026-06-15T12:00:00Z").unwrap();
        for bad in [
            "* 11:00 UTC 06-15: nudged a",
            "- x1:00 UTC 06-15: nudged a",
            "- 1x:00 UTC 06-15: nudged a",
            "- 11.00 UTC 06-15: nudged a",
            "- 11:x0 UTC 06-15: nudged a",
            "- 11:0x UTC 06-15: nudged a",
            "- 11:00 GMT 06-15: nudged a",
            "- 11:00 UTC x6-15: nudged a",
            "- 11:00 UTC 0x-15: nudged a",
            "- 11:00 UTC 06/15: nudged a",
            "- 11:00 UTC 06-x5: nudged a",
            "- 11:00 UTC 06-1x: nudged a",
            "- 11:00 UTC 06-15. nudged a",
            "- 11:00 UTC 06-15: ",
            "- 12:01 UTC 06-15: nudged later",
            "- 11:59 UTC 06-14: nudged older",
        ] {
            assert!(log_verbs(bad, now).is_empty(), "{bad}");
        }
        assert_eq!(
            log_verbs(
                "- 12:00 UTC 06-14: nudged a\n- 12:00 UTC 06-15: skipped b",
                now
            ),
            ["nudged", "skipped"]
        );
    }
}
