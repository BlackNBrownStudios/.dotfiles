//! quarantine-expiry: which owner rows have test-quarantine entries about to end, and does each
//! row say so (`usage.txt`). It reads `hub quarantine soon`, finds each owner row through
//! `notes board --json`, and notes it with `notes ptask ... edit --detail`; it never touches the
//! quarantine. The Sentinel `quarantine-expiry` watch runs it.

use crate::ask::sys::{run, Opt};
use crate::json::{self, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

#[cfg(test)]
mod tests;

/// A dup chain longer than this is a sheet fault, read as the closed row it stops at.
const DUP_HOPS: usize = 5; // mechanism: no real chain has passed 2
/// Ids closed into the owner, or sent to it, a note names before it says "and N more".
const VIA_SHOWN: usize = 5; // mechanism: one readable detail line
/// How much of a failed board read an `unreadable:` line quotes.
const QUOTED: usize = 200; // mechanism: one line
const LANE: &str = "hub quarantine soon: unreadable: ";
const HUB: &str = "hub quarantine soon: ";

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn trim_nl(s: &str) -> &str {
    s.trim_end_matches('\n')
}

/// The lines of a stream as `while read` reads them: none for an empty one.
fn read_lines(s: &str) -> Vec<&str> {
    if s.is_empty() {
        return Vec::new();
    }
    s.strip_suffix('\n').unwrap_or(s).split('\n').collect()
}

/// The text of a `dropped: moved` reason up to the next stamp (` pr:`, ` ask:`): where a dropped
/// row's work went. Any other drop reason is a close: an id it cites never took the work.
fn moved_reason(marker: &str) -> Option<&str> {
    let b = marker.as_bytes();
    let pat = "dropped: moved";
    let mut from = 0;
    while let Some(p) = marker[from..].find(pat).map(|p| p + from) {
        let mut at = p + pat.len();
        from = p + 1;
        if b.get(at).is_some_and(|&c| word(c)) {
            continue;
        }
        if b.get(at) == Some(&b':') {
            at += 1;
        }
        let stamp = |k: usize| {
            let rest = &b[k..];
            let n = rest
                .iter()
                .skip(1)
                .take_while(|&&c| c.is_ascii_lowercase() || c == b'_')
                .count();
            rest.first() == Some(&b' ') && n > 0 && rest.get(1 + n) == Some(&b':')
        };
        let end = (at..b.len()).find(|&k| stamp(k)).unwrap_or(b.len());
        return Some(&marker[at..end]);
    }
    None
}

/// Each `[a-z][a-z0-9]*-[0-9]+` row id standing as a word in `s`, in order.
fn ids_in(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if !b[i].is_ascii_lowercase() || (i > 0 && word(b[i - 1])) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        while j < b.len() && (b[j].is_ascii_lowercase() || b[j].is_ascii_digit()) {
            j += 1;
        }
        let d = j
            + 1
            + b.get(j + 1..)
                .unwrap_or_default()
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
        if b.get(j) == Some(&b'-') && d > j + 1 && !b.get(d).is_some_and(|&c| word(c)) {
            out.push(s[i..d].to_string());
            i = d;
        } else {
            i += 1;
        }
    }
    out
}

fn is_done(r: &Value) -> bool {
    r.str_at("state") == "done"
}

fn id_of(r: &Value) -> String {
    r.at("id").text()
}

/// The rows a closed row's `dropped: moved` reason names, in order, itself left out.
fn fwd(r: &Value) -> Vec<String> {
    let me = id_of(r);
    let marker = r.at("marker").as_str().unwrap_or("");
    moved_reason(marker)
        .map(ids_in)
        .unwrap_or_default()
        .into_iter()
        .filter(|i| *i != me)
        .collect()
}

/// A feed read that came back as rows, or the reason it did not.
fn board(args: &[&str]) -> Result<Vec<Value>, String> {
    let mut words = vec!["notes", "board", "--json"];
    words.extend_from_slice(args);
    let got = run(
        &words,
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    match json::parse(&got.out).filter(|v| got.ok() && matches!(v.at("rows"), Value::Arr(_))) {
        Some(v) => Ok(v.at("rows").items().to_vec()),
        None => Err(json::head(trim_nl(&format!("{}{}", got.err, got.out)), QUOTED).to_string()),
    }
}

/// Every row the owner ids name, then each dup target or row a drop names not yet asked for, one
/// hop at a time.
fn rows_of(mut want: Vec<String>) -> Result<Vec<Value>, String> {
    let (mut found, mut asked) = (Vec::<Value>::new(), HashSet::<String>::new());
    for _ in 0..=DUP_HOPS {
        if want.is_empty() {
            break;
        }
        let args: Vec<&str> = want.iter().flat_map(|i| ["--id", i.as_str()]).collect();
        found
            .extend(board(&args).map_err(|e| format!("unreadable: notes board --json --id: {e}"))?);
        asked.extend(want.drain(..));
        let mut next: Vec<String> = Vec::new();
        for r in found.iter().filter(|r| is_done(r)) {
            match r.at("dup") {
                Value::Null => next.extend(fwd(r)),
                d if d.truthy() => next.push(d.text()),
                _ => {}
            }
        }
        next.retain(|d| !asked.contains(d));
        next.sort();
        next.dedup();
        want = next;
    }
    Ok(found)
}

/// moved[<id>]: the open human row a closed owner was sent to (no dup, and no row its drop names is
/// on a sheet): its copy on the same project's sheet reads "<text> (agent row <id>)", the first such
/// row in board order. One whole-board read, only when a row needs it.
fn sent_on(found: &[Value]) -> Result<BTreeMap<String, Value>, String> {
    let known: HashSet<String> = found.iter().map(id_of).collect();
    let mut dropped: BTreeMap<String, Value> = BTreeMap::new();
    for r in found {
        if is_done(r)
            && matches!(r.at("dup"), Value::Null)
            && !fwd(r).iter().any(|f| known.contains(f))
        {
            dropped
                .entry(id_of(r))
                .or_insert_with(|| r.at("project").clone());
        }
    }
    let mut moved = BTreeMap::new();
    if dropped.is_empty() {
        return Ok(moved);
    }
    let all = board(&[]).map_err(|e| format!("unreadable: notes board --json: {e}"))?;
    for r in all.iter().filter(|r| {
        r.str_at("owner") == "human"
            && r.str_at("state") == "open"
            && !matches!(r.at("id"), Value::Null)
    }) {
        let raw = r.at("raw").as_str().unwrap_or("");
        for (id, project) in &dropped {
            if *id != id_of(r)
                && project == r.at("project")
                && raw.contains(&format!("(agent row {id})"))
            {
                moved.entry(id.clone()).or_insert_with(|| r.clone());
            }
        }
    }
    Ok(moved)
}

/// The row that owns an id's entries: `id` the last one looked up, `row` its feed row (none when
/// no sheet has it), `via` the closed ids passed on the way, `moved` those of them sent to the human
/// sheet and `named` those whose drop named the next row.
#[derive(Default)]
struct Owner {
    id: String,
    row: Option<Value>,
    via: Vec<String>,
    moved: Vec<String>,
    named: Vec<String>,
}

struct Rows {
    found: Vec<Value>,
    moved: BTreeMap<String, Value>,
}

impl Rows {
    /// The open copy of a row, else any copy: a reopened row's old close is still in its version note.
    fn pick(&self, i: &str) -> Option<&Value> {
        let mine = |r: &&Value| id_of(r) == i;
        self.found
            .iter()
            .filter(mine)
            .find(|r| !is_done(r))
            .or_else(|| self.found.iter().find(mine))
    }

    /// A closed row hands on to its dup, else to the first open row its drop names (the first any
    /// sheet has, when none is open), else, when no sheet has a row it names, to its sheet copy.
    fn resolve(&self, id: &str) -> Owner {
        let mut o = Owner {
            id: id.to_string(),
            ..Owner::default()
        };
        loop {
            let r = self.pick(&o.id);
            let f = r.map(fwd).unwrap_or_default();
            let to = match r {
                Some(r) if is_done(r) => match r.at("dup") {
                    Value::Null => f
                        .iter()
                        .find(|x| self.pick(x).is_some_and(|p| !is_done(p)))
                        .or_else(|| f.iter().find(|x| self.pick(x).is_some()))
                        .cloned()
                        .or_else(|| self.moved.get(&o.id).map(id_of)),
                    d => Some(d.text()),
                },
                _ => None,
            };
            let undup = r.is_some_and(|r| matches!(r.at("dup"), Value::Null));
            let named = undup && to.as_ref().is_some_and(|t| f.contains(t));
            match to {
                Some(t) if o.via.len() < DUP_HOPS && t != o.id && !o.via.contains(&t) => {
                    let i = std::mem::replace(&mut o.id, t);
                    if undup && !named {
                        o.moved.push(i.clone());
                    }
                    if named {
                        o.named.push(i.clone());
                    }
                    o.via.push(i);
                }
                _ => {
                    o.row = r.cloned();
                    return o;
                }
            }
        }
    }
}

/// One `hub quarantine soon` line: repo, owner row, entries, end date, days left.
struct Soon<'a> {
    repo: &'a str,
    row: &'a str,
    n: i64,
    ends: &'a str,
    left: &'a str,
}

fn soon_lines(soon: &str) -> Vec<Soon<'_>> {
    soon.split('\n')
        .filter_map(|l| {
            let mut c = l.splitn(5, '\t');
            let mut next = || c.next().unwrap_or("");
            let (repo, row, n, ends, left) = (next(), next(), next(), next(), next());
            (!repo.is_empty()).then(|| Soon {
                repo,
                row,
                n: n.trim().parse().unwrap_or(0),
                ends,
                left,
            })
        })
        .collect()
}

/// What pass 1 sums per owning row and end date, so a row that took several dups is noted once.
#[derive(Default)]
struct Sum {
    total: i64,
    via_ids: String,
    via_n: usize,
    via_moved: bool,
    via_named: bool,
    seen: HashSet<String>,
}

fn n_rows(n: usize) -> String {
    if n == 1 {
        "1 owner row".into()
    } else {
        format!("{n} owner rows")
    }
}

/// The detail line a row's entries ending get.
fn note_of(mark: &str, s: &Sum, today: &str) -> String {
    let t = s.total;
    let mut its = if t == 1 {
        "1 entry of this row".to_string()
    } else {
        format!("{t} entries of this row")
    };
    let mut ids = s.via_ids.clone();
    if s.via_n > VIA_SHOWN {
        ids += &format!(" and {} more", s.via_n - VIA_SHOWN);
    }
    let how = match (s.via_moved, s.via_named) {
        (true, true) => "closed into it, sent to it from the agent board or dropped as moved to it",
        (true, false) => "closed into it or sent to it from the agent board",
        (false, true) => "closed into it or dropped as moved to it",
        _ => "closed into it as dups",
    };
    if !ids.is_empty() {
        its += &format!(" and of the rows {how} ({ids})");
    }
    its += if t == 1 {
        " stops being quarantined then and counts"
    } else {
        " stop being quarantined then and count"
    };
    format!("{mark} {its} as red in every gate and nightly again. Lift each that meets the bar (quarantine.py lift) or fix it before then; an entry is never renewed (Sentinel quarantine-expiry, {today})")
}

/// Why an owner row's entries have no open row to hold their note.
fn no_owner(o: &Owner, row: &Value) -> String {
    let (via, oid) = (o.via.join(" -> "), &o.id);
    match row.at("dup") {
        d if d.truthy() && o.via.len() >= DUP_HOPS => {
            format!("closed into a dup chain over {DUP_HOPS} deep ({via} -> {oid} -> {}), so no open row owns them", d.text())
        }
        d if d.truthy() => format!(
            "closed into a dup loop ({via} -> {oid} -> {}), so no open row owns them",
            d.text()
        ),
        _ if !via.is_empty() && o.via.last().is_some_and(|l| o.named.contains(l)) => {
            format!(
                "moved on to {oid} ({via} -> {oid}), which is closed too, so no open row owns them"
            )
        }
        _ if !via.is_empty() => {
            format!("closed as a dup of {oid}, which is closed too, so no open row owns them")
        }
        _ => "the row is closed, so no open row owns them".into(),
    }
}

/// How an owner row's entries reached the open row that owns them, as "; <oid> owns them (...)".
fn owned_by(o: &Owner, row: &str) -> String {
    let (via, oid) = (o.via.join(" -> "), &o.id);
    if via == row && o.moved.join(" ") == row {
        format!("; {oid} owns them ({row} was sent to the human sheet as it)")
    } else if via == row && o.named.join(" ") == row {
        format!("; {oid} owns them ({row} was dropped as moved to it)")
    } else if via == row {
        format!("; {oid} owns them ({row} was closed as its dup)")
    } else if !via.is_empty() {
        let mut s = format!("; {oid} owns them (closed into it: {via} -> {oid}");
        if !o.moved.is_empty() {
            s += &format!("; {} went to the human sheet", o.moved.join(", "));
        }
        if !o.named.is_empty() {
            s += &format!("; {} moved on when dropped", o.named.join(", "));
        }
        s + ")"
    } else {
        String::new()
    }
}

/// Adds the note to the row; the reason when notes refuses it.
fn note_row(row: &Value, note: &str) -> Result<(), String> {
    let (profile, project, raw) = (
        row.at("profile").text(),
        row.at("project").text(),
        row.at("raw").text(),
    );
    let mut words = vec!["notes", "--profile", &profile, "ptask", &project];
    if row.at("owner").text() == "agent" {
        words.extend(["--owner", "agent"]);
    }
    words.extend(["--exact", "edit", "--detail", note, "--", &raw]);
    let got = run(
        &words,
        &Opt {
            mute: true,
            capture_err: true,
            ..Opt::default()
        },
    );
    if got.ok() {
        Ok(())
    } else {
        Err(trim_nl(&got.err).replace('\n', "; "))
    }
}

/// What `hub quarantine soon` said: its exit, its rows, the lanes whose last read failed, and the
/// ends that are not dates.
struct Hub {
    rc: i32,
    soon: String,
    lanes: Vec<String>,
    undated: Vec<String>,
}

/// Reads the quarantine, or the exit when it cannot be read or nothing ends soon.
fn read_hub() -> Result<Hub, i32> {
    let hub = run(
        &["hub", "quarantine", "soon"],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    let errs = read_lines(&hub.err);
    let (lanes, undated): (Vec<&str>, Vec<&str>) =
        errs.iter().copied().partition(|e| e.starts_with(LANE));
    let errs = errs.join(";");
    if hub.code > 1 && lanes.is_empty() {
        println!("unreadable: {errs}");
        return Err(2);
    }
    let soon = trim_nl(&hub.out).to_string();
    if soon.is_empty() && hub.code == 0 {
        println!("No quarantine entry is about to end");
        return Err(0);
    }
    let own = |v: Vec<&str>| v.into_iter().map(String::from).collect();
    Ok(Hub {
        rc: hub.code,
        soon,
        lanes: own(lanes),
        undated: own(undated),
    })
}

/// Every row the owner ids lead to, the sheet copies of dropped owners included.
fn load_rows(lines: &[Soon]) -> Result<Rows, String> {
    let mut want: Vec<String> = lines
        .iter()
        .filter(|l| !l.row.is_empty())
        .map(|l| l.row.to_string())
        .collect();
    want.sort();
    want.dedup();
    let mut found = rows_of(want)?;
    let moved = sent_on(&found)?;
    found.extend(moved.values().cloned());
    Ok(Rows { found, moved })
}

/// Pass 1: each owner row and the row that owns its entries, summed per owning row and end date,
/// so a row that took several dups is noted once with all of them.
fn sum_owners(rows: &Rows, lines: &[Soon]) -> (Vec<Owner>, HashMap<String, Sum>) {
    let mut sums: HashMap<String, Sum> = HashMap::new();
    let owners = lines
        .iter()
        .map(|l| {
            let o = if l.row.is_empty() {
                Owner::default()
            } else {
                rows.resolve(l.row)
            };
            if let Some(r) = o.row.as_ref().filter(|r| !is_done(r)) {
                let s = sums.entry(format!("{}|{}", id_of(r), l.ends)).or_default();
                s.total += l.n;
                if id_of(r) != l.row && s.seen.insert(l.row.to_string()) {
                    s.via_moved |= !o.moved.is_empty();
                    s.via_named |= !o.named.is_empty();
                    s.via_n += 1;
                    if s.via_n <= VIA_SHOWN {
                        let sep = if s.via_ids.is_empty() { "" } else { ", " };
                        s.via_ids += &format!("{sep}{}", l.row);
                    }
                }
            }
            o
        })
        .collect();
    (owners, sums)
}

/// Why an owner row's entries have no open row, or none when an open row owns them.
fn unowned(l: &Soon, o: &Owner) -> Option<String> {
    if l.row.is_empty() {
        return Some("no row owns them".into());
    }
    match &o.row {
        None if o.via.is_empty() => Some("the row is on no sheet, so no open row owns them".into()),
        None => Some(format!(
            "closed as a dup of {}, which is on no sheet, so no open row owns them",
            o.id
        )),
        Some(r) if is_done(r) => Some(no_owner(o, r)),
        Some(_) => None,
    }
}

/// Pass 2's counts, and what each owning row and end date came to, so a second owner row of the
/// same pair reads the same.
#[derive(Default)]
struct Tally {
    entries: i64,
    noted: usize,
    pending: usize,
    closed: usize,
    failed: usize,
    next: String,
    outcome: HashMap<String, String>,
}

impl Tally {
    /// Count one quarantine end, print its line, and note its owner row when it has one.
    fn entry(&mut self, l: &Soon, o: &Owner, sums: &HashMap<String, Sum>, dry: bool, today: &str) {
        self.entries += l.n;
        if self.next.is_empty() {
            self.next = format!("{}, {}d", l.ends, l.left);
        }
        let they = if l.n == 1 {
            "1 entry ends".to_string()
        } else {
            format!("{} entries end", l.n)
        };
        let who = if l.row.is_empty() {
            "no owner row"
        } else {
            l.row
        };
        let what = format!("{who}: {they} {} ({}d) in {}", l.ends, l.left, l.repo);
        let row = match (unowned(l, o), o.row.as_ref()) {
            (None, Some(row)) => row,
            (why, _) => {
                self.closed += 1;
                println!("{what}; {}", why.unwrap_or_default());
                return;
            }
        };
        let key = format!("{}|{}", o.id, l.ends);
        let said = self.note(
            row,
            &key,
            &format!("quarantine ends {}:", l.ends),
            sums.get(&key),
            dry,
            today,
        );
        println!("{what}{}; {said}", owned_by(o, l.row));
    }

    fn count(&mut self, said: &str) {
        if said.starts_with("noted") {
            self.noted += 1;
        } else if said.starts_with("would") {
            self.pending += 1;
        } else {
            self.failed += 1;
        }
    }

    /// What became of an open owning row's note: there already, would be added, added, or refused.
    fn note(
        &mut self,
        row: &Value,
        key: &str,
        mark: &str,
        sum: Option<&Sum>,
        dry: bool,
        today: &str,
    ) -> String {
        if let Some(was) = self.outcome.get(key) {
            let was = was.clone();
            self.count(&was);
            return was;
        }
        let there = row
            .at("details")
            .items()
            .iter()
            .any(|d| d.as_str().is_some_and(|d| d.starts_with(mark)));
        let said = if there {
            "noted".to_string()
        } else if dry {
            "would note".to_string()
        } else {
            let none = Sum::default();
            match note_row(row, &note_of(mark, sum.unwrap_or(&none), today)) {
                Ok(()) => "noted on the row now".to_string(),
                Err(e) => format!("could not note the row: {e}"),
            }
        };
        self.count(&said);
        self.outcome.insert(key.to_string(), said.clone());
        said
    }

    /// The last line: the totals, then what kept it from a clear.
    fn summary(&self, rows: usize, hub: &Hub) -> String {
        let mut line = if rows == 0 {
            "No quarantine entry with a date ends soon".to_string()
        } else {
            let (e, n) = (self.entries, self.noted);
            format!(
                "{e} quarantine entries over {} end soon (next {}): {n} noted",
                n_rows(rows),
                self.next
            )
        };
        if self.closed > 0 {
            line += &format!(", {} with no open owner row", self.closed);
        }
        if self.failed > 0 {
            line += &format!(", {} could not be noted", self.failed);
        }
        if !hub.undated.is_empty() {
            line += &format!(
                "; {} with an end that is not a date",
                n_rows(hub.undated.len())
            );
        }
        match hub.lanes.len() {
            0 => {}
            1 => line += "; 1 lane unreadable",
            n => line += &format!("; {n} lanes unreadable"),
        }
        line
    }
}

/// The tool: exit 0 clear, 1 an entry with no open owner row, a row not noted (yet), or an end that
/// is not a date, 2 the quarantine or board could not be read.
pub fn cli(args: &[String]) -> i32 {
    let dry = match args.first().map(String::as_str) {
        None | Some("") => false,
        Some("--dry-run") => true,
        Some("-h" | "--help") => {
            print!("{}", include_str!("usage.txt"));
            return 0;
        }
        Some(a) => {
            eprintln!("quarantine-expiry: unknown argument: {a}");
            return 64;
        }
    };
    let hub = match read_hub() {
        Ok(h) => h,
        Err(code) => return code,
    };
    let lines = soon_lines(&hub.soon);
    let rows = match load_rows(&lines) {
        Ok(r) => r,
        Err(e) => {
            println!("{e}");
            return 2;
        }
    };
    let (owners, sums) = sum_owners(&rows, &lines);
    let today = crate::clock::local_day(crate::clock::now());
    let mut t = Tally::default();
    for (l, o) in lines.iter().zip(&owners) {
        t.entry(l, o, &sums, dry, &today);
    }
    for e in &hub.undated {
        println!(
            "{}; its entries cannot be counted until the end is a date",
            e.strip_prefix(HUB).unwrap_or(e)
        );
    }
    for e in &hub.lanes {
        println!(
            "{}, so its entries are not read",
            e.strip_prefix(HUB).unwrap_or(e)
        );
    }
    println!("{}", t.summary(lines.len(), &hub));
    // A red wins over unreadable: it names work to do now. hub's own exit 1 too: an undated end it
    // reported with no stderr line is still not a clear.
    if t.closed + t.failed + t.pending > 0 || !hub.undated.is_empty() || hub.rc == 1 {
        return 1;
    }
    i32::from(!hub.lanes.is_empty()) * 2
}
