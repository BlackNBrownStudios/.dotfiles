//! A plan whose `## Approach` says each phase lands before the next: its unmarked open phases form a
//! chain, each waiting on the open phase above it (ar-12691). plan::groups reads the chain as a line's
//! `(after)`; the line's words stay as written, since they name it (plans::marked).

use crate::planrules as rules;

use super::plan::{after_at, after_marker, first, indep_at, n_label, with_at, Label, Phase};

/// The phrase a plan's `## Approach` carries to chain its unmarked phases (planning.md, "Chain").
const SEQUENCE_PHRASE: &str = "each phase lands before the next";

/// Whether the plan's `## Approach` says each phase lands before the next one starts, so a line
/// with no marker is a chain link, not a parallel phase (ar-12691). Its `Rejected:` line names a
/// design the plan turned down, so its words never declare the order (planning.md, "Rejected").
pub fn declares_sequence(text: &str) -> bool {
    let approach = chosen(&rules::section(text, "Approach").to_ascii_lowercase());
    approach
        .split(['.', ';', ':'])
        .any(|s| s.find(SEQUENCE_PHRASE).is_some_and(|i| !negated(&s[..i])))
}

/// Where a clause ends within a line: a negation before one of these belongs to an earlier clause.
const CLAUSE_BREAKS: [&str; 8] = [",", "(", ")", " - ", " so ", " and ", " but ", " then "];

/// Whether a negation governs the phrase that follows `head`: one anywhere in the phrase's own
/// clause ("we do not think it is needed that each phase ...", wrapped lines included), not one in an
/// earlier clause ("Do not batch the work - each phase ...", a bullet or paragraph above) or after
/// the phrase ("..., not in parallel").
fn negated(head: &str) -> bool {
    let from = CLAUSE_BREAKS
        .iter()
        .filter_map(|b| head.rfind(b).map(|i| i + b.len()))
        .chain(std::iter::once(clause_line(head)))
        .max()
        .unwrap_or(0);
    head[from..]
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '\'')
        .any(|w| matches!(w, "not" | "never") || w.ends_with("n't"))
}

/// Where the last line that starts a clause begins: a bullet, or the first line after a blank one.
/// A lone line break is wrapped prose, so it continues the clause above.
fn clause_line(head: &str) -> usize {
    let (mut from, mut at, mut blank) = (0, 0, false);
    for l in head.split_inclusive('\n') {
        if blank || l.trim_start().starts_with(['-', '*', '+']) {
            from = at;
        }
        blank = l.trim().is_empty();
        at += l.len();
    }
    from
}

/// A lowercased Approach without its `Rejected:` values, cut by position as planrules::labelled
/// reads the label (opening a line or bullet, or after a sentence): the rest of the label's line,
/// or for a bare label every bullet under it.
fn chosen(approach: &str) -> String {
    let mut out = String::new();
    let mut bare = false;
    for l in approach.lines() {
        let t = l.trim_start();
        // A blank line keeps a bare label open, as planrules::labelled reads it.
        if bare && (t.is_empty() || t.starts_with(['-', '*', '+'])) {
            continue;
        }
        bare = false;
        let Some(i) = rejected_at(l) else {
            out.push_str(l);
            out.push('\n');
            continue;
        };
        out.push_str(&l[..i]);
        out.push('\n');
        let value = l[i..]["rejected:".len()..].trim_matches(['*', '_', ' ']);
        bare = value.is_empty();
    }
    out
}

/// Where a lowercased line's `rejected:` label starts (bold or italic marks stripped), if it opens
/// the line or a bullet or follows a sentence.
fn rejected_at(l: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(k) = l[from..].find("rejected:") {
        let i = from + k;
        let lead = l[..i].trim_end_matches(['*', '_']);
        let opens = lead.trim().is_empty()
            || ["-", "*", "+"].contains(&lead.trim())
            || lead.trim_end().ends_with(['.', ';']) && lead.len() > lead.trim_end().len();
        if opens {
            return Some(i);
        }
        from = i + 1;
    }
    None
}

/// `list` for a plan that declares its phases sequential: each open numbered line with no
/// `(with)`, `(independent)` or `(after)` marker waits on the open phase above it. A line is settled
/// when it is closed, or open and every phase it names is settled; only a settled line may be the next
/// line's link, so the chain never closes a circle the plan never wrote.
pub fn sequence(list: &mut [Phase]) {
    let mut prev: Option<Label> = None;
    let mut settled: Vec<Label> = Vec::new();
    for p in list.iter_mut() {
        let label = n_label(&p.n);
        let Some(n) = label.filter(|_| p.state == "open") else {
            settled.extend(label);
            continue;
        };
        let with = first(&p.name, with_at).map(|(_, w)| w);
        let marked = with.is_some()
            || first(&p.name, indep_at).is_some()
            || first(&p.name, after_at).is_some();
        p.chain = prev.filter(|_| !marked);
        let names: Vec<Label> = with
            .into_iter()
            .chain(after_marker(p).unwrap_or_default())
            .collect();
        if names.iter().all(|l| settled.contains(l)) {
            settled.push(n);
            // An (independent) line is off the chain: the next line waits on the phase before it.
            if first(&p.name, indep_at).is_none() {
                prev = Some(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::plan::groups;
    use super::*;
    use fleet_base::json::Value;

    fn list(lines: &[(&str, &str)]) -> Vec<Phase> {
        lines
            .iter()
            .map(|(state, name)| {
                let n: f64 = name[1..].split(' ').next().unwrap().parse().unwrap();
                Phase::new(state.to_string(), name.to_string(), Value::Num(n))
            })
            .collect()
    }

    fn g(dep: &str, phases: &[u64]) -> (String, Vec<String>) {
        (dep.to_string(), phases.iter().map(u64::to_string).collect())
    }

    #[test]
    fn a_sequential_plan_chains_each_unmarked_phase_on_the_one_above() {
        let mut l = list(&[
            ("done", "P1 a"),
            ("open", "P5 five"),
            ("open", "P6 six"),
            ("open", "P7 seven"),
            ("open", "P8 eight (independent)"),
        ]);
        sequence(&mut l);
        let got: Vec<_> = groups(&l)
            .unwrap()
            .into_iter()
            .map(|g| {
                (
                    g.dep,
                    g.phases.iter().map(Label::to_string).collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![g("base", &[5]), g("5", &[6]), g("6", &[7]), g("base", &[8])]
        );
    }

    #[test]
    fn a_line_waiting_on_a_phase_below_it_is_not_the_next_lines_link() {
        let mut l = list(&[
            ("open", "P1 a"),
            ("open", "P2 b (after 3; needs y)"),
            ("open", "P3 c"),
        ]);
        sequence(&mut l);
        assert_eq!(l[1].chain, None);
        assert_eq!(l[2].chain, Some(Label::num(1)));
        assert!(groups(&l).is_ok());
    }

    #[test]
    fn a_line_waiting_on_an_off_chain_line_is_not_the_next_lines_link() {
        for p2 in ["P2 b (after 4; needs x)", "P2 b (with 4)"] {
            let mut l = list(&[
                ("open", "P1 a"),
                ("open", p2),
                ("open", "P3 c (after 2; needs y)"),
                ("open", "P4 d"),
            ]);
            sequence(&mut l);
            assert_eq!(l[3].chain, Some(Label::num(1)), "{p2}");
            assert!(groups(&l).is_ok(), "{p2}");
        }
    }

    #[test]
    fn only_an_approach_that_says_each_phase_lands_before_the_next_is_sequential() {
        let yes = "# P\n## Approach\n\nEasiest first. Each phase lands before the next one starts.\n\n## Phases\n- [ ] P1 a\n";
        assert!(declares_sequence(yes));
        assert!(!declares_sequence(&yes.replace("Each phase", "Some phase")));
        assert!(!declares_sequence(&yes.replace("lands", "does not land")));
        assert!(declares_sequence(
            &yes.replace("one starts.", "one starts, not in parallel.")
        ));
        assert!(!declares_sequence(
            "# P\n## Context\neach phase lands before the next\n## Phases\n- [ ] P1 a\n"
        ));
        // planning.md's mandatory Rejected: line names the turned-down design, never the order.
        let rejected = "# P\n## Approach\nRun phases in parallel.\nRejected: each phase lands before the next one starts, which idles independent phases.\n## Phases\n- [ ] P1 a\n";
        assert!(!declares_sequence(rejected));
        assert!(!declares_sequence(
            &rejected.replace("Rejected:", "- Rejected:")
        ));
        assert!(!declares_sequence(
            &rejected.replace(".\nRejected:", ". Rejected:")
        ));
        assert!(!declares_sequence(
            &rejected.replace("next one", "next `main` one")
        ));
        assert!(!declares_sequence(
            &rejected.replace("Rejected: each", "**Rejected:**\n- cheap\n- each")
        ));
        assert!(declares_sequence(&rejected.replace(
            "Run phases in parallel.",
            "Don't parallelise: each phase lands before the next."
        )));
        assert!(declares_sequence(
            "# P\n## Approach\nRejected: parallel.\nEach phase lands before the next.\n## Phases\n"
        ));
        let chosen = "# P\n## Approach\nEach phase lands before the next. Rejected: parallel phases, which race.\n## Phases\n- [ ] P1 a\n";
        assert!(declares_sequence(chosen));
    }

    #[test]
    fn a_blank_line_under_a_bare_rejected_label_keeps_its_bullets_rejected() {
        let p = "# P\n## Approach\nRun phases in parallel.\n**Rejected:**\n\n- each phase lands before the next one starts, which idles them.\n## Phases\n- [ ] P1 a\n";
        assert!(!declares_sequence(p));
    }

    #[test]
    fn only_a_negation_in_the_phrases_own_clause_turns_it() {
        let a = |s: &str| format!("# P\n## Approach\n{s}\n## Phases\n- [ ] P1 a\n");
        assert!(declares_sequence(&a(
            "Do not batch the work, each phase lands before the next one starts."
        )));
        assert!(declares_sequence(&a(
            "Don't rush, each phase lands before the next."
        )));
        assert!(!declares_sequence(&a(
            "We do not require that each phase lands before the next."
        )));
        assert!(!declares_sequence(&a(
            "It isn't needed that each phase lands before the next."
        )));
        assert!(!declares_sequence(&a(
            "It is not the case that each phase lands before the next."
        )));
        assert!(!declares_sequence(&a(
            "We do not require\nthat each phase lands before the next."
        )));
        assert!(!declares_sequence(&a(
            "We do not think it is necessary that each phase lands before the next."
        )));
        for s in [
            "We never overlap work so each phase lands before the next one starts.",
            "There is no slack, so each phase lands before the next.",
            "Do not batch the work - each phase lands before the next one starts.",
            "(not in parallel) each phase lands before the next.",
            "- Never run phases in parallel\n- each phase lands before the next",
        ] {
            assert!(declares_sequence(&a(s)), "{s}");
        }
    }
}
