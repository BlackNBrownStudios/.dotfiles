//! `agent-usage changelog`: a version's agent sessions as markdown, for its note.

use agent_core::fmt::{counted, noun, tokens, usd};

use super::registry::{self, Row, COST, EDITS, ID, LABEL, MODELS, TOKENS, UPDATED};

/// `changelog <project> --since E [--until E]`; an empty window prints nothing.
pub fn run(argv: &[String]) -> i32 {
    let a = match super::args(argv, &["--since", "--until"], &[]) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    if a.what.is_empty() {
        return super::usage("changelog <project> --since E");
    }
    let mut rows = registry::rows(
        &agent_core::store::path("sessions"),
        &a.what,
        a.value("--since", "0"),
    );
    if let Some(until) = a.value("--until", "0").parse().ok().filter(|u| *u > 0.0) {
        rows.retain(|r| r.n(UPDATED) <= until);
    }
    match rows.is_empty() {
        true => 0,
        false => super::put(&markdown(&rows)),
    }
}

/// The section. No duration: a transcript's first-to-last span counts the nights a resumed session
/// sat idle, so it would read as "this took 201h".
fn markdown(rows: &[Row]) -> String {
    let sum = |i: usize| registry::sum(rows, i);
    let nocost = registry::uncosted(rows);
    let mut out = format!(
        "## Agent work\n\n{} - {:.0} edits - {} tokens - {}\n\n",
        counted(rows.len(), "session"),
        sum(EDITS),
        tokens(Some(sum(TOKENS))),
        usd(sum(COST)),
    );
    for r in rows {
        let id = fleet_base::json::head(&r.0[ID], 8);
        // `<synthetic>` is a Claude Code internal, not a model anyone chose; `-` is none.
        let models: Vec<&str> = r.0[MODELS]
            .split(',')
            .filter(|m| !m.starts_with('<') && *m != "-")
            .collect();
        let cost = match r.nocost() {
            true => "cost not tracked".into(),
            false => usd(r.n(COST)),
        };
        out += &format!(
            "- `{id}` {}\n  {} edits - {} tok - {cost}",
            r.0[LABEL].trim_end(),
            r.0[EDITS],
            tokens(Some(r.n(TOKENS))),
        );
        if !models.is_empty() {
            out += &format!(" - {}", models.join("+"));
        }
        out.push('\n');
    }
    if nocost > 0 {
        out += &format!(
            "\n{} ran before telemetry was enabled; {} cost is not recoverable and is excluded from the total above.\n",
            counted(nocost, "session"),
            noun(nocost, "its", "their"),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(line: &str) -> Row {
        Row(line.split('|').map(String::from).collect())
    }

    #[test]
    fn a_known_cost_is_dollars_and_an_unknown_one_is_words() {
        let got = markdown(&[
            row("0123456789|3000|6|0|1|1200000|<synthetic>,m2,m3|0|no cost  "),
            row("s1|2000|5|1.5|0|100|-|60|known"),
        ]);
        assert_eq!(
            got,
            "## Agent work\n\n2 sessions - 11 edits - 1.2M tokens - $1.50\n\n\
             - `01234567` no cost\n  6 edits - 1.2M tok - cost not tracked - m2+m3\n\
             - `s1` known\n  5 edits - 100 tok - $1.50\n\
             \n1 session ran before telemetry was enabled; its cost is not recoverable and is excluded from the total above.\n"
        );
    }
}
