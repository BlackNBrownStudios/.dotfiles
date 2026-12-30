//! The data lines the shared bash libs own and Rust reads too: budget.sh's default caps, calls.sh's
//! exit code and raw cap, judge.sh's criteria, levels and hard stops, panel-palette.sh's colour
//! names and gh-budget.sh's REST reserve. Each stays one line in its lib, which bash sources, and is read here from that same file
//! embedded at build time, as verdicts.rs reads agent-proof.sh's words. Their logic is the fleet
//! crate's budget.rs, calls.rs and judge.rs.

const BUDGET: &str = include_str!("../../agent-run/lib/budget.sh");
const CALLS: &str = include_str!("../../agent-run/lib/calls.sh");
const JUDGE: &str = include_str!("../../../lib/judge.sh");
const PALETTE: &str = include_str!("../../tmux/panel-palette.sh");
const GH_BUDGET: &str = include_str!("../../../lib/gh-budget.sh");

/// The value of `<name>=...` at the start of a line of `text`: a quoted value without its
/// quotes, a bare one up to its first blank, and each `$NAME` in it (outside single quotes)
/// filled from the same text. Empty when no line sets it.
fn value(text: &str, name: &str) -> String {
    let lead = format!("{name}=");
    let Some(raw) = text.lines().find_map(|l| l.strip_prefix(lead.as_str())) else {
        return String::new();
    };
    if let Some(r) = raw.strip_prefix('\'') {
        return r.split('\'').next().unwrap_or("").to_string();
    }
    let body = match raw.strip_prefix('"') {
        Some(r) => r.split('"').next().unwrap_or(""),
        None => raw.split_whitespace().next().unwrap_or(""),
    };
    expand(text, body)
}

/// `$NAME` and `${NAME}` in `s`, each the `value` of that name in `text`.
fn expand(text: &str, s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let (name, tail) = match after.strip_prefix('{') {
            Some(b) => match b.split_once('}') {
                Some((n, t)) => (n, t),
                None => (b, ""),
            },
            None => {
                let end = after
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .unwrap_or(after.len());
                (&after[..end], &after[end..])
            }
        };
        out.push_str(&value(text, name));
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// budget.sh's `BUDGET_DEFAULT_<key>`: CALL_USD, DAY_USD or CALLS_HOUR.
pub fn budget_default(key: &str) -> String {
    value(BUDGET, &format!("BUDGET_DEFAULT_{key}"))
}

/// budget.sh's `BUDGET_HELD_WHY`, the reason a budget stop holds its name with.
pub fn budget_held_why() -> String {
    value(BUDGET, "BUDGET_HELD_WHY")
}

/// calls.sh's `CALLS_RAW_MAX`, the most characters of a reply a call line keeps.
pub fn calls_raw_max() -> usize {
    value(CALLS, "CALLS_RAW_MAX").parse().unwrap_or(4096)
}

/// calls.sh's `CALLS_RC_CAPPED`, the exit of a call that stopped at its per-call cap.
pub fn calls_rc_capped() -> i32 {
    value(CALLS, "CALLS_RC_CAPPED").parse().unwrap_or(76)
}

/// judge.sh's `JUDGE_<key>` word list: HUMAN_CRITERIA, NEEDED_CRITERIA, HARD_STOPS or LEVELS.
pub fn judge_words(key: &str) -> String {
    value(JUDGE, &format!("JUDGE_{key}"))
}

/// The default of a `: "${NAME:=value}"` line of `text`, the form a lib gives a value the env
/// may set first. Empty when no line sets it.
fn colon_default(text: &str, name: &str) -> String {
    let lead = format!(": \"${{{name}:=");
    text.lines()
        .find_map(|l| l.trim().strip_prefix(lead.as_str()))
        .and_then(|r| r.strip_suffix("}\""))
        .unwrap_or_default()
        .to_string()
}

/// gh-budget.sh's `GH_BUDGET_RESERVE` default: REST calls left under which the gh wrapper defers
/// a read (the env wins, which its reader checks first).
pub fn gh_budget_reserve() -> String {
    colon_default(GH_BUDGET, "GH_BUDGET_RESERVE")
}

/// panel-palette.sh's colour `name` (C_BOLD, C_DIM...) as its escape sequence, empty when
/// PANEL_NO_COLOR or NO_COLOR is set, as the lib sets them.
pub fn colour(name: &str) -> String {
    let set = |k: &str| std::env::var(k).is_ok_and(|v| !v.is_empty());
    if set("PANEL_NO_COLOR") || set("NO_COLOR") {
        return String::new();
    }
    palette_code(name)
}

/// The `$'...'` code panel-palette.sh gives `name` when colour is on.
pub fn palette_code(name: &str) -> String {
    let lead = format!("{name}=$'");
    PALETTE
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(lead.as_str()))
        .and_then(|l| l.split('\'').next())
        .map(|code| code.replace("\\033", "\x1b"))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_libs_lines_read_with_their_expansions() {
        assert_eq!(budget_default("CALL_USD"), "2");
        assert_eq!(budget_default("DAY_USD"), "1000");
        assert_eq!(budget_default("CALLS_HOUR"), "120");
        assert_eq!(budget_held_why(), "at its budget cap");
        assert_eq!(calls_raw_max(), 4096);
        assert_eq!(calls_rc_capped(), 76);
        assert_eq!(gh_budget_reserve(), "1000");
        assert_eq!(colon_default(": \"${A:=7}\"\n", "B"), "");
        assert_eq!(judge_words("LEVELS"), "self repo fleet");
        let stops = judge_words("HARD_STOPS");
        assert!(
            stops.starts_with("takes-away knowledge external taste "),
            "{stops}"
        );
        assert!(
            stops.contains(" reversible gate grounded other "),
            "{stops}"
        );
        assert!(
            stops.ends_with(" credential_or_account ci_capacity_ops"),
            "{stops}"
        );
    }

    #[test]
    fn the_palette_is_the_colour_branch() {
        assert_eq!(palette_code("C_BOLD"), "\x1b[1m");
        assert_eq!(palette_code("C_SEL"), "\x1b[1;32m");
        assert_eq!(palette_code("C_OFF"), "\x1b[0m");
        assert_eq!(palette_code("C_NONE"), "");
    }

    #[test]
    fn a_value_expands_its_names_and_an_unknown_one_is_empty() {
        assert_eq!(value("A=1\nB=\"$A x\"\nC='$A'\n", "B"), "1 x");
        assert_eq!(value("A=1\nC='$A'\n", "C"), "$A");
        assert_eq!(value("A=1\n", "Z"), "");
    }
}
