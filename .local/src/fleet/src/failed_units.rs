//! The failed user units: the one reader of `systemctl --user list-units --failed` and the one parser of its lines,
//! shared by fleet-bench's triage (its fix(unit) rows and reset-failed sweep) and agent-queue's red close
//! (queue/redclose.rs unit_check), which sit in different layers (.config/shape-grow/coupling.conf).

use std::process::{Command, Stdio};

/// "<unit> TAB <Result> TAB <LoadState> TAB <Transient>" for each failed user unit, asked of `systemctl` (its argv
/// words, a stub in tests); None when it cannot list them, so a reader can tell "none failed" from "could not read".
pub fn read(systemctl: &[String]) -> Option<String> {
    let call = |extra: &[&str]| {
        let (prog, args) = systemctl.split_first()?;
        let out = fleet_base::output(
            Command::new(prog)
                .args(args)
                .arg("--user")
                .args(extra)
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()?;
        Some((
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        ))
    };
    let list = call(&["list-units", "--failed", "--plain", "--no-legend"])
        .filter(|(ok, _)| *ok)?
        .1;
    let mut out = String::new();
    for u in list.lines().filter_map(|l| l.split_whitespace().next()) {
        let show = |p: &str| {
            let v = call(&["show", "-p", p, "--value", u])
                .map(|(_, o)| o)
                .unwrap_or_default();
            v.trim_end_matches('\n').to_string()
        };
        out += &format!(
            "{u}\t{}\t{}\t{}\n",
            show("Result"),
            show("LoadState"),
            show("Transient")
        );
    }
    Some(out)
}

/// read's lines as (unit, Result or `unknown`, LoadState, Transient); a line with no unit is none.
pub fn lines(text: &str) -> impl Iterator<Item = (&str, &str, &str, &str)> {
    text.lines().filter_map(|l| {
        let mut f = l.splitn(4, '\t');
        let u = f.next().filter(|u| !u.is_empty())?;
        let res = f.next().filter(|r| !r.is_empty()).unwrap_or("unknown");
        Some((u, res, f.next().unwrap_or(""), f.next().unwrap_or("")))
    })
}

/// The Result of `unit` when read's lines list it as failed, else none.
pub fn result_of<'a>(text: &'a str, unit: &str) -> Option<&'a str> {
    lines(text)
        .find(|(u, ..)| *u == unit)
        .map(|(_, res, ..)| res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_of_names_a_listed_unit_and_nothing_else() {
        let t = "a.timer\tdone\tloaded\tno\nb.service\t\tnot-found\tno\n";
        assert_eq!(result_of(t, "a.timer"), Some("done"));
        assert_eq!(result_of(t, "b.service"), Some("unknown"));
        assert_eq!(result_of(t, "a"), None);
        assert_eq!(result_of("", "a.timer"), None);
    }
}
