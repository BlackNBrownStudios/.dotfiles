//! The read-only reports of claude-acct (fleet-line, status, textfile, room, room-source,
//! check-usage, check-pace, check-underuse, cost, model-ids and gateway-snapshot), each as the
//! function from usage rows to its output that the bash report verbs' jq programs were. The
//! rows are the usage model's (usage.rs); a reader of the world (the sources, Prometheus, the
//! gateway, the files a report writes) stays with the caller, so every function here is pure but
//! `room_source`, which asks the route probes (route.rs) its overlays.
//!
//! Every text matches the jq it replaced: a number prints as jq prints it (`json::num`), `round`
//! is half away from zero, and a clock reads as `strflocaltime` does (`clock`).

use super::route::Probe;
use super::usage;
use crate::clock;
use crate::json::{self, Value};

fn round_to(x: f64, k: f64) -> f64 {
    (x * k).round() / k
}

fn num(x: f64) -> String {
    json::num(x)
}

/// jq's `floor` of a field, as the text jq prints.
fn floor(v: &Value) -> String {
    num(v.f().floor())
}

/// `\(.key // "?")`.
fn or_q(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        "?".into()
    }
}

pub(super) fn is_null(v: &Value) -> bool {
    matches!(v, Value::Null)
}

/// The reasons a row's room is refused for, none when it has none.
pub(super) fn reasons(r: &Value) -> Vec<String> {
    json::texts(r.at("room").at("reasons"))
}

pub(super) fn room_ok(r: &Value) -> bool {
    r.at("room").at("ok").truthy()
}

fn is_claude(r: &Value) -> bool {
    r.at("kind").as_str() == Some("claude")
}

pub(super) fn unread(r: &Value) -> bool {
    r.at("state").as_str() == Some("unread")
}

/// `day_time`: an epoch as `Thu 19:00`, or `11-30 16:00` when it is more than 6 days out (a
/// weekday would read as this coming one), `-` when there is none.
pub fn day_time(t: &Value, now: i64) -> String {
    if is_null(t) {
        return "-".into();
    }
    let t = t.f() as i64;
    if t - now > 6 * 86400 {
        clock::local_md_hm(t)
    } else {
        clock::local_hm(t)
    }
}

/// `on_pace_word`: `now`, `Sat 01:00`, or `after-reset` when the account is not on pace before its
/// reset at this burn; `-` when it has no reset either.
fn on_pace_word(burn: &Value, resets: &Value, now: i64) -> String {
    if is_null(burn) {
        return if is_null(resets) { "-" } else { "after-reset" }.into();
    }
    if burn.f() as i64 <= now {
        "now".into()
    } else {
        day_time(burn, now)
    }
}

/// A pace setting's value in force and where it comes from, for the fleet line: `400%
/// (default)`, `300% (override)`, or `300% to Tue 22:00` for a window.
pub fn setting_text(src: &str, value: &str) -> String {
    match src.strip_prefix("window ").map(|t| t.trim().parse::<i64>()) {
        Some(Ok(t)) => format!("{value} to {}", clock::local_hm(t)),
        _ => format!("{value} ({src})"),
    }
}

/// The account with the least of `key` among rows that have it: jq's `min_by`, the first of equals.
fn earliest(rows: &[Value], key: &str) -> Option<(Value, f64)> {
    let mut best: Option<(&Value, f64)> = None;
    for r in rows.iter().filter(|r| !is_null(r.at(key))) {
        let t = r.at(key).f();
        if best.is_none_or(|(_, b)| t < b) {
            best = Some((r, t));
        }
    }
    best.map(|(r, t)| (r.at("name").clone(), t))
}

/// The fleet line of `status` from the fleet sum (`usage::fleet`): live sessions, burn against what
/// the windows can carry, how many Opus sessions that is, and when the first
/// account is back on pace, at this burn and with every session stopped. `limits` is the pace
/// settings in force, as `Env::limits` words them.
pub fn fleet_line(fleet: &Value, now: i64, limits: &str) -> String {
    let rows = fleet.at("rows").items();
    let at = |(name, t): (Value, f64)| {
        if t <= now as f64 {
            format!("{} now", name.text())
        } else {
            format!("{} {}", name.text(), clock::local_hm(t as i64))
        }
    };
    let mut s = fleet_burn(fleet, limits);
    s += &match fleet.at("runs_out") {
        Value::Null => ", lasts to the resets".to_string(),
        t => format!(
            ", into the reserve {} before the resets",
            clock::local_hm(t.f() as i64)
        ),
    };
    s += ", back on pace: ";
    s += &earliest(rows, "on_pace_burn").map_or("not at this burn".into(), at);
    if let Some(idle) = earliest(rows, "on_pace_idle") {
        s += &format!("; if idle {}", at(idle));
    }
    for u in fleet.at("unread").items() {
        s += &unread_tail(u, now);
    }
    s
}

/// The head of the fleet line: sessions, the burn against what the windows keep, and the limits.
fn fleet_burn(fleet: &Value, limits: &str) -> String {
    let zero = Value::Num(0.0);
    let burn = fleet.or("burn", &zero).f();
    let keeps = fleet.or("keeps", &zero).f();
    let (live, working) = (fleet.at("live"), fleet.at("working"));
    let cost = fleet.at("working_cost").f();
    let rate = fleet.at("rate");
    let mut s = format!("fleet: {} live ({} working", live.text(), working.text());
    if (cost * 10.0).round() != working.f() * 10.0 {
        s += &format!(", {} at Opus cost", num(round_to(cost, 10.0)));
    }
    s += &format!(
        "), burn {}/h vs {}/h sustainable",
        num(round_to(burn, 10.0)),
        num(round_to(keeps, 10.0))
    );
    let mut parts: Vec<String> = Vec::new();
    if keeps > 0.0 {
        parts.push(format!("{}x", num(round_to(burn / keeps, 10.0))));
    }
    if !is_null(rate) && rate.f() > 0.0 {
        parts.push(format!("carries ~{} Opus", num((keeps / rate.f()).floor())));
    }
    parts.push(limits.into());
    s + &format!(" ({})", parts.join(", "))
}

/// One unread account on the fleet line, with how long ago and its working sessions left out of the burn.
fn unread_tail(u: &Value, now: i64) -> String {
    let mut s = format!("; {} unread", u.at("name").text());
    if !is_null(u.at("since")) {
        let t = u.at("since").f();
        let hm = clock::local_hm(t as i64);
        let shown = if (now as f64) - t < 72000.0 {
            &hm[4..]
        } else {
            &hm
        };
        s += &format!(" since {shown}");
    }
    let w = u.at("working");
    if w.f() > 0.0 {
        s += &format!(
            ", its {} working session{} not in the burn",
            w.text(),
            agent_core::fmt::noun(w.f() as usize, "", "s")
        );
    }
    s
}

const STATUS_HEAD: [&str; 14] = [
    "SOURCE", "5H", "WEEK", "GONE", "RUNS-OUT", "RESETS", "LIVE", "24H-$", "BURN/H", "KEEPS/H",
    "ON-PACE", "ROOM", "KIND", "DETAIL",
];
const STATUS_WIDTH: [usize; 13] = [8, 4, 5, 5, 11, 11, 5, 7, 6, 7, 11, 10, 13];

fn status_line(cols: &[String]) -> String {
    let mut s = String::new();
    for (i, c) in cols.iter().enumerate() {
        match STATUS_WIDTH.get(i) {
            Some(w) => s += &format!("{c:<w$} "),
            None => s += c,
        }
    }
    s
}

fn pct_or_dash(v: &Value) -> String {
    if is_null(v) {
        "-".into()
    } else {
        format!("{}%", floor(v))
    }
}

/// `status`: one line per source and the fleet line.
pub fn status_table(rows: &[Value], now: i64, limits: &str) -> String {
    let head: Vec<String> = STATUS_HEAD.iter().map(|s| s.to_string()).collect();
    let mut out = status_line(&head) + "\n";
    for r in rows {
        if r.at("state").as_str() != Some("ok") {
            out += &format!(
                "{:<8} fetch failed ({} live)\n",
                r.at("name").text(),
                r.at("live").text()
            );
            continue;
        }
        let room = r.at("room");
        let detail = if !is_null(r.at("usd_max")) {
            format!(
                "${} of ${}",
                num(round_to(r.at("usd_used").f(), 100.0)),
                floor(r.at("usd_max"))
            )
        } else if is_claude(r) {
            r.at("email").text()
        } else if r.at("plan").truthy() {
            r.at("plan").text()
        } else {
            "-".into()
        };
        let cols = [
            r.at("name").text(),
            pct_or_dash(r.at("five_hour")),
            pct_or_dash(r.at("week_used")),
            pct_or_dash(r.at("week_gone")),
            day_time(r.at("run_out"), now),
            day_time(r.at("resets"), now),
            r.at("live").text(),
            if is_null(r.at("usd_24h")) {
                "-".into()
            } else {
                format!("${}", floor(r.at("usd_24h")))
            },
            num(round_to(r.at("burn").f(), 100.0)),
            if is_null(r.at("sustain")) {
                "-".into()
            } else {
                num(round_to(r.at("sustain").f(), 100.0))
            },
            on_pace_word(r.at("on_pace_burn"), r.at("resets"), now),
            if room.at("ok").truthy() {
                "ok".into()
            } else {
                room.at("reason").text()
            },
            r.at("kind").text(),
            detail,
        ];
        out += &status_line(&cols);
        out += "\n";
    }
    out += &fleet_line(&usage::fleet(rows, now), now, limits);
    out + "\n"
}

/// The answer of `room`: where an automatic start may go.
pub struct Pick {
    /// The account's name, empty when none has room.
    pub name: String,
    pub dir: String,
    /// `name (N% of its week, M% gone)`, for the line that says where the start went.
    pub line: String,
    /// Why not, empty when an account has room.
    pub why: String,
    pub unread: bool,
}

/// The clock an account's row shows: the weekday and time, or the date when it is more than 6 days out.
fn at_clock(t: &Value, now: i64) -> String {
    if t.f() - now as f64 > 518400.0 {
        clock::local_md_hm(t.f() as i64)
    } else {
        clock::local_hm(t.f() as i64)
    }
}

/// When a refused account runs out or is back: the RUNS-OUT or RESETS column of `status`.
fn tail(r: &Value, now: i64) -> String {
    if !is_null(r.at("run_out")) {
        format!(", runs out {} at this rate", at_clock(r.at("run_out"), now))
    } else if !is_null(r.at("resets")) {
        format!(", lasts to its reset {}", at_clock(r.at("resets"), now))
    } else {
        String::new()
    }
}

fn why_of(r: &Value) -> String {
    crate::json::join_cell(r.at("room").at("why"))
}

/// The accounts inside their weekly pace that only a session or five-hour limit refuses, one clause each.
fn within_text(claude: &[Value], closest: Option<&Value>) -> String {
    json::sort_by(
        claude
            .iter()
            .filter(|r| {
                !unread(r)
                    && Some(r.at("name")) != closest.map(|c| c.at("name"))
                    && !room_ok(r)
                    && reasons(r)
                        .iter()
                        .all(|x| ["five_hour", "max_live"].contains(&x.as_str()))
            })
            .cloned()
            .collect(),
        |r| r.at("rank").clone(),
    )
    .iter()
    .map(|r| {
        format!(
            "; {} is within its weekly pace but {}",
            r.at("name").text(),
            why_of(r)
        )
    })
    .collect()
}

/// The best Claude account with room, whether one is unread, and the account a refused start
/// would fall back to with its own why and clock. `within` adds, in rank order, every other account
/// refused while within its weekly pace (its 5h window or max_live alone), so a mostly unused
/// week says why it was refused.
pub fn pick(all: &[Value], now: i64) -> Pick {
    let claude: Vec<Value> = all.iter().filter(|r| is_claude(r)).cloned().collect();
    let by_rank = |rows: Vec<Value>| json::sort_by(rows, |r| r.at("rank").clone());
    let best = by_rank(claude.iter().filter(|r| room_ok(r)).cloned().collect());
    let known = by_rank(claude.iter().filter(|r| !unread(r)).cloned().collect());
    let (p, c) = (best.first(), known.first());
    let has_unread = claude.iter().any(unread);
    let within = within_text(&claude, c);
    let (name, dir, line) = match p {
        Some(p) => {
            let unknown = Value::Str("?".into());
            let v = p.or("week_gone", &unknown);
            let gone = v.as_f64().map_or_else(|| v.text(), |n| num(n.floor()));
            (
                p.at("name").text(),
                p.at("dir").text(),
                format!(
                    "{} ({}% of its week, {}% gone)",
                    p.at("name").text(),
                    or_q(p.at("week_used")),
                    gone
                ),
            )
        }
        None => (String::new(), String::new(), String::new()),
    };
    let closest = c.map(|c| c.at("name").text()).unwrap_or_default();
    let closest_why = c
        .filter(|c| !is_null(c.at("room")))
        .map(|c| why_of(c) + &tail(c, now))
        .unwrap_or_default();
    // Name the account a start would fall back to and why room refused it, from its own row: "no
    // account has room" alone read as every account being full (2026-11-05).
    let why = if !name.is_empty() {
        String::new()
    } else if has_unread {
        "no account has room and one cannot be read".into()
    } else if closest.is_empty() {
        "no account has room under its weekly pace".into()
    } else {
        format!("no account has room; {closest} is the closest, {closest_why}{within}")
    };
    Pick {
        name,
        dir,
        line,
        why,
        unread: has_unread,
    }
}

/// How many Opus sessions the pool carries: what it keeps per hour over one session's rate; null with no rate.
fn carries(fleet: &Value) -> Value {
    let rate = fleet.or("rate", &Value::Num(0.0)).f();
    if !is_null(fleet.at("keeps")) && rate > 0.0 {
        Value::Num((fleet.at("keeps").f() / rate).floor())
    } else {
        Value::Null
    }
}

/// The keys of an account's row in `room --json`.
const ACCOUNT_KEYS: [&str; 9] = [
    "name",
    "dir",
    "state",
    "rank",
    "live",
    "week_used",
    "week_gone",
    "five_hour",
    "room",
];

/// The keys of a source's row in `room --json`.
const SOURCE_KEYS: [&str; 11] = [
    "name",
    "kind",
    "state",
    "rank",
    "live",
    "max_live",
    "max_live_basis",
    "alert",
    "week_used",
    "week_gone",
    "room",
];

/// The rows of one kind (Claude accounts or the other sources), each cut down to `keys`.
fn rows_of(all: &[Value], claude: bool, keys: &[&str]) -> Value {
    let row = |r: &Value| {
        Value::Obj(
            keys.iter()
                .map(|k| (k.to_string(), r.at(k).clone()))
                .collect(),
        )
    };
    Value::Arr(
        all.iter()
            .filter(|r| is_claude(r) == claude)
            .map(row)
            .collect(),
    )
}

/// `room --json`: the pick and why, every account's and source's room, and the fleet sum.
pub fn room_json(all: &[Value], pick: &Pick, now: i64) -> Value {
    let fleet = usage::fleet(all, now);
    Value::obj(vec![
        ("pick", json::str_or_null(&pick.name)),
        ("why", json::str_or_null(&pick.why)),
        ("accounts", rows_of(all, true, &ACCOUNT_KEYS)),
        ("sources", rows_of(all, false, &SOURCE_KEYS)),
        (
            "fleet",
            Value::obj(vec![
                ("keeps", fleet.at("keeps").clone()),
                ("rate", fleet.at("rate").clone()),
                ("burn", fleet.at("burn").clone()),
                ("working_cost", fleet.at("working_cost").clone()),
                ("carries", carries(&fleet)),
            ]),
        ),
    ])
}

/// A row refused for `reason`: its room is no longer ok and says why.
fn refuse(row: &mut Value, reason: &str, why: String) {
    let mut room = row.at("room").clone();
    let mut list = match room.at("reasons") {
        v if v.truthy() => v.items().to_vec(),
        _ => Vec::new(),
    };
    list.push(Value::Str(reason.into()));
    room.put("ok", Value::Bool(false));
    room.put("reason", Value::Str(reason.into()));
    room.put("reasons", Value::Arr(list));
    room.put("why", Value::Str(why));
    row.put("room", room);
}

/// `room --source`: one source's row with the route overlays for `model` on a gateway source: a spent
/// deployment window refuses a start the key's budget admits, a window budget carries so many runs
/// at the source's `run_usd`, and the route's daily request cap. Each asks only while the room is
/// still ok.
pub fn room_source(row: &mut Value, probe: &Probe, name: &str, kind: &str, key: &str, model: &str) {
    if model.is_empty() || !kind.starts_with("litellm-") {
        return;
    }
    if room_ok(row) {
        let why = probe.route_refused(key, model);
        if !why.is_empty() {
            refuse(row, "route", why);
        }
    }
    let run_usd = row.or("run_usd", &Value::Null).clone();
    if room_ok(row) && !is_null(&run_usd) {
        if let Some(why) = probe.route_paced(key, model, name, &run_usd.text()) {
            if !why.is_empty() {
                refuse(row, "route_pace", why);
            }
        }
    }
    let rpd = row.or("rpd", &Value::Null).clone();
    if room_ok(row) && !is_null(&rpd) {
        let n = probe.route_rpd(model, &rpd.text());
        if let Ok(used) = n.trim().parse::<f64>() {
            row.put("rpd_used", Value::Num(used));
            if used >= rpd.f() {
                let why = format!(
                    "{} requests on {model} since 00:00 UTC, at its rpd of {}; it takes starts again after midnight UTC",
                    num(used),
                    rpd.text()
                );
                refuse(row, "route_rpd", why);
            }
        }
    }
}

/// `room --source` as a sentence: `<name>: room, ...`, or why not.
pub fn room_sentence(row: &Value) -> String {
    let mut s = format!("{}: ", row.at("name").text());
    if room_ok(row) {
        let used = row.or("week_used", &Value::Num(0.0)).f().floor();
        s += &format!("room, {}% of its window used", num(used));
        if !is_null(row.at("usd_max")) {
            s += &format!(
                " (${} of ${})",
                num(round_to(row.at("usd_used").f(), 100.0)),
                floor(row.at("usd_max"))
            );
        }
        if !is_null(row.at("rpd_used")) {
            s += &format!(
                ", {} of its rpd {} requests today",
                row.at("rpd_used").text(),
                row.at("rpd").text()
            );
        }
    } else {
        s += &why_of(row);
    }
    s
}

/// The exit status of `room --source`: 0 with room, 2 when it cannot be read, 1 otherwise.
pub fn room_exit(row: &Value) -> i32 {
    if room_ok(row) {
        0
    } else if row.at("room").at("reason").as_str() == Some("unread") {
        2
    } else {
        1
    }
}

/// `check usage`: can every account be read? A failed read sends every start to the default
/// account without a word, which is how the 2026-10-30 API change went two days unseen.
pub fn check_usage(rows: &[Value]) -> (String, i32) {
    let bad: Vec<String> = rows
        .iter()
        .filter(|r| unread(r))
        .map(|r| r.at("name").text())
        .collect();
    if bad.is_empty() {
        (format!("usage read on {} accounts", rows.len()), 0)
    } else {
        (format!("cannot read usage of {}", bad.join(", ")), 1)
    }
}

/// `check pace`: a source past its line is the room verdict's own words (pace, reserve, capped),
/// never a second formula. The Claude accounts are one pool (`usage::fleet`): one account past its
/// own line trips nothing while the pool lasts to the resets, since a session moves and each reset
/// refills it; the pool running into the reserve before then trips. An unread source cannot be told
/// on pace, so it trips too; a Claude account's unread is `check usage`'s, so it is not named
/// twice. A source `alert` leaves out is never over pace here, though an unread one still trips.
/// No row at all is nothing read, never a quiet green.
pub fn check_pace(rows: &[Value], now: i64) -> (String, i32) {
    let out = usage::fleet(rows, now).at("runs_out").clone();
    let unread_src: Vec<String> = rows
        .iter()
        .filter(|r| unread(r) && !is_claude(r))
        .map(|r| r.at("name").text())
        .collect();
    let over_pace: Vec<String> = rows
        .iter()
        .filter_map(|r| {
            let on = r.at("alert").truthy() && !is_claude(r);
            let hit: Vec<String> = reasons(r)
                .into_iter()
                .filter(|x| ["pace", "reserve", "capped"].contains(&x.as_str()))
                .collect();
            (on && !hit.is_empty()).then(|| format!("{} {}", r.at("name").text(), hit.join("+")))
        })
        .collect();
    if rows.is_empty() {
        return ("no sources read".into(), 1);
    }
    if unread_src.is_empty() && over_pace.is_empty() && is_null(&out) {
        return (format!("every source on pace ({} sources)", rows.len()), 0);
    }
    let mut parts = Vec::new();
    if !unread_src.is_empty() {
        parts.push(format!("unread: {}", unread_src.join(", ")));
    }
    if !is_null(&out) {
        parts.push(format!(
            "the Claude accounts run into the reserve {}, before the resets",
            clock::local_hm(out.f() as i64)
        ));
    }
    if !over_pace.is_empty() {
        parts.push(format!("over pace: {}", over_pace.join(", ")));
    }
    (parts.join("; "), 1)
}

/// `check underuse`: the other side of pace. A plan source (Codex) whose week resets within `hours`
/// with its use `gap` points or more under the week gone loses that use at the reset. `want` names
/// the sources to judge (default every paced source); an unread one is `check pace`'s, and a name
/// not in the sources is nothing read, never a quiet green.
pub fn check_underuse(
    rows: &[Value],
    now: i64,
    hours: f64,
    gap: f64,
    want: &[String],
) -> (String, i32) {
    let judged: Vec<&Value> = rows
        .iter()
        .filter(|r| {
            !is_claude(r)
                && r.at("paced").truthy()
                && (want.is_empty() || want.contains(&r.at("name").text()))
        })
        .collect();
    let missing: Vec<&String> = want
        .iter()
        .filter(|n| !judged.iter().any(|r| r.at("name").text() == **n))
        .collect();
    let under: Vec<String> = judged
        .iter()
        .filter(|r| {
            let (used, gone, resets) = (r.at("week_used"), r.at("week_gone"), r.at("resets"));
            !unread(r)
                && !is_null(resets)
                && !is_null(used)
                && !is_null(gone)
                && resets.f() - now as f64 <= hours * 3600.0
                && gone.f() - used.f() >= gap
        })
        .map(|r| {
            format!(
                "{} {}% used, {}% of its week gone, resets in {}h",
                r.at("name").text(),
                floor(r.at("week_used")),
                floor(r.at("week_gone")),
                num(((r.at("resets").f() - now as f64) / 3600.0).floor())
            )
        })
        .collect();
    let list = |v: Vec<&String>| v.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
    if !missing.is_empty() {
        (format!("not a paced source: {}", list(missing)), 1)
    } else if judged.is_empty() {
        ("no sources read".into(), 1)
    } else if !under.is_empty() {
        (
            format!("under-used near its reset: {}", under.join("; ")),
            1,
        )
    } else {
        (
            format!(
                "no source under-used near its reset ({} sources)",
                judged.len()
            ),
            0,
        )
    }
}

/// `cost`: Prometheus's answer to `sum by (session_id) (increase(...))` as `{"<session id>":
/// dollars}`, the dollars to the cent, for every session that has an id. `None` when the answer is
/// not Prometheus's: no answer is not "spent nothing".
pub fn cost(answer: &str) -> Option<Value> {
    let v = json::parse(answer)?;
    let result = match v.at("data").at("result") {
        Value::Arr(a) => a,
        _ => return None,
    };
    let mut out = Value::Obj(Vec::new());
    for r in result {
        let id = r.at("metric").at("session_id");
        if is_null(id) {
            continue;
        }
        let dollars = match r.at("value").items().get(1)? {
            Value::Str(s) => s.trim().parse::<f64>().ok()?,
            v => v.as_f64()?,
        };
        // an increase() over no data is NaN: no cost for that session, as no sample
        if !dollars.is_finite() {
            continue;
        }
        out.put(&id.text(), Value::Num(round_to(dollars, 100.0)));
    }
    Some(out)
}

/// The ids a gateway's `/v1/models` lists, in its order.
pub fn model_ids(answer: &str) -> Option<Vec<String>> {
    let v = json::parse(answer)?;
    match v.at("data") {
        Value::Arr(a) => Some(a.iter().map(|m| m.at("id").text()).collect()),
        _ => None,
    }
}

/// Why `gateway_snapshot` has no snapshot to give.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// The key list runs past the one page read.
    MoreKeys,
    NotJson,
}

/// A team's or key's budget as the snapshot shows it.
fn budget(o: &Value) -> Vec<(&'static str, Value)> {
    vec![
        ("spend", o.at("spend").clone()),
        ("max_budget", o.at("max_budget").clone()),
        ("blocked", o.or("blocked", &Value::Bool(false)).clone()),
        ("budget_duration", o.at("budget_duration").clone()),
        ("budget_reset_at", o.at("budget_reset_at").clone()),
    ]
}

fn merged(head: Vec<(&str, Value)>, rest: Vec<(&str, Value)>) -> Value {
    let mut o = Value::obj(head);
    for (k, v) in rest {
        o.put(k, v);
    }
    o
}

/// The teams of the `/team/list` answer: a bare array, or the array under `teams` or `data`.
fn team_list(teams: &Value) -> &[Value] {
    let under = |k: &str| match teams.at(k) {
        Value::Arr(a) => Some(a.as_slice()),
        _ => None,
    };
    match teams {
        Value::Arr(a) => a,
        t if t.at("teams").truthy() => under("teams").unwrap_or(&[]),
        _ => under("data").unwrap_or(&[]),
    }
}

/// One team of the gateway snapshot: its alias, id, budget and the metadata the fleet keeps on it.
fn team_row(t: &Value) -> Value {
    let rest = [
        budget(t),
        vec![
            ("priority", t.at("metadata").at("priority").clone()),
            ("note", t.at("metadata").at("note").clone()),
        ],
    ]
    .concat();
    merged(
        vec![
            ("alias", t.at("team_alias").clone()),
            ("id", t.at("team_id").clone()),
        ],
        rest,
    )
}

/// One key of the gateway snapshot: its alias, its team's alias, budget, models and metadata.
fn key_row(k: &Value, alias: &Value) -> Value {
    let team = match k.or("team_id", &Value::Str(String::new())) {
        Value::Str(s) => alias.at(s).clone(),
        _ => Value::Null,
    };
    let models = k.or("models", &Value::Arr(Vec::new())).clone();
    let rest = [
        budget(k),
        vec![
            ("models", models),
            ("consumer", k.at("metadata").at("consumer").clone()),
            ("priority", k.at("metadata").at("priority").clone()),
            ("note", k.at("metadata").at("note").clone()),
        ],
    ]
    .concat();
    merged(
        vec![("alias", k.at("key_alias").clone()), ("team", team)],
        rest,
    )
}

/// `gateway`: who spends on the gateway, as one JSON snapshot. Only named fields are copied, so a
/// key's secret and token hash never reach it. One page of 100 keys covers the gateway many times
/// over; a second page is refused rather than show a Consumers table with keys missing.
pub fn gateway_snapshot(
    teams: &Value,
    keys: &Value,
    sources: &Value,
    routing: &Value,
    url: &str,
    conf: &str,
    at: f64,
) -> Result<Value, Refused> {
    let pages = keys.or("total_pages", &Value::Num(1.0)).f();
    let listed = keys.at("keys").items().len() as f64;
    if pages > 1.0 || keys.or("total_count", &Value::Num(0.0)).f() > listed {
        return Err(Refused::MoreKeys);
    }
    let list = team_list(teams);
    let mut alias = Value::Obj(Vec::new());
    for t in list {
        let id = t.at("team_id").as_str().ok_or(Refused::NotJson)?;
        alias.put(id, t.at("team_alias").clone());
    }
    let team_rows = list.iter().map(team_row).collect();
    let key_rows = keys
        .at("keys")
        .items()
        .iter()
        .filter(|k| matches!(k, Value::Obj(_)))
        .map(|k| key_row(k, &alias))
        .collect();
    Ok(Value::obj(vec![
        ("at", Value::Num(at)),
        ("url", Value::Str(url.into())),
        (
            "config",
            if conf.is_empty() {
                Value::Null
            } else {
                Value::Str(conf.into())
            },
        ),
        ("teams", Value::Arr(team_rows)),
        ("keys", Value::Arr(key_rows)),
        ("sources", sources.clone()),
        ("aliases", routing.at("aliases").clone()),
        ("fallbacks", routing.at("fallbacks").clone()),
    ]))
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
