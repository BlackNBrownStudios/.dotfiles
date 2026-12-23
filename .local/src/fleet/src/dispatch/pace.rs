//! pace.sh's depth 0 that reads a row or a number: the item classes that decide where a run may
//! start (cluster, lease, workflow scope, short), the load pace, and whether another source has room.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! item-tag TAG                           exit 0 when the item's `tags` name TAG (pace.sh: needs:lease, needs:workflow-scope)
//! cluster-item --projects LIST           exit 0 when the item's project is one of the words of LIST (pace.sh)
//! short-item                             exit 0 when the item is marked `short` (pace.sh)
//! over-pace --max M LOAD CORES [PEND]    exit 0 when LOAD plus PEND, per core, is over M (pace.sh)
//! pace-load --max M --cpus N --loadavg F BUSY   `<load> <load1> <busy> <load15>`, exit 0 when load is BUSY (pace.sh)
//! other-room --harnesses F < rows        exit 0 when a source a harness of F spends has room in the `claude-acct room --json` rows (pace.sh)
//! gate-id WHY                            the gates.tsv id of a gate's hold text: hold, restore, room, usage, github or machine (pace.sh)
//! cluster-login --projects L --words RE  exit 0 when the item on stdin needs the cluster login: its tag, a research item of a cluster project, or a title or task RE names (pace.sh)
//! cpu-jiffies --allow LIST < /proc/stat  `<busy> <total> <set>` since boot over the CPUs of LIST, nothing when none is in the stat (pace.sh)
//! started-epochs --now N --settle-min M < record   the epoch of each dispatch start in the last M minutes, one a line (pace.sh)
//! last-run-start < record                the epoch of the newest dispatch start whose why opens `origin=run `, nothing with none (headroom.sh)
//! units-on --host H < live_runs          the run units the `<item> <weight> [host]` lines hold on H, empty for this machine (pace.sh)
//! acct-pick [--floor NAME] < rows        the account a start spends from `claude-acct room --json`: `<past pace 0|1> <dir>`, else rc 1 and `<unread>\x1f<why>`, rc 2 when the rows have no accounts (pace.sh)

use super::key_text;
use super::op::{item_is, verdict, Ops};
use fleet_base::call::{emit, need, Call};
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::HashSet;

/// A number as awk's `-v` hands it to arithmetic: its value, 0 for a text that is none (`inf` and
/// `nan` are text to awk, so 0). Not awk's numeric-prefix read: the callers pass whole numbers.
fn num(s: &str) -> f64 {
    s.trim()
        .parse()
        .ok()
        .filter(|n: &f64| n.is_finite())
        .unwrap_or(0.0)
}

/// Whether `load` plus `pending`, over `cores`, is above `max` per core (`over_pace`). No cores is
/// no answer, as awk's division by zero stopped with a nonzero exit: never over.
pub fn over_pace(load: &str, cores: &str, pending: &str, max: &str) -> bool {
    let c = num(cores);
    c != 0.0 && (num(load) + num(pending)) / c > num(max)
}

/// The readings of this machine's load pace (`pace_load`), `<load> <load1> <busy> <load15>` with `-`
/// for one unread, and whether `load` is the cores busy rather than the 1-min load. Busy is judged when
/// it is the lower reading and the 15-min load is within `max` per CPU of `cpus`, every CPU the machine
/// has, as NodeLoadHigh judges it.
///
/// Why busy at all: load average lags a spike by minutes and counts threads blocked in the kernel, which
/// use no CPU; on 2026-11-17 the 0.9 pace held 150+ runnable items for an hour with the CPU 66% idle
/// (ar-2851). A CPU at the pace, or waiting on its disks, reads busy too (`cpu_jiffies`). Why only while
/// the 15-min load is within the pace: over it there is no spike, and starts admitted on the busy
/// reading's dips between build bursts held razer-laptop over the alert line (ar-11107, 2026-12-22: 39
/// sessions started there in 80 min). A longer hold of blocked threads therefore holds this machine,
/// where NodeLoadHigh reports it too, and the workers take the items. fleet-assess's HOLD still judges
/// load average alone.
pub fn pace_load(loadavg: &str, busy: &str, cpus: &str, max: &str) -> (String, bool) {
    let f: Vec<&str> = loadavg.split_whitespace().collect();
    let (load1, load15) = (f.first().copied(), f.get(2).copied());
    let reads_busy = !busy.is_empty()
        && load1.is_some_and(|l| num(busy) < num(l))
        && load15.is_some_and(|l| num(l) <= num(max) * num(cpus));
    let load = if reads_busy {
        busy
    } else {
        load1.unwrap_or("0")
    };
    let busy = if busy.is_empty() { "-" } else { busy };
    let (load1, load15) = (load1.unwrap_or("-"), load15.unwrap_or("-"));
    (format!("{load} {load1} {busy} {load15}"), reads_busy)
}

/// Whether the item's `tags` (one space-separated string) name `tag`, as `[[ " $tags " == *" $tag "* ]]`
/// read them (needs:lease, needs:workflow-scope).
pub fn has_tag(it: &Value, tag: &str) -> bool {
    format!(" {} ", key_text(it, "tags")).contains(&format!(" {tag} "))
}

/// Whether the item's project is one of `projects` (a space-separated list; DISPATCH_CLUSTER_PROJECTS),
/// the work the cluster's state gates. Words split on any whitespace. An item with no project is none of
/// them (the bash matched an empty project against a list with a double space: a quirk, dropped).
pub fn cluster_item(it: &Value, projects: &str) -> bool {
    let p = key_text(it, "project");
    !p.is_empty() && projects.split_whitespace().any(|w| w == p)
}

/// Whether agent-queue marked the item `short`: in a class under its classes.json min_live.
pub fn short_item(it: &Value) -> bool {
    it.at("short") == &Value::Bool(true)
}

/// The values of an array or an object, jq's `.[]?`.
fn each(v: &Value) -> Vec<&Value> {
    match v {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    }
}

/// Whether a source some harness of the map spends (its `source`) has room in the `claude-acct room
/// --json` answer (`rows`): a source of the answer whose `room.ok` is true and whose name a harness
/// names. A map or an answer that does not parse has none.
pub fn other_room(rows: &Value, map: &Value) -> bool {
    let spent: Vec<&Value> = each(map.at("harnesses"))
        .into_iter()
        .map(|h| h.at("source"))
        .filter(|s| s.truthy())
        .collect();
    each(rows.at("sources")).into_iter().any(|s| {
        s.at("room").at("ok") == &Value::Bool(true) && spent.iter().any(|n| *n == s.at("name"))
    })
}

/// The gates.tsv id of a gate's hold text: what comes before its first `; ` says which gate held
/// (`gate_id`). Anything the first five name not is the machine's.
pub fn gate_id(why: &str) -> &'static str {
    let head = why.split_once("; ").map_or(why, |(h, _)| h);
    if head.starts_with("held (agent-hold dispatch)") {
        "hold"
    } else if head.starts_with("a restore walk ") {
        "restore"
    } else if head.ends_with(", and no other source has room") {
        "room"
    } else if head.starts_with("account usage unreadable") {
        "usage"
    } else if head.starts_with("github") {
        "github"
    } else {
        "machine"
    }
}

/// Whether the item needs the cluster login (`cluster_login_item`): the `needs:cluster` tag, a
/// research item of a cluster project, or a title or task `words` (an ERE, case-blind; empty is none,
/// since an empty ERE matches every title) names.
pub fn cluster_login(it: &Value, projects: &str, words: &str) -> bool {
    if has_tag(it, "needs:cluster") {
        return true;
    }
    if key_text(it, "from").starts_with("research:") && cluster_item(it, projects) {
        return true;
    }
    if words.is_empty() {
        return false;
    }
    let part = |k: &str| {
        let v = it.at(k);
        if v.truthy() {
            v.text()
        } else {
            String::new()
        }
    };
    let text = format!("{} {}", part("title"), part("task"));
    Ere::icase(words).is_match(text.trim_end_matches('\n'))
}

/// awk's `x + 0` on a text: its leading digits, 0 when it opens with none.
fn awk_int(s: &str) -> i64 {
    let t = s.trim_start();
    let n = t.bytes().take_while(u8::is_ascii_digit).count();
    t[..n].parse().unwrap_or(0)
}

/// awk's numeric read of a /proc/stat field: a whole number, 0 for a text that is none or a field
/// the line lacks.
fn field(f: &[&str], i: usize) -> f64 {
    f.get(i).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0)
}

/// `<busy> <total> <set>` since boot over the CPUs of `allow` (a list, "2-11,18-27"), summed from
/// the `cpuN` lines of /proc/stat text; the aggregate `cpu` line when the stat has no `cpuN` line;
/// nothing when it has some and none is in the set (`cpu_jiffies`). Busy is every column but idle.
pub fn cpu_jiffies(stat: &str, allow: &str) -> Option<String> {
    let mut ok: HashSet<i64> = HashSet::new();
    for r in allow.split(',') {
        let e: Vec<&str> = r.split('-').collect();
        if e.len() == 2 {
            ok.extend(awk_int(e[0])..=awk_int(e[1]));
        } else if !r.is_empty() {
            ok.insert(awk_int(r));
        }
    }
    let (mut all, mut set, mut per) = (None, None::<(f64, f64)>, false);
    let sums = |f: &[&str]| {
        let t: f64 = (1..=8).map(|i| field(f, i)).sum();
        (t - field(f, 4), t)
    };
    let add = |into: &mut Option<(f64, f64)>, f: &[&str]| {
        let (b, t) = sums(f);
        let (ob, ot) = into.unwrap_or((0.0, 0.0));
        *into = Some((ob + b, ot + t));
    };
    for line in stat.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.first() {
            Some(&"cpu") => add(&mut all, &f),
            Some(n)
                if n.strip_prefix("cpu")
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) =>
            {
                per = true;
                if ok.contains(&awk_int(&n[3..])) {
                    add(&mut set, &f);
                }
            }
            _ => {}
        }
    }
    let (b, t) = if per { set? } else { all? };
    let shown = if allow.is_empty() { "-" } else { allow };
    Some(format!("{b:.0} {t:.0} {shown}"))
}

/// The epochs of the dispatch `started` rows of a record (`notes log --json`, one JSON value a row)
/// that are at or after `cut`; a row whose `ts` reads no time counts as `now` (`started_epochs`).
pub fn started_epochs(rows: &[Value], now: i64, cut: i64) -> Vec<i64> {
    rows.iter()
        .filter(|r| {
            r.at("stage").as_str() == Some("dispatch") && r.at("action").as_str() == Some("started")
        })
        .map(|r| r.at("ts").as_str().and_then(clock::epoch).unwrap_or(now))
        .filter(|e| *e >= cut)
        .collect()
}

/// The newest start of a pass that took queue items (`last_run_start`): the dispatch `started` rows
/// whose why opens `origin=run `.
pub fn last_run_start(rows: &[Value]) -> Option<i64> {
    rows.iter()
        .filter(|r| {
            r.at("stage").as_str() == Some("dispatch") && r.at("action").as_str() == Some("started")
        })
        .filter(|r| {
            r.or("why", &Value::Null)
                .as_str()
                .is_some_and(|w| w.starts_with("origin=run "))
        })
        .filter_map(|r| r.at("ts").as_str().and_then(clock::epoch))
        .max()
}

/// The run units the `<item> <weight> [host]` lines hold on `host` (empty: this machine): a heavy
/// one 2, any other 1 (`units_on`). The rest of the line after the weight is the host, as
/// `read -r _ w h` took it.
pub fn units_on(lines: &str, host: &str) -> i64 {
    lines
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace().skip(1);
            let w = it.next()?;
            let h = it.collect::<Vec<_>>().join(" ");
            (h == host).then_some(if w == "heavy" { 2 } else { 1 })
        })
        .sum()
}

/// What `acct_room` reads from `claude-acct room --json`.
#[derive(Debug, PartialEq)]
pub enum Pick {
    /// The account a start spends from: whether it is past its pace (a floor lifted it) and its dir.
    Account(bool, String),
    /// No account has room: whether one is unread, and the why.
    None(bool, String),
    /// The rows hold no `accounts` array: claude-acct gave no answer.
    Unread,
}

/// The account a start spends from: the one `claude-acct` picked, else, with a `floor` open, the
/// best-ranked one refused for its weekly pace alone (`acct_room`).
pub fn acct_pick(rows: &Value, floor: &str) -> Pick {
    let Value::Arr(accts) = rows.at("accounts") else {
        return Pick::Unread;
    };
    let dir = |a: &Value| a.at("dir").text();
    let picked = rows.at("pick");
    if let Some(a) = accts.iter().find(|a| a.at("name") == picked) {
        return Pick::Account(false, dir(a));
    }
    let pace =
        |a: &Value| a.at("room").at("reasons") == &Value::Arr(vec![Value::Str("pace".into())]);
    if !floor.is_empty() {
        let ranked = json::sort_by(accts.iter().collect(), |a| a.at("rank").clone());
        if let Some(a) = ranked.into_iter().find(|a| pace(a)) {
            return Pick::Account(true, dir(a));
        }
    }
    let unread = accts
        .iter()
        .any(|a| a.at("state").as_str() == Some("unread"));
    let mut why = rows
        .or("why", &Value::Str("claude-acct gave no reason".into()))
        .text();
    let any_pace = accts.iter().any(|a| {
        a.at("room")
            .at("reasons")
            .items()
            .iter()
            .any(|r| r.as_str() == Some("pace"))
    });
    if !floor.is_empty() && any_pace {
        why += &format!("; the {floor} floor lifts an account refused for its pace alone, and every one past its pace has another refusal");
    }
    Pick::None(unread, why)
}

pub(crate) const OPS: &Ops = &[
    ("item-tag", &[], 1, |c| {
        let tag = c.word(0, "a tag")?;
        Ok(verdict(item_is(c, |it| has_tag(it, tag))?))
    }),
    ("cluster-item", &["--projects"], 0, |c| {
        let list = need(c, "--projects")?;
        Ok(verdict(item_is(c, |it| cluster_item(it, list))?))
    }),
    ("short-item", &[], 0, |c| {
        Ok(verdict(item_is(c, short_item)?))
    }),
    ("over-pace", &["--max"], 3, over_pace_op),
    (
        "pace-load",
        &["--max", "--cpus", "--loadavg"],
        1,
        pace_load_op,
    ),
    ("other-room", &["--harnesses"], 0, other_room_op),
    ("gate-id", &[], 1, |c| {
        emit(gate_id(c.word(0, "a hold text")?));
        Ok(0)
    }),
    ("cluster-login", &["--projects", "--words"], 0, |c| {
        let (projects, words) = (need(c, "--projects")?, need(c, "--words")?);
        Ok(verdict(item_is(c, |it| {
            cluster_login(it, projects, words)
        })?))
    }),
    ("cpu-jiffies", &["--allow"], 0, |c| {
        let out = cpu_jiffies(&c.stdin_text()?, need(c, "--allow")?);
        Ok(out.map_or(1, |o| {
            emit(o);
            0
        }))
    }),
    (
        "started-epochs",
        &["--now", "--settle-min"],
        0,
        started_epochs_op,
    ),
    ("last-run-start", &[], 0, |c| {
        let rows = json::values(&c.stdin_text()?);
        if let Some(e) = last_run_start(&rows) {
            emit(e.to_string());
        }
        Ok(0)
    }),
    ("units-on", &["--host"], 0, |c| {
        emit(units_on(&c.stdin_text()?, need(c, "--host")?).to_string());
        Ok(0)
    }),
    ("acct-pick", &["--floor"], 0, acct_pick_op),
];

fn started_epochs_op(c: &Call) -> Result<i32, String> {
    let (now, settle) = (
        super::op::int(c, "--now")?,
        super::op::int(c, "--settle-min")?,
    );
    let text = c.stdin_text()?;
    let (mut rows, mut rc) = (Vec::new(), 0);
    for v in json::stream(&text) {
        match v {
            Ok((v, _)) => rows.push(v),
            Err(_) => {
                rc = 2;
                break;
            }
        }
    }
    let out: Vec<String> = started_epochs(&rows, now, now - settle * 60)
        .iter()
        .map(i64::to_string)
        .collect();
    if !out.is_empty() {
        emit(out.join("\n"));
    }
    Ok(rc)
}

fn acct_pick_op(c: &Call) -> Result<i32, String> {
    let rows = json::parse(c.stdin_text()?.trim()).unwrap_or(Value::Null);
    Ok(match acct_pick(&rows, c.flag("--floor").unwrap_or("")) {
        Pick::Account(past, dir) => {
            emit(format!("{} {dir}", u8::from(past)));
            0
        }
        Pick::None(unread, why) => {
            emit(format!("{unread}\x1f{why}"));
            1
        }
        Pick::Unread => 2,
    })
}

fn over_pace_op(c: &Call) -> Result<i32, String> {
    let (load, cores) = (c.word(0, "a load")?, c.word(1, "cores")?);
    let pending = c.words.get(2).map_or("0", String::as_str);
    Ok(verdict(over_pace(load, cores, pending, need(c, "--max")?)))
}

fn pace_load_op(c: &Call) -> Result<i32, String> {
    // a loadavg that cannot be read is no reading, never an error: the pace then reads 0, as it did
    let loadavg = std::fs::read_to_string(need(c, "--loadavg")?).unwrap_or_default();
    let busy = c.words.first().map_or("", String::as_str);
    let (line, reads_busy) = pace_load(&loadavg, busy, need(c, "--cpus")?, need(c, "--max")?);
    emit(line);
    Ok(verdict(reads_busy))
}

fn other_room_op(c: &Call) -> Result<i32, String> {
    // a map that cannot be read, or an empty answer, is no room, as `[ -r ] && [ -n ]` and jq -e read it
    let Ok(map) = std::fs::read_to_string(need(c, "--harnesses")?) else {
        return Ok(1);
    };
    let (map, rows) = (json::parse(map.trim()), json::parse(c.stdin_text()?.trim()));
    Ok(verdict(
        matches!((&rows, &map), (Some(r), Some(m)) if other_room(r, m)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn busy_is_judged_when_lower_and_the_15_min_load_is_within_the_pace_of_every_cpu() {
        let read = |loadavg: &str, busy: &str| pace_load(loadavg, busy, "16", "0.9");
        assert_eq!(
            read("18 16 14.4 1/1 1", "2.0"),
            ("2.0 18 2.0 14.4".to_string(), true)
        );
        // the 15-min load over the pace is no spike: the 1-min load is judged, busy still reported
        assert_eq!(
            read("18 16 14.5 1/1 1", "2.0"),
            ("18 18 2.0 14.5".to_string(), false)
        );
        // NEGATIVE CONTROL: busy at or over the 1-min load, or unread, is never the reading
        assert_eq!(read("8 8 8", "9"), ("8 8 9 8".to_string(), false));
        assert_eq!(read("8 8 8", "8"), ("8 8 8 8".to_string(), false));
        assert_eq!(read("8 8 8", ""), ("8 8 - 8".to_string(), false));
        assert_eq!(read("", "2.0"), ("0 - 2.0 -".to_string(), false));
    }

    #[test]
    fn load_over_the_pace_per_core_counts_what_starts_will_add() {
        assert!(over_pace("9", "10", "0", "0.8"));
        assert!(over_pace("6", "10", "3", "0.8"));
        // NEGATIVE CONTROL: at the pace is not over it, and no pending reads as none
        assert!(!over_pace("8", "10", "0", "0.8"));
        assert!(!over_pace("8", "10", "", "0.8"));
        assert!(!over_pace("3", "10", "3", "0.8"));
        // a text that is no number reads 0, as awk's -v did; no cores is never over
        assert!(!over_pace("-", "10", "0", "0.8"));
        assert!(!over_pace("9", "0", "0", "0.8"));
        assert!(!over_pace("inf", "10", "0", "0.8"));
        assert!(!over_pace("nan", "10", "0", "0.8"));
    }

    #[test]
    fn a_tag_is_a_whole_word_of_the_items_tags() {
        let it = v(r#"{"tags":"sprint needs:lease #size/m"}"#);
        assert!(has_tag(&it, "needs:lease"));
        assert!(has_tag(&it, "sprint"));
        assert!(has_tag(&it, "#size/m"));
        // NEGATIVE CONTROL: a longer tag, a prefix, no tags and a tags that is no string name none
        assert!(!has_tag(&it, "needs:lea"));
        assert!(!has_tag(&it, "needs:workflow-scope"));
        assert!(!has_tag(&it, ""));
        assert!(!has_tag(&v(r#"{"tags":"needs:lease-2"}"#), "needs:lease"));
        assert!(!has_tag(&v(r#"{"tags":null}"#), "needs:lease"));
        assert!(!has_tag(&v(r#"{"tags":["needs:lease"]}"#), "needs:lease"));
        assert!(!has_tag(&Value::Null, "needs:lease"));
    }

    #[test]
    fn a_cluster_item_is_one_of_a_listed_project() {
        let it = v(r#"{"project":"home-k3s"}"#);
        assert!(cluster_item(&it, "home-k3s other"));
        assert!(cluster_item(&it, "other home-k3s"));
        assert!(cluster_item(&it, "other\thome-k3s\nx"));
        // NEGATIVE CONTROL: a part of a name, an empty list and an item with no project are none
        assert!(!cluster_item(&it, "home-k3s-lab"));
        assert!(!cluster_item(&it, "k3s"));
        assert!(!cluster_item(&it, ""));
        assert!(!cluster_item(&v(r#"{"task":"x"}"#), ""));
        assert!(!cluster_item(&v(r#"{"project":""}"#), "a  b"));
    }

    #[test]
    fn short_is_the_flag_true_and_nothing_else() {
        assert!(short_item(&v(r#"{"short":true}"#)));
        // NEGATIVE CONTROL: false, absent, a truthy non-boolean and a null item
        assert!(!short_item(&v(r#"{"short":false}"#)));
        assert!(!short_item(&v(r#"{"slug":"a"}"#)));
        assert!(!short_item(&v(r#"{"short":"true"}"#)));
        assert!(!short_item(&Value::Null));
    }

    #[test]
    fn another_source_has_room_when_a_harness_spends_one_with_room() {
        let map = v(r#"{"harnesses":{"codex":{"source":"codex"},"go":{"source":"go"},"c":{}}}"#);
        let rows = v(
            r#"{"sources":[{"name":"go","room":{"ok":true}},{"name":"codex","room":{"ok":false}}]}"#,
        );
        assert!(other_room(&rows, &map));
        // a list of harnesses reads as well as an object of them
        assert!(other_room(&rows, &v(r#"{"harnesses":[{"source":"go"}]}"#)));
        // NEGATIVE CONTROL: a source with no room, one no harness spends, and a missing part
        let full = v(
            r#"{"sources":[{"name":"go","room":{"ok":false}},{"name":"other","room":{"ok":true}}]}"#,
        );
        assert!(!other_room(&full, &map));
        assert!(!other_room(&rows, &v(r#"{"harnesses":{"c":{}}}"#)));
        assert!(!other_room(&rows, &v(r#"{}"#)));
        assert!(!other_room(&v(r#"{"accounts":[]}"#), &map));
        assert!(!other_room(&v(r#"[]"#), &map));
        assert!(!other_room(
            &v(r#"{"sources":[{"room":{"ok":true}}]}"#),
            &v(r#"{"harnesses":{"x":{"source":null}}}"#)
        ));
    }

    #[test]
    fn a_hold_text_names_the_gate_that_held() {
        assert_eq!(gate_id("held (agent-hold dispatch); by the human"), "hold");
        assert_eq!(gate_id("a restore walk is open"), "restore");
        assert_eq!(
            gate_id("every source is spent, and no other source has room"),
            "room"
        );
        assert_eq!(gate_id("account usage unreadable (no answer)"), "usage");
        assert_eq!(gate_id("github budget 90%"), "github");
        assert_eq!(gate_id("load 9 is over the pace"), "machine");
        // NEGATIVE CONTROL: only the text before the first `; ` counts, and a word inside it is no gate
        assert_eq!(gate_id("load 9; github budget"), "machine");
        assert_eq!(gate_id("load 9, and no other source has room; x"), "room");
        assert_eq!(gate_id("the github gate"), "machine");
        assert_eq!(gate_id(""), "machine");
    }

    #[test]
    fn the_cluster_login_is_a_tag_a_research_item_of_a_cluster_project_or_a_word() {
        let w = "kubectl|home-k3s|rbw (get|add)";
        assert!(cluster_login(
            &v(r#"{"tags":"x needs:cluster"}"#),
            "home-config",
            w
        ));
        assert!(cluster_login(
            &v(r#"{"from":"research:x","project":"home-config"}"#),
            "home-config",
            w
        ));
        assert!(cluster_login(
            &v(r#"{"title":"Run KUBECTL get","task":null}"#),
            "home-config",
            w
        ));
        assert!(cluster_login(
            &v(r#"{"title":"a","task":"then rbw add it"}"#),
            "home-config",
            w
        ));
        // NEGATIVE CONTROL: a research item of another project, no words set, and a word it lacks
        assert!(!cluster_login(
            &v(r#"{"from":"research:x","project":"other"}"#),
            "home-config",
            ""
        ));
        assert!(!cluster_login(
            &v(r#"{"title":"kubectl"}"#),
            "home-config",
            ""
        ));
        assert!(!cluster_login(
            &v(r#"{"title":"rbw list"}"#),
            "home-config",
            w
        ));
        assert!(!cluster_login(
            &v(r#"{"tags":"needs:clusters"}"#),
            "home-config",
            w
        ));
        assert!(!cluster_login(&Value::Null, "home-config", w));
        assert!(!cluster_login(&v(r#"{"title":"x"}"#), "", "(unclosed"));
    }

    const STAT: &str = "cpu  100 0 50 800 10 0 0 0 0 0\ncpu0 10 0 5 80 1 0 0 0 0 0\ncpu1 20 0 10 70 2 1 1 1 0 0\ncpu2 30 0 15 60 3 0 0 0 0 0\nintr 5\n";

    #[test]
    fn jiffies_are_summed_over_the_allowed_cpus_only() {
        // cpu1: busy 20+10+2+1+1+1 = 35 (all but idle), total 105; cpu2: busy 48, total 108
        assert_eq!(cpu_jiffies(STAT, "1-2").as_deref(), Some("83 213 1-2"));
        assert_eq!(cpu_jiffies(STAT, "0,2").as_deref(), Some("64 204 0,2"));
        // no allowed set reads no cpuN line; the aggregate is read only where the stat has none
        assert_eq!(
            cpu_jiffies("cpu 4 0 2 10 1 0 0 0\n", "").as_deref(),
            Some("7 17 -")
        );
        // NEGATIVE CONTROL: none of the allowed CPUs is in the stat, and an empty stat
        assert_eq!(cpu_jiffies(STAT, "7-9"), None);
        assert_eq!(cpu_jiffies(STAT, ""), None);
        assert_eq!(cpu_jiffies("", "0"), None);
    }

    fn record() -> Vec<Value> {
        json::values(concat!(
            r#"{"stage":"dispatch","action":"started","ts":"2026-12-20T10:00:00Z","why":"origin=run x"}"#,
            "\n",
            r#"{"stage":"dispatch","action":"started","ts":"2026-12-20T09:00:00Z","why":"origin=run y"}"#,
            "\n",
            r#"{"stage":"dispatch","action":"started","ts":"2026-12-20T11:00:00Z","why":"origin=hand"}"#,
            "\n",
            r#"{"stage":"dispatch","action":"started","ts":null,"why":"origin=run z"}"#,
            "\n",
            r#"{"stage":"land","action":"started","ts":"2026-12-20T12:00:00Z","why":"origin=run"}"#,
        ))
    }

    #[test]
    fn starts_in_the_window_count_and_one_with_no_time_counts_as_now() {
        let t = |s| clock::epoch(s).unwrap();
        let now = t("2026-12-20T10:30:00Z");
        // a 40-minute window: the 10:00 and 11:00 starts, and the ts-less one at now
        assert_eq!(
            started_epochs(&record(), now, now - 40 * 60),
            vec![t("2026-12-20T10:00:00Z"), t("2026-12-20T11:00:00Z"), now]
        );
        // NEGATIVE CONTROL: a window past the start of every row but the later one, and rows that are no dispatch start
        assert_eq!(
            started_epochs(&record(), now, now + 1),
            vec![t("2026-12-20T11:00:00Z")]
        );
        assert!(started_epochs(
            &json::values(r#"{"stage":"land","action":"started"}"#),
            now,
            0
        )
        .is_empty());
    }

    #[test]
    fn the_last_run_start_is_the_newest_origin_run_start() {
        assert_eq!(
            last_run_start(&record()),
            clock::epoch("2026-12-20T10:00:00Z")
        );
        // NEGATIVE CONTROL: a hand start, a start with no time and another stage name none
        assert_eq!(
            last_run_start(&json::values(
                r#"{"stage":"dispatch","action":"started","ts":"2026-12-20T11:00:00Z","why":"origin=hand"}{"stage":"dispatch","action":"started","why":"origin=run "}"#
            )),
            None
        );
        assert_eq!(last_run_start(&[]), None);
    }

    #[test]
    fn run_units_are_two_for_a_heavy_run_and_one_for_any_other_on_that_host() {
        let l = "a/b heavy\nc/d light\ne/f heavy w1\ng/h light w1\ni/j  heavy   w1\nk/l\n";
        assert_eq!(units_on(l, ""), 3);
        assert_eq!(units_on(l, "w1"), 5);
        // NEGATIVE CONTROL: another host, no lines, and a line with no weight
        assert_eq!(units_on(l, "w2"), 0);
        assert_eq!(units_on("", ""), 0);
        assert_eq!(units_on("k/l w1\n", "w1"), 0);
    }

    #[test]
    fn the_account_is_the_pick_else_the_best_one_a_floor_lifts() {
        let rows = v(
            r#"{"pick":"a","accounts":[{"name":"a","dir":"/x","rank":2,"room":{"reasons":[]}},{"name":"b","dir":"/y","rank":1,"room":{"reasons":["pace"]}}]}"#,
        );
        assert_eq!(acct_pick(&rows, ""), Pick::Account(false, "/x".into()));
        let none = v(
            r#"{"pick":null,"why":"all spent","accounts":[{"name":"a","dir":"/x","rank":2,"state":"unread","room":{"reasons":["pace"]}},{"name":"b","dir":"/y","rank":1,"room":{"reasons":["pace"]}},{"name":"c","dir":"/z","rank":0,"room":{"reasons":["pace","5h"]}}]}"#,
        );
        assert_eq!(acct_pick(&none, "human"), Pick::Account(true, "/y".into()));
        // NEGATIVE CONTROL: no floor lifts nothing, a floor lifts only a pace-alone refusal, and the rows with no accounts are unread
        assert_eq!(acct_pick(&none, ""), Pick::None(true, "all spent".into()));
        let other = v(
            r#"{"accounts":[{"name":"c","dir":"/z","rank":0,"room":{"reasons":["pace","5h"]}}]}"#,
        );
        assert_eq!(
            acct_pick(&other, "class"),
            Pick::None(false, "claude-acct gave no reason; the class floor lifts an account refused for its pace alone, and every one past its pace has another refusal".into())
        );
        assert_eq!(acct_pick(&v(r#"{"accounts":{}}"#), ""), Pick::Unread);
        assert_eq!(acct_pick(&Value::Null, ""), Pick::Unread);
    }
}
