//! `fleet-bench forecast` on the Sessions tab (the retired Forecast tab's content): each
//! session's schedule row is its ETA and its phase timeline is its detail pane. The band, the
//! burn-up (`fleet-bench flow`) and the baseline (`fleet-bench vs`) were Log's Forecast section
//! until P5 of after-teh-kblab-refafotdc-cached-teacup.md; the CLI prints them. Every number comes
//! from fleet-bench; this only lays them out.

use std::process::{Command, Stdio};

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::fit::clip_line;
use crate::fmt::{clock, Palette};
use agent_core::fmt::dur_secs;

pub const BIN: &str = "fleet-bench";

/// One read of `fleet-bench forecast --json`, or why it gave no JSON.
pub struct Forecast {
    pub forecast: Result<Value, String>,
}

impl Forecast {
    pub fn read() -> Forecast {
        Forecast::read_with(BIN)
    }

    pub fn read_with(bin: &str) -> Forecast {
        Forecast {
            forecast: run(bin, &["forecast", "--json"]),
        }
    }
}

fn run(bin: &str, args: &[&str]) -> Result<Value, String> {
    let what = format!("{bin} {}", args.join(" "));
    let out = match Command::new(bin).args(args).stdin(Stdio::null()).output() {
        Ok(o) => o,
        Err(e) => return Err(format!("{what}: {e}")),
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let first = err.lines().map(str::trim).find(|l| !l.is_empty());
        let code = out.status.code();
        let code = code.map_or("killed".into(), |c| format!("exit {c}"));
        return Err(match first {
            Some(l) => format!("{what}: {code}: {l}"),
            None => format!("{what}: {code}"),
        });
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("{what}: not JSON ({e})"))
}

fn i(v: &Value, k: &str) -> Option<i64> {
    v[k].as_i64()
}
fn n(v: &Value, k: &str) -> String {
    match &v[k] {
        Value::Number(x) => x.to_string(),
        _ => "-".into(),
    }
}
fn at(v: &Value, k: &str, now: i64) -> String {
    i(v, k).map_or("-".into(), |t| clock(t, now))
}

/// The schedule rows: each session's phases, finish p50 and lateness.
pub fn schedule(f: &Forecast) -> Vec<Value> {
    match &f.forecast {
        Ok(fc) => fc["schedule"].as_array().cloned().unwrap_or_default(),
        Err(_) => vec![],
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Empty,
    Solid(char),
    Slow,
    DueNow,
}

/// A session's phases on `cols` columns from `t0` to `t1`: each phase a run of `=` or `#`
/// (alternating, so neighbours show) ending at its p50, then `-` out to the slow finish.
fn bar(s: &Value, t0: i64, t1: i64, cols: usize) -> Vec<Mark> {
    let span = (t1 - t0).max(1) as f64;
    let col = |t: i64| (((t - t0).max(0) as f64 / span * cols as f64).round() as usize).min(cols);
    let mut m = vec![Mark::Empty; cols];
    let mut start = 0;
    let phases = s["phases"].as_array().map_or(&[][..], |a| a.as_slice());
    for (k, ph) in phases.iter().enumerate() {
        let end = col(i(ph, "p50").unwrap_or(t0));
        let ch = if k % 2 == 0 { '=' } else { '#' };
        for c in m.iter_mut().take(end).skip(start) {
            *c = Mark::Solid(ch);
        }
        start = start.max(end);
    }
    let slow = col(i(s, "finish_slow").unwrap_or(t0));
    for c in m.iter_mut().take(slow).skip(start) {
        *c = Mark::Slow;
    }
    // Everything due by now draws nothing: mark the left edge so the row is not blank.
    if cols > 0 && i(s, "finish_p50").is_some_and(|t| t <= t0) && m[0] == Mark::Empty {
        m[0] = Mark::DueNow;
    }
    m
}

fn bar_spans(m: &[Mark], p: Palette) -> Vec<Span<'static>> {
    let mut out: Vec<Span> = vec![];
    let mut run = String::new();
    let mut style = Style::new();
    for &k in m {
        let (ch, st) = match k {
            Mark::Empty => (' ', Style::new()),
            Mark::Solid(c) => (c, Style::new()),
            Mark::Slow => ('-', p.dim()),
            Mark::DueNow => ('!', p.bad()),
        };
        if st != style && !run.is_empty() {
            out.push(Span::styled(std::mem::take(&mut run), style));
        }
        style = st;
        run.push(ch);
    }
    if !run.is_empty() {
        out.push(Span::styled(run, style));
    }
    out
}

/// The time axis: the clock at the far end, then a `|` and the clock at each quarter that fits
/// before it.
fn axis(t0: i64, t1: i64, cols: usize, now: i64) -> String {
    let mut a = vec![' '; cols];
    let end: Vec<char> = format!("{}|", clock(t1, now)).chars().collect();
    let mut stop = cols;
    if cols >= end.len() {
        stop = cols - end.len();
        a[stop..].copy_from_slice(&end);
    }
    let mut free = 0;
    for q in 0..4 {
        let c = cols * q / 4;
        let t = t0 + (t1 - t0) * q as i64 / 4;
        let label: Vec<char> = format!("|{}", clock(t, now)).chars().collect();
        if c >= free && c + label.len() < stop {
            a[c..c + label.len()].copy_from_slice(&label);
            free = c + label.len() + 1;
        }
    }
    a.into_iter().collect()
}

/// One session's schedule row as a timeline from now to its slow finish: the axis, its bar
/// (= and # one phase each, to its p50; - out to slow; ! due now), then each phase's times.
pub fn timeline(s: &Value, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let t0 = now;
    let t1 = i(s, "finish_slow").filter(|t| *t > t0).unwrap_or(t0 + 3600);
    // After the bar: "  12/12  11-04 06:03  late 22h45m  " then the next phase's name.
    let fixed = 2 + 5 + 2 + 11 + 2;
    let cols = (w.saturating_sub(4 + fixed) * 2 / 3).max(10);
    let mut out = vec![clip_line(
        Line::from(vec![
            Span::raw("  "),
            Span::styled(axis(t0, t1, cols, now), p.dim()),
            Span::styled("  DONE   FINISH P50   NEXT", p.head()),
        ]),
        w,
    )];
    let mut spans = vec![Span::raw("  ")];
    spans.extend(bar_spans(&bar(s, t0, t1, cols), p));
    spans.push(Span::raw(format!(
        "  {:>5}  {:<11}  ",
        format!("{}/{}", n(s, "phases_done"), n(s, "phases_total")),
        at(s, "finish_p50", now)
    )));
    if let Some(m) = i(s, "late_min") {
        spans.push(Span::styled(
            format!("late {}  ", dur_secs(m as f64 * 60.0)),
            p.bad(),
        ));
    }
    let next = s["phases"][0]["name"].as_str().unwrap_or("-").to_string();
    spans.push(Span::styled(next, p.dim()));
    out.push(clip_line(Line::from(spans), w));
    for ph in s["phases"].as_array().into_iter().flatten() {
        out.push(clip_line(
            Line::styled(
                format!(
                    "    {}  p50 {}  slow {}",
                    ph["name"].as_str().unwrap_or("-"),
                    at(ph, "p50", now),
                    at(ph, "slow", now)
                ),
                p.dim(),
            ),
            w,
        ));
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::fit::plain;

    /// The forecast fixture, as the hub would read it.
    pub fn fixture() -> Forecast {
        let path = format!(
            "{}/tests/fixtures/forecast.json",
            env!("CARGO_MANIFEST_DIR")
        );
        Forecast {
            forecast: Ok(serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()),
        }
    }

    /// The moment the fixture's forecast was made.
    pub fn made(f: &Forecast) -> i64 {
        f.forecast.as_ref().unwrap()["made_epoch"].as_i64().unwrap()
    }

    use crate::fit::plain_text as text;

    #[test]
    fn the_fixture_parses_with_the_fields_the_timeline_reads() {
        let f = fixture();
        let fc = f.forecast.as_ref().unwrap();
        assert_eq!(i(fc, "sessions"), Some(29));
        let s = &fc["schedule"][0];
        assert_eq!(s["target"], "hub/dotfiles:4");
        assert_eq!(s["phases"].as_array().unwrap().len(), 12);
        assert!(i(&s["phases"][0], "p50").is_some() && i(&s["phases"][0], "slow").is_some());
        assert_eq!(schedule(&f).len(), fc["schedule"].as_array().unwrap().len());
    }

    #[test]
    fn a_bar_runs_its_phases_to_p50_then_slow_to_the_finish() {
        let s = serde_json::json!({
            "phases": [{"p50": 100, "slow": 200}, {"p50": 200, "slow": 400}],
            "finish_p50": 200, "finish_slow": 400
        });
        let m = bar(&s, 0, 400, 8);
        let t: String = bar_spans(&m, Palette { no_color: true })
            .iter()
            .map(|s| s.content.to_string())
            .collect();
        assert_eq!(t, "==##----");
        let due = serde_json::json!({"phases": [{"p50": 0, "slow": 0}], "finish_p50": 0, "finish_slow": 0});
        assert_eq!(bar(&due, 0, 400, 4)[0], Mark::DueNow);
    }

    #[test]
    fn a_missing_or_failed_fleet_bench_gives_no_schedule() {
        for bin in ["hub-test-no-such-fleet-bench", "false"] {
            let f = Forecast::read_with(bin);
            let e = f.forecast.as_ref().unwrap_err();
            assert!(e.starts_with(&format!("{bin} forecast --json")), "{e}");
            assert!(schedule(&f).is_empty(), "{bin}");
        }
    }

    #[test]
    fn a_sessions_timeline_has_its_bar_lateness_and_each_phase() {
        let f = fixture();
        let now = made(&f);
        let row = schedule(&f)
            .into_iter()
            .find(|s| s["late_min"].is_i64())
            .unwrap();
        let out = text(&timeline(&row, Palette { no_color: true }, now, 160));
        assert!(out.contains("DONE   FINISH P50   NEXT"), "{out}");
        assert!(out.contains("late "), "{out}");
        let first = row["phases"][0]["name"].as_str().unwrap();
        assert!(out.contains(&format!("    {first}  p50 ")), "{out}");
        for w in [40, 80] {
            for l in timeline(&row, Palette { no_color: true }, now, w) {
                assert!(unicode_width::UnicodeWidthStr::width(plain(&l).as_str()) <= w);
            }
        }
    }
}
