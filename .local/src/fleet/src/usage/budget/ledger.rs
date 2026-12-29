//! The ledger: one bill a line, `name kind usd_month [k=v ...]`, a `#` to the end of a line a comment.

use std::path::Path;

/// The kinds a ledger line may name, each with exactly one reader.
pub(super) const KINDS: [&str; 5] = ["subscription", "litellm", "github", "aws", "digitalocean"];

/// A line's `usd_month`: a fee, `-` (its system holds the cap) or `?` (the price is not known).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Fee {
    Usd(f64),
    Metered,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Bill {
    pub name: String,
    pub kind: String,
    pub fee: Fee,
    /// `ref=`, by default the line's name.
    pub reference: String,
    pub paid_by: Option<String>,
    pub project: Option<String>,
    pub lane: Option<String>,
    pub account: Option<String>,
    pub budget: Option<String>,
    /// `renews=`: the day of the month a subscription charges.
    pub renews: Option<u32>,
}

/// The bills of the ledger at `path`, or the first bad line's refusal.
pub(super) fn read(path: &Path) -> Result<Vec<Bill>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("agent-usage budget: {}: {e}", path.display()))?;
    parse(&text, &path.display().to_string())
}

pub(super) fn parse(text: &str, path: &str) -> Result<Vec<Bill>, String> {
    let mut bills = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let refuse = |why: String| format!("agent-usage budget: {path}:{}: {why}", i + 1);
        let words: Vec<&str> = raw
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if words.is_empty() {
            continue;
        }
        if words.len() < 3 || !KINDS.contains(&words[1]) {
            return Err(refuse(format!(
                "want `name kind usd_month [ref=...]`, kind one of {}",
                KINDS.join(", ")
            )));
        }
        let kind = words[1];
        let fee = match words[2] {
            "-" => Fee::Metered,
            "?" => Fee::Unknown,
            usd => Fee::Usd(
                usd.parse()
                    .map_err(|_| refuse(format!("usd_month '{usd}' is not a number, - or ?")))?,
            ),
        };
        if kind != "subscription" && fee != Fee::Metered {
            return Err(refuse(format!(
                "a {kind} bill's cap comes from its system; write -"
            )));
        }
        let opts = options(&words[3..]).map_err(refuse)?;
        let opt = |k: &str| {
            opts.iter()
                .find(|(have, _)| *have == k)
                .map(|(_, v)| v.to_string())
        };
        let renews = renews(kind, opt("renews")).map_err(refuse)?;
        bills.push(Bill {
            name: words[0].to_string(),
            kind: kind.to_string(),
            fee,
            reference: opt("ref").unwrap_or_else(|| words[0].to_string()),
            paid_by: opt("paid_by"),
            project: opt("project"),
            lane: opt("lane"),
            account: opt("account"),
            budget: opt("budget"),
            renews,
        });
    }
    Ok(bills)
}

/// The `k=v` words of a line; a later k= wins, as a dict built from the line does.
fn options<'a>(words: &[&'a str]) -> Result<Vec<(&'a str, &'a str)>, String> {
    let mut opts: Vec<(&str, &str)> = Vec::new();
    for (k, v) in words.iter().filter_map(|o| o.split_once('=')) {
        match opts.iter_mut().find(|(have, _)| *have == k) {
            Some(slot) => slot.1 = v,
            None => opts.push((k, v)),
        }
    }
    for (k, v) in &opts {
        let ok = !v.is_empty()
            && v.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
        if !ok {
            return Err(format!("{k}='{v}': letters, digits, _ . - only"));
        }
    }
    Ok(opts)
}

/// `renews=`: a subscription's charge day, refused on any other kind.
fn renews(kind: &str, day: Option<String>) -> Result<Option<u32>, String> {
    match day {
        None => Ok(None),
        Some(_) if kind != "subscription" => Err(format!(
            "renews= is a subscription's charge day; a {kind} bill has none"
        )),
        Some(day) => month_day(&day)
            .map(Some)
            .ok_or_else(|| format!("renews={day}: want a day of the month, 1 to 31")),
    }
}

/// `1` to `31` written plainly: no sign, no leading zero.
fn month_day(s: &str) -> Option<u32> {
    let n: u32 = s.parse().ok()?;
    ((1..=31).contains(&n) && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()))
        .then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_its_fee_options_and_default_ref() {
        let b = parse(
            "# note\nmain subscription 100 renews=26 # fee\ngh github - ref=Org lane=ci\n",
            "L",
        )
        .unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(
            (b[0].fee, b[0].reference.as_str(), b[0].renews),
            (Fee::Usd(100.0), "main", Some(26))
        );
        assert_eq!(
            (b[1].fee, b[1].reference.as_str(), b[1].lane.as_deref()),
            (Fee::Metered, "Org", Some("ci"))
        );
    }

    #[test]
    fn bad_lines_are_refused_with_their_number() {
        let bad = |line: &str| parse(&format!("ok digitalocean -\n{line}\n"), "L").unwrap_err();
        assert!(bad("x cloud 5").starts_with("agent-usage budget: L:2: want `name kind usd_month"));
        assert!(bad("x subscription five").contains("usd_month 'five' is not a number"));
        assert!(
            bad("x digitalocean 40").contains("a digitalocean bill's cap comes from its system")
        );
        assert!(bad("x digitalocean - ref=a\"b").contains("letters, digits, _ . - only"));
        for day in ["0", "32", "07", "2026-12-26", "+3"] {
            assert!(
                bad(&format!("x subscription 5 renews={day}")).contains(":2: renews="),
                "{day}"
            );
        }
        assert!(bad("x litellm - renews=3").contains("a litellm bill has none"));
    }

    #[test]
    fn a_good_charge_day_reads_negative_control() {
        for (s, n) in [("1", 1), ("9", 9), ("19", 19), ("31", 31)] {
            assert_eq!(month_day(s), Some(n));
        }
    }
}
