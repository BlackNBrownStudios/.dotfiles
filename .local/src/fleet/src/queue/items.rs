//! The items engine: an item file read as the JSON object every reader of the queue takes (`list
//! --json`, stats, show, the hub, dispatch), and a listing of files read as one array. List, next and show
//! (lists.rs) call `list_value` and `one_value` in process, and `files_in` is the files a listing reads.
//! `--order <states...>` sorts the listing into the queue order before it is printed (order's doc,
//! with its --classes, --mix-cache, --age-step, --age-now and --feed).
//!
//! `item-list [--brief] [--heads <keys>] [--states <words> [--date D] [--since D]]`: the files named one a
//! line on stdin, or with --states the item files in those states (`files_in`: each state oldest first, done one
//! day or every day from --since on, which wins) -> one JSON array, the listed active files in their order, then the listed done ones.
//! `--unlock-fd <n>`: the bash's shared lock on fd n is let go once the active files are read, before
//! done/ and any hold probe: the lock covers the active states alone, and done/ holds most of the
//! queue (12k files), so reading it under the lock held every writer off for seconds while hub,
//! agent-web and dispatch listed it (ar-5532).
//!
//! An item is every header key (the last of a repeated key, where it first stands), then weight,
//! state, file, task and comments, then the fields `derive` adds. The rules (after, tags, weight)
//! read a key's first value.
//!
//! `ready` is when the item could first start: queued, or the finish of its last `after:` item or
//! the time of its `at/` tag when that came later, so a deliberate hold is not read as waiting, or
//! its return to the queue (`requeued`) when later still; none while any hold is pending (after:,
//! at/, ask/, pr/, nightly/, hold/, rbw/, ci/). A restarted item with a `first_started` also carries
//! `first_ready`, the same time without its return, which stats reads its chain handoff from. A hold
//! that released by an event (ask answered, PR merged) leaves ready at queued: its time is not
//! recorded. The one rule for an item's wait: `stats` medians it, the hub shows it, fleet-bench ages
//! the queued step from it.
//! A queued item whose body's last Blocked or Unblocked heading is `## Blocked ...` (a session's
//! blocked note, landing.md) holds on it, so dispatch never starts it and the age check does not age
//! it; a later `## Unblocked ...` heading releases it. Why: binks-zai-rate-limit sat 6 days in
//! queued/ with a Blocked section, read as runnable and aged as a stuck queue (ar-4471).
//! A queued item whose `outside_hold` names what holds it from outside dispatch (fleet-dispatch
//! outside_mark: a red cluster) has no ready either,
//! but no hold: dispatch still weighs it each pass and starts it once that hold lets go. Its
//! `outside_cleared` (when dispatch last saw it let go) counts as a return to the queue, as
//! `requeued` does; one that started before a pass cleared its mark is ready at its start, since the
//! red let it go at most one pass before. Why: the queued age p90 counted each outage's held items
//! twice, once on the outage's own watch and again as a stuck queue (ar-4554, ask eUUTE6).
//! An item with no weight line gets weight_of's answer, so every reader sees a weight, and one with
//! no priority line reads high, add's default: a missing key there broke every read of the queue
//! (ar-1399).
//! `row` is the "<board>:<key>" of the sheet row the item closes on merge, the board being the
//! item's project or the one its `board` key names (story.rs `project_board`): its `row:` (file_story,
//! link_row), else the board row it was promoted from (`from: board:`), else no key: an item whose
//! story row was never filed writes `row:` empty, and "" as a row broke judge-eval (ar-1551). The
//! one definition agent-land, fleet-dispatch and judge-eval read, whatever the item's origin.
//! `by` is who started the item's session, the one answer every reader takes (owners.json
//! row): dispatch (a dispatch run), resume (a restore), hand (a hand start through
//! fleet-dispatch, a scratch send), ask (ask-resume's headless run of an answered ask, from:
//! ask:<id>). An origin this map does not name reads as written; an item with no origin (a
//! --running record, from: session or item:<slug>) has no `by`, which every reader takes as not
//! dispatch.
//!
//! Exit: 0 done; 64 a call.

use super::cli::QueueCall;
use crate::queue_item::Item;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::os::fd::FromRawFd;
use std::path::{Path, PathBuf};

use super::addops::map;
use super::addsteps::weight_of;
use super::cli::hold_world;
use super::gate;
use super::hold::{self, Eval};
use super::owners::{self, skip_unslugged};
use super::store::{self, ACTIVE};
use super::storyprio::RowsRead;
use agent_core::at_gate::At;
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::ere::word_char;
use fleet_base::json::Value;
use project_map::Registry;

/// The ops, each with whether it reads the hold world, and its own flags.
const OPS: [(&str, bool, &[&str]); 1] = [(
    "item-list",
    true,
    &[
        "--brief",
        "--heads",
        "--unlock-fd",
        "--order",
        "--classes",
        "--mix-cache",
        "--age-step",
        "--age-now",
        "--feed",
        "--states",
        "--date",
        "--since",
    ],
)];

/// One item file as read: its header pairs in order, the first value of each key, and its body.
struct Read1 {
    file: String,
    state: String,
    /// The header pairs the record keeps (all, or a --heads listing's keys).
    kv: Vec<(String, String)>,
    /// Every header key's first value.
    first: HashMap<String, String>,
    /// Whether any `slug:` line has a value.
    slugged: bool,
    task: String,
    comments: Vec<String>,
}

impl Read1 {
    fn first(&self, key: &str) -> &str {
        self.first.get(key).map(String::as_str).unwrap_or("")
    }
}

/// A header line's key and value, as the header reader reads one: the key up to the first colon (never empty),
/// the value after it with its leading spaces dropped.
fn hdr(line: &str) -> Option<(&str, &str)> {
    let i = line.find(':').filter(|&i| i > 0)?;
    Some((&line[..i], line[i + 1..].trim_start_matches(' ')))
}

/// Read item file `f`. `keep`: only these header keys in the record, and the header alone (--heads);
/// the first values still read every key. `brief`: the task cut (brief). A file gone by the time it
/// is read is no item: read as one, it kept its listed state and lost every header, and stats
/// crashed on its missing queued: (ar-1405).
fn read_item(dir: &str, f: &str, keep: Option<&[String]>, brief_task: bool) -> Option<Read1> {
    let text = String::from_utf8_lossy(&fs::read(f).ok()?).into_owned();
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let (mut kv, mut first, mut slugged) = (Vec::new(), HashMap::new(), false);
    let mut body: Option<Vec<&str>> = None;
    for l in lines {
        if let Some(b) = body.as_mut() {
            b.push(l);
            continue;
        }
        if l == "---" {
            if keep.is_some() {
                break;
            }
            body = Some(Vec::new());
            continue;
        }
        if let Some((k, v)) = hdr(l) {
            if keep.is_none_or(|ks| ks.iter().any(|x| x == k)) {
                kv.push((k.to_string(), v.to_string()));
            }
            slugged |= k == "slug" && !v.is_empty();
            first.entry(k.to_string()).or_insert_with(|| v.to_string());
        }
    }
    let joined = body.map(|b| b.join("\n")).unwrap_or_default();
    let (task, comments) = hold::split_comments(joined.trim_end_matches('\n'));
    let task = if brief_task {
        brief(task)
    } else {
        task.to_string()
    };
    Some(Read1 {
        file: f.to_string(),
        state: store::state_of(Path::new(dir), f),
        kv,
        first,
        slugged,
        task,
        comments: comments.into_iter().map(String::from).collect(),
    })
}

/// A `## Blocked` or `## Unblocked` heading's text after the word, and whether it blocks; `ascii`
/// reads the word's end as awk's `[^A-Za-z0-9_]` does, else as a jq `\b`.
fn blocked_heading(l: &str, ascii: bool) -> Option<bool> {
    let r = l.strip_prefix("## ")?;
    let (un, r) = match r.strip_prefix("Un").or_else(|| r.strip_prefix("un")) {
        Some(r) => (true, r),
        None => (false, r),
    };
    let r = r
        .strip_prefix("Blocked")
        .or_else(|| r.strip_prefix("blocked"))?;
    let ends = match r.chars().next() {
        None => true,
        Some(c) if ascii => !(c.is_ascii_alphanumeric() || c == '_'),
        Some(c) => !word_char(c),
    };
    ends.then_some(!un)
}

/// A task cut to its first line, the lines that name a plan phase (order.rs chain_high, which
/// orders a listing) and its last `## Blocked`/`## Unblocked` heading (the line derive's hold
/// reads), so a --brief listing's order and hold are the full one's from a fraction of the text: a
/// full read slurped a week of done bodies, 52-170M a scorecard read (ar-9435).
fn brief(t: &str) -> String {
    let mut it = t.split('\n');
    let mut out = it.next().unwrap_or("").to_string();
    let mut last = None;
    for l in it {
        if hold::phase_line(l) {
            out.push('\n');
            out.push_str(l);
        }
        if blocked_heading(l, true).is_some() {
            last = Some(l);
        }
    }
    if let Some(l) = last {
        out.push('\n');
        out.push_str(l);
    }
    out
}

/// A comment line as `{at, by, text}`: `<at> <by>: <text>`, at and by holding no space. None for
/// any other line.
fn comment(l: &str) -> Option<Value> {
    let (at, rest) = l.split_once(' ')?;
    let (by, text) = rest.split_once(' ')?;
    let by = by
        .strip_suffix(':')
        .filter(|b| !at.is_empty() && !b.is_empty())?;
    Some(Value::obj(vec![
        ("at", Value::Str(at.into())),
        ("by", Value::Str(by.into())),
        ("text", Value::Str(text.into())),
    ]))
}

/// What an item's object takes from outside its file: the hold of a queued item and the open PR a
/// validate item is stacked on (hold-for), the PRs a queued land step waits for the merge of
/// (owners.rs `awaits`), why a wait on open work is over (Hold::cleared), a weight for an item with no
/// weight line (weight_of), and the latest finish of its `after:` items.
#[derive(Default)]
struct Side {
    hold: String,
    stack: String,
    awaits: String,
    cleared: String,
    weight: String,
    afin: String,
}

impl Side {
    fn any(&self) -> bool {
        !(self.hold.is_empty()
            && self.stack.is_empty()
            && self.awaits.is_empty()
            && self.cleared.is_empty()
            && self.weight.is_empty()
            && self.afin.is_empty())
    }
}

/// A key's string value, as jq's `.key // ""` reads one.
fn sv<'a>(o: &'a Value, k: &str) -> &'a str {
    o.get(k).and_then(Value::as_str).unwrap_or("")
}

/// A key's string value when it has one (`.key // empty`).
fn opt(o: &Value, k: &str) -> Option<String> {
    o.get(k).and_then(Value::as_str).map(String::from)
}

/// The epoch of local time `<s>` (YYYY-MM-DDTHH:MM), two passes over the zone offset so a time
/// next to a clock change reads as the zone's.
fn lepoch(s: &str) -> Option<i64> {
    let l = clock::from_utc_iso(&format!("{s}:00Z")).ok()?;
    let e = l - clock::gmtoff(l);
    Some(l - clock::gmtoff(e))
}

/// The UTC times of an item's at gates: a dated one, or a clock one on its queued
/// day, both local; one that does not read is none. A closed item written before ar-12177 still
/// carries the retired colon spelling, so this history reader takes both.
pub(super) fn at_ready(tags: &str, queued: Option<&str>) -> Vec<String> {
    tags.split(' ')
        .filter_map(|t| {
            let at = At::tag(t)?;
            let minute = if at.dated() {
                at.colon_form()
            } else {
                let q = clock::from_utc_iso(queued?).ok()?;
                at.minute(&clock::local_day(q))
            };
            Some(clock::utc_z(lepoch(&minute)?))
        })
        .collect()
}

/// `by` from the item's origin: who started its session. `last_by` from its last_origin: who started
/// the run a requeue took it from (moveverbs.rs queued_stamps), whose window may still be open.
fn derive_by(o: &mut Value) {
    for (from, to) in [("origin", "by"), ("last_origin", "last_by")] {
        let by = match sv(o, from) {
            "" => continue,
            "run" => "dispatch",
            "resume" => "resume",
            "hand" | "scratch" => "hand",
            "ask" => "ask",
            other => other,
        }
        .to_string();
        o.put(to, Value::Str(by));
    }
}

/// `row` from the item's `row:`, else its `from: board:`, else no key.
fn derive_row(o: &mut Value) {
    if !sv(o, "row").is_empty() {
        return;
    }
    match sv(o, "from").strip_prefix("board:").map(String::from) {
        Some(r) => o.put("row", Value::Str(r)),
        None => o.remove("row"),
    }
}

/// The header keys as an object, the last of a repeated key where it first stands.
fn rec_kv(r: &Read1) -> Value {
    let mut o = Value::Obj(Vec::new());
    for (k, v) in &r.kv {
        o.put(k, Value::Str(v.clone()));
    }
    o
}

/// Item file `f`'s header keys as its record holds them, each repeated key's last value (rec_kv's
/// rule); none when the file is gone. The outcome stamp reads an item through it (outcome.rs).
pub(crate) fn header_last(f: &str) -> Option<HashMap<String, String>> {
    Some(read_item("", f, None, true)?.kv.into_iter().collect())
}

/// An item's object: its header keys, weight, state, file, task and comments, its side, and what
/// derive reads from them.
fn item(r: &Read1, x: Option<&Side>) -> Value {
    let mut o = rec_kv(r);
    let w = r.first("weight");
    let weight = match x {
        _ if !w.is_empty() => Value::Str(w.into()),
        Some(x) => Value::Str(x.weight.clone()),
        None => Value::Null,
    };
    o.put("weight", weight);
    o.put("state", Value::Str(r.state.clone()));
    o.put("file", Value::Str(r.file.clone()));
    o.put("task", Value::Str(r.task.clone()));
    let cm = r.comments.iter().filter_map(|l| comment(l)).collect();
    o.put("comments", Value::Arr(cm));
    if let Some(x) = x {
        if !x.hold.is_empty() {
            o.put("hold", Value::Str(x.hold.clone()));
        }
        if !x.stack.is_empty() {
            o.put("stacked_on", Value::Str(x.stack.clone()));
        }
        if !x.awaits.is_empty() {
            o.put("awaits", Value::Str(x.awaits.clone()));
        }
        if !x.cleared.is_empty() {
            o.put("hold_cleared", Value::Str(x.cleared.clone()));
        }
    }
    derive(&mut o, x.map_or("", |x| x.afin.as_str()));
    o
}

/// The fields an item derives from its keys: a Blocked heading's hold, the default priority, by,
/// ready and first_ready, row.
fn derive(o: &mut Value, afin: &str) {
    if sv(o, "state") == "queued" && sv(o, "hold").is_empty() {
        let h = sv(o, "task")
            .split('\n')
            .rev()
            .find_map(|l| blocked_heading(l, false).map(|b| (l, b)));
        if let Some((l, true)) = h {
            let why = format!(
                "blocked: \"{l}\" in its body; a later \"## Unblocked\" heading releases it"
            );
            o.put("hold", Value::Str(why));
        }
    }
    if matches!(o.get("priority"), None | Some(Value::Null)) {
        o.put("priority", Value::Str("high".into()));
    }
    derive_by(o);
    let first_due = if !sv(o, "hold").is_empty() {
        None
    } else {
        let queued = opt(o, "queued");
        let mut due: Vec<String> = queued.iter().cloned().collect();
        if !afin.is_empty() {
            due.push(afin.into());
        }
        due.extend(at_ready(sv(o, "tags"), queued.as_deref()));
        due.into_iter().max()
    };
    let due = first_due.clone().map(|d| {
        [Some(d), opt(o, "requeued"), opt(o, "outside_cleared")]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or_default()
    });
    let started = sv(o, "started").to_string();
    let ready = match due {
        Some(d) if !started.is_empty() && d > started => Some(started),
        d => d,
    };
    if let Some(r) = ready {
        if sv(o, "outside_hold").is_empty() {
            o.put("ready", Value::Str(r));
        } else if sv(o, "state") != "queued" {
            let r = opt(o, "started").unwrap_or(r);
            o.put("ready", Value::Str(r));
        }
    }
    let fs = sv(o, "first_started").to_string();
    if let Some(d) = first_due.filter(|_| !fs.is_empty()) {
        o.put("first_ready", Value::Str(d.min(fs)));
    }
    derive_row(o);
}

/// A --heads item: its kept keys, state and file, with `by` and `row` derived when named and the
/// keys only they read dropped again.
fn heads_item(r: &Read1, keys: &[String], need: &[String]) -> Value {
    let mut o = rec_kv(r);
    o.put("state", Value::Str(r.state.clone()));
    o.put("file", Value::Str(r.file.clone()));
    let named = |k: &str| keys.iter().any(|x| x == k);
    if named("by") {
        derive_by(&mut o);
    }
    if named("row") {
        derive_row(&mut o);
    }
    for k in need {
        o.remove(k);
    }
    o
}

/// The header keys deriving `by` and `row` read (origin; row, from) that the keys omit.
fn heads_need(keys: &[String]) -> Vec<String> {
    let named = |k: &str| keys.iter().any(|x| x == k);
    let mut need = Vec::new();
    if named("by") && !named("origin") {
        need.push("origin".to_string());
    }
    if named("row") {
        need.extend(
            ["row", "from"]
                .iter()
                .filter(|k| !named(k))
                .map(|k| k.to_string()),
        );
    }
    need
}

/// Let go the bash's shared lock on the descriptor `--unlock-fd` names, when it names one.
fn unlock(c: &Call) -> Result<(), String> {
    let Some(fd) = c.flag("--unlock-fd") else {
        return Ok(());
    };
    let fd: i32 = fd
        .parse()
        .map_err(|_| "--unlock-fd is a descriptor number")?;
    // SAFETY: the bash wrapper opened fd N on <dir>/.lock for this call and holds the shared lock on
    // it; the lock is the open file's, so letting it go here lets the bash's copy go too, and closing
    // this process's copy leaves the bash's open.
    let f = unsafe { File::from_raw_fd(fd) };
    f.unlock().map_err(|e| format!("{}: unlock: {e}", c.op))
}

/// Whether active file `f` is one the index of the active states lists: `<dir>/<state>/<name>.md`.
fn in_index(dir: &str, f: &str) -> bool {
    let Some(rest) = f.strip_prefix(dir).and_then(|r| r.strip_prefix('/')) else {
        return false;
    };
    rest.split_once('/').is_some_and(|(s, name)| {
        ACTIVE.contains(&s)
            && !name.contains('/')
            && name.ends_with(".md")
            && !name.starts_with('.')
    })
}

/// The latest finish of each slug in `want` over done/, read by file name: a done file is named
/// <yyyymmdd-hhmmss>-<slug>.md, or <slug>-<n>.md when the slug finished twice that day (move_to), so
/// only the files of those slugs are read; the header's slug still decides. Reading every done
/// header when a listing held one done item cost about 2.5 s at load 13 (ar-7521).
fn done_fins(dir: &str, want: &HashSet<String>, fin: &mut HashMap<String, String>) {
    let Ok(days) = fs::read_dir(format!("{dir}/done")) else {
        return;
    };
    for day in days.flatten() {
        let dname = day.file_name();
        let Some(dname) = dname.to_str() else {
            continue;
        };
        if dname.starts_with('.') || !day.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(files) = fs::read_dir(day.path()) else {
            continue;
        };
        for e in files.flatten() {
            let name = e.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some(b) = name.strip_suffix(".md").filter(|_| !name.starts_with('.')) else {
                continue;
            };
            let b = strip_stamp(b);
            if !want.contains(b) && !want.contains(strip_count(b)) {
                continue;
            }
            let (slug, done) = slug_fin(&day.path().join(name));
            note_fin(fin, &slug, done);
        }
    }
}

/// A done file's first `slug:` and `finished:` values, from one read of its header: a second open
/// of a file that is not a plain one (the lock test's fifo) would wait on a writer that is gone.
fn slug_fin(f: &Path) -> (String, String) {
    let (mut slug, mut fin) = (None, None);
    let Ok(file) = fs::File::open(f) else {
        return Default::default();
    };
    for line in BufReader::new(file).split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        if line == "---" {
            break;
        }
        let Some((k, v)) = hdr(&line) else { continue };
        let at = match k {
            "slug" => &mut slug,
            "finished" => &mut fin,
            _ => continue,
        };
        at.get_or_insert_with(|| v.to_string());
        if slug.is_some() && fin.is_some() {
            break;
        }
    }
    (slug.unwrap_or_default(), fin.unwrap_or_default())
}

/// A done file's name without its leading `<digits>-<digits>-`.
fn strip_stamp(b: &str) -> &str {
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).filter(|&i| i > 0);
    let Some(i) = digits(b).filter(|&i| b[i..].starts_with('-')) else {
        return b;
    };
    let r = &b[i + 1..];
    match digits(r).filter(|&j| r[j..].starts_with('-')) {
        Some(j) => &r[j + 1..],
        None => b,
    }
}

/// A done name's slug without its trailing `-<digits>`.
fn strip_count(b: &str) -> &str {
    match b.rfind('-') {
        Some(i) if fleet_base::ere::digits(&b[i + 1..]) => &b[..i],
        _ => b,
    }
}

fn note_fin(fin: &mut HashMap<String, String>, slug: &str, done: String) {
    if slug.is_empty() {
        return;
    }
    let e = fin.entry(slug.to_string()).or_default();
    if done > *e {
        *e = done;
    }
}

/// The latest finish over `after`'s slugs.
fn after_fin(after: &str, fin: impl Fn(&str) -> String) -> String {
    after.split_whitespace().map(fin).max().unwrap_or_default()
}

/// The records of the listed files that are items, skipping (and naming on stderr) an active one with no
/// slug header: a listing never shows it as a queued item with slug null at priority high for
/// dispatch to start (ar-5848). A done file with no slug keeps listing, as stats and outcomes read it.
fn items_of(reads: Vec<Read1>) -> Vec<Read1> {
    reads
        .into_iter()
        .filter(|r| {
            let keep = r.slugged || r.state == "done";
            if !keep {
                skip_unslugged(Path::new(&r.file));
            }
            keep
        })
        .collect()
}

/// The weight a record with no `weight:` derives from its project, mode and phases.
fn weight_for(reg: Option<&Registry>, r: &Read1) -> String {
    weight_of(reg, r.first("project"), r.first("mode"), r.first("phases")).into()
}

/// The PRs a queued record waits for the merge of, space-separated (owners.rs `awaits`), so a reader of the
/// JSON drops them from what it owns as `owner-check` does.
fn awaits_of(r: &Read1, dir: &str, after: &str) -> String {
    let f = |k: &str| r.first(k).to_string();
    let it = Item {
        state: "queued".into(),
        after: after.into(),
        title: f("title"),
        pr: f("pr"),
        open_pr: f("open_pr"),
        task: r.task.clone(),
        ..Item::default()
    };
    owners::awaits(Path::new(dir), &it).join(" ")
}

/// An active record's derived side: its hold and stack when queued, its weight when it names
/// none, and the finish of what it waits on. A file outside the index reads no after or tags.
fn active_side(
    r: &Read1,
    dir: &str,
    eval: Option<&mut Eval<'_>>,
    reg: Option<&Registry>,
    fin_of: &impl Fn(&str) -> String,
) -> Side {
    let indexed = in_index(dir, &r.file);
    let (after, tags) = if indexed {
        (r.first("after"), r.first("tags"))
    } else {
        ("", "")
    };
    let mut x = Side::default();
    if let Some(e) = eval.filter(|_| r.file.contains("/queued/")) {
        let h = e.hold(after, tags, &r.file, "", false);
        (x.hold, x.stack, x.cleared) = (h.why, h.stack, h.cleared);
        x.awaits = awaits_of(r, dir, after);
    }
    if indexed && r.first("weight").is_empty() {
        x.weight = weight_for(reg, r);
    }
    x.afin = after_fin(after, fin_of);
    x
}

/// A done record's derived side: none when it waits on nothing and names its weight.
fn done_side(r: &Read1, reg: Option<&Registry>, fin_of: &impl Fn(&str) -> String) -> Side {
    let (after, weight) = (r.first("after"), r.first("weight"));
    let mut x = Side::default();
    if after.is_empty() && !weight.is_empty() {
        return x;
    }
    x.afin = after_fin(after, fin_of);
    if weight.is_empty() {
        x.weight = weight_for(reg, r);
    }
    x
}

/// The full listing: each record with its derived side, the finishes of what the listed items
/// wait on read from done/ once.
fn derived(
    c: &Call,
    dir: &str,
    act: &[Read1],
    old: &[Read1],
    mut want: HashSet<String>,
    taken: Option<gate::BoardRead>,
) -> Result<Vec<Value>, String> {
    let mut fin: HashMap<String, String> = HashMap::new();
    for r in old {
        want.extend(r.first("after").split_whitespace().map(String::from));
        note_fin(&mut fin, r.first("slug"), r.first("finished").to_string());
    }
    if !want.is_empty() {
        done_fins(dir, &want, &mut fin);
    }
    let fin_of = |s: &str| fin.get(s).cloned().unwrap_or_default();
    let reg: Option<Registry> = map(c);
    let w;
    let mut eval = None;
    if act.iter().any(|r| r.file.contains("/queued/")) {
        w = hold_world(c)?;
        let e = Eval::new(&w).cache_rbw();
        let mut e = match taken {
            Some(read) => e.with_taken(gate::Taken::of_read(&w, read)),
            None => e,
        };
        let asks: Vec<hold::Asks> = act
            .iter()
            .filter(|r| r.file.contains("/queued/") && in_index(dir, &r.file))
            .map(|r| hold::Asks {
                after: r.first("after"),
                tags: r.first("tags"),
                review_pr: r.first("review_pr"),
            })
            .collect();
        e.warm_prs(&asks);
        eval = Some(e);
    }
    let mut out = Vec::with_capacity(act.len() + old.len());
    for r in act {
        let x = active_side(r, dir, eval.as_mut(), reg.as_ref(), &fin_of);
        out.push(item(r, x.any().then_some(&x)));
    }
    for r in old {
        let x = done_side(r, reg.as_ref(), &fin_of);
        out.push(item(r, x.any().then_some(&x)));
    }
    Ok(out)
}

/// `item-list`: see the module doc. --heads derives no hold or weight and reads the header alone,
/// keeping only those keys and deriving only `by` and `row` when named, for a count over header
/// keys (class_started) or a month of done items (list --keys).
fn op_item_list(c: &Call) -> Result<i32, String> {
    let text = match c.flag("--states") {
        Some(states) => {
            let states: Vec<String> = states.split_whitespace().map(String::from).collect();
            let files = files_in(
                Path::new(c.need("--dir")?),
                &states,
                c.flag("--date"),
                c.flag("--since"),
            );
            files.join("\n")
        }
        None => {
            let mut text = Vec::new();
            std::io::stdin()
                .read_to_end(&mut text)
                .map_err(|e| format!("item-list: stdin: {e}"))?;
            String::from_utf8_lossy(&text).into_owned()
        }
    };
    let out = list_value(c, &text, || unlock(c))?;
    println!("{}", Value::Arr(out).to_json());
    Ok(0)
}

/// The `item-list` array for the files `text` names one a line, as `c`'s flags ask. `release` lets the
/// caller's shared lock go once the active files are read, before done/ and any hold probe.
pub(super) fn list_value(
    c: &Call,
    text: &str,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<Vec<Value>, String> {
    let dir = c.need("--dir")?;
    let brief_task = c.flag("--brief").is_some();
    let keys: Option<Vec<String>> = c
        .flag("--heads")
        .map(|k| k.split_whitespace().map(String::from).collect());
    let bare = keys.is_some();
    let need = keys.as_deref().map(heads_need).unwrap_or_default();
    let keep: Option<Vec<String>> = keys
        .as_ref()
        .map(|k| k.iter().chain(&need).cloned().collect());
    let done_pre = format!("{dir}/done/");
    let (old, act): (Vec<&str>, Vec<&str>) = text.lines().partition(|f| f.starts_with(&done_pre));
    let read = |f: &&str| read_item(dir, f, keep.as_deref(), brief_task);
    let act: Vec<Read1> = act.iter().filter_map(read).collect();
    release()?;
    // What of done/ the listing needs: the slugs the listed items wait on.
    let mut want: HashSet<String> = HashSet::new();
    if !bare {
        for r in act.iter().filter(|r| in_index(dir, &r.file)) {
            want.extend(r.first("after").split_whitespace().map(String::from));
        }
    }
    let act = items_of(act);
    let old: Vec<Read1> = old.iter().filter_map(read).collect();
    let order = c.flag("--order");
    // The gates of the queued items and the order both read the board: one read serves them (ar-13222).
    // With no queued item the order makes its own, beside the mix.
    let mut rows = None;
    let out: Vec<Value>;
    if let Some(keys) = keys {
        out = heads_rows(&act, &old, &keys, &need);
    } else if bare {
        out = act.iter().chain(&old).map(|r| item(r, None)).collect();
    } else {
        let queued = act.iter().any(|r| r.file.contains("/queued/"));
        let mut taken = None;
        if let Some(words) = order.filter(|_| queued) {
            let keys = gate::queued_keys(Path::new(dir));
            let states: Vec<&str> = words.split_whitespace().collect();
            let read = RowsRead::read(&super::story::Real, Path::new(dir), &states, &keys);
            taken = Some((keys, read.board()));
            rows = Some(read);
        }
        out = derived(c, dir, &act, &old, want, taken)?;
    }
    match order {
        Some(words) => super::order::apply(c, dir, words, out, rows),
        None => Ok(out),
    }
}

/// The --heads listing of `files` (active first, then done) as item-list --heads reads it, for the
/// class window's count (order).
pub(super) fn heads_of(dir: &str, files: &[String], keys: &[String]) -> Vec<Value> {
    let need = heads_need(keys);
    let keep: Vec<String> = keys.iter().chain(&need).cloned().collect();
    let done_pre = format!("{dir}/done/");
    let (old, act): (Vec<&String>, Vec<&String>) =
        files.iter().partition(|f| f.starts_with(&done_pre));
    let read = |f: &&String| read_item(dir, f, Some(&keep), false);
    let act = items_of(act.iter().filter_map(read).collect());
    let old: Vec<Read1> = old.iter().filter_map(read).collect();
    heads_rows(&act, &old, keys, &need)
}

/// The --heads rows: the active items, then the done ones.
fn heads_rows(act: &[Read1], old: &[Read1], keys: &[String], need: &[String]) -> Vec<Value> {
    act.iter()
        .chain(old)
        .map(|r| heads_item(r, keys, need))
        .collect()
}

/// The object `show --json` prints for item file `f`, none when the file is no item. `release` lets the caller's
/// shared lock go once the file is read.
pub(super) fn one_value(
    c: &Call,
    f: &str,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<Option<Value>, String> {
    let dir = c.need("--dir")?;
    let r = read_item(dir, f, None, false);
    release()?;
    let Some(r) = items_of(r.into_iter().collect()).pop() else {
        return Ok(None);
    };
    let after = r.first("after");
    let mut fin = HashMap::new();
    if !after.is_empty() {
        done_fins(
            dir,
            &after.split_whitespace().map(String::from).collect(),
            &mut fin,
        );
    }
    let mut x = Side {
        afin: after_fin(after, |s| fin.get(s).cloned().unwrap_or_default()),
        ..Side::default()
    };
    if r.first("weight").is_empty() {
        x.weight = weight_for(map(c).as_ref(), &r);
    }
    if f.contains("/queued/") {
        let w = hold_world(c)?;
        let h = Eval::new(&w)
            .cache_rbw()
            .hold(r.first("after"), r.first("tags"), f, "", false);
        (x.hold, x.stack, x.cleared) = (h.why, h.stack, h.cleared);
        x.awaits = awaits_of(&r, dir, after);
    }
    Ok(Some(item(&r, x.any().then_some(&x))))
}

/// The item files in `states`, each state oldest first: an active state's files, and for done one day
/// (`date`, today by default) or every day from `since` on, which wins (list_files' rule).
pub(super) fn files_in(
    dir: &Path,
    states: &[String],
    date: Option<&str>,
    since: Option<&str>,
) -> Vec<String> {
    let path = |p: PathBuf| p.to_string_lossy().into_owned();
    let mut out = Vec::new();
    for s in states {
        if s != "done" {
            out.extend(store::items_in(&dir.join(s)).into_iter().map(path));
        } else if let Some(since) = since {
            for day in store::done_days(dir) {
                let name = day.file_name().map(|n| n.to_string_lossy().into_owned());
                if name.is_some_and(|n| n.as_str() >= since) {
                    out.extend(store::items_in(&day).into_iter().map(path));
                }
            }
        } else {
            let day = date.map_or_else(|| clock::local_day(clock::now()), String::from);
            out.extend(
                store::items_in(&dir.join("done").join(day))
                    .into_iter()
                    .map(path),
            );
        }
    }
    out
}

/// The op `c` names, none when it is not one of these.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned_world(&OPS)? {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "item-list" => op_item_list(c),
        _ => unreachable!("OPS lists every op"),
    })
}

/// chain_row_key: the key of the board row the item works, its row: else a from: board:, past
/// the profile; empty for none.
pub fn row_key(it: &Value) -> String {
    let row = fleet_base::json::key_text(it, "row");
    let row = if row.is_empty() {
        fleet_base::json::key_text(it, "from")
            .strip_prefix("board:")
            .unwrap_or("")
            .to_string()
    } else {
        row
    };
    row.split_once(':')
        .map_or(row.clone(), |(_, k)| k.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(state: &str, kv: &[(&str, &str)], task: &str) -> Read1 {
        let mut first = HashMap::new();
        for (k, v) in kv {
            first.entry(k.to_string()).or_insert(v.to_string());
        }
        Read1 {
            file: format!("/q/{state}/x.md"),
            state: state.into(),
            kv: kv
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            first,
            slugged: true,
            task: task.into(),
            comments: Vec::new(),
        }
    }

    #[test]
    fn header_lines_split_at_the_first_colon() {
        assert_eq!(hdr("slug:  a: b"), Some(("slug", "a: b")));
        assert_eq!(hdr(":x"), None);
        assert_eq!(hdr("plain"), None);
    }

    #[test]
    fn index_lists_active_md_files_alone() {
        assert!(in_index("/q", "/q/queued/a.md"));
        assert!(!in_index("/q", "/q/queued/.a.md"));
        assert!(!in_index("/q", "/q/held/a.md"));
        assert!(!in_index("/q", "/q/queued/s/a.md"));
        assert!(!in_index("/q", "/other/queued/a.md"));
    }

    #[test]
    fn done_names_give_the_slug() {
        assert_eq!(strip_stamp("20261218-101010-foo-2"), "foo-2");
        assert_eq!(strip_count("foo-2"), "foo");
        assert_eq!(strip_stamp("foo-bar"), "foo-bar");
        assert_eq!(strip_count("foo"), "foo");
    }

    #[test]
    fn brief_keeps_title_phase_lines_and_the_last_blocked_heading() {
        let t =
            "Title\nbody\nPhase 2 of the plan /p/x.md: do\n## Blocked on a\nmore\n## Unblocked now";
        assert_eq!(
            brief(t),
            "Title\nPhase 2 of the plan /p/x.md: do\n## Unblocked now"
        );
        assert_eq!(brief(""), "");
    }

    #[test]
    fn comments_capture_at_by_and_text() {
        let v = comment("2026-12-18T10:00:00Z agent-7: a: b").unwrap();
        assert_eq!(
            v.to_json(),
            r#"{"at":"2026-12-18T10:00:00Z","by":"agent-7","text":"a: b"}"#
        );
        assert!(comment("no colon here").is_none());
        assert!(comment(" a b: c").is_none());
    }

    #[test]
    fn a_blocked_heading_holds_a_queued_item_until_an_unblocked_one() {
        let r = rec(
            "queued",
            &[("slug", "a"), ("queued", "2026-12-18T10:00:00Z")],
            "t\n## Blocked: waiting",
        );
        let o = item(&r, None);
        assert_eq!(
            sv(&o, "hold"),
            r###"blocked: "## Blocked: waiting" in its body; a later "## Unblocked" heading releases it"###
        );
        assert!(o.get("ready").is_none());
        let r = rec("queued", &[("slug", "a")], "t\n## Blocked\n## Unblocked");
        assert!(item(&r, None).get("hold").is_none());
        let r = rec("queued", &[("slug", "a")], "t\n## Blockedness");
        assert!(item(&r, None).get("hold").is_none());
        // ar-4471: an inline mention is no heading, and a released item is ready from its queued time.
        let r = rec(
            "queued",
            &[("slug", "a"), ("queued", "2026-12-18T10:00:00Z")],
            "t, mentions ## Blocked inline only",
        );
        let o = item(&r, None);
        assert!(o.get("hold").is_none());
        assert_eq!(sv(&o, "ready"), "2026-12-18T10:00:00Z");
    }

    #[test]
    fn a_queued_land_step_names_the_prs_it_awaits() {
        let s = fleet_base::test_util::Scratch::new("items-awaits");
        fleet_base::test_util::write(
            &s.0.join("done/2026-12-01/1-v.md"),
            "slug: v\ntags: validate\nreview_pr: o/r#7\nstatus: ok\n---\nt\n",
        );
        let dir = s.0.display().to_string();
        let of = |title: &str| {
            let r = rec("queued", &[("slug", "a"), ("title", title)], "t");
            let x = Side {
                awaits: awaits_of(&r, &dir, "v"),
                ..Side::default()
            };
            opt(&item(&r, x.any().then_some(&x)), "awaits")
        };
        assert_eq!(of("land o/s#1 once o/r#7 merges").as_deref(), Some("o/r#7"));
        assert_eq!(of("land o/r#7"), None, "its own PR");
        assert_eq!(of("fix o/r#7"), None, "no land step");
    }

    #[test]
    fn ready_is_the_latest_of_queued_and_the_after_finish() {
        let r = rec(
            "queued",
            &[("slug", "a"), ("queued", "2026-12-18T10:00:00Z")],
            "t",
        );
        let x = Side {
            afin: "2026-12-18T11:00:00Z".into(),
            ..Side::default()
        };
        let o = item(&r, Some(&x));
        assert_eq!(sv(&o, "ready"), "2026-12-18T11:00:00Z");
        assert_eq!(sv(&o, "weight"), "");
        assert_eq!(sv(&o, "priority"), "high");
        let r = rec(
            "running",
            &[
                ("queued", "2026-12-18T10:00:00Z"),
                ("started", "2026-12-18T10:30:00Z"),
                ("first_started", "2026-12-18T09:00:00Z"),
            ],
            "t",
        );
        let o = item(&r, Some(&x));
        assert_eq!(sv(&o, "ready"), "2026-12-18T10:30:00Z");
        assert_eq!(sv(&o, "first_ready"), "2026-12-18T09:00:00Z");
    }

    #[test]
    fn an_outside_hold_keeps_a_queued_item_unready() {
        let r = rec(
            "queued",
            &[("queued", "2026-12-18T10:00:00Z"), ("outside_hold", "red")],
            "t",
        );
        assert!(item(&r, None).get("ready").is_none());
    }

    #[test]
    fn at_tags_read_as_local_times() {
        let t = clock::local_epoch("2026-12-18 12:30").unwrap();
        let q = clock::utc_z(clock::local_epoch("2026-12-18 09:00").unwrap());
        assert!(at_ready("at/1230", None).is_empty());
        assert!(at_ready("at/soon", Some(&q)).is_empty());
        // A closed item from before ar-12177 keeps its colon tags, and its time.
        assert_eq!(
            at_ready("x at:2026-12-18T12:30", None),
            vec![clock::utc_z(t)]
        );
        assert_eq!(at_ready("at:12:30", Some(&q)), vec![clock::utc_z(t)]);
        assert!(at_ready("at:12:30", None).is_empty());
        assert!(at_ready("at:soon", Some(&q)).is_empty());
        assert_eq!(
            at_ready("x at/2026-12-18/1230", None),
            vec![clock::utc_z(t)]
        );
        assert_eq!(at_ready("at/1230", Some(&q)), vec![clock::utc_z(t)]);
    }

    #[test]
    fn by_and_row_derive_from_origin_and_from() {
        let r = rec(
            "done",
            &[("origin", "run"), ("from", "board:ar-1"), ("row", "")],
            "t",
        );
        let o = item(&r, None);
        assert_eq!((sv(&o, "by"), sv(&o, "last_by")), ("dispatch", ""));
        assert_eq!(sv(&o, "row"), "ar-1");
        // Back in the queue it runs nowhere: no by, and who started its last run beside it.
        let o = item(&rec("queued", &[("last_origin", "run")], "t"), None);
        assert_eq!((sv(&o, "by"), sv(&o, "last_by")), ("", "dispatch"));
        let r = rec("done", &[("row", "")], "t");
        assert!(item(&r, None).get("row").is_none());
    }

    #[test]
    fn heads_keep_their_keys_and_derive_by_and_row() {
        let r = rec(
            "done",
            &[
                ("slug", "a"),
                ("origin", "scratch"),
                ("from", "board:b:1"),
                ("project", "p"),
            ],
            "",
        );
        let keys: Vec<String> = ["slug", "by", "row"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let need = heads_need(&keys);
        assert_eq!(need, vec!["origin", "from"]);
        let mut r2 = rec("done", &[], "");
        r2.kv = r.kv.into_iter().filter(|(k, _)| k != "project").collect();
        assert_eq!(
            heads_item(&r2, &keys, &need).to_json(),
            r#"{"slug":"a","state":"done","file":"/q/done/x.md","by":"hand","row":"b:1"}"#
        );
    }

    #[test]
    fn a_repeated_key_keeps_its_place_and_its_last_value() {
        let r = rec("done", &[("a", "1"), ("b", "2"), ("a", "3")], "t");
        let o = item(&r, None);
        assert!(o
            .to_json()
            .starts_with(r#"{"a":"3","b":"2","weight":null,"state":"done""#));
    }

    #[test]
    fn a_done_files_slug_and_finish_are_the_first_of_its_header() {
        let s = fleet_base::test_util::Scratch::new("items-slug-fin");
        let f = s.0.join("a.md");
        let read = |text: &str| {
            fs::write(&f, text).unwrap();
            slug_fin(&f)
        };
        let want = ("a".to_string(), "F1".to_string());
        assert_eq!(read("slug: a\nfinished: F1\nslug: b\n---\n"), want);
        assert_eq!(
            read("---\nslug: a\nfinished: F1\n"),
            Default::default(),
            "a task's own words are no header"
        );
    }

    #[test]
    fn an_active_file_with_no_slug_is_no_item_and_a_done_one_still_is() {
        let one = |state: &str, slugged: bool| Read1 {
            slugged,
            ..rec(state, &[], "")
        };
        let kept = items_of(vec![
            one("queued", true),
            one("queued", false),
            one("done", false),
        ]);
        let states: Vec<&str> = kept.iter().map(|r| r.state.as_str()).collect();
        assert_eq!(states, ["queued", "done"]);
    }

    #[test]
    fn the_row_key_is_the_row_else_the_board_source_past_its_profile() {
        let it = |s: &str| fleet_base::json::parse(s).unwrap();
        assert_eq!(row_key(&it(r#"{"row":"agent-runtime:ar-1"}"#)), "ar-1");
        assert_eq!(
            row_key(&it(r#"{"from":"board:agent-runtime:ar-2"}"#)),
            "ar-2"
        );
        assert_eq!(row_key(&it(r#"{"from":"auto:adopt"}"#)), "");
        assert_eq!(row_key(&Value::obj(vec![])), "");
    }
}
