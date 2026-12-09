//! The read-only reports of claude-acct (`status`, `textfile`, `room`, `check`, `cost`, `gateway`),
//! each as the function from usage rows to its output that `lib/report.sh`'s jq programs were. The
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

fn is_null(v: &Value) -> bool {
    matches!(v, Value::Null)
}

fn strings(v: &Value) -> Vec<String> {
    v.items().iter().map(Value::text).collect()
}

/// The reasons a row's room is refused for, none when it has none.
fn reasons(r: &Value) -> Vec<String> {
    strings(r.at("room").at("reasons"))
}

fn room_ok(r: &Value) -> bool {
    r.at("room").at("ok").truthy()
}

fn is_claude(r: &Value) -> bool {
    r.at("kind").as_str() == Some("claude")
}

fn unread(r: &Value) -> bool {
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

/// `allowance_text`: the allowance in force and where it comes from, for the fleet line: `400%
/// (default)`, `300% (override)`, or `300% to Tue 22:00` for a window.
pub fn allowance_text(src: &str, pct: &str) -> String {
    match src.strip_prefix("window ").map(|t| t.trim().parse::<i64>()) {
        Some(Ok(t)) => format!("{pct}% to {}", clock::local_hm(t)),
        _ => format!("{pct}% ({src})"),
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
/// the windows can carry, how many sessions that is at the allowance in force, and when the first
/// account is back on pace, at this burn and with every session stopped.
pub fn fleet_line(fleet: &Value, now: i64, allow: &str) -> String {
    let rows = fleet.at("rows").items();
    let at = |(name, t): (Value, f64)| {
        if t <= now as f64 {
            format!("{} now", name.text())
        } else {
            format!("{} {}", name.text(), clock::local_hm(t as i64))
        }
    };
    let mut s = fleet_burn(fleet, allow);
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

/// The head of the fleet line: sessions, the burn against what the windows keep, and the allowance.
fn fleet_burn(fleet: &Value, allow: &str) -> String {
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
    parts.push(format!("allowance {allow}"));
    match fleet.at("spare") {
        Value::Null => {}
        v if v.f() > 0.0 => parts.push(format!("room for ~{} more", v.text())),
        _ => parts.push("no room".into()),
    }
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
            if w.f() == 1.0 { "" } else { "s" }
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
pub fn status_table(rows: &[Value], now: i64, over: f64, allow: &str) -> String {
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
    out += &fleet_line(&usage::fleet(rows, now, over), now, allow);
    out + "\n"
}

/// The label set every `claude_account_*` series carries: the account and its kind, and the
/// Anthropic email, so usage history follows the account and not the folder name.
fn labels(r: &Value) -> String {
    let mut s = format!(
        "account=\"{}\",kind=\"{}\"",
        r.at("name").text(),
        r.at("kind").text()
    );
    let email = r.or("email", &Value::Str(String::new())).text();
    if !email.is_empty() {
        let e = email
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n");
        s += &format!(",email=\"{e}\"");
    }
    s
}

/// One line per account that has a value for `metric`: `metric{labels} value`.
fn series(out: &mut String, rows: &[Value], metric: &str, f: &dyn Fn(&Value) -> Value) {
    for r in rows {
        let v = f(r);
        if !is_null(&v) {
            *out += &format!("{metric}{{{}}} {}\n", labels(r), v.text());
        }
    }
}

/// `metric{labels} value` for one key of each row that has it.
fn key_series(out: &mut String, rows: &[Value], metric: &str, key: &str) {
    series(out, rows, metric, &|r| r.at(key).clone());
}

/// The fleet sums: a line per key that is set; no burn or sustain line when no Claude account was summed.
fn fleet_sums(out: &mut String, fleet: &Value, keys: &[(&str, &str)]) {
    for (metric, key) in keys {
        let v = fleet.at(key);
        if v.truthy() {
            *out += &format!("{metric} {}\n", v.text());
        }
    }
}

/// The Prometheus text of `textfile`: a series per account and metric, then the fleet sum.
pub fn textfile(rows: &[Value], fleet: &Value) -> String {
    let mut out = String::new();
    account_room_series(&mut out, rows);
    for (metric, key) in [
        ("claude_account_five_hour_percent", "five_hour"),
        (
            "claude_account_five_hour_resets_timestamp_seconds",
            "five_hour_resets",
        ),
        ("claude_account_resets_timestamp_seconds", "resets"),
        ("claude_account_run_out_timestamp_seconds", "run_out"),
        ("claude_account_live_sessions", "live"),
        ("claude_account_working_cost", "working_cost"),
    ] {
        key_series(&mut out, rows, metric, key);
    }
    series(
        &mut out,
        rows,
        "claude_account_burn_points_per_hour",
        &|r| {
            if is_null(r.at("week_used")) {
                Value::Null
            } else {
                r.at("burn").clone()
            }
        },
    );
    for (metric, key) in [
        ("claude_account_sustain_points_per_hour", "sustain"),
        (
            "claude_account_on_pace_idle_timestamp_seconds",
            "on_pace_idle",
        ),
        (
            "claude_account_on_pace_burn_timestamp_seconds",
            "on_pace_burn",
        ),
    ] {
        key_series(&mut out, rows, metric, key);
    }
    fleet_sums(
        &mut out,
        fleet,
        &[("claude_fleet_session_rate_points_per_hour", "rate")],
    );
    out += &format!("claude_fleet_live_sessions {}\n", fleet.at("live").text());
    // the allowance in force times what the pool sustains, and the sessions more it carries
    // (spare, the pace target of dispatch), so a surface shows them without a second formula
    fleet_sums(
        &mut out,
        fleet,
        &[
            ("claude_fleet_burn_points_per_hour", "burn"),
            ("claude_fleet_sustain_points_per_hour", "keeps"),
            ("claude_fleet_allowed_points_per_hour", "allowed"),
            ("claude_fleet_spare_sessions", "spare"),
            ("claude_fleet_run_out_timestamp_seconds", "runs_out"),
        ],
    );
    key_series(&mut out, rows, "claude_account_cost_24h_usd", "usd_24h");
    key_series(&mut out, rows, "claude_account_usd_used", "usd_used");
    key_series(&mut out, rows, "claude_account_usd_budget", "usd_max");
    out
}

/// The first textfile series: whether each account was read, its week, its room and each refusal.
fn account_room_series(out: &mut String, rows: &[Value]) {
    let flag = |b: bool| Value::Num(if b { 1.0 } else { 0.0 });
    series(out, rows, "claude_account_read_ok", &|r| flag(!unread(r)));
    key_series(out, rows, "claude_account_week_used_percent", "week_used");
    key_series(out, rows, "claude_account_week_gone_percent", "week_gone");
    series(out, rows, "claude_account_room", &|r| {
        if unread(r) {
            Value::Null
        } else {
            flag(room_ok(r))
        }
    });
    series(out, rows, "claude_account_room_headroom_points", &|r| {
        r.at("room").at("headroom_points").clone()
    });
    series(out, rows, "claude_account_reserve_percent", &|r| {
        r.at("room").at("reserve").clone()
    });
    // 0 for a dollar budget, which has no pace line: its burn, keeps and back-on-pace are not read
    series(out, rows, "claude_account_paced", &|r| {
        flag(*r.at("paced") != Value::Bool(false))
    });
    for r in rows.iter().filter(|r| !is_null(r.at("parent"))) {
        *out += &format!(
            "claude_account_parent{{{},parent=\"{}\"}} 1\n",
            labels(r),
            r.at("parent").text()
        );
    }
    // each refusal as a label, 1 on every reason that holds the account now (ok when it has room)
    for r in rows.iter().filter(|r| !unread(r)) {
        let mut list = reasons(r);
        if list.is_empty() {
            list.push("ok".into());
        }
        for why in list {
            *out += &format!(
                "claude_account_room_reason{{{},reason=\"{why}\"}} 1\n",
                labels(r)
            );
        }
    }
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
    match r.at("room").at("why") {
        Value::Null => String::new(),
        v => v.text(),
    }
}

/// The best Claude account with room, whether one is unread, and the account a refused start
/// would fall back to with its own why and clock. `within` adds, in rank order, every other account
/// refused while within its weekly pace (its live sessions, 5h window or max_live alone): a
/// committed account ranks behind every paced one, so naming the closest alone hid why a mostly
/// unused week was refused.
/// The accounts inside their weekly pace that only a working-session or five-hour limit refuses, one clause each.
fn within_text(claude: &[Value], closest: Option<&Value>, now: i64) -> String {
    json::sort_by(
        claude
            .iter()
            .filter(|r| {
                !unread(r)
                    && Some(r.at("name")) != closest.map(|c| c.at("name"))
                    && !room_ok(r)
                    && reasons(r)
                        .iter()
                        .all(|x| ["committed", "five_hour", "max_live"].contains(&x.as_str()))
            })
            .cloned()
            .collect(),
        |r| r.at("rank").clone(),
    )
    .iter()
    .map(|r| {
        let clock = if r.at("room").at("reason").as_str() == Some("committed") {
            tail(r, now)
        } else {
            String::new()
        };
        format!(
            "; {} is within its weekly pace but {}{clock}",
            r.at("name").text(),
            why_of(r)
        )
    })
    .collect()
}

pub fn pick(all: &[Value], now: i64) -> Pick {
    let claude: Vec<Value> = all.iter().filter(|r| is_claude(r)).cloned().collect();
    let by_rank = |rows: Vec<Value>| json::sort_by(rows, |r| r.at("rank").clone());
    let best = by_rank(claude.iter().filter(|r| room_ok(r)).cloned().collect());
    let known = by_rank(claude.iter().filter(|r| !unread(r)).cloned().collect());
    let (p, c) = (best.first(), known.first());
    let has_unread = claude.iter().any(unread);
    let within = within_text(&claude, c, now);
    let (name, dir, line) = match p {
        Some(p) => (
            p.at("name").text(),
            p.at("dir").text(),
            format!(
                "{} ({}% of its week, {}% gone)",
                p.at("name").text(),
                or_q(p.at("week_used")),
                match p.or("week_gone", &Value::Str("?".into())) {
                    Value::Num(n) => num(n.floor()),
                    v => v.text(),
                }
            ),
        ),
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
        "no account has room under its weekly pace and after its working sessions".into()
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

/// A string value, or null for the empty string.
fn null_if_empty(s: &str) -> Value {
    if s.is_empty() {
        Value::Null
    } else {
        Value::Str(s.to_string())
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

/// `room --json`: the pick and why, every account's and source's room, and the fleet sum.
pub fn room_json(all: &[Value], pick: &Pick, now: i64, over: f64) -> Value {
    let text = null_if_empty;
    let pick_of = |r: &Value, keys: &[&str]| {
        Value::Obj(
            keys.iter()
                .map(|k| (k.to_string(), r.at(k).clone()))
                .collect(),
        )
    };
    let fleet = usage::fleet(all, now, over);
    let carries = carries(&fleet);
    let rows_of = |claude: bool, keys: &[&str]| {
        Value::Arr(
            all.iter()
                .filter(|r| is_claude(r) == claude)
                .map(|r| pick_of(r, keys))
                .collect(),
        )
    };
    Value::obj(vec![
        ("pick", text(&pick.name)),
        ("why", text(&pick.why)),
        (
            "accounts",
            rows_of(
                true,
                &[
                    "name",
                    "dir",
                    "state",
                    "rank",
                    "live",
                    "week_used",
                    "week_gone",
                    "five_hour",
                    "room",
                ],
            ),
        ),
        (
            "sources",
            rows_of(
                false,
                &[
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
                ],
            ),
        ),
        (
            "fleet",
            Value::obj(vec![
                ("keeps", fleet.at("keeps").clone()),
                ("rate", fleet.at("rate").clone()),
                ("burn", fleet.at("burn").clone()),
                ("working_cost", fleet.at("working_cost").clone()),
                ("spare", fleet.at("spare").clone()),
                ("carries", carries),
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
pub fn check_pace(rows: &[Value], now: i64, over: f64) -> (String, i32) {
    let out = usage::fleet(rows, now, over).at("runs_out").clone();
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
            Value::Num(n) => *n,
            _ => return None,
        };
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
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn v(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    fn rows(text: &str) -> Vec<Value> {
        v(text).items().to_vec()
    }

    /// A Claude row that has room, with a week read.
    fn ok_row(name: &str, rank: u32, extra: &str) -> String {
        format!(
            r#"{{"name":"{name}","kind":"claude","dir":"/d/{name}","email":"{name}@x","state":"ok","rank":{rank},
            "live":2,"working":1,"working_cost":1,"week_used":40,"week_gone":50,"five_hour":10,"burn":1.234,
            "sustain":2.5,"paced":true,"resets":{},"run_out":null,"on_pace_burn":null,"on_pace_idle":null,
            "usd_24h":3.7,"plan":"max","rate":1,"reserve":10,"window":604800,"read_at":null,
            "room":{{"ok":true,"reason":null,"reasons":[],"why":null,"reserve":10,"headroom_points":5}}{extra}}}"#,
            NOW + 3600
        )
    }

    #[test]
    fn round_and_floor_are_jqs() {
        assert_eq!(num(round_to(1.005, 100.0)), "1");
        assert_eq!(num(round_to(2.5, 1.0)), "3");
        assert_eq!(num(round_to(-2.5, 1.0)), "-3");
        assert_eq!(floor(&Value::Num(12.9)), "12");
    }

    #[test]
    fn day_time_is_a_dash_a_weekday_or_a_date_past_six_days() {
        assert_eq!(day_time(&Value::Null, NOW), "-");
        assert_eq!(
            day_time(&Value::Num(NOW as f64 + 3600.0), NOW),
            clock::local_hm(NOW + 3600)
        );
        let far = NOW + 7 * 86400;
        assert_eq!(
            day_time(&Value::Num(far as f64), NOW),
            clock::local_md_hm(far)
        );
        let edge = NOW + 6 * 86400;
        assert_eq!(
            day_time(&Value::Num(edge as f64), NOW),
            clock::local_hm(edge)
        );
    }

    #[test]
    fn the_on_pace_word_is_now_a_time_after_reset_or_a_dash() {
        let t = |n: i64| Value::Num(n as f64);
        assert_eq!(on_pace_word(&Value::Null, &Value::Null, NOW), "-");
        assert_eq!(on_pace_word(&Value::Null, &t(NOW + 5), NOW), "after-reset");
        assert_eq!(on_pace_word(&t(NOW), &Value::Null, NOW), "now");
        assert_eq!(
            on_pace_word(&t(NOW + 60), &Value::Null, NOW),
            clock::local_hm(NOW + 60)
        );
    }

    #[test]
    fn the_allowance_names_its_source_or_its_window() {
        assert_eq!(allowance_text("default", "400"), "400% (default)");
        assert_eq!(
            allowance_text("window 1800000000", "300"),
            format!("300% to {}", clock::local_hm(1_800_000_000))
        );
    }

    #[test]
    fn the_fleet_line_says_burn_against_what_the_windows_carry() {
        let r = rows(&format!("[{}]", ok_row("a", 1, "")));
        let fleet = usage::fleet(&r, NOW, 4.0);
        let line = fleet_line(&fleet, NOW, "400% (default)");
        assert!(
            line.starts_with("fleet: 2 live (1 working), burn 1.2/h vs "),
            "{line}"
        );
        assert!(line.contains("allowance 400% (default)"), "{line}");
        assert!(line.contains("back on pace: not at this burn"), "{line}");
    }

    #[test]
    fn the_fleet_line_names_the_account_back_on_pace_and_what_is_unread() {
        let mut a = v(&ok_row("a", 1, ""));
        a.put("on_pace_burn", Value::Num(NOW as f64 - 1.0));
        a.put("on_pace_idle", Value::Num(NOW as f64 + 600.0));
        let mut fleet = usage::fleet(&[a], NOW, 4.0);
        fleet.put(
            "unread",
            v(&format!(
                r#"[{{"name":"u","working":2,"since":{}}}]"#,
                NOW - 100
            )),
        );
        let line = fleet_line(&fleet, NOW, "x");
        assert!(line.contains(", back on pace: a now; if idle a "), "{line}");
        let hm = &clock::local_hm(NOW - 100)[4..];
        assert!(
            line.ends_with(&format!(
                "; u unread since {hm}, its 2 working sessions not in the burn"
            )),
            "{line}"
        );
    }

    #[test]
    fn a_status_row_is_one_padded_line_and_a_failed_one_says_so() {
        let mut bad = v(&ok_row("b", 2, ""));
        bad.put("state", Value::Str("unread".into()));
        let r = vec![v(&ok_row("a", 1, "")), bad];
        let t = status_table(&r, NOW, 4.0, "x");
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(
            lines[0],
            "SOURCE   5H   WEEK  GONE  RUNS-OUT    RESETS      LIVE  24H-$   BURN/H KEEPS/H ON-PACE     ROOM       KIND          DETAIL"
        );
        assert!(
            lines[1].starts_with("a        10%  40%   50%   -           "),
            "{}",
            lines[1]
        );
        assert!(
            lines[1].ends_with(
                " 2     $3      1.23   2.5     after-reset ok         claude        a@x"
            ),
            "{}",
            lines[1]
        );
        assert_eq!(lines[2], "b        fetch failed (2 live)");
        assert!(lines[3].starts_with("fleet: "));
    }

    #[test]
    fn a_dollar_source_shows_its_budget_in_detail() {
        let mut r = v(&ok_row("k", 1, ""));
        r.put("kind", Value::Str("litellm-key".into()));
        r.put("usd_used", Value::Num(1.2345));
        r.put("usd_max", Value::Num(5.5));
        let t = status_table(&[r], NOW, 4.0, "x");
        assert!(
            t.lines()
                .nth(1)
                .unwrap()
                .ends_with("litellm-key   $1.23 of $5"),
            "{t}"
        );
    }

    #[test]
    fn the_textfile_writes_a_series_per_account_and_the_fleet_sum() {
        let mut a = v(&ok_row("a", 1, ""));
        a.put("email", Value::Str("a\"b\\c@x".into()));
        a.put("parent", Value::Str("p".into()));
        let fleet = usage::fleet(std::slice::from_ref(&a), NOW, 4.0);
        let t = textfile(&[a], &fleet);
        let l = r#"account="a",kind="claude",email="a\"b\\c@x""#;
        for want in [
            format!("claude_account_read_ok{{{l}}} 1\n"),
            format!("claude_account_week_used_percent{{{l}}} 40\n"),
            format!("claude_account_room{{{l}}} 1\n"),
            format!("claude_account_room_headroom_points{{{l}}} 5\n"),
            format!("claude_account_paced{{{l}}} 1\n"),
            format!("claude_account_parent{{{l},parent=\"p\"}} 1\n"),
            format!("claude_account_room_reason{{{l},reason=\"ok\"}} 1\n"),
            format!("claude_account_burn_points_per_hour{{{l}}} 1.234\n"),
            format!("claude_account_cost_24h_usd{{{l}}} 3.7\n"),
            "claude_fleet_live_sessions 2\n".to_string(),
        ] {
            assert!(t.contains(&want), "{want} missing from\n{t}");
        }
        assert!(
            !t.contains("run_out_timestamp_seconds{"),
            "a null series is skipped"
        );
        assert!(
            !t.contains("claude_account_usd_budget"),
            "a null series is skipped"
        );
    }

    #[test]
    fn an_unread_account_has_no_room_series_and_no_reason() {
        let mut a = v(&ok_row("a", 1, ""));
        a.put("state", Value::Str("unread".into()));
        let t = textfile(&[a], &usage::fleet(&[], NOW, 4.0));
        assert!(
            t.contains("claude_account_read_ok{account=\"a\",kind=\"claude\",email=\"a@x\"} 0\n")
        );
        assert!(!t.contains("claude_account_room{"));
        assert!(!t.contains("room_reason"));
        assert!(
            !t.contains("claude_fleet_burn"),
            "no burn line with no Claude account summed"
        );
    }

    fn refused(name: &str, rank: u32, reasons: &str, reason: &str, why: &str) -> String {
        ok_row(name, rank, "").replace(
            r#""room":{"ok":true,"reason":null,"reasons":[],"why":null"#,
            &format!(
                r#""room":{{"ok":false,"reason":"{reason}","reasons":{reasons},"why":"{why}""#
            ),
        )
    }

    #[test]
    fn the_pick_is_the_best_ranked_account_with_room() {
        let r = rows(&format!("[{},{}]", ok_row("b", 2, ""), ok_row("a", 1, "")));
        let p = pick(&r, NOW);
        assert_eq!((p.name.as_str(), p.dir.as_str()), ("a", "/d/a"));
        assert_eq!(p.line, "a (40% of its week, 50% gone)");
        assert_eq!(p.why, "");
    }

    #[test]
    fn with_no_room_the_why_names_the_closest_account_and_the_others_within_pace() {
        let r = vec![
            v(&refused(
                "a",
                1,
                r#"["committed"]"#,
                "committed",
                "committed to its week",
            )),
            v(&refused(
                "b",
                2,
                r#"["max_live"]"#,
                "max_live",
                "at its sessions",
            )),
            v(&refused(
                "c",
                3,
                r#"["pace","committed"]"#,
                "pace",
                "over pace",
            )),
        ];
        let p = pick(&r, NOW);
        assert_eq!(p.name, "");
        let t = clock::local_hm(NOW + 3600);
        assert_eq!(
            p.why,
            format!(
                "no account has room; a is the closest, committed to its week, lasts to its reset {t}; b is within its weekly pace but at its sessions"
            )
        );
        assert!(!p.unread);
    }

    #[test]
    fn an_unread_account_and_no_account_are_each_their_own_why() {
        let mut u = v(&refused(
            "a",
            1,
            r#"["unread"]"#,
            "unread",
            "cannot be read",
        ));
        u.put("state", Value::Str("unread".into()));
        let p = pick(std::slice::from_ref(&u), NOW);
        assert!(p.unread);
        assert_eq!(p.why, "no account has room and one cannot be read");
        let p = pick(&[], NOW);
        assert_eq!(
            p.why,
            "no account has room under its weekly pace and after its working sessions"
        );
    }

    #[test]
    fn room_json_splits_accounts_from_sources_and_sums_the_fleet() {
        let mut s = v(&ok_row("k", 3, ""));
        s.put("kind", Value::Str("litellm-key".into()));
        let r = vec![v(&ok_row("a", 1, "")), s];
        let j = room_json(&r, &pick(&r, NOW), NOW, 4.0);
        assert_eq!(j.at("pick").as_str(), Some("a"));
        assert!(is_null(j.at("why")));
        assert_eq!(j.at("accounts").items().len(), 1);
        assert_eq!(j.at("sources").items()[0].at("name").as_str(), Some("k"));
        assert_eq!(
            j.at("sources").items()[0].at("kind").as_str(),
            Some("litellm-key")
        );
        assert!(j.at("fleet").at("carries").f() >= 0.0);
        let keys: Vec<&str> = match &j {
            Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
            _ => vec![],
        };
        assert_eq!(keys, ["pick", "why", "accounts", "sources", "fleet"]);
    }

    #[test]
    fn a_refused_row_keeps_its_reasons_and_adds_its_own() {
        let mut r = v(&refused("a", 1, r#"["pace"]"#, "pace", "over"));
        refuse(&mut r, "route", "spent".into());
        assert_eq!(r.at("room").at("ok"), &Value::Bool(false));
        assert_eq!(r.at("room").at("reason").as_str(), Some("route"));
        assert_eq!(strings(r.at("room").at("reasons")), ["pace", "route"]);
        assert_eq!(r.at("room").at("why").as_str(), Some("spent"));
        let mut ok = v(&ok_row("a", 1, ""));
        refuse(&mut ok, "route", "w".into());
        assert_eq!(strings(ok.at("room").at("reasons")), ["route"]);
    }

    #[test]
    fn a_source_sentence_is_its_room_or_its_why() {
        let mut r = v(&ok_row("k", 1, ""));
        assert_eq!(room_sentence(&r), "k: room, 40% of its window used");
        assert_eq!(room_exit(&r), 0);
        r.put("usd_used", Value::Num(1.234));
        r.put("usd_max", Value::Num(5.0));
        r.put("rpd", Value::Num(100.0));
        r.put("rpd_used", Value::Num(7.0));
        assert_eq!(
            room_sentence(&r),
            "k: room, 40% of its window used ($1.23 of $5), 7 of its rpd 100 requests today"
        );
        let n = v(&refused(
            "k",
            1,
            r#"["unread"]"#,
            "unread",
            "cannot be read",
        ));
        assert_eq!(room_sentence(&n), "k: cannot be read");
        assert_eq!(room_exit(&n), 2);
        let p = v(&refused("k", 1, r#"["pace"]"#, "pace", "over"));
        assert_eq!(room_exit(&p), 1);
    }

    #[test]
    fn check_usage_names_the_accounts_it_cannot_read() {
        let mut bad = v(&ok_row("b", 2, ""));
        bad.put("state", Value::Str("unread".into()));
        assert_eq!(
            check_usage(&[v(&ok_row("a", 1, "")), bad.clone()]),
            ("cannot read usage of b".into(), 1)
        );
        assert_eq!(
            check_usage(&[v(&ok_row("a", 1, ""))]),
            ("usage read on 1 accounts".into(), 0)
        );
    }

    fn source(name: &str, reasons: &str, alert: bool, state: &str) -> Value {
        let mut r = v(&refused(name, 1, reasons, "pace", "over"));
        r.put("kind", Value::Str("codex".into()));
        r.put("alert", Value::Bool(alert));
        r.put("state", Value::Str(state.into()));
        r
    }

    #[test]
    fn check_pace_trips_on_unread_over_pace_and_a_pool_that_runs_out() {
        assert_eq!(check_pace(&[], NOW, 4.0), ("no sources read".into(), 1));
        let ok = source("x", "[]", true, "ok");
        assert_eq!(
            check_pace(std::slice::from_ref(&ok), NOW, 4.0),
            ("every source on pace (1 sources)".into(), 0)
        );
        let over = source("y", r#"["pace","reserve","committed"]"#, true, "ok");
        let un = source("z", "[]", true, "unread");
        let quiet = source("q", r#"["pace"]"#, false, "ok");
        assert_eq!(
            check_pace(&[ok, over, un, quiet], NOW, 4.0),
            ("unread: z; over pace: y pace+reserve".into(), 1)
        );
    }

    #[test]
    fn check_underuse_finds_a_plan_that_loses_its_week_at_the_reset() {
        let mut r = source("codex", "[]", true, "ok");
        r.put("paced", Value::Bool(true));
        r.put("week_used", Value::Num(20.5));
        r.put("week_gone", Value::Num(80.0));
        r.put("resets", Value::Num(NOW as f64 + 5.0 * 3600.0 + 60.0));
        let want = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            check_underuse(std::slice::from_ref(&r), NOW, 12.0, 30.0, &[]),
            (
                "under-used near its reset: codex 20% used, 80% of its week gone, resets in 5h"
                    .into(),
                1
            )
        );
        assert_eq!(
            check_underuse(std::slice::from_ref(&r), NOW, 4.0, 30.0, &[]),
            ("no source under-used near its reset (1 sources)".into(), 0)
        );
        assert_eq!(
            check_underuse(std::slice::from_ref(&r), NOW, 12.0, 30.0, &want(&["nope"])),
            ("not a paced source: nope".into(), 1)
        );
        assert_eq!(
            check_underuse(&[], NOW, 12.0, 30.0, &[]),
            ("no sources read".into(), 1)
        );
    }

    #[test]
    fn cost_rounds_each_session_to_the_cent_and_skips_one_with_no_id() {
        let answer = r#"{"status":"success","data":{"result":[
            {"metric":{"session_id":"s1"},"value":[1,"1.239"]},
            {"metric":{},"value":[1,"9"]},
            {"metric":{"session_id":"s2"},"value":[1,"0"]}]}}"#;
        assert_eq!(cost(answer).unwrap().to_json(), r#"{"s1":1.24,"s2":0}"#);
        assert_eq!(cost(r#"{"data":{"result":[]}}"#).unwrap().to_json(), "{}");
        assert!(cost("not json").is_none());
        assert!(cost(r#"{"status":"error"}"#).is_none());
    }

    #[test]
    fn the_model_ids_are_the_gateways_in_its_order() {
        assert_eq!(
            model_ids(r#"{"data":[{"id":"a"},{"id":"b"}]}"#),
            Some(vec!["a".into(), "b".into()])
        );
        assert_eq!(model_ids(r#"{"error":"x"}"#), None);
    }

    #[test]
    fn the_gateway_snapshot_copies_named_fields_only() {
        let teams = v(
            r#"{"teams":[{"team_id":"t1","team_alias":"ops","spend":1,"max_budget":9,
            "metadata":{"priority":"high","note":"n"},"secret":"x"}]}"#,
        );
        let keys = v(
            r#"{"keys":[{"key_alias":"k","team_id":"t1","spend":2,"models":null,"token":"sk-x",
            "blocked":null,"metadata":{"consumer":"hub"}},"junk"]}"#,
        );
        let routing = v(r#"{"aliases":{"a":"b"},"fallbacks":{"b":["c"]}}"#);
        let s = gateway_snapshot(&teams, &keys, &v("[]"), &routing, "http://g", "", 5.0).unwrap();
        assert_eq!(
            s.to_json(),
            r#"{"at":5,"url":"http://g","config":null,"teams":[{"alias":"ops","id":"t1","spend":1,"max_budget":9,"blocked":false,"budget_duration":null,"budget_reset_at":null,"priority":"high","note":"n"}],"keys":[{"alias":"k","team":"ops","spend":2,"max_budget":null,"blocked":false,"budget_duration":null,"budget_reset_at":null,"models":[],"consumer":"hub","priority":null,"note":null}],"sources":[],"aliases":{"a":"b"},"fallbacks":{"b":["c"]}}"#
        );
        assert!(!s.to_json().contains("sk-x"));
    }

    #[test]
    fn a_second_page_of_keys_is_refused() {
        let teams = v("[]");
        let more = v(r#"{"keys":[],"total_pages":2}"#);
        let counted = v(r#"{"keys":[{"key_alias":"k"}],"total_count":2}"#);
        for keys in [more, counted] {
            assert_eq!(
                gateway_snapshot(&teams, &keys, &v("[]"), &Value::Null, "u", "c", 1.0),
                Err(Refused::MoreKeys)
            );
        }
        let s = gateway_snapshot(&teams, &v("{}"), &v("[]"), &Value::Null, "u", "c", 1.0).unwrap();
        assert_eq!(s.at("config").as_str(), Some("c"));
        assert!(is_null(s.at("aliases")));
    }
}
