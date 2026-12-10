//! `backfill-briefs [--dry-run | --check]`, the verb brief.rs matches for: it reads the queue
//! (`<entry> list --json`) and the board (`notes board --json`), writes a row's brief through
//! `notes ptask edit` (matched by the row's exact line, so a row that changed since the read is not
//! written), files a row-less item's story row through storyops and links it with `<entry> set`.
//! --dry-run lists each row and its source; --check prints one doctor line (agentctl-project-index,
//! fleet-bench's doctor_fail counts a FAIL) and fails when any row would be written.

use super::admitops::v;
use super::brief::{self, Record};
use super::cli::{read_shared, EX_NO};
use super::story::{self, Notes, Real, Said};
use super::storyfile::Filing;
use super::{store, storyops};
use crate::call::Call;
use crate::clock;
use crate::json::Value;
use project_map::Registry;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OWN: [&str; 3] = ["--entry", "--map", "--in-session"];
const USAGE: &str = "agent-queue: usage: agent-queue backfill-briefs [--dry-run | --check]";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Write,
    Dry,
    Check,
}

/// What the verb reads and writes, so a test answers it with a fake.
trait Side {
    /// notes is on the PATH.
    fn notes(&self) -> bool;
    /// `<entry> list --json --state all --since 3650d`: its output, none when it fails.
    fn items(&self) -> Option<String>;
    /// `notes board --json`, none when it fails.
    fn board(&self) -> Option<Value>;
    /// `notes ptask <proj> --agent --exact edit --brief=<brief> -- <text>`: Err holds its last line.
    fn edit(&self, prof: &str, proj: &str, text: &str, brief: &str) -> Result<(), String>;
    /// The active file of `slug`: none for no item or a busy lock; Err stops the verb (an item in
    /// two files), as store_rc stopped the bash.
    fn find(&self, slug: &str) -> Result<Option<PathBuf>, String>;
    /// The project's board has a sheet (a lab profile and a row code).
    fn has_board(&self, proj: &str) -> bool;
    /// storyops' file_story; Err stops the verb.
    fn file(&self, f: &Filing) -> Result<Said, String>;
    /// `<entry> set <slug> <pairs>`: whether it took.
    fn set(&self, slug: &str, pairs: &[String]) -> bool;
}

struct Live<'a> {
    c: &'a Call,
    dir: PathBuf,
    entry: &'a str,
    reg: Option<Registry>,
}

impl Live<'_> {
    fn entry(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(self.entry);
        cmd.args(args).stdin(Stdio::null());
        cmd
    }
}

impl Side for Live<'_> {
    fn notes(&self) -> bool {
        Real.present()
    }

    fn items(&self) -> Option<String> {
        let mut cmd = self.entry(&["list", "--json", "--state", "all", "--since", "3650d"]);
        cmd.stdout(Stdio::piped());
        let out = crate::spawn(&mut cmd).ok()?.wait_with_output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn board(&self) -> Option<Value> {
        story::board_all(&Real)
    }

    fn edit(&self, prof: &str, proj: &str, text: &str, brief: &str) -> Result<(), String> {
        // `--brief=` replaces the details whole (a row's own `full:`/`was:` lines are in it), and
        // the = form keeps a brief that opens with a dash a value, not a flag.
        let brief = format!("--brief={brief}");
        let args = [
            "ptask", proj, "--agent", "--exact", "edit", &brief, "--", text,
        ];
        match story::merged(&Real, prof, &args) {
            (0, _) => Ok(()),
            (_, out) => Err(story::last_line(&out).to_string()),
        }
    }

    fn find(&self, slug: &str) -> Result<Option<PathBuf>, String> {
        let dir = &self.dir;
        let mut copies = store::active_copies(dir, slug);
        // Two copies seen with no lock held may be one move caught mid-rename (op_find).
        if copies.len() > 1 {
            match read_shared(self.c, dir, || store::active_copies(dir, slug))? {
                Ok(again) => copies = again,
                Err(_) => return Ok(None),
            }
        }
        if copies.len() > 1 {
            let list: Vec<String> = copies.iter().map(|p| p.display().to_string()).collect();
            return Err(format!(
                "{slug} is one item in {} active files: {}; nothing was written. Keep the copy that is right and delete the other, then run the command again",
                copies.len(),
                list.join(" ")
            ));
        }
        Ok(copies.pop())
    }

    fn has_board(&self, proj: &str) -> bool {
        self.reg.as_ref().is_some_and(|r| {
            let (_, lab, code) = story::project_board(r, proj);
            !lab.is_empty() && !code.is_empty()
        })
    }

    fn file(&self, f: &Filing) -> Result<Said, String> {
        let Some(reg) = &self.reg else {
            return Ok(Said::default());
        };
        storyops::file_with(self.c, &self.dir, reg, &Real, f)
    }

    fn set(&self, slug: &str, pairs: &[String]) -> bool {
        let mut cmd = self.entry(&["set", slug]);
        cmd.args(pairs).stdout(Stdio::null());
        crate::spawn(&mut cmd)
            .and_then(|mut ch| ch.wait())
            .is_ok_and(|s| s.success())
    }
}

/// The lines the verb prints, in order, each to stdout (false) or stderr (true).
#[derive(Debug, Default, PartialEq)]
struct Log(Vec<(bool, String)>);

impl Log {
    fn out(&mut self, l: String) {
        self.0.push((false, l));
    }
    fn err(&mut self, l: String) {
        self.0.push((true, l));
    }
}

#[derive(Debug, Default)]
struct Tally {
    n: usize,
    filed: usize,
    failed: usize,
    bare: usize,
    none: usize,
    nob: usize,
    intake: usize,
    stamped: usize,
}

/// Read the queue and the board and work every record.
fn backfill(s: &dyn Side, mode: Mode, in_session: bool) -> (Log, i32) {
    let mut log = Log::default();
    if !s.notes() {
        log.err("agent-queue: backfill-briefs: no notes on PATH".into());
        return (log, EX_NO);
    }
    let read = s
        .items()
        .and_then(|t| brief::read_items(&t))
        .and_then(|items| Some((items, s.board()?)));
    let Some((items, board)) = read else {
        // The doctor's line still, so a busy lock reads as a FAIL that says so, not as no check.
        if mode == Mode::Check {
            log.out("FAIL  briefs: could not read the queue or the board (a busy queue lock?), so not checked".into());
        } else {
            log.err("agent-queue: backfill-briefs: could not read the queue or the board, or match them".into());
        }
        return (log, EX_NO);
    };
    work(s, &brief::records(&items, &board), mode, in_session, log)
}

/// Work the records: write or list each row, file each row-less item's row, then the summary.
fn work(s: &dyn Side, recs: &[Record], mode: Mode, in_session: bool, mut log: Log) -> (Log, i32) {
    let mut t = Tally::default();
    for r in recs {
        match r.kind {
            "bare" => t.bare += 1,
            "none" => t.none += 1,
            "intake" => t.intake += 1,
            "row" if mode != Mode::Write => {
                // grep -c '' of a here-string: its lines plus the newline `<<<` adds.
                if mode == Mode::Dry {
                    let lines = r.brief.split('\n').count();
                    log.out(format!(
                        "{} <- {} {}: {lines} lines",
                        r.key, r.slug, r.stamp
                    ));
                }
                t.n += 1;
            }
            "row" => match s.edit(&r.prof, &r.proj, &r.text, &r.brief) {
                Ok(()) => t.n += 1,
                Err(e) => {
                    t.failed += 1;
                    log.err(format!("agent-queue: {} not written: {e}", r.key));
                }
            },
            "new" => {
                if let Err(e) = new_row(s, r, mode, in_session, &mut t, &mut log) {
                    log.err(format!("agent-queue: {e}"));
                    return (log, EX_NO);
                }
            }
            _ => {}
        }
    }
    let rc = summary(mode, &t, &mut log);
    (log, rc)
}

/// An open item with no row: file its story row with its brief and link it.
fn new_row(
    s: &dyn Side,
    r: &Record,
    mode: Mode,
    in_session: bool,
    t: &mut Tally,
    log: &mut Log,
) -> Result<(), String> {
    let Some(file) = s.find(&r.slug)? else {
        return Ok(());
    };
    if !s.has_board(&r.proj) {
        t.nob += 1;
        return Ok(());
    }
    if mode != Mode::Write {
        if mode == Mode::Dry {
            log.out(format!(
                "{}: no row; would file one on the {} board with its brief",
                r.slug, r.proj
            ));
        }
        t.filed += 1;
        return Ok(());
    }
    let title = store::header(&file, "title")
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| r.brief.split('\n').next().unwrap_or_default().to_string());
    // file_story writes the brief with the row, less a first line that is the title.
    let said = s.file(&Filing {
        project: &r.proj,
        title: &title,
        priority: &r.prio,
        body: &r.brief,
        item: &r.slug,
        owed: true,
        in_session,
        ..Filing::default()
    })?;
    link(s, &r.slug, said, t, log);
    Ok(())
}

/// Link the row file_story filed (its first line: board, profile, row) to the item, or stamp
/// intake: when the row went to the outbox.
fn link(s: &dyn Side, slug: &str, said: Said, t: &mut Tally, log: &mut Log) {
    for e in said.err {
        log.err(e);
    }
    let first = said.out.first().map(String::as_str).unwrap_or_default();
    let mut f = first.splitn(3, '\t');
    let (board, prof, srow) = (
        f.next().unwrap_or_default(),
        f.next().unwrap_or_default(),
        f.next().unwrap_or_default(),
    );
    if srow.is_empty() {
        // A row that went to the outbox (`intake`) is intake's to decide, as for an add, so the
        // item records intake:; else the filing failed.
        if board != "intake" {
            t.failed += 1;
            log.err(format!("agent-queue: {slug}: no story row filed"));
        } else if s.set(slug, &[format!("intake={}", clock::utc_z(clock::now()))]) {
            t.stamped += 1;
        } else {
            t.failed += 1;
            log.err(format!("agent-queue: {slug}: its row went to the outbox but intake: was not set; agent-queue set {slug} intake=<now>"));
        }
        return;
    }
    let row = format!("{board}:{srow}");
    let pairs = [
        format!("row={row}"),
        "lane=agent".into(),
        format!("profile={prof}"),
    ];
    if s.set(slug, &pairs) {
        t.filed += 1;
    } else {
        t.failed += 1;
        log.err(format!("agent-queue: {slug}: row {row} filed but not linked; link it with agent-queue set {slug} row={row}"));
    }
}

/// The closing line and the exit.
fn summary(mode: Mode, t: &Tally, log: &mut Log) -> i32 {
    if mode == Mode::Check {
        if t.n + t.filed == 0 {
            let owed = match t.intake {
                0 => String::new(),
                k => format!("; {k} open items have no row that intake owes them (intake:)"),
            };
            log.out(format!(
                "PASS  briefs: every agent row holds the brief its item has{owed}"
            ));
            return 0;
        }
        log.out(format!(
            "FAIL  briefs: {} rows lack the brief their item has, {} open items have no row (agent-queue backfill-briefs writes them)",
            t.n, t.filed
        ));
        return EX_NO;
    }
    let head = if mode == Mode::Dry {
        format!(
            "would fill {} rows with a brief and file {} rows for items with none;",
            t.n, t.filed
        )
    } else {
        format!(
            "filled {} rows with a brief, filed {} rows for items with none; {} not written (why is above);",
            t.n, t.filed, t.failed
        )
    };
    let sent = match t.stamped {
        0 => String::new(),
        k => format!(", {k} more sent to intake now"),
    };
    log.out(format!(
        "{head} {} linked only to items that repeat the row; {} never worked by an item; {} row-less items on a project with no board; {} whose row intake decides (intake:){sent}",
        t.bare, t.none, t.nob, t.intake
    ));
    if t.failed == 0 {
        0
    } else {
        EX_NO
    }
}

fn verb(c: &Call) -> Result<i32, String> {
    let mode = match c.words.first().map(String::as_str) {
        None | Some("") => Mode::Write,
        Some("--dry-run") => Mode::Dry,
        Some("--check") => Mode::Check,
        Some(_) => {
            eprintln!("{USAGE}");
            return Ok(EX_NO);
        }
    };
    let live = Live {
        c,
        dir: c.need("--dir")?.into(),
        entry: c.need("--entry")?,
        reg: Registry::from_path(Path::new(v(c, "--map"))),
    };
    let (log, rc) = backfill(&live, mode, !v(c, "--in-session").is_empty());
    for (err, l) in log.0 {
        if err {
            eprintln!("{l}");
        } else {
            println!("{l}");
        }
    }
    Ok(rc)
}

pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if c.op != "backfill-briefs" {
        return None;
    }
    Some(c.only(&OWN).and_then(|()| verb(c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A fake side: what each call answers, and the writes it was asked for.
    #[derive(Default)]
    struct Fake {
        no_items: bool,
        edit_err: Option<String>,
        twin: bool,
        no_board: bool,
        filed: Vec<String>,
        set_fails: bool,
        calls: RefCell<Vec<String>>,
    }

    impl Side for Fake {
        fn notes(&self) -> bool {
            true
        }
        fn items(&self) -> Option<String> {
            (!self.no_items).then(|| r#"{"slug":"a","state":"done"}"#.into())
        }
        fn board(&self) -> Option<Value> {
            crate::json::parse(r#"{"rows":[]}"#)
        }
        fn edit(&self, prof: &str, proj: &str, text: &str, brief: &str) -> Result<(), String> {
            self.calls
                .borrow_mut()
                .push(format!("edit {prof} {proj} {text}: {brief}"));
            self.edit_err.clone().map_or(Ok(()), Err)
        }
        fn find(&self, slug: &str) -> Result<Option<PathBuf>, String> {
            if self.twin {
                return Err(format!("{slug} is one item in 2 active files"));
            }
            Ok(Some(PathBuf::from("/no/such/item.md")))
        }
        fn has_board(&self, _: &str) -> bool {
            !self.no_board
        }
        fn file(&self, f: &Filing) -> Result<Said, String> {
            self.calls.borrow_mut().push(format!(
                "file {} {} {} owed={} {}: {}",
                f.project, f.item, f.priority, f.owed, f.title, f.body
            ));
            Ok(Said {
                out: self.filed.clone(),
                err: vec!["agent-queue: a warning".into()],
            })
        }
        fn set(&self, slug: &str, pairs: &[String]) -> bool {
            let pairs: Vec<&str> = pairs
                .iter()
                .map(|p| {
                    if p.starts_with("intake=") {
                        "intake=<now>"
                    } else {
                        p
                    }
                })
                .collect();
            self.calls
                .borrow_mut()
                .push(format!("set {slug} {}", pairs.join(" ")));
            !self.set_fails
        }
    }

    fn row() -> Record {
        Record {
            kind: "row",
            key: "ar:ar-1".into(),
            prof: "home".into(),
            proj: "ar".into(),
            text: "fix it".into(),
            slug: "s1".into(),
            stamp: "(queued, queued 2026-11-10)".into(),
            brief: "from item s1\nthe brief".into(),
            ..Record::default()
        }
    }

    fn new() -> Record {
        Record {
            kind: "new",
            key: "s2".into(),
            proj: "game".into(),
            slug: "s2".into(),
            brief: "First line\nmore".into(),
            prio: "low".into(),
            ..Record::default()
        }
    }

    fn kind(k: &'static str) -> Record {
        Record {
            kind: k,
            ..Record::default()
        }
    }

    fn lines(log: &Log) -> Vec<String> {
        log.0
            .iter()
            .map(|(e, l)| format!("{}{l}", if *e { "2> " } else { "" }))
            .collect()
    }

    fn go(s: &Fake, recs: &[Record], mode: Mode) -> (Vec<String>, i32) {
        let (log, rc) = work(s, recs, mode, false, Log::default());
        (lines(&log), rc)
    }

    const TAIL: &str = "0 linked only to items that repeat the row; 0 never worked by an item; 0 row-less items on a project with no board; 0 whose row intake decides (intake:)";

    #[test]
    fn a_dry_run_lists_each_row_and_item_and_writes_nothing() {
        let s = Fake::default();
        let (out, rc) = go(&s, &[row(), new()], Mode::Dry);
        assert_eq!(rc, 0);
        assert_eq!(
            out,
            [
                "ar:ar-1 <- s1 (queued, queued 2026-11-10): 2 lines".to_string(),
                "s2: no row; would file one on the game board with its brief".into(),
                format!(
                    "would fill 1 rows with a brief and file 1 rows for items with none; {TAIL}"
                ),
            ]
        );
        assert!(s.calls.borrow().is_empty());
        // grep -c '' <<<"" is 1: the here-string's own newline.
        let empty = Record {
            brief: String::new(),
            ..row()
        };
        assert!(go(&s, &[empty], Mode::Dry).0[0].ends_with(": 1 lines"));
    }

    #[test]
    fn check_prints_only_the_doctor_line() {
        let s = Fake::default();
        assert_eq!(
            go(&s, &[row(), new(), kind("bare")], Mode::Check),
            (
                vec!["FAIL  briefs: 1 rows lack the brief their item has, 1 open items have no row (agent-queue backfill-briefs writes them)".to_string()],
                1
            )
        );
        assert_eq!(
            go(&s, &[kind("bare"), kind("intake"), kind("intake")], Mode::Check),
            (
                vec!["PASS  briefs: every agent row holds the brief its item has; 2 open items have no row that intake owes them (intake:)".to_string()],
                0
            )
        );
        assert_eq!(
            go(&s, &[], Mode::Check).0,
            ["PASS  briefs: every agent row holds the brief its item has"]
        );
    }

    #[test]
    fn a_row_not_written_says_why_before_the_summary_and_fails() {
        let s = Fake {
            edit_err: Some("no such row".into()),
            ..Fake::default()
        };
        let (out, rc) = go(&s, &[row(), kind("none")], Mode::Write);
        assert_eq!(rc, 1);
        assert_eq!(
            out,
            [
                "2> agent-queue: ar:ar-1 not written: no such row".to_string(),
                "filled 0 rows with a brief, filed 0 rows for items with none; 1 not written (why is above); 0 linked only to items that repeat the row; 1 never worked by an item; 0 row-less items on a project with no board; 0 whose row intake decides (intake:)".into(),
            ]
        );
        assert_eq!(
            *s.calls.borrow(),
            ["edit home ar fix it: from item s1\nthe brief"]
        );
    }

    #[test]
    fn a_filed_row_is_linked_and_one_sent_to_intake_records_intake() {
        let s = Fake {
            filed: vec!["ar\thome\tar-9".into(), "ignored".into()],
            ..Fake::default()
        };
        let (out, rc) = go(&s, &[new()], Mode::Write);
        assert_eq!(rc, 0);
        assert_eq!(out[0], "2> agent-queue: a warning");
        assert!(out[1].starts_with(
            "filled 0 rows with a brief, filed 1 rows for items with none; 0 not written"
        ));
        // No title header: the brief's first line is the title.
        assert_eq!(
            *s.calls.borrow(),
            [
                "file game s2 low owed=true First line: First line\nmore",
                "set s2 row=ar:ar-9 lane=agent profile=home"
            ]
        );

        let s = Fake {
            filed: vec!["intake".into()],
            ..Fake::default()
        };
        let (out, rc) = go(&s, &[new()], Mode::Write);
        assert_eq!(rc, 0);
        assert!(out[1].ends_with("(intake:), 1 more sent to intake now"));
        assert_eq!(s.calls.borrow()[1], "set s2 intake=<now>");
    }

    #[test]
    fn a_filing_or_link_that_fails_is_counted_and_says_how_to_finish_it() {
        let cases: [(&[&str], bool, &str); 3] = [
            (&[], false, "agent-queue: s2: no story row filed"),
            (&["intake"], true, "agent-queue: s2: its row went to the outbox but intake: was not set; agent-queue set s2 intake=<now>"),
            (&["ar\thome\tar-9"], true, "agent-queue: s2: row ar:ar-9 filed but not linked; link it with agent-queue set s2 row=ar:ar-9"),
        ];
        for (filed, set_fails, want) in cases {
            let s = Fake {
                filed: filed.iter().map(|l| l.to_string()).collect(),
                set_fails,
                ..Fake::default()
            };
            let (out, rc) = go(&s, &[new()], Mode::Write);
            assert_eq!(rc, 1, "{want}");
            assert_eq!(out[1], format!("2> {want}"));
            assert!(out[2].contains("; 1 not written (why is above);"), "{want}");
        }
    }

    #[test]
    fn an_item_on_a_project_with_no_board_is_counted_and_a_twin_stops_the_verb() {
        let s = Fake {
            no_board: true,
            ..Fake::default()
        };
        let (out, _) = go(&s, &[new()], Mode::Write);
        assert!(out[0].contains("; 1 row-less items on a project with no board;"));
        assert!(s.calls.borrow().is_empty());

        let s = Fake {
            twin: true,
            ..Fake::default()
        };
        let (out, rc) = go(&s, &[row(), new(), row()], Mode::Dry);
        assert_eq!(rc, 1);
        assert_eq!(out.len(), 2, "no summary after a stop: {out:?}");
        assert_eq!(out[1], "2> agent-queue: s2 is one item in 2 active files");
    }

    #[test]
    fn an_unread_queue_fails_and_check_says_so_on_stdout() {
        let s = Fake {
            no_items: true,
            ..Fake::default()
        };
        let (log, rc) = backfill(&s, Mode::Check, false);
        assert_eq!(rc, 1);
        assert_eq!(
            lines(&log),
            ["FAIL  briefs: could not read the queue or the board (a busy queue lock?), so not checked"]
        );
        let (log, _) = backfill(&s, Mode::Write, false);
        assert_eq!(
            lines(&log),
            ["2> agent-queue: backfill-briefs: could not read the queue or the board, or match them"]
        );
        let s = Fake::default();
        let (log, rc) = backfill(&s, Mode::Dry, false);
        assert_eq!(rc, 0);
        assert!(lines(&log)[0].starts_with("would fill 0 rows"));
    }

    #[test]
    fn a_word_but_a_mode_is_a_usage_error_that_exits_1() {
        let args = |w: &str| -> Vec<String> {
            [
                "backfill-briefs",
                "--dir",
                "/nonexistent",
                "--entry",
                "/bin/false",
                "--",
                w,
            ]
            .iter()
            .map(|a| a.to_string())
            .collect()
        };
        assert_eq!(super::super::cli::run(&args("--bogus")), 1);
    }
}
