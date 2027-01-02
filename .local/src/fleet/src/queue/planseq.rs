//! A plan whose `## Approach` carries `Phases run: sequential`: its unmarked open phases form a chain,
//! each waiting on the open phase above it (ar-12691). plan::groups reads the chain as a line's
//! `(after)`; the line's words stay as written, since they name it (plans::marked).

use crate::planrules as rules;
use crate::queue_item::Label;

use super::plan::{after_at, after_marker, first, indep_at, n_label, urgent_at, with_at, Phase};

/// Whether the plan's `## Approach` carries `Phases run: sequential` (planning.md, "Chain"), so a
/// line with no marker is a chain link, not a parallel phase. `Phases run: parallel` or no label keeps the
/// parallel default; any other value, or two that disagree, is refused, so a typo never reads as an
/// order. A label, not prose: free-text negation was misread round after round (ar-12691).
pub fn declares_sequence(text: &str) -> Result<bool, String> {
    let mut seen: Option<bool> = None;
    for v in rules::labelled(&rules::section(text, "Approach"), "Phases run") {
        let word = v
            .split(|c: char| !c.is_ascii_alphabetic())
            .find(|w| !w.is_empty())
            .unwrap_or("")
            .to_ascii_lowercase();
        let seq =
            match word.as_str() {
                "sequential" => true,
                "parallel" => false,
                _ => return Err(format!(
                    "## Approach has \"Phases run: {v}\": write Phases run: sequential or Phases run: parallel"
                )),
            };
        if seen.is_some_and(|s| s != seq) {
            return Err(
                "## Approach has both Phases run: sequential and Phases run: parallel: keep one"
                    .into(),
            );
        }
        seen = Some(seq);
    }
    Ok(seen.unwrap_or(false))
}

/// `list` for a plan that declares its phases sequential: each open numbered line with no
/// `(with)`, `(independent)`, `(urgent)` or `(after)` marker waits on the open phase above it. A line is settled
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
        // An (urgent) fix phase never waits (planning.md, "Phases"), so it is off the chain too.
        let off = first(&p.name, indep_at).is_some() || first(&p.name, urgent_at).is_some();
        let marked = with.is_some() || off || first(&p.name, after_at).is_some();
        p.chain = prev.filter(|_| !marked);
        let names: Vec<Label> = with
            .into_iter()
            .chain(after_marker(p).unwrap_or_default())
            .collect();
        if names.iter().all(|l| settled.contains(l)) {
            settled.push(n);
            // An (independent) or (urgent) line is off the chain: the next line waits on the phase before it.
            if !off {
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
    fn an_urgent_fix_phase_is_off_the_chain() {
        let mut l = list(&[
            ("open", "P1 a"),
            ("open", "P2 fix (urgent)"),
            ("open", "P3 c"),
        ]);
        sequence(&mut l);
        assert_eq!(l[1].chain, None, "the urgent fix never waits");
        assert_eq!(l[2].chain, Some(Label::num(1)), "the next line skips it");
        let gs = groups(&l).unwrap();
        assert!(
            gs[1].marked,
            "phases-resolve drops the wait it was filed with"
        );
        assert!(!gs[2].marked, "a chain link keeps its filed wait");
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
    fn only_a_phases_run_sequential_label_in_approach_chains_the_plan() {
        let a = |s: &str| format!("# P\n## Approach\n{s}\n## Phases\n- [ ] P1 a\n");
        assert_eq!(
            declares_sequence(&a("Easiest first.\nPhases run: sequential")),
            Ok(true)
        );
        assert_eq!(
            declares_sequence(&a("- **Phases run:** Sequential, P2 needs P1's table.")),
            Ok(true)
        );
        assert_eq!(
            declares_sequence(&a("Easiest first. Phases run: sequential.")),
            Ok(true)
        );
        assert_eq!(declares_sequence(&a("Phases run: parallel")), Ok(false));
        // Prose never sets the order, negated or not, nor a Rejected: line.
        for s in [
            "Each phase lands before the next one starts.",
            "We cannot require that each phase lands before the next.",
            "Rejected: Phases run: sequential, which idles independent phases.",
        ] {
            assert_eq!(declares_sequence(&a(s)), Ok(false), "{s}");
        }
        assert_eq!(
            declares_sequence("# P\n## Context\nPhases run: sequential\n## Phases\n- [ ] P1 a\n"),
            Ok(false)
        );
        assert!(declares_sequence(&a("Phases run: sequentail")).is_err());
        assert!(declares_sequence(&a("Phases run:")).is_err());
        assert!(declares_sequence(&a("Phases run: sequential\nPhases run: parallel")).is_err());
    }
}
