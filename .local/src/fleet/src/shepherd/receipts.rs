//! Receipts: due lines in, out the ones a pass still owes. Every line a pass is given is answered by
//! moving it (a mark or escalate, so it is no longer due) or by `fleet-shepherd skip`: a skipped
//! line stays out while it is still due, and a line the last pass was given and left as it was
//! comes back first, as `unhandled:`. That is the proof the shepherd handled what it saw. Only a
//! line handed to a pass (`.handed`) can be owed: a run that starts no pass ([`no_pass_why`])
//! checks without handing them over, so a line it held back comes to the next pass plain. While
//! the last pass is still working it may yet reach a line, so its lines come back plain and nothing
//! is counted against it. A line owed `--unhandled-min` after it was handed (not after it was first
//! due: the debounce may hold it first) pages the human high, once: on 2026-11-04 the passes
//! reported "dispatch NOOP" for 6.5h and nobody was told.
//!
//! The ledger files, tab separated:
//! - `.due`: `<key> <role> <first seen epoch> <line>`, what the last check found due; agent-web's
//!   Shepherd tab reads it (hub_core::boards::due), and skip does.
//! - `.handed`: `<key> <epoch>`, due lines handed to a pass and when, so only those can come back
//!   unhandled.
//! - `.skipped`: `<key> <why> <epoch>`, due lines a pass chose to leave, and why.
//! - `.paged`: `<key>`, unhandled lines already paged, kept while they stay due.
//! - `.unhandled`: `<key> <checks>`, each owed line and how many checks in a row (that would start a
//!   pass) found it unhandled.

use super::routes::Table;
use super::{ledger, stats, sys, Ctx};
use fleet_base::ere::Ere;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A due line's identity across passes ([`Keyer::key`]), its patterns compiled once.
pub struct Keyer {
    target: Ere,
    pace_target: Ere,
    landing: Ere,
    basis: Ere,
    minutes: Ere,
    page_target: Ere,
}

impl Keyer {
    pub fn new() -> Keyer {
        Keyer {
            target: Ere::new(r"^(((nudge|escalate) )?[A-Za-z]+: )([^ /]+/)[^ ]+ \[(%[0-9]+)\]"),
            pace_target: Ere::new(r"([^ /,]+/)[^ ,]+ \[(%[0-9]+)\]"),
            landing: Ere::new("^(landing: [^ ]+) .*"),
            basis: Ere::new(r"(, expected [0-9]+m) \(([^()]|\([^()]*\))*\)"),
            minutes: Ere::new("[0-9]+m"),
            page_target: Ere::new(r"^(nudge|escalate) [A-Z]+: ([^ /]+/[^ ]+:[0-9]+)"),
        }
    }

    /// The key of a due line: no `unhandled:` lead, no ledger call, the
    /// target's window index replaced by its pane id (`hub/dotfiles:6 [%37]` -> `hub/%37`; every
    /// line that names a target carries the tag: nudge, escalate, overdue, limit, pace: parked),
    /// minute counts as Nm, and an overdue line's basis dropped: its `(project-median(274) x1.06
    /// (n=1019))` moves whenever a phase closes, so a skip stored under it stopped matching. A
    /// landing line keeps its project alone.
    pub fn key(&self, line: &str) -> String {
        let mut l = line.strip_prefix("unhandled: ").unwrap_or(line).to_string();
        if let Some(i) = l.find("; then: ") {
            l.truncate(i);
        }
        l = self.target.substitute(&l, r"\1\4\5", false);
        if l.starts_with("pace: parked ") {
            l = self.pace_target.substitute(&l, r"\1\2", true);
        }
        l = self.landing.substitute(&l, r"\1", false);
        l = self.basis.substitute(&l, r"\1", false);
        self.minutes.replace(&l, "Nm", true)
    }
}

fn file(ctx: &Ctx, name: &str) -> PathBuf {
    ctx.ledger.join(name)
}

pub(super) use fleet_base::field;

/// Field `i` of the first row of `text` whose first field is `key`.
fn lookup<'a>(text: &'a str, key: &str, i: usize) -> &'a str {
    text.lines()
        .find(|r| field(r, 0) == key)
        .map_or("", |r| field(r, i))
}

/// Keep the rows of the file `keep` keeps, rewritten through `.tmp` like the awk filters it replaces.
fn filter_rows(p: &Path, keep: impl Fn(&str) -> bool) {
    let Some(old) = crate::store::read_or_set_aside(p) else {
        return;
    };
    let body: String = old
        .lines()
        .filter(|r| keep(r))
        .map(|r| format!("{r}\n"))
        .collect();
    sys::report_write(p, sys::replace(p, &body));
}

/// Whether the pass running now is still at it: `.pass` names one and its claude is neither idle
/// nor gone. While the session registry cannot be read (`unknown`) it counts as working only under
/// PASS_MAX_MIN, as in a run: past that, the lines it was handed are owed and page.
pub fn last_working(ctx: &Ctx) -> bool {
    let pass = stats::read_pass(&ctx.ledger);
    if pass.id.is_empty() {
        return false;
    }
    let st = stats::Reader::new(ctx.ledger.clone()).status(&pass.id);
    let age = (sys::now() - pass.start.parse().unwrap_or(0)) / 60;
    still_at_it(&st, age, ctx.pass_max_min)
}

/// Whether a pass of this claude status and age in minutes is still working.
fn still_at_it(st: &str, age: i64, max: i64) -> bool {
    match st {
        "idle" | "gone" => false,
        "unknown" => age < max,
        _ => true,
    }
}

/// Minutes a handed urgent line may go unanswered before it pages.
const UNHANDLED_MIN: i64 = 60; // mechanism: the grace a pass has to act on a line it was handed

/// Minutes a handed line may go unanswered before it pages: UNHANDLED_MIN for an urgent line, and
/// the debounce more for any other, which may wait that long for its pass.
pub fn unhandled_min(ctx: &Ctx, urgent: &Ere, line: &str) -> i64 {
    if urgent.is_match(line) {
        UNHANDLED_MIN
    } else {
        UNHANDLED_MIN + ctx.debounce_min
    }
}

/// Why this run starts no pass (`None`: start one). Nothing due starts none; something due starts
/// one once `--debounce-min` (less the tick slack) has passed since the last pass started, or at
/// once for a line the urgent pattern matches.
pub fn no_pass_why(ctx: &Ctx, urgent: &Ere, due: &str) -> Option<String> {
    if due.is_empty() {
        return Some("nothing due".into());
    }
    if due.lines().any(|l| urgent.is_match(l)) {
        return None;
    }
    let start = stats::read_pass(&ctx.ledger).start;
    if start.is_empty() {
        return None;
    }
    let age = (sys::now() - start.parse::<i64>().unwrap_or(0)) / 60;
    // the slack never exceeds half the debounce, so a short debounce is not disabled by it
    let slack = ctx.tick_slack_min.min(ctx.debounce_min / 2);
    if age + slack >= ctx.debounce_min {
        return None;
    }
    let n = due.lines().filter(|l| !l.is_empty()).count();
    Some(format!("{n} due, none urgent, last pass {age}m ago"))
}

/// Record due keys as handed now; a key already handed keeps its first time. The one writer of
/// `.handed` rows (receipts prunes them).
pub fn hand_keys(ctx: &Ctx, keys: &str) {
    let p = file(ctx, ".handed");
    sys::touch(&p);
    let now = sys::now();
    let Some(old) = crate::store::read_or_set_aside(&p) else {
        return;
    };
    let fresh: Vec<String> = keys
        .lines()
        .filter(|k| !k.trim().is_empty())
        .map(|k| format!("{k}\t{now}"))
        .collect();
    let mut seen = HashSet::new();
    let body: String = old
        .lines()
        .map(str::to_string)
        .chain(fresh)
        .filter(|r| seen.insert(field(r, 0).to_string()))
        .map(|r| r + "\n")
        .collect();
    sys::report_write(&p, sys::replace(&p, &body));
}

/// Drop each skip older than `--skip-max-min`, its key from `.paged` and from `.handed`, so the
/// line comes back plain and is handed afresh; kept in `.handed` it would come back unhandled, aged
/// from its first handing, and page the human high at once. The log keeps the old why.
fn expire_skips(ctx: &Ctx, now: i64) {
    let cut = now - ctx.skip_max_min * 60;
    let old = |r: &str| field(r, 2).parse::<i64>().is_ok_and(|t| t < cut);
    let skipped = file(ctx, ".skipped");
    let text = sys::slurp(&skipped);
    let gone: Vec<&str> = text.lines().filter(|r| old(r)).collect();
    if gone.is_empty() {
        return;
    }
    filter_rows(&skipped, |r| !old(r));
    let keys: HashSet<&str> = gone.iter().map(|r| field(r, 0)).collect();
    filter_rows(&file(ctx, ".handed"), |r| !keys.contains(field(r, 0)));
    // and from .paged: a line paged before its skip may page again if it is left once more
    filter_rows(&file(ctx, ".paged"), |r| !keys.contains(r));
    for r in gone {
        let t: i64 = field(r, 2).parse().unwrap_or(now);
        ledger::note(
            ctx,
            &format!(
                "skip expired after {}h: {} (was: {})",
                (now - t) / 3600,
                field(r, 0),
                field(r, 1)
            ),
        );
    }
}

/// What one pass of the receipts collects over the due lines.
#[derive(Default)]
struct Tally {
    keys: Vec<String>,
    given: Vec<String>,
    owed: Vec<String>,
    owed_keys: Vec<String>,
    out: Vec<String>,
    rows: String,
}

/// Page a line owed past its unhandled minutes, once while it stays due. A session's due line is
/// due's `<verb> <BUCKET>: <server>/<session>:<window> ...`, so its target is where the page
/// points; other lines (pace, infra) point nowhere.
fn page_owed(ctx: &Ctx, k: &Keyer, line: &str, key: &str, mins: i64, paged: &mut HashSet<String>) {
    if paged.contains(key) {
        return;
    }
    let target = k.page_target.group(line, 2);
    let shown = line.find("; then: ").map_or(line, |i| &line[..i]);
    let text = format!("unhandled {mins}m: {shown}");
    let r = format!("tmux:{target}");
    let mut args = vec!["-p", "high", "-t", "shepherd"];
    if !target.is_empty() {
        args.extend(["-r", &r]);
    }
    args.push(&text);
    sys::page(&args);
    let said = file(ctx, ".paged");
    sys::report_write(&said, sys::append(&said, format!("{key}\n")));
    paged.insert(key.to_string());
}

/// The due lines a pass still owes, owed (`unhandled: `) ones first; the ledger files updated. With
/// `hand`, the lines are handed to the pass that runs the check; a run hands its new pass its own.
pub fn receipts(ctx: &Ctx, table: &Table, due: &[String], hand: bool) -> Vec<String> {
    for f in [".due", ".skipped", ".paged", ".handed"] {
        sys::touch(&file(ctx, f));
    }
    let now = sys::now();
    let early = last_working(ctx);
    expire_skips(ctx, now);
    let urgent = Ere::new(&stats::urgent_re());
    let t = tally(ctx, table, &urgent, due, now, early);
    let keys: HashSet<&str> = t
        .keys
        .iter()
        .map(String::as_str)
        .filter(|k| !k.is_empty())
        .collect();
    // a skip lasts while its line is due; once it is not, the next time it is due is a new one
    filter_rows(&file(ctx, ".skipped"), |r| keys.contains(field(r, 0)));
    filter_rows(&file(ctx, ".paged"), |r| keys.contains(r));
    // what is handed stays handed while it is due; a check a pass runs hands it what it sees
    filter_rows(&file(ctx, ".handed"), |r| keys.contains(field(r, 0)));
    if hand {
        hand_keys(ctx, &t.given.join("\n"));
    }
    // a rename, because skip reads it too
    let due = file(ctx, ".due");
    sys::report_write(&due, sys::replace(&due, &t.rows));
    count_unhandled(ctx, &urgent, &t, early);
    t.owed
        .into_iter()
        .chain(t.out)
        .filter(|l| !l.is_empty())
        .collect()
}

/// Each due line keyed, skipped ones left out, and the handed ones a finished pass left owed (paged
/// once past their minutes); the `.due` rows for them all.
fn tally(ctx: &Ctx, table: &Table, urgent: &Ere, due: &[String], now: i64, early: bool) -> Tally {
    let k = Keyer::new();
    let skipped_text = sys::slurp(&file(ctx, ".skipped"));
    let skipped: HashSet<&str> = skipped_text.lines().map(|r| field(r, 0)).collect();
    let last = sys::slurp(&file(ctx, ".due"));
    let handed_text = sys::slurp(&file(ctx, ".handed"));
    let mut paged: HashSet<String> = sys::slurp(&file(ctx, ".paged"))
        .lines()
        .map(str::to_string)
        .collect();
    let now_s = now.to_string();
    let mut t = Tally::default();
    for line in due.iter().filter(|l| !l.is_empty()) {
        let key = k.key(line);
        t.keys.push(key.clone());
        if skipped.contains(key.as_str()) {
            continue;
        }
        t.given.push(key.clone());
        let seen = lookup(&last, &key, 2);
        let handed = lookup(&handed_text, &key, 1);
        let owe = !early && !handed.is_empty();
        if owe {
            t.owed.push(format!("unhandled: {line}"));
            t.owed_keys.push(key.clone());
            let mins = (now - handed.parse::<i64>().unwrap_or(0)) / 60;
            if mins >= unhandled_min(ctx, urgent, line) {
                page_owed(ctx, &k, line, &key, mins, &mut paged);
            }
        } else {
            t.out.push(line.clone());
        }
        let seen = if seen.is_empty() { &now_s } else { seen };
        let lead = if owe { "unhandled: " } else { "" };
        t.rows += &format!("{key}\t{}\t{seen}\t{lead}{line}\n", table.role(line));
    }
    t
}

/// Count each owed line's streak in `.unhandled`. A line the debounce holds is waiting its turn, so
/// that check is not one more in the streak. Each owed line carries its own count, so two passes
/// that each leave a different line are no streak; only the same line left again is (2026-11-11:
/// disjoint lines read as stuck). Nothing owed, and no pass still working, ends every streak.
fn count_unhandled(ctx: &Ctx, urgent: &Ere, t: &Tally, early: bool) {
    let p = file(ctx, ".unhandled");
    if t.owed.is_empty() {
        if !early {
            let _ = std::fs::remove_file(&p);
        }
        return;
    }
    let all: Vec<&str> = t.owed.iter().chain(&t.out).map(String::as_str).collect();
    if no_pass_why(ctx, urgent, &(all.join("\n") + "\n")).is_some() {
        return;
    }
    sys::touch(&p);
    let Some(old) = crate::store::read_or_set_aside(&p) else {
        return;
    };
    let count = |k: &str| -> i64 {
        old.lines()
            .rfind(|r| field(r, 0) == k)
            .map_or(0, |r| field(r, 1).parse().unwrap_or(0))
    };
    let body: String = t
        .owed_keys
        .iter()
        .filter(|k| !k.is_empty())
        .map(|k| format!("{k}\t{}\n", count(k) + 1))
        .collect();
    sys::report_write(&p, sys::replace(&p, &body));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_key_drops_what_moves_between_checks() {
        let k = Keyer::new();
        let cases = [
            (
                "unhandled: nudge STALLED: hub/dotfiles:6 [%37] quiet 42m; then: escalate",
                "nudge STALLED: hub/%37 quiet Nm",
            ),
            ("overdue: lab/x-agent-58:1 [%9] 95m, expected 60m (project-median(274) x1.06 (n=1019))", "overdue: lab/%9 Nm, expected Nm"),
            ("pace: parked hub/a:1 [%3], hub/b:2 [%4] on a clear machine", "pace: parked hub/%3, hub/%4 on a clear machine"),
            ("landing: dotfiles waits 130m on #6100", "landing: dotfiles"),
        ];
        for (line, key) in cases {
            assert_eq!(k.key(line), key, "{line}");
        }
        assert_eq!(
            k.key(&k.key(cases[0].0)),
            cases[0].1,
            "a key is its own key"
        );
    }

    #[test]
    fn a_handed_line_left_by_a_finished_pass_comes_back_owed_and_a_skipped_one_stays_out() {
        let s = Scratch::new("shep-receipts");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        std::fs::write(&c.functions, "lead\tfleet-lead\t*\tVerb: pass\n").unwrap();
        let t = Table::read(&c.functions).unwrap();
        let now = sys::now();
        std::fs::write(
            c.ledger.join(".handed"),
            format!("watch: x\t{now}\ngone: y\t1\n"),
        )
        .unwrap();
        std::fs::write(
            c.ledger.join(".skipped"),
            format!("finding: z\tlater\t{now}\n"),
        )
        .unwrap();
        let due = ["watch: x", "finding: z", "pace: new"].map(String::from);
        let out = receipts(&c, &t, &due, true);
        assert_eq!(out, ["unhandled: watch: x", "pace: new"]);
        let handed = sys::slurp(&c.ledger.join(".handed"));
        assert!(
            handed.starts_with(&format!("watch: x\t{now}\n")),
            "{handed}"
        );
        assert!(
            handed.contains("pace: new\t") && !handed.contains("gone: y"),
            "{handed}"
        );
        let rows = sys::slurp(&c.ledger.join(".due"));
        assert!(
            rows.contains("watch: x\tfleet-lead\t") && rows.contains("\tunhandled: watch: x\n")
        );
        assert_eq!(sys::slurp(&c.ledger.join(".unhandled")), "watch: x\t1\n");
    }

    #[test]
    fn a_ledger_file_with_a_bad_byte_is_kept_aside_and_one_unread_is_left() {
        let s = Scratch::new("shep-unread");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let handed = c.ledger.join(".handed");
        std::fs::write(&handed, b"watch: x\t\xff\n").unwrap();
        hand_keys(&c, "pace: new\n");
        assert!(sys::slurp(&handed).starts_with("pace: new\t"));
        let aside = std::fs::read_dir(&c.ledger)
            .unwrap()
            .filter_map(Result::ok)
            .find(|f| f.file_name().to_string_lossy().contains("unreadable"))
            .expect("the bad file is kept");
        assert_eq!(std::fs::read(aside.path()).unwrap(), b"watch: x\t\xff\n");
        let dir = c.ledger.join(".paged");
        std::fs::create_dir(&dir).unwrap();
        filter_rows(&dir, |_| false);
        assert!(dir.is_dir(), "an unread file is left as it is");
    }

    #[test]
    fn an_old_skip_expires_and_its_line_is_handed_afresh() {
        let s = Scratch::new("shep-expire");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let old = sys::now() - 5 * 3600;
        std::fs::write(
            c.ledger.join(".skipped"),
            format!("finding: z\twaits\t{old}\n"),
        )
        .unwrap();
        std::fs::write(c.ledger.join(".handed"), format!("finding: z\t{old}\n")).unwrap();
        std::fs::write(c.ledger.join(".paged"), "finding: z\n").unwrap();
        expire_skips(&c, sys::now());
        for f in [".skipped", ".handed", ".paged"] {
            assert_eq!(sys::slurp(&c.ledger.join(f)), "", "{f}");
        }
        assert!(super::super::ledger::log_text(&c.ledger)
            .contains("skip expired after 5h: finding: z (was: waits)"));
    }

    #[test]
    fn the_debounce_holds_a_pass_unless_a_line_is_urgent() {
        let s = Scratch::new("shep-nopass");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let u = Ere::new(&stats::urgent_re());
        assert_eq!(no_pass_why(&c, &u, "").as_deref(), Some("nothing due"));
        assert_eq!(no_pass_why(&c, &u, "finding: a\n"), None, "no pass has run");
        std::fs::write(
            c.ledger.join(".pass"),
            format!("id\t{}\t1\t%1\n", sys::now() - 300),
        )
        .unwrap();
        assert_eq!(
            no_pass_why(&c, &u, "finding: a\nfinding: b\n").as_deref(),
            Some("2 due, none urgent, last pass 5m ago")
        );
        assert_eq!(no_pass_why(&c, &u, "watch: a\n"), None, "urgent");
    }

    #[test]
    fn a_pass_is_at_it_unless_idle_or_gone_and_an_unread_one_only_while_young() {
        assert!(!still_at_it("idle", 1, 30));
        assert!(!still_at_it("gone", 1, 30));
        assert!(still_at_it("busy", 300, 30));
        assert!(still_at_it("unknown", 29, 30));
        assert!(!still_at_it("unknown", 30, 30));
    }

    #[test]
    fn with_no_pass_recorded_none_is_working() {
        let s = Scratch::new("shep-nolast");
        assert!(!last_working(&ctx(&s.0)));
    }

    #[test]
    fn a_line_the_debounce_may_hold_pages_that_much_later() {
        let s = Scratch::new("shep-unhandled-min");
        let c = ctx(&s.0);
        let u = Ere::new(&stats::urgent_re());
        assert_eq!(unhandled_min(&c, &u, "watch: a"), 60);
        assert_eq!(unhandled_min(&c, &u, "finding: a"), 75);
    }

    #[test]
    fn a_pass_starts_one_tick_slack_before_the_debounce_ends() {
        let s = Scratch::new("shep-slack");
        let mut c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let u = Ere::new(&stats::urgent_re());
        let held = |c: &Ctx, age_min: i64| {
            let start = sys::now() - age_min * 60;
            std::fs::write(c.ledger.join(".pass"), format!("id {start} 1 %1\n")).unwrap();
            no_pass_why(c, &u, "finding: a\n").is_some()
        };
        assert!(held(&c, 13));
        assert!(!held(&c, 14));
        c.debounce_min = 2;
        c.tick_slack_min = 9;
        assert!(held(&c, 0), "the slack is at most half the debounce");
        assert!(!held(&c, 1));
    }

    #[test]
    fn a_line_left_again_adds_to_its_own_streak_and_nothing_owed_ends_them() {
        let s = Scratch::new("shep-streak");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        let u = Ere::new(&stats::urgent_re());
        let file = c.ledger.join(".unhandled");
        let owed = |keys: &[&str]| Tally {
            owed: keys.iter().map(|k| format!("unhandled: {k}")).collect(),
            owed_keys: keys.iter().map(|k| k.to_string()).collect(),
            ..Tally::default()
        };
        count_unhandled(&c, &u, &owed(&["finding: a", "finding: b"]), false);
        count_unhandled(&c, &u, &owed(&["finding: b", "finding: c"]), false);
        let streaks = "finding: b\t2\nfinding: c\t1\n";
        assert_eq!(sys::slurp(&file), streaks);
        std::fs::write(c.ledger.join(".pass"), format!("id {} 1 %1\n", sys::now())).unwrap();
        count_unhandled(&c, &u, &owed(&["finding: b"]), false);
        assert_eq!(
            sys::slurp(&file),
            streaks,
            "a check the debounce holds counts nothing"
        );
        count_unhandled(&c, &u, &owed(&[]), true);
        assert_eq!(
            sys::slurp(&file),
            streaks,
            "a working pass may yet reach them"
        );
        count_unhandled(&c, &u, &owed(&[]), false);
        assert!(!file.exists());
    }

    #[test]
    fn a_working_passs_lines_come_back_plain_with_their_first_seen_time() {
        let s = Scratch::new("shep-early");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        std::fs::write(&c.functions, "lead\tfleet-lead\t*\tVerb: pass\n").unwrap();
        let t = Table::read(&c.functions).unwrap();
        let u = Ere::new(&stats::urgent_re());
        let now = sys::now();
        std::fs::write(c.ledger.join(".handed"), format!("finding: a\t{now}\n")).unwrap();
        std::fs::write(c.ledger.join(".due"), "finding: a\tx\t77\tfinding: a\n").unwrap();
        let due = ["finding: a".to_string()];
        let early = tally(&c, &t, &u, &due, now, true);
        assert_eq!((early.out.len(), early.owed.len()), (1, 0));
        assert_eq!(early.rows, "finding: a\tfleet-lead\t77\tfinding: a\n");
        let late = tally(&c, &t, &u, &due, now, false);
        assert_eq!((late.out.len(), late.owed.len()), (0, 1));
        assert_eq!(
            late.rows,
            "finding: a\tfleet-lead\t77\tunhandled: finding: a\n"
        );
    }
}
