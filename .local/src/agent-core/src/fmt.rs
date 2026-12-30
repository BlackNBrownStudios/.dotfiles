//! The one home of how a number reads: money, tokens, durations, ages and counts. Every surface
//! (agent-web through hub-core, the hub TUI, the agent panel, notes) calls these, so `$214` and
//! `2h28m` read the same everywhere. It lives in agent-core, the crate every one of them already
//! builds from, so a surface reaches it with no new dependency; the page's `ui.js` cannot call it, so `fmt-vectors.json` is the one reading both are tested against; a copy elsewhere fails the `number-formatters` Owners row (`fact-owners check`, run by `tests/unit/fleet_states_doc.bats`).

/// Dollars as the views show them: cents under $100, whole dollars above. [`usd_est`] is the
/// second form, for an estimate, not a measured price.
pub fn usd(c: f64) -> String {
    if c >= 100.0 {
        format!("${c:.0}")
    } else {
        format!("${c:.2}")
    }
}

/// [`usd`], or `-` for a price nobody has: unknown, never $0.
pub fn usd_opt(c: Option<f64>) -> String {
    c.map_or("-".into(), usd)
}

/// Dollars to a fixed `places` at any size (`$0.123`, `$1234.50`), `-` for none: a table column
/// whose width must not change with the amount. `+ 0.0` reads an empty sum's `-0` as `$0.00`.
pub fn usd_places(c: Option<f64>, places: usize) -> String {
    c.map_or("-".into(), |c| format!("${:.places$}", c + 0.0))
}

/// Dollars at a size that does not claim more than an estimate knows: cents only under $10,
/// thousands separated.
pub fn usd_est(v: f64) -> String {
    if v < 10.0 {
        return format!("${v:.2}");
    }
    let digits = format!("{v:.0}");
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("${out}")
}

/// A token count: 1.9B, 2.3M, 61M, 12k, 512; `-` for none.
pub fn tokens(n: Option<f64>) -> String {
    match n {
        None => "-".into(),
        Some(n) if n >= 1e9 => format!("{:.1}B", n / 1e9),
        Some(n) if n >= 1e7 => format!("{:.0}M", n / 1e6),
        Some(n) if n >= 1e6 => format!("{:.1}M", n / 1e6),
        Some(n) if n >= 1e3 => format!("{:.0}k", n / 1e3),
        Some(n) => format!("{n:.0}"),
    }
}

/// 45s, 36m, 2h28m, 3d4h; `-` for no number.
pub fn dur_secs(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "-".into();
    }
    let s = secs as i64;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86399 => format!("{}h{:02}m", s / 3600, s % 3600 / 60),
        _ => format!("{}d{}h", s / 86400, s % 86400 / 3600),
    }
}

/// Seconds as text (`prom_dur`'s argument in `.local/lib/prom.sh`, through `agent-core prom dur`) as
/// [`dur_secs`]: the whole part before any `.`, and `-` for anything that is not a number.
pub fn dur_text(text: &str) -> String {
    let whole = text.split('.').next().unwrap_or("");
    crate::whole(whole).map_or_else(|| "-".into(), |s| dur_secs(s as f64))
}

/// [`dur_secs`] of minutes; `-` for none.
pub fn dur_min(m: Option<i64>) -> String {
    match m {
        None => "-".into(),
        Some(m) if m < 60 => format!("{}m", m.max(0)),
        Some(m) => dur_secs(m as f64 * 60.0),
    }
}

/// Minutes as an age: [`dur_min`], and past two days `2.8d`, which says more than `67h`.
pub fn age_min(m: f64) -> String {
    if m >= 48.0 * 60.0 {
        format!("{:.1}d", m / (24.0 * 60.0))
    } else {
        dur_min(Some(m.round() as i64))
    }
}

/// How long since `since`, as [`dur_secs`]; `-` for none.
pub fn dur_since(since: Option<i64>, now: i64) -> String {
    since.map_or("-".into(), |t| dur_secs((now - t).max(0) as f64))
}

/// Minutes rounded to 45m or 3h, a share of an age, not a clock; `-` for none.
pub fn hours_min(m: i64) -> String {
    match m {
        ..=0 => "-".into(),
        1..=59 => format!("{m}m"),
        _ => format!("{}h", (m as f64 / 60.0).round() as i64),
    }
}

/// Seconds as hours to one place from an hour up (`1.5h`, `2h`), else whole minutes (`45m`):
/// how late a finish is, as fleet-bench's eta and forecast print it.
pub fn tenth_hours(secs: f64) -> String {
    match secs >= 3600.0 {
        true => format!("{}h", (secs / 3600.0 * 10.0).round() / 10.0),
        false => format!("{}m", (secs / 60.0).round()),
    }
}

/// An age at a glance: minutes, then hours, then days.
pub fn age(secs: i64) -> String {
    match secs.max(0) {
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 172_800 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

/// Idle minutes as tmux rows show them: minutes, then hours, then whole days from a day up.
pub fn idle_min(min: i64) -> String {
    match min {
        m if m < 60 => format!("{m}m"),
        m if m < 1440 => format!("{}h", m / 60),
        m => format!("{}d", m / 1440),
    }
}

/// An age that names under a minute and counts weeks past a week: `now`, `9m`, `3h`, `2d`, `5w`,
/// as the sessions tables print it.
pub fn age_weeks(secs: i64) -> String {
    match secs.max(0) {
        s if s < 60 => "now".into(),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86_400 => format!("{}h", s / 3600),
        s if s < 604_800 => format!("{}d", s / 86_400),
        s => format!("{}w", s / 604_800),
    }
}

/// A word for a cell, or - when it is blank.
pub fn dash(s: &str) -> String {
    if s.is_empty() {
        "-".into()
    } else {
        s.to_string()
    }
}

/// A ratio as a whole percent, or - when it is unread.
pub fn pct(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{:.0}%", v * 100.0))
}

/// The noun for `n`: `fix` for one, else its own plural (`fixes`), for text that puts words
/// between the number and the noun (`3 beta checks`).
pub fn noun<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 {
        one
    } else {
        many
    }
}

/// `1 fix`, `2 fixes`.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", noun(n, one, many))
}

/// `1 phase`, `3 phases`: a noun that takes an `s`.
pub fn counted(n: usize, unit: &str) -> String {
    plural(n, unit, &format!("{unit}s"))
}

/// `x` to `places` decimals, the exact value rounded, a tie to the even digit. `* 10 | round / 10`
/// instead lifts 0.285 to 0.29, because the product rounds before the round.
pub fn round_to(x: f64, places: usize) -> f64 {
    format!("{x:.places$}").parse().unwrap_or(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_reads_cents_then_whole_dollars() {
        assert_eq!(usd(6.1), "$6.10");
        assert_eq!(usd(214.4), "$214");
        assert_eq!(usd_opt(None), "-");
        assert_eq!(usd_est(9.5), "$9.50");
        assert_eq!(usd_est(12_345.0), "$12,345");
        assert_eq!(usd_places(Some(0.1234), 3), "$0.123");
        assert_eq!(usd_places(Some(1234.5), 2), "$1234.50");
        assert_eq!(usd_places(Some(-0.0), 2), "$0.00");
        assert_eq!(usd_places(None, 2), "-");
    }

    #[test]
    fn tokens_and_durations_read_short() {
        assert_eq!(tokens(Some(1.9e9)), "1.9B");
        assert_eq!(tokens(Some(61e6)), "61M");
        assert_eq!(tokens(Some(2.3e6)), "2.3M");
        assert_eq!(tokens(Some(12_000.0)), "12k");
        assert_eq!(tokens(Some(512.0)), "512");
        assert_eq!(tokens(None), "-");
        assert_eq!(dur_secs(45.9), "45s");
        assert_eq!(dur_secs(2160.0), "36m");
        assert_eq!(dur_secs(8880.0), "2h28m");
        assert_eq!(dur_secs(3949200.0), "45d17h");
        assert_eq!(dur_secs(f64::NAN), "-");
        assert_eq!(dur_secs(-1.0), "-");
        assert_eq!(dur_min(Some(150)), "2h30m");
        assert_eq!(dur_min(None), "-");
        assert_eq!(dur_min(Some(0)), "0m");
        assert_eq!(dur_min(Some(14)), "14m");
        assert_eq!(age(300), "5m");
        assert_eq!(age(7200), "2h");
        assert_eq!(age(3 * 86400), "3d");
        assert_eq!(idle_min(59), "59m");
        assert_eq!(idle_min(1439), "23h");
        assert_eq!(idle_min(1440), "1d");
        assert_eq!(tenth_hours(5400.0), "1.5h");
        assert_eq!(tenth_hours(7200.0), "2h");
        assert_eq!(tenth_hours(2670.0), "45m");
    }

    /// The reading the web page's `ui.js` is held to by `tests/agent-web/fmt.test.mjs`: one file, two languages.
    #[test]
    fn the_shared_vectors_read_as_the_page_reads_them() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../fmt-vectors.json")).unwrap();
        let rows = |k: &str| {
            v[k].as_array()
                .unwrap()
                .iter()
                .map(|r| (r[0].as_f64().unwrap(), r[1].as_str().unwrap().to_string()))
                .collect::<Vec<_>>()
        };
        for (n, want) in rows("usd") {
            assert_eq!(usd(n), want, "usd {n}");
        }
        for (n, want) in rows("tokens") {
            assert_eq!(tokens(Some(n)), want, "tokens {n}");
        }
        for (n, want) in rows("dur_secs") {
            assert_eq!(dur_secs(n), want, "dur_secs {n}");
        }
        for (n, want) in rows("dur_min") {
            assert_eq!(dur_min(Some(n as i64)), want, "dur_min {n}");
        }
        for (n, want) in rows("age_min") {
            assert_eq!(age_min(n), want, "age_min {n}");
        }
    }

    #[test]
    fn a_count_takes_its_own_plural() {
        assert_eq!(plural(1, "fix", "fixes"), "1 fix");
        assert_eq!(plural(2, "fix", "fixes"), "2 fixes");
        assert_eq!(plural(0, "PR", "PRs"), "0 PRs");
    }

    #[test]
    fn a_duration_reads_as_prom_dur_did() {
        for (s, want) in [
            ("45", "45s"),
            ("2160", "36m"),
            ("8880.9", "2h28m"),
            ("273600", "3d4h"),
            ("0", "0s"),
            ("", "-"),
            ("-5", "-"),
            ("abc", "-"),
            (".5", "-"),
        ] {
            assert_eq!(dur_text(s), want, "{s:?}");
        }
    }
}
