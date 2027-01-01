//! The one writer of a plan's ticks. `move <slug> done --status ok` ticks each plan box the close
//! landed, whoever closes: agent-land, fleet-dispatch or a session. The box is found by the board row
//! the item works (planscan::landed_by: the line that carries its `<!-- row:<id> -->`), so a line
//! reworded, moved or renumbered while the item ran is still the one ticked. The close owns it because
//! a closer that ticks in a step of its own can die before that step, or have the close reach another
//! machine without the tick (ar-10505).
//!
//! `agent-queue plan-tick --phase` is the same write for a session's own plan, which no queue item
//! names: the one agent-land is given by `--plan --phase`. The reap (dispatch reapplans.rs) is the write
//! for a box whose rows other work closed or dropped ([`tick_synced`]; the rows: plandrop.rs).

use super::addops::die;
use super::plan;
use super::plandrop::{stands_on, Close, Closed};
use super::planfile;
use super::planscan::{self, Landed};
use super::setverbs;
use crate::planlinks::Feeds;
use crate::plans::{self, Pick};
use agent_core::names::basename;
use fleet_base::json::Value;
use std::fs;
use std::io;
use std::path::Path;

/// Ticks each box `item`, a done item file, landed. A plan that cannot be locked or written is a
/// warning, never a failed close.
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
        let label = l.n.to_string();
        let pick = match l.n.sub {
            None => Pick::Number(l.n.n),
            Some(_) => Pick::Sub(&label),
        };
        let row = plans::open_row(text, &pick);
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

/// The reap's tick (reapplans.rs): each open phase of `plans` whose board rows other work closed, settled so ([`settled`]),
/// a line said for each. None when a board read failed, and then nothing is written.
/// Why: plans sat in plans_unqueued for the human to file or drop, with
/// phases whose rows other work had already landed (ar-11546); a line whose own row another plan's takes
/// closed, or the human dropped, stayed open and add --plan filed it again (ar-11961, ar-13216).
fn tick_taken(plans: &[String], f: &dyn Feeds) -> Option<Vec<String>> {
    let texts: Vec<(&str, String)> = plans
        .iter()
        .filter_map(|p| Some((p.as_str(), plans::read(p)?)))
        .collect();
    let closed = Closed::read(texts.iter().map(|(p, t)| (*p, t.as_str())), &|ask| {
        f.board(ask)
    })?;
    let mut said = Vec::new();
    if closed.is_empty() {
        return Some(said);
    }
    for (plan, _) in texts {
        match planfile::rewrite_bytes(plan, false, |text| Ok(settled(text, plan, &closed, false))) {
            Ok(s) => said.extend(s),
            Err(e) => eprintln!("fleet-dispatch: plan tick: {plan}: {e}"),
        }
    }
    Some(said)
}

/// [`tick_taken`] as a verb runs it: the plan store synced after its writes; no lines when the board is unread.
pub(crate) fn tick_synced(plans: &[String], f: &dyn Feeds) -> Vec<String> {
    let mut said = Vec::new();
    setverbs::synced(|_| {
        said = tick_taken(plans, f).unwrap_or_default();
        0
    });
    said
}

/// `text` with each open phase whose rows closed settled, and a line for each (`dry`: what it would do), as
/// [`settle_of`] reads them. None when no line changed.
pub(super) fn settled(
    text: &[u8],
    plan: &str,
    closed: &Closed,
    dry: bool,
) -> (Vec<String>, Option<Vec<u8>>) {
    let read = String::from_utf8_lossy(text).into_owned();
    let mut out = text.to_vec();
    let mut said = Vec::new();
    let epic = plans::epic_id(&read);
    for p in plans::phase_list_text(&read) {
        let named = closed.named(plan, p.str_at("name"));
        let settle = settle_of(&p, closed, epic.as_deref(), named);
        let Some((pick, (mark, note, why))) = phase_pick(&p).zip(settle) else {
            continue;
        };
        let n = plan::n_text(p.at("n"));
        let Found::Open(at) = find(&read, &pick, &note) else {
            continue;
        };
        let verb = match (mark, dry) {
            (b'x', false) => "ticked",
            (b'x', true) => "would tick",
            (_, false) => "dropped",
            (_, true) => "would drop",
        };
        said.push(format!("{verb} phase {n} of {}: {why}", basename(plan)));
        out = plans::boxed(&out, at, mark, &note);
    }
    let changed = !said.is_empty();
    (said, changed.then_some(out))
}

/// How a phase's box is found: by its number, or by a sub-phase's label (`1b`).
fn phase_pick(p: &Value) -> Option<Pick<'_>> {
    match p.at("n") {
        Value::Num(_) | Value::Lit(..) => p.at("n").as_f64().map(|n| Pick::Number(n as u64)),
        Value::Str(s) => Some(Pick::Sub(s)),
        _ => None,
    }
}

/// How an open phase settles on `closed`: `(box mark, note after its line, why)`. Ticked when every row it
/// takes closed done, or its marked row did and not on its item's word with no PR, which did no phase work
/// (ar-10505). Deferred when its marked row was dropped; else, with no row it names still open, dup-closed or
/// not found, when a row it takes was dropped, or the plan's `epic`, or `named`, the row filed for it by hand
/// ([`Closed::named`]). A line that already carries the note of that drop was opened again since, so it stays open.
fn settle_of(
    p: &Value,
    closed: &Closed,
    epic: Option<&str>,
    named: Option<&str>,
) -> Option<(u8, String, String)> {
    if p.str_at("state") != "open" {
        return None;
    }
    let takes = plans::phase_takes(p.str_at("name"));
    let of = |id: &str| closed.rows.get(id);
    let mut proofs: Vec<&str> = takes
        .iter()
        .filter_map(|i| match of(i) {
            Some(Close::Done { proof, .. }) => Some(proof.as_str()),
            _ => None,
        })
        .collect();
    if !takes.is_empty() && proofs.len() == takes.len() {
        proofs.sort_unstable();
        proofs.dedup();
        let proof = proofs.join(", ");
        let why = format!("the rows it takes ({}) closed ({proof})", takes.join(" "));
        return Some((b'x', proof, why));
    }
    let row = p.at("row").as_str();
    if let Some((id, Close::Done { proof, word: false })) = row.and_then(|id| Some((id, of(id)?))) {
        let why = format!("its row {id} closed ({proof})");
        return Some((b'x', proof.clone(), why));
    }
    let gone = |id: &&str| of(id) == Some(&Close::Dropped);
    let (what, id, why) = if let Some(id) = row.filter(gone) {
        ("row", id, format!("its row {id} was dropped"))
    } else if stands_on(p).iter().any(|id| of(id).is_none()) {
        return None;
    } else if let Some(id) = takes.iter().map(String::as_str).find(gone) {
        ("row", id, format!("the row it takes, {id}, was dropped"))
    } else if let Some(id) = epic.filter(gone) {
        ("epic", id, format!("the plan's epic {id} was dropped"))
    } else {
        let id = named?;
        (
            "row",
            id,
            format!("the row filed for it, {id}, was dropped"),
        )
    };
    let note = format!("dropped: {what} {id}");
    (!p.str_at("name").contains(&format!("({note})"))).then_some((b'-', note, why))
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

const USAGE: &str = "usage: agent-queue plan-tick <plan> <proof> --phase <words> [--dry-run]";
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

    /// The closes `text`, read as `/x/p.md`, stands on when every board read answers `feed`.
    fn closed_in(text: &str, feed: &str) -> Closed {
        let plans = std::iter::once(("/x/p.md", text));
        Closed::read(plans, &|_| Some(feed.to_string())).unwrap()
    }

    // ar-11546: a phase is ticked only when every row it takes closed done; ar-13216: once all closed, a
    // dropped one defers it.
    #[test]
    fn a_phase_whose_taken_rows_all_closed_done_is_ticked_with_their_proof() {
        let s = fleet_base::test_util::Scratch::new("plantick-taken");
        let plan = s.0.join("p.md");
        fleet_base::test_util::write(
            &plan,
            "## Phases\n- [ ] P1 one, takes gm-5\n- [ ] P2 two (takes gm-6)\n- [ ] P3 three (takes gm-7)\n- [ ] P4 four (takes gm-5) (takes gm-8)\n- [ ] P5 five\n- [ ] P6 six, takes gm-10\n- [ ] P7 seven (takes gm-5) (takes gm-7)\n- [ ] P8 eight (takes gm-7) <!-- row:gm-8 -->\n- [ ] P9 nine (takes gm-7) (dropped: row gm-7)\n",
        );
        let feed = taken_feed();
        let plans = vec![plan.to_string_lossy().into_owned()];
        // NEGATIVE CONTROL: a board that cannot be read ticks nothing
        assert_eq!(tick_taken(&plans, &Board(None)), None);
        let said = tick_taken(&plans, &Board(Some(feed))).unwrap();
        assert_eq!(said.len(), 4, "{said:?}");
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
        assert!(said[2].ends_with("dropped phase 3 of p.md: the row it takes, gm-7, was dropped"));
        assert!(text.contains("- [-] P3 three (takes gm-7) (dropped: row gm-7)\n"));
        assert!(text.contains("- [-] P7 seven (takes gm-5) (takes gm-7) (dropped: row gm-7)\n"));
        // the phase's own row still open, and a line opened again after that drop, stay open
        assert!(text.contains("- [ ] P8 eight (takes gm-7) <!-- row:gm-8 -->\n"));
        assert!(text.contains("- [ ] P9 nine (takes gm-7) (dropped: row gm-7)\n"));
        // a row still open beside a closed one, and a phase that takes none stay open
        assert!(text.contains("- [ ] P4 four (takes gm-5) (takes gm-8)\n"));
        // a reopened row (an open copy beside its old done one) is not closed
        assert!(text.contains("- [ ] P6 six, takes gm-10\n"));
        assert!(text.contains("- [ ] P5 five\n"));
    }

    // ar-11961: a line's own row closed by other work ticks it, a dropped one defers it, and a dry run
    // says so and writes nothing.
    #[test]
    fn a_line_whose_own_row_closed_or_dropped_is_settled() {
        let feed = r#"{"rows":[
            {"id":"gm-5","closed":"2026-12-20","dup":null,"marker":"id:gm-5 done:2026-12-20","prs":["o/r#12"]},
            {"id":"gm-7","closed":null,"dup":null,"marker":"id:gm-7 dropped: duplicate of gm-1","prs":[]},
            {"id":"gm-8","closed":null,"dup":null,"marker":"id:gm-8","prs":[]},
            {"id":"gm-9","closed":"2026-12-21","dup":null,"marker":"id:gm-9 done:2026-12-21 item:x-p4","prs":[]},
            {"id":"gm-11","closed":"2026-12-21","dup":"gm-1","marker":"id:gm-11 done:2026-12-21","prs":[]}]}"#;
        let text = "## Phases\n- [ ] P1 one <!-- row:gm-5 -->\n- [ ] P2 two <!-- row:gm-7 -->\n- [ ] P3 three <!-- row:gm-8 -->\n- [ ] P4 four <!-- row:gm-9 -->\n- [ ] P5 five <!-- row:gm-11 -->\n- [ ] P6 six\n";
        // NEGATIVE CONTROL: a board that cannot be read settles nothing
        let plans = || std::iter::once(("/x/p.md", text));
        assert_eq!(Closed::read(plans(), &|_| None), None);
        let closed = closed_in(text, feed);
        let (said, new) = settled(text.as_bytes(), "/x/p.md", &closed, false);
        assert_eq!(
            said,
            [
                "ticked phase 1 of p.md: its row gm-5 closed (o/r#12)",
                "dropped phase 2 of p.md: its row gm-7 was dropped",
            ]
        );
        let new = String::from_utf8(new.unwrap()).unwrap();
        assert!(
            new.contains("- [x] P1 one <!-- row:gm-5 --> (o/r#12)\n"),
            "{new}"
        );
        assert!(
            new.contains("- [-] P2 two <!-- row:gm-7 --> (dropped: row gm-7)\n"),
            "{new}"
        );
        // an open row, one closed on its item's word with no PR (ar-10505), a dup-closed one and an unmarked line stay open
        for l in ["P3 three", "P4 four", "P5 five", "P6 six"] {
            assert!(new.contains(&format!("- [ ] {l}")), "{l}: {new}");
        }
        let after: Vec<String> = plans::phase_list_text(&new)
            .iter()
            .map(|p| p.str_at("state").to_string())
            .collect();
        assert_eq!(after, ["done", "deferred", "open", "open", "open", "open"]);
        let (said, _) = settled(text.as_bytes(), "/x/p.md", &closed, true);
        assert_eq!(
            said[0],
            "would tick phase 1 of p.md: its row gm-5 closed (o/r#12)"
        );
        assert_eq!(
            said[1],
            "would drop phase 2 of p.md: its row gm-7 was dropped"
        );
    }

    // ar-13216: a dropped epic defers each open phase but one whose own row is still open.
    #[test]
    fn a_dropped_epic_defers_the_phases_no_open_row_carries() {
        let text = "epic: gm-20\n\n## Phases\n- [x] P1 a\n- [ ] P2 b\n- [ ] P3 c <!-- row:gm-8 -->\n- [ ] d\n";
        let feed = |marker: &str| {
            format!(
                r#"{{"rows":[{{"id":"gm-20","closed":null,"dup":null,"marker":"{marker}","prs":[]}},{{"id":"gm-8","closed":null,"dup":null,"marker":"id:gm-8","prs":[]}}]}}"#
            )
        };
        let closed = closed_in(text, &feed("id:gm-20 dropped: no need"));
        let (said, new) = settled(text.as_bytes(), "/x/p.md", &closed, false);
        assert_eq!(
            said[0],
            "dropped phase 2 of p.md: the plan's epic gm-20 was dropped"
        );
        let new = String::from_utf8(new.unwrap()).unwrap();
        assert!(
            new.ends_with("- [x] P1 a\n- [-] P2 b (dropped: epic gm-20)\n- [ ] P3 c <!-- row:gm-8 -->\n- [-] d (dropped: epic gm-20)\n"),
            "{new}"
        );
        // NEGATIVE CONTROL: an open epic defers nothing
        let closed = closed_in(text, &feed("id:gm-20"));
        assert_eq!(
            settled(text.as_bytes(), "/x/p.md", &closed, false),
            (vec![], None)
        );
    }

    #[test]
    fn a_sub_phase_box_is_found_and_settled_by_its_label() {
        let text =
            "## Phases\n- [x] P1 a (o/r#4)\n- [ ] P1b a2 (after 1) <!-- row:gm-5 -->\n- [ ] P2 b\n";
        assert_eq!(find(text, &Pick::Sub("1b"), "o/r#42"), Found::Open(2));
        assert_eq!(find(text, &Pick::Sub("1c"), "o/r#42"), Found::Unnamed(0));
        assert_eq!(plans::open_row(text, &Pick::Sub("1b")), Some(2));
        let feed = r#"{"rows":[{"id":"gm-5","closed":"2026-12-20","dup":null,"marker":"id:gm-5 done:2026-12-20","prs":["o/r#12"]}]}"#;
        let closed = closed_in(text, feed);
        let (said, new) = settled(text.as_bytes(), "/x/p.md", &closed, false);
        assert_eq!(
            said,
            ["ticked phase 1b of p.md: its row gm-5 closed (o/r#12)"]
        );
        let new = String::from_utf8(new.unwrap()).unwrap();
        assert!(
            new.contains("- [x] P1b a2 (after 1) <!-- row:gm-5 --> (o/r#12)\n"),
            "{new}"
        );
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
