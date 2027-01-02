//! The PRs a queue item names, read by fleet-bench's reports and agent-land's comeback gate.

use fleet_base::json::Value;

fn class(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'.' | b'-')
}

/// The end of the run of `[a-z0-9_.-]` that starts at `i`.
fn run(b: &[u8], i: usize) -> usize {
    i + b[i..].iter().take_while(|&&c| class(c)).count()
}

/// `([a-z0-9_.-]+/[a-z0-9_.-]+)(?:#|/pulls?/)([0-9]+)` at `i`: where it ends, with its two groups.
fn pr_at(b: &[u8], i: usize) -> Option<(usize, &[u8], &[u8])> {
    let a = run(b, i);
    if a == i || b.get(a) != Some(&b'/') {
        return None;
    }
    let r = run(b, a + 1);
    if r == a + 1 {
        return None;
    }
    let after = &b[r..];
    let skip = if after.first() == Some(&b'#') {
        1
    } else if after.starts_with(b"/pull/") {
        6
    } else if after.starts_with(b"/pulls/") {
        7
    } else {
        return None;
    };
    let n = r + skip;
    let end = n + b[n..].iter().take_while(|c| c.is_ascii_digit()).count();
    (end > n).then_some((end, &b[i..r], &b[n..end]))
}

/// Every PR an item names (`pr` and `prs`, owner/repo#N or a pull URL), as lowercase
/// `owner/repo#N`. A bare number names no repo, so it credits nothing: PR numbers repeat.
pub fn prkeys(item: &Value) -> Vec<String> {
    let text = [item.at("pr"), item.at("prs")]
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        match pr_at(b, i) {
            Some((end, repo, num)) => {
                out.push(format!(
                    "{}#{}",
                    String::from_utf8_lossy(repo),
                    String::from_utf8_lossy(num)
                ));
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn prkeys_are_the_lowercase_prs_an_item_names_and_a_bare_number_names_none() {
        for (item, want) in [
            (r#"{"pr":"O/R#12"}"#, vec!["o/r#12"]),
            (
                r#"{"pr":"o/r#1","prs":"https://github.com/A-b/c.d/pull/7 x/y/pulls/8"}"#,
                vec!["o/r#1", "a-b/c.d#7", "x/y#8"],
            ),
            (r#"{"pr":"12"}"#, vec![]),
            (r#"{"pr":12,"prs":"o/r#"}"#, vec![]),
            (r#"{}"#, vec![]),
            (r#"{"pr":"codeberg.org/o/r#3"}"#, vec!["o/r#3"]),
            (r#"{"pr":"o/r/pulls/9, #5, 12"}"#, vec!["o/r#9"]),
            (r#"{"pr":"no/slash#"}"#, vec![]),
            (r#"{"pr":7,"prs":null}"#, vec![]),
            (r#"{"pr":"o/r#1#2"}"#, vec!["o/r#1"]),
            (
                r#"{"pr":"o/r#1","prs":"https://x/O/R/pull/2 junk"}"#,
                vec!["o/r#1", "o/r#2"],
            ),
        ] {
            assert_eq!(prkeys(&v(item)), want, "{item}");
        }
    }
}
