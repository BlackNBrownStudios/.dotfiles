//! The plan of an item that names none: the one approved plan a hand session worked for the item's
//! board row. A close ok writes it on the item (`plan:`, `phases:`, `phase_keys:`) before its tick
//! (plantick), so the box is ticked and the plan's rows close whoever closes the item, a PR the merge
//! queue merged with no session included. agent-land alone did this at its own landing, so 25 of 49
//! items reap closed on a merged PR left their box open (2026-12-22, ar-11443).

use super::planscan::{realpath_m, record};
use super::{owners, plan};
use crate::json::{self, Value};
use crate::plans;
use crate::store::set::{pair, write_header, Pair};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Where the approved plans are: the plan store's `_live` and the ledger of approvals.
struct Store {
    live: PathBuf,
    ledger: PathBuf,
}

impl Store {
    fn read() -> Store {
        let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        let root =
            set("PLAN_STORE").map_or_else(|| agent_core::store::path("plans"), PathBuf::from);
        Store {
            live: root.join("_live"),
            ledger: set("PLAN_LEDGER").map_or_else(|| root.join("approved.jsonl"), PathBuf::from),
        }
    }
}

/// Writes its hand plan on `item`, a done item file, when it landed a PR, names no plan and has one. A
/// header that cannot be written is a warning, never a failed close: the box stays open, as it was.
pub(super) fn stamp(item: &Path) {
    let Ok(text) = fs::read(item) else { return };
    let pairs = header(&String::from_utf8_lossy(&text), &Store::read());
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
/// itself, landed no PR, or has no plan [`hand_plan`] finds with exactly one open phase.
fn header(text: &str, st: &Store) -> Vec<Pair> {
    let Some(rec) = record(text) else {
        return vec![];
    };
    if rec.pr.is_empty() || !rec.plan.is_empty() || !owners::task_plan_phases(&rec.task).is_empty()
    {
        return vec![];
    }
    let key = rec.row.split_once(':').map_or("", |(_, k)| k);
    let one = || {
        let file = hand_plan(st, key, &rec.slug)?;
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

/// The one approved plan for the board row `key`, or the item `slug`: the plan file named for either
/// (`_live/<id>.md`), or one in the ledger whose first `# ` title opens with the row's id (`# ar-7074:
/// ...`, not a title that merely mentions it). Only a plan with an open phase counts, and a pointer
/// stub never does (its phase N is another plan's). Two plans, or none, are None: the tick is made only
/// where the answer is plain (ar-8335).
fn hand_plan(st: &Store, key: &str, slug: &str) -> Option<String> {
    let (key, slug) = (key.to_lowercase(), slug.to_lowercase());
    let mut names: Vec<String> = [&key, &slug]
        .into_iter()
        .filter(|id| file_word(id))
        .map(|id| format!("{id}.md"))
        .collect();
    if row_id(&key) {
        names.extend(
            approved(&st.ledger)
                .into_iter()
                .filter(|f| store_text(&st.live.join(f)).is_some_and(|t| titled_for(&t, &key))),
        );
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let found: BTreeSet<String> = names
        .iter()
        .map(|f| st.live.join(f))
        .filter(|p| p.is_file())
        .map(|p| realpath_m(&p.to_string_lossy()))
        .collect();
    let mut live = found.into_iter().filter(|f| {
        plans::pointer(f, &home).is_none()
            && plans::phase_list(f)
                .iter()
                .any(|p| p.at("state").as_str() == Some("open"))
    });
    live.next().filter(|_| live.next().is_none())
}

fn store_text(p: &Path) -> Option<String> {
    plans::read(&p.to_string_lossy())
}

/// The ledger's plans by file name: it names each by the file a session wrote, and `_live` holds them
/// all (`~/.claude*/plans` link there).
fn approved(ledger: &Path) -> BTreeSet<String> {
    let text = store_text(ledger).unwrap_or_default();
    text.lines()
        .filter_map(json::parse)
        .filter_map(|l| {
            let plan = l.at("plan").as_str()?;
            Some(plan.rsplit('/').next().unwrap_or(plan).to_string())
        })
        .filter(|f| !f.is_empty())
        .collect()
}

/// Whether the text's first `# ` line opens with the row id `key` as a whole word.
fn titled_for(text: &str, key: &str) -> bool {
    let title = plans::records(text).find_map(|l| l.strip_prefix("# "));
    title
        .map(str::to_lowercase)
        .and_then(|t| t.strip_prefix(key).map(str::to_string))
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-'))
}

/// `[a-z0-9][a-z0-9._-]*`: a word that is safe as a file name.
fn file_word(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
}

/// `[a-z0-9]+-[0-9]+`: a board row's id.
fn row_id(id: &str) -> bool {
    id.split_once('-').is_some_and(|(p, n)| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
    })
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

    const LANDED: &str = "pr: o/game#42\n";

    fn plan_text(title: &str, boxes: &str) -> String {
        format!("# {title}\n\n## Phases\n\n{boxes}")
    }

    /// The plan file `text`'s close names, by its base name, over the plans written in `s`.
    fn named(s: &Scratch, text: &str) -> Option<String> {
        let st = Store {
            live: s.0.join("_live"),
            ledger: s.0.join("approved.jsonl"),
        };
        let h = header(text, &st);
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
            let st = Store {
                live: s.0.join("_live"),
                ledger: s.0.join("approved.jsonl"),
            };
            let got = header(&item(LANDED), &st);
            let want = realpath_m(&f.to_string_lossy());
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
            "pr: o/game#42\npartial: yes\n",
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
}
