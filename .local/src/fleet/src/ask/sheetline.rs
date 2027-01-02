//! A decision sheet's lines (ar-13132): fleet-dispatch appends each as ` - <row> (<rec>): <text>` to a pending
//! sheet's context (`agent-ask line`, due.rs; `src/dispatch/sheet.rs` writes them), and `agent-ask unline` takes a
//! finished row's line off again.

use super::consent;
use super::due::Out;
use super::sys::Env;
use fleet_store::store::set;

/// `agent-ask unline <id> <row>...`: each named row's line comes off a pending decision sheet
/// (ar-13132), the rest kept in order. rc 1 when the ask is not pending, 0 when nothing named is on it.
pub fn unline(env: &Env, words: &[String]) -> Out {
    let id = words.first().map_or("", String::as_str);
    let rows = words.get(1..).unwrap_or_default();
    if id.is_empty() || id.starts_with('-') || rows.is_empty() {
        eprintln!("usage: agent-ask unline <id> <row>...");
        return (String::new(), 2);
    }
    let Some(f) = env.find(id) else {
        eprintln!("agent-ask: no ask '{id}'");
        return (String::new(), 1);
    };
    if let Some(why) = consent::fixed(&env.ask(&f)) {
        eprintln!("agent-ask unline: {why}");
        return (String::new(), 2);
    }
    let rc = set::locked(&f, false, || {
        let a = env.ask(&f);
        if a.get("status") != "pending" {
            return Ok(1);
        }
        let kept = without_lines(a.get("context"), rows);
        if kept == a.get("context") {
            return Ok(0);
        }
        let pairs = [("context".to_string(), kept)];
        Ok(if set::set_fields(&f, &pairs, true).is_ok() {
            0
        } else {
            3
        })
    })
    .unwrap_or(3);
    match rc {
        0 => env.changed(),
        3 => eprintln!("agent-ask: could not write {id}; nothing taken off"),
        _ => eprintln!("agent-ask: {id} is not pending; nothing taken off"),
    }
    (String::new(), rc)
}

/// The row id a sheet line opens with, `<prefix>-<digits> (`, else None.
fn line_row(s: &str) -> Option<&str> {
    let pre = s.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let rest = s[pre..].strip_prefix('-')?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (pre > 0 && digits > 0 && rest[digits..].starts_with(" (")).then(|| &s[..pre + 1 + digits])
}

/// A decision sheet's lines in order, each `(row, line)`: fleet-dispatch appends each as
/// ` - <row> (<rec>): <text>` (`src/dispatch/sheet.rs`), so a line starts at each " - " followed by a
/// row id and a bracket. `start` is where its " - " sits; the terms ahead of the first are no line.
pub(crate) fn sheet_lines(context: &str) -> Vec<(usize, String, String)> {
    let starts: Vec<(usize, &str)> = context
        .match_indices(" - ")
        .filter_map(|(i, _)| line_row(&context[i + 3..]).map(|r| (i, r)))
        .collect();
    starts
        .iter()
        .enumerate()
        .map(|(n, &(i, row))| {
            let end = starts.get(n + 1).map_or(context.len(), |s| s.0);
            (i, row.to_string(), context[i + 3..end].to_string())
        })
        .collect()
}

/// The context with each line of a row in `rows` cut, with the " - " before it.
fn without_lines(context: &str, rows: &[String]) -> String {
    let lines = sheet_lines(context);
    let head = lines.first().map_or(context.len(), |l| l.0);
    let mut out = context[..head].to_string();
    for (_, row, line) in &lines {
        if !rows.iter().any(|r| r == row) {
            out.push_str(" - ");
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_line_starts_at_a_row_id_and_a_bracket_and_a_dash_in_its_text_is_no_line() {
        let ctx = "terms - like gm-4 sheet. Lines: - ar-1 (start): a - b - bnb-22 (sheet, capability: pay): c";
        let rows: Vec<(String, String)> = sheet_lines(ctx)
            .into_iter()
            .map(|(_, r, l)| (r, l))
            .collect();
        assert_eq!(
            rows,
            [
                ("ar-1".to_string(), "ar-1 (start): a - b".to_string()),
                (
                    "bnb-22".to_string(),
                    "bnb-22 (sheet, capability: pay): c".to_string()
                ),
            ]
        );
        assert_eq!(
            without_lines(ctx, &["ar-1".into()]),
            "terms - like gm-4 sheet. Lines: - bnb-22 (sheet, capability: pay): c"
        );
        assert_eq!(
            without_lines(ctx, &["ar-1".into(), "bnb-22".into()]),
            "terms - like gm-4 sheet. Lines:"
        );
        assert_eq!(without_lines(ctx, &["ar-9".into()]), ctx);
        assert!(sheet_lines("Lines:").is_empty());
    }
}
