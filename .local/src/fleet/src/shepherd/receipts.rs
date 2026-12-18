//! Receipts: due lines in, out the ones a pass still owes. Every line a pass is given is answered by
//! moving it (a mark or escalate, so it is no longer due) or by `fleet-shepherd skip`: a skipped
//! line stays out while it is still due, and a line the last pass was given and left as it was
//! comes back first, as `unhandled:`. That is the proof the shepherd handled what it saw. Only a
//! line handed to a pass (`.handed`) can be owed: a run that starts no pass ([`no_pass_why`])
//! checks with FLEET_SHEPHERD_HAND=0, so a line it held back comes to the next pass plain. While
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
use crate::acct::accounts::env_set;
use crate::ere::Ere;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A due line's identity across passes ([`Keyer::key`]), its patterns compiled once.
pub struct Keyer {
    target: Ere,
    pace_target: Ere,
    landing: Ere,
    critical: Ere,
    basis: Ere,
    minutes: Ere,
}

impl Keyer {
    pub fn new() -> Keyer {
        Keyer {
            target: Ere::new(r"^(((nudge|escalate) )?[A-Za-z]+: )([^ /]+/)[^ ]+ \[(%[0-9]+)\]"),
            pace_target: Ere::new(r"([^ /,]+/)[^ ,]+ \[(%[0-9]+)\]"),
            landing: Ere::new("^(landing: [^ ]+) .*"),
            critical: Ere::new("^(critical: [^ ]+ PR #[0-9]+) .*"),
            basis: Ere::new(r"(, expected [0-9]+m) \(([^()]|\([^()]*\))*\)"),
            minutes: Ere::new("[0-9]+m"),
        }
    }

    /// The key of each line of `text`, a line each: no `unhandled:` lead, no ledger call, the
    /// target's window index replaced by its pane id (`hub/dotfiles:6 [%37]` -> `hub/%37`; every
    /// line that names a target carries the tag: nudge, escalate, overdue, limit, pace: parked),
    /// minute counts as Nm, and an overdue line's basis dropped: its `(project-median(274) x1.06
    /// (n=1019))` moves whenever a phase closes, so a skip stored under it stopped matching. A
    /// landing line keeps its project alone, a critical line its target and PR.
    pub fn key(&self, text: &str) -> String {
        text.lines()
            .map(|l| self.key_line(l))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn key_line(&self, line: &str) -> String {
        let mut l = line.strip_prefix("unhandled: ").unwrap_or(line).to_string();
        if let Some(i) = l.find("; then: ") {
            l.truncate(i);
        }
        l = sub(&self.target, &l, r"\1\4\5", false);
        if l.starts_with("pace: parked ") {
            l = sub(&self.pace_target, &l, r"\1\2", true);
        }
        l = sub(&self.landing, &l, r"\1", false);
        l = sub(&self.critical, &l, r"\1", false);
        l = sub(&self.basis, &l, r"\1", false);
        self.minutes.replace(&l, "Nm", true)
    }
}

/// sed's `s/<re>/<with>/` (`all`: `/g`) with `\1` to `\9` in `with` standing for the groups. A `/g`
/// pattern must not open on `^`: each match after the first is searched for from its own start.
fn sub(re: &Ere, text: &str, with: &str, all: bool) -> String {
    let mut out = String::new();
    let mut at = 0;
    while let Some(g) = re.captures(&text[at..]) {
        let rest = &text[at..];
        let Some((a, b)) = g[0] else { break };
        out.push_str(&rest[..a]);
        let mut w = with.chars();
        while let Some(c) = w.next() {
            match (c, w.clone().next().and_then(|d| d.to_digit(10))) {
                ('\\', Some(d)) => {
                    w.next();
                    if let Some(Some((x, y))) = g.get(d as usize) {
                        out.push_str(&rest[*x..*y]);
                    }
                }
                _ => out.push(c),
            }
        }
        at += b;
        if a == b {
            let Some(c) = text[at..].chars().next() else {
                break;
            };
            out.push(c);
            at += c.len_utf8();
        }
        if !all {
            break;
        }
    }
    out.push_str(text.get(at..).unwrap_or_default());
    out
}

fn file(ctx: &Ctx, name: &str) -> PathBuf {
    ctx.ledger.join(name)
}

/// Field `i` of a tab-separated row, as awk -F'\t' reads it (empty past the last).
fn field(row: &str, i: usize) -> &str {
    row.split('\t').nth(i).unwrap_or("")
}

/// Field `i` of the first row of `text` whose first field is `key`.
fn lookup<'a>(text: &'a str, key: &str, i: usize) -> &'a str {
    text.lines()
        .find(|r| field(r, 0) == key)
        .map_or("", |r| field(r, i))
}

/// Keep the rows of the file `keep` keeps, rewritten through `.tmp` like the awk filters it replaces.
fn filter_rows(p: &Path, keep: impl Fn(&str) -> bool) {
    let body: String = sys::slurp(p)
        .lines()
        .filter(|r| keep(r))
        .map(|r| format!("{r}\n"))
        .collect();
    let _ = sys::replace(p, &body);
}

/// Whether the pass running now is still at it: `.pass` names one and its claude is neither idle
/// nor gone (a status it cannot read counts as working).
pub fn last_working(ctx: &Ctx) -> bool {
    let id = stats::read_pass(&ctx.ledger).id;
    if id.is_empty() {
        return false;
    }
    let st = crate::front::local()
        .map(|l| stats::Reader::new(l, ctx.ledger.clone()).status(&id))
        .unwrap_or_default();
    st != "idle" && st != "gone"
}

/// Minutes a handed line may go unanswered before it pages: UNHANDLED for an urgent line, and the
/// debounce more for any other, which may wait that long for its pass.
pub fn unhandled_min(ctx: &Ctx, urgent: &Ere, line: &str) -> i64 {
    if urgent.is_match(line) {
        ctx.unhandled_min
    } else {
        ctx.unhandled_min + ctx.debounce_min
    }
}

/// Why this run starts no pass (`None`: start one). Nothing due starts none; something due starts
/// one once `--debounce-min` (less the tick slack) has passed since the last pass started, or at
/// once for a line the urgent pattern matches.
pub fn no_pass_why(ctx: &Ctx, due: &str) -> Option<String> {
    if due.is_empty() {
        return Some("nothing due".into());
    }
    let urgent = Ere::new(&stats::urgent_re());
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
    let old = sys::slurp(&p);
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
    let _ = sys::replace(&p, &body);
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
fn page_owed(ctx: &Ctx, line: &str, key: &str, mins: i64, paged: &mut HashSet<String>) {
    if paged.contains(key) {
        return;
    }
    let target = Ere::new(r"^(nudge|escalate) [A-Z]+: ([^ /]+/[^ ]+:[0-9]+)").group(line, 2);
    let shown = line.find("; then: ").map_or(line, |i| &line[..i]);
    let text = format!("unhandled {mins}m: {shown}");
    let r = format!("tmux:{target}");
    let mut args = vec!["-p", "high", "-t", "shepherd"];
    if !target.is_empty() {
        args.extend(["-r", &r]);
    }
    args.push(&text);
    sys::page(&args);
    let _ = sys::append(&file(ctx, ".paged"), &format!("{key}\n"));
    paged.insert(key.to_string());
}

/// The due lines a pass still owes, owed (`unhandled: `) ones first; the ledger files updated.
pub fn receipts(ctx: &Ctx, table: &Table, due: &[String]) -> Vec<String> {
    for f in [".due", ".skipped", ".paged", ".handed"] {
        sys::touch(&file(ctx, f));
    }
    let now = sys::now();
    let early = last_working(ctx);
    expire_skips(ctx, now);
    let t = tally(ctx, table, due, now, early);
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
    if env_set("FLEET_SHEPHERD_HAND").as_deref() != Some("0") {
        hand_keys(ctx, &t.given.join("\n"));
    }
    // a rename, because skip reads it too
    let _ = sys::replace(&file(ctx, ".due"), &t.rows);
    count_unhandled(ctx, &t, early);
    t.owed
        .into_iter()
        .chain(t.out)
        .filter(|l| !l.is_empty())
        .collect()
}

/// Each due line keyed, skipped ones left out, and the handed ones a finished pass left owed (paged
/// once past their minutes); the `.due` rows for them all.
fn tally(ctx: &Ctx, table: &Table, due: &[String], now: i64, early: bool) -> Tally {
    let k = Keyer::new();
    let urgent = Ere::new(&stats::urgent_re());
    let skipped_text = sys::slurp(&file(ctx, ".skipped"));
    let skipped: HashSet<&str> = skipped_text.lines().map(|r| field(r, 0)).collect();
    let last = sys::slurp(&file(ctx, ".due"));
    let handed_text = sys::slurp(&file(ctx, ".handed"));
    let mut paged: HashSet<String> = sys::slurp(&file(ctx, ".paged"))
        .lines()
        .map(str::to_string)
        .collect();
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
            if mins >= unhandled_min(ctx, &urgent, line) {
                page_owed(ctx, line, &key, mins, &mut paged);
            }
        } else {
            t.out.push(line.clone());
        }
        let seen = if seen.is_empty() {
            now.to_string()
        } else {
            seen.to_string()
        };
        let lead = if owe { "unhandled: " } else { "" };
        t.rows += &format!("{key}\t{}\t{seen}\t{lead}{line}\n", table.role(line));
    }
    t
}

/// Count each owed line's streak in `.unhandled`. A line the debounce holds is waiting its turn, so
/// that check is not one more in the streak. Each owed line carries its own count, so two passes
/// that each leave a different line are no streak; only the same line left again is (2026-11-11:
/// disjoint lines read as stuck). Nothing owed, and no pass still working, ends every streak.
fn count_unhandled(ctx: &Ctx, t: &Tally, early: bool) {
    let p = file(ctx, ".unhandled");
    if t.owed.is_empty() {
        if !early {
            let _ = std::fs::remove_file(&p);
        }
        return;
    }
    let all: Vec<&str> = t.owed.iter().chain(&t.out).map(String::as_str).collect();
    if no_pass_why(ctx, &(all.join("\n") + "\n")).is_some() {
        return;
    }
    sys::touch(&p);
    let old = sys::slurp(&p);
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
    let _ = sys::replace(&p, &body);
}

/// `due-keys`: the key of each non-empty stdin line, a line each.
pub fn due_keys_op() -> i32 {
    let mut all = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut all);
    let k = Keyer::new();
    for l in all.lines().filter(|l| !l.is_empty()) {
        println!("{}", k.key(l));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shepherd::cli::tests::ctx;
    use crate::test_util::Scratch;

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
            ("critical: hub/a:1 PR #2935 holds 3 rows", "critical: hub/a:1 PR #2935"),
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
    fn sub_reads_group_references_and_keeps_the_rest() {
        let re = Ere::new("(a+)(b)");
        assert_eq!(sub(&re, "xaabyab", r"\2\1", false), "xbaayab");
        assert_eq!(sub(&re, "xaabyab", r"\2\1", true), "xbaayba");
        assert_eq!(sub(&re, "none", r"\1", true), "none");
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
        let out = receipts(&c, &t, &due);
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
        assert!(sys::slurp(&c.ledger.join("log.md"))
            .contains("skip expired after 5h: finding: z (was: waits)"));
    }

    #[test]
    fn the_debounce_holds_a_pass_unless_a_line_is_urgent() {
        let s = Scratch::new("shep-nopass");
        let c = ctx(&s.0);
        std::fs::create_dir_all(&c.ledger).unwrap();
        assert_eq!(no_pass_why(&c, "").as_deref(), Some("nothing due"));
        assert_eq!(no_pass_why(&c, "finding: a\n"), None, "no pass has run");
        std::fs::write(
            c.ledger.join(".pass"),
            format!("id\t{}\t1\t%1\n", sys::now() - 300),
        )
        .unwrap();
        assert_eq!(
            no_pass_why(&c, "finding: a\nfinding: b\n").as_deref(),
            Some("2 due, none urgent, last pass 5m ago")
        );
        assert_eq!(no_pass_why(&c, "watch: a\n"), None, "urgent");
    }
}
