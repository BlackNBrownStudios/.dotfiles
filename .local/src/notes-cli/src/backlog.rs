//! `notes backlog`: tidy the backlog and print its path (for editor integration).
//! Tidying = sweep checked items into `## Done`, stamped `#dYYMMDD`, and restamp the rest.
//!
//! The backlog is the list with no time trigger. A task enters it with a `#bYYMMDD` stamp, the
//! day it arrived (`notes backlog --add`, behind nvim's `<leader>tb`), and [`stale`] hands it
//! back to Focus at `#low` once it has sat there [`MAX_DAYS`], so a someday list cannot bury it.

use crate::config::Profile;
use crate::md;
use agent_core::cli::Logger;
use agent_core::day::{self, Day};
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::fs;
use std::io::Read;

/// How long a task sits in the backlog before `notes today` returns it to Focus.
// limit(order): the longest a row waits behind Focus; then it returns there
pub const MAX_DAYS: i64 = 90;

/// The description line a new backlog file is created with.
pub const DESC: &str =
    "Tasks with no date. `<leader>tb` files one here; one left 90 days returns to Focus at #low.";

/// `task` is `--task`: with `add`, the one task filed in place of stdin.
pub fn run(p: &Profile, log: &Logger, add: bool, task: Option<&str>) -> Result<()> {
    let file = &p.backlog;
    if !file.exists() {
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(
            file,
            format!("---\ntags: [backlog]\n---\n\n# Backlog\n\n{DESC}\n\n## Active\n\n## Done\n"),
        )?;
    }

    let input = to_add(add, task)?;
    let _lock = p.lock(LOCK)?;
    let content = fs::read_to_string(file)?;
    let today = day::today();
    let mut updated = sweep(&content, today);
    if add {
        let (with_new, n) = add_lines(&updated, &input, today)?;
        updated = with_new;
        if n > 0 {
            log.info(
                "backlog",
                &format!("filed {n} task(s) into {}", file.display()),
            );
        }
    }
    if updated != content {
        md::write_atomic(file, &updated)?;
        log.info("backlog", &format!("tidied {}", file.display()));
    }

    println!("{}", file.display());
    Ok(())
}

/// What `--add` files: the one `--task` line, else stdin; nothing without `--add`.
fn to_add(add: bool, task: Option<&str>) -> Result<String> {
    let mut input = String::new();
    if let Some(t) = task {
        input = task_line(t)?;
    } else if add {
        std::io::stdin().read_to_string(&mut input)?;
    }
    Ok(input)
}

/// `--task`'s text as the one open task line `add_lines` files: the text itself when it is
/// already an open task line, else `- [ ] <text>` with a leading plain bullet dropped. One line
/// only, so it is one task and no prose; a closed task has nothing left to file.
fn task_line(text: &str) -> Result<String> {
    let t = text.trim();
    if t.is_empty() || t.contains('\n') {
        bail!("--task takes one line of task text");
    }
    if md::is_open_task(t) {
        return Ok(t.to_string());
    }
    if md::is_task(t) {
        bail!("--task takes an open task; '{t}' is closed");
    }
    let bare = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .unwrap_or(t);
    Ok(format!("- [ ] {}", bare.trim_start()))
}

/// The lock every read-modify-write of the backlog holds (`notes backlog`, `notes today`), so a
/// `<leader>tb` filing and the daily rollover never each write over the other's change.
pub(crate) const LOCK: &str = "backlog";

/// `content` with the task blocks in `input` filed at the top of `## Active`, each task stamped
/// with today's backlog tag, plus how many tasks went in. A block is a task and the lines indented
/// under it; it may come from any depth (a subtask), so the input is dedented first. A task the
/// backlog already holds is skipped with its block: it is already where the caller sent it.
/// Input with no task, or with a line of prose outside a task's block, is refused whole, because
/// the editor deletes what it sent once this succeeds.
pub fn add_lines(content: &str, input: &str, today: Day) -> Result<(String, usize)> {
    // Only `## Active`: a finished copy under `## Done` is not the task being sent.
    let mut seen: HashSet<String> = md::section_lines(content, "Active")
        .unwrap_or_default()
        .iter()
        .filter(|l| md::is_task(l))
        .map(|l| md::task_key(l))
        .collect();
    let mut new = Vec::new();
    let mut keep = false;
    let (mut tasks, mut filed) = (0, 0);
    for line in md::dedent(input).lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) && tasks > 0 {
            if keep {
                new.push(line.to_string());
            }
            continue;
        }
        if !md::is_task(line) {
            bail!("not a task, nothing filed: {}", line.trim());
        }
        tasks += 1;
        keep = seen.insert(md::task_key(line));
        if keep {
            new.push(stamp(line.trim_start(), today));
            filed += 1;
        }
    }
    if tasks == 0 {
        bail!("no task on stdin");
    }
    if new.is_empty() {
        return Ok((content.to_string(), 0));
    }
    Ok((md::insert_under_heading(content, "Active", &new), filed))
}

/// `line` carrying exactly one backlog tag, for `date`, ahead of its priority tag.
fn stamp(line: &str, date: Day) -> String {
    md::normalize_tags(&md::add_tag(
        &md::split_backlog(line).0,
        &md::backlog_tag(date),
    ))
}

/// The open `## Active` tasks that entered the backlog [`MAX_DAYS`] or more before `today`,
/// with the lines indented under them, rewritten for Focus at `#low` with the backlog tag gone;
/// and the backlog without them. An open task with no backlog tag is stamped `today`, so the
/// clock starts the first time it is seen: a task typed in by hand returns like any other.
pub fn stale(content: &str, today: Day) -> (Vec<String>, String) {
    let mut returned = Vec::new();
    let mut out: Vec<String> = Vec::new();
    let mut in_active = false;
    let mut leaving = false; // the task above is returning, so the lines under it go too
    for line in content.lines() {
        if leaving && line.starts_with(char::is_whitespace) && !line.trim().is_empty() {
            returned.push(line.to_string());
            continue;
        }
        leaving = false;
        if let Some(rest) = line.strip_prefix("## ") {
            in_active = rest.trim().eq_ignore_ascii_case("Active");
        } else if in_active
            && md::is_task(line)
            && !md::is_checked(line)
            && !line.starts_with(char::is_whitespace)
        {
            match md::split_backlog(line) {
                (bare, Some(since)) if day::between(since, today) >= MAX_DAYS => {
                    let low = md::add_tag(&md::strip_priority_tag(&bare), "#low");
                    returned.push(md::stamp_line(&low, today, today));
                    leaving = true;
                    continue;
                }
                (_, None) => {
                    out.push(stamp(line, today));
                    continue;
                }
                _ => {}
            }
        }
        out.push(line.to_string());
    }
    let mut rest = out.join("\n");
    if content.ends_with('\n') && !rest.ends_with('\n') {
        rest.push('\n');
    }
    (returned, rest)
}

/// An open line that carries an origin date, its day-count made new; any other line as it is.
fn restamp(line: &str, today: Day) -> String {
    if md::is_task(line) && !md::is_checked(line) && md::find_since(line, today).is_some() {
        // origin_if_new is unused because the line already carries a since: date
        return md::stamp_line(line, today, today);
    }
    line.to_string()
}

/// Move each finished top-level task into the `## Done` section, with the lines indented under it,
/// and recompute day-counts on the rest. An indented line never moves on its own: a finished
/// subtask of an open task stays with it, as in Focus. A section below Done stays below it.
fn sweep(content: &str, today: Day) -> String {
    let mut before: Vec<String> = Vec::new();
    let mut done: Vec<String> = Vec::new();
    let mut moved: Vec<String> = Vec::new();
    let mut after: Vec<String> = Vec::new();
    let mut in_done = false;
    let mut moving = false; // the task above is finished, so the lines under it go too

    for line in content.lines() {
        // A blank line ends no block: a note may follow one, as in `md::brief_details`.
        let blank = line.trim().is_empty();
        let child = !blank && line.starts_with(char::is_whitespace);
        moving = if child || blank {
            moving
        } else {
            md::is_checked(line)
        };
        if line.trim() == "## Done" {
            in_done = true;
        } else if !after.is_empty() || (in_done && line.starts_with("## ")) {
            after.push(line.to_string());
        } else if in_done {
            if !line.trim().is_empty() {
                done.push(line.to_string());
            }
        } else if moving && child {
            moved.push(line.to_string());
        } else if moving && !blank {
            moved.push(ensure_done_stamp(line, today));
        } else {
            before.push(restamp(line, today));
        }
    }

    let mut out = format!("{}\n\n## Done\n", before.join("\n").trim_end());
    for l in done.iter().chain(&moved) {
        out.push_str(l);
        out.push('\n');
    }
    if !after.is_empty() {
        out.push_str(&format!("\n{}\n", after.join("\n").trim_end()));
    }
    out
}

fn ensure_done_stamp(line: &str, today: Day) -> String {
    if md::has_done_tag(line) {
        line.trim_end().to_string()
    } else {
        md::add_tag(line, &md::done_tag(today))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::md::date as d;

    #[test]
    fn sweep_moves_checked_to_done() {
        let c = "# Backlog\n\n## Active\n- [ ] keep me (1d) <!-- since:2026-06-02 -->\n- [x] finished\n\n## Done\n- [x] old #d260501\n";
        let out = sweep(c, d("2026-06-05"));
        // active keeps the unchecked item, restamped
        assert!(out.contains("- [ ] keep me #c0602"));
        // checked item moved under Done with a done stamp
        assert!(out.contains("- [x] finished #d260605"));
        // existing done preserved
        assert!(out.contains("- [x] old #d260501"));
        // a line already stamped is not stamped twice
        assert_eq!(
            ensure_done_stamp("- [x] a #d260501", d("2026-06-05")),
            "- [x] a #d260501"
        );
        // the tag goes before a trailing marker, as add_tag places every tag
        assert_eq!(md::task_text("- [x] finished #d260605"), "finished");
        assert_eq!(
            ensure_done_stamp("- [x] b <!-- id:x-1 -->", d("2026-06-05")),
            "- [x] b #d260605 <!-- id:x-1 -->"
        );
        // only one ## Done heading
        assert_eq!(out.matches("## Done").count(), 1);
        // finished no longer in the active region (before ## Done)
        let active_region = &out[..out.find("## Done").unwrap()];
        assert!(!active_region.contains("finished"));
    }

    /// A task and the lines under it stay one block, and a section below Done is not done.
    #[test]
    fn sweep_moves_whole_blocks() {
        let c = "## Active\n- [ ] open\n  its note\n  - [x] step one\n- [x] shipped #d260601\n  \
                 what it did\n  - [ ] step two\n- [ ] last\n\n## Done\n- [x] old #d260501\n  \
                 old note\n\n## Ideas\n\n- [x] tried\n- a thought\n";
        let want = "## Active\n- [ ] open\n  its note\n  - [x] step one\n- [ ] last\n\n## Done\n\
                    - [x] old #d260501\n  old note\n- [x] shipped #d260601\n  what it did\n  \
                    - [ ] step two\n\n## Ideas\n\n- [x] tried\n- a thought\n";
        let out = sweep(c, d("2026-06-05"));
        assert_eq!(out, want);
        assert_eq!(
            sweep(&out, d("2026-06-05")),
            want,
            "a second sweep changes nothing"
        );
    }

    #[test]
    fn a_blank_line_ends_no_finished_block() {
        let c = "## Active\n- [x] shipped #d260601\n\n  what it did\n\n  and why\n- [ ] last\n\n## Done\n";
        let out = sweep(c, d("2026-06-05"));
        let (active, done) = out.split_once("## Done\n").unwrap();
        assert!(
            !active.contains("what it did") && !active.contains("and why"),
            "{out}"
        );
        assert_eq!(done, "- [x] shipped #d260601\n  what it did\n  and why\n");
        // NEGATIVE CONTROL: a note under an open task stays with it, blank line or not.
        let open = "## Active\n- [ ] open\n\n  its note\n\n## Done\n";
        assert_eq!(sweep(open, d("2026-06-05")), open);
    }

    const FILE: &str = "# Backlog\n\n## Active\n- [ ] old one #b260801 #c0801 #low\n- [ ] kept #b261101 #high\n\n## Done\n- [x] gone #b250101 #d250301\n";

    #[test]
    fn add_stamps_dedents_keeps_children_and_skips_duplicates() {
        let today = d("2026-11-18");
        let input =
            "    - [ ] drone setup #c1110 #high\n      - [ ] print one\n    - [ ] kept #c1101\n";
        let (out, n) = add_lines(FILE, input, today).unwrap();
        assert_eq!(n, 1, "{out}");
        assert!(
            out.contains("## Active\n- [ ] drone setup #c1110 #b261118 #high\n  - [ ] print one\n- [ ] old one"),
            "{out}"
        );
        assert_eq!(out.matches("kept").count(), 1, "{out}");
        // Only duplicates: nothing to write, and still a success, since the task is already here.
        assert_eq!(
            add_lines(FILE, "- [ ] kept\n", today).unwrap(),
            (FILE.to_string(), 0)
        );
        // A finished copy under Done is no reason to skip: the editor would delete the new one.
        let done = "## Active\n\n## Done\n- [x] buy filament #d260301\n";
        let (out, n) = add_lines(done, "- [ ] buy filament\n", today).unwrap();
        assert_eq!(n, 1, "{out}");
        assert!(
            out.contains("## Active\n- [ ] buy filament #b261118"),
            "{out}"
        );
        // A task re-filed from Focus with an old stamp takes today's.
        let (out, _) = add_lines("## Active\n", "- [ ] back again #b260101\n", today).unwrap();
        assert!(out.contains("- [ ] back again #b261118"), "{out}");
    }

    #[test]
    fn add_refuses_prose_whole_so_the_editor_deletes_nothing() {
        let today = d("2026-11-18");
        assert!(add_lines(FILE, "- [ ] a task\nsome prose\n", today).is_err());
        assert!(add_lines(FILE, "## Focus\n", today).is_err());
        assert!(add_lines(FILE, "\n\n", today).is_err());
        // Prose indented under a task is that task's note, and travels with it.
        let (out, n) = add_lines(FILE, "- [ ] a task\n  why it matters\n", today).unwrap();
        assert_eq!(n, 1);
        assert!(
            out.contains("- [ ] a task #b261118\n  why it matters\n"),
            "{out}"
        );
    }

    #[test]
    fn a_task_flag_is_one_open_task_line() {
        assert_eq!(task_line(" fix the chip ").unwrap(), "- [ ] fix the chip");
        assert_eq!(task_line("- [/] doing it").unwrap(), "- [/] doing it");
        assert_eq!(task_line("- fix the chip").unwrap(), "- [ ] fix the chip");
        assert!(task_line("- [x] done already").is_err());
        assert!(task_line("  ").is_err());
        assert!(task_line("a\nb").is_err());
        let (out, n) =
            add_lines(FILE, &task_line("from the web").unwrap(), d("2026-11-18")).unwrap();
        assert_eq!(n, 1);
        assert!(out.contains("- [ ] from the web #b261118\n"), "{out}");
    }

    #[test]
    fn stale_returns_a_task_after_max_days_at_low() {
        let file = "## Active\n- [ ] old one #b260801 #c0801 #high\n  note under it\n- [ ] kept #b261101\n- [ ] typed by hand\n\n## Done\n- [x] gone #b250101 #d250301\n";
        let (back, rest) = stale(file, d("2026-11-18"));
        assert_eq!(back, vec!["- [ ] old one #c0801 #low", "  note under it"]);
        assert_eq!(
            rest,
            "## Active\n- [ ] kept #b261101\n- [ ] typed by hand #b261118\n\n## Done\n- [x] gone #b250101 #d250301\n"
        );
        // Day 89 stays; day 90 returns.
        let (back, _) = stale("## Active\n- [ ] x #b260821\n", d("2026-11-18"));
        assert!(back.is_empty(), "{back:?}");
        let (back, _) = stale("## Active\n- [ ] x #b260820\n", d("2026-11-18"));
        assert_eq!(back, vec!["- [ ] x #c1118 #low"]);
    }

    #[test]
    fn the_backlog_tag_is_a_stamp_not_text() {
        assert_eq!(
            md::task_key("- [ ] a #b261118 #low"),
            md::task_key("- [ ] a")
        );
        assert!(md::is_backlog_tag("b261118"));
        assert!(!md::is_backlog_tag("b1118"));
        assert!(!md::is_backlog_tag("backlog"));
    }
}
