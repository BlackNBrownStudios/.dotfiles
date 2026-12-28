//! The one writer of a plan's ticks. `move <slug> done --status ok` ticks each plan box the close
//! landed, whoever closes: agent-land, fleet-dispatch or a session. What is due is what plan-drift
//! would name for the item (planscan::landed_by), so the tick and that check cannot disagree. The
//! close owns it because a closer that ticks in a step of its own can die before that step, or have
//! the close reach another machine without the tick, and plan-drift reads the open box as a skipped
//! one there (queue-plan-drift, ar-10505).
//!
//! `agent-queue plan-tick` is the same write for a box the item does not name: the one agent-land
//! is given by `--plan --phase`, or a taken row's brief names. The store op `plan-tick-taken` is the
//! write for a box whose taken rows other work closed ([`tick_taken`]).

use super::addops::die;
use super::planfile;
use super::planscan::{self, Landed};
use super::setverbs;
use crate::json::{self, Value};
use crate::planlinks::Feeds;
use crate::plans::{self, Pick};
use agent_core::names::basename;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

/// Ticks each box `item`, a done item file, landed. A plan that cannot be locked or written is a
/// warning, never a failed close: plan-drift still reads the open box.
pub(super) fn tick(item: &Path) {
    let Ok(text) = fs::read(item) else { return };
    for l in planscan::landed_by(&String::from_utf8_lossy(&text)) {
        match tick_one(&l) {
            Ok(true) => println!("{}: ticked phase {} of {}", l.slug, l.n, l.plan),
            Ok(false) => {}
            Err(e) => eprintln!(
                "agent-queue: {}: could not tick phase {} of {}: {e}",
                l.slug, l.n, l.plan
            ),
        }
    }
}

/// Whether the box was open and is now ticked with the item's PRs, or with its slug when it has none.
fn tick_one(l: &Landed) -> io::Result<bool> {
    if !Path::new(&l.plan).is_file() {
        return Ok(false);
    }
    // Each ref whole: settle_landed reads a bare `#N` as a PR of the project's origin repo.
    let proof = match l.pr.as_str() {
        "-" => format!("no PR: item {}", l.slug),
        refs => refs.split_whitespace().collect::<Vec<_>>().join(", "),
    };
    rewrite(&l.plan, &proof, |text| {
        let row = plans::open_row(text, l.n);
        (row.is_some(), row)
    })
}

/// Runs `pick` on the plan's text under its lock, and ticks the line it returns with `proof`.
fn rewrite<T>(
    plan: &str,
    proof: &str,
    pick: impl FnOnce(&str) -> (T, Option<usize>),
) -> io::Result<T> {
    planfile::rewrite_bytes(plan, false, |text| {
        let (out, row) = pick(&String::from_utf8_lossy(text));
        Ok((out, row.map(|row| plans::ticked(text, row, proof))))
    })
}

/// plan-tick-taken: each open phase of `plans` whose every taken row (plans::phase_takes) the board reads
/// closed done, not dropped or dup-closed, ticked `(<the rows' PRs>)`, or `(no PR: row <id>)` for a row
/// closed with none, a line said for each. One board read takes every row: None when it failed, and then
/// nothing is ticked. A row open, dropped or not found, or a phase that takes none, ticks nothing.
/// Why: plans approved before the cutover sat in plans_unqueued for the human to file or drop, with
/// phases whose rows other work had already landed (ar-11546).
pub(crate) fn tick_taken(plans: &[String], f: &dyn Feeds) -> Option<Vec<String>> {
    let due: Vec<(&String, u64, Vec<String>)> = plans
        .iter()
        .flat_map(|plan| {
            plans::phase_list(plan)
                .into_iter()
                .filter(|p| p.str_at("state") == "open")
                .filter_map(move |p| {
                    let n = match p.at("n") {
                        Value::Num(_) | Value::Lit(..) => p.at("n").as_f64()? as u64,
                        _ => return None,
                    };
                    let ids = plans::phase_takes(p.str_at("name"));
                    (!ids.is_empty()).then_some((plan, n, ids))
                })
        })
        .collect();
    if due.is_empty() {
        return Some(Vec::new());
    }
    let mut ids: Vec<String> = due.iter().flat_map(|d| d.2.iter().cloned()).collect();
    ids.sort();
    ids.dedup();
    let closed = closed_rows(&json::parse(&f.board(&ids)?)?);
    let mut said = Vec::new();
    for (plan, n, ids) in due {
        let Some(mut proofs) = ids
            .iter()
            .map(|i| closed.get(i).cloned())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        proofs.sort();
        proofs.dedup();
        let proof = proofs.join(", ");
        let ticked = rewrite(plan, &proof, |text| {
            match find(text, &Pick::Number(n), &proof) {
                Found::Open(row) => (true, Some(row)),
                _ => (false, None),
            }
        });
        match ticked {
            Ok(true) => said.push(format!(
                "ticked phase {n} of {}: the rows it takes ({}) closed ({proof})",
                basename(plan),
                ids.join(" ")
            )),
            Ok(false) => {}
            Err(e) => eprintln!("agent-queue: plan-tick-taken: {plan}: {e}"),
        }
    }
    Some(said)
}

/// The rows of a `notes board --json --id` feed that closed done, not dropped or dup-closed, by id:
/// the proof a tick of them carries. An id the feed also lists open (a reopened row beside its old
/// done copy) is not closed: open beats done, as `queue::board::states` reads it.
fn closed_rows(board: &Value) -> HashMap<String, String> {
    let rows = board.at("rows").items();
    let reopened: Vec<&str> = rows
        .iter()
        .filter(|r| *r.at("closed") == Value::Null)
        .map(|r| r.str_at("id"))
        .collect();
    rows.iter()
        .filter(|r| {
            *r.at("closed") != Value::Null
                && !reopened.contains(&r.str_at("id"))
                && *r.at("dup") == Value::Null
                && !r
                    .str_at("marker")
                    .split(' ')
                    .any(|w| w.starts_with("dropped:"))
        })
        .map(|r| {
            let id = r.str_at("id").to_string();
            let prs: Vec<&str> = r
                .at("prs")
                .items()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let proof = if prs.is_empty() {
                format!("no PR: row {id}")
            } else {
                prs.join(", ")
            };
            (id, proof)
        })
        .collect()
}

/// What `plan-tick` found for the box it was asked for.
#[derive(Debug, PartialEq)]
enum Found {
    /// One open box: its line.
    Open(usize),
    /// Ticked with this PR already.
    Ours,
    /// Its one line is ticked otherwise, or deferred.
    Shut,
    /// No line, or more than one, names it: how many of them are open.
    Unnamed(usize),
}

/// A named box is open even in a superseded plan: the caller says this PR finished it. Words need one
/// open line that matches; a number needs one line at all, as the close's tick does.
fn find(text: &str, pick: &Pick, proof: &str) -> Found {
    let lines = plans::picked(text, pick);
    let open: Vec<usize> = lines.iter().filter(|l| l.1 == b' ').map(|l| l.0).collect();
    match &open[..] {
        [row] if matches!(pick, Pick::Named(_)) || lines.len() == 1 => return Found::Open(*row),
        [] => {}
        _ => return Found::Unnamed(open.len()),
    }
    let ours = |name: &str| names_pr(name, proof);
    if lines
        .iter()
        .any(|l| matches!(l.1, b'x' | b'X') && ours(l.2))
    {
        Found::Ours
    } else if lines.len() == 1 {
        Found::Shut
    } else {
        Found::Unnamed(0)
    }
}

/// Whether `name` carries `#<N>`, N the number `proof` ends in.
fn names_pr(name: &str, proof: &str) -> bool {
    let n = &proof[proof.trim_end_matches(|c: char| c.is_ascii_digit()).len()..];
    let tag = format!("#{n}");
    !n.is_empty()
        && name
            .match_indices(&tag)
            .any(|(i, _)| !name[i + tag.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

const USAGE: &str =
    "usage: agent-queue plan-tick <plan> <proof> (--n <N> | --phase <words>) [--dry-run]";
const SHUT: i32 = 3; // mechanism: the exit contract usage.txt documents for plan-tick
const UNNAMED: i32 = 4; // mechanism: the exit contract usage.txt documents for plan-tick

/// `agent-queue plan-tick`: 0 the box is ticked (now, or with this PR already), 3 it is ticked
/// otherwise or deferred, 4 no one line names it, 1 the plan could not be locked or written.
/// --dry-run answers the same, writes nothing and says why it refuses.
pub fn plan_tick(args: &[String]) -> i32 {
    let (dry, args) = match args.split_last() {
        Some((last, rest)) if last == "--dry-run" => (true, rest),
        _ => (false, args),
    };
    let [plan, proof, flag, words] = args else {
        return die(USAGE.to_string());
    };
    let pick = match flag.as_str() {
        "--n" => match words.parse() {
            Ok(n) => Pick::Number(n),
            Err(_) => return die(USAGE.to_string()),
        },
        "--phase" if !words.is_empty() => Pick::Named(words),
        _ => return die(USAGE.to_string()),
    };
    if dry {
        return answer(plan, proof, &pick, true);
    }
    setverbs::synced(|_| answer(plan, proof, &pick, false))
}

fn answer(plan: &str, proof: &str, pick: &Pick, dry: bool) -> i32 {
    let found = if Path::new(plan).is_file() {
        rewrite(plan, proof, |text| {
            let found = find(text, pick, proof);
            let row = match found {
                Found::Open(row) if !dry => Some(row),
                _ => None,
            };
            (found, row)
        })
    } else {
        Ok(Found::Unnamed(0))
    };
    let (rc, open) = match found {
        Ok(Found::Open(_) | Found::Ours) => return 0,
        Ok(Found::Shut) => (SHUT, 0),
        Ok(Found::Unnamed(open)) => (UNNAMED, open),
        Err(e) => return die(format!("plan-tick: {plan}: {e}")),
    };
    if let (true, Pick::Named(words)) = (dry, pick) {
        eprintln!(
            "{open} unchecked lines start with \"- [ ] {words}\" under ## Phases, need exactly 1"
        );
    }
    rc
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "## Phases\n- [x] P1 a (o/r#4)\n- [ ] P2 b\n- [ ] c\n- [ ] c too\n- [-] d\n";

    struct Board(Option<String>);

    impl Feeds for Board {
        fn queue(&self, _: &str) -> Option<String> {
            None
        }
        fn board(&self, _: &[String]) -> Option<String> {
            self.0.clone()
        }
        fn log(&self) -> Option<String> {
            None
        }
        fn live_sessions(&self) -> Option<String> {
            None
        }
    }

    /// The board feed the tick test reads: gm-5 done with a PR, gm-6 a rollup done with none, gm-7
    /// dropped, gm-8 open, gm-10 reopened (an open copy beside its old done one).
    fn taken_feed() -> String {
        let rows = [
            (
                "gm-5",
                "\"2026-12-20\"",
                "id:gm-5 done:2026-12-20",
                r#"["o/r#12"]"#,
            ),
            (
                "gm-6",
                "\"2026-12-19\"",
                "id:gm-6 done:2026-12-19 children: gm-9",
                "[]",
            ),
            (
                "gm-7",
                "\"2026-12-19\"",
                "id:gm-7 dropped: human: not wanted",
                "[]",
            ),
            ("gm-8", "null", "id:gm-8", "[]"),
            (
                "gm-10",
                "\"2026-12-18\"",
                "id:gm-10 done:2026-12-18",
                r#"["o/r#9"]"#,
            ),
            ("gm-10", "null", "id:gm-10", "[]"),
        ];
        let rows: Vec<String> = rows
            .iter()
            .map(|(id, closed, marker, prs)| {
                format!(r#"{{"id":"{id}","closed":{closed},"dup":null,"marker":"{marker}","prs":{prs}}}"#)
            })
            .collect();
        format!(r#"{{"rows":[{}]}}"#, rows.join(","))
    }

    // ar-11546: a phase is ticked only when every row it takes closed done.
    #[test]
    fn a_phase_whose_taken_rows_all_closed_done_is_ticked_with_their_proof() {
        let s = crate::test_util::Scratch::new("plantick-taken");
        let plan = s.0.join("p.md");
        crate::test_util::write(
            &plan,
            "## Phases\n- [ ] P1 one, takes gm-5\n- [ ] P2 two (takes gm-6)\n- [ ] P3 three (takes gm-7)\n- [ ] P4 four (takes gm-5) (takes gm-8)\n- [ ] P5 five\n- [ ] P6 six, takes gm-10\n",
        );
        let feed = taken_feed();
        let plans = vec![plan.to_string_lossy().into_owned()];
        // NEGATIVE CONTROL: a board that cannot be read ticks nothing
        assert_eq!(tick_taken(&plans, &Board(None)), None);
        let said = tick_taken(&plans, &Board(Some(feed))).unwrap();
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].ends_with("the rows it takes (gm-5) closed (o/r#12)"));
        let text = fs::read_to_string(&plan).unwrap();
        assert!(
            text.contains("- [x] P1 one, takes gm-5 (o/r#12)\n"),
            "{text}"
        );
        assert!(
            text.contains("- [x] P2 two (takes gm-6) (no PR: row gm-6)\n"),
            "{text}"
        );
        // a dropped row, a row still open beside a closed one, and a phase that takes none stay open
        assert!(text.contains("- [ ] P3 three (takes gm-7)\n"));
        assert!(text.contains("- [ ] P4 four (takes gm-5) (takes gm-8)\n"));
        // a reopened row (an open copy beside its old done one) is not closed
        assert!(text.contains("- [ ] P6 six, takes gm-10\n"));
        assert!(text.contains("- [ ] P5 five\n"));
    }

    #[test]
    fn a_box_is_named_by_its_words_its_label_or_its_number() {
        let p2 = Found::Open(2);
        assert_eq!(find(PLAN, &Pick::Named("P2 b"), "o/r#42"), p2);
        assert_eq!(find(PLAN, &Pick::Named("p2 reworded"), "o/r#42"), p2);
        assert_eq!(find(PLAN, &Pick::Number(2), "o/r#42"), p2);
        assert_eq!(find(PLAN, &Pick::Named("c too"), "#42"), Found::Open(4));
        assert_eq!(find(PLAN, &Pick::Named("c"), "#42"), Found::Unnamed(2));
        assert_eq!(find(PLAN, &Pick::Named("gone"), "#42"), Found::Unnamed(0));
        assert_eq!(find(PLAN, &Pick::Number(9), "#42"), Found::Unnamed(0));
    }

    #[test]
    fn a_ticked_box_is_ours_only_with_this_prs_number() {
        assert_eq!(find(PLAN, &Pick::Named("P1 a"), "#4"), Found::Ours);
        assert_eq!(find(PLAN, &Pick::Number(1), "o/r#4"), Found::Ours);
        // NEGATIVE CONTROL: another PR's tick, one whose number only starts the same, and a `[-]`
        assert_eq!(find(PLAN, &Pick::Named("P1 a"), "#42"), Found::Shut);
        assert!(!names_pr("a (o/r#42)", "o/r#4"));
        assert_eq!(find(PLAN, &Pick::Named("d"), "#4"), Found::Shut);
    }

    // ar-11367: the mark is no part of the words, wherever it sits, and a tick puts its proof after it.
    #[test]
    fn a_box_is_named_past_its_row_mark() {
        let t = "## Phases\n- [ ] port <!-- row:ab-1 --> (after 2)\n- [x] read <!-- row:ab-2 --> (o/r#42)\n";
        assert_eq!(
            find(t, &Pick::Named("port (after 2)"), "#42"),
            Found::Open(1)
        );
        let own = "port <!-- row:ab-1 --> (after 2)";
        assert_eq!(find(t, &Pick::Named(own), "#42"), Found::Open(1));
        assert_eq!(find(t, &Pick::Named("read (o/r#42)"), "#42"), Found::Ours);
        // NEGATIVE CONTROL: another PR's tick is not this one's, and other words name no line
        assert_eq!(find(t, &Pick::Named("read"), "#43"), Found::Shut);
        assert_eq!(
            find(t, &Pick::Named("port (after 3)"), "#42"),
            Found::Unnamed(0)
        );
    }

    #[test]
    fn a_named_box_of_a_superseded_plan_is_ticked() {
        let old = "Superseded by x\n## Phases\n- [ ] a\n";
        assert!(matches!(find(old, &Pick::Named("a"), "#1"), Found::Open(_)));
    }
}
