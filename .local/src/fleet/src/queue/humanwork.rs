//! `agent-queue human-work <ask id> [--answer <answer>]`: each active item the human asked for that the
//! ask, once answered, could take off the queue past cancel_guard, one slug a line. Two things take
//! one: the ask's resume command (an `agent-queue drop`, a `move --status cancelled`, a `return
//! --drop`, or a `return` of an item with no board row and none filed for it, with the chain a return takes), and the ask
//! naming the item while it offers a cancel or drop option, the answer cancel_guard reads. With
//! `--answer`, the naming counts unless that answer drops nothing (`answer_spares`): keep, park or
//! return takes nothing off the queue, so agent-ask lets the judge give it. The resume's count on any
//! answer. Only the human drops their own work (ar-5962: the judge answered PVqj0D, whose resume
//! cancelled hc-820, a row the human had requested). The tests are `hold::human_work`'s and
//! cancel_guard's own (cancel.rs), so the two cannot drift.
//!
//! The output is a set: sorted by byte, each slug once. The bash verb's `sort -u` sorted by locale,
//! which the two callers (agent-ask's floor and post) never read.

use super::addops::die;
use super::cancel;
use super::reads::{locked, print, setting};
use super::{asks, cli, hold, setops, store};
use std::collections::BTreeSet;
use std::path::Path;

/// One command of a resume line that runs agent-queue: its verb, the slug it names, and its flag
/// (`drop` for a return --drop, `cancelled` for a move --status cancelled, else empty).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Take {
    pub verb: String,
    pub slug: String,
    pub flag: String,
}

/// The words of `line` as GNU `xargs printf '%s\n'` reads them: blanks and newlines separate, a
/// backslash takes the next byte, quotes group and never expand. None when a quote never closes
/// (xargs refuses the line). A trailing backslash is dropped.
fn xargs_words(line: &str) -> Option<Vec<String>> {
    let b = line.as_bytes();
    let (mut words, mut cur, mut open) = (Vec::new(), Vec::new(), false);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\n' => {
                if open {
                    words.push(std::mem::take(&mut cur));
                    open = false;
                }
            }
            b'\\' => {
                open = true;
                i += 1;
                if let Some(&n) = b.get(i) {
                    cur.push(n);
                }
            }
            q @ (b'\'' | b'"') => {
                open = true;
                let end = b[i + 1..].iter().position(|&c| c == q || c == b'\n')?;
                if b[i + 1 + end] != q {
                    return None;
                }
                cur.extend_from_slice(&b[i + 1..i + 1 + end]);
                i += end + 1;
            }
            c => {
                open = true;
                cur.push(c);
            }
        }
        i += 1;
    }
    if open {
        words.push(cur);
    }
    Some(
        words
            .into_iter()
            .map(|w| String::from_utf8_lossy(&w).into_owned())
            .collect(),
    )
}

/// The lines `resume_takes` walks: the xargs words one a line, trailing newlines gone as `$(...)`
/// drops them (an empty line for no words, a word with a newline in it several lines); else the
/// line split on every space-class byte, as `tr -s '[:space:]' '\n'` does.
fn word_lines(line: &str) -> Vec<String> {
    let text = match xargs_words(line) {
        Some(w) => w.join("\n"),
        None => {
            let mut t = String::new();
            let mut gap = false;
            for c in line.chars() {
                if matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r') {
                    if !gap {
                        t.push('\n');
                    }
                    gap = true;
                } else {
                    t.push(c);
                    gap = false;
                }
            }
            t
        }
    };
    text.trim_end_matches('\n')
        .split('\n')
        .map(String::from)
        .collect()
}

/// A resume command line's agent-queue drop, return and move commands. Its words are read as a
/// shell reads them (quotes, never an expansion), else split on blanks when its quotes do not pair
/// (a prompt's "don't"); `&&`, `||` and `;` end one command, spaced or not, and `|` does when
/// spaced. A quoted word that runs agent-queue (`bash -c '...'`) is read once more, so the command
/// inside it counts.
pub(crate) fn resume_takes(line: &str) -> Vec<Take> {
    takes_of(line, false)
}

/// Whether a drop's words, up to the next command, carry an evidence form (`--dup-of`, `--done-by`),
/// which needs no ask and takes nothing off the queue on the human's word.
fn drop_evidence(words: &[String]) -> bool {
    words
        .iter()
        .take_while(|w| !matches!(w.as_str(), "&&" | "||" | "|" | ";"))
        .any(|w| w == "--dup-of" || w == "--done-by")
}

fn takes_of(line: &str, inner: bool) -> Vec<Take> {
    let spaced = line
        .replace("&&", " && ")
        .replace("||", " || ")
        .replace(';', " ; ");
    let (mut out, mut w) = (Vec::new(), Vec::new());
    for w2 in word_lines(&spaced) {
        let after = w2
            .find("agent-queue")
            .map(|i| &w2[i + "agent-queue".len()..]);
        let blank = |c: char| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r');
        if !inner && after.is_some_and(|a| a.contains(blank)) {
            out.extend(takes_of(&w2, true));
        } else {
            w.push(w2);
        }
    }
    let word = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    for i in 0..w.len() {
        if w[i].rsplit('/').next() != Some("agent-queue") {
            continue;
        }
        let verb = word(i + 1);
        if !matches!(verb, "drop" | "return" | "move") {
            continue;
        }
        let (mut slug, mut flag) = ("", "");
        for (j, wj) in w.iter().enumerate().skip(i + 2) {
            match wj.as_str() {
                "&&" | "||" | "|" | ";" => break,
                "--drop" => flag = "drop",
                "--status=cancelled" => flag = "cancelled",
                "--status" => {
                    if word(j + 1) == "cancelled" {
                        flag = "cancelled";
                    }
                }
                s if s.starts_with('-') => {}
                s => {
                    if slug.is_empty() {
                        slug = s;
                    }
                }
            }
        }
        if !slug.is_empty() && !(verb == "drop" && drop_evidence(&w[i + 2..])) {
            out.push(Take {
                verb: verb.into(),
                slug: slug.into(),
                flag: flag.into(),
            });
        }
    }
    out
}

/// Whether the answer drops nothing as cancel_guard reads one: its first word, cut as cancel_guard
/// cuts it, is one of the ask's options (`keys`, from `cancel::option_key`) and not cancel or drop,
/// and no word of it says cancel or drop. Any other answer is held for the human: cancel_guard also
/// takes a worded one through agent-ask answer-names ("dropping it", an option's note), which a word
/// match alone would miss.
pub(crate) fn answer_spares(keys: &[String], answer: &str) -> bool {
    let first = answer.split('\n').next().unwrap_or("");
    let a = first
        .split([' ', '\t'])
        .find(|w| !w.is_empty())
        .unwrap_or("");
    let a = a.strip_suffix(['.', ',', ';', ':', '!']).unwrap_or(a);
    let a = a.to_ascii_lowercase();
    !a.is_empty()
        && !cancel::is_cancel_answer(&a)
        && !cancel::cancel_word(answer)
        && keys.contains(&a)
}

/// The text after the first `resume:` line's prefix, as `sed -n '/^resume: */{s///p;q;}'` takes it.
fn resume_line(ask: &str) -> String {
    ask.split('\n')
        .find_map(|l| l.strip_prefix("resume:"))
        .map(|r| r.trim_start_matches(' ').to_string())
        .unwrap_or_default()
}

/// Whether the human asked for the item in file `g`.
fn asked_by_human(g: &Path) -> bool {
    hold::human_work(&store::field(g, "from"), &store::field(g, "tags"))
}

/// The items the resume line's commands would take off the queue: the one a drop or a move to
/// cancelled names, a return --drop's chain, a return's chain of items with no board row.
fn resume_slugs(s: &super::add::Setting, line: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for t in resume_takes(line) {
        let copies = store::active_copies(&s.dir, &t.slug);
        let g = match copies.as_slice() {
            [] => continue,
            [g] => g.display().to_string(),
            _ => {
                die(cli::twins(&t.slug, &copies));
                continue;
            }
        };
        let taken: Vec<(String, String)> = match (t.verb.as_str(), t.flag.as_str()) {
            ("drop", _) | ("move", "cancelled") => vec![(t.slug.clone(), g)],
            ("return", "drop") => setops::chain_of(&s.dir.join("queued"), &t.slug, &g),
            ("return", _) => setops::chain_of(&s.dir.join("queued"), &t.slug, &g)
                .into_iter()
                .filter(|(_, f)| hold::item_row(f).is_empty() && !return_files_row(s, f, false))
                .collect(),
            _ => continue,
        };
        out.extend(
            taken
                .into_iter()
                .filter(|(_, f)| asked_by_human(Path::new(f)))
                .map(|(slug, _)| slug),
        );
    }
    out
}

/// return_files_row: a return of the item files it a new row, so its work waits on the board
/// and is not lost (ar-10197): it has none, it is of a kind a row stands in for (hold::files_row_kind), and
/// its project's rows go on a lab sheet. Otherwise a return of it with no row is the cancel guard's.
/// `asked`: the return goes behind an ask gate (hold::files_row_kind).
pub(super) fn return_files_row(s: &super::add::Setting, f: &str, asked: bool) -> bool {
    project_map::Registry::from_path(&s.map).is_some_and(|reg| files_row(&reg, f, asked))
}

fn files_row(reg: &project_map::Registry, f: &str, asked: bool) -> bool {
    let item = Path::new(f);
    hold::item_row(f).is_empty()
        && hold::files_row_kind(&store::field(item, "from"), asked)
        && boarded(reg, &store::field(item, "project"))
}

/// Whether the project's rows go on a lab sheet, so a return can file one (dispatch row_home reads it too).
pub(crate) fn boarded(reg: &project_map::Registry, project: &str) -> bool {
    !super::story::project_board(reg, project).1.is_empty()
}

/// The active items the ask's text names whole, of those the human asked for.
fn named_slugs(s: &super::add::Setting, ask: &str) -> BTreeSet<String> {
    ["review", "running", "queued"]
        .iter()
        .flat_map(|st| store::items_in(&s.dir.join(st)))
        .filter_map(|f| {
            let slug = store::field(&f, "slug");
            (!slug.is_empty() && asked_by_human(&f) && cancel::names(ask, &slug)).then_some(slug)
        })
        .collect()
}

/// `human-work <ask id> [--answer <answer>]`, the verb.
pub fn human_work(args: &[String]) -> i32 {
    let id = args.first().map_or("", String::as_str);
    if !asks::is_id(id) {
        return die("usage: agent-queue human-work <ask id> [--answer <answer>]");
    }
    let root = agent_core::asks::root();
    let Some(file) = agent_core::asks::find(&root, id) else {
        return die(format!("ask {id}: no such ask"));
    };
    let ask = std::fs::read(&file)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let keys: Vec<String> = cli::options_of(&root, id)
        .iter()
        .map(|o| cancel::option_key(o))
        .collect();
    let named = !(args.get(1).is_some_and(|a| a == "--answer")
        && answer_spares(&keys, args.get(2).map_or("", String::as_str)));
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let slugs = locked(&s, || {
        let mut out = resume_slugs(&s, &resume_line(&ask));
        if named && keys.iter().any(|k| cancel::is_cancel_answer(k)) {
            out.extend(named_slugs(&s, &ask));
        }
        out
    });
    match slugs {
        Ok(out) => {
            print(&out.into_iter().collect::<Vec<_>>());
            0
        }
        Err(rc) => rc,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(verb: &str, slug: &str, flag: &str) -> Take {
        Take {
            verb: verb.into(),
            slug: slug.into(),
            flag: flag.into(),
        }
    }

    #[test]
    fn a_line_is_read_as_a_shell_reads_its_words() {
        let w = |l: &str| xargs_words(l).unwrap();
        assert_eq!(w("a  b\tc"), ["a", "b", "c"]);
        assert_eq!(w("a 'b c' \"d e\"f"), ["a", "b c", "d ef"]);
        assert_eq!(w("a\\ b c\\"), ["a b", "c"]);
        assert_eq!(w("'it\\'"), ["it\\"]);
        assert_eq!(w("x ''"), ["x", ""]);
        assert_eq!(w(""), Vec::<String>::new());
        assert!(xargs_words("don't stop").is_none());
        assert!(xargs_words("'a\nb'").is_none());
    }

    #[test]
    fn an_unpaired_quote_splits_on_blanks() {
        assert_eq!(word_lines("don't  stop\n"), ["don't", "stop"]);
        assert_eq!(word_lines(" don't"), ["", "don't"]);
        assert_eq!(word_lines(""), [""]);
        assert_eq!(word_lines("a 'b c'"), ["a", "b c"]);
        assert_eq!(word_lines("'a b\nc' d"), ["'a", "b", "c'", "d"]);
    }

    #[test]
    fn a_resume_line_is_its_agent_queue_commands() {
        let t = resume_takes;
        assert_eq!(t("agent-queue drop fix-ci"), [take("drop", "fix-ci", "")]);
        assert!(t("agent-queue drop fix-ci --dup-of other --why x").is_empty());
        assert!(t("agent-queue drop --done-by o/r#9 fix-ci --why x").is_empty());
        assert_eq!(
            t("~/.local/bin/agent-queue return --drop fix-ci --why 'x y'"),
            [take("return", "fix-ci", "drop")]
        );
        assert_eq!(
            t("agent-queue move fix-ci --status cancelled"),
            [take("move", "fix-ci", "cancelled")]
        );
        assert_eq!(
            t("agent-queue move --status=cancelled fix-ci"),
            [take("move", "fix-ci", "cancelled")]
        );
        assert_eq!(
            t("agent-queue move fix-ci review"),
            [take("move", "fix-ci", "")]
        );
        assert_eq!(t("agent-queue show fix-ci"), Vec::<Take>::new());
        assert_eq!(t("agent-queue drop"), Vec::<Take>::new());
        assert_eq!(t(""), Vec::<Take>::new());
    }

    #[test]
    fn a_command_ends_at_its_separator_spaced_or_not() {
        let t = resume_takes;
        assert_eq!(
            t("agent-queue drop a;agent-queue return --drop b"),
            [take("drop", "a", ""), take("return", "b", "drop")]
        );
        assert_eq!(
            t("agent-queue return a && echo --drop"),
            [take("return", "a", "")]
        );
        assert_eq!(
            t("agent-queue return a | grep --drop"),
            [take("return", "a", "")]
        );
        assert_eq!(t("agent-queue return a || agent-queue drop b").len(), 2);
    }

    #[test]
    fn a_quoted_command_is_read_once_more() {
        assert_eq!(
            resume_takes("bash -c 'agent-queue drop fix-ci'"),
            [take("drop", "fix-ci", "")]
        );
        // A prompt's apostrophe leaves the quotes unpaired: split on blanks, the command still reads.
        assert_eq!(
            resume_takes("don't agent-queue drop fix-ci"),
            [take("drop", "fix-ci", "")]
        );
        // Only once: the word inside the inner one is not read again.
        assert_eq!(
            resume_takes("bash -c \"bash -c 'agent-queue drop x'\""),
            Vec::<Take>::new()
        );
    }

    #[test]
    fn an_answer_spares_when_its_first_word_is_an_option_that_drops_nothing() {
        let keys: Vec<String> = ["keep", "drop", "park"].map(String::from).to_vec();
        assert!(answer_spares(&keys, "keep"));
        assert!(answer_spares(&keys, "Keep."));
        assert!(answer_spares(&keys, "park it for now"));
        assert!(!answer_spares(&keys, "drop"));
        assert!(!answer_spares(&keys, "keep, then drop it"));
        assert!(!answer_spares(&keys, "dropping it"));
        assert!(!answer_spares(&keys, "remove the row"));
        assert!(!answer_spares(&keys, ""));
        assert!(!answer_spares(&keys, "park\ncancel it"));
        assert!(!answer_spares(&[], "keep"));
    }

    #[test]
    fn a_return_files_a_row_for_an_item_with_none_on_a_lab_sheet() {
        use crate::queue::storytest::reg;
        let d = std::env::temp_dir().join(format!("hw-files-row-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let item = |name: &str, head: &str| {
            let f = d.join(name);
            std::fs::write(&f, format!("{head}\n---\n")).unwrap();
            f.display().to_string()
        };
        let r = reg();
        assert!(files_row(
            &r,
            &item("a.md", "project: ar\nfrom: human"),
            false
        ));
        assert!(!files_row(
            &r,
            &item("b.md", "project: ar\nfrom: human\nrow: home:1"),
            false
        ));
        assert!(!files_row(
            &r,
            &item("c.md", "project: ar\nfrom: auto:sweep"),
            true
        ));
        assert!(!files_row(
            &r,
            &item("d.md", "project: nolab\nfrom: human"),
            false
        ));
        // a validate item gets one only behind an ask (ar-12008), an adopt item behind any gate (ar-13416)
        let validate = item(
            "e.md",
            "project: ar\nfrom: auto:validate\ntags: validate ask/Ab1/x",
        );
        assert!(files_row(&r, &validate, true));
        assert!(!files_row(&r, &validate, false));
        let adopt = item("f.md", "project: ar\nfrom: auto:adopt\nafter: ar-1");
        assert!(files_row(&r, &adopt, false));
        assert!(hold::ask_gated("after/ar-1 ask/Ab1/x"));
        assert!(!hold::ask_gated("after/ar-1 at/2026-12-30/0900"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_resume_line_is_the_first_resume_field() {
        assert_eq!(
            resume_line("a: b\nresume:   agent-queue drop x\nresume: y\n"),
            "agent-queue drop x"
        );
        assert_eq!(resume_line("a: b\n"), "");
        assert_eq!(
            resume_line("resume:agent-queue drop x"),
            "agent-queue drop x"
        );
    }
}
