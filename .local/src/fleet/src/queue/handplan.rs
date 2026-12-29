//! The plan of an item that names none: the one approved plan a hand session worked for the item's
//! board row. A close ok writes it on the item (`plan:`, `phases:`, `phase_keys:`) before its tick
//! (plantick), so the box is ticked and the plan's rows close whoever closes the item, a PR the merge
//! queue merged with no session included. agent-land alone did this at its own landing, so 25 of 49
//! items reap closed on a merged PR left their box open (2026-12-22, ar-11443).

use super::moveverbs::{Move, Moved};
use super::owners;
use super::plan;
use super::planscan::record;
use crate::json::{self, Value};
use crate::plans;
use crate::store::set::{pair, write_header, Pair};
use std::fs;
use std::path::Path;

/// A move to done ok whose caller names no plan (`--plan`) first writes the item's hand plan on it, for
/// plantick to tick; any other move passes through.
pub(super) fn on_close(m: &Move, mv: Moved) -> Moved {
    if m.to == "done" && m.status == "ok" && m.plan.is_empty() {
        stamp(&mv.dest);
    }
    mv
}

/// Writes its hand plan on `item`, a done item file, when it landed a PR, names no plan and has one. A
/// header that cannot be written is a warning, never a failed close: the box stays open, as it was.
fn stamp(item: &Path) {
    let Ok(text) = fs::read(item) else { return };
    let pairs = header(
        &String::from_utf8_lossy(&text),
        &crate::planlinks::store(),
        &crate::var("HOME"),
    );
    if pairs.is_empty() {
        return;
    }
    if let Err(e) = write_header(item, &pairs, &[]) {
        eprintln!(
            "agent-queue: {}: could not name its plan: {e}",
            item.display()
        );
    }
}

/// The header fields of the plan the done item `text` landed, none when it names a plan or a phase
/// itself, landed no PR, or has no plan [`plan_for_row`] finds with exactly one open phase.
fn header(text: &str, store: &str, home: &str) -> Vec<Pair> {
    let Some(rec) = record(text) else {
        return vec![];
    };
    // merged: is the proof the PR landed, so a close that only names a PR (a reference, an earlier step) ticks nothing.
    if rec.pr.is_empty()
        || rec.merged.is_empty()
        || !rec.plan.is_empty()
        || !owners::task_plan_phases(&rec.task).is_empty()
    {
        return vec![];
    }
    let key = rec.row.split_once(':').map_or("", |(_, k)| k);
    let one = || {
        let file = plan_for_row(store, key, &rec.slug, home)?;
        let list = plan::phases(&Value::Arr(plans::phase_list(&file)).to_json()).ok()?;
        let mut open = list.iter().filter(|p| p.state == "open");
        // A sub-phase (`3b`) is no number a tick can place.
        let n = open.next().filter(|_| open.next().is_none())?.n.text();
        n.parse::<u64>().ok()?;
        let keys = plan::keys_of(&list, &n)?;
        let keys = Value::Arr(keys.into_iter().map(Value::Str).collect());
        Some(vec![
            pair("plan", &file),
            pair("phases", &n),
            pair("phase_keys", &keys.to_json()),
        ])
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
    use crate::test_util::{write, Scratch};

    fn item(extra: &str) -> String {
        format!(
            "slug: hand\nstatus: ok\nrow: agent-runtime:ar-7074\n{extra}---\nfix the notes job\n"
        )
    }

    const LANDED: &str = "pr: o/game#42\nmerged: abc\n";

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
            assert_eq!(got[0], pair("plan", &want));
            assert_eq!(got[1], pair("phases", "2"));
            assert_eq!(got[2].0, "phase_keys");
            assert!(got[2].1.contains("write"), "{}", got[2].1);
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
        ] {
            assert_eq!(named(&s, &item(extra)), None, "{extra}");
        }
        let brief = item(LANDED).replace("fix the", "Phase 3 of the plan /p/own.md: fix the");
        assert_eq!(named(&s, &brief), None, "a brief that names its phase");
        // NEGATIVE CONTROL: with none of those, the same plan is named
        assert_eq!(named(&s, &item(LANDED)).as_deref(), Some("ar-7074.md"));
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
