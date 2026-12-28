//! The usage row model: what the usage pass (fetch.rs) works out of one account's or source's
//! reading (sustain, on_pace, run_out, rank, room and its why), the parent fold laid over
//! the rows, and the Claude fleet sum the fleet line, `room --json`, `check pace` and the textfile
//! read. The readers that fill an `Inputs` (the usage endpoint, Codex, agy, the gateway, Prometheus)
//! are fetch.rs's; this is the one place the row's numbers and its verdict are written.
//!
//! Byte parity with the jq it replaced: keys in its order, `week_gone` and the clamp as awk's `%.6g`
//! printed them, `five_hour_resets` as fmt.sh's `JQ_EPOCH` read it, jq's `//` (null and false are
//! absent), and its `max_by`/`min` and `floor`/`ceil` on the numbers.

use super::report::strings;
use crate::clock;
use crate::json::{self, Value};

/// What bash hands one row: the strings its sources-file reader and its lives awk produced, the
/// reading, and the settings it owns (pace.conf, the machine-mode level).
pub struct Inputs {
    pub name: String,
    pub kind: String,
    pub dir: String,
    pub email: String,
    /// `ok` or `unread`.
    pub state: String,
    pub parent: String,
    pub max_live: String,
    pub alert: String,
    pub basis: String,
    pub run_usd: String,
    pub rpd: String,
    /// The unread claude row's cache mtime, empty otherwise.
    pub read_at: String,
    pub live: f64,
    pub working: f64,
    pub cost: f64,
    /// Dollars an email spent in 24h (an object), or null when Prometheus was not asked or not read.
    pub spend: Value,
    pub now: i64,
    /// The row's own reserve, else the conf's (not scaled by the machine-mode level).
    pub reserve: f64,
    pub rate: f64,
    /// Slack and reserve the room verdict judges by, scaled by the machine-mode level.
    pub slack: f64,
    pub room_reserve: f64,
    /// The window a reading without its own length has, seconds (the week the caller passes).
    pub week: i64,
    /// BURN_OVER_PCT, the allowance past what the week sustains before an account is committed.
    pub over: f64,
    /// The reading: the usage endpoint's shape, `{}` when unread.
    pub usage: Value,
    /// pace.FIRST_ACCOUNT names this account.
    pub first: bool,
}

/// How much past what the week sustains the working sessions may burn, as a factor: the one place
/// pace.BURN_OVER_PCT (the allowance in force, cli.rs's `Env` reads it) becomes it; empty is 0.
pub fn over_factor(pct: &str) -> Result<f64, String> {
    let pct = match pct.trim() {
        "" => 0.0,
        v => v
            .parse::<f64>()
            .map_err(|_| format!("pace.BURN_OVER_PCT is not a number: {v}"))?,
    };
    Ok(1.0 + pct / 100.0)
}

/// A number rounded to the six significant digits awk's `print` shows (`%.6g`), read back. Written for
/// the 0..100 week-gone range; a value outside it is not covered by the tests.
fn g6(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    format!("{x:.5e}").parse().unwrap_or(x)
}

/// A number held in a field the way jq's `num` read it: a number as it is, a numeric string parsed.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Str(s) => s.trim().parse().ok(),
        other => other.as_f64(),
    }
}

fn num_or_null(n: Option<f64>) -> Value {
    n.map_or(Value::Null, Value::Num)
}

/// A flag text as the row's `num` def read it: empty is null.
fn text_num(s: &str) -> Value {
    if s.is_empty() {
        return Value::Null;
    }
    s.trim().parse().map_or(Value::Null, Value::Num)
}

/// What `date -d "$resets" +%s` read of an ISO time (only this form: `date -d`'s epoch and zone-name forms read null): its fractional seconds (the usage headers and
/// Python's isoformat write them) are dropped, then the offset applies.
pub fn date_epoch(s: &str) -> Option<i64> {
    let s = s.trim();
    let head = s.get(..19)?;
    let rest = &s[19..];
    let rest = match rest.strip_prefix('.') {
        Some(frac) => {
            let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
            &frac[digits..]
        }
        None => rest,
    };
    clock::iso_epoch(&format!("{head}{rest}"))
}

/// fmt.sh's `JQ_EPOCH`: the first 19 characters as UTC, less the first `[+-]HH:?MM` found after them;
/// null when those are no date and time. An offset-less time reads as UTC.
pub fn jq_epoch(s: &str) -> Option<i64> {
    let head = s.get(..19)?;
    let rest = &s[19..];
    let t = clock::iso_epoch(&format!("{head}Z"))?;
    Some(t - offset_in(rest))
}

fn offset_in(rest: &str) -> i64 {
    let b = rest.as_bytes();
    for i in 0..b.len() {
        if b[i] != b'+' && b[i] != b'-' {
            continue;
        }
        let d = |j: usize| {
            b.get(j)
                .filter(|c| c.is_ascii_digit())
                .map(|c| (c - b'0') as i64)
        };
        let (Some(h1), Some(h2)) = (d(i + 1), d(i + 2)) else {
            continue;
        };
        let j = if b.get(i + 3) == Some(&b':') {
            i + 4
        } else {
            i + 3
        };
        let (Some(m1), Some(m2)) = (d(j), d(j + 1)) else {
            continue;
        };
        let secs = (h1 * 10 + h2) * 3600 + (m1 * 10 + m2) * 60;
        return if b[i] == b'-' { -secs } else { secs };
    }
    0
}

fn pts(n: f64) -> String {
    agent_core::fmt::counted(n.ceil().max(0.0) as usize, "point")
}

/// A value `jq`'s `//` keeps (neither null nor false nor empty here), else null.
fn kept(v: &Value) -> Value {
    if v.truthy() {
        v.clone()
    } else {
        Value::Null
    }
}

fn text_or_null(s: &str) -> Value {
    if s.is_empty() {
        Value::Null
    } else {
        Value::Str(s.to_string())
    }
}

/// The usage reading's numbers: week and 5 hour use, the week's reset and how much of it is gone.
fn calc_of(i: &Inputs, max_live: &Value) -> Calc {
    let seven = i.usage.at("seven_day");
    let used = Some(seven.at("utilization"))
        .filter(|v| v.truthy())
        .and_then(number);
    let resets = Some(seven.at("resets_at"))
        .filter(|v| v.truthy())
        .and_then(|v| date_epoch(&v.text()));
    let window = Some(i.usage.at("window"))
        .filter(|v| v.truthy())
        .and_then(number)
        .unwrap_or(i.week as f64);
    let paced = !matches!(i.usage.at("paced"), Value::Bool(false));
    let gone = match (resets, used) {
        (Some(r), Some(_)) if paced => {
            let start = r as f64 - window;
            let g = (i.now as f64 - start) * 100.0 / window;
            Some(g6(g.clamp(0.0, 100.0)))
        }
        _ => None,
    };
    let five = Some(i.usage.at("five_hour").at("utilization"))
        .filter(|v| v.truthy())
        .and_then(number);
    let five_resets = match i.usage.at("five_hour").at("resets_at") {
        Value::Str(s) if !s.is_empty() => jq_epoch(s),
        _ => None,
    };
    Calc {
        used,
        gone,
        resets,
        window,
        paced,
        five,
        five_resets,
        reached: i.usage.at("reached").truthy(),
        burn: i.cost * i.rate,
        live: i.live,
        working: i.working,
        max_live: number(max_live),
        now: i.now as f64,
        over: i.over,
    }
}

/// One row, keys in the order the readers of the usage rows have always had them.
pub fn row(i: &Inputs) -> Value {
    let max_live = text_num(&i.max_live);
    let r = calc_of(i, &max_live);
    let sustain = r.sustain();
    let room = r.room(i.slack, i.room_reserve, i.state == "unread");
    let why = r.why(&room, i.slack, i.room_reserve, &i.basis);
    let mut room = room.value(i.slack, i.room_reserve);
    room.put("why", Value::Str(why));
    let usd_24h = if i.email.is_empty() || matches!(i.spend, Value::Null) {
        Value::Null
    } else {
        i.spend.or(&i.email, &Value::Num(0.0)).clone()
    };
    let at = |t: Option<i64>| t.map_or(Value::Null, |t| Value::Num(t as f64));
    Value::obj(vec![
        ("name", Value::Str(i.name.clone())),
        ("kind", Value::Str(i.kind.clone())),
        ("dir", Value::Str(i.dir.clone())),
        ("email", Value::Str(i.email.clone())),
        ("state", Value::Str(i.state.clone())),
        ("paced", Value::Bool(r.paced)),
        ("window", Value::Num(r.window)),
        ("reserve", Value::Num(i.room_reserve)),
        ("plan", kept(i.usage.at("plan"))),
        ("reached", Value::Bool(r.reached)),
        ("parent", text_or_null(&i.parent)),
        ("alert", Value::Bool(i.alert != "off")),
        ("max_live", max_live),
        ("max_live_basis", text_or_null(&i.basis)),
        ("run_usd", text_num(&i.run_usd)),
        ("rpd", text_num(&i.rpd)),
        ("usd_used", kept(i.usage.at("usd_used"))),
        ("usd_max", kept(i.usage.at("usd_max"))),
        ("five_hour", num_or_null(r.five)),
        ("five_hour_resets", at(r.five_resets)),
        ("week_used", num_or_null(r.used)),
        ("week_gone", num_or_null(r.gone)),
        ("resets", at(r.resets)),
        ("read_at", text_num(&i.read_at)),
        ("live", Value::Num(i.live)),
        ("working", Value::Num(i.working)),
        ("working_cost", Value::Num(i.cost)),
        ("burn", Value::Num(r.burn)),
        ("rate", Value::Num(i.rate)),
        ("usd_24h", usd_24h),
        (
            "sustain",
            if r.used.is_none() || !r.paced {
                Value::Null
            } else {
                Value::Num(sustain)
            },
        ),
        ("run_out", r.run_out().map_or(Value::Null, Value::Num)),
        ("on_pace_idle", num_or_null(r.on_pace(0.0, i.slack))),
        ("on_pace_burn", num_or_null(r.on_pace(r.burn, i.slack))),
        ("rank", Value::Num(r.rank(i.reserve, i.first))),
        ("room", room),
    ])
}

/// The numbers a row's verdict and times are worked from.
struct Calc {
    used: Option<f64>,
    gone: Option<f64>,
    resets: Option<i64>,
    window: f64,
    paced: bool,
    five: Option<f64>,
    five_resets: Option<i64>,
    reached: bool,
    burn: f64,
    live: f64,
    working: f64,
    max_live: Option<f64>,
    now: f64,
    over: f64,
}

struct Room {
    reasons: Vec<&'static str>,
    over_points: f64,
    headroom: Value,
    capped: bool,
}

impl Room {
    fn value(&self, slack: f64, reserve: f64) -> Value {
        Value::obj(vec![
            ("ok", Value::Bool(self.reasons.is_empty())),
            (
                "reason",
                Value::Str(self.reasons.first().copied().unwrap_or("ok").into()),
            ),
            (
                "reasons",
                Value::Arr(
                    self.reasons
                        .iter()
                        .map(|r| Value::Str((*r).into()))
                        .collect(),
                ),
            ),
            ("over_points", Value::Num(self.over_points)),
            ("headroom_points", self.headroom.clone()),
            ("capped", Value::Bool(self.capped)),
            ("slack", Value::Num(slack)),
            ("reserve", Value::Num(reserve)),
        ])
    }
}

impl Calc {
    /// Points an hour the rest of the week can carry to the reset, landing at 100% on it.
    fn sustain(&self) -> f64 {
        let hours = match self.resets {
            None => self.window / 3600.0,
            Some(r) => ((r as f64 - self.now) / 3600.0).max(0.1),
        };
        (100.0 - self.used.unwrap_or(0.0)) / hours
    }

    /// When used falls back to the week gone plus the slack: now when it already has, else when the
    /// clock catches up at this burn; null when that is after the reset.
    fn on_pace(&self, b: f64, slack: f64) -> Option<f64> {
        let (used, gone) = (self.used?, self.gone?);
        if used <= gone + slack {
            return Some(self.now);
        }
        let g = (100.0 * 3600.0 / self.window) - b;
        if g <= 0.0 {
            return None;
        }
        let t = (self.now + (used - gone - slack) / g * 3600.0).floor();
        match self.resets {
            Some(r) if t >= r as f64 => None,
            _ => Some(t),
        }
    }

    /// When the working sessions empty the window at their burn now; null with no burn, or when it
    /// lasts to the reset.
    fn run_out(&self) -> Option<f64> {
        let (used, resets) = (self.used?, self.resets?);
        if !self.paced || self.burn <= 0.0 {
            return None;
        }
        let t = (self.now + (100.0 - used) / self.burn * 3600.0).floor();
        (t < resets as f64).then_some(t)
    }

    /// Lower is better: the account whose remainder would otherwise be lost at its reset first; a
    /// 5h window near full last. `reserve` is the row's own, not the machine-mode level's. The
    /// `first` account (pace.FIRST_ACCOUNT) goes ahead of every other, whose rank is above 0, until
    /// its week or 5h window reaches the reserve, or its plan refuses calls.
    fn rank(&self, reserve: f64, first: bool) -> f64 {
        let u = self.used.unwrap_or(0.0);
        if first && !self.reached && u.max(self.five.unwrap_or(0.0)) < 100.0 - reserve {
            return 0.0;
        }
        let carry = self.sustain();
        let base = if u >= 100.0 {
            1e9
        } else if carry > self.burn {
            (1.0 / (carry - self.burn)).min(999.0)
        } else {
            1e3 + self.burn / (100.0 - u)
        };
        base + if self.five.unwrap_or(0.0) >= 100.0 - reserve {
            1e6
        } else {
            0.0
        }
    }

    /// The verdict on an automatic start, the one place the rule is written. `reasons` lists every
    /// refusal in this order: unread, capped, reserve, pace, five_hour, committed, max_live.
    fn room(&self, slack: f64, reserve: f64, unread: bool) -> Room {
        let g = self.gone.unwrap_or(0.0);
        let f = self.five.unwrap_or(0.0);
        let mut no: Vec<&'static str> = Vec::new();
        if unread {
            no.push("unread");
        } else {
            let u = self.used;
            if u.is_some_and(|u| u >= 100.0) || self.reached {
                no.push("capped");
            }
            if u.is_some_and(|u| u >= 100.0 - reserve && u < 100.0) {
                no.push("reserve");
            }
            if self.paced && u.is_some_and(|u| u > g + slack) {
                no.push("pace");
            }
            if f >= 100.0 - reserve {
                no.push("five_hour");
            }
            if self.paced && self.sustain() * self.over <= self.burn {
                no.push("committed");
            }
            if self.max_live.is_some_and(|m| self.live >= m) {
                no.push("max_live");
            }
        }
        let over_points = match self.used {
            Some(u) if self.paced => (u - g - slack).max(0.0),
            _ => 0.0,
        };
        let headroom = match self.used {
            None => Value::Null,
            Some(u) if self.paced => Value::Num(g + slack - u),
            Some(u) => Value::Num(100.0 - reserve - u),
        };
        Room {
            reasons: no,
            over_points,
            headroom,
            capped: self.used.unwrap_or(0.0) >= 100.0 || f >= 100.0 || self.reached,
        }
    }

    /// The first refusal in a sentence, for every reader that says it; "it has room" when none.
    fn why(&self, r: &Room, slack: f64, reserve: f64, basis: &str) -> String {
        let floor = |n: f64| json::num(n.floor());
        let used = self.used.unwrap_or(0.0);
        match r.reasons.first().copied().unwrap_or("ok") {
            "unread" => "its usage cannot be read".into(),
            "capped" => "out of its week".into(),
            "reserve" => format!(
                "{}% of its week used, inside the last {}% kept for the human",
                floor(used),
                json::num(reserve)
            ),
            "pace" => format!(
                "{} over its weekly pace ({}% used, {}% of its week gone, {} of slack)",
                pts(r.over_points),
                floor(used),
                floor(self.gone.unwrap_or(0.0)),
                pts(slack)
            ),
            "five_hour" => {
                let f = self.five.unwrap_or(0.0);
                if f >= 100.0 {
                    "its 5h window is spent".into()
                } else {
                    format!("its 5h window at {}%", floor(f))
                }
            }
            "committed" => format!(
                "its {} working sessions use the rest of its week before the reset",
                json::num(self.working)
            ),
            "max_live" => format!(
                "its {} live sessions are all it takes ({basis})",
                json::num(self.live)
            ),
            _ => "it has room".into(),
        }
    }
}

fn room_mut(row: &mut Value) -> Option<&mut Value> {
    match row {
        Value::Obj(kv) => kv.iter_mut().find(|(k, _)| k == "room").map(|(_, v)| v),
        _ => None,
    }
}

/// The room's refusals replaced, its verdict following them: never ok, the first one its reason.
fn set_reasons(row: &mut Value, reasons: Vec<String>) {
    let Some(room) = room_mut(row) else { return };
    let reason = reasons.first().cloned().unwrap_or_else(|| "ok".into());
    room.put(
        "reasons",
        Value::Arr(reasons.into_iter().map(Value::Str).collect()),
    );
    room.put("ok", Value::Bool(false));
    room.put("reason", Value::Str(reason));
}

fn set_why(row: &mut Value, why: String) {
    if let Some(room) = room_mut(row) {
        room.put("why", Value::Str(why));
    }
}

/// The parent fold: a source whose parent pool is spent, unread or inside its reserve is refused
/// for `parent`, so one key of a pool has room only when the pool does. A parent that is no row is
/// named.
pub fn fold(rows: Vec<Value>) -> Vec<Value> {
    let reasons_of = |name: &str| -> Option<Vec<String>> {
        rows.iter()
            .rev()
            .find(|r| r.at("name").as_str() == Some(name))
            .map(|r| strings(r.at("room").at("reasons")))
    };
    let first = |s: &String| matches!(s.as_str(), "unread" | "capped" | "reserve");
    rows.iter()
        .map(|row| {
            let mut row = row.clone();
            let parent = row.at("parent").as_str().unwrap_or("").to_string();
            let own = strings(row.at("room").at("reasons"));
            let pool = reasons_of(&parent);
            if !parent.is_empty() && pool.is_none() {
                let mut reasons = vec!["parent".to_string()];
                reasons.extend(own.into_iter().filter(|s| s != "parent"));
                set_reasons(&mut row, reasons);
                set_why(
                    &mut row,
                    format!("its parent {parent} is not a source in the sources file"),
                );
            } else if pool.is_some_and(|p| p.iter().any(first)) {
                let mut reasons: Vec<String> = own.iter().filter(|s| first(s)).cloned().collect();
                reasons.push("parent".into());
                reasons.extend(own.iter().filter(|s| !first(s) && *s != "parent").cloned());
                let by_parent = reasons[0] == "parent";
                set_reasons(&mut row, reasons);
                if by_parent {
                    set_why(
                        &mut row,
                        format!("its pool {parent} is spent or inside its reserve"),
                    );
                }
            }
            row
        })
        .collect()
}

fn sum(it: impl Iterator<Item = f64>) -> f64 {
    it.fold(0.0, |a, b| a + b)
}

/// The Claude fleet sum: the accounts are one pool, since a session moves to any of them, and each
/// one's reset refills it. A step is the moment just before an account's reset: what the pool holds
/// then is every account's points left above its reserve, plus a full week (less the reserve) for
/// each account that reset before it. `keeps` is the steadiest burn the pool carries without going
/// into the reserve; `runs_out` is when this burn empties it into the reserve, null when it lasts
/// to the last reset; `spare` is how many more working Opus sessions it carries at the allowance.
pub fn fleet(rows: &[Value], now: i64, over: f64) -> Value {
    let now = now as f64;
    let c: Vec<&Value> = rows
        .iter()
        .filter(|r| r.at("kind").as_str() == Some("claude"))
        .collect();
    let a: Vec<&Value> = c
        .iter()
        .copied()
        .filter(|r| {
            r.at("state").as_str() == Some("ok")
                && !matches!(r.at("week_used"), Value::Null)
                && r.at("paced").truthy()
        })
        .collect();
    let p = pool_steps(&a, now);
    let burn = (!a.is_empty()).then(|| sum(a.iter().map(|r| r.at("burn").f())));
    let left = sum(p.iter().map(|s| s.left));
    let steps: Vec<(f64, f64)> = (0..p.len())
        .map(|k| (p[k].at, left + sum(p[..k].iter().map(|s| s.week))))
        .collect();
    let keeps = (!p.is_empty()).then(|| {
        let mut m = sum(p.iter().map(|s| s.week / s.hours));
        for (at, has) in steps.iter().filter(|(at, _)| *at > 0.0) {
            m = m.min(has / at);
        }
        m
    });
    let rate = c.first().map(|r| kept(r.at("rate")));
    let rate_n = rate.as_ref().map_or(0.0, Value::f);
    let spare = match (keeps, burn) {
        (Some(k), Some(b)) if rate_n > 0.0 => Some(((k * over - b) / rate_n).floor()),
        _ => None,
    };
    let runs_out = match burn {
        Some(b) if !p.is_empty() && b > 0.0 => steps
            .iter()
            .find(|(at, has)| has / b < *at)
            .map(|(_, has)| (now + has / b * 3600.0).floor()),
        _ => None,
    };
    let total = |key: &str| Value::Num(sum(c.iter().map(|r| r.at(key).f())));
    Value::obj(vec![
        ("live", total("live")),
        ("working", total("working")),
        ("working_cost", total("working_cost")),
        ("rows", Value::Arr(a.iter().map(|r| (*r).clone()).collect())),
        ("rate", rate.unwrap_or(Value::Null)),
        ("burn", num_or_null(burn)),
        ("keeps", num_or_null(keeps)),
        ("unread", Value::Arr(unread_of(&c))),
        ("allowed", num_or_null(keeps.map(|k| k * over))),
        ("spare", num_or_null(spare)),
        ("runs_out", num_or_null(runs_out)),
    ])
}

/// One account's reset in the pool: what it holds, a full week and hours to its reset.
struct Step {
    left: f64,
    week: f64,
    at: f64,
    hours: f64,
}

/// The pool's steps, soonest reset first. An account already past its reset counts as a full week
/// that resets again one window on.
fn pool_steps(a: &[&Value], now: f64) -> Vec<Step> {
    let mut p: Vec<Step> = Vec::new();
    for r in a.iter().filter(|r| !matches!(r.at("resets"), Value::Null)) {
        let at = (r.at("resets").f() - now) / 3600.0;
        let hours = r.at("window").f() / 3600.0;
        let w = 100.0 - r.at("reserve").f();
        p.push(if at > 0.0 {
            Step {
                left: (w - r.at("week_used").f()).max(0.0),
                week: w,
                at,
                hours,
            }
        } else {
            Step {
                left: w,
                week: w,
                at: at + hours,
                hours,
            }
        });
    }
    p.sort_by(|x, y| x.at.partial_cmp(&y.at).unwrap_or(std::cmp::Ordering::Equal));
    p
}

/// The Claude accounts with no reading yet, each with its working sessions and since when.
fn unread_of(c: &[&Value]) -> Vec<Value> {
    c.iter()
        .filter(|r| r.at("state").as_str() == Some("unread"))
        .map(|r| {
            Value::obj(vec![
                ("name", r.at("name").clone()),
                ("working", r.at("working").clone()),
                ("since", r.at("read_at").clone()),
            ])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn usage(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    fn inputs(usage: Value) -> Inputs {
        Inputs {
            name: "alt".into(),
            kind: "claude".into(),
            dir: "/d".into(),
            email: String::new(),
            state: "ok".into(),
            parent: String::new(),
            max_live: String::new(),
            alert: String::new(),
            basis: String::new(),
            run_usd: String::new(),
            rpd: String::new(),
            read_at: String::new(),
            live: 0.0,
            working: 0.0,
            cost: 0.0,
            spend: Value::Null,
            now: NOW,
            reserve: 10.0,
            rate: 1.0,
            slack: 5.0,
            room_reserve: 10.0,
            week: 604_800,
            over: 1.0,
            usage,
            first: false,
        }
    }

    /// A week that resets `left_h` hours from NOW, `used` percent spent.
    fn week(used: f64, left_h: i64) -> Value {
        let resets = clock::utc_z(NOW + left_h * 3600);
        usage(&format!(
            r#"{{"five_hour":{{"utilization":10,"resets_at":"{}"}},"seven_day":{{"utilization":{},"resets_at":"{}"}},"reached":false}}"#,
            clock::utc_z(NOW + 3600),
            json::num(used),
            resets.replace('Z', ".123456+00:00")
        ))
    }

    fn text(v: &Value, k: &str) -> String {
        v.at(k).to_json()
    }

    #[test]
    fn g6_is_awks_six_significant_digits() {
        assert_eq!(g6(0.0), 0.0);
        assert_eq!(g6(59.333333333), 59.3333);
        assert_eq!(g6(100.0), 100.0);
        assert_eq!(g6(0.123456789), 0.123457);
        assert_eq!(g6(1234567.0), 1_234_570.0);
    }

    #[test]
    fn date_epoch_drops_the_fraction_and_applies_the_offset() {
        assert_eq!(date_epoch("2026-12-10T00:00:00Z"), Some(1_796_860_800));
        assert_eq!(
            date_epoch("2026-12-10T00:00:00.123456+00:00"),
            Some(1_796_860_800)
        );
        assert_eq!(
            date_epoch("2026-12-10T01:00:00.5+01:00"),
            Some(1_796_860_800)
        );
        assert_eq!(date_epoch("nonsense"), None);
    }

    #[test]
    fn jq_epoch_reads_the_offset_wherever_it_follows() {
        assert_eq!(jq_epoch("2026-12-10T00:00:00Z"), Some(1_796_860_800));
        assert_eq!(jq_epoch("2026-12-10T01:00:00+0100"), Some(1_796_860_800));
        assert_eq!(
            jq_epoch("2026-12-10T01:00:00.999+01:00"),
            Some(1_796_860_800)
        );
        assert_eq!(jq_epoch("2026-12-09T23:00:00-01:00"), Some(1_796_860_800));
        assert_eq!(jq_epoch("2026-12-10T00:00:00"), Some(1_796_860_800));
        assert_eq!(jq_epoch("short"), None);
    }

    #[test]
    fn the_row_keeps_jq_key_order() {
        let keys: Vec<String> = match row(&inputs(week(20.0, 112))) {
            Value::Obj(kv) => kv.into_iter().map(|(k, _)| k).collect(),
            _ => vec![],
        };
        let want = "name kind dir email state paced window reserve plan reached parent alert \
            max_live max_live_basis run_usd rpd usd_used usd_max five_hour five_hour_resets \
            week_used week_gone resets read_at live working working_cost burn rate usd_24h \
            sustain run_out on_pace_idle on_pace_burn rank room";
        assert_eq!(keys.join(" "), want);
    }

    #[test]
    fn the_first_account_ranks_ahead_of_any_other_until_its_reserve() {
        let rank = |used, cost, first| {
            let mut i = inputs(week(used, 112));
            (i.first, i.cost) = (first, cost);
            row(&i).at("rank").f()
        };
        assert!(rank(0.0, 0.0, false) > 0.0);
        assert_eq!(rank(20.0, 0.0, true), 0.0);
        assert_eq!(
            rank(20.0, 50.0, true),
            0.0,
            "past what its week sustains, room judges it"
        );
        assert_eq!(
            rank(90.0, 0.0, true),
            rank(90.0, 0.0, false),
            "at its reserve of 10"
        );
        let mut i = inputs(week(20.0, 112));
        i.first = true;
        i.reserve = 95.0;
        assert!(row(&i).at("rank").f() > 0.0);
        i.reserve = 10.0;
        i.usage = usage(
            &week(20.0, 112)
                .to_json()
                .replace("\"reached\":false", "\"reached\":true"),
        );
        assert!(row(&i).at("rank").f() > 0.0, "a plan that refuses calls");
    }

    #[test]
    fn a_week_a_third_gone_and_a_fifth_used_has_room() {
        let r = row(&inputs(week(20.0, 112)));
        // 168 h week, 112 h left: 56 h gone is 33.3333%
        assert_eq!(text(&r, "week_gone"), "33.3333");
        assert_eq!(text(&r, "resets"), (NOW + 112 * 3600).to_string());
        assert_eq!(text(&r, "five_hour_resets"), (NOW + 3600).to_string());
        assert_eq!(
            text(&r, "alert"),
            "true",
            "a claude row has no alert field: not off"
        );
        assert_eq!(text(r.at("room"), "ok"), "true");
        assert_eq!(text(r.at("room"), "why"), "\"it has room\"");
        assert_eq!(text(&r, "on_pace_idle"), NOW.to_string());
        // 80 points over 112 h
        assert!((r.at("sustain").f() * 112.0 - 80.0).abs() < 1e-9);
    }

    #[test]
    fn a_week_past_its_pace_is_refused_and_says_by_how_much() {
        let r = row(&inputs(week(60.0, 112)));
        let room = r.at("room");
        assert_eq!(text(room, "reasons"), "[\"pace\"]");
        // 60 - 33.3333 - 5 = 21.6667 over: 22 points
        assert_eq!(
            text(room, "why"),
            "\"22 points over its weekly pace (60% used, 33% of its week gone, 5 points of slack)\""
        );
        assert!((room.at("over_points").f() - 21.6667).abs() < 1e-9);
        assert!((room.at("headroom_points").f() + 21.6667).abs() < 1e-9);
        // idle it is back on pace when the clock gains 21.6667 points at 100/168 an hour
        let t = r.at("on_pace_idle").f();
        assert_eq!(t, (NOW as f64 + 21.6667 / (100.0 / 168.0) * 3600.0).floor());
    }

    #[test]
    fn a_week_with_no_five_hour_window_is_still_paced() {
        // the shape read.rs gives a Pro rollout: the week alone, no 5h window
        let pro = |used: f64| {
            usage(&format!(
                r#"{{"plan":"prolite","five_hour":null,"seven_day":{{"utilization":{},"resets_at":"{}"}},"reached":false}}"#,
                json::num(used),
                clock::utc_z(NOW + 84 * 3600)
            ))
        };
        let r = row(&inputs(pro(30.0)));
        assert_eq!(text(&r, "five_hour"), "null");
        assert_eq!(text(&r, "week_used"), "30");
        assert_eq!(text(r.at("room"), "ok"), "true");
        // past its pace line (90 used, half the week gone) it is refused for pace, not let through
        let r = row(&inputs(pro(90.0)));
        assert_eq!(text(r.at("room"), "ok"), "false");
        assert!(text(r.at("room"), "reasons").contains("\"pace\""));
        // a 5h window with no week has no week reading
        let five = usage(&format!(
            r#"{{"five_hour":{{"utilization":20,"resets_at":"{}"}},"seven_day":null,"reached":false}}"#,
            clock::utc_z(NOW + 3600)
        ));
        let r = row(&inputs(five));
        assert_eq!(text(&r, "five_hour"), "20");
        assert_eq!(text(&r, "week_used"), "null");
    }

    #[test]
    fn the_reserve_the_week_the_five_hour_and_the_committed_burn_each_refuse_in_order() {
        let mut i = inputs(week(95.0, 100));
        i.cost = 2.0;
        i.working = 2.0;
        i.live = 3.0;
        i.max_live = "3".into();
        i.basis = "6 rpm over 2 a run".into();
        let r = row(&i);
        assert_eq!(
            text(r.at("room"), "reasons"),
            "[\"reserve\",\"pace\",\"committed\",\"max_live\"]"
        );
        assert_eq!(
            text(r.at("room"), "why"),
            "\"95% of its week used, inside the last 10% kept for the human\""
        );
        let mut i = inputs(week(100.0, 100));
        i.usage = usage(
            &i.usage
                .to_json()
                .replace("\"reached\":false", "\"reached\":true"),
        );
        let r = row(&i);
        assert!(text(r.at("room"), "reasons").starts_with("[\"capped\",\"pace\""));
        assert_eq!(text(r.at("room"), "capped"), "true");
        assert_eq!(text(&r, "rank"), "1000000000");
    }

    #[test]
    fn an_unread_row_is_one_reason_and_a_budget_has_no_pace() {
        let mut i = inputs(usage("{}"));
        i.state = "unread".into();
        i.read_at = "1799999000".into();
        let r = row(&i);
        assert_eq!(text(r.at("room"), "reasons"), "[\"unread\"]");
        assert_eq!(text(r.at("room"), "why"), "\"its usage cannot be read\"");
        assert_eq!(text(&r, "read_at"), "1799999000");
        assert_eq!(text(&r, "week_used"), "null");
        assert_eq!(text(&r, "sustain"), "null");
        assert_eq!(text(&r, "window"), "604800");
        let b = row(&inputs(usage(
            r#"{"seven_day":{"utilization":45.5,"resets_at":"2026-12-20T00:00:00Z"},"five_hour":null,"paced":false,"usd_used":9.1,"usd_max":20}"#,
        )));
        assert_eq!(text(&b, "paced"), "false");
        assert_eq!(text(&b, "week_gone"), "null");
        assert_eq!(text(&b, "usd_used"), "9.1");
        assert_eq!(text(b.at("room"), "over_points"), "0");
        assert_eq!(text(b.at("room"), "headroom_points"), "44.5");
        assert_eq!(text(b.at("room"), "ok"), "true");
    }

    #[test]
    fn a_utilization_written_with_a_fraction_of_zero_is_still_a_number() {
        let r = row(&inputs(usage(
            r#"{"five_hour":null,"seven_day":{"utilization":65.0}}"#,
        )));
        assert_eq!(text(&r, "week_used"), "65");
        assert_eq!(text(r.at("room"), "reason"), "\"pace\"");
    }

    #[test]
    fn the_spend_rides_an_email_and_the_strings_bash_passed_become_numbers() {
        let mut i = inputs(week(20.0, 112));
        i.email = "a@b.c".into();
        i.spend = usage(r#"{"a@b.c":1.5}"#);
        i.run_usd = "0.5".into();
        i.rpd = "100".into();
        i.parent = "pool".into();
        i.alert = "on".into();
        let r = row(&i);
        assert_eq!(text(&r, "usd_24h"), "1.5");
        assert_eq!(text(&r, "run_usd"), "0.5");
        assert_eq!(text(&r, "rpd"), "100");
        assert_eq!(text(&r, "parent"), "\"pool\"");
        assert_eq!(text(&r, "alert"), "true");
        i.email = "other@b.c".into();
        assert_eq!(text(&row(&i), "usd_24h"), "0");
    }

    #[test]
    fn run_out_is_null_past_the_reset_and_a_time_inside_it() {
        let mut i = inputs(week(50.0, 10));
        i.cost = 1.0;
        i.working = 1.0;
        i.rate = 10.0; // 10 points an hour: 5 hours to empty, 10 to the reset
        let r = row(&i);
        assert_eq!(text(&r, "run_out"), (NOW + 5 * 3600).to_string());
        i.rate = 1.0;
        assert_eq!(text(&row(&i), "run_out"), "null");
    }

    fn pool(parent_reasons: &str, child_reasons: &str, parent: &str) -> Vec<Value> {
        vec![
            usage(&format!(
                r#"{{"name":"pool","room":{{"ok":false,"reason":"x","reasons":{parent_reasons}}}}}"#
            )),
            usage(&format!(
                r#"{{"name":"key","parent":{parent},"room":{{"ok":true,"reason":"ok","reasons":{child_reasons},"why":"it has room"}}}}"#
            )),
        ]
    }

    #[test]
    fn a_spent_pool_refuses_its_keys_for_parent_after_the_first_group() {
        let rows = fold(pool("[\"reserve\"]", "[\"pace\"]", "\"pool\""));
        let room = rows[1].at("room");
        assert_eq!(text(room, "reasons"), "[\"parent\",\"pace\"]");
        assert_eq!(text(room, "reason"), "\"parent\"");
        assert_eq!(text(room, "ok"), "false");
        assert_eq!(
            text(room, "why"),
            "\"its pool pool is spent or inside its reserve\""
        );
        let rows = fold(pool("[\"capped\"]", "[\"unread\",\"pace\"]", "\"pool\""));
        let room = rows[1].at("room");
        assert_eq!(text(room, "reasons"), "[\"unread\",\"parent\",\"pace\"]");
        assert_eq!(text(room, "why"), "\"it has room\"", "its own why stays");
        // a pool with only pace left is not spent
        let rows = fold(pool("[\"pace\"]", "[]", "\"pool\""));
        assert_eq!(text(rows[1].at("room"), "ok"), "true");
        assert_eq!(text(&rows[0], "name"), "\"pool\"");
    }

    #[test]
    fn a_parent_that_is_no_row_is_named() {
        let rows = fold(pool("[]", "[\"pace\"]", "\"ghost\""));
        let room = rows[1].at("room");
        assert_eq!(text(room, "reasons"), "[\"parent\",\"pace\"]");
        assert_eq!(
            text(room, "why"),
            "\"its parent ghost is not a source in the sources file\""
        );
        let rows = fold(pool("[]", "[]", "null"));
        assert_eq!(text(rows[1].at("room"), "ok"), "true");
    }

    fn claude(name: &str, used: f64, left_h: i64, burn: f64, live: f64, state: &str) -> Value {
        let mut i = inputs(week(used, left_h));
        i.name = name.into();
        i.live = live;
        i.working = live;
        i.cost = live;
        i.rate = if live > 0.0 { burn / live } else { 1.0 };
        i.state = state.into();
        row(&i)
    }

    #[test]
    fn the_pool_keeps_what_every_week_carries_and_runs_out_when_the_burn_empties_it() {
        // two accounts, 168 h weeks, reserve 10: each carries 90 points; one resets in 100 h at 40%
        // used (50 left), the other in 150 h at 10% used (80 left)
        let cool = vec![
            claude("a", 40.0, 100, 0.3, 1.0, "ok"),
            claude("b", 10.0, 150, 0.2, 1.0, "ok"),
        ];
        let f = fleet(&cool, NOW, 1.0);
        assert_eq!(text(&f, "live"), "2");
        assert!((f.at("burn").f() - 0.5).abs() < 1e-9);
        // steps: a at 100 h holds 130; b at 150 h holds 130 + 90; the weeks give 90/168 each
        let keeps = f.at("keeps").f();
        let want = (90.0f64 / 168.0 * 2.0)
            .min(130.0 / 100.0)
            .min(220.0 / 150.0);
        assert!((keeps - want).abs() < 1e-9, "{keeps} vs {want}");
        assert_eq!(text(&f, "runs_out"), "null", "0.5/h lasts past both resets");
        let hot = vec![
            claude("a", 40.0, 100, 20.0, 1.0, "ok"),
            claude("b", 10.0, 150, 10.0, 1.0, "ok"),
        ];
        let f = fleet(&hot, NOW, 1.0);
        // 30/h: the 130 points held at a's reset 100 h away last 4.33 h
        assert_eq!(
            f.at("runs_out").f(),
            (NOW as f64 + 130.0 / 30.0 * 3600.0).floor()
        );
        assert_eq!(text(&f, "rate"), "20", "the first account's rate");
        assert_eq!(
            f.at("spare").f(),
            ((f.at("keeps").f() - 30.0) / 20.0).floor()
        );
    }

    #[test]
    fn an_unread_account_is_named_and_a_non_claude_row_is_not_summed() {
        let mut un = inputs(usage("{}"));
        un.name = "gone".into();
        un.state = "unread".into();
        un.read_at = "1799990000".into();
        un.live = 2.0;
        un.working = 2.0;
        let mut src = inputs(week(20.0, 100));
        src.kind = "codex".into();
        src.live = 9.0;
        let rows = vec![claude("a", 20.0, 100, 1.0, 1.0, "ok"), row(&un), row(&src)];
        let f = fleet(&rows, NOW, 1.0);
        assert_eq!(text(&f, "live"), "3");
        assert_eq!(
            text(&f, "unread"),
            "[{\"name\":\"gone\",\"working\":2,\"since\":1799990000}]"
        );
        assert_eq!(f.at("rows").items().len(), 1);
        let none = fleet(&[], NOW, 1.0);
        assert_eq!(text(&none, "burn"), "null");
        assert_eq!(text(&none, "keeps"), "null");
        assert_eq!(text(&none, "rate"), "null");
        assert_eq!(text(&none, "spare"), "null");
        assert_eq!(text(&none, "live"), "0");
    }
}
