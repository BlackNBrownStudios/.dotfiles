//! The plan of an item that names none: the one approved plan a hand session worked for the item's
//! board row. A close ok writes it on the item (`plan:`, `phases:`) before its tick
//! (plantick), so the box is ticked and the plan's rows close whoever closes the item, a PR the merge
//! queue merged with no session included. agent-land alone did this at its own landing, so 25 of 49
//! items reap closed on a merged PR left their box open (2026-12-22, ar-11443).

use super::moveverbs::{Move, Moved};
use super::owners;
use super::plan;
use super::planscan::record;
use crate::plans;
use crate::store::set::{pair, write_header, Pair};
use fleet_base::json;
use std::fs;
use std::path::Path;

/// The hand plan a move to done ok will write on its item, read before the queue lock: the lookup reads
/// every plan the approval ledger names, which no lock holder may wait on. Empty for any other move, one whose
/// caller names a plan (`--plan`), or an item that has none.
pub(super) fn lookup(m: &Move, item: Option<&Path>) -> Vec<Pair> {
    if m.to != "done" || m.status != "ok" || !m.plan.is_empty() {
        return vec![];
    }
    let Some(text) = item.and_then(|f| fs::read(f).ok()) else {
        return vec![];
    };
    header(
        &as_closed(&String::from_utf8_lossy(&text), m),
        &crate::planlinks::store(),
        &fleet_base::var("HOME"),
    )
}

/// The open item `text` as the close `m` will leave it: planscan::record reads only an item whose status is ok,
/// and it keeps the first value of a key, so the close's status and end_reason go first.
fn as_closed(text: &str, m: &Move) -> String {
    let end = if m.end.is_empty() {
        String::new()
    } else {
        format!("end_reason: {}\n", m.end)
    };
    format!("status: {}\n{end}{text}", m.status)
}

/// Writes the plan [`lookup`] found on the moved item, for plantick to tick. A header that cannot be written is
/// a warning, never a failed close: the box stays open, as it was.
pub(super) fn on_close(m: &Move, mv: Moved) -> Moved {
    if !m.hand_plan.is_empty() {
        if let Err(e) = write_header(&mv.dest, &m.hand_plan, &[]) {
            eprintln!(
                "agent-queue: {}: could not name its plan: {e}",
                mv.dest.display()
            );
        }
    }
    mv
}

/// The header fields of the plan the done item `text` landed, none when it names a plan or a phase
/// itself, takes other rows (their briefs may name the phase), landed
/// no PR, or has no plan [`plan_for_row`] finds. The phases are the open lines that carry the item's row id
/// when the plan's lines carry row ids (plan::at_row), else its one open phase.
fn header(text: &str, store: &str, home: &str) -> Vec<Pair> {
    let Some(rec) = record(text) else {
        return vec![];
    };
    // merged: is the proof the PR landed, so a close that only names a PR (a reference, an earlier step) ticks nothing.
    if rec.pr.is_empty()
        || rec.merged.is_empty()
        || !rec.plan.is_empty()
        || !rec.takes.is_empty()
        || !owners::task_plan_phases(&rec.task).is_empty()
    {
        return vec![];
    }
    let key = rec.row.split_once(':').map_or("", |(_, k)| k);
    let one = || {
        let file = plan_for_row(store, key, &rec.slug, home)?;
        let list = plan::of_file(&file);
        let open = list.iter().filter(|p| p.state == "open");
        let mine: Vec<&plan::Phase> = if list.iter().any(|p| p.row.is_some()) {
            open.filter(|p| !key.is_empty() && p.row.as_deref() == Some(key))
                .collect()
        } else {
            let open: Vec<_> = open.collect();
            if open.len() == 1 {
                open
            } else {
                vec![]
            }
        };
        let ns: Vec<String> = mine.iter().map(|p| plan::n_text(&p.n)).collect();
        if ns.is_empty() || ns.iter().any(|n| !plan::is_label(n)) {
            return None;
        }
        Some(vec![pair("plan", &file), pair("phases", &ns.join(" "))])
    };
    one().unwrap_or_default()
}

/// The live plan approved for board row ID or for ITEM: `_live/<id>.md`, `_live/<item>.md`, or one the approval ledger
/// names whose title opens with the id. None unless it is exactly one, still open.
pub(crate) fn plan_for_row(store: &str, id: &str, item: &str, home: &str) -> Option<String> {
    let (id, item) = (id.to_lowercase(), item.to_lowercase());
    let live = format!("{store}/_live");
    let plain = |s: &&String| {
        s.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    };
    let mut found: Vec<String> = [&id, &item]
        .into_iter()
        .filter(plain)
        .map(|n| format!("{live}/{n}.md"))
        .collect();
    let code = id.split_once('-').is_some_and(|(c, n)| {
        !c.is_empty()
            && c.bytes().all(|b| b.is_ascii_alphanumeric())
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    });
    if code {
        let ledger = crate::var_or("PLAN_LEDGER", &format!("{store}/approved.jsonl"));
        let head = format!("# {id}");
        let titled = |f: &String| {
            let title = plans::read(f).and_then(|t| {
                t.lines()
                    .find(|l| l.starts_with("# "))
                    .map(str::to_lowercase)
            });
            title.is_some_and(|t| {
                let rest = t.strip_prefix(&head).map(|r| r.chars().next());
                rest.is_some_and(|c| {
                    c.is_none_or(|c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
                })
            })
        };
        let named = json::values(&std::fs::read_to_string(ledger).unwrap_or_default());
        let named = named
            .iter()
            .filter_map(|v| v.str_at("plan").rsplit('/').next())
            .filter(|b| !b.is_empty());
        found.extend(named.map(|b| format!("{live}/{b}")).filter(titled));
    }
    let real = found
        .iter()
        .filter_map(|f| std::fs::canonicalize(f).ok())
        .filter(|p| p.is_file());
    let mut real: Vec<String> = real.map(|p| p.display().to_string()).collect();
    real.sort();
    real.dedup();
    real.retain(|f| {
        plans::pointer(f, home).is_none() && !plans::superseded(f) && !open_phases(f).is_empty()
    });
    match &real[..] {
        [f] => Some(f.clone()),
        _ => None,
    }
}

fn open_phases(plan: &str) -> Vec<String> {
    let list = plans::phase_list(plan);
    list.iter()
        .filter(|p| p.str_at("state") == "open")
        .map(|p| p.str_at("name").to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn item(extra: &str) -> String {
        crate::queue::fixture::text(
            &format!("slug: hand\nstatus: ok\nrow: agent-runtime:ar-7074\n{extra}"),
            "fix the notes job\n",
        )
    }

    const LANDED: &str = "pr: o/game#42\nmerged: abc\n";

    #[test]
    fn an_open_item_is_read_as_its_close_ok_will_leave_it() {
        // The lookup runs before the move, on an item that reads no status: ok yet (2026-12-29, the reap of a
        // merged PR left its box open).
        let s = Scratch::new("handplan-open");
        write(
            &s.0.join("_live/hand.md"),
            &plan_text("p", "- [ ] 1. fix\n"),
        );
        let open = crate::queue::fixture::text(
            "slug: hand\nstatus: review\npr: o/game#42\nmerged: abc\n",
            "fix it\n",
        );
        let store = s.0.to_string_lossy();
        // NEGATIVE CONTROL: read as it is, the item has no record and names no plan.
        assert!(header(&open, &store, "/h").is_empty());
        let m = Move {
            to: "done".into(),
            status: "ok".into(),
            end: "landed_by_other".into(),
            ..Default::default()
        };
        let closed = as_closed(&open, &m);
        assert!(closed.starts_with("status: ok\nend_reason: landed_by_other\n"));
        let got = header(&closed, &store, "/h");
        assert_eq!(got.get(1), Some(&pair("phases", "1")));
    }

    fn plan_text(title: &str, boxes: &str) -> String {
        format!("# {title}\n\n## Phases\n\n{boxes}")
    }

    /// The plan file `text`'s close names, by its base name, over the plans written in `s`.
    fn named(s: &Scratch, text: &str) -> Option<String> {
        let h = header(text, &s.0.to_string_lossy(), "/h");
        let plan = h.iter().find(|(k, _)| k == "plan")?;
        Some(plan.1.rsplit('/').next().unwrap_or_default().to_string())
    }

    #[test]
    fn a_plan_named_for_the_row_or_the_item_is_written_with_its_one_open_phase() {
        let s = Scratch::new("handplan-named");
        for (file, boxes) in [
            ("_live/ar-7074.md", "- [x] 1. read (#9)\n- [ ] 2. write\n"),
            ("_live/hand.md", "- [x] 1. read (#9)\n- [ ] 2. write\n"),
        ] {
            let f = s.0.join(file);
            write(&f, &plan_text("the work", boxes));
            let got = header(&item(LANDED), &s.0.to_string_lossy(), "/h");
            let want = fs::canonicalize(&f).unwrap().display().to_string();
            assert_eq!(got, vec![pair("plan", &want), pair("phases", "2")]);
            fs::remove_file(f).unwrap();
        }
    }

    #[test]
    fn an_item_promoted_from_a_board_row_has_its_row_in_from() {
        let s = Scratch::new("handplan-from");
        write(
            &s.0.join("_live/ar-7074.md"),
            &plan_text("x", "- [ ] 1. a\n"),
        );
        let text = item(LANDED).replace("row: agent-runtime:", "from: board:agent-runtime:");
        assert_eq!(named(&s, &text).as_deref(), Some("ar-7074.md"));
        let asked = text.replace("from: board:", "from: ask:");
        assert_eq!(named(&s, &asked), None, "an ask names no row");
    }

    #[test]
    fn an_approved_plan_whose_title_opens_with_the_row_is_found_and_no_other() {
        let s = Scratch::new("handplan-title");
        let draft = s.0.join("_live/draft.md");
        write(
            &draft,
            &plan_text("ar-7074: the notes job", "- [ ] 1. only\n"),
        );
        // In no ledger, it was never approved.
        assert_eq!(named(&s, &item(LANDED)), None);
        write(
            &s.0.join("approved.jsonl"),
            "{\"epoch\":1,\"plan\":\"/x/.claude/plans/draft.md\"}\n",
        );
        assert_eq!(named(&s, &item(LANDED)).as_deref(), Some("draft.md"));
        for title in ["ar-70741: another", "ar-7074-b", "Follow-up to ar-7074"] {
            write(&draft, &plan_text(title, "- [ ] 1. only\n"));
            assert_eq!(named(&s, &item(LANDED)), None, "{title}");
        }
    }

    #[test]
    fn a_plan_is_named_only_where_the_answer_is_plain() {
        let s = Scratch::new("handplan-plain");
        let f = s.0.join("_live/ar-7074.md");
        for (why, text) in [
            (
                "two open phases",
                plan_text("x", "- [ ] 1. a\n- [ ] 2. b\n"),
            ),
            ("finished", plan_text("x", "- [x] 1. a (#9)\n")),
            (
                "superseded",
                plan_text("x\n\nSuperseded by other.md", "- [ ] 1. a\n"),
            ),
        ] {
            write(&f, &text);
            assert_eq!(named(&s, &item(LANDED)), None, "{why}");
        }
        write(&f, &plan_text("x", "- [ ] 1. a\n"));
        let two = s.0.join("_live/hand.md");
        write(&two, &plan_text("y", "- [ ] 1. b\n"));
        assert_eq!(named(&s, &item(LANDED)), None, "two plans");
        fs::remove_file(two).unwrap();
        for extra in [
            "",
            "pr: o/game#42\n",
            "pr: o/game#42\nmerged: abc\npartial: yes\n",
            "pr: o/game#42\ntags: validate\n",
            "pr: o/game#42\nplan: /p/own.md\nphases: 1\n",
            "pr: o/game#42\nmerged: abc\ntakes: agent-runtime:ar-5\n",
        ] {
            assert_eq!(named(&s, &item(extra)), None, "{extra}");
        }
        let brief = item(LANDED).replace("fix the", "Phase 3 of the plan /p/own.md: fix the");
        assert_eq!(named(&s, &brief), None, "a brief that names its phase");
        // NEGATIVE CONTROL: with none of those, the same plan is named
        assert_eq!(named(&s, &item(LANDED)).as_deref(), Some("ar-7074.md"));
    }

    #[test]
    fn a_plan_whose_lines_carry_rows_names_the_open_lines_of_the_items_row_alone() {
        let s = Scratch::new("handplan-rows");
        let f = s.0.join("_live/ar-7074.md");
        let rows = |boxes: &str| {
            write(&f, &plan_text("x", boxes));
            let h = header(&item(LANDED), &s.0.to_string_lossy(), "/h");
            h.iter().find(|(k, _)| k == "phases").map(|p| p.1.clone())
        };
        // Phase 1 is another row's: agent-land ticks it through that row's brief, and the close must not
        // read phase 2 as the one left and tick it for this PR.
        let other = "- [ ] 1. a <!-- row:ar-1 -->\n- [ ] 2. b <!-- row:ar-2 -->\n";
        assert_eq!(rows(other), None, "no line carries the item's row");
        let after = "- [x] 1. a <!-- row:ar-1 --> (#9)\n- [ ] 2. b <!-- row:ar-2 -->\n";
        assert_eq!(rows(after), None, "one open line, another row's");
        let mine = "- [ ] 1. a <!-- row:ar-7074 -->\n- [ ] 2. b <!-- row:ar-2 -->\n- [ ] 3. c <!-- row:ar-7074 -->\n";
        assert_eq!(rows(mine).as_deref(), Some("1 3"));
        let done = "- [x] 1. a <!-- row:ar-7074 --> (#9)\n- [ ] 2. b <!-- row:ar-2 -->\n";
        assert_eq!(rows(done), None, "its line is ticked already");
    }

    #[test]
    fn a_sub_phase_line_of_the_items_row_is_named_by_its_label() {
        let s = Scratch::new("handplan-sub");
        write(
            &s.0.join("_live/ar-7074.md"),
            &plan_text(
                "x",
                "- [ ] 1. a <!-- row:ar-1 -->\n- [ ] 1b. b <!-- row:ar-7074 -->\n",
            ),
        );
        let h = header(&item(LANDED), &s.0.to_string_lossy(), "/h");
        assert_eq!(
            h.iter().find(|(k, _)| k == "phases").map(|p| p.1.as_str()),
            Some("1b")
        );
    }

    #[test]
    fn the_rows_plan_is_the_one_open_one() {
        let store = std::env::temp_dir().join(format!("plan-for-row-{}", std::process::id()));
        let live = store.join("_live");
        std::fs::create_dir_all(&live).unwrap();
        let put = |n: &str, t: &str| std::fs::write(live.join(n), t).unwrap();
        put("titled.md", "# AR-7: do it\n## Phases\n- [ ] one\n");
        put("other.md", "# ar-70: no\n## Phases\n- [ ] one\n");
        std::fs::write(
            store.join("approved.jsonl"),
            "{\"plan\":\"/x/titled.md\"}\n{\"plan\":\"/x/other.md\"}\n",
        )
        .unwrap();
        let s = store.display().to_string();
        let got = |id: &str, item: &str| {
            plan_for_row(&s, id, item, "/h").map(|p| p.rsplit('/').next().unwrap().to_string())
        };
        assert_eq!(got("ar-7", "x"), Some("titled.md".into()));
        assert_eq!(got("ar-8", "other"), Some("other.md".into()));
        assert_eq!(got("ar-7", "other"), None); // two
        put("titled.md", "# AR-7: do it\n## Phases\n- [x] one\n");
        assert_eq!(got("ar-7", "x"), None);
        std::fs::remove_dir_all(&store).unwrap();
    }
}
