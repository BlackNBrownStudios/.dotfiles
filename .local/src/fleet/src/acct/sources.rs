//! The sources file (`~/.config/claude-acct/sources`): one `name kind ref [opt=value...]` row a line
//! for each source that is not a Claude account, read into the fields the usage loop and the report
//! verbs take (the store op `sources`; cli.rs). Pure: the caller reads the file, the account names
//! and the live `source.<name>.<opt>` overrides, and prints the warnings this returns.

use super::route::NUM_RE;
use crate::ere::Ere;

/// One row of the sources file as the usage loop reads it; every field is text, empty when unset.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Source {
    pub name: String,
    pub kind: String,
    /// The ref with a leading `~` read as the home dir.
    pub reference: String,
    pub reserve: String,
    /// The running items the rpm cap allows (`cap_of`), empty without one.
    pub max_live: String,
    pub parent: String,
    /// `on` when source.ALERT names the source or `all`, else `off`.
    pub alert: String,
    pub priority: String,
    pub run_usd: String,
    /// How the rpm cap was worked out, for the verdict's why.
    pub basis: String,
    pub rpd: String,
}

impl Source {
    /// The row as one line of the `sources` op: its eleven fields joined by US (\037).
    pub fn line(&self) -> String {
        [
            &self.name,
            &self.kind,
            &self.reference,
            &self.reserve,
            &self.max_live,
            &self.parent,
            &self.alert,
            &self.priority,
            &self.run_usd,
            &self.basis,
            &self.rpd,
        ]
        .map(String::as_str)
        .join("\x1f")
    }
}

/// What the parse reads besides the file's text: where it is (for the warnings), the account
/// names (a source may not be one), the home dir, the live overrides (`source.<name>.<opt>=v`
/// words) and source.ALERT.
pub struct Conf<'a> {
    pub path: &'a str,
    pub accounts: &'a [String],
    pub home: &'a str,
    pub overrides: &'a str,
    pub alert: &'a str,
}

fn is_num(s: &str) -> bool {
    Ere::new(NUM_RE).is_match(s)
}

/// The rpm cap: `(max_live, basis)` from the provider's rpm over what one run draws, both empty
/// when neither is set; a half or non-positive pair is left out with a warning.
pub fn cap_of(
    conf: &str,
    name: &str,
    rpm: &str,
    run_rpm: &str,
    warn: &mut Vec<String>,
) -> (String, String) {
    if rpm.is_empty() && run_rpm.is_empty() {
        return (String::new(), String::new());
    }
    let pair = (is_num(rpm) && is_num(run_rpm))
        .then(|| (rpm.parse::<f64>().ok(), run_rpm.parse::<f64>().ok()))
        .and_then(|(a, b)| Some((a?, b?)))
        .filter(|(a, b)| *a > 0.0 && *b > 0.0);
    match pair {
        Some((a, b)) => {
            let n = ((a / b).trunc() as i64).max(1);
            (n.to_string(), format!("{rpm} rpm over {run_rpm} a run"))
        }
        None => {
            warn.push(format!(
                "claude-acct: {conf}: {name}: rpm and run_rpm are both numbers over 0, or neither is set; the rpm cap is left out"
            ));
            (String::new(), String::new())
        }
    }
}

/// The rows of the sources file `text`, in file order, and the warnings about the lines it skipped
/// or the options it dropped. A line is `name kind ref` and options; a `#` line, a blank line, a
/// malformed one, an account's name and a repeated name are skipped.
pub fn parse(text: &str, c: &Conf) -> (Vec<Source>, Vec<String>) {
    let (conf, mut rows, mut warn) = (c.path, Vec::<Source>::new(), Vec::new());
    let alerts = format!(",{},", c.alert.replace(' ', ""));
    let name_re = Ere::new("^[A-Za-z0-9_-]+$");
    for line in text.lines() {
        let mut f = line.split([' ', '\t']).filter(|w| !w.is_empty());
        let (name, kind, reference) = (
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
        );
        if name.is_empty() || name.starts_with('#') {
            continue;
        }
        let skip = if !name_re.is_match(name) || kind.is_empty() || reference.is_empty() {
            Some(format!(
                "skipped '{name} {kind} {reference}': want name kind ref"
            ))
        } else if c.accounts.iter().any(|a| a == name) {
            Some(format!("{name} is also an account; skipped"))
        } else if rows.iter().any(|r| r.name == name) {
            Some(format!("{name} is listed twice; the later line is skipped"))
        } else {
            None
        };
        if let Some(why) = skip {
            warn.push(format!("claude-acct: {conf}: {why}"));
            continue;
        }
        let mut s = Source {
            name: name.into(),
            kind: kind.into(),
            reference: match reference.strip_prefix('~') {
                Some(rest) => format!("{}{rest}", c.home),
                None => reference.into(),
            },
            alert: "off".into(),
            ..Source::default()
        };
        let prefix = format!("source.{name}.");
        let over = (c.overrides.split_whitespace()).filter_map(|o| o.strip_prefix(prefix.as_str()));
        let mut say = |m: &str| warn.push(format!("claude-acct: {conf}: {name}: {m}"));
        let (rpm, run_rpm) = options(&mut s, f.chain(over), &mut say);
        checked(&mut s, &mut say);
        if alerts.contains(",all,") || alerts.contains(&format!(",{name},")) {
            s.alert = "on".into();
        }
        (s.max_live, s.basis) = cap_of(conf, name, &rpm, &run_rpm, &mut warn);
        rows.push(s);
    }
    (rows, warn)
}

/// Row `s`'s options (the line's, then the live overrides) laid on it, each unknown one said;
/// its `(rpm, run_rpm)` for cap_of.
fn options<'a>(
    s: &mut Source,
    opts: impl Iterator<Item = &'a str>,
    say: &mut impl FnMut(&str),
) -> (String, String) {
    let (mut rpm, mut run_rpm) = (String::new(), String::new());
    for opt in opts {
        let Some((k, v)) = opt.split_once('=') else {
            say(&format!("unknown option '{opt}'"));
            continue;
        };
        match k {
            "host" => {}
            "reserve" => s.reserve = v.into(),
            "rpm" => rpm = v.into(),
            "run_rpm" => run_rpm = v.into(),
            "run_usd" => s.run_usd = v.into(),
            "rpd" => s.rpd = v.into(),
            "parent" => s.parent = v.into(),
            "priority" if v == "must" || v == "low" => s.priority = v.into(),
            _ => say(&format!("unknown option '{opt}'")),
        }
    }
    (rpm, run_rpm)
}

/// Each of row `s`'s numbers that is not one cleared and said: reserve, rpd (a gateway route's
/// alone) and run_usd.
fn checked(s: &mut Source, say: &mut impl FnMut(&str)) {
    let gateway = s.kind.starts_with("litellm-");
    let kind = s.kind.clone();
    let mut check = |field: &mut String, ok: bool, why: &str| {
        if !field.is_empty() && !ok {
            say(why);
            field.clear();
        }
    };
    let ok = Ere::new(r"^[0-9]+(\.[0-9]+)?$").is_match(&s.reserve);
    check(&mut s.reserve, ok, "reserve is not a number");
    let ok = Ere::new("^[1-9][0-9]*$").is_match(&s.rpd);
    check(&mut s.rpd, ok, "rpd is not a whole number over 0");
    let why = format!("rpd caps a gateway route, so a {kind} source has none");
    check(&mut s.rpd, gateway, &why);
    let ok = is_num(&s.run_usd) && !Ere::new(r"^0*\.?0*$").is_match(&s.run_usd);
    check(&mut s.run_usd, ok, "run_usd is not a number over 0");
}

/// Whether `check pace` can tell a source over pace: source.ALERT read (Err naming why when it is
/// empty), and a warning for each name in it that is neither `all`, `none` nor a source.
pub fn alert_ready(alert: &str, conf: &str, rows: &[Source]) -> Result<Vec<String>, String> {
    if alert.is_empty() {
        return Err(
            "claude-acct: check pace: source.ALERT is unreadable, so no source can be told over pace"
                .into(),
        );
    }
    Ok(alert
        .replace(' ', "")
        .split(',')
        .filter(|n| !matches!(*n, "all" | "none") && !rows.iter().any(|r| r.name == *n))
        .map(|n| format!("claude-acct: source.ALERT names {n}, which is no source in {conf}"))
        .collect())
}

/// Whether a row named `name` is read: every row when `only` is empty, else the names it lists.
pub fn wants(only: &str, name: &str) -> bool {
    only.trim().is_empty() || only.split_whitespace().any(|n| n == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conf<'a>(accounts: &'a [String], overrides: &'a str, alert: &'a str) -> Conf<'a> {
        Conf {
            path: "/c/sources",
            accounts,
            home: "/h",
            overrides,
            alert,
        }
    }

    #[test]
    fn a_row_reads_its_eleven_fields_with_the_rpm_cap_worked_out() {
        let text = "# a comment\n\ncodex codex ~/.codex/sessions reserve=10 rpm=50 run_rpm=20 parent=pool priority=must host=a,b\n";
        let (rows, warn) = parse(text, &conf(&[], "", "codex"));
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(
            rows[0].line(),
            "codex\x1fcodex\x1f/h/.codex/sessions\x1f10\x1f2\x1fpool\x1fon\x1fmust\x1f\x1f50 rpm over 20 a run\x1f"
        );
    }

    #[test]
    fn an_override_wins_over_the_line_and_a_bad_option_is_dropped_with_a_warning() {
        let text =
            "beam litellm-key /k reserve=5 rpd=100 run_usd=0.5 color=red\nbeam litellm-key /k2\n";
        let (rows, warn) = parse(
            text,
            &conf(&[], "source.beam.reserve=7 source.other.reserve=1", "all"),
        );
        assert_eq!(rows.len(), 1);
        let s = &rows[0];
        assert_eq!(
            (
                s.reserve.as_str(),
                s.rpd.as_str(),
                s.run_usd.as_str(),
                s.alert.as_str()
            ),
            ("7", "100", "0.5", "on")
        );
        assert_eq!(
            warn,
            [
                "claude-acct: /c/sources: beam: unknown option 'color=red'",
                "claude-acct: /c/sources: beam is listed twice; the later line is skipped",
            ]
        );
    }

    #[test]
    fn a_value_that_fails_its_check_reads_empty_with_a_warning() {
        let text = "x codex /r reserve=a rpd=5 run_usd=0.0 rpm=5\nacct codex /r\nbad! codex /r\nshort codex\n";
        let accounts = ["acct".to_string()];
        let (rows, warn) = parse(text, &conf(&accounts, "", ""));
        let s = &rows[0];
        assert_eq!(
            (
                s.reserve.as_str(),
                s.rpd.as_str(),
                s.run_usd.as_str(),
                s.max_live.as_str()
            ),
            ("", "", "", "")
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(
            warn,
            [
                "claude-acct: /c/sources: x: reserve is not a number",
                "claude-acct: /c/sources: x: rpd caps a gateway route, so a codex source has none",
                "claude-acct: /c/sources: x: run_usd is not a number over 0",
                "claude-acct: /c/sources: x: rpm and run_rpm are both numbers over 0, or neither is set; the rpm cap is left out",
                "claude-acct: /c/sources: acct is also an account; skipped",
                "claude-acct: /c/sources: skipped 'bad! codex /r': want name kind ref",
                "claude-acct: /c/sources: skipped 'short codex ': want name kind ref",
            ]
        );
    }

    #[test]
    fn the_rpm_cap_is_at_least_one_run() {
        let mut w = Vec::new();
        assert_eq!(
            cap_of("c", "n", "5", "20", &mut w),
            ("1".into(), "5 rpm over 20 a run".into())
        );
        assert_eq!(
            cap_of("c", "n", "", "", &mut w),
            (String::new(), String::new())
        );
        assert!(w.is_empty());
    }

    #[test]
    fn alert_ready_names_what_alert_lists_that_is_no_source() {
        let (rows, _) = parse("codex codex /r\n", &conf(&[], "", ""));
        assert!(alert_ready("", "/c", &rows).is_err());
        assert_eq!(
            alert_ready("codex, all,none,ghost", "/c", &rows).unwrap(),
            ["claude-acct: source.ALERT names ghost, which is no source in /c"]
        );
    }

    #[test]
    fn only_lists_the_names_read() {
        assert!(wants("", "a"));
        assert!(wants("b a", "a"));
        assert!(!wants("ab", "a"));
    }
}
