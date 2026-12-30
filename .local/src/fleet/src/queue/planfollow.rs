//! `plan-row-follow`: two hosts took one board id, the merge gave this side's row a new one, and the
//! plan lines that stand for this side's row name it (store-sync's renumber.sh runs it). A line marked with
//! the old id may stand for either row, in one plan or in two, so each is placed by the two rows' briefs,
//! then by their words. A line neither settles is left and said, never guessed.

use super::plan;
use super::planfile;
use super::planhold::word_in;
use super::planscan::{self, realpath_m};
use crate::plans;
use fleet_base::call::{emit, Call};
use fleet_base::json::Value;
use std::collections::{BTreeSet, HashSet};
use std::io::ErrorKind;
use std::path::Path;

/// One of the two rows that had the id, as the merge's parents hold it.
struct Row {
    words: HashSet<String>,
    board: Value,
    brief: String,
}

impl Row {
    /// A row's words, then its brief on the next line; a queued phase that took a row leaves no brief on it.
    fn read(text: &str) -> Row {
        let (words, brief) = text.split_once('\n').unwrap_or((text, ""));
        let row = Value::obj(vec![
            ("id", Value::Str("row".into())),
            ("state", Value::Str("open".into())),
            ("details", Value::Arr(vec![Value::Str(brief.into())])),
        ]);
        Row {
            words: words_of(words),
            board: Value::obj(vec![("rows", Value::Arr(vec![row]))]),
            brief: brief.to_string(),
        }
    }

    /// The phases of `file` its brief names, as `list` is numbered now: the lines its titles name, empty when
    /// the plan reworded them, none for a brief of another plan. Both rows had the id, so the lines that carry
    /// it cannot say whose they are: the brief's titles do, else its numbers.
    fn phases(&self, file: &str, list: &[plan::Phase]) -> Option<String> {
        let r = planscan::phase_rows(&self.board, file, "")
            .into_iter()
            .next()?;
        let titled =
            planscan::brief_at(&self.brief).and_then(|(_, rest)| plan::titled_lines(list, rest));
        Some(titled.unwrap_or(r.filed))
    }

    fn shared(&self, words: &HashSet<String>) -> usize {
        self.words.intersection(words).count()
    }
}

/// A phase line marked with the old id: its plan's place in the call, its number and name, whose brief names
/// it, and whether the other host's brief names phases of this plan that no line reads as now.
struct Line {
    file: usize,
    at: (String, String),
    ours: bool,
    theirs: bool,
    lost: bool,
}

/// What a call does to its plans, in their order: the phases of each that follow, by number and name, and whether a
/// line of it could be either row's.
struct Placed {
    follow: Vec<BTreeSet<(String, String)>>,
    unsure: Vec<bool>,
}

/// Words too common to tell one row from another.
const FILLER: [&str; 12] = [
    "the", "and", "for", "with", "from", "into", "its", "that", "each", "per", "are", "not",
];

/// The words of `s` that tell one row from another: three characters or more, lower case, no [`FILLER`].
fn words_of(s: &str) -> HashSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(str::to_lowercase)
        .filter(|w| !FILLER.contains(&w.as_str()))
        .collect()
}

/// The words a line shares with a row before they place it.
const ALIKE: usize = 2; // mechanism: one shared word (`clock`, `reader`) is chance, so two is the least that names a row

/// Places each line of `files` marked `old`. A row stands for the phases of one filing, so once this side's
/// brief has its lines (one that names `new` already counts, so a follow run again answers alike), every other
/// line is the other row's. Else the words choose, [`ALIKE`] of them or more, and a tie goes to this side's row
/// when the other has its lines; none choose in a plan where the other row's own line was reworded. A line left
/// on `old` that its words give this side as well is unsure.
fn place(old: &str, new: &str, ours: &Row, theirs: &Row, files: &[String]) -> Placed {
    let (mut lines, mut settled) = (Vec::new(), false);
    for (file, f) in files.iter().enumerate() {
        let f = realpath_m(f);
        let raw = plans::phase_list(&f);
        let list = plan::phases(&Value::Arr(raw.clone()).to_json()).unwrap_or_default();
        let mine = ours.phases(&f, &list).unwrap_or_default();
        let other = theirs.phases(&f, &list);
        let lost = other.as_ref().is_some_and(String::is_empty);
        let other = other.unwrap_or_default();
        for (p, l) in list.iter().zip(&raw) {
            let (row, n) = (l.at("row"), p.n.text());
            settled |= [Some(old), Some(new)].contains(&row.as_str()) && word_in(&mine, &n);
            if row.as_str() == Some(old) {
                lines.push(Line {
                    file,
                    ours: word_in(&mine, &n),
                    theirs: word_in(&other, &n),
                    lost,
                    at: (n, p.name.clone()),
                });
            }
        }
    }
    let other_has = lines.iter().any(|l| l.theirs);
    let mut placed = Placed {
        follow: vec![BTreeSet::new(); files.len()],
        unsure: vec![false; files.len()],
    };
    for l in lines {
        let words = words_of(&l.at.1);
        let (a, b) = (ours.shared(&words), theirs.shared(&words));
        let follows = match (l.ours, l.theirs) {
            // the other host's; when both hosts filed this phase, a row still stands for it
            (_, true) => false,
            (true, false) => true,
            (false, false) => !settled && !l.lost && a >= ALIKE && (a > b || (a == b && other_has)),
        };
        if follows {
            placed.follow[l.file].insert(l.at);
        } else if !l.theirs && a >= b {
            placed.unsure[l.file] = true;
        }
    }
    placed
}

/// The names of the plans whose `epic:` line follows, and the two rows (`Row::read`).
pub(super) struct Rows<'a> {
    pub epics: &'a str,
    pub ours: &'a str,
    pub theirs: &'a str,
}

/// The errors a second run would meet again: retried, one such plan held every later merge's follow.
const LASTING: [ErrorKind; 3] = [
    ErrorKind::InvalidData,
    ErrorKind::NotFound,
    ErrorKind::PermissionDenied,
];

/// Writes `new` for `old` on the lines of `files` that stand for this side's row: `follows\t<plan>` for each
/// plan written, `unsure\t<plan>` for each with a line that could be either row's, `unread\t<plan> <why>` for one
/// no retry mends (gone, no permission, not UTF-8). 1 when a plan could not be written else, so the caller runs
/// it again. A plan with nothing to change is not opened.
pub(super) fn follow(old: &str, new: &str, rows: &Rows, files: &[String]) -> (i32, Vec<String>) {
    let (ours, theirs) = (Row::read(rows.ours), Row::read(rows.theirs));
    let placed = place(old, new, &ours, &theirs, files);
    let (mut rc, mut said) = (0, Vec::new());
    for ((f, names), unsure) in files.iter().zip(&placed.follow).zip(placed.unsure) {
        let slug = Path::new(f).file_stem().unwrap_or_default();
        let epic = word_in(rows.epics, &slug.to_string_lossy());
        if unsure {
            said.push(format!("unsure\t{f}"));
        }
        if !epic && names.is_empty() {
            continue;
        }
        match planfile::rewrite(f, true, |t| plans::follow_text(t, old, new, epic, names)) {
            Ok(true) => said.push(format!("follows\t{f}")),
            Ok(false) => {}
            Err(e) if LASTING.contains(&e.kind()) => {
                said.push(format!("unread\t{f} ({e}) was not read"))
            }
            Err(e) => {
                eprintln!("agent-queue: plan-row-follow: {f}: {e}");
                rc = 1;
            }
        }
    }
    (rc, said)
}

/// plan-row-follow --epics <slugs> --ours <row> --theirs <row> <old id> <new id> <plan>...
pub(super) fn run(c: &Call) -> Result<i32, String> {
    let (old, new) = (c.word(0, "the old id")?, c.word(1, "the new id")?);
    if !plans::is_epic_id(old) || !plans::is_epic_id(new) {
        return Err(format!("plan-row-follow: {old} or {new} is not a row id"));
    }
    let rows = Rows {
        epics: c.flag("--epics").unwrap_or_default(),
        ours: c.need("--ours")?,
        theirs: c.need("--theirs")?,
    };
    let named = match &c.words[2..] {
        [] => match store_plans(old, new, rows.epics) {
            Some(fs) => fs,
            None => return Ok(2),
        },
        fs => fs.to_vec(),
    };
    let (rc, said) = follow(old, new, &rows, &named);
    said.into_iter().for_each(emit);
    Ok(rc)
}

/// The plans of the store that may mean this side's row: each named `<slug>.md` for a slug of `epics`,
/// and each with a phase line marked for either id (one an earlier run already moved names the new
/// one). None when this host has no plan store, which no retry mends.
fn store_plans(old: &str, new: &str, epics: &str) -> Option<Vec<String>> {
    let root = agent_core::store::path("plans");
    let mut files = Vec::new();
    agent_core::paths::walk(&root, &|n| n.ends_with(".md"), &mut files).ok()?;
    let slugs: Vec<String> = epics
        .split_whitespace()
        .map(|s| format!("{s}.md"))
        .collect();
    let marks = [format!("<!-- row:{old} -->"), format!("<!-- row:{new} -->")];
    let mut out: Vec<String> = files
        .iter()
        .filter(|f| {
            f.file_name()
                .is_some_and(|n| slugs.iter().any(|s| n.to_str() == Some(s)))
                || std::fs::read_to_string(f).is_ok_and(|t| marks.iter().any(|m| t.contains(m)))
        })
        .map(|f| f.display().to_string())
        .collect();
    out.sort();
    out.dedup();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    /// Two plans of one store: `a.md` with three open lines and a landed one, `b.md` with one.
    fn store(s: &Scratch, a: &str, b: &str) -> Vec<String> {
        [("a.md", a), ("b.md", b)]
            .map(|(n, text)| {
                let p = s.0.join(n);
                write(&p, text);
                p.to_string_lossy().into_owned()
            })
            .to_vec()
    }

    /// Runs the follow of ar-12 to ar-13; the ids on each plan's phase lines after it, and what it said.
    fn ids(files: &[String], ours: &str, theirs: &str) -> (Vec<Vec<String>>, Vec<String>) {
        let rows = Rows {
            epics: "",
            ours,
            theirs,
        };
        let (rc, said) = follow("ar-12", "ar-13", &rows, files);
        assert_eq!(rc, 0);
        let at = |f: &String| {
            let list = plans::phase_list(f);
            list.iter().map(|p| p.at("row").text()).collect()
        };
        let said = said.iter().map(|l| l.split('\t').next().unwrap().into());
        (files.iter().map(at).collect(), said.collect())
    }

    fn brief(words: &str, n: &str, file: &str, titles: &str) -> String {
        format!("{words}\nPhase {n} of the plan {file}: {titles}. Read the plan whole, then do ONLY this phase.")
    }

    const BOTH: &str = "## Phases\n- [ ] P1 read it <!-- row:ar-9 -->\n- [ ] P2 port the writer <!-- row:ar-12 -->\n- [ ] P3 port the reader <!-- row:ar-12 -->\n";

    #[test]
    fn two_rows_of_one_plan_on_one_id_each_keep_their_own_phase() {
        let s = Scratch::new("planfollow-both");
        let f = store(&s, BOTH, "# b\n");
        let two = brief("port the writer (P2)", "2", &f[0], "port the writer");
        // filed as P2 and renumbered since: its title says which line it is now
        let three = brief("port the reader (P2)", "2", &f[0], "port the reader");
        assert_eq!(ids(&f, &two, &three).0[0], ["ar-9", "ar-13", "ar-12"]);
        // run again, as after a follow that failed on another plan: the other host's line stays
        let (at, said) = ids(&f, &two, &three);
        assert_eq!(at[0], ["ar-9", "ar-13", "ar-12"]);
        assert!(said.is_empty(), "{said:?}");
        let f = store(&s, BOTH, "# b\n");
        assert_eq!(ids(&f, &three, &two).0[0], ["ar-9", "ar-12", "ar-13"]);
    }

    #[test]
    fn a_brief_of_a_path_that_is_gone_is_placed_by_its_titles_not_its_old_number() {
        let s = Scratch::new("planfollow-moved");
        // filed as P1 and P2 of a path this host does not have; a phase was put above them since
        let gone = s.0.join("gone/a.md").display().to_string();
        let ours = brief("port the writer (P1)", "1", &gone, "port the writer");
        let theirs = brief("port the reader (P2)", "2", &gone, "port the reader");
        let f = store(&s, BOTH, "# b\n");
        let (at, said) = ids(&f, &ours, &theirs);
        assert_eq!(at[0], ["ar-9", "ar-13", "ar-12"]);
        assert_eq!(said, ["follows"]);
        // NEGATIVE CONTROL: a title the plan lost places nothing, and words that fit neither are said
        let lost = brief("chore: sweep logs", "2", &gone, "sweep logs");
        let f = store(&s, BOTH, "# b\n");
        let (at, said) = ids(&f, &lost, "docs: a page");
        assert_eq!(at[0], ["ar-9", "ar-12", "ar-12"]);
        assert_eq!(said, ["unsure"]);
    }

    #[test]
    fn a_row_a_phase_took_has_no_brief_and_its_line_follows() {
        let s = Scratch::new("planfollow-taken");
        let took = "## Phases\n- [x] P1 fix the clock (takes ar-12) <!-- row:ar-12 --> (#7)\n";
        let filed = "## Phases\n- [ ] P1 draw the page <!-- row:ar-12 -->\n";
        let f = store(&s, took, filed);
        let theirs = brief("draw the page (P1)", "1", &f[1], "draw the page");
        let (at, said) = ids(&f, "fix(host): the clock drifts", &theirs);
        assert_eq!(
            (at, said),
            (
                vec![vec!["ar-13".to_string()], vec!["ar-12".into()]],
                vec!["follows".into()]
            )
        );
        // the other host's row is the taken one: its line stays, whatever the words say
        let f = store(&s, took, filed);
        let (at, _) = ids(&f, &theirs, "fix(host): the clock drifts");
        assert_eq!(at, [["ar-12"], ["ar-13"]]);
        // the other row is no phase's: the words choose
        let f = store(&s, took, "# b\n");
        let (at, _) = ids(&f, "fix(host): the clock drifts", "chore: sweep logs");
        assert_eq!(at[0], ["ar-13"]);
        let f = store(&s, took, "# b\n");
        let (at, said) = ids(&f, "chore: sweep logs", "fix(host): the clock drifts");
        assert_eq!((at[0].clone(), said.len()), (vec!["ar-12".to_string()], 0));
        // NEGATIVE CONTROL: neither row reads like the line, so it is left and said
        let (at, said) = ids(&f, "chore: sweep logs", "docs: a page");
        assert_eq!(
            (at[0].clone(), said),
            (vec!["ar-12".to_string()], vec!["unsure".to_string()])
        );
    }

    #[test]
    fn a_follow_run_again_moves_the_plan_the_first_run_missed_and_a_settled_line_is_said() {
        let s = Scratch::new("planfollow-again");
        let (ours, theirs) = ("fix(host): the clock drifts", "chore: sweep logs");
        // the first run wrote a.md and found b.md's lock busy
        let f = store(
            &s,
            "## Phases\n- [ ] P1 fix the clock <!-- row:ar-13 -->\n",
            "## Phases\n- [ ] P1 fix the wall clock <!-- row:ar-12 -->\n- [ ] P2 sweep logs <!-- row:ar-12 -->\n",
        );
        let (at, _) = ids(&f, ours, theirs);
        assert_eq!(at[1], ["ar-13", "ar-12"]);
        // this side's brief has its line, so another that reads like it stays, and is said
        let f = store(
            &s,
            "## Phases\n- [ ] P1 fix the clock <!-- row:ar-12 -->\n",
            "## Phases\n- [ ] P1 read the clock <!-- row:ar-12 -->\n",
        );
        let ours = brief(ours, "1", &f[0], "fix the clock");
        let (at, said) = ids(&f, &ours, theirs);
        assert_eq!((at[0][0].as_str(), at[1][0].as_str()), ("ar-13", "ar-12"));
        assert_eq!(said, ["follows", "unsure"]);
    }

    #[test]
    fn a_line_the_other_row_may_have_named_or_that_shares_one_word_is_left_and_said() {
        let s = Scratch::new("planfollow-reworded");
        let text =
            "## Phases\n- [ ] P1 read it\n- [ ] P2 rewrite the serializer <!-- row:ar-12 -->\n";
        let f = store(&s, text, "# b\n");
        let was = brief("port the writer (P2)", "2", &f[0], "port the writer");
        let left = |ours: &str, theirs: &str| {
            let (at, said) = ids(&f, ours, theirs);
            assert_eq!((at[0][1].as_str(), said), ("ar-12", vec!["unsure".into()]));
        };
        // the other host's line was reworded since, so its brief names no line, and it may be this one
        left("chore: rewrite the serializer logs", &was);
        // one word alike is chance
        left("chore: sweep serializer logs", "docs: a page");
        // no word alike, beside a line that is the other row's
        let two = "## Phases\n- [ ] P1 port the writer <!-- row:ar-12 -->\n- [ ] P2 measure it <!-- row:ar-12 -->\n";
        let f = store(&s, two, "# b\n");
        let theirs = brief("port the writer (P1)", "1", &f[0], "port the writer");
        let (at, said) = ids(&f, "chore: sweep logs", &theirs);
        assert_eq!(
            (at[0].clone(), said),
            (vec!["ar-12".to_string(); 2], vec!["unsure".to_string()])
        );
        // NEGATIVE CONTROL: with no brief of the other row on the plan, two words place the line
        let f = store(&s, text, "# b\n");
        let (at, _) = ids(&f, "chore: rewrite the serializer logs", "docs: a page");
        assert_eq!(at[0][1], "ar-13");
    }

    #[test]
    fn of_two_lines_that_read_alike_only_this_sides_moves() {
        let s = Scratch::new("planfollow-alike");
        let text = "## Phases\n- [ ] draw it\n- [ ] verify on the device <!-- row:ar-12 -->\n- [ ] port it\n- [ ] verify on the device <!-- row:ar-12 -->\n";
        let f = store(&s, text, "# b\n");
        let two = brief("verify on the device", "2", &f[0], "verify on the device");
        let four = brief("verify on the device", "4", &f[0], "verify on the device");
        assert_eq!(
            ids(&f, &two, &four).0[0],
            ["null", "ar-13", "null", "ar-12"]
        );
        let f = store(&s, text, "# b\n");
        assert_eq!(
            ids(&f, &four, &two).0[0],
            ["null", "ar-12", "null", "ar-13"]
        );
    }

    #[test]
    fn a_phase_both_hosts_filed_keeps_its_id_and_a_bad_call_or_plan_is_refused() {
        let s = Scratch::new("planfollow-twin");
        let f = store(&s, BOTH, "# b\n");
        let two = brief("port the writer (P2)", "2", &f[0], "port the writer");
        let (at, said) = ids(&f, &two, &two);
        assert_eq!(at[0], ["ar-9", "ar-12", "ar-12"]);
        // P2 is both briefs' own; P3 is on the id and in neither brief, so it stays and is said
        assert_eq!(said, ["unsure"]);
        let rows = Rows {
            epics: "none",
            ours: &two,
            theirs: "",
        };
        // a plan no retry can read is said and done; any other failure asks for the retry
        let at = s.0.join("none.md");
        let none = [at.to_string_lossy().into_owned()];
        let gone = follow("ar-12", "ar-13", &rows, &none);
        std::fs::write(&at, b"epic: ar-12\n\xe9\n").unwrap();
        let latin = follow("ar-12", "ar-13", &rows, &none);
        for (rc, said) in [gone, latin] {
            assert!(
                rc == 0 && said.len() == 1 && said[0].starts_with("unread\t"),
                "{rc} {said:?}"
            );
        }
        std::fs::remove_file(&at).unwrap();
        std::fs::create_dir(&at).unwrap();
        assert_eq!(follow("ar-12", "ar-13", &rows, &none).0, 1);
        let args = [
            "plan-row-follow",
            "--ours",
            "a",
            "--theirs",
            "b",
            "ar-12",
            "x",
            "p.md",
        ];
        let c = Call::parse(&args.map(String::from), &[]).unwrap();
        assert!(run(&c).is_err());
    }
}
