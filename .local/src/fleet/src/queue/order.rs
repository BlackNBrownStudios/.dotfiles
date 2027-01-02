//! The queue order: `item-list --order <states...>` sorts the listing it read, the one order every
//! reader (next, list, fleet-dispatch next_items) takes as is, so a lower tier (after aging, below)
//! starts only when no item of a higher one can: a pass takes the first it can place. It ports the
//! jq ORDER, MIX_JQ, CLASS_JQ and STARTED_JQ and the bash order_filter, mix_json and class_window,
//! byte for byte (plan hamster P160). The class helpers (class_index, class_of, started_counts,
//! window_day) are also what the native `mix` verb counts with (tallies.rs).
//!
//! A `red` item first (something is broken), then the human's own place, then an urgent one, then a
//! `sprint` one (its row is held by an open sprint, fleet-dispatch promote), then the human's own asks
//! (human_ask), then priority; inside each of those buckets the class mix when `--classes` is on; then
//! queued time. No project rank: the order comes from the item and its row; load and cost alone bound
//! how many start (fleet-dispatch gate). `after` and other tags hold, not reorder. Cleanup gets
//! its turns from the mix's cleanup share.
//!
//! An item that works an open board row ranks by that row's priority (row_prio, from
//! storyprio::RowsRead), so a retag re-ranks it and the item's own line is only the fallback when
//! notes cannot answer (ar-3011). Two keep their own: a red, whose priority its filer set, and a
//! cleanup item on a #low row, which dispatch promotes at high (dispatch/promote.rs) and so
//! still ranks high. A listing with a queued item read the board before its holds, and the order takes that
//! read (ar-13222); any other reads it here, while the mix counts. `--feed <file>` gets that board read for the
//! listing's sizes (sizing_join) to reuse; a failed write costs only that reuse.
//!
//! The human's own place (`pos:`, a number on a queued item, set by a drag in agent-web's table)
//! ranks right after the reds and before urgent: placed items by pos, then every item never placed in
//! the order below. A red outranks a place and urgent on purpose: the human's rule is that anything
//! broken goes first. The human's own asks (human_ask, lib/human-ask.sh: a #requested item whose asker
//! is not an agent) rank after urgent and sprint and before every unasked high, whatever priority they
//! carry (plan snug-bentley P3, the human's 2026-11-28 start order: urgent, then requested, then high).
//! Inside its tier a ready urgent or high chain successor (chain_high, by the
//! row's priority) goes first, ahead of the class mix (ar-4436).
//!
//! A queued item ages (ar-4554): it ranks one tier higher for each `--age-step` minutes
//! (AGENT_QUEUE_AGE_STEP, 120 by default; 0 turns aging off) since its `ready` (a held item has none, so it ages from when its hold
//! lifts), never above high, so a low item ranks with the highs after two steps. Its priority line is
//! not rewritten. Aging and the chain-successor rule order work inside the asks bucket and inside the
//! unasked one; an ask of any priority outranks an aged or chain item that is not one. `--age-now`
//! (AGENT_QUEUE_NOW as epoch seconds) is the clock it ages by, else the wall clock. Why: strict tiers
//! let highs that arrive all day hold a low item without bound (2026-11-25: 8 low items queued 13-15h,
//! queued age p90 765m, while the queue moved 594 items in 24h
//! with a dwell p50 of 7m).
//!
//! The class mix (`--classes <cfg>`, class_cfg's JSON; only a listing with queued items mixes, so a
//! read of running or done items pays no read of done/): inside each bucket the next item comes from
//! the class furthest under its share of the starts counted in the window (done in the last
//! window_days plus running and review), a class short of its `min_live` first, ties by class order.
//! `LAG_PLACES` bounds how far a class's past lead counts. A listing that already holds every running,
//! review and done item since the window's first day counts from itself (ar-7706); any other reads the
//! window, each done day before today from its count file under `--mix-cache` while that file's key
//! holds: the dir, the day, the day dir's mtime and file count, then the class config (ar-9164).
//! A window that cannot be read orders without the mix.
//!
//! Errors: a value jq could not have read (a non-string priority, a share that is no number) fails
//! the ordered listing, as the jq's error failed it.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::storyprio::RowsRead;
use super::{hold, items};
use agent_core::priority;
use fleet_base::call::Call;
use fleet_base::clock;
use fleet_base::json::{self, Value};

/// The header keys the class window reads: class_of's (tags, from, project, type) and started.
pub(super) const CLASS_HEADS: [&str; 5] = ["tags", "from", "project", "type", "started"];

/// Sort `items`, the listing of `words` (the listed states, with any `--since D` and `--date D`),
/// into the queue order. `read` is the board read the listing's gates made, none when it made none.
pub(super) fn apply(
    c: &Call,
    dir: &str,
    words: &str,
    items: Vec<Value>,
    read: Option<RowsRead>,
) -> Result<Vec<Value>, String> {
    let age = age_of(c)?;
    let tokens: Vec<&str> = words.split_whitespace().collect();
    let cfg = c
        .flag("--classes")
        .filter(|s| !s.is_empty() && tokens.contains(&"queued"));
    let cache = c.flag("--mix-cache").unwrap_or("");
    let (rows, base) = crate::stream::scope(|s| {
        let board = s.spawn(|| {
            read.unwrap_or_else(|| {
                RowsRead::read(&super::story::Real, Path::new(dir), &tokens, &[])
            })
        });
        let base = match cfg {
            Some(cfg) => mix_base(dir, cfg, cache, &tokens, &items),
            None => Ok(None),
        };
        (board.join(), base)
    });
    let rows = rows.map_err(|_| "item-list: the board read failed".to_string())?;
    let base = base?;
    let mut items = items;
    if let (Some(prios), Some(feed)) = (rows.prios(), rows.text()) {
        if let Some(f) = c.flag("--feed").filter(|f| !f.is_empty()) {
            if let Err(e) = fs::write(f, feed) {
                eprintln!("item-list: {f}: {e}");
            }
        }
        let rp = json::parse(&prios).ok_or("item-list: the row priorities are no JSON")?;
        for it in &mut items {
            row_prio(it, &rp)?;
        }
    }
    match base {
        None => by_bucket(items, &age),
        Some(m) => mix(m, items, &age),
    }
}

/// The aging clock: `--age-step` minutes (digits alone; the bash passes AGENT_QUEUE_AGE_STEP) and `--age-now`
/// epoch seconds (the wall clock when not given or empty).
fn age_of(c: &Call) -> Result<Age, String> {
    let s = c.need("--age-step")?;
    let step = s
        .parse::<i64>()
        .ok()
        .filter(|_| fleet_base::ere::digits(s))
        .ok_or_else(|| format!("item-list: --age-step must be whole minutes: {s}"))?;
    let now = match c.flag("--age-now").filter(|s| !s.is_empty()) {
        None => clock::now(),
        Some(s) => s
            .parse::<i64>()
            .map_err(|_| format!("item-list: --age-now must be epoch seconds: {s}"))?,
    };
    Ok(Age { step, now })
}

/// The order with no class mix: `sort_by([bucket, .queued])`, stable.
fn by_bucket(items: Vec<Value>, age: &Age) -> Result<Vec<Value>, String> {
    let keys = items
        .iter()
        .map(|it| Ok(Value::Arr(vec![bucket(it, age)?, it.at("queued").clone()])))
        .collect::<Result<Vec<Value>, String>>()?;
    let mut keyed: Vec<(Value, Value)> = keys.into_iter().zip(items).collect();
    keyed.sort_by(|a, b| json::cmp(&a.0, &b.0));
    Ok(keyed.into_iter().map(|(_, it)| it).collect())
}

/// The clock and step aging reads.
pub(crate) struct Age {
    pub(crate) step: i64,
    pub(crate) now: i64,
}

/// Whether `a` starts before `b` whenever each was queued: its bucket sorts first, and the class mix
/// orders inside a bucket alone.
pub(crate) fn starts_before(a: &Value, b: &Value, age: &Age) -> Result<bool, String> {
    Ok(json::cmp(&bucket(a, age)?, &bucket(b, age)?).is_lt())
}

/// jq's `(.tags // "") | if type == "array" then join(" ") else tostring end`.
fn tag_text(v: &Value) -> Result<String, String> {
    Ok(match v {
        Value::Null | Value::Bool(false) => String::new(),
        Value::Arr(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs {
                out.push(match x {
                    Value::Null => String::new(),
                    Value::Arr(_) | Value::Obj(_) => {
                        return Err("item-list: a tag list holds a list or object".into())
                    }
                    x => x.text(),
                });
            }
            out.join(" ")
        }
        v => v.text(),
    })
}

/// jq's `[splits("\\s+")]`: the text cut at each run of whitespace, an edge run giving an empty
/// word, so "" is [""].
fn ws_split(s: &str) -> Vec<&str> {
    let (mut out, mut start, mut in_ws, mut ws_start) = (Vec::new(), 0, false, 0);
    for (i, ch) in s.char_indices() {
        if ch.is_whitespace() {
            if !in_ws {
                in_ws = true;
                ws_start = i;
            }
        } else if in_ws {
            out.push(&s[start..ws_start]);
            start = i;
            in_ws = false;
        }
    }
    if in_ws {
        out.push(&s[start..ws_start]);
        out.push("");
    } else {
        out.push(&s[start..]);
    }
    out
}

/// ORDER's `untagged($t)`: no word of the item's tags is `t`.
fn untagged(it: &Value, t: &str) -> Result<bool, String> {
    Ok(!hold::has_word(&tag_text(it.at("tags"))?, t))
}

/// `(.k // "")` as the string a regex test reads; a value no regex can read is jq's error.
pub(crate) fn str_or_empty<'a>(it: &'a Value, k: &str) -> Result<&'a str, String> {
    match it.at(k) {
        Value::Null | Value::Bool(false) => Ok(""),
        Value::Str(s) => Ok(s),
        v => Err(format!("item-list: {k} is no string: {}", v.to_json())),
    }
}

/// jq's `$` at a test's end: the end, or just before a final newline.
pub(crate) fn strip_nl(s: &str) -> &str {
    s.strip_suffix('\n').unwrap_or(s)
}

/// `from` is the human, which is also the default of an item with none.
pub(crate) fn human_from(it: &Value) -> bool {
    it.or("from", &Value::Str("human".into())).as_str() == Some("human")
}

/// lib/human-ask.sh `human_ask`: a #requested item whose asker is not an agent.
pub(crate) fn human_ask(it: &Value) -> Result<bool, String> {
    let tags = format!(" {} ", str_or_empty(it, "tags")?);
    if !(tags.contains(" requested ") || tags.contains(" #requested ")) {
        return Ok(false);
    }
    Ok(it.or("asker", &Value::Null).as_str() != Some("agent"))
}

/// The one test of a chain successor: an urgent or high item that waits on an `after:` and works a
/// plan (a `plan:`, a validate tag, or a task that names its phases of a plan).
pub(crate) fn chain_high(it: &Value) -> Result<bool, String> {
    let empty = Value::Str(String::new());
    if *it.or("after", &empty) == empty {
        return Ok(false);
    }
    if !matches!(strip_nl(str_or_empty(it, "priority")?), "urgent" | "high") {
        return Ok(false);
    }
    if *it.or("plan", &empty) != empty
        || format!(" {} ", tag_text(it.at("tags"))?).contains(" validate ")
    {
        return Ok(true);
    }
    let task = str_or_empty(it, "task")?;
    Ok(hold::phase_at(task, |s, i| i == 0 || s[..i].ends_with(char::is_whitespace)).is_some())
}

/// ORDER's `tier`: the priority's rank (1 for a word priorities.json does not name), less one for
/// each aging step a queued item has waited since its ready, never above high (1).
fn tier(it: &Value, age: &Age) -> Result<f64, String> {
    let p = match it.at("priority") {
        Value::Str(w) => priority::rank(w).map_or(1.0, |r| r as f64),
        v => return Err(format!("item-list: priority is no word: {}", v.to_json())),
    };
    if p <= 1.0 || age.step <= 0 || it.at("state").as_str() != Some("queued") {
        return Ok(p);
    }
    let Some(r) = clock::jq_epoch(str_or_empty(it, "ready")?) else {
        return Ok(p);
    };
    let steps = ((age.now - r) as f64 / 60.0 / age.step as f64).floor();
    Ok((p - steps).min(p).max(1.0))
}

/// ORDER's `row_prio`: an item that works a row the board answered for takes that row's priority,
/// but a red keeps its own and a cleanup item on a low row ranks high.
fn row_prio(it: &mut Value, rowprio: &Value) -> Result<(), String> {
    let row = str_or_empty(it, "row")?;
    let r = rowprio.at(row).clone();
    if r == Value::Null || !untagged(it, "red")? {
        return Ok(());
    }
    if r.as_str() == Some("low") && !untagged(it, "cleanup")? {
        it.put("priority", Value::Str("high".into()));
    } else {
        it.put("priority", r);
    }
    Ok(())
}

/// ORDER's `placed`: a queued item, not red, whose pos is a whole number.
fn placed(it: &Value) -> Result<bool, String> {
    if it.at("state").as_str() != Some("queued") || !untagged(it, "red")? {
        return Ok(false);
    }
    let pos = match it.at("pos") {
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    };
    let p = strip_nl(&pos);
    Ok(fleet_base::ere::digits(p))
}

/// ORDER's `bucket`: the key an item sorts by before its queued time.
fn bucket(it: &Value, age: &Age) -> Result<Value, String> {
    let placed = placed(it)?;
    let pos = if !placed {
        Value::Num(0.0)
    } else {
        match it.at("pos") {
            Value::Str(s) => {
                json::tonumber(s).ok_or_else(|| format!("item-list: pos is no number: {s}"))?
            }
            v => v.clone(),
        }
    };
    let chain = chain_high(it)? && *it.at("hold") == Value::Null;
    Ok(Value::Arr(vec![
        Value::Bool(untagged(it, "red")?),
        Value::Bool(!placed),
        pos,
        Value::Bool(it.at("priority").as_str() != Some("urgent")),
        Value::Bool(untagged(it, "sprint")?),
        Value::Bool(!human_ask(it)?),
        Value::Num(tier(it, age)?),
        Value::Bool(!chain),
    ]))
}

/// CLASS_JQ's `class_index`: the class list, and for each tag, from, project and kind the first
/// class that names it.
pub(super) struct Index {
    cs: Vec<Value>,
    names: Vec<Value>,
    by: [HashMap<String, usize>; 4],
    none: bool,
    default: Value,
}

/// The class keys class_index reads, in class_of's order after the tags.
const CLASS_KEYS: [&str; 4] = ["tags", "from", "projects", "kinds"];

/// jq's `.[]?` over a value: an array's items or an object's values, nothing for any other.
fn each(v: &Value) -> &[Value] {
    match v {
        Value::Arr(xs) => xs,
        _ => &[],
    }
}

/// The values `.[]?` gives of `v`.
fn each_of(v: &Value) -> Vec<&Value> {
    match v {
        Value::Obj(kv) => kv.iter().map(|(_, x)| x).collect(),
        v => each(v).iter().collect(),
    }
}

/// A class's value for `key`; a class that is no object (nor null) is jq's error.
fn class_key<'a>(c: &'a Value, key: &str) -> Result<&'a Value, String> {
    match c {
        Value::Null | Value::Obj(_) => Ok(c.at(key)),
        v => Err(format!("item-list: a class is no object: {}", v.to_json())),
    }
}

pub(super) fn class_index(cs: &Value) -> Result<Index, String> {
    let Value::Arr(cs) = cs else {
        return Err("item-list: classes is no list".into());
    };
    let mut by: [HashMap<String, usize>; 4] = Default::default();
    for (i, c) in cs.iter().enumerate() {
        for (m, key) in CLASS_KEYS.iter().enumerate() {
            for v in each_of(class_key(c, key)?) {
                if let Value::Str(s) = v {
                    by[m].entry(s.clone()).or_insert(i);
                }
            }
        }
    }
    let names = cs
        .iter()
        .map(|c| class_key(c, "name").cloned())
        .collect::<Result<Vec<_>, _>>()?;
    let mut default = Value::Str("none".into());
    for c in cs {
        if *class_key(c, "default")? == Value::Bool(true) {
            let name = class_key(c, "name")?;
            if name.truthy() {
                default = name.clone();
            }
            break;
        }
    }
    Ok(Index {
        none: by[0].contains_key(""),
        cs: cs.clone(),
        names,
        by,
        default,
    })
}

/// CLASS_JQ's `class_of`: the class of the item's first tag a class names, else of its from, its
/// project, its type, else the default class. A class with no string name is no class a count or
/// the mix can key, which the jq failed on.
pub(super) fn class_of(it: &Value, ix: &Index) -> Result<String, String> {
    let text = tag_text(it.at("tags"))?;
    let words: Vec<&str> = if ix.none || text.chars().any(|c| c.is_whitespace() && c != ' ') {
        ws_split(&text)
    } else if text.is_empty() {
        Vec::new()
    } else {
        text.split(' ').collect()
    };
    let mut i = words.iter().filter_map(|w| ix.by[0].get(*w).copied()).min();
    for (m, (field, key)) in [("from", "from"), ("project", "projects"), ("type", "kinds")]
        .iter()
        .enumerate()
    {
        if i.is_some() {
            break;
        }
        let empty = Value::Str(String::new());
        i = match it.or(field, &empty) {
            Value::Str(s) => ix.by[m + 1].get(s).copied(),
            v => {
                let mut hit = None;
                for (j, c) in ix.cs.iter().enumerate() {
                    if each_of(class_key(c, key)?).into_iter().any(|x| x == v) {
                        hit = Some(j);
                        break;
                    }
                }
                hit
            }
        };
    }
    match i.map_or(&ix.default, |i| &ix.names[i]) {
        Value::Str(s) => Ok(s.clone()),
        v => Err(format!(
            "item-list: a class name is no string: {}",
            v.to_json()
        )),
    }
}

/// Counts by class name, in name order, as jq's `group_by(.c) | map({(.c): length}) | add` keeps them.
pub(super) type Counts = BTreeMap<String, f64>;

fn counts_value(m: &Counts) -> Value {
    Value::Obj(m.iter().map(|(k, v)| (k.clone(), Value::Num(*v))).collect())
}

/// The days a class with runnable items may start none before mix calls it starved.
pub(super) const STARVE_DAYS: f64 = 3.0; // mechanism: nothing ever set it, and the mix's window is the knob
/// How many of the shares' places a class's past lead counts for, so one idle for days does not take
/// every start until it catches up.
const LAG_PLACES: f64 = 20.0; // mechanism: nothing ever set it; the shares are the knob

/// STARTED_JQ's `started_counts` over items that started: by class (window), those running (live), and
/// those started in the last `STARVE_DAYS` (recent, which only `mix` prints).
pub(super) struct Started {
    pub(super) window: Counts,
    pub(super) live: Counts,
    pub(super) recent: Counts,
}

/// STARTED_JQ's `started_counts`: the items that started, by class (the window), the running ones
/// (live) and the ones whose started (its fraction cut) is within `STARVE_DAYS` of now (recent).
pub(super) fn started_counts<'a>(
    cfg: &Value,
    items: impl Iterator<Item = &'a Value>,
) -> Result<Started, String> {
    let cut = clock::now_f64() - STARVE_DAYS * 86400.0;
    let ix = class_index(cfg.at("classes"))?;
    let mut n = Started {
        window: Counts::new(),
        live: Counts::new(),
        recent: Counts::new(),
    };
    let empty = Value::Str(String::new());
    for it in items {
        if *it.or("started", &empty) == empty {
            continue;
        }
        let c = class_of(it, &ix)?;
        if it.at("state").as_str() == Some("running") {
            *n.live.entry(c.clone()).or_default() += 1.0;
        }
        let at = match it.at("started") {
            Value::Str(s) => clock::jq_epoch(s).unwrap_or(0),
            v => return Err(format!("item-list: started is no string: {}", v.to_json())),
        };
        if at as f64 >= cut {
            *n.recent.entry(c.clone()).or_default() += 1.0;
        }
        *n.window.entry(c).or_default() += 1.0;
    }
    Ok(n)
}

/// The mix's base (`$cfg + {done, live}`): the class config and the window's counts.
struct Base {
    cfg: Value,
    done: Counts,
    live: Counts,
}

/// The dir a done file is filed under (`.file | split("/") | .[-2]`).
fn day_of(it: &Value) -> Result<Option<String>, String> {
    let f = match it.at("file") {
        Value::Str(f) => f,
        v => return Err(format!("item-list: file is no string: {}", v.to_json())),
    };
    let parts: Vec<&str> = f.split('/').collect();
    Ok((parts.len() >= 2).then(|| parts[parts.len() - 2].to_string()))
}

/// mix_json: the class mix's base for a listing of `tokens`: the class config with the window's
/// counts (done, live) added, or none when the window cannot be read.
fn mix_base(
    dir: &str,
    cfg_text: &str,
    cache: &str,
    tokens: &[&str],
    items: &[Value],
) -> Result<Option<Base>, String> {
    let cfg = json::parse(cfg_text).ok_or("item-list: --classes is no JSON")?;
    let (mut since, mut states, mut i) = ("", Vec::new(), 0);
    while i < tokens.len() {
        match tokens[i] {
            "--since" => {
                since = tokens.get(i + 1).copied().unwrap_or("");
                i += 2;
            }
            "--date" => i += 2,
            t => {
                states.push(t);
                i += 1;
            }
        }
    }
    let wall = clock::now();
    let all = ["running", "review", "done"]
        .iter()
        .all(|s| states.contains(s));
    if let Some(w) =
        window_day(&cfg, wall).filter(|w| !since.is_empty() && all && since <= w.as_str())
    {
        // ar-7706: the listing holds the whole window, so it counts from itself.
        let mut counted = Vec::new();
        for it in items {
            let take = match it.at("state").as_str() {
                Some("running" | "review") => true,
                Some("done") => day_of(it)?.is_some_and(|d| d.as_str() >= w.as_str()),
                _ => false,
            };
            if take {
                counted.push(it);
            }
        }
        let n = started_counts(&cfg, counted.into_iter())?;
        return Ok(Some(Base {
            cfg,
            done: n.window,
            live: n.live,
        }));
    }
    Ok(class_window(dir, cfg, cfg_text, cache, wall))
}

/// The window's first day: `window_days - 1` local days before today, none past since_day's 9999.
pub(super) fn window_day(cfg: &Value, wall: i64) -> Option<String> {
    let wd = match cfg.at("window_days") {
        Value::Null | Value::Bool(false) => 7.0,
        v => v.as_f64()?,
    };
    let n = wd as i64 - 1;
    if !(0..=9999).contains(&n) || wd.fract() != 0.0 {
        return None;
    }
    let today = clock::day_num(&clock::local_day(wall))?;
    Some(clock::utc_z((today - n) * 86400)[..10].to_string())
}

/// A count file's third line as class_window wrote it: `{"<class>":<n>,...}` or `{}`.
fn count_line(v: &str) -> bool {
    let Some(inner) = v.strip_prefix('{').and_then(|r| r.strip_suffix('}')) else {
        return false;
    };
    inner.is_empty()
        || inner.split(',').all(|e| {
            let Some(rest) = e.strip_prefix('"') else {
                return false;
            };
            let Some((name, n)) = rest.split_once("\":") else {
                return false;
            };
            !name.is_empty() && !name.contains('"') && fleet_base::ere::digits(n)
        })
}

/// A file's first three lines, each ended by a newline (bash `read` fails on one that is not).
fn three_lines(path: &Path) -> Option<[String; 3]> {
    let text = fs::read_to_string(path).ok()?;
    let mut it = text.split_inclusive('\n');
    let mut line = || {
        it.next()
            .and_then(|l| l.strip_suffix('\n'))
            .map(String::from)
    };
    Some([line()?, line()?, line()?])
}

/// `find -printf %T@` of a dir's mtime: seconds, a dot, then 10 digits.
fn mtime_at(md: &fs::Metadata) -> (i64, String) {
    let (s, ns) = (md.mtime(), md.mtime_nsec());
    (s, format!("{s}.{ns:09}0"))
}

/// class_window: the mix's base counted over the window: the running and review items and the done
/// days from its first, a past day read from its cache file while that file's key and config hold,
/// and a day counted fresh cached for the next listing (a day touched in the last second is counted
/// but not cached, as more may be filed into it). None when the window cannot be counted.
fn class_window(dir: &str, cfg: Value, cfg_text: &str, cache: &str, wall: i64) -> Option<Base> {
    let since = window_day(&cfg, wall)?;
    let cdir = (!cache.is_empty()).then(|| format!("{cache}/{}", dir.replace('/', "_")));
    let w = window_files(dir, &since, cdir.as_deref(), cfg_text, wall)?;
    let heads: Vec<String> = CLASS_HEADS.iter().map(|k| k.to_string()).collect();
    let listed = items::heads_of(dir, &w.files, &heads);
    let Started { window, live, .. } = started_counts(&cfg, listed.iter()).ok()?;
    if let Some(cd) = cdir {
        // write_cache prunes stale days even when it caches none, so only the counting is skipped.
        let fresh = match w.keep.is_empty() {
            true => HashMap::new(),
            false => day_counts(&cfg, &listed)?,
        };
        write_cache(&cd, &since, cfg_text, &w.keep, &fresh);
    }
    let done = summed(&w.kept, &window);
    Some(Base { cfg, done, live })
}

/// What the window reads: the files to count, the cached days' counts, and the days to cache
/// (each with its key).
struct Window {
    files: Vec<String>,
    kept: Vec<Value>,
    keep: Vec<(String, String)>,
}

/// The done day dirs (no dot names), sorted, each with its metadata.
fn day_dirs(dir: &str) -> Vec<(String, fs::Metadata)> {
    let mut days = Vec::new();
    if let Ok(rd) = fs::read_dir(format!("{dir}/done")) {
        for e in rd.flatten() {
            let (Ok(name), Ok(md)) = (e.file_name().into_string(), e.metadata()) else {
                continue;
            };
            if md.is_dir() && !name.starts_with('.') {
                days.push((name, md));
            }
        }
    }
    days.sort_by(|a, b| a.0.cmp(&b.0));
    days
}

/// The window from `since`: each done day from its cache file when that file's key and config
/// hold, else its files to count (and, past the last second and in the cache, its key to write),
/// then every running and review file. None when a cache line that passed the shape check is no JSON.
fn window_files(
    dir: &str,
    since: &str,
    cdir: Option<&str>,
    cfg_text: &str,
    wall: i64,
) -> Option<Window> {
    let mut w = Window {
        files: Vec::new(),
        kept: Vec::new(),
        keep: Vec::new(),
    };
    for (d, md) in day_dirs(dir).iter().filter(|(d, _)| d.as_str() >= since) {
        let day = super::store::items_in(&Path::new(dir).join("done").join(d));
        let (secs, m) = mtime_at(md);
        let key = format!("{dir}\t{d} {m} {}", day.len());
        if let Some(cd) = cdir.filter(|_| is_day_shape(d)) {
            if let Some([k, c, v]) = three_lines(&Path::new(cd).join(d)) {
                if k == key && c == cfg_text && count_line(&v) {
                    w.kept.push(json::parse(&v)?);
                    continue;
                }
            }
            if secs < wall - 1 {
                w.keep.push((d.clone(), key));
            }
        }
        w.files.extend(day.iter().map(|p| p.display().to_string()));
    }
    for st in ["running", "review"] {
        let its = super::store::items_in(&Path::new(dir).join(st));
        w.files.extend(its.iter().map(|p| p.display().to_string()));
    }
    Some(w)
}

/// Each counted done day's started counts, by its day.
fn day_counts(cfg: &Value, listed: &[Value]) -> Option<HashMap<String, Counts>> {
    let mut by_day: BTreeMap<String, Vec<&Value>> = BTreeMap::new();
    for it in listed
        .iter()
        .filter(|it| it.at("state").as_str() == Some("done"))
    {
        let d = day_of(it).ok()?.unwrap_or_default();
        by_day.entry(d).or_default().push(it);
    }
    let mut fresh = HashMap::new();
    for (d, its) in by_day {
        fresh.insert(d, started_counts(cfg, its.into_iter()).ok()?.window);
    }
    Some(fresh)
}

/// The cached days' counts plus the counted ones, by class.
fn summed(kept: &[Value], window: &Counts) -> Counts {
    let mut done = Counts::new();
    for v in kept {
        if let Value::Obj(kv) = v {
            for (k, n) in kv {
                *done.entry(k.clone()).or_default() += n.f();
            }
        }
    }
    for (k, n) in window {
        *done.entry(k.clone()).or_default() += n;
    }
    done
}

/// A `YYYY-MM-DD` shaped name (the shape class_window caches), whatever its numbers.
fn is_day_shape(d: &str) -> bool {
    d.len() == 10
        && d.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// Drop the cache's files of days before the window (and a leftover `.<day>.*` temp), then write
/// each freshly counted past day's file through a temp file and a rename. Every failure costs only
/// the cache: the next listing counts that day again.
fn write_cache(
    cd: &str,
    since: &str,
    cfg_text: &str,
    keep: &[(String, String)],
    fresh: &HashMap<String, Counts>,
) {
    if let Ok(rd) = fs::read_dir(cd) {
        for e in rd.flatten() {
            let Ok(n) = e.file_name().into_string() else {
                continue;
            };
            let listed = !n.starts_with('.') || n.starts_with(".2");
            if listed && n.strip_prefix('.').unwrap_or(&n) < since {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    if keep.is_empty() || fs::create_dir_all(cd).is_err() {
        return;
    }
    for (d, key) in keep {
        let v = counts_value(fresh.get(d).unwrap_or(&Counts::new())).to_json();
        // lossy: the cache; the next listing counts that day again
        let _ =
            agent_core::files::replace(&Path::new(cd).join(d), format!("{key}\n{cfg_text}\n{v}\n"));
    }
}

/// A number from the mix config (`// 0` for null or false); any other value is no count.
fn num_or_zero(v: &Value, what: &str) -> Result<f64, String> {
    match v {
        Value::Null | Value::Bool(false) => Ok(0.0),
        Value::Num(n) | Value::Lit(n, _) => Ok(*n),
        v => Err(format!("item-list: {what} is no number: {}", v.to_json())),
    }
}

/// MIX_JQ's `mix`: each bucket in queued order, its items taken class by class, each next from the
/// class furthest under its share of the counted starts (n / share), a class short of its min_live
/// first, ties by class order. An item that holds still takes its place (the mix orders, never
/// drops), and only one that can start counts toward its class (ar-7868: a held head stopped
/// counting a start it never made). Each class keeps its own place in its line (p), so a held head
/// is passed once, not every step. `LAG_PLACES` caps a class's lead before each bucket, so a class
/// idle for days does not take every start until it catches up.
fn mix(m: Base, items: Vec<Value>, age: &Age) -> Result<Vec<Value>, String> {
    let sh = Shares::of(&m.cfg)?;
    let (mut n, mut l) = (m.done, m.live);
    let mut out = Vec::with_capacity(items.len());
    let mut keyed = Vec::with_capacity(items.len());
    for it in items {
        keyed.push((bucket(&it, age)?, it));
    }
    for group in json::group_by(keyed, |(b, _)| b.clone()) {
        let group = json::sort_by(group, |(_, it)| it.at("queued").clone());
        let mut q: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for (_, it) in group {
            q.entry(class_of(&it, &sh.ix)?).or_default().push(it);
        }
        sh.cap_lead(&q, &mut n);
        sh.take_bucket(&q, &mut n, &mut l, &mut out);
    }
    Ok(out)
}

/// Whether an item can start (no hold).
fn free(it: &Value) -> bool {
    *it.at("hold") == Value::Null
}

/// The mix config read once: each class's share and min_live, and the positive shares' sum.
struct Shares {
    ix: Index,
    share: HashMap<String, f64>,
    minlive: HashMap<String, f64>,
    sum: f64,
}

impl Shares {
    fn of(m: &Value) -> Result<Shares, String> {
        let classes = m.at("classes");
        let ix = class_index(classes)?;
        let (mut share, mut minlive) = (HashMap::new(), HashMap::new());
        for c in each(classes) {
            let name = match class_key(c, "name")? {
                Value::Str(s) => s.clone(),
                v => {
                    return Err(format!(
                        "item-list: a class name is no string: {}",
                        v.to_json()
                    ))
                }
            };
            let sh = match class_key(c, "share")? {
                Value::Bool(true) => 0.0,
                v => num_or_zero(v, "share")?,
            };
            share.insert(name.clone(), sh);
            minlive.insert(name, num_or_zero(class_key(c, "min_live")?, "min_live")?);
        }
        let sum: f64 = share.values().filter(|s| **s > 0.0).sum();
        Ok(Shares {
            ix,
            share,
            minlive,
            sum,
        })
    }

    fn sh(&self, c: &str) -> f64 {
        self.share.get(c).copied().unwrap_or(0.0)
    }

    /// How far a class is under its share: its counted starts over its share; none share, last.
    fn ratio(&self, c: &str, n: &Counts) -> f64 {
        if self.sh(c) > 0.0 {
            n.get(c).copied().unwrap_or(0.0) / self.sh(c)
        } else {
            f64::INFINITY
        }
    }

    /// A class's place in the config, an unlisted one after all.
    fn order(&self, c: &str) -> f64 {
        self.ix
            .names
            .iter()
            .position(|x| *x == Value::Str(c.into()))
            .map_or(1e9, |i| i as f64)
    }

    /// Cap each sharing class with a free item at `LAG_PLACES / sum` ahead of the furthest behind
    /// of them.
    fn cap_lead(&self, q: &BTreeMap<String, Vec<Value>>, n: &mut Counts) {
        if self.sum == 0.0 {
            return;
        }
        let inn: Vec<&String> = q
            .iter()
            .filter(|(c, its)| self.sh(c) > 0.0 && its.iter().any(free))
            .map(|(c, _)| c)
            .collect();
        if inn.is_empty() {
            return;
        }
        let top = inn
            .iter()
            .map(|c| self.ratio(c, n))
            .fold(f64::INFINITY, f64::min)
            + LAG_PLACES / self.sum;
        for c in inn {
            let cap = top * self.sh(c);
            let v = n.get(c.as_str()).copied().unwrap_or(0.0).min(cap);
            n.insert(c.clone(), v);
        }
    }

    /// One bucket's items onto `out`, each step the head of the class first by [not short of its
    /// min_live, ratio, config order]; a free one counts a start (and is marked short when it was).
    fn take_bucket(
        &self,
        q: &BTreeMap<String, Vec<Value>>,
        n: &mut Counts,
        l: &mut Counts,
        out: &mut Vec<Value>,
    ) {
        let mut p: HashMap<String, usize> = HashMap::new();
        let total: usize = q.values().map(Vec::len).sum();
        for _ in 0..total {
            let pos = |c: &str| p.get(c).copied().unwrap_or(0);
            let short = |c: &str, l: &Counts| {
                self.minlive.get(c).copied().unwrap_or(0.0) > l.get(c).copied().unwrap_or(0.0)
                    && q[c].get(pos(c)).is_none_or(free)
            };
            let mut best: Option<(&String, [f64; 3])> = None;
            for (c, its) in q {
                if pos(c) >= its.len() {
                    continue;
                }
                let k = [
                    if short(c, l) { 0.0 } else { 1.0 },
                    self.ratio(c, n),
                    self.order(c),
                ];
                if best
                    .as_ref()
                    .is_none_or(|(_, b)| k.partial_cmp(b).is_some_and(|o| o.is_lt()))
                {
                    best = Some((c, k));
                }
            }
            let c = best.expect("a step has an item left").0.clone();
            let is_short = short(&c, l);
            let at = pos(&c);
            let mut it = q[&c][at].clone();
            p.insert(c.clone(), at + 1);
            if free(&it) {
                if is_short {
                    it.put("short", Value::Bool(true));
                }
                *n.entry(c.clone()).or_default() += 1.0;
                *l.entry(c).or_default() += 1.0;
            }
            out.push(it);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(pairs: &[(&str, &str)]) -> Value {
        Value::Obj(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), Value::Str(v.to_string())))
                .collect(),
        )
    }

    fn slugs(v: &[Value]) -> Vec<String> {
        v.iter().map(|it| it.at("slug").text()).collect()
    }

    const AGE: Age = Age {
        step: 120,
        now: 1_000_000,
    };

    fn sorted(items: Vec<Value>) -> Vec<Value> {
        let mut keyed: Vec<(Value, Value)> = items
            .into_iter()
            .map(|it| {
                (
                    Value::Arr(vec![bucket(&it, &AGE).unwrap(), it.at("queued").clone()]),
                    it,
                )
            })
            .collect();
        keyed.sort_by(|a, b| json::cmp(&a.0, &b.0));
        keyed.into_iter().map(|(_, it)| it).collect()
    }

    #[test]
    fn ws_split_reads_as_jq_splits() {
        assert_eq!(ws_split(""), vec![""]);
        assert_eq!(ws_split("a  b"), vec!["a", "b"]);
        assert_eq!(ws_split(" a\tb "), vec!["", "a", "b", ""]);
    }

    #[test]
    fn red_then_place_then_urgent_then_ask_then_priority() {
        let q = |slug: &str, prio: &str, extra: &[(&str, &str)]| {
            let mut v = obj(&[
                ("slug", slug),
                ("state", "queued"),
                ("priority", prio),
                ("queued", "2026-12-01T00:00:00Z"),
            ]);
            for (k, x) in extra {
                v.put(k, Value::Str(x.to_string()));
            }
            v
        };
        let out = sorted(vec![
            q("low", "low", &[]),
            q("high", "high", &[]),
            q("ask", "low", &[("tags", "requested")]),
            q("urgent", "urgent", &[]),
            q("placed", "low", &[("pos", "2")]),
            q("red", "low", &[("tags", "red")]),
        ]);
        assert_eq!(
            slugs(&out),
            ["red", "placed", "urgent", "ask", "high", "low"]
        );
    }

    #[test]
    fn a_whole_red_word_jumps_the_humans_asks_follow_urgent_and_a_cleanup_tag_moves_nothing() {
        let q = |slug: &str, prio: &str, at: &str, tags: &str, asker: &str| {
            obj(&[
                ("slug", slug),
                ("state", "queued"),
                ("priority", prio),
                ("queued", at),
                ("tags", tags),
                ("asker", asker),
            ])
        };
        let out = sorted(vec![
            q("a-high", "high", "01", "", ""),
            q("cleanup", "high", "02", "cleanup tier3", ""),
            q("urgent", "urgent", "03", "", ""),
            q("red-low", "low", "04", "red cause:x", ""),
            q("reddish", "high", "05", "reddish", ""),
            q("cleanup-low", "low", "06", "cleanup", ""),
            q("normal", "normal", "00", "", ""),
            q("ask-low", "low", "07", "requested", ""),
            q("ask-normal", "normal", "08", "#requested", ""),
            q("agent-ask", "high", "09", "requested", "agent"),
        ]);
        assert_eq!(
            slugs(&out),
            [
                "red-low",
                "urgent",
                "ask-normal",
                "ask-low",
                "a-high",
                "cleanup",
                "reddish",
                "agent-ask",
                "normal",
                "cleanup-low"
            ]
        );
    }

    #[test]
    fn a_ready_chain_successor_goes_ahead_of_a_short_class_and_a_held_or_low_one_does_not() {
        // ar-4436: the next step of started work is not ranked as fresh intake.
        let m = json::parse(
            r#"{"classes":[{"name":"gamework","share":10,"projects":["game"],"min_live":2},{"name":"other","share":10,"default":true}]}"#,
        )
        .unwrap();
        let it = |slug: &str, project: &str, prio: &str, at: &str, extra: &[(&str, &str)]| {
            let mut v = obj(&[
                ("slug", slug),
                ("state", "queued"),
                ("project", project),
                ("priority", prio),
                ("queued", at),
            ]);
            for (k, x) in extra {
                v.put(k, Value::Str(x.to_string()));
            }
            v
        };
        let after = ("after", "p0");
        let two = ("task", "Phase 2 of the plan /plans/x.md: two.");
        let three = ("task", "Phase 3 of the plan /plans/x.md: three.");
        let held = ("hold", "after g1");
        let items = vec![
            it("hp", "app", "high", "01", &[("after", "g1"), three, held]),
            it("g1", "game", "high", "02", &[]),
            it("g2", "game", "high", "03", &[]),
            it("f1", "app", "high", "04", &[after]),
            it("ph", "app", "high", "05", &[after, two]),
            it("v1", "app", "high", "06", &[after, ("tags", "validate")]),
            it("lo", "app", "low", "07", &[after, three]),
        ];
        let out = mix(base_of(m), items, &AGE).unwrap();
        assert_eq!(slugs(&out), ["ph", "v1", "g1", "g2", "hp", "f1", "lo"]);
    }

    #[test]
    fn a_queued_item_ages_one_tier_a_step_never_past_high() {
        let low = |ready: &str| obj(&[("state", "queued"), ("priority", "low"), ("ready", ready)]);
        let age = |mins: i64| Age {
            step: 120,
            now: 1_796_000_000 + mins * 60,
        };
        let ready = clock::utc_z(1_796_000_000);
        let p0 = tier(&low(&ready), &age(0)).unwrap();
        assert_eq!(tier(&low(&ready), &age(120)).unwrap(), p0 - 1.0);
        assert_eq!(tier(&low(&ready), &age(100_000)).unwrap(), 1.0);
        assert_eq!(
            tier(&low(""), &age(100_000)).unwrap(),
            p0,
            "no ready, no aging"
        );
        let off = Age {
            step: 0,
            now: 1_796_000_000 + 100_000 * 60,
        };
        assert_eq!(
            tier(&low(&ready), &off).unwrap(),
            p0,
            "step 0 turns aging off"
        );
        assert!(tier(&Value::obj(vec![("priority", Value::Null)]), &AGE).is_err());
    }

    #[test]
    fn a_row_ranks_its_item_but_a_red_and_a_low_cleanup_keep_theirs() {
        let rp = json::parse(r#"{"b:1":"urgent","b:2":"low"}"#).unwrap();
        let mut a = obj(&[("row", "b:1"), ("priority", "low")]);
        row_prio(&mut a, &rp).unwrap();
        assert_eq!(a.at("priority").text(), "urgent");
        let mut red = obj(&[("row", "b:1"), ("priority", "low"), ("tags", "red")]);
        row_prio(&mut red, &rp).unwrap();
        assert_eq!(red.at("priority").text(), "low");
        let mut clean = obj(&[("row", "b:2"), ("priority", "low"), ("tags", "cleanup")]);
        row_prio(&mut clean, &rp).unwrap();
        assert_eq!(clean.at("priority").text(), "high");
        let mut none = obj(&[("priority", "low")]);
        row_prio(&mut none, &rp).unwrap();
        assert_eq!(none.at("priority").text(), "low");
        let mut unanswered = obj(&[("row", "b:9"), ("priority", "low")]);
        row_prio(&mut unanswered, &rp).unwrap();
        assert_eq!(unanswered.at("priority").text(), "low");
    }

    #[test]
    fn class_of_takes_the_first_tag_then_from_project_type() {
        let cs = json::parse(
            r#"[{"name":"fix","tags":["red","bug"]},{"name":"clean","tags":["cleanup"],"projects":["home"]},{"name":"rest","default":true}]"#,
        )
        .unwrap();
        let ix = class_index(&cs).unwrap();
        assert_eq!(
            class_of(&obj(&[("tags", "cleanup bug")]), &ix).unwrap(),
            "fix"
        );
        assert_eq!(
            class_of(&obj(&[("project", "home")]), &ix).unwrap(),
            "clean"
        );
        assert_eq!(class_of(&obj(&[("project", "x")]), &ix).unwrap(), "rest");
    }

    #[test]
    fn the_mix_takes_the_class_under_its_share_and_a_short_one_first() {
        let m = json::parse(
            r#"{"classes":[{"name":"a","tags":["a"],"share":1},{"name":"b","tags":["b"],"share":1,"min_live":1}],"done":{"a":0,"b":5},"live":{}}"#,
        )
        .unwrap();
        let it = |slug: &str, tag: &str, q: &str| {
            obj(&[
                ("slug", slug),
                ("state", "queued"),
                ("priority", "high"),
                ("tags", tag),
                ("queued", q),
            ])
        };
        let items = vec![
            it("a1", "a", "1"),
            it("a2", "a", "2"),
            it("b1", "b", "3"),
            it("b2", "b", "4"),
        ];
        let out = mix(base_of(m), items, &AGE).unwrap();
        assert_eq!(
            slugs(&out),
            ["b1", "a1", "a2", "b2"],
            "b is short of min_live, then a is under its share"
        );
        assert_eq!(*out[0].at("short"), Value::Bool(true));
    }

    /// A mix base from one JSON object: the class config with its `done` and `live` counts.
    fn base_of(cfg: Value) -> Base {
        let counts = |k: &str| match cfg.at(k) {
            Value::Obj(kv) => kv.iter().map(|(c, n)| (c.clone(), n.f())).collect(),
            _ => Counts::new(),
        };
        let (done, live) = (counts("done"), counts("live"));
        Base { cfg, done, live }
    }

    #[test]
    fn a_lead_is_capped_at_lag_places() {
        let m = json::parse(
            r#"{"classes":[{"name":"a","tags":["a"],"share":1},{"name":"b","tags":["b"],"share":1}],"done":{"a":100,"b":0}}"#,
        )
        .unwrap();
        let it = |slug: &str, tag: &str, q: &str| {
            obj(&[
                ("slug", slug),
                ("state", "queued"),
                ("priority", "high"),
                ("tags", tag),
                ("queued", q),
            ])
        };
        let mut items: Vec<Value> = (10..22)
            .map(|i| it(&format!("b{i}"), "b", &i.to_string()))
            .collect();
        items.push(it("a1", "a", "30"));
        // a's lead of 100 is capped at LAG_PLACES / share sum = 10, so b's tenth start ties them and
        // a wins the tie on config order; uncapped, a1 would come last.
        let out = mix(base_of(m), items, &AGE).unwrap();
        assert_eq!(slugs(&out)[9..12], ["b19", "a1", "b20"]);

        // A class with only held items starts nothing, so it sets no floor for the others.
        let m = json::parse(
            r#"{"classes":[{"name":"a","tags":["a"],"share":1},{"name":"b","tags":["b"],"share":1},{"name":"c","tags":["c"],"share":1}],"done":{"a":100,"b":50,"c":0}}"#,
        )
        .unwrap();
        let mut held = it("c1", "c", "1");
        held.put("hold", Value::Str("after x".into()));
        let items = vec![held, it("a1", "a", "2"), it("b1", "b", "3")];
        let out = mix(base_of(m), items, &AGE).unwrap();
        assert_eq!(slugs(&out), ["c1", "b1", "a1"]);
    }

    #[test]
    fn the_count_line_shape_is_class_windows() {
        assert!(count_line("{}"));
        assert!(count_line(r#"{"a":1,"b c":20}"#));
        assert!(!count_line(r#"{"a":1.5}"#));
        assert!(!count_line(r#"{"":1}"#));
        assert!(!count_line("{"));
    }

    /// The port of human_ask mirrors the jq def fleet-dispatch still reads; this fails when the
    /// def changes, so both change together.
    #[test]
    fn the_ported_jq_defs_are_unchanged() {
        let ask = include_str!("../../../../lib/human-ask.sh");
        assert!(ask
            .contains(r#"def requested: ((" " + (.tags // "") + " ") | test(" #?requested "));"#));
        assert!(ask.contains(r#"def human_ask: requested and (.asker // "") != "agent";"#));
    }

    #[test]
    fn a_phase_task_is_a_chain_successor() {
        let it = obj(&[
            ("after", "x"),
            ("priority", "high"),
            ("task", "Phase 3 of the plan /a/b.md: do it"),
        ]);
        assert!(chain_high(&it).unwrap());
        let it = obj(&[("after", "x"), ("priority", "low"), ("plan", "p")]);
        assert!(!chain_high(&it).unwrap());
    }

    const MIX: &str = r#"{"classes":[{"name":"a","tags":["a"],"share":1,"default":true}]}"#;

    #[test]
    fn a_listing_of_the_queue_alone_still_reads_the_mix_from_the_queues_window() {
        let s = fleet_base::test_util::Scratch::new("order-mix-base");
        let started = format!("slug: r\nstarted: {}\n---\n", clock::utc_z(clock::now()));
        fleet_base::test_util::write(&s.0.join("running/1-r.md"), &started);
        let dir = s.0.display().to_string();
        let base = mix_base(&dir, MIX, "", &["queued"], &[]).unwrap();
        assert_eq!(base.and_then(|b| b.live.get("a").copied()), Some(1.0));
    }

    #[test]
    fn a_day_still_being_written_is_not_cached() {
        let s = fleet_base::test_util::Scratch::new("order-window-files");
        let day = s.0.join("done/2026-12-01");
        fleet_base::test_util::write(&day.join("1-a.md"), "slug: a\n---\n");
        let wrote = fs::metadata(&day).unwrap().mtime();
        let (dir, cache) = (s.0.display().to_string(), s.0.join("cache"));
        let cached = |wall: i64| {
            let w = window_files(&dir, "2026-12-01", cache.to_str(), MIX, wall).unwrap();
            assert_eq!(w.files.len(), 1, "read either way");
            w.keep.len()
        };
        assert_eq!(cached(wrote), 0);
        assert_eq!(cached(wrote + 10), 1);
    }
}
