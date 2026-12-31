//! The phone side of agent-sms: the allowlist, the shell a listed phone is reached through (adb
//! here, or adb over ssh on the host its USB is on), and one poll of every listed phone's inbox.

use std::collections::BTreeSet;
use std::process::Command;

/// One allowlisted phone.
pub struct Phone {
    pub serial: String,
    pub name: String,
}

/// The allowlist's phones: one `<serial> <name>` a line, `#` to the end of a line a comment.
pub fn phones(text: &str) -> Vec<Phone> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split('#').next().unwrap_or("").split_whitespace();
            let (serial, name) = (w.next()?, w.next()?);
            Some(Phone {
                serial: serial.into(),
                name: name.into(),
            })
        })
        .collect()
}

/// How the listed phones are reached: the serials this machine's adb sees are read here, any
/// other over ssh to `host`.
pub struct Reach {
    pub host: String,
    attached: BTreeSet<String>,
}

impl Reach {
    /// With `host` "local" every listed phone is read here; else the serials `adb devices` lists
    /// as `device` (none when adb is not on this machine).
    pub fn new(host: &str, phones: &[Phone]) -> Reach {
        let attached = if host == "local" {
            phones.iter().map(|p| p.serial.clone()).collect()
        } else if fleet_base::which("adb").is_some() {
            let (_, out) = fleet_base::code_and_out(Command::new("adb").arg("devices"));
            out.lines()
                .skip(1)
                .filter_map(|l| {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    (f.get(1) == Some(&"device")).then(|| f[0].to_string())
                })
                .collect()
        } else {
            BTreeSet::new()
        };
        Reach {
            host: host.into(),
            attached,
        }
    }

    /// A command in the phone's shell: Ok its stdout, carriage returns and trailing newlines
    /// dropped, or Err the last line of its stderr when it failed.
    pub fn shell(&self, serial: &str, cmd: &str) -> Result<String, String> {
        let mut c = if self.attached.contains(serial) {
            let mut c = Command::new("adb");
            c.args(["-s", serial, "shell", cmd]);
            c
        } else {
            let mut c = Command::new("ssh");
            let remote = format!(
                "adb -s {} shell {}",
                fleet_base::quoted(serial),
                fleet_base::quoted(cmd)
            );
            c.args([
                "-T",
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=10",
                &self.host,
                &remote,
            ]);
            c
        };
        match fleet_base::output(&mut c) {
            Ok(o) if o.status.success() => Ok(clean(&String::from_utf8_lossy(&o.stdout))),
            Ok(o) => Err(last_line(&String::from_utf8_lossy(&o.stderr)).into()),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Output as `$(...)` holds it with its carriage returns removed.
fn clean(s: &str) -> String {
    s.replace('\r', "").trim_end_matches('\n').to_string()
}

/// The last line of a text, as `tail -n 1` prints it.
pub fn last_line(s: &str) -> &str {
    s.trim_end_matches('\n').rsplit('\n').next().unwrap_or("")
}

/// True when a content query answered with rows or the empty answer. adb's own chatter lines
/// before it ("* daemon started successfully") are skipped, so they are not a refusal. Anything
/// else (a SecurityException printed with exit 0) is a failed read, not an empty one.
pub fn is_inbox(out: &str) -> bool {
    let first = out.lines().find(|l| !l.starts_with("* ")).unwrap_or("");
    first == "No result found."
        || first
            .strip_prefix("Row: ")
            .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// The texts of a `content query --projection date:body` answer, `(date, body)`: a body that runs
/// over several lines is joined with spaces.
pub fn texts(out: &str) -> Vec<(i64, String)> {
    let mut rows: Vec<(i64, String)> = Vec::new();
    for line in out.lines() {
        if let Some((date, body)) = row_start(line) {
            rows.push((date, body.into()));
        } else if let Some((_, b)) = rows.last_mut() {
            b.push(' ');
            b.push_str(line);
        }
    }
    rows
}

/// `Row: <n> date=<ms>, body=<text>`, as `(ms, text)`.
fn row_start(line: &str) -> Option<(i64, &str)> {
    let rest = line.strip_prefix("Row: ")?;
    let (n, rest) = rest.split_once(" date=")?;
    let (date, body) = rest.split_once(", body=")?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    (digits(n) && digits(date)).then(|| (date.parse().unwrap_or(i64::MAX), body))
}

/// What the polls of one run have heard: the phones that read their inbox at some poll, and the
/// last poll's failure line of each phone that failed it.
#[derive(Default)]
pub struct Polls {
    heard: BTreeSet<String>,
    errs: Vec<(String, String)>,
}

/// One poll's answer.
pub enum Poll {
    /// A text in the window held a code.
    Code(String),
    /// No code, at least one phone read its inbox or none refused.
    None,
    /// No phone has read its inbox at any poll and one refused the read (a revoked READ_SMS, which
    /// a retry does not fix).
    Refused,
}

impl Polls {
    /// Read every listed phone's inbox from `since_ms` on, and give the code in the newest text
    /// that `matches` and holds one.
    pub fn poll(
        &mut self,
        phones: &[Phone],
        reach: &Reach,
        since_ms: i64,
        matches: &dyn Fn(&str) -> bool,
    ) -> Poll {
        let query = format!("content query --uri content://sms/inbox --projection date:body --where 'date>{since_ms}' --sort 'date DESC'");
        let mut rows = Vec::new();
        let mut refused = false;
        self.errs.clear();
        for p in phones {
            let out = match reach.shell(&p.serial, &query) {
                Ok(o) if is_inbox(&o) => o,
                Ok(o) => {
                    let why = format!("{} refused the SMS read: {}", p.name, last_line(&o));
                    self.errs.push((p.name.clone(), why));
                    refused = true;
                    continue;
                }
                Err(e) => {
                    self.errs
                        .push((p.name.clone(), format!("{} did not answer: {e}", p.name)));
                    continue;
                }
            };
            self.heard.insert(p.name.clone());
            rows.extend(texts(&out));
        }
        if self.heard.is_empty() && refused {
            return Poll::Refused;
        }
        rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        rows.into_iter()
            .filter(|(_, body)| matches(body))
            .find_map(|(_, body)| super::code::first_code(&body))
            .map_or(Poll::None, Poll::Code)
    }

    /// The last poll's failure line of each phone that read its inbox at no poll (with `all`, of
    /// every phone), joined with "; "; a phone that read once and failed later (a USB or adb blip)
    /// is left out.
    pub fn faults(&self, phones: &[Phone], all: bool) -> String {
        phones
            .iter()
            .filter(|p| all || !self.heard.contains(&p.name))
            .flat_map(|p| self.errs.iter().filter(move |(n, _)| *n == p.name))
            .map(|(_, why)| why.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_allowlist_skips_comments_and_lines_with_no_name() {
        let p = phones("# c\nS21 s21\nONE oneplus   # trailing\nLONE\n\n");
        let got: Vec<_> = p
            .iter()
            .map(|p| (p.serial.as_str(), p.name.as_str()))
            .collect();
        assert_eq!(got, [("S21", "s21"), ("ONE", "oneplus")]);
    }

    #[test]
    fn adb_chatter_is_not_an_answer_and_a_refusal_is_not_an_inbox() {
        assert!(is_inbox("* daemon started successfully\nNo result found."));
        assert!(is_inbox("Row: 0 date=1, body=x"));
        assert!(!is_inbox(
            "Error while accessing provider:sms\njava.lang.SecurityException"
        ));
        assert!(!is_inbox(""));
        assert!(!is_inbox("Row: x"));
    }

    #[test]
    fn a_body_over_lines_is_one_text() {
        let t =
            texts("Row: 0 date=5, body=Initech sign-in\nyour code: 905512\nRow: 1 date=7, body=b");
        assert_eq!(
            t,
            [
                (5, "Initech sign-in your code: 905512".into()),
                (7, "b".into())
            ]
        );
    }

    #[test]
    fn last_line_is_tails() {
        assert_eq!(last_line("a\nb\n"), "b");
        assert_eq!(last_line(""), "");
    }
}
