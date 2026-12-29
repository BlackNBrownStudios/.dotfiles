//! What the last pass held (headroom.sh's `headroom_now` reads both): the runnable items its
//! PASS_HELD record counts by gate id and cause, and the count `pick_item` would start.
//!
//! Why a pass started nothing: the one line `pick_items` leaves in PICK_WHY when every queue item
//! waits (queue.sh's held_pass_why and held_waits, plan P127). A cause line is
//! `<kind>\t<cause>\t<project>`, one a held item.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! pass-held --file PASS_HELD             the runnable items' JSON lines -> `[{kind, cause, n}]`, what the pass held each for (headroom.sh)
//! claude-only-items --cache LANE_CACHE --ttl S --short-pass 0|1  items' JSON lines -> those claude alone may run (queue.sh claude_only_of)
//! lane-cached SLUG                       the verdict LANE_CACHE keeps today for the item no source could take, or nothing (queue.sh lane_cached)
//! lane-cache SLUG 0|1 < verdict          cache the verdict of an item no source could take for the rest of the day, 1 marking one claude alone could try (queue.sh start_item_prep)
//! could-start --slots N --runnable N     pass-held's answer -> the count pick_item would start (headroom.sh)

use super::op::{int, line, lines, Ops};
use crate::call::{emit, need, Call};
use crate::clock;
use crate::json::{self, Value};
use crate::sha256;

/// `pass-held`: the last record of each runnable item in PASS_HELD (`<slug>\t<gate id>[\t<cause>]`
/// lines, `rec`), counted by gate id and cause as `[{kind, cause, n}]` in jq's order of
/// `[kind, cause]`. An item since started or gone is not in `items`, so its record is not
/// counted; a record with no cause, or an empty one, is counted under its gate id.
pub fn pass_held(rec: &str, items: &[Value]) -> Value {
    let runnable: Vec<&str> = items.iter().filter_map(|i| i.at("slug").as_str()).collect();
    let mut last: Vec<(&str, &str, &str)> = Vec::new();
    for line in rec.split('\n') {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 2 || !runnable.contains(&f[0]) {
            continue;
        }
        let cause = f.get(2).copied().filter(|c| !c.is_empty()).unwrap_or(f[1]);
        match last.iter_mut().find(|r| r.0 == f[0]) {
            Some(r) => *r = (f[0], f[1], cause),
            None => last.push((f[0], f[1], cause)),
        }
    }
    let key =
        |r: &(&str, &str, &str)| Value::Arr(vec![Value::Str(r.1.into()), Value::Str(r.2.into())]);
    Value::Arr(
        json::group_by(last, key)
            .into_iter()
            .map(|g| {
                Value::obj(vec![
                    ("kind", Value::Str(g[0].1.into())),
                    ("cause", Value::Str(g[0].2.into())),
                    ("n", json::count(g.len())),
                ])
            })
            .collect(),
    )
}

/// One LANE_CACHE line of `day`: its slug and verdict.
fn lane_line<'a>(l: &'a str, day: &str) -> Option<(&'a str, Value)> {
    let (slug, verdict) = l.strip_prefix(day)?.strip_prefix('\t')?.split_once('\t')?;
    Some((slug, json::parse(verdict)?))
}

/// Whether a cached verdict still counts: a fallback's does for `ttl` seconds.
fn lane_fresh(v: &Value, now: f64, ttl: f64) -> bool {
    v.at("by").as_str() != Some("fallback") || now - v.at("cached_at").as_f64().unwrap_or(0.0) < ttl
}

/// The verdict LANE_CACHE holds for the item today, null for none that counts (lane_cached).
fn lane_cached(cache: &str, slug: &str, (day, now, ttl): (&str, f64, f64)) -> Value {
    let mine = |l| lane_line(l, day).filter(|(s, _)| *s == slug);
    let found = cache.lines().find_map(mine).map(|(_, v)| v);
    found
        .filter(|v| lane_fresh(v, now, ttl))
        .unwrap_or(Value::Null)
}

/// The first line of LANE_CACHE: `#key\t<hash>`, the config its verdicts were made under.
const KEY_LINE: &str = "#key\t";

/// What the verdicts depend on: a hash of the contents of lanes.yaml (MODEL_LANE_YAML) and harnesses.json
/// (DISPATCH_HARNESSES); a missing file hashes as empty. A new fit (codex:astra) is in one of them.
fn config_key() -> String {
    let home = crate::var("HOME");
    let path = |k: &str, rest: &str| match crate::var(k) {
        p if p.is_empty() => format!("{home}/{rest}"),
        p => p,
    };
    let files = [
        path("MODEL_LANE_YAML", ".claude/skills/model-lane/lanes.yaml"),
        path("DISPATCH_HARNESSES", ".config/agentctl/harnesses.json"),
    ];
    let each: String = files
        .iter()
        .map(|f| sha256::hex(&std::fs::read(f).unwrap_or_default()))
        .collect();
    sha256::hex(each.as_bytes())[..16].to_string()
}

/// The verdict lines `cache` holds under `key`: none when its `#key` line names another config, all
/// when it has no key line (written before there was one; lane-cache-sync stamps it).
fn lane_body<'a>(cache: &'a str, key: &str) -> &'a str {
    match cache.strip_prefix(KEY_LINE) {
        Some(rest) => match rest.split_once('\n') {
            Some((k, body)) if k == key => body,
            _ => "",
        },
        None => cache,
    }
}

/// `lane-cache`'s re-key: LANE_CACHE leads with `key`, its verdicts kept only when they were made under it.
fn lane_synced(cache: &str, key: &str) -> String {
    format!("{KEY_LINE}{key}\n{}", lane_body(cache, key))
}

/// `lane-cache`: LANE_CACHE re-keyed to the config in force (lane_synced), with today's verdicts of
/// other items and `slug`'s new one: a verdict that holds a `cached_at` keeps it, so a fallback's TTL
/// is not reset; `claude_only` marks one whose route had claude alone to try (route rc 2), which
/// claude_only_skip drops unrouted while no account has room. A line of another day goes.
fn lane_cached_put(
    cache: &str,
    key: &str,
    slug: &str,
    mut verdict: Value,
    (day, now, claude_only): (&str, i64, bool),
) -> String {
    if !verdict.at("cached_at").truthy() {
        verdict.put("cached_at", Value::Num(now as f64));
    }
    if claude_only {
        verdict.put("claude_only", Value::Bool(true));
    } else {
        verdict.remove("claude_only");
    }
    let synced = lane_synced(cache, key);
    let mut out: String = synced
        .lines()
        .filter(|l| l.starts_with(KEY_LINE) || lane_line(l, day).is_some_and(|(s, _)| s != slug))
        .map(|l| format!("{l}\n"))
        .collect();
    out.push_str(&format!("{day}\t{slug}\t{}\n", verdict.to_json()));
    out
}

fn lane_cache_op(c: &Call) -> Result<i32, String> {
    let path = crate::var("LANE_CACHE");
    if path.is_empty() {
        return Err("lane-cache: LANE_CACHE is not set".into());
    }
    let verdict = json::parse(&c.stdin_text()?).ok_or("lane-cache: the verdict is not JSON")?;
    let claude_only = match c.words[1].as_str() {
        "0" => false,
        "1" => true,
        w => return Err(format!("lane-cache: claude only is 0 or 1, not {w}")),
    };
    let now = clock::now();
    let cache = String::from_utf8_lossy(&std::fs::read(&path).unwrap_or_default()).into_owned();
    let put = lane_cached_put(
        &cache,
        &config_key(),
        &c.words[0],
        verdict,
        (&clock::local_day(now), now, claude_only),
    );
    let tmp = format!("{path}.tmp");
    std::path::Path::new(&path)
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&tmp, put))
        .and_then(|()| std::fs::rename(&tmp, &path))
        .map_err(|e| format!("lane-cache: {path}: {e}"))?;
    Ok(0)
}

/// lane_cached over this machine's LANE_CACHE, for today.
pub(crate) fn lanes() -> impl Fn(&str) -> Value {
    let cache = std::fs::read(crate::var("LANE_CACHE")).unwrap_or_default();
    let cache = lane_body(&String::from_utf8_lossy(&cache), &config_key()).to_string();
    let (now, ttl) = (
        crate::clock::now(),
        super::pace::num(&crate::var("LANE_FALLBACK_TTL")),
    );
    let day = crate::clock::local_day(now);
    move |slug| lane_cached(&cache, slug, (&day, now as f64, ttl))
}

/// `claude-only-items`: the items claude alone may run, by the verdicts LANE_CACHE (`cache`, lines of
/// `<day>\t<slug>\t<verdict>`) holds for `day`. A verdict marks one with `claude_only`, and a
/// fallback's counts for `ttl` seconds, as lane_cached reads one. An item pinned to another harness
/// is not one, nor a short item unless the class floor is open (`short_pass`), as its own start may
/// lift an account refused for its pace alone.
pub fn claude_only_items<'a>(
    items: &'a [Value],
    cache: &str,
    (day, now, ttl): (&str, f64, f64),
    short_pass: bool,
) -> Vec<&'a Value> {
    let only: Vec<&str> = cache
        .lines()
        .filter_map(|l| {
            let (slug, v) = lane_line(l, day)?;
            (*v.at("claude_only") == Value::Bool(true) && lane_fresh(&v, now, ttl)).then_some(slug)
        })
        .collect();
    items
        .iter()
        .filter(|i| {
            let agent = i.at("agent").as_str().unwrap_or("claude");
            let unpinned = matches!(agent, "claude" | "claude-cloud")
                || i.at("routed").as_str().unwrap_or("") == agent;
            let short = *i.at("short") == Value::Bool(true);
            let marked = i.at("slug").as_str().is_some_and(|s| only.contains(&s));
            unpinned && marked && (!short || short_pass)
        })
        .collect()
}

/// `could-start`: the room (`slots`) over the runnable items the last pass did not hold (`held`,
/// pass_held's answer; one that does not read holds none), never under 0.
pub fn could_start(slots: i64, runnable: i64, held: Option<&Value>) -> i64 {
    let held: f64 = held.map_or(0.0, |h| h.items().iter().map(|r| r.at("n").f()).sum());
    slots.min(runnable - held as i64).max(0)
}

/// The kinds whose wait names a cluster or this machine, not units or pace.
const PLACE_KINDS: [&str; 5] = ["cluster", "checkout", "harness", "slot", "oom"];

/// What a pass knows of its held items.
pub struct Held<'a> {
    /// Run units alone held every item.
    pub full: bool,
    /// Items a cluster or a machine held, each count.
    pub chit: i64,
    pub mhit: i64,
    /// The first held items, `<slug> (<why>), ` each, and `N more, ` past three.
    pub head: &'a str,
    /// The waits line the pass had so far.
    pub waits: &'a str,
}

fn rows(causes: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    causes.lines().filter(|l| !l.is_empty()).map(|l| {
        let mut f = l.split('\t');
        let kind = f.next().unwrap_or("");
        (kind, f.next().unwrap_or(""), f.next().unwrap_or(""))
    })
}

/// held_pass_why: `<lead>: <tally>; <head><waits>`. The lead names what held the pass, and the
/// projects of its own kind, so no reader takes a cluster for a full stop (ar-7280); the tally
/// counts each cause, most first, once there are two.
pub fn why(h: &Held, causes: &str) -> String {
    let mut lead = "machine pace".to_string();
    let mut lk = "";
    let has = |k: &str| rows(causes).any(|(kind, _, _)| kind == k);
    if h.full {
        lead = "run units".into();
    } else if h.chit + h.mhit == 0 {
        for (k, said, keyed) in [
            ("checkout", "no checkout here", true),
            ("harness", "harness login elsewhere", true),
            ("slot", "no free worktree slot", true),
            ("login", "tools lease elsewhere", false),
            ("scope", "workflow scope", false),
            ("oom", "oom-killed here", false),
        ] {
            if has(k) {
                lead = said.into();
                if keyed {
                    lk = k;
                }
            }
        }
    } else if h.chit >= h.mhit {
        lead = "cluster".into();
        lk = "cluster";
    }
    if !lk.is_empty() {
        let projs = first_three(
            rows(causes)
                .filter(|(k, _, p)| *k == lk && !p.is_empty())
                .map(|(_, _, p)| p),
            ", ",
            |n| format!(", {n} more"),
        );
        if !projs.is_empty() {
            lead = format!("{lead} for {projs}");
        }
    }
    let tally = tally(causes);
    let tail = format!("{}{}", h.head, waits(h.waits, causes));
    if tally.is_empty() {
        format!("{lead}: {tail}")
    } else {
        format!("{lead}: {tally}; {tail}")
    }
}

/// The distinct values of `it` in first-seen order: three joined by `sep`, then `more(n)` for the
/// n left.
fn first_three<'a>(
    it: impl Iterator<Item = &'a str>,
    sep: &str,
    more: impl Fn(usize) -> String,
) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for p in it {
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    let mut s = seen.iter().take(3).copied().collect::<Vec<_>>().join(sep);
    if seen.len() > 3 {
        s += &more(seen.len() - 3);
    }
    s
}

/// `N on <cause>[ in <p>/<p>/<p>[/N more]]`, most first (ties in first-seen order), when the
/// causes are two or more; a project of a units or machine wait is not one of its cause's.
fn tally(causes: &str) -> String {
    let mut order: Vec<(&str, usize, Vec<&str>)> = Vec::new();
    for (kind, cause, project) in rows(causes) {
        let i = match order.iter().position(|(c, _, _)| *c == cause) {
            Some(i) => i,
            None => {
                order.push((cause, 0, Vec::new()));
                order.len() - 1
            }
        };
        let e = &mut order[i];
        e.1 += 1;
        if !project.is_empty() && kind != "units" && kind != "machine" && !e.2.contains(&project) {
            e.2.push(project);
        }
    }
    if order.len() < 2 {
        return String::new();
    }
    order.sort_by_key(|o| std::cmp::Reverse(o.1));
    order
        .iter()
        .map(|(cause, n, ps)| {
            let at = if ps.is_empty() {
                String::new()
            } else {
                format!(
                    " in {}",
                    first_three(ps.iter().copied(), "/", |n| format!("/{n} more"))
                )
            };
            format!("{n} on {cause}{at}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// held_waits: `text` as it is, but when every item waits and some on a cluster or this machine,
/// the count of the others, those on run units or machine pace.
pub fn waits(text: &str, causes: &str) -> String {
    if text != "every queue item waits" || !rows(causes).any(|(k, _, _)| PLACE_KINDS.contains(&k)) {
        return text.to_string();
    }
    match rows(causes)
        .filter(|(k, _, _)| *k == "units" || *k == "machine")
        .count()
    {
        0 => "no item waits on run units or machine pace".into(),
        1 => "1 other item waits on run units or machine pace".into(),
        n => format!("{n} other items wait on run units or machine pace"),
    }
}

pub(crate) const OPS: &Ops = &[
    ("pass-held", &["--file"], 0, pass_held_op),
    (
        "claude-only-items",
        &["--cache", "--ttl", "--short-pass"],
        0,
        claude_only_items_op,
    ),
    ("lane-cached", &[], 1, |c| {
        let verdict = lanes()(&c.words[0]);
        Ok(line((verdict != Value::Null).then(|| verdict.to_json())))
    }),
    ("lane-cache", &[], 2, lane_cache_op),
    ("could-start", &["--slots", "--runnable"], 0, could_start_op),
];

fn pass_held_op(c: &Call) -> Result<i32, String> {
    // an unreadable record is none, as the bash's `cat 2>/dev/null` read it
    let rec = std::fs::read(need(c, "--file")?).unwrap_or_default();
    let items = json::values(&c.stdin_text()?);
    emit(pass_held(&String::from_utf8_lossy(&rec), &items).to_json());
    Ok(0)
}

fn claude_only_items_op(c: &Call) -> Result<i32, String> {
    // no cache yet is an empty one, as the bash's `awk 2>/dev/null` read it
    let cache = std::fs::read(need(c, "--cache")?).unwrap_or_default();
    let items = json::values(&c.stdin_text()?);
    let now = clock::now_f64();
    let day = clock::local_day(now as i64);
    let short_pass = need(c, "--short-pass")? == "1";
    let at = (day.as_str(), now, int(c, "--ttl")? as f64);
    let cache = String::from_utf8_lossy(&cache);
    let only = claude_only_items(&items, lane_body(&cache, &config_key()), at, short_pass);
    lines(only.into_iter().map(Value::to_json).collect())
}

fn could_start_op(c: &Call) -> Result<i32, String> {
    let (slots, runnable) = (int(c, "--slots")?, int(c, "--runnable")?);
    let held = json::parse(c.stdin_text()?.trim());
    emit(could_start(slots, runnable, held.as_ref()).to_string());
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(slugs: &[&str]) -> Vec<Value> {
        slugs
            .iter()
            .map(|s| json::parse(&format!("{{\"slug\":\"{s}\"}}")).unwrap())
            .collect()
    }

    #[test]
    fn a_cache_keyed_to_another_config_holds_no_verdict_and_a_keyless_one_all() {
        let line = "2026-12-29\tfix-a\t{\"by\":\"llm\"}\n";
        assert_eq!(lane_body(&format!("#key\tk1\n{line}"), "k1"), line);
        assert_eq!(lane_body(&format!("#key\tk1\n{line}"), "k2"), "");
        assert_eq!(lane_body(line, "k2"), line);
        assert_eq!(
            lane_synced(&format!("#key\tk1\n{line}"), "k2"),
            "#key\tk2\n"
        );
        assert_eq!(lane_synced(line, "k2"), format!("#key\tk2\n{line}"));
        assert_eq!(lane_synced("", "k2"), "#key\tk2\n");
    }

    #[test]
    fn a_cached_verdict_keeps_its_cached_at_marks_claude_only_and_replaces_the_items_line_of_the_day(
    ) {
        let at = |c: &str| ("2026-12-29", 1000, c == "1");
        let v = |s: &str| json::parse(s).unwrap();
        let cache = "#key\tk1\n2026-12-28\told\t{}\n2026-12-29\tfix-a\t{\"lane\":\"x\"}\n2026-12-29\tfix-b\t{}\n";
        let out = lane_cached_put(
            cache,
            "k1",
            "fix-a",
            v(r#"{"lane":"opus","claude_only":true}"#),
            at("0"),
        );
        assert_eq!(
            out,
            "#key\tk1\n2026-12-29\tfix-b\t{}\n2026-12-29\tfix-a\t{\"lane\":\"opus\",\"cached_at\":1000}\n"
        );
        // A verdict cached before keeps its cached_at, so a fallback's TTL is not reset; claude_only is set.
        let out = lane_cached_put(
            "",
            "k1",
            "fix-a",
            v(r#"{"by":"fallback","cached_at":5}"#),
            at("1"),
        );
        assert_eq!(out, "#key\tk1\n2026-12-29\tfix-a\t{\"by\":\"fallback\",\"cached_at\":5,\"claude_only\":true}\n");
        // NEGATIVE CONTROL: a cache keyed to another config keeps none of its verdicts.
        let out = lane_cached_put(cache, "k2", "fix-a", v("{}"), at("0"));
        assert_eq!(out, "#key\tk2\n2026-12-29\tfix-a\t{\"cached_at\":1000}\n");
    }

    #[test]
    fn a_fallback_verdict_counts_only_for_its_ttl_and_a_real_one_all_day() {
        let cache = "2026-12-29\tfix-a\t{\"by\":\"fallback\",\"cached_at\":100}\n2026-12-29\tfix-b\t{\"by\":\"llm\"}\n2026-12-29\tfix-c\t{\"by\":\"fallback\"}\n";
        let day = "2026-12-29";
        assert_ne!(lane_cached(cache, "fix-a", (day, 150.0, 60.0)), Value::Null);
        assert_eq!(lane_cached(cache, "fix-a", (day, 160.0, 60.0)), Value::Null);
        assert_ne!(lane_cached(cache, "fix-b", (day, 1e9, 0.0)), Value::Null);
        // A fallback from before the TTL has no cached_at, so it is already past it; another day's line counts for nothing.
        assert_eq!(lane_cached(cache, "fix-c", (day, 150.0, 60.0)), Value::Null);
        assert_eq!(
            lane_cached(cache, "fix-b", ("2026-12-30", 150.0, 60.0)),
            Value::Null
        );
    }

    #[test]
    fn the_last_record_of_each_runnable_item_counts_by_gate_id_and_cause() {
        let rec = "a\tpace\tpace\nb\tcluster\tinfra\na\tcluster\tinfra\nc\tmachine\ngone\tpace\tx\n\nd\tunits\t\n";
        let got = pass_held(rec, &items(&["a", "b", "c", "d"]));
        assert_eq!(
            got.to_json(),
            r#"[{"kind":"cluster","cause":"infra","n":2},{"kind":"machine","cause":"machine","n":1},{"kind":"units","cause":"units","n":1}]"#
        );
        // NEGATIVE CONTROL: an item no longer runnable is not counted, nor is a line with one field.
        assert_eq!(
            pass_held("gone\tpace\nlone\n", &items(&["a"])).to_json(),
            "[]"
        );
        assert_eq!(pass_held("", &[]).to_json(), "[]");
    }

    #[test]
    fn claude_only_items_are_the_unpinned_ones_a_live_verdict_of_the_day_marks() {
        let cache = "2026-12-21\ta\t{\"claude_only\":true}\n2026-12-21\tb\t{\"claude_only\":true,\"by\":\"fallback\",\"cached_at\":100}\n2026-12-21\tc\t{}\n2026-12-20\td\t{\"claude_only\":true}\n2026-12-21\te\tnot json\n";
        let pick = |items: &str, now: f64, short_pass: bool| {
            let items = json::values(items);
            claude_only_items(&items, cache, ("2026-12-21", now, 900.0), short_pass)
                .into_iter()
                .map(|i| i.at("slug").text())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let all =
            r#"{"slug":"a"} {"slug":"b"} {"slug":"c"} {"slug":"d"} {"slug":"e"} {"slug":"f"}"#;
        assert_eq!(pick(all, 500.0, false), "a b");
        // a fallback's verdict lapses at its TTL
        assert_eq!(pick(all, 1000.0, false), "a");
        let a = |rest: &str| format!(r#"{{"slug":"a",{rest}}}"#);
        assert_eq!(pick(&a(r#""agent":"claude-cloud""#), 0.0, false), "a");
        assert_eq!(pick(&a(r#""agent":"codex""#), 0.0, false), "");
        // a harness the item was routed to is a pick, not a pin
        assert_eq!(
            pick(&a(r#""agent":"codex","routed":"codex""#), 0.0, false),
            "a"
        );
        assert_eq!(pick(&a(r#""short":true"#), 0.0, false), "");
        assert_eq!(pick(&a(r#""short":true"#), 0.0, true), "a");
    }

    #[test]
    fn could_start_is_the_room_over_the_items_not_held_and_never_negative() {
        let held =
            json::parse(r#"[{"kind":"pace","cause":"pace","n":3},{"kind":"x","cause":"x","n":2}]"#)
                .unwrap();
        assert_eq!(could_start(4, 10, Some(&held)), 4);
        assert_eq!(could_start(9, 10, Some(&held)), 5);
        assert_eq!(could_start(9, 4, Some(&held)), 0);
        assert_eq!(could_start(-2, 10, None), 0);
        // NEGATIVE CONTROL: a record that does not read holds none.
        assert_eq!(could_start(9, 6, None), 6);
    }

    fn held<'a>(full: bool, chit: i64, mhit: i64, waits: &'a str) -> Held<'a> {
        Held {
            full,
            chit,
            mhit,
            head: "a (x), ",
            waits,
        }
    }

    #[test]
    fn a_cluster_lead_names_its_projects_and_the_tally_counts_most_first() {
        let c = "cluster\tcluster busy\tp1\nunits\trun units\tp9\ncluster\tcluster busy\tp2\n\
                 cluster\tcluster busy\tp1\nunits\trun units\t\nunits\trun units\tp8\n";
        assert_eq!(
            why(&held(false, 3, 1, "w"), c),
            "cluster for p1, p2: 3 on cluster busy in p1/p2, 3 on run units; a (x), w"
        );
        // NEGATIVE CONTROL: one cause has no tally, and units alone lead with run units
        let one = "units\trun units\tp1\n";
        assert_eq!(why(&held(true, 0, 0, "w"), one), "run units: a (x), w");
    }

    #[test]
    fn with_no_cluster_or_machine_hit_the_last_present_kind_leads_and_only_three_key_projects() {
        let c = "slot\tno slot\tp1\nlogin\tlease\tp2\nslot\tno slot\tp3\nslot\tno slot\tp4\nslot\tno slot\tp5\n";
        let w = why(&held(false, 0, 0, ""), c);
        assert!(
            w.starts_with("tools lease elsewhere for p1, p3, p4, 1 more: "),
            "{w}"
        );
        assert!(
            w.contains("4 on no slot in p1/p3/p4/1 more, 1 on lease in p2"),
            "{w}"
        );
        // NEGATIVE CONTROL: no kind present keeps machine pace with no projects
        assert_eq!(why(&held(false, 0, 0, "w"), ""), "machine pace: a (x), w");
        // a machine hit past the cluster's is machine pace
        assert_eq!(why(&held(false, 1, 2, "w"), ""), "machine pace: a (x), w");
    }

    #[test]
    fn waits_counts_the_others_only_when_every_item_waits_on_a_place() {
        let every = "every queue item waits";
        assert_eq!(
            waits(every, "cluster\tc\tp\nunits\tu\t\nmachine\tm\t\n"),
            "2 other items wait on run units or machine pace"
        );
        assert_eq!(
            waits(every, "oom\to\t\nunits\tu\t\n"),
            "1 other item waits on run units or machine pace"
        );
        assert_eq!(
            waits(every, "slot\ts\t\n"),
            "no item waits on run units or machine pace"
        );
        // NEGATIVE CONTROL: no place kind, or another text, is kept as it is
        assert_eq!(waits(every, "units\tu\t\n"), every);
        assert_eq!(waits("2 items wait", "cluster\tc\t\n"), "2 items wait");
    }
}
