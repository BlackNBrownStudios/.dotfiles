//! trainee.sh's depth 0: an item's points, whether its kind takes a trainee, and the kind of
//! no-diff a trainee run declared.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! item-points                            an item's points, from its row or its task's #pts/N, or nothing (trainee.sh)
//! trainee-kind-ok --kinds F KIND         exit 0 when the kind registry F lets a trainee take KIND, else 1 (trainee.sh)
//! no-diff-kind FILE                      the kind of no-diff FILE's first line declares, the file then removed; nothing with no file (trainee.sh)

use super::op::{item, line, Ops};
use crate::call::{emit, Call};
use crate::ere::word_char;
use crate::json::Value;

/// The item's points: its board row's now (`points`, which runnable joins from the board), else the
/// #pts/N its task was queued with (any case, the digits ending at a non-word character), or none.
/// The row is the one size store: a row sized after it was queued kept its item off every trainee.
pub fn points(it: &Value) -> Option<String> {
    let p = it.at("points").text();
    if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
        return Some(p);
    }
    let task = match it.at("task") {
        Value::Str(t) => t.as_str(),
        v if !v.truthy() => "",
        _ => return None,
    };
    let low = task.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = low[from..].find("#pts/") {
        let start = from + i + 5;
        let n = task[start..].bytes().take_while(u8::is_ascii_digit).count();
        let next = task[start + n..].chars().next();
        if n > 0 && !next.is_some_and(word_char) {
            return Some(task[start..start + n].to_string());
        }
        from = start;
    }
    None
}

/// Whether kinds.json (`kinds`, its text; None when there is none to read) lets a trainee take a
/// row of `kind`: its `trainee` flag, or with none, the kind is not `human_only`. No kind, a kind
/// the registry lacks, or no registry passes, as load_kinds lets such a row dispatch; a registry
/// that does not parse, or a kind entry that is no object, refuses.
pub fn kind_ok(kinds: Option<&str>, kind: &str) -> bool {
    let Some(text) = kinds.filter(|_| !kind.is_empty()) else {
        return true;
    };
    let Some(reg) = crate::json::parse(text.trim()) else {
        return false;
    };
    let entry = match &reg {
        Value::Obj(_) | Value::Null => reg.at(kind),
        _ => return false,
    };
    match entry {
        Value::Obj(_) => match entry.at("trainee") {
            Value::Null => entry.at("human_only") != &Value::Bool(true),
            t => t == &Value::Bool(true),
        },
        v => !v.truthy(),
    }
}

/// The kind of no-diff a trainee declared on the first line of its worktree's .no-diff (`first`,
/// that line's bytes; trainee_brief): already-fixed, blocked, or other for a line whose first word
/// is neither. Its first word reads in lower case with `_` as `-`, and "already fixed" as
/// already-fixed. The kind is a word the run chose from the brief, never read out of its message.
pub fn no_diff_kind(first: &[u8]) -> &'static str {
    let line: Vec<u8> = first
        .iter()
        .map(|b| {
            if *b == b'_' {
                b'-'
            } else {
                b.to_ascii_lowercase()
            }
        })
        .skip_while(|b| b.is_ascii_whitespace() || *b == 0x0b)
        .collect();
    let mut line = line.as_slice();
    let fixed;
    if let Some(rest) = line.strip_prefix(b"already") {
        let gap = rest
            .iter()
            .take_while(|b| b.is_ascii_whitespace() || **b == 0x0b)
            .count();
        if gap > 0 && rest[gap..].starts_with(b"fixed") {
            fixed = [b"already-fixed".as_slice(), &rest[gap + 5..]].concat();
            line = &fixed;
        }
    }
    let word = &line[..line
        .iter()
        .take_while(|b| b.is_ascii_lowercase() || **b == b'-')
        .count()];
    match word {
        b"already-fixed" => "already-fixed",
        b"blocked" => "blocked",
        _ => "other",
    }
}

pub(crate) const OPS: &Ops = &[
    ("item-points", &[], 0, |c| Ok(line(points(&item(c)?)))),
    ("trainee-kind-ok", &["--kinds"], 1, trainee_kind_ok),
    ("no-diff-kind", &[], 1, no_diff_kind_op),
];

fn trainee_kind_ok(c: &Call) -> Result<i32, String> {
    let kind = c.words.first().map_or("", String::as_str);
    // a registry that cannot be opened passes, as `[ -r ]` let it; one that opens but does not read refuses
    let text = match std::fs::File::open(c.flag("--kinds").unwrap_or("")) {
        Ok(mut f) => {
            let mut t = String::new();
            Some(std::io::Read::read_to_string(&mut f, &mut t).map_or(String::new(), |_| t))
        }
        Err(_) => None,
    };
    Ok(if kind_ok(text.as_deref(), kind) { 0 } else { 1 })
}

fn no_diff_kind_op(c: &Call) -> Result<i32, String> {
    let f = std::path::Path::new(c.word(0, "a file")?);
    if !f.is_file() {
        return Ok(0);
    }
    let text = std::fs::read(f).unwrap_or_default();
    let first = text.split(|b| *b == b'\n').next().unwrap_or(&[]);
    // removed before the diff is saved, so it never counts as the run's diff
    let _ = std::fs::remove_file(f);
    emit(no_diff_kind(first));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn points_read_the_row_then_the_task_tag() {
        assert_eq!(
            points(&v(r##"{"points":3,"task":"x #pts/8"}"##)).as_deref(),
            Some("3")
        );
        assert_eq!(points(&v(r##"{"points":"5"}"##)).as_deref(), Some("5"));
        assert_eq!(
            points(&v(r##"{"points":null,"task":"fix #PTS/13 now"}"##)).as_deref(),
            Some("13")
        );
        assert_eq!(
            points(&v(r##"{"task":"#pts/2_ then #pts/7-"}"##)).as_deref(),
            Some("7")
        );
        assert_eq!(
            points(&v(r##"{"task":"end #pts/21"}"##)).as_deref(),
            Some("21")
        );
        // NEGATIVE CONTROL: a tag glued to a word, a bare tag and a fraction carry no points
        assert_eq!(points(&v(r##"{"task":"#pts/3x #pts/ #pts/"}"##)), None);
        assert_eq!(points(&v(r##"{"points":2.5}"##)), None);
        assert_eq!(points(&Value::Null), None);
    }

    #[test]
    fn a_kind_takes_a_trainee_by_its_flag_else_by_not_being_human_only() {
        let reg = r##"{"fix":{"trainee":true},"docs":{},"ops":{"human_only":true},
            "plan":{"trainee":false,"human_only":false},"odd":"x","off":false}"##;
        for k in ["fix", "docs", "unknown", "off", ""] {
            assert!(kind_ok(Some(reg), k), "{k}");
        }
        assert!(kind_ok(None, "ops"));
        // NEGATIVE CONTROL: a refusing flag, human_only, a broken entry or registry refuse
        for k in ["ops", "plan", "odd"] {
            assert!(!kind_ok(Some(reg), k), "{k}");
        }
        assert!(!kind_ok(Some("{bad"), "fix"));
        assert!(!kind_ok(Some("[1]"), "fix"));
    }

    #[test]
    fn no_diff_kind_reads_the_first_word() {
        assert_eq!(
            no_diff_kind(b"  Already Fixed: #6123 did it"),
            "already-fixed"
        );
        assert_eq!(no_diff_kind(b"already_fixed"), "already-fixed");
        assert_eq!(no_diff_kind(b"BLOCKED on the gate"), "blocked");
        // NEGATIVE CONTROL: any other word, a longer one or none is other
        assert_eq!(no_diff_kind(b"blocked-ish"), "other");
        assert_eq!(no_diff_kind(b"already fixedly"), "other");
        assert_eq!(no_diff_kind(b"done"), "other");
        assert_eq!(no_diff_kind(b""), "other");
    }
}
