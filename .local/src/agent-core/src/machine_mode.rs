//! The machine mode in force, the level it sets and the clock hours, for every reader: the
//! `machine-mode` CLI (fleet's `machine_mode_cli`, the one writer of the mode), claude-acct's room
//! in process, and fleet-dispatch through `agent-core machine-mode level` and `scale`. All read
//! `.config/machine-mode/{modes,levels,hours}`, here built in (`MACHINE_MODE_MODES`,
//! `MACHINE_MODE_LEVELS` and `MACHINE_MODE_HOURS` name another file). The mode is the state file's
//! `MACHINE_MODE` (`MACHINE_MODE_STATE`, else the store's `machine-mode.env`), or the modes
//! file's last row when none is set or the one set is no longer listed. Usage:
//! `.local/src/docs/machine-mode.md`.

const MODES: &str = include_str!("../../../../.config/machine-mode/modes");
const LEVELS: &str = include_str!("../../../../.config/machine-mode/levels");
const HOURS: &str = include_str!("../../../../.config/machine-mode/hours");

/// The table at `$var` when it is set, else the built-in one, with the name a warning prints.
fn table(var: &str, built_in: &'static str, name: &str) -> (String, String) {
    match crate::paths::env_path(var) {
        Some(p) => (
            std::fs::read_to_string(&p).unwrap_or_default(),
            p.display().to_string(),
        ),
        None => (built_in.to_string(), format!(".config/machine-mode/{name}")),
    }
}

/// The modes table (`part|level`) and the name a message gives it.
pub fn modes() -> (String, String) {
    table("MACHINE_MODE_MODES", MODES, "modes")
}

/// The clock hours (`part|HH:MM-HH:MM|mode|for`) and the name a message gives them.
pub fn hours() -> (String, String) {
    table("MACHINE_MODE_HOURS", HOURS, "hours")
}

/// The lines that are not blank or a comment.
pub fn rows(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|l| {
        let t = l.trim_start();
        !t.is_empty() && !t.starts_with('#')
    })
}

/// The state file: `MACHINE_MODE_STATE`, else the store's `machine-mode.env`.
pub fn state_file() -> std::path::PathBuf {
    crate::paths::env_path("MACHINE_MODE_STATE")
        .unwrap_or_else(|| crate::store::path("machine-mode.env"))
}

/// The value of `NAME=` in the state file's text, empty when it has none.
pub fn state_value(text: &str, name: &str) -> String {
    let head = format!("{name}=");
    text.lines()
        .find_map(|l| l.strip_prefix(&head).map(str::to_string))
        .unwrap_or_default()
}

/// The state file's `MACHINE_MODE`, empty when none is set.
fn state_mode() -> String {
    let text = std::fs::read_to_string(state_file()).unwrap_or_default();
    state_value(&text, "MACHINE_MODE")
}

/// The hours row whose window holds `now` (`HH:MM`); none when no row does.
pub fn clock_part<'a>(hours: &'a str, now: &str) -> Option<&'a str> {
    rows(hours).find(|r| r.split('|').nth(1).is_some_and(|w| hhmm_in(now, w)))
}

/// True when `HH:MM` is inside the window `HH:MM-HH:MM`, start inclusive and end exclusive, which may
/// wrap midnight.
fn hhmm_in(t: &str, window: &str) -> bool {
    let n = |s: &str| s.trim().replacen(':', "", 1).parse::<u32>().unwrap_or(0);
    let (a, b) = window.split_once('-').unwrap_or((window, window));
    let (t, a, b) = (n(t), n(a), n(b));
    if a <= b {
        t >= a && t < b
    } else {
        t >= a || t < b
    }
}

/// The modes table's row for `set`, else its last row when `set` is not listed; none when the
/// table has no row.
fn row_of<'a>(modes: &'a str, set: &str) -> Option<&'a str> {
    let all: Vec<&str> = rows(modes).collect();
    all.iter()
        .find(|r| !set.is_empty() && r.split('|').next() == Some(set))
        .or(all.last())
        .copied()
}

/// The mode in force for `set`: its row's name; empty when the table has no row.
pub fn mode_of(modes: &str, set: &str) -> String {
    row_of(modes, set)
        .and_then(|r| r.split('|').next())
        .unwrap_or("")
        .to_string()
}

/// The level of `set` in the modes table: its row's second column, the last row's when `set` is
/// not listed, and mid when that row names none.
pub fn level_of(modes: &str, set: &str) -> String {
    row_of(modes, set)
        .and_then(|r| r.split('|').nth(1))
        .filter(|l| !l.is_empty())
        .unwrap_or("mid")
        .to_string()
}

/// The mode in force: the state file's, or the modes table's last row when none is set or the
/// one set is no longer listed.
pub fn mode() -> String {
    mode_of(
        &table("MACHINE_MODE_MODES", MODES, "modes").0,
        &state_mode(),
    )
}

/// The current mode's level.
pub fn level() -> String {
    level_of(
        &table("MACHINE_MODE_MODES", MODES, "modes").0,
        &state_mode(),
    )
}

/// Each value scaled by the current level's factor for its key, in order. A factor of 1 or a key
/// the levels table does not name returns the value as given; an integer comes back a rounded
/// integer and a decimal at most 2 places; a nonzero value never comes back 0. A level the table
/// does not list scales nothing and says so on stderr: a bad hand edit must not stop a start.
pub fn level_scale(pairs: &[(&str, &str)]) -> Vec<String> {
    let (levels, name) = table("MACHINE_MODE_LEVELS", LEVELS, "levels");
    scale_with(&level(), &levels, &name, pairs)
}

fn scale_with(level: &str, levels: &str, name: &str, pairs: &[(&str, &str)]) -> Vec<String> {
    let mut lines = rows(levels);
    let header: Vec<&str> = lines
        .next()
        .map(|h| h.split('|').collect())
        .unwrap_or_default();
    let factors: Option<Vec<&str>> = lines
        .map(|l| l.split('|').collect::<Vec<_>>())
        .filter(|f| f[0] == level)
        .last();
    if factors.is_none() {
        eprintln!("machine-mode: level {level} is not in {name}, so nothing is scaled");
    }
    let factor = |key: &str| -> Option<&str> {
        let f = factors.as_ref()?;
        let col = header.iter().skip(1).rposition(|h| *h == key)? + 1;
        f.get(col).copied().filter(|x| !x.is_empty())
    };
    pairs
        .iter()
        .map(|(k, v)| match factor(k).map(num) {
            Some(x) if x != 1.0 => scaled(v, x),
            _ => v.to_string(),
        })
        .collect()
}

/// `v` times `x`: an integer rounds half away from zero and stays nonzero; a decimal keeps 2
/// places with trailing zeros dropped, and a nonzero one that rounds to 0 is 0.01.
fn scaled(v: &str, x: f64) -> String {
    let n = num(v);
    let digits = v.strip_prefix('-').unwrap_or(v);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        let r = (n * x).round() as i64;
        return match (r, n) {
            (0, n) if n != 0.0 => if n < 0.0 { "-1" } else { "1" }.to_string(),
            (r, _) => r.to_string(),
        };
    }
    let r: f64 = format!("{:.2}", n * x).parse().unwrap_or(0.0);
    if r == 0.0 && n != 0.0 {
        return "0.01".to_string();
    }
    let s = format!("{:.2}", r + 0.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0" } else { s }.to_string()
}

/// A value read as awk reads a number: what does not parse is 0 (fleet-assess reads its numbers with it too).
pub fn num(s: &str) -> f64 {
    s.trim().parse().unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: [(&str, &str); 4] = [
        ("DISPATCH_MAX_LOAD", "0.9"),
        ("CLAUDE_ACCT_PACE_SLACK_PCT", "10"),
        ("CLAUDE_ACCT_RESERVE_PCT", "7"),
        ("DISPATCH_ORPHAN_HOURS", "72"),
    ];

    fn run(level: &str, extra: &[(&str, &str)]) -> String {
        let mut pairs = TODAY.to_vec();
        pairs.extend_from_slice(extra);
        scale_with(level, LEVELS, "levels", &pairs).join(" ")
    }

    #[test]
    fn mid_returns_every_value_as_given() {
        assert_eq!(
            run("mid", &[("DISPATCH_MAX_LOAD", "0.70")]),
            "0.9 10 7 72 0.70"
        );
    }

    #[test]
    fn low_runs_reserved_numbers_and_no_nonzero_limit_reaches_0() {
        let extra = [
            ("CLAUDE_ACCT_PACE_SLACK_PCT", "1"),
            ("DISPATCH_MAX_LOAD", "0.01"),
            ("CLAUDE_ACCT_RESERVE_PCT", "0"),
        ];
        assert_eq!(run("low", &extra), "0.54 1 13 72 1 0.01 0");
    }

    #[test]
    fn an_unlisted_level_scales_nothing() {
        assert_eq!(run("turbo", &[]), "0.9 10 7 72");
    }

    #[test]
    fn negative_integers_round_away_from_zero_and_stay_nonzero() {
        let levels = "level|K\nx|0.5\n";
        let got = scale_with("x", levels, "t", &[("K", "-3"), ("K", "-1"), ("K", "3")]);
        assert_eq!(got, ["-2", "-1", "2"]);
    }

    #[test]
    fn the_level_is_the_set_modes_row_else_the_last_row_else_mid() {
        assert_eq!(level_of(MODES, "reserved"), "low");
        assert_eq!(level_of(MODES, "gone"), "mid");
        assert_eq!(level_of(MODES, ""), "mid");
        assert_eq!(level_of("old\n", ""), "mid");
        assert_eq!(level_of("# c\na|low\n\nb|mid\n", "a"), "low");
    }

    #[test]
    fn the_mode_is_the_set_row_else_the_last_row_else_empty() {
        let modes = "# c\na|low\n\nb|mid\n";
        assert_eq!(mode_of(modes, "a"), "a");
        assert_eq!(mode_of(modes, "gone"), "b");
        assert_eq!(mode_of(modes, ""), "b");
        assert_eq!(mode_of("# only a comment\n", "a"), "");
        assert_eq!(mode_of("old\n", ""), "old");
    }

    #[test]
    fn the_shipped_hours_cover_every_minute_once_with_listed_modes() {
        for r in rows(HOURS) {
            let mode = r.split('|').nth(2).unwrap_or("");
            assert!(
                row_of(MODES, mode).is_some_and(|m| m.split('|').next() == Some(mode)),
                "{r}"
            );
        }
        for m in 0..24 * 60 {
            let t = format!("{:02}:{:02}", m / 60, m % 60);
            let n = rows(HOURS)
                .filter(|r| hhmm_in(&t, r.split('|').nth(1).unwrap()))
                .count();
            assert_eq!(n, 1, "{t} is in {n} parts");
        }
    }

    #[test]
    fn a_window_may_wrap_midnight() {
        let h = "day|06:00-01:00|open|x\nnight|01:00-06:00|full|y\n";
        assert_eq!(clock_part(h, "00:59").unwrap(), "day|06:00-01:00|open|x");
        assert_eq!(clock_part(h, "01:00").unwrap(), "night|01:00-06:00|full|y");
        assert_eq!(clock_part(h, "06:00").unwrap(), "day|06:00-01:00|open|x");
        assert_eq!(clock_part("a|01:00-02:00|x|y\n", "03:00"), None);
    }

    #[test]
    fn every_built_in_mode_names_a_listed_level() {
        let listed: Vec<&str> = rows(LEVELS)
            .skip(1)
            .map(|r| r.split('|').next().unwrap())
            .collect();
        for r in rows(MODES) {
            let l = r.split('|').nth(1).unwrap_or("mid");
            assert!(listed.contains(&l), "mode row {r} names level {l}");
        }
    }
}
