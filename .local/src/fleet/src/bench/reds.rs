//! The reds math: each red fix's outcome and due time and each cleanup merge's (reds_json), the
//! KPI lines (counts) and the reds table (cmd_reds). native/reds makes the reads: the queue
//! items, the live reds, the holds, the parsed and routed titles, the watches.
//! A value jq could not have read the same way (a title or tags that are not text, a time that is
//! not a string) fails the call, as it failed the jq.

use super::vals::{self, s};
use super::R;
use crate::board_keys::{key_watch, WATCH_KEY_ERE};
use fleet_base::ere::Ere;
use fleet_base::json::put_key as put;
use fleet_base::json::{self, head, Value};
use std::cmp::Ordering;

/// What reds_json gathered beside the queue items, and its settings.
pub struct Facts {
    /// The keys of what is red now: a red's title starts with one.
    pub live: Vec<String>,
    /// Each watch's last trip, by name.
    pub watches: Value,
    /// The cleanup holds, each with the merges it holds.
    pub holds: Value,
    /// Each red title's area and name (`notes row parse`).
    pub parsed: Value,
    /// Each red title routed elsewhere, with the outcome that names.
    pub alerted: Value,
    /// Each quarantined watch, with when its quarantine was taken.
    pub quarantined: Value,
    /// Each merged PR (`owner/repo#N`, lowercase, under its canonical slug) with its merge epoch,
    /// from the PR ledger.
    pub merged_at: Value,
    /// ci_moved's map: lowercase old repo slug -> the slug its repo moved to (items::canon).
    pub moved: Value,
    /// Each open or started agent-board row: its id and its text lowercased, which opens with its key.
    pub rowed: Vec<(String, String)>,
    /// What the last triage pass read red; None when no pass finished lately (`seen`).
    pub seen: Option<Seen>,
    /// How long a watch stays tripped before triage files it (TRIAGE_WATCH_AFTER).
    pub patience: f64,
    pub now: f64,
    /// How long a merged cleanup holds before it reads held.
    pub hold_s: f64,
    /// Merged fixes it takes before a fix in hand gets a due time.
    pub samples: f64,
}

/// TRIAGE_REDS_FILE: when the pass finished, and each key it read red with its row's priority.
pub struct Seen {
    pub at: f64,
    pub keys: Vec<(String, String)>,
}

/// TRIAGE_REDS_FILE's `key TAB priority` lines, written at `at`.
pub fn seen(text: &str, at: f64) -> Seen {
    let keys = text
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(k, pri)| (k.to_string(), pri.to_string()))
        .collect();
    Seen { at, keys }
}

/// jq's `ep` (fleet-bench's JQ_LIB): null and "" are no time, a string its epoch or none, and
/// anything else fails as jq's `sub` does.
pub fn ep(v: &Value) -> R<Option<f64>> {
    Ok(vals::ep(v)?.map(|t| t as f64))
}

/// `.key` where jq could index: an object's value, null's null; anything else fails.
pub(super) fn key<'a>(v: &'a Value, k: &str) -> R<&'a Value> {
    match v {
        Value::Obj(_) | Value::Null => Ok(v.at(k)),
        other => Err(format!("cannot index {} with {k}", other.to_json())),
    }
}

/// `$obj[$k]` for a string key: null in null, the key's value in an object; anything else fails.
fn lookup<'a>(obj: &'a Value, k: &Value) -> R<&'a Value> {
    match (obj, k) {
        (Value::Null, _) => Ok(&Value::Null),
        (Value::Obj(_), Value::Str(s)) => Ok(obj.at(s)),
        _ => Err(format!(
            "cannot index {} with {}",
            obj.to_json(),
            k.to_json()
        )),
    }
}

/// `.[]` of an array; anything else fails.
pub(crate) fn each(v: &Value) -> R<&[Value]> {
    match v {
        Value::Arr(a) => Ok(a),
        other => Err(format!("cannot iterate over {}", other.to_json())),
    }
}

/// `.k // ""` as text: null and false read as "", a string as itself; anything else fails.
fn text_or_empty<'a>(item: &'a Value, k: &str) -> R<&'a str> {
    match key(item, k)? {
        Value::Null | Value::Bool(false) => Ok(""),
        Value::Str(s) => Ok(s),
        other => Err(format!("{k} {} is not text", other.to_json())),
    }
}

/// JQ_LIB's `tagged($t)`: the item's space-separated tags hold `t`.
pub(crate) fn tagged(item: &Value, t: &str) -> R<bool> {
    Ok(format!(" {} ", text_or_empty(item, "tags")?).contains(&format!(" {t} ")))
}

/// red_cleanup_items' cut (plan P148): the items tagged red or cleanup, in their order.
pub fn red_cleanup(items: Vec<Value>) -> R<Vec<Value>> {
    let mut out = Vec::new();
    for i in items {
        if tagged(&i, "red")? || tagged(&i, "cleanup")? {
            out.push(i);
        }
    }
    Ok(out)
}

/// `.title // .task // ""`, which must be text.
fn title(item: &Value) -> R<&str> {
    let t = [item.at("title"), item.at("task")]
        .into_iter()
        .find(|v| v.truthy())
        .unwrap_or(&Value::Null);
    match t {
        Value::Null => Ok(""),
        Value::Str(s) => Ok(s),
        other => Err(format!("title {} is not text", other.to_json())),
    }
}

/// The board row the item works as, its id alone (ar-5133): its row:, else the row it was
/// promoted from, past its last `:`; null when that is empty.
fn rowid(item: &Value) -> R<Value> {
    let row = text_or_empty(item, "row")?;
    let r = if !row.is_empty() {
        row
    } else {
        text_or_empty(item, "from")?
            .strip_prefix("board:")
            .unwrap_or("")
    };
    let id = r.rsplit(':').next().unwrap_or("");
    Ok(if id.is_empty() {
        Value::Null
    } else {
        Value::Str(id.into())
    })
}

/// The first `cause:<word>` tag, or null.
fn cause(tags: &str) -> Value {
    let s = format!(" {tags} ");
    let mut from = 0;
    while let Some(i) = s[from..].find(" cause:") {
        let at = from + i + " cause:".len();
        let word = s[at..].split(' ').next().unwrap_or("");
        if !word.is_empty() {
            return Value::Str(word.into());
        }
        from += i + 1;
    }
    Value::Null
}

/// How long after a fix its alert may be queued again and still be that fix settling: a rule keeps
/// firing for up to 1h after its cause clears (`keep_firing_for`). measured: in the 7 days to
/// 2026-12-31 the 7 such alert requeues came 0.5 to 0.8 h after the fix, the next alert one 19 h.
const ALERT_SETTLE_S: f64 = 3600.0;

/// What a red's title says is red, the same on every trip: an alert with its host or workload (and
/// its kind, when alertmanager-fleet's key holds one), a log error with its signature, else `label` (a
/// watch, runner or unit by name). Never the `cause:` tag, which a watch gets anew on each trip
/// (ar-13085). A hand-worded alert title (`<name> <id>: why`) names the same instance as its key.
fn instance(title: &str, label: &str) -> String {
    if let Some(rest) = title.strip_prefix("check(alert): ") {
        let w: Vec<&str> = rest.split_whitespace().take(4).collect();
        let words = if w.get(3) == Some(&"firing") { 3 } else { 2 };
        let key = w[..words.min(w.len())].join(" ");
        return format!("alert {}", key.trim_end_matches(':'));
    }
    match title.strip_prefix("fix(logs): ") {
        Some(rest) => format!("logs {}", rest.split(':').next().unwrap_or(rest)),
        None => label.to_string(),
    }
}

/// `{slug, ...}`: each key's value in the item, null when it has none.
fn pick(item: &Value, keys: &[&str]) -> Vec<(String, Value)> {
    keys.iter()
        .map(|k| (k.to_string(), item.at(k).clone()))
        .collect()
}

/// What a merged cleanup did: its red went red again (a hold's merge), recovered (a hold fix
/// names it), is holding (merged less than the hold ago) or held.
fn cleanup_row(item: &Value, went: &[&Value], held: &[&str], f: &Facts) -> R<Value> {
    let slug = item.at("slug");
    let outcome = if went.contains(&slug) {
        "went red"
    } else if held
        .iter()
        .any(|t| t.contains(&format!(" {} (", slug.text())))
    {
        "recovered"
    } else if f.now - ep(item.at("finished"))?.unwrap_or(0.0) < f.hold_s {
        "holding"
    } else {
        "held"
    };
    let mut kv = pick(item, &["slug"]);
    kv.push(("row".into(), rowid(item)?));
    kv.push(("project".into(), item.or("project", &s("")).clone()));
    kv.push((
        "red".into(),
        s(&format!("cleanup {}", head(title(item)?, 60))),
    ));
    kv.push(("cause".into(), Value::Null));
    kv.extend(pick(item, &["state", "queued", "finished", "pr", "merged"]));
    kv.push(("fix_min".into(), Value::Null));
    kv.push(("cleanup".into(), Value::Bool(true)));
    kv.push(("outcome".into(), s(outcome)));
    Ok(Value::Obj(kv))
}

/// `(x // 0) > fin` in jq's order of values.
fn after(x: &Value, fin: f64) -> bool {
    let zero = Value::Num(0.0);
    let x = if x.truthy() { x } else { &zero };
    json::cmp(x, &Value::Num(fin)) == Ordering::Greater
}

/// When an item's fix merged: the latest merge epoch the PR ledger holds for the PRs in its `pr`,
/// when it holds every one of them, else when the item finished. An item closes after its merge, by
/// as much as a shepherd close or a wind-down lags, and a quarantine or trip in that gap is after
/// the merge, not before it (ar-10644: ar-4554 merged 07:23Z, its quarantine was taken 07:28Z, the
/// item closed 08:33Z, and the finish time read the owner's quarantine as earlier than the fix). A
/// PR the ledger lacks may be the later one, so a partly known list keeps the finish; a PR recorded
/// under the slug of a moved repo is read under the one the ledger keeps (items::canon, ar-9451).
fn merge_epoch(item: &Value, fin: Option<f64>, f: &Facts) -> Option<f64> {
    let keys = super::items::prkeys(item);
    let known: Vec<f64> = keys
        .iter()
        .filter_map(|k| f.merged_at.at(&super::items::canon(k, &f.moved)).as_f64())
        .collect();
    if known.is_empty() || known.len() != keys.len() {
        return fin;
    }
    known.into_iter().reduce(f64::max)
}

/// A merged fix's outcome: fixed while nothing it was queued for is red; else its route's word
/// when its title is routed; owned when its watch's live quarantine took its covers after the
/// merge; came back when its watch tripped after the merge; else still red. `fin` is the merge
/// epoch (merge_epoch).
fn merged_outcome(flat: &str, parsed: &Value, red: bool, fin: Option<f64>, f: &Facts) -> R<Value> {
    if !red {
        return Ok(s("fixed"));
    }
    let routed = lookup(&f.alerted, &s(flat))?;
    if *routed != Value::Null {
        return Ok(routed.clone());
    }
    let (area, name) = (key(parsed, "area")?, key(parsed, "name")?);
    if let (true, Some(fin)) = (*area == s("watch"), fin) {
        if after(lookup(&f.quarantined, name)?, fin) {
            return Ok(s("owned"));
        }
        if after(lookup(&f.watches, name)?, fin) {
            return Ok(s("came back"));
        }
    }
    Ok(s("still red"))
}

/// A red fix's outcome: queued, fixing, the merged outcome, cancelled, needs merge, cleared or no fix.
/// A `repeat` run (its merge an earlier run's) reads as a run with no PR.
fn outcome(
    item: &Value,
    flat: &str,
    parsed: &Value,
    red: bool,
    fin: Option<f64>,
    repeat: bool,
    f: &Facts,
) -> R<Value> {
    let is = |k: &str, v: &str| *item.at(k) == s(v);
    Ok(s(if is("state", "queued") {
        "queued"
    } else if !is("state", "done") {
        "fixing"
    } else if !repeat && *item.at("merged") != Value::Null {
        return merged_outcome(flat, parsed, red, fin, f);
    } else if is("status", "cancelled") {
        "cancelled"
    } else if !repeat && *item.at("pr") != Value::Null {
        "needs merge"
    } else if is("status", "ok") {
        "cleared"
    } else {
        "no fix"
    }))
}

/// One red fix's row, without its due time.
fn red_row(item: &Value, repeat: bool, f: &Facts) -> R<Value> {
    let t = title(item)?;
    let flat = t.replace('\n', " ");
    let parsed = lookup(&f.parsed, &s(&flat))?;
    let parsed = if parsed.truthy() {
        parsed
    } else {
        &Value::Obj(Vec::new())
    };
    let cause = cause(text_or_empty(item, "tags")?);
    let red = live_key(t, f).is_some();
    let fin = ep(item.at("finished"))?;
    let name = key(parsed, "name")?;
    let label = if name.truthy() {
        format!("{} {}", key(parsed, "area")?.text(), name.text())
    } else {
        head(t, 60).to_string()
    };
    let fix_min = match (!repeat && *item.at("merged") != Value::Null, fin) {
        (true, Some(fin)) => match ep(item.at("queued"))? {
            Some(q) => Value::Num(((fin - q) / 60.0).floor()),
            None => Value::Null,
        },
        _ => Value::Null,
    };
    let mut kv = pick(item, &["slug"]);
    kv.push(("row".into(), rowid(item)?));
    kv.push(("project".into(), item.or("project", &s("")).clone()));
    kv.push(("red".into(), s(&label)));
    kv.push(("instance".into(), s(&instance(&flat, &label))));
    kv.push(("cause".into(), cause));
    kv.extend(pick(
        item,
        &["state", "session", "queued", "finished", "pr", "merged"],
    ));
    kv.push(("fix_min".into(), fix_min));
    kv.push((
        "outcome".into(),
        outcome(
            item,
            &flat,
            parsed,
            red,
            merge_epoch(item, fin, f),
            repeat,
            f,
        )?,
    ));
    Ok(Value::Obj(kv))
}

/// Whether `item` re-records a merge an earlier-queued run of its slug already holds (agent-land
/// on a PR already merged), so it is not a second fix (ar-9156).
fn repeat_merge(item: &Value, reds: &[&Value]) -> R<bool> {
    let merged = item.at("merged");
    if *merged == Value::Null {
        return Ok(false);
    }
    let q = ep0(item, "queued")?;
    for o in reds {
        if o.at("slug") == item.at("slug") && o.at("merged") == merged && ep0(o, "queued")? < q {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The fix minutes 9 in 10 of the merged fixes took (nearest rank); none with fewer than
/// `samples` of them.
fn p90(reds: &[Value], samples: f64) -> Option<f64> {
    let mut m: Vec<f64> = reds
        .iter()
        .filter_map(|r| r.at("fix_min").as_f64())
        .collect();
    if (m.len() as f64) < samples {
        return None;
    }
    m.sort_by(f64::total_cmp);
    agent_core::percentile(&m, 90).copied()
}

/// `(.k | ep) // 0`: an epoch, 0 for no time.
fn ep0(row: &Value, k: &str) -> R<f64> {
    Ok(ep(row.at(k))?.unwrap_or(0.0))
}

/// A fixed red queued again after the fix finished came back, whether or not it is red at this
/// moment (#4907), unless the fix was only settling (`settling`): that one lagged.
fn came_back(reds: &mut [Value]) -> R<()> {
    let mut again = Vec::with_capacity(reds.len());
    for i in reds.iter() {
        let later = later(i, reds)?;
        again.push(if *i.at("outcome") != s("fixed") || later.is_empty() {
            None
        } else if settling(i, &later, reds)? {
            Some("lagged")
        } else {
            Some("came back")
        });
    }
    for (r, word) in reds.iter_mut().zip(again) {
        if let (Some(word), Value::Obj(kv)) = (word, r) {
            if let Some((_, o)) = kv.iter_mut().find(|(k, _)| k == "outcome") {
                *o = s(word);
            }
        }
    }
    Ok(())
}

/// Whether alert fix `i` was only settling when it was queued again: every `later` item was queued
/// within ALERT_SETTLE_S of it and closed with no fix of its own.
fn settling(i: &Value, later: &[usize], reds: &[Value]) -> R<bool> {
    let settled = ep0(i, "finished")? + ALERT_SETTLE_S;
    let mut all = i.at("instance").text().starts_with("alert ");
    for j in later.iter().map(|n| &reds[*n]) {
        let empty = [s("cleared"), s("cancelled")].contains(j.at("outcome"));
        all = all && empty && ep0(j, "queued")? <= settled;
    }
    Ok(all)
}

/// Who owns each miss (a still red or came back row), so reds_unfixed leaves it out (ar-9159):
/// the slug of a later item queued for the same red after it finished (while its red is live, one
/// on the same live key that is in hand or merged: a cancelled or empty one leaves it red); else,
/// while its red is live, `row:<id>` of the open or started board row keyed on it (triage
/// re-queues fix items from that row); else what triage does with it (triage_owner); null when
/// nothing does, or for a row that is no miss.
fn owners(reds: &mut [Value], titles: &[&str], f: &Facts) -> R<()> {
    let mut who = Vec::with_capacity(reds.len());
    for (n, i) in reds.iter().enumerate() {
        let o = i.at("outcome");
        let miss = *o == s("still red") || *o == s("came back");
        who.push(if miss {
            owner(n, reds, titles, f)?
        } else {
            Value::Null
        });
    }
    for (r, w) in reds.iter_mut().zip(who) {
        if let Value::Obj(kv) = r {
            kv.push(("owner".into(), w));
        }
    }
    Ok(())
}

/// The live key a red fix's title opens with, if its red is live.
fn live_key<'a>(t: &str, f: &'a Facts) -> Option<&'a String> {
    f.live.iter().find(|k| t.starts_with(k.as_str()))
}

/// The indexes of the items queued for the same red (`instance`) after a finished red fix `i` finished.
fn later(i: &Value, reds: &[Value]) -> R<Vec<usize>> {
    let fin = ep0(i, "finished")?;
    let mut out = Vec::new();
    if fin > 0.0 {
        for (n, j) in reds.iter().enumerate() {
            if j.at("instance") == i.at("instance") && ep0(j, "queued")? > fin {
                out.push(n);
            }
        }
    }
    Ok(out)
}

/// A red fix that can own a miss: one in hand (queued, fixing, a PR to merge) or merged, whose
/// own outcome then carries the red.
fn carries(j: &Value) -> bool {
    let o = j.at("outcome");
    *j.at("merged") != Value::Null || [s("queued"), s("fixing"), s("needs merge")].contains(o)
}

/// Miss `n`'s owner (see owners).
fn owner(n: usize, reds: &[Value], titles: &[&str], f: &Facts) -> R<Value> {
    let key = live_key(titles[n], f);
    for j in later(&reds[n], reds)? {
        if key.is_none_or(|k| carries(&reds[j]) && titles[j].starts_with(k.as_str())) {
            return Ok(reds[j].at("slug").clone());
        }
    }
    let Some(key) = key else {
        return Ok(Value::Null);
    };
    let k = key.to_lowercase();
    match f.rowed.iter().find(|(_, text)| text.starts_with(&k)) {
        Some((id, _)) => Ok(s(&format!("row:{id}"))),
        None => triage_owner(&reds[n], key, f),
    }
}

/// Who holds a live miss no item and no row owns: `triage` while a pass is still due to file it
/// (ar-11103: three new reds in three hours each read unowned minutes after they tripped);
/// `watch` for a watch or alert below #high, which the intake gate keeps off the board (ar-10988), so
/// triage sends no line for it and its watch or alert is its record (ar-12242). Null, so it counts, when no pass finished lately, and when one that
/// finished after the fix read the red and it still has no row, or left it out: a watch already past
/// its patience (quarantined, stale or off) or a hold, whose row triage drops once a fix landed.
fn triage_owner(miss: &Value, red: &str, f: &Facts) -> R<Value> {
    let Some(seen) = &f.seen else {
        return Ok(Value::Null);
    };
    let watch = key_watch(&Ere::new(WATCH_KEY_ERE), red);
    let row = seen.keys.iter().find(|(k, _)| k == red);
    let alarm = watch.is_some() || red.starts_with("check(alert): ");
    if alarm && row.is_some_and(|(_, pri)| pri != "#high") {
        return Ok(s("watch"));
    }
    let due = match (row, watch) {
        (Some(_), _) => true,
        (None, Some(w)) => f.watches.at(&w).as_f64().unwrap_or(0.0) + f.patience <= seen.at,
        (None, None) => red.starts_with("fix(hold): "),
    };
    Ok(if due && ep0(miss, "finished")? <= seen.at {
        Value::Null
    } else {
        s("triage")
    })
}

/// `id TAB key` lines (native/reds/gather.rs's board read, the key off each row's cause) as Facts' rowed, the key lowercased, as a key is
/// matched; a line with no tab is skipped.
pub fn rowed(lines: &[String]) -> Vec<(String, String)> {
    lines
        .iter()
        .filter_map(|l| l.split_once('\t'))
        .map(|(id, text)| (id.to_string(), text.to_lowercase()))
        .collect()
}

/// reds_json's rows: each red fix's (with its due time: a fix in hand is due once it has taken
/// as long as 9 in 10 of the window's merged fixes did, counted from when it was queued), then
/// each merged cleanup's.
pub fn rows(items: &Value, f: &Facts) -> R<Vec<Value>> {
    let items = each(items)?;
    let (mut reds, mut cleanups, mut held) = (Vec::new(), Vec::new(), Vec::new());
    let mut titles = Vec::new();
    for it in items {
        if tagged(it, "red")? {
            let t = title(it)?;
            if t.starts_with("fix(hold): ") {
                held.push(t);
            }
            titles.push(t);
            reds.push(it);
        } else if tagged(it, "cleanup")? && it.or("merged", &s("")) != &s("") {
            cleanups.push(it);
        }
    }
    let mut went = Vec::new();
    for h in each(&f.holds)? {
        for m in each(key(h, "merges")?)? {
            went.push(key(m, "slug")?);
        }
    }
    let cleanups = cleanups
        .into_iter()
        .map(|it| cleanup_row(it, &went, &held, f))
        .collect::<R<Vec<_>>>()?;
    let mut reds = reds
        .iter()
        .map(|it| red_row(it, repeat_merge(it, &reds)?, f))
        .collect::<R<Vec<_>>>()?;
    came_back(&mut reds)?;
    let p90 = p90(&reds, f.samples);
    owners(&mut reds, &titles, f)?;
    let mut out = Vec::with_capacity(reds.len() + cleanups.len());
    for mut r in reds {
        let in_hand = [s("queued"), s("fixing")].contains(r.at("outcome"));
        let due = match p90.filter(|_| in_hand) {
            Some(p) => ep(r.at("queued"))?.map_or(Value::Null, |q| Value::Num(q + p * 60.0)),
            None => Value::Null,
        };
        if let Value::Obj(kv) = &mut r {
            kv.push(("due".into(), due));
        }
        out.push(r);
    }
    out.extend(cleanups);
    Ok(out)
}

/// The reds KPI lines over `rows`: merged fixes whose red is back or never went and that
/// nothing owns (owners), finished since `fix` (`?` when `partial`, a hold or the board unread),
/// and the median minutes from queued to merged, `-` when no fix merged.
pub fn counts(rows: &[Value], fix: f64, partial: bool) -> R<String> {
    let unfixed = if partial {
        "?".to_string()
    } else {
        let mut n = 0;
        for r in rows {
            let o = key(r, "outcome")?;
            if (*o == s("still red") || *o == s("came back"))
                && !r.at("owner").truthy()
                && ep(r.at("finished"))?.unwrap_or(fix) >= fix
            {
                n += 1;
            }
        }
        n.to_string()
    };
    let mut m = Vec::new();
    for r in rows {
        let v = key(r, "fix_min")?;
        if v.truthy() {
            m.push(v);
        }
    }
    m.sort_by(|a, b| json::cmp(a, b));
    let p50 = m
        .get(m.len().saturating_sub(1) / 2)
        .map_or("-".to_string(), |v| v.text());
    Ok(format!("reds_unfixed={unfixed}\nred_fix_min_p50={p50}\n"))
}

/// `N outcome, ...` for a set of rows, by outcome in jq's order.
fn words(rows: &[&Value]) -> String {
    let mut by: Vec<&Value> = rows.iter().map(|r| r.at("outcome")).collect();
    by.sort_by(|a, b| json::cmp(a, b));
    let mut out: Vec<(usize, &Value)> = Vec::new();
    for o in by {
        match out.last_mut() {
            Some((n, last)) if *last == o => *n += 1,
            _ => out.push((1, o)),
        }
    }
    let parts: Vec<String> = out
        .iter()
        .map(|(n, o)| format!("{n} {}", o.text()))
        .collect();
    parts.join(", ")
}

/// The reds, an alert by its name on any host as triage's family is, queued again after `backs` or more of their items closed ok (no cancelled, no-fix or
/// unmerged-PR close), each with its item count, most items first: `red n`.
fn loops(fixes: &[&Value], backs: f64) -> R<Vec<String>> {
    let mut by: Vec<&Value> = fixes.to_vec();
    by.sort_by(|a, b| json::cmp(a.at("red"), b.at("red")));
    let mut out: Vec<(usize, String)> = Vec::new();
    for g in by.chunk_by(|a, b| a.at("red") == b.at("red")) {
        let mut closes = 0;
        for r in g {
            let e = ep0(r, "finished")?;
            let closed_ok = *r.at("state") == s("done")
                && !["cancelled", "no fix", "needs merge"]
                    .iter()
                    .any(|o| *r.at("outcome") == s(o))
                && e > 0.0;
            if closed_ok {
                for q in g {
                    if ep0(q, "queued")? > e {
                        closes += 1;
                        break;
                    }
                }
            }
        }
        if closes as f64 >= backs {
            out.push((g.len(), g[0].at("red").text()));
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    Ok(out
        .into_iter()
        .map(|(n, red)| format!("{red} {n}"))
        .collect())
}

/// cmd_reds' text over `rows`: a count of red fixes in `days` by outcome, the reds looping past
/// `backs` closes, the cleanup merges by outcome, then a row a line.
pub fn table(rows: &[Value], days: &str, backs: f64) -> R<String> {
    let (c, f): (Vec<&Value>, Vec<&Value>) = rows.iter().partition(|r| r.at("cleanup").truthy());
    let mut out = String::new();
    let plural = |n: usize, one: &str, many: &str| if n == 1 { one } else { many }.to_string();
    if !f.is_empty() {
        let fix = plural(f.len(), "fix", "fixes");
        out += &format!("{} red {fix} in {days}d: {}\n", f.len(), words(&f));
    }
    let looping = loops(&f, backs)?;
    if !looping.is_empty() {
        let b = Value::Num(backs).to_json();
        let l = looping.join(", ");
        out += &format!("looping (queued again after {b} or more closes): {l}\n");
    }
    if !c.is_empty() {
        let merge = plural(c.len(), "merge", "merges");
        out += &format!("{} cleanup {merge} in {days}d: {}\n", c.len(), words(&c));
    }
    out += "\n| item | red | outcome | queued | fix min | PR |\n|---|---|---|---|---|---|\n";
    for r in rows {
        let queued = match key(r, "queued")? {
            Value::Null | Value::Bool(false) => "-",
            Value::Str(q) => head(q, 16),
            other => return Err(format!("queued {} is not text", other.to_json())),
        };
        let or_dash = |k: &str| r.or(k, &s("-")).text();
        out += &format!(
            "| {} | {} | {} | {queued} | {} | {} |\n",
            r.at("slug").text(),
            r.at("red").text(),
            r.at("outcome").text(),
            or_dash("fix_min"),
            or_dash("pr")
        );
    }
    Ok(out)
}

/// The text of each red item's title, a newline read as a space, unique and in jq's order: the
/// lines `notes row parse` and triage_line read (red_titles, routed_titles). An empty title is
/// left out: it parses as no row and no route reads it, and as the one line a shell `$(...)`
/// would drop it, so its parse would answer short.
pub fn titles(items: &Value) -> R<Vec<String>> {
    let mut out = Vec::new();
    for it in each(items)? {
        if tagged(it, "red")? {
            let t = title(it)?.replace('\n', " ");
            if !t.is_empty() {
                out.push(t);
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// `{<title>: {area, name}}` for each of `titles` whose `notes row parse` line (`parse`, one a
/// title, in step) reads as `type(area): <name> ...` with a name word. A parse that answers short
/// fails, as does a line with no text field.
pub fn parsed(titles: &[String], parse: &str) -> R<Value> {
    let body = parse.strip_suffix('\n').unwrap_or(parse);
    let lines: Vec<&str> = if body.is_empty() {
        Vec::new()
    } else {
        body.split('\n').collect()
    };
    if lines.len() != titles.len() {
        return Err(format!(
            "notes row parse answered {} lines for {} titles",
            lines.len(),
            titles.len()
        ));
    }
    let mut kv = Vec::new();
    for (t, l) in titles.iter().zip(lines) {
        let f: Vec<&str> = l.split('\t').collect();
        if f.get(3) != Some(&"1") {
            continue;
        }
        let rest = f
            .get(2)
            .ok_or_else(|| format!("notes row parse line {l:?} has no text"))?;
        let name = rest.split([' ', ',', ';']).next().unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let area = f.get(1).map_or(Value::Null, |a| s(a));
        kv.push((
            t.clone(),
            Value::Obj(vec![("area".into(), area), ("name".into(), s(name))]),
        ));
    }
    Ok(Value::Obj(kv))
}

/// `{<title>: <outcome>}` from routed_titles' `<route> TAB <title>` lines: a row routed to alert
/// reads "alert route" (its owner item files the human's part and fixes the rest) and one routed
/// to owned:<row> reads "owned" (that row owns the red), so no merge alone clears either. Any
/// other route is no outcome.
pub fn routed(lines: &[String]) -> Value {
    pairs(lines, |route| match route {
        "alert" => Some(s("alert route")),
        r if r.strip_prefix("owned:").is_some_and(|o| !o.is_empty()) => Some(s("owned")),
        _ => None,
    })
}

/// `{<watch>: <taken epoch>}` from quarantined_watches' `<epoch> TAB <watch>` lines: each watch
/// a live quarantine holds, with when its covers were taken.
pub fn quarantined(lines: &[String]) -> Value {
    pairs(lines, |at| {
        (!at.is_empty() && at.bytes().all(|b| b.is_ascii_digit()))
            .then(|| at.parse().ok().map(Value::Num))
            .flatten()
    })
}

/// `{<owner/repo#N>: <merge epoch>}` from the PR ledger's lines (pr-ci.jsonl), each key under its
/// canonical slug (items::canon with `moved`): each PR with a numeric `merged_epoch`; a line that is
/// not an object with those is left out, a repeated PR keeps its last.
pub fn merged_at(ledger: &str, moved: &Value) -> Value {
    let mut by: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    for l in ledger.lines() {
        let Some(row) = json::parse(l) else { continue };
        let (Some(repo), Some(n), Some(t)) = (
            row.at("repo").as_str(),
            row.at("number").as_f64(),
            row.at("merged_epoch").as_f64(),
        ) else {
            continue;
        };
        by.insert(
            super::items::canon(&format!("{repo}#{n}"), moved),
            t.floor(),
        );
    }
    let mut kv: Vec<(String, Value)> = by.into_iter().map(|(k, t)| (k, Value::Num(t))).collect();
    kv.sort_by(|a, b| a.0.cmp(&b.0));
    Value::Obj(kv)
}

/// An object from `<value> TAB <key>` lines, each value read by `read` (a line it reads as none
/// is left out); a repeated key keeps its first place and its last value, as jq's `add` does.
fn pairs(lines: &[String], read: impl Fn(&str) -> Option<Value>) -> Value {
    let mut kv: Vec<(String, Value)> = Vec::new();
    for l in lines {
        let Some((v, k)) = l.split_once('\t') else {
            continue;
        };
        let Some(v) = read(v) else { continue };
        put(&mut kv, k, v);
    }
    Value::Obj(kv)
}

/// jq's `tonumber? // 0` on a `.since` file's text: a decimal number, else 0 (Sentinel writes
/// `date +%s`).
fn since_number(t: &str) -> Value {
    let plain = !t.is_empty()
        && t.bytes()
            .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b));
    Value::Num(
        plain
            .then(|| t.parse::<f64>().ok().filter(|x| x.is_finite()))
            .flatten()
            .unwrap_or(0.0),
    )
}

/// `{<watch>: <epoch>}`: when each watch in Sentinel's state dir last tripped, from its
/// `<watch>.since` (0 when it cannot be read or is no number). A dir that cannot be listed has
/// none, as the glob found none; a name starting with a dot is not one, as the glob skipped it.
pub fn watch_trips(dir: &std::path::Path) -> Value {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Value::Obj(Vec::new());
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.starts_with('.') && n.ends_with(".since"))
        .collect();
    names.sort();
    let mut kv = Vec::new();
    for n in names {
        let p = dir.join(&n);
        if !p.exists() {
            continue;
        }
        // as `$(cat f)` read it: NULs dropped, trailing newlines cut
        let text = std::fs::read(&p)
            .map(|b| String::from_utf8_lossy(&b).replace('\0', ""))
            .unwrap_or_default();
        let w = n.strip_suffix(".since").unwrap_or(&n).to_string();
        kv.push((w, since_number(text.trim_end_matches('\n'))));
    }
    Value::Obj(kv)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    fn facts(live: &[&str], parsed: &str) -> Facts {
        Facts {
            live: live.iter().map(|s| s.to_string()).collect(),
            watches: v(r#"{"w1":2000000000}"#),
            holds: v(r#"[{"merges":[{"slug":"c-went"}]}]"#),
            parsed: v(parsed),
            alerted: v(r#"{"routed red":"alert route"}"#),
            quarantined: v("{}"),
            merged_at: v("{}"),
            moved: v("{}"),
            rowed: vec![],
            seen: None,
            patience: 1800.0,
            now: 1_796_741_527.0,
            hold_s: 86_400.0,
            samples: 2.0,
        }
    }

    #[test]
    fn ep_cuts_a_fraction_and_reads_null_and_empty_as_no_time() {
        assert_eq!(
            ep(&v(r#""2026-12-08T14:52:07.5Z""#)),
            Ok(Some(1_796_741_527.0))
        );
        assert_eq!(ep(&v("null")), Ok(None));
        assert_eq!(ep(&v(r#""""#)), Ok(None));
        assert_eq!(ep(&v(r#""soon""#)), Ok(None));
        assert!(ep(&v("5")).is_err());
    }

    #[test]
    fn rowid_and_cause_read_the_last_segment_and_the_first_cause() {
        assert_eq!(rowid(&v(r#"{"row":"agent-runtime:ar-1"}"#)), Ok(s("ar-1")));
        assert_eq!(rowid(&v(r#"{"from":"board:x:ar-2"}"#)), Ok(s("ar-2")));
        assert_eq!(rowid(&v(r#"{"from":"chat"}"#)), Ok(Value::Null));
        assert_eq!(rowid(&v(r#"{"row":"x:"}"#)), Ok(Value::Null));
        assert!(rowid(&v(r#"{"row":5}"#)).is_err());
        assert_eq!(cause("red cause: cause:ci #x"), s("ci"));
        assert_eq!(cause("red"), Value::Null);
    }

    #[test]
    fn a_red_reads_fixed_still_red_routed_or_came_back_and_a_fix_in_hand_gets_a_due_time() {
        let items = v(r#"[
          {"slug":"a","tags":"red cause:ci","title":"gone red","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"},
          {"slug":"b","tags":"red","title":"live red","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T10:30:00Z"},
          {"slug":"c","tags":"red","title":"routed red","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T12:00:00Z"},
          {"slug":"d","tags":"red","title":"watch trip","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T10:10:00Z"},
          {"slug":"e","tags":"red","title":"new","state":"queued","queued":"2026-12-08T13:00:00Z"},
          {"slug":"f","tags":"red","title":"old","state":"done","status":"cancelled"},
          {"slug":"g","tags":"x"}]"#);
        let f = facts(
            &["live", "routed", "watch"],
            r#"{"watch trip":{"area":"watch","name":"w1"}}"#,
        );
        let got: Vec<String> = rows(&items, &f)
            .unwrap()
            .iter()
            .map(Value::to_json)
            .collect();
        let outcome = |i: usize| v(&got[i]).at("outcome").text();
        assert_eq!(
            (0..6).map(outcome).collect::<Vec<_>>(),
            [
                "fixed",
                "still red",
                "alert route",
                "came back",
                "queued",
                "cancelled"
            ]
        );
        assert_eq!(
            got[0],
            r#"{"slug":"a","row":null,"project":"","red":"gone red","instance":"gone red","cause":"ci","state":"done","session":null,"queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z","pr":null,"merged":"m","fix_min":60,"outcome":"fixed","owner":null,"due":null}"#
        );
        assert_eq!(v(&got[3]).at("red"), &s("watch w1"));
        // fix minutes 10, 30, 60, 120: the 90th percentile by nearest rank is 120
        assert_eq!(
            v(&got[4]).at("due").as_f64(),
            Some(1_796_734_800.0 + 7200.0)
        );
        assert_eq!(got.len(), 6);
    }

    // ar-10644: ar-4554 merged 07:23Z, its watch was quarantined 07:28Z, and the item closed 08:33Z.
    // The close time read the quarantine as taken before the fix, so the owner's red counted as
    // unfixed; the merge time reads it as taken after.
    #[test]
    fn a_quarantine_taken_after_the_merge_owns_the_red_though_the_item_closed_after_it() {
        let items = v(r#"[
          {"slug":"a","tags":"red","title":"watch q","state":"done","pr":"o/r#5","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"}]"#);
        let outcome = |f: &Facts| rows(&items, f).unwrap()[0].at("outcome").text();
        let mut f = facts(&["watch"], r#"{"watch q":{"area":"watch","name":"w2"}}"#);
        // taken 10:30Z, between the merge (10:20Z) and the close (11:00Z)
        f.quarantined = v(r#"{"w2":1796725800}"#);
        assert_eq!(
            outcome(&f),
            "still red",
            "no merge time: the close stands in"
        );
        f.merged_at = v(r#"{"o/r#5":1796725200}"#);
        assert_eq!(outcome(&f), "owned");
        // a merge after the quarantine was taken still counts (ar-9156), the close time or not
        f.merged_at = v(r#"{"o/r#5":1796726400}"#);
        assert_eq!(outcome(&f), "still red");
        // the later of several PRs is the merge; one the ledger lacks may be the later, so the close stands
        f.merged_at = v(r#"{"o/r#5":1796725200,"o/r#6":1796726400}"#);
        let items2 = v(r#"[
          {"slug":"a","tags":"red","title":"watch q","state":"done","pr":"o/r#5 o/r#6 o/r#7","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"}]"#);
        assert_eq!(
            rows(&items2, &f).unwrap()[0].at("outcome").text(),
            "still red"
        );
        let items3 = v(r#"[
          {"slug":"a","tags":"red","title":"watch q","state":"done","pr":"O/R#5 old/r#6","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"}]"#);
        f.merged_at = v(r#"{"o/r#5":1796725200,"o/r#6":1796725200}"#);
        f.moved = v(r#"{"old/r":"o/r"}"#);
        assert_eq!(
            rows(&items3, &f).unwrap()[0].at("outcome").text(),
            "owned",
            "both PRs known through the moved slug"
        );
    }

    #[test]
    fn merged_at_reads_each_ledger_pr_with_a_merge_epoch() {
        let ledger = "{\"repo\":\"o/r\",\"number\":1,\"merged_epoch\":100}
not json
\
            {\"repo\":\"o/r\",\"number\":2}
{\"repo\":\"o/r\",\"number\":1,\"merged_epoch\":300.5}
";
        let moved = v(r#"{"old/r":"o/r"}"#);
        assert_eq!(merged_at(ledger, &v("{}")).to_json(), r#"{"o/r#1":300}"#);
        // a PR under a moved repo's old slug is keyed under the new one, whatever its case
        let old = "{\"repo\":\"Old/R\",\"number\":4,\"merged_epoch\":7}\n";
        assert_eq!(merged_at(old, &moved).to_json(), r#"{"o/r#4":7}"#);
    }

    #[test]
    fn a_cleanup_reads_went_red_recovered_holding_or_held() {
        let items = v(r#"[
          {"slug":"c-went","tags":"cleanup","title":"t","merged":"m","finished":"2026-12-08T14:00:00Z"},
          {"slug":"c-rec","tags":"cleanup","title":"t","merged":"m","finished":"2020-01-01T00:00:00Z"},
          {"slug":"c-hold","tags":"cleanup","title":"t","merged":"m","finished":"2026-12-08T14:00:00Z"},
          {"slug":"c-old","tags":"cleanup","title":"t","merged":"m","finished":"2020-01-01T00:00:00Z"},
          {"slug":"c-open","tags":"cleanup","title":"t","merged":""},
          {"slug":"h","tags":"red","title":"fix(hold): x c-rec (y)","state":"queued"}]"#);
        let got = rows(&items, &facts(&[], "{}")).unwrap();
        let outcomes: Vec<String> = got.iter().map(|r| r.at("outcome").text()).collect();
        assert_eq!(
            outcomes,
            ["queued", "went red", "recovered", "holding", "held"]
        );
        assert_eq!(got[1].at("red"), &s("cleanup t"));
        assert_eq!(got[1].at("cleanup"), &Value::Bool(true));
    }

    #[test]
    fn a_title_or_time_jq_could_not_read_fails_the_rows() {
        let f = facts(&[], "{}");
        assert!(rows(&v(r#"[{"tags":"red","title":5}]"#), &f).is_err());
        assert!(rows(&v(r#"[{"tags":"red","title":"t","finished":1}]"#), &f).is_err());
        assert!(rows(&v(r#"[{"tags":7}]"#), &f).is_err());
        assert!(rows(&v("{}"), &f).is_err());
    }

    #[test]
    fn a_fixed_red_queued_again_reads_came_back() {
        let items = v(r#"[
          {"slug":"a","tags":"red","title":"same","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"},
          {"slug":"b","tags":"red","title":"same","state":"queued","queued":"2026-12-08T12:00:00Z"},
          {"slug":"c","tags":"red","title":"other","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"}]"#);
        let got = rows(&items, &facts(&[], "{}")).unwrap();
        let outcomes: Vec<String> = got.iter().map(|r| r.at("outcome").text()).collect();
        assert_eq!(outcomes, ["came back", "queued", "fixed"]);
    }

    // ar-13085: matched by alertname, a frigate fix read came back when jellyfin fired; matched by
    // cause:, which a watch gets anew each trip, a watch that did return read fixed
    #[test]
    fn a_red_comes_back_by_its_instance_never_its_label_or_cause() {
        let parsed = r#"{"check(alert): Mem frigate firing since 2026-12-08":{"area":"alert","name":"Mem"},
          "check(alert): Mem jellyfin firing since 2026-12-08":{"area":"alert","name":"Mem"},
          "check(watch): prs tripped since 2026-12-08":{"area":"watch","name":"prs"},
          "check(watch): prs errored since 2026-12-09":{"area":"watch","name":"prs"},
          "fix(logs): run error aa11: x":{"area":"logs","name":"run"},
          "fix(logs): run error bb22: y":{"area":"logs","name":"run"}}"#;
        let fix = |slug: &str, title: &str, cause: &str, h: u32| {
            format!(
                r#"{{"slug":"{slug}","tags":"red cause:{cause}","title":"{title}","state":"done","merged":"{slug}","queued":"2026-12-08T{h:02}:00:00Z","finished":"2026-12-08T{h:02}:30:00Z"}}"#
            )
        };
        let items = v(&format!(
            "[{}]",
            [
                fix(
                    "a1",
                    "check(alert): Mem frigate firing since 2026-12-08",
                    "c1",
                    1
                ),
                fix(
                    "a2",
                    "check(alert): Mem jellyfin firing since 2026-12-08",
                    "c2",
                    5
                ),
                fix("w1", "check(watch): prs tripped since 2026-12-08", "c3", 1),
                fix("w2", "check(watch): prs errored since 2026-12-09", "c4", 5),
                fix("l1", "fix(logs): run error aa11: x", "c5", 1),
                fix("l2", "fix(logs): run error bb22: y", "c6", 5),
            ]
            .join(",")
        ));
        let got = rows(&items, &facts(&[], parsed)).unwrap();
        let outcomes: Vec<String> = got.iter().map(|r| r.at("outcome").text()).collect();
        assert_eq!(
            outcomes,
            ["fixed", "fixed", "came back", "fixed", "fixed", "fixed"]
        );
        assert_eq!(got[0].at("red"), got[1].at("red"));
        assert_eq!(got[0].at("instance"), &s("alert Mem frigate"));
    }

    // the last three are titles the queue held: two worded by hand, and one whose key has no subject
    #[test]
    fn an_alerts_instance_is_its_name_subject_and_kind_however_its_title_goes_on() {
        for (title, want) in [
            ("Mem frigate firing since 2026-12-30", "Mem frigate"),
            ("Down ns/web Deployment firing", "Down ns/web Deployment"),
            (
                "CronFailed analysis: preempted by league-61",
                "CronFailed analysis",
            ),
            (
                "Mismatch trader-web still fires after",
                "Mismatch trader-web",
            ),
            ("CiJobQueued - firing, tripped since x", "CiJobQueued -"),
        ] {
            let got = instance(&format!("check(alert): {title}"), "alert label");
            assert_eq!(got, format!("alert {want}"));
        }
    }

    #[test]
    fn an_alert_queued_again_while_its_fix_settles_lagged() {
        let outcome = |title: &str, queued: &str, rest: &str| {
            let items = v(&format!(
                r#"[{{"slug":"a","tags":"red","title":"{title}","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"}},
                {{"slug":"b","tags":"red","title":"{title}","queued":"{queued}",{rest}}}]"#
            ));
            let got = rows(&items, &facts(&[], "{}")).unwrap();
            got[0].at("outcome").text()
        };
        let alert = "check(alert): Mem frigate firing since 2026-12-08";
        let cleared = r#""state":"done","status":"ok""#;
        assert_eq!(outcome(alert, "2026-12-08T11:40:00Z", cleared), "lagged");
        let dropped = r#""state":"done","status":"cancelled""#;
        assert_eq!(outcome(alert, "2026-12-08T11:40:00Z", dropped), "lagged");
        // NEGATIVE CONTROLS: past the hour, one still in hand, one that took a fix of its own, and a
        // watch, whose probe reads the fix at once
        for (title, at, rest) in [
            (alert, "2026-12-08T12:40:00Z", cleared),
            (alert, "2026-12-08T11:40:00Z", r#""state":"running""#),
            (
                alert,
                "2026-12-08T11:40:00Z",
                r#""state":"done","merged":"m2""#,
            ),
            (
                "check(watch): w tripped since x",
                "2026-12-08T11:40:00Z",
                cleared,
            ),
        ] {
            assert_eq!(outcome(title, at, rest), "came back", "{title} {at} {rest}");
        }
    }

    // a live miss is owned only by a later item on its own live key still in hand or merged: a
    // cancelled re-queue or one for another instance under the same label leaves it counted
    #[test]
    fn a_live_miss_is_owned_by_a_later_item_on_its_key_in_hand_not_a_cancelled_or_other_one() {
        let x = r#"{"area":"alert","name":"X"}"#;
        let f = facts(
            &["check(alert): X inst-a"],
            &format!(
                r#"{{"check(alert): X inst-a - firing":{x},"check(alert): X inst-b - firing":{x}}}"#
            ),
        );
        let fix = |slug: &str, inst: &str, rest: &str| {
            format!(
                r#"{{"slug":"{slug}","tags":"red","title":"check(alert): X {inst} - firing",{rest}}}"#
            )
        };
        let mut items = vec![
            fix(
                "a",
                "inst-a",
                r#""state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z""#,
            ),
            fix(
                "b",
                "inst-b",
                r#""state":"queued","queued":"2026-12-08T12:00:00Z""#,
            ),
            fix(
                "c",
                "inst-a",
                r#""state":"done","status":"cancelled","queued":"2026-12-08T12:00:00Z","finished":"2026-12-08T12:10:00Z""#,
            ),
        ];
        let read = |items: &[String]| rows(&v(&format!("[{}]", items.join(","))), &f).unwrap();
        let got = read(&items);
        assert_eq!(got[0].at("outcome"), &s("still red"));
        assert_eq!(got[0].at("owner"), &Value::Null);
        assert!(counts(&got, 0.0, false)
            .unwrap()
            .starts_with("reds_unfixed=1\n"));
        items.push(fix(
            "d",
            "inst-a",
            r#""state":"fixing","queued":"2026-12-08T13:00:00Z""#,
        ));
        let got = read(&items);
        assert_eq!(got[0].at("owner"), &s("d"));
        assert!(counts(&got, 0.0, false)
            .unwrap()
            .starts_with("reds_unfixed=0\n"));
    }

    // ar-11103 (2026-12-23): fleet-homes-ready, runtime-churn and NodeLoadHigh each tripped 11 to 25
    // minutes before an hourly probe, inside triage's patience, and held chain-reds_unfixed at TRIP.
    #[test]
    fn a_live_miss_counts_once_a_triage_pass_after_its_fix_read_it_and_gave_it_no_row() {
        const W: &str = "check(watch): w1 tripped since";
        let mut f = facts(
            &[W],
            &format!(r#"{{"{W} 2026-12-08":{{"area":"watch","name":"w1"}}}}"#),
        );
        let items = v(&format!(
            r#"[{{"slug":"a","tags":"red","title":"{W} 2026-12-08","state":"done","merged":"m","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"}}]"#
        ));
        let fin = ep(&v(r#""2026-12-08T11:00:00Z""#)).unwrap().unwrap();
        let read = |f: &Facts| {
            let got = rows(&items, f).unwrap();
            assert_eq!(got[0].at("outcome"), &s("came back"));
            let n = counts(&got, 0.0, false).unwrap();
            let owner = got[0].at("owner").clone();
            assert_eq!(n.starts_with("reds_unfixed=0\n"), owner.truthy(), "{n}");
            owner
        };
        // no pass finished lately (triage stopped): nothing is about to file it
        assert_eq!(read(&f), Value::Null);
        // the last pass left it out: inside its patience the next one files it, past it none does
        f.seen = Some(seen(
            "check(watch): w2 tripped since\t#high\n",
            fin + 3600.0,
        ));
        f.watches = Value::Obj(vec![("w1".into(), Value::Num(fin + 1801.0))]);
        assert_eq!(read(&f), s("triage"));
        f.watches = Value::Obj(vec![("w1".into(), Value::Num(fin + 1800.0))]);
        assert_eq!(read(&f), Value::Null);
        // the last pass read it before the fix finished
        f.seen = Some(seen(&format!("{W}\t#high\n"), fin - 60.0));
        assert_eq!(read(&f), s("triage"));
        // a pass after the fix read it and it has no row
        f.seen = Some(seen(&format!("{W}\t#high\n"), fin + 60.0));
        assert_eq!(read(&f), Value::Null);
        // below high an alarm's watch is its record, never a row
        f.seen = Some(seen(&format!("{W}\t#normal\n"), fin + 60.0));
        assert_eq!(read(&f), s("watch"));
        // triage drops the row of a ci hold whose fix landed, so a pass that left it out is no wait;
        // an alert it left out is new, and the next pass files it
        for (red, after, owner) in [
            ("fix(hold): ci-x", 60.0, Value::Null),
            ("fix(hold): ci-x", -60.0, s("triage")),
            ("check(alert): Down h1", 60.0, s("triage")),
        ] {
            f.seen = Some(seen("", fin + after));
            let miss = v(r#"{"finished":"2026-12-08T11:00:00Z"}"#);
            assert_eq!(triage_owner(&miss, red, &f).unwrap(), owner, "{red}");
        }
    }

    // ar-9156's read (2026-12-11): 46 misses, 42 with a later item for the same red and the
    // other 4 live with an open board row keyed on their red; nothing is left for a fix-red item.
    #[test]
    fn ar_9156s_misses_each_have_an_owner_so_reds_unfixed_reads_clear() {
        let fx = v(include_str!("testdata/ar9156_reds.json"));
        let mut f = facts(
            &[
                "check(alert): CiSmallJobQueuedTooLong - firing",
                "check(watch): chain-dup_pairs tripped since",
                "check(watch): release-links tripped since",
                "check(watch): store-sync-fresh tripped since",
            ],
            "{}",
        );
        f.parsed = fx.at("parsed").clone();
        f.alerted = v("{}");
        f.watches = v(r#"{"chain-dup_pairs":1796947200,"store-sync-fresh":1796817600}"#);
        f.rowed = rowed(&[
            "ar-8293\tcheck(alert): CiSmallJobQueuedTooLong - firing #size/s".into(),
            "ar-6519\tcheck(watch): chain-dup_pairs tripped since 2026-12-11".into(),
            "ar-3439\tcheck(watch): store-sync-fresh tripped since 2026-12-09".into(),
            "ar-5591\tcheck(watch): release-links tripped since 2026-12-06".into(),
            "ar-9156\tcheck(watch): chain-reds_unfixed tripped since 2026-12-11".into(),
            "no tab here".into(),
        ]);
        let got = rows(fx.at("items"), &f).unwrap();
        let miss = |r: &&Value| [s("still red"), s("came back")].contains(r.at("outcome"));
        let misses: Vec<&Value> = got.iter().filter(miss).collect();
        // of the 46 matched by label, 5 were another instance and 1 an alert still settling (ar-13085)
        assert_eq!(misses.len(), 40);
        assert!(misses.iter().all(|r| r.at("owner").truthy()), "{misses:?}");
        let mut by_row: Vec<String> = misses
            .iter()
            .map(|r| r.at("owner").text())
            .filter(|o| o.starts_with("row:"))
            .collect();
        by_row.sort();
        assert_eq!(
            by_row,
            ["row:ar-3439", "row:ar-5591", "row:ar-6519", "row:ar-8293"]
        );
        assert!(got
            .iter()
            .filter(|r| !miss(r))
            .all(|r| *r.at("owner") == Value::Null));
        assert!(counts(&got, 0.0, false)
            .unwrap()
            .starts_with("reds_unfixed=0\n"));
        // NEGATIVE CONTROL: with no board row keyed on them, the 4 live misses have no owner
        f.rowed = vec![];
        let got = rows(fx.at("items"), &f).unwrap();
        assert!(counts(&got, 0.0, false)
            .unwrap()
            .starts_with("reds_unfixed=4\n"));
    }

    #[test]
    fn a_later_run_re_recording_its_slugs_merge_is_not_a_second_fix() {
        let items = v(r#"[
          {"slug":"a","tags":"red","title":"same","state":"done","merged":"m1","pr":"o/r#1","queued":"2026-12-08T10:00:00Z","finished":"2026-12-08T11:00:00Z"},
          {"slug":"a","tags":"red","title":"same","state":"done","status":"ok","merged":"m1","pr":"o/r#1","queued":"2026-12-08T12:00:00Z","finished":"2026-12-08T13:00:00Z"},
          {"slug":"b","tags":"red","title":"same","state":"done","merged":"m1","pr":"o/r#1","queued":"2026-12-08T14:00:00Z","finished":"2026-12-08T15:00:00Z"}]"#);
        let got = rows(&items, &facts(&[], "{}")).unwrap();
        let outcomes: Vec<String> = got.iter().map(|r| r.at("outcome").text()).collect();
        assert_eq!(outcomes, ["came back", "cleared", "fixed"]);
        let mins: Vec<Value> = got.iter().map(|r| r.at("fix_min").clone()).collect();
        assert_eq!(mins, [Value::Num(60.0), Value::Null, Value::Num(60.0)]);
    }

    #[test]
    fn the_table_names_a_red_queued_again_after_backs_closes() {
        let row = |slug: &str, red: &str, outcome: &str, q: &str, f: &str| {
            v(&format!(
                r#"{{"slug":"{slug}","red":"{red}","state":"done","outcome":"{outcome}","queued":"2026-12-08T{q}:00:00Z","finished":"2026-12-08T{f}:00:00Z"}}"#
            ))
        };
        let rows = [
            row("a1", "loop", "fixed", "01", "02"),
            row("a2", "loop", "came back", "03", "04"),
            row("a3", "loop", "fixed", "05", "06"),
            row("b1", "twice", "fixed", "01", "02"),
            row("b2", "twice", "cancelled", "03", "04"),
            row("b3", "twice", "fixed", "05", "06"),
        ];
        let t = table(&rows, "7", 2.0).unwrap();
        assert!(
            t.contains("\nlooping (queued again after 2 or more closes): loop 3\n"),
            "{t}"
        );
        assert!(!table(&rows, "7", 3.0).unwrap().contains("looping"));
    }

    #[test]
    fn counts_and_table_read_the_rows() {
        let rows = [
            v(
                r#"{"slug":"a","red":"r a","outcome":"still red","finished":"2026-12-08T11:00:00Z","fix_min":60,"queued":"2026-12-08T10:00:00.123Z","pr":"o/r#1"}"#,
            ),
            v(r#"{"slug":"b","red":"r b","outcome":"fixed","fix_min":10}"#),
            v(r#"{"slug":"c","red":"cleanup c","outcome":"held","cleanup":true}"#),
        ];
        assert_eq!(
            counts(&rows, 0.0, false).unwrap(),
            "reds_unfixed=1\nred_fix_min_p50=10\n"
        );
        assert_eq!(
            counts(&rows, 2e9, true).unwrap(),
            "reds_unfixed=?\nred_fix_min_p50=10\n"
        );
        assert_eq!(
            counts(&[], 0.0, false).unwrap(),
            "reds_unfixed=0\nred_fix_min_p50=-\n"
        );
        assert_eq!(
            table(&rows, "7", 2.0).unwrap(),
            "2 red fixes in 7d: 1 fixed, 1 still red\n1 cleanup merge in 7d: 1 held\n\n\
             | item | red | outcome | queued | fix min | PR |\n|---|---|---|---|---|---|\n\
             | a | r a | still red | 2026-12-08T10:00 | 60 | o/r#1 |\n\
             | b | r b | fixed | - | 10 | - |\n\
             | c | cleanup c | held | - | - | - |\n"
        );
    }

    #[test]
    fn only_a_still_red_or_came_back_fix_unowned_and_finished_since_the_cut_is_unfixed() {
        let rows = [
            v(r#"{"slug":"a","outcome":"owned","finished":"2026-12-08T11:00:00Z"}"#),
            v(r#"{"slug":"b","outcome":"alert route","finished":"2026-12-08T11:00:00Z"}"#),
            v(r#"{"slug":"c","outcome":"still red","finished":"2026-12-08T11:00:00Z"}"#),
            v(
                r#"{"slug":"d","outcome":"came back","finished":"2026-12-08T11:00:00Z","owner":"row:ar-1"}"#,
            ),
            v(r#"{"slug":"e","outcome":"came back","finished":"2026-12-08T11:00:00Z"}"#),
        ];
        let n = |fix: f64| counts(&rows, fix, false).unwrap();
        let fin = ep(&v(r#""2026-12-08T11:00:00Z""#)).unwrap().unwrap();
        assert!(
            n(0.0).starts_with("reds_unfixed=2\n"),
            "owned, routed and row-owned fixes are left out"
        );
        assert!(
            n(fin).starts_with("reds_unfixed=2\n"),
            "finished at the cut still counts"
        );
        assert!(
            n(fin + 1.0).starts_with("reds_unfixed=0\n"),
            "a cut after every finish counts none"
        );
    }

    #[test]
    fn titles_are_the_red_ones_flattened_unique_and_sorted_and_join_their_parse_lines() {
        let items = v(r#"[
          {"tags":"red","title":"fix(watch): w1 down\nagain"},
          {"tags":"red","task":"check(red): b is red"},
          {"tags":"red"},
          {"tags":"red","title":"fix(watch): w1 down\nagain"},
          {"tags":"cleanup","title":"not red"}
        ]"#);
        let ts = titles(&items).unwrap();
        assert_eq!(ts, ["check(red): b is red", "fix(watch): w1 down again"]);
        assert!(titles(&v(r#"[{"tags":"red","title":5}]"#)).is_err());
        let p = parsed(
            &ts,
            "check\tred\tb is red\t1\nfix\twatch\tw1, down again\t1\n",
        )
        .unwrap();
        assert_eq!(
            p.to_json(),
            r#"{"check(red): b is red":{"area":"red","name":"b"},"fix(watch): w1 down again":{"area":"watch","name":"w1"}}"#
        );
        let none = parsed(&ts, "x\t\t\t0\nfix\twatch\t ,lead\t1").unwrap();
        assert_eq!(
            none.to_json(),
            "{}",
            "not a row, and a text with no name word"
        );
        assert!(parsed(&ts, "a\tb\tc\t1\n").is_err(), "short");
        assert!(
            parsed(&ts, "a\tb\tc\t1\nx\ty\n").is_ok(),
            "a line not parsed needs no text"
        );
        assert!(parsed(&[], "\n").unwrap().to_json() == "{}");
    }

    #[test]
    fn routes_and_quarantines_read_their_value_key_lines() {
        let l = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            routed(&l(&[
                "alert\tt1",
                "owned:ar-1\tt2",
                "owned:\tt3",
                "agent\tt4",
                "bare"
            ]))
            .to_json(),
            r#"{"t1":"alert route","t2":"owned"}"#
        );
        assert_eq!(
            quarantined(&l(&["100\tw1", "x\tw2", "200\tw1", "300\tw\t3"])).to_json(),
            r#"{"w1":200,"w\t3":300}"#
        );
    }

    #[test]
    fn watch_trips_read_each_since_file_as_jq_tonumber_did() {
        let d = fleet_base::test_util::Scratch::new("reds-watch-trips");
        for (n, body) in [
            ("a.since", "1796741527\n"),
            ("b.since", "soon"),
            ("c.since", ""),
            (".h.since", "5"),
            ("d.state", "TRIP"),
            ("e.since", "12 "),
        ] {
            fleet_base::test_util::write(&d.0.join(n), body);
        }
        std::fs::create_dir(d.0.join("f.since")).unwrap();
        assert_eq!(
            watch_trips(&d.0).to_json(),
            r#"{"a":1796741527,"b":0,"c":0,"e":0,"f":0}"#
        );
        assert_eq!(watch_trips(&d.0.join("none")).to_json(), "{}");
        assert_eq!(since_number("+5").to_json(), "5");
        assert_eq!(since_number("nan").to_json(), "0");
    }
}
