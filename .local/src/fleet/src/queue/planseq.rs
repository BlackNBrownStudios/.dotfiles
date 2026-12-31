//! A plan whose `## Approach` says each phase lands before the next: its unmarked open phases form a
//! chain, each waiting on the open phase above it (ar-12691). plan::groups reads the chain as a line's
//! `(after)`; the line's words stay as written, since they name it (plans::marked).

use super::plan::{after_at, after_marker, first, indep_at, n_label, with_at, Label, Phase};

/// Whether the plan's `## Approach` says each phase lands before the next one starts, so a line
/// with no marker is a chain link, not a parallel phase (ar-12691).
pub fn declares_sequence(text: &str) -> bool {
    let mut in_approach = false;
    let mut approach = String::new();
    for l in text.lines() {
        if let Some(h) = l.strip_prefix("## ") {
            in_approach = h.trim().eq_ignore_ascii_case("approach");
        } else if in_approach {
            approach.push_str(l);
            approach.push(' ');
        }
    }
    approach
        .to_ascii_lowercase()
        .split(['.', ';', ':'])
        .any(|s| {
            // Only a negation before "before the next" turns it: "..., not in parallel" still chains.
            s.find("before the next").is_some_and(|i| {
                let head = &s[..i];
                head.contains("each phase") && !head.contains(" not ") && !head.contains("n't")
            })
        })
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
    }
}
