//! token-expiry - the one reader of `expires: YYYY-MM-DD` notes in rbw. The Sentinel watch
//! claude-acct-tokens runs it hourly (through `claude-acct check tokens`, which adds the Claude accounts
//! and calls [`check`] in-process).
//!
//!   token-expiry [--require <entry>...]
//!
//! Walks every rbw entry and reads the `expires:` line of its notes. A date names a token this check
//! tracks; `expires: never` is skipped (cloudflare-api-token); any other value trips, because a note
//! nobody can read is a token nobody watches. One line per token that is expired or inside
//! the 30-day warning window, naming the token, its date and the renew command;
//! `N tokens good` when none is. A --require entry must exist and carry a date: a missing one prints
//! `no token: <entry>` (a Claude account with no token has no other sign-in).
//! Exit 0 clean, 1 something to renew, 2 rbw missing or locked (printed as `unreadable:`, which the
//! watch reads as UNKNOWN, not a token fault: the 2026-11-24 reboot locked rbw, ar-3611).
//!
//! Renew commands are data: `<checkout>/.config/token-expiry/renew` (`$TOKEN_EXPIRY_RENEW`), one
//! `<name-prefix> <command>` row a line; the command gets the rest of the entry name appended. A name
//! no row matches reads `renew it at its vendor and update the rbw entry`. `$TOKEN_EXPIRY_NOW` stands
//! in for the clock.
//!
//! Scope today (ar-3936, 2026-11-30): the tokens whose rbw entry carries a date are the four Claude
//! setup tokens (claude-oauth-<account>). The gh PATs and the Forgejo token carry no `expires:` note
//! and no vendor read gives their date, so they are not tracked until an expiry source exists; adding
//! a token is one `expires: YYYY-MM-DD` line in its notes (and a renew row).
//! Usage and troubleshooting: docs/operations/claude-acct-tokens.md.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const TOKEN_WARN_DAYS: i64 = 30; // mechanism: the renew lead time a human needs, the doc's window
const USAGE: &str = "usage: token-expiry [--require <entry>...]";
const LOCKED: &str = "unreadable: rbw locked while tokens were read (rbw unlock)";

/// The check as `.local/bin/token-expiry` runs it: `args` after the name, the exit code.
pub fn cli(args: &[String]) -> i32 {
    let mut req = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match (a.as_str(), it.next()) {
            ("--require", Some(e)) if !e.is_empty() => req.push(e.clone()),
            _ => {
                eprintln!("{USAGE}");
                return 2;
            }
        }
    }
    check(&req, fleet_base::checkout::local().ok().as_deref())
}

/// Read every rbw entry's expiry and print the verdict; `require` must each exist and carry a date.
/// `local` is `<checkout>/.local`, where the renew file is found unless `$TOKEN_EXPIRY_RENEW` names one.
pub fn check(require: &[String], local: Option<&Path>) -> i32 {
    let renew = renew_file(local);
    let now = fleet_base::env_set("TOKEN_EXPIRY_NOW")
        .map(|n| n.trim().parse().unwrap_or(0))
        .unwrap_or_else(fleet_base::clock::now);
    if fleet_base::which("rbw").is_none() || !unlocked() {
        println!("unreadable: rbw is missing or locked, so no token was checked (rbw unlock)");
        return 2;
    }
    let list = match rbw_list() {
        Ok(l) => l,
        Err(out) => {
            println!(
                "unreadable: rbw list failed: {}",
                out.lines().next().unwrap_or("")
            );
            return 2;
        }
    };
    let mut scan = match scan_entries(&list, &renew, now) {
        Ok(sc) => sc,
        Err(rc) => return rc,
    };
    if !unlocked() {
        println!("{LOCKED}");
        return 2;
    }
    scan.missing(require, &renew);
    if !scan.lines.is_empty() {
        for l in &scan.lines {
            println!("{l}");
        }
        return 1;
    }
    println!("{} tokens good", scan.ok);
    0
}

/// What reading every rbw entry found: problem lines, the good count, the entry names with a date
/// (`seen`) and all entry names (`have`).
struct Scan {
    ok: u32,
    seen: HashSet<String>,
    have: HashSet<String>,
    lines: Vec<String>,
}

impl Scan {
    /// A line for each required name that has no dated entry.
    fn missing(&mut self, require: &[String], renew: &Path) {
        for r in require {
            if self.seen.contains(r) {
                continue;
            }
            if self.have.contains(r) {
                self.lines.push(format!(
                    "token: {r} carries no expires date: add expires: YYYY-MM-DD to its notes"
                ));
            } else {
                self.lines
                    .push(format!("no token: {r} ({})", renew_cmd(renew, r)));
            }
        }
    }
}

/// Judge one entry's expiry value against `now`, counting it good or adding its problem line.
fn judge_expiry(scan: &mut Scan, name: &str, val: &str, renew: &Path, now: i64) {
    match date_prefix(val).and_then(|d| day_epoch(d).map(|e| (d, e))) {
        Some((exp, end)) => {
            let days = (end - now) / crate::outcome_rows::DAY;
            if end < now {
                scan.lines.push(format!(
                    "token: {name} expired {exp}: {}",
                    renew_cmd(renew, name)
                ));
            } else if days <= TOKEN_WARN_DAYS {
                scan.lines.push(format!(
                    "token: {name} expires {exp}, in {days}d: {}",
                    renew_cmd(renew, name)
                ));
            } else {
                scan.ok += 1;
            }
        }
        None => scan.lines.push(format!(
            "token: {name} has an unreadable expiry (expires: {val}): write it as YYYY-MM-DD"
        )),
    }
}

/// Read each listed entry from rbw; Err carries the exit code after its message was printed.
fn scan_entries(list: &str, renew: &Path, now: i64) -> Result<Scan, i32> {
    let mut scan = Scan {
        ok: 0,
        seen: HashSet::new(),
        have: HashSet::new(),
        lines: Vec::new(),
    };
    for (id, name) in list.lines().filter_map(entry) {
        let raw = match rbw_get(&id) {
            Some(r) => r,
            None if !unlocked() => {
                println!("{LOCKED}");
                return Err(2);
            }
            None => {
                println!("unreadable: rbw could not read the entry {name}");
                return Err(2);
            }
        };
        scan.have.insert(name.clone());
        let Some(val) = expires(&raw).filter(|v| !v.is_empty() && !never(v)) else {
            continue;
        };
        scan.seen.insert(name.clone());
        judge_expiry(&mut scan, &name, &val, renew, now);
    }
    Ok(scan)
}

fn renew_file(local: Option<&Path>) -> PathBuf {
    match fleet_base::env_set("TOKEN_EXPIRY_RENEW") {
        Some(f) => PathBuf::from(f),
        None => local
            .and_then(Path::parent)
            .map(|c| c.join(".config/token-expiry/renew"))
            .unwrap_or_default(),
    }
}

/// `rbw unlocked`, its output dropped.
fn unlocked() -> bool {
    fleet_base::status(
        Command::new("rbw")
            .arg("unlocked")
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// `rbw list --fields id,name 2>&1`: its stdout and stderr in one stream, as `$(... 2>&1)` read it;
/// Err holds that text when it failed.
fn rbw_list() -> Result<String, String> {
    let run = || -> std::io::Result<(bool, String)> {
        let (mut r, w) = std::io::pipe()?;
        let mut cmd = Command::new("rbw");
        cmd.args(["list", "--fields", "id,name"])
            .stdout(w.try_clone()?)
            .stderr(w);
        let mut child = fleet_base::spawn(&mut cmd)?;
        // the parent's copies of the write end go with cmd, so the read ends when the child's do
        drop(cmd);
        let mut b = Vec::new();
        r.read_to_end(&mut b)?;
        let ok = child.wait()?.success();
        Ok((
            ok,
            String::from_utf8_lossy(&b)
                .trim_end_matches('\n')
                .to_string(),
        ))
    };
    match run() {
        Ok((true, out)) => Ok(out),
        Ok((false, out)) => Err(out),
        Err(e) => Err(format!("rbw: {e}")),
    }
}

/// `rbw get --raw <id>`, stdin and stderr closed; None when it failed.
fn rbw_get(id: &str) -> Option<String> {
    let o = fleet_base::output(
        Command::new("rbw")
            .args(["get", "--raw", id])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// One `id<TAB>name` row as `IFS=$'\t' read -r id name` splits it; None for a row with no id.
fn entry(row: &str) -> Option<(String, String)> {
    let row = row.trim_matches('\t');
    let (id, name) = row.split_once('\t').unwrap_or((row, ""));
    (!id.is_empty()).then(|| (id.to_string(), name.trim_start_matches('\t').to_string()))
}

/// The value of the first `expires:` line of the entry's notes, None when it has none or the entry is
/// not an object whose notes are text or absent (jq's `(.notes // "") | capture(...)` erring).
fn expires(raw: &str) -> Option<String> {
    let v = fleet_base::json::parse(raw)?;
    use fleet_base::json::Value;
    if !matches!(v, Value::Obj(_) | Value::Null) {
        return None;
    }
    let notes = match v.at("notes") {
        Value::Str(s) => s.as_str(),
        n if n.truthy() => return None,
        _ => "",
    };
    notes
        .split('\n')
        .find_map(|l| l.strip_prefix("expires:"))
        .map(|v| v.trim_start_matches(' ').to_string())
}

/// `never`, alone or followed by a character that is not a letter or digit.
fn never(v: &str) -> bool {
    v.strip_prefix("never")
        .is_some_and(|r| r.chars().next().is_none_or(|c| !c.is_alphanumeric()))
}

/// The `YYYY-MM-DD` the value opens with.
fn date_prefix(v: &str) -> Option<&str> {
    let d = v.get(..10)?;
    let shape = d.bytes().enumerate().all(|(i, b)| {
        if i == 4 || i == 7 {
            b == b'-'
        } else {
            b.is_ascii_digit()
        }
    });
    shape.then_some(d)
}

/// Local midnight of `YYYY-MM-DD`, as `date -d <day> +%s` reads it; None for a day the calendar has
/// not (mktime carries 2026-02-30 into March, `date` refuses it).
fn day_epoch(d: &str) -> Option<i64> {
    let e = fleet_base::clock::local_epoch(&format!("{d}T00:00"))?;
    (fleet_base::clock::local_day(e) == d).then_some(e)
}

/// The command that renews `name`: the first renew row whose prefix it starts with, given the rest
/// of the name; rows are read as `read -r prefix cmd` reads them, so a last line with no newline is
/// not one.
fn renew_cmd(file: &Path, name: &str) -> String {
    let text = std::fs::read(file)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    renew_of(&text, name)
}

fn renew_of(text: &str, name: &str) -> String {
    let rows = text.split_inclusive('\n').filter(|l| l.ends_with('\n'));
    for row in rows {
        let row = row.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\n');
        let (prefix, cmd) = row
            .split_once([' ', '\t'])
            .map(|(p, c)| (p, c.trim_start_matches([' ', '\t'])))
            .unwrap_or((row, ""));
        if prefix.is_empty() || prefix.starts_with('#') {
            continue;
        }
        if let Some(rest) = name.strip_prefix(prefix) {
            return format!("{cmd} {rest}");
        }
    }
    format!("renew it at its vendor and update the rbw entry {name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_expires_line_of_the_notes_is_read() {
        let raw = r#"{"notes":"tok\n\nminted: 2026-01-01\nexpires:   2026-12-05 x\nexpires: 2027-01-01\n"}"#;
        assert_eq!(expires(raw).as_deref(), Some("2026-12-05 x"));
        assert_eq!(expires(r#"{"notes":"just a note"}"#), None);
        assert_eq!(expires(r#"{"notes":null}"#), None);
        assert_eq!(expires(r#"{"notes":3}"#), None);
        assert_eq!(expires("not json"), None);
        assert_eq!(expires(r#"{"notes":"expires:"}"#).as_deref(), Some(""));
    }

    #[test]
    fn never_alone_or_before_a_non_word_character_is_untracked() {
        assert!(never("never"));
        assert!(never("never (cloudflare)"));
        assert!(!never("nevermore"));
        assert!(!never("soon"));
    }

    #[test]
    fn a_date_is_a_calendar_day_at_the_start_of_the_value() {
        assert_eq!(date_prefix("2026-12-05 extra"), Some("2026-12-05"));
        assert_eq!(date_prefix("2026-1-05"), None);
        assert_eq!(date_prefix("soon"), None);
        assert!(day_epoch("2026-12-05").is_some());
        assert!(day_epoch("2026-02-30").is_none());
        assert!(day_epoch("2026-13-01").is_none());
    }

    #[test]
    fn rows_split_as_read_splits_them() {
        assert_eq!(entry("a\tb c"), Some(("a".into(), "b c".into())));
        assert_eq!(entry("\ta\t\tb\t"), Some(("a".into(), "b".into())));
        assert_eq!(entry(""), None);
    }

    #[test]
    fn a_renew_row_takes_the_rest_of_the_name_and_a_last_line_with_no_newline_is_no_row() {
        let rows = "# comment\nclaude-oauth- claude-acct setup-token --renew\ntok- renew-tok";
        assert_eq!(
            renew_of(rows, "claude-oauth-alt"),
            "claude-acct setup-token --renew alt"
        );
        assert_eq!(
            renew_of(rows, "tok-a"),
            "renew it at its vendor and update the rbw entry tok-a"
        );
        assert_eq!(renew_of("tok-  renew-tok \n", "tok-a"), "renew-tok a");
    }
}
