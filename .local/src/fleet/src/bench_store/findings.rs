//! The findings store as a reader reads it: the finding_* bars and which findings are open now.
//! fleet-bench's rules (bench/findings.rs) write the rows; its verbs and the shepherd's due lines
//! read them here.

use super::{bench_dir, kv_json, now, stored};
use crate::clock;
use crate::json::{self, Value};
use crate::queue::add::env;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

pub(crate) fn num_of(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// jq's comparison of a value with a number (`.epoch > $t` and the like).
pub(crate) fn vs_num(v: &Value, x: f64) -> Ordering {
    json::cmp(v, &Value::Num(x))
}

/// The finding_* bars before kpi-thresholds: finding_live_floor is one session for the 2h, less one
/// missed sampler tick (11 of 12 samples). Starting points set from the 10-29 replay; a
/// kpi-thresholds `finding_<name>=<number>` line overrides any of them.
pub const DEFAULTS: &str = r#"{"finding_pool_wait_s":3600,"finding_pool_idle_share":0.75,"finding_pool_admitted_share":0.5,"finding_merge_ratio":0.5,"finding_demand_ratio":0.7,"finding_merge_floor_h":2,"finding_live_floor":0.9,"finding_host_load_per_core":2,"finding_clear_min":60,"finding_human_after_min":60}"#;

/// The finding_* bars: DEFAULTS under kpi-thresholds, as `finding_limits` prints them.
pub struct Limits {
    pub(crate) pool_wait_s: f64,
    pub(crate) pool_idle_share: f64,
    pub(crate) pool_admitted_share: f64,
    pub(crate) merge_ratio: f64,
    pub(crate) demand_ratio: f64,
    pub(crate) merge_floor_h: f64,
    pub(crate) live_floor: f64,
    pub(crate) host_load_per_core: f64,
    pub(crate) clear_min: f64,
    pub(crate) human_after_min: f64,
}

impl Limits {
    pub fn parse(s: &str) -> Result<Limits, String> {
        Limits::of(&json::parse(s).ok_or("--limits is not JSON")?)
    }

    /// The bars of a `limits` object; Err names the first that is no number.
    pub fn of(v: &Value) -> Result<Limits, String> {
        let f = |k: &str| {
            num_of(v.at(&format!("finding_{k}")))
                .ok_or(format!("--limits has no number finding_{k}"))
        };
        Ok(Limits {
            pool_wait_s: f("pool_wait_s")?,
            pool_idle_share: f("pool_idle_share")?,
            pool_admitted_share: f("pool_admitted_share")?,
            merge_ratio: f("merge_ratio")?,
            demand_ratio: f("demand_ratio")?,
            merge_floor_h: f("merge_floor_h")?,
            live_floor: f("live_floor")?,
            host_load_per_core: f("host_load_per_core")?,
            clear_min: f("clear_min")?,
            human_after_min: f("human_after_min")?,
        })
    }

    /// `$l.finding_clear_min * 60`: how long a finding outlives its last firing.
    pub(crate) fn clear_s(&self) -> f64 {
        self.clear_min * 60.0
    }
}

/// finding_limits: DEFAULTS with each `finding_<a-z_>=<number>` line of `kpi` (kpi_lines' text of
/// kpi-thresholds) over it, in the default's place or after them; a value that is no number (null in
/// kv_json) keeps the default.
pub fn kpi_limits(kpi: &str) -> Value {
    let bar = |l: &&str| {
        let key = l.split('=').next().unwrap_or_default();
        l.contains('=')
            && key.strip_prefix("finding_").is_some_and(|n| {
                !n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            })
    };
    let lines: String = kpi
        .split('\n')
        .filter(bar)
        .map(|l| format!("{l}\n"))
        .collect();
    let mut out = json::parse(DEFAULTS).expect("DEFAULTS is JSON");
    for (k, v) in kv_json(&lines).entries() {
        if *v != Value::Null {
            out.put(k, v.clone());
        }
    }
    out
}

fn kpi_file() -> PathBuf {
    env("KPI_THRESHOLDS").map_or_else(
        || {
            let home = env("HOME").unwrap_or_default();
            Path::new(&home).join(".config/agentctl/kpi-thresholds")
        },
        PathBuf::from,
    )
}

/// The finding_* bars over the kpi-thresholds file `file`: its bars with their live kpi.<name>
/// overrides laid in (settings' kpi_lines), over DEFAULTS. An unreadable file is no
/// override; a settings layer that cannot be read is said and is none.
pub fn kpi_limits_at(file: &Path) -> Value {
    let kpi = if std::fs::File::open(file).is_err() {
        String::new()
    } else {
        crate::front::settings()
            .and_then(|s| s.kpi_lines(file))
            .unwrap_or_else(|e| {
                agent_core::settings::say("fleet-bench", &e);
                String::new()
            })
    };
    kpi_limits(&kpi)
}

pub(crate) fn limits() -> Result<Limits, String> {
    Limits::of(&kpi_limits_at(&kpi_file()))
}

/// The findings open now, worst class first, and the line that says the list is not current (None
/// when it is). Err when the store cannot be read, which is no healthy read.
pub fn open_now() -> Result<(Vec<Value>, Option<String>), String> {
    let (t, dir) = (now()?, bench_dir());
    let last = std::fs::read_to_string(dir.join("findings.last")).ok();
    let last = last.and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let store = stored(&dir.join("findings.jsonl"))?;
    let l = limits()?;
    Ok((open(&store, t, &l), stale(t, last, &l)))
}

/// The newest row of each `[rule, scope]` among `rows`, in jq's `group_by` order (the last of
/// equal epochs, as `max_by` keeps it).
pub(crate) fn newest_each<'a>(rows: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    // `[.rule, .scope]` compared as jq compares the pair, without building it
    let key = |a: &Value, b: &Value| {
        json::cmp(a.at("rule"), b.at("rule")).then_with(|| json::cmp(a.at("scope"), b.at("scope")))
    };
    let mut rs: Vec<&Value> = rows.collect();
    rs.sort_by(|a, b| key(a, b));
    let mut out: Vec<&Value> = Vec::new();
    for r in rs {
        match out.last_mut() {
            Some(last) if key(last, r).is_eq() => {
                if json::cmp(r.at("epoch"), last.at("epoch")).is_ge() {
                    *last = r;
                }
            }
            _ => out.push(r),
        }
    }
    out
}

/// The line that says a store nobody has evaluated since `last` (findings.last, 0 for never) is not
/// current, because its emptiness is not health; None while the last pass is inside the clear window.
pub fn stale(t: i64, last: i64, l: &Limits) -> Option<String> {
    if t - last <= l.clear_s().floor() as i64 {
        return None;
    }
    let since = if last == 0 {
        "ever".to_string()
    } else {
        clock::local_hm(last)
    };
    Some(format!(
        "no evaluation since {since}, so this list is not current"
    ))
}

/// findings_open: the newest row of each finding still inside its episode, worst class first.
pub fn open(store: &[Value], t: i64, l: &Limits) -> Vec<Value> {
    let tf = t as f64;
    let mut rows: Vec<&Value> =
        newest_each(store.iter().filter(|r| vs_num(r.at("epoch"), tf).is_le()))
            .into_iter()
            .filter(|r| num_of(r.at("epoch")).is_some_and(|e| tf - e <= l.clear_s()))
            .collect();
    let rank = |r: &Value| {
        let class = match r.at("decision_class").as_str() {
            Some("human") => Value::Num(0.0),
            Some("shepherd") => Value::Num(1.0),
            Some("report") => Value::Num(2.0),
            _ => Value::Null,
        };
        Value::Arr(vec![class, r.at("episode").clone()])
    };
    rows.sort_by(|a, b| json::cmp(&rank(a), &rank(b)));
    rows.into_iter().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000;

    fn v(s: &str) -> Value {
        json::parse(s).expect("a test row")
    }

    fn lim() -> Limits {
        Limits::parse(DEFAULTS).expect("the defaults")
    }

    fn rule_scopes(rows: &[Value]) -> Vec<String> {
        rows.iter()
            .map(|r| format!("{} {}", r.at("rule").text(), r.at("scope").text()))
            .collect()
    }

    #[test]
    fn kpi_limits_lay_each_finding_line_that_is_a_number_over_the_defaults() {
        let kpi = "finding_clear_min=30\nfinding_demand_ratio=x\nfinding_a1=3\nfinding_=1\n\
                   finding_new=1\nother_bar=5\nfinding_human_after_min\nfinding_merge_ratio=0.25=9\n";
        let l = kpi_limits(kpi);
        assert_eq!(l.at("finding_clear_min"), &Value::Num(30.0));
        assert_eq!(l.at("finding_demand_ratio"), &Value::Num(0.7), "no number");
        assert_eq!(
            l.at("finding_merge_ratio"),
            &Value::Num(0.25),
            "a second = dropped"
        );
        assert_eq!(l.at("finding_new"), &Value::Num(1.0));
        assert_eq!(l.at("finding_human_after_min"), &Value::Num(60.0), "no =");
        for k in ["finding_a1", "finding_", "other_bar"] {
            assert_eq!(l.at(k), &Value::Null, "{k} is no finding bar");
        }
        let keys: Vec<&str> = l.entries().iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys[8], "finding_clear_min",
            "an override keeps the default's place"
        );
        assert_eq!(
            keys[10], "finding_new",
            "a new bar comes after the defaults"
        );
        assert_eq!(kpi_limits("").to_json(), v(DEFAULTS).to_json());
        assert!(
            Limits::of(&kpi_limits("")).is_ok(),
            "the defaults hold every bar"
        );
        assert!(Limits::parse("{}").is_err(), "a missing bar fails");
    }

    #[test]
    fn open_lists_the_newest_row_of_each_live_finding_worst_class_first() {
        let store = [
            v(
                r#"{"epoch":1799999000,"rule":"throughput-drop","scope":"p","decision_class":"report","episode":1799990000}"#,
            ),
            v(
                r#"{"epoch":1799998000,"rule":"starved","scope":"pool:a","decision_class":"shepherd","episode":1799998000}"#,
            ),
            v(
                r#"{"epoch":1799999400,"rule":"starved","scope":"pool:a","decision_class":"human","episode":1799998000}"#,
            ),
            v(
                r#"{"epoch":1799990000,"rule":"starved","scope":"pool:old","decision_class":"human","episode":1799990000}"#,
            ),
            v(
                r#"{"epoch":1800000600,"rule":"starved","scope":"pool:later","decision_class":"human","episode":1800000600}"#,
            ),
        ];
        let r = open(&store, T, &lim());
        assert_eq!(rule_scopes(&r), ["starved pool:a", "throughput-drop p"]);
        assert_eq!(
            r[0].at("decision_class").as_str(),
            Some("human"),
            "the newest row of pool:a"
        );
    }

    #[test]
    fn a_store_unevaluated_past_the_clear_window_is_not_current() {
        let say = |last: i64| stale(T, last, &lim());
        assert_eq!(
            say(0).as_deref(),
            Some("no evaluation since ever, so this list is not current")
        );
        let since = clock::local_hm(T - 3601);
        assert_eq!(
            say(T - 3601),
            Some(format!(
                "no evaluation since {since}, so this list is not current"
            ))
        );
        assert_eq!(say(T - 3600), None, "an hour is inside the clear window");
    }
}
