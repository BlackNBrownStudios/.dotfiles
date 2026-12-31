//! The sources file (`~/.config/claude-acct/sources`): one `name kind ref [opt=value...]` row a line
//! for each source that is not a Claude account, read into the fields the usage loop and the report
//! verbs take (cli.rs). Pure: the caller reads the file and the account names, and prints the
//! warnings this returns.

use super::route::NUM_RE;
use fleet_base::ere::Ere;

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
    /// `off` when the line says `alert=off`, else `on`.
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
/// names (a source may not be one) and the home dir.
pub struct Conf<'a> {
    pub path: &'a str,
    pub accounts: &'a [String],
    pub home: &'a str,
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
            alert: "on".into(),
            ..Source::default()
        };
        let mut say = |m: &str| warn.push(format!("claude-acct: {conf}: {name}: {m}"));
        let (rpm, run_rpm) = options(&mut s, f, &mut say);
        checked(&mut s, &mut say);
        (s.max_live, s.basis) = cap_of(conf, name, &rpm, &run_rpm, &mut warn);
        rows.push(s);
    }
    (rows, warn)
}

/// Row `s`'s options laid on it, each unknown one said;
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
            "alert" if v == "off" => s.alert = v.into(),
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

/// Whether a row named `name` is read: every row when `only` is empty, else the names it lists.
pub fn wants(only: &str, name: &str) -> bool {
    only.trim().is_empty() || only.split_whitespace().any(|n| n == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conf(accounts: &[String]) -> Conf<'_> {
        Conf {
            path: "/c/sources",
            accounts,
            home: "/h",
        }
    }

    #[test]
    fn a_row_reads_its_eleven_fields_with_the_rpm_cap_worked_out() {
        let text = "# a comment\n\ncodex codex ~/.codex/sessions reserve=10 rpm=50 run_rpm=20 parent=pool priority=must host=a,b\n";
        let (rows, warn) = parse(text, &conf(&[]));
        assert!(warn.is_empty(), "{warn:?}");
        assert_eq!(
            rows[0].line(),
            "codex\x1fcodex\x1f/h/.codex/sessions\x1f10\x1f2\x1fpool\x1fon\x1fmust\x1f\x1f50 rpm over 20 a run\x1f"
        );
    }

    #[test]
    fn a_line_can_turn_its_alert_off_and_a_bad_option_is_dropped_with_a_warning() {
        let text =
            "beam litellm-key /k reserve=5 rpd=100 run_usd=0.5 alert=off color=red\nbeam litellm-key /k2\n";
        let (rows, warn) = parse(text, &conf(&[]));
        assert_eq!(rows.len(), 1);
        let s = &rows[0];
        assert_eq!(
            (
                s.reserve.as_str(),
                s.rpd.as_str(),
                s.run_usd.as_str(),
                s.alert.as_str()
            ),
            ("5", "100", "0.5", "off")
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
    fn a_gateway_rpd_must_be_a_whole_number_over_0_and_alert_knows_only_off() {
        let text = "free litellm-key /k rpd=0\nfree2 litellm-key /k rpd=1.5 alert=maybe\n";
        let (rows, warn) = parse(text, &conf(&[]));
        assert_eq!((rows[0].rpd.as_str(), rows[1].rpd.as_str()), ("", ""));
        assert_eq!(
            rows[1].alert, "on",
            "an unknown alert value is never read as off"
        );
        assert_eq!(
            warn,
            [
                "claude-acct: /c/sources: free: rpd is not a whole number over 0",
                "claude-acct: /c/sources: free2: unknown option 'alert=maybe'",
                "claude-acct: /c/sources: free2: rpd is not a whole number over 0",
            ]
        );
    }

    #[test]
    fn a_value_that_fails_its_check_reads_empty_with_a_warning() {
        let text = "x codex /r reserve=a rpd=5 run_usd=0.0 rpm=5\nacct codex /r\nbad! codex /r\nshort codex\n";
        let accounts = ["acct".to_string()];
        let (rows, warn) = parse(text, &conf(&accounts));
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
    fn only_lists_the_names_read() {
        assert!(wants("", "a"));
        assert!(wants("b a", "a"));
        assert!(!wants("ab", "a"));
    }
}
