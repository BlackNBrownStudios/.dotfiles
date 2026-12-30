//! The store ops of a plan file's own lines (plans.rs: its epic and rows),
//! what bash callers call (add --plan reads phase titles and taken rows from plans.rs in
//! process).
//! The checklist reads: plan-phases, plan-superseded, plan-pointer, plan-open,
//! plan-phase-list and plan-headings (NUL-separated paths in, `<path>\t<heading>` out).
//!
//! Exit: 0 done (the answer on stdout); 1 a refusal (a plan-epic-propose that filed nothing: its sentence on stdout
//! either way; a plan-row-follow that could not write a plan; plan-superseded's no); 64 a bad call.

use super::addops::stdin_text;
use super::cli::EX_NO;
use super::story::{Extra, Notes};
use crate::call::{emit, Call};
use crate::json::{self, Value};
use crate::plans;
use agent_core::files::{flock_within, Mode};

pub(crate) const OPS: [(&str, &[&str]); 16] = [
    ("plan-epic", &[]),
    ("plan-epic-new", &[]),
    ("plan-epic-verdicts", &["--board", "--log"]),
    ("plan-row-follow", &["--epics", "--ours", "--theirs"]),
    ("plan-epic-propose", &["--board", "--title"]),
    ("plan-rows", &[]),
    ("epic-plans", &["--dirs"]),
    ("plan-phases", &[]),
    ("plan-superseded", &[]),
    ("plan-pointer", &[]),
    ("plan-open", &[]),
    ("plan-phase-list", &[]),
    ("plan-headings", &[]),
    ("plan-left", &[]),
    ("plan-epic-line", &["--key"]),
    ("plan-take-loose", &[]),
];

/// A file's text as `cat` gives it: nothing for one that cannot be read. Not plans::read, which takes
/// a regular file alone: a caller's `--board` may be a pipe or /dev/null.
fn cat(file: &str) -> String {
    std::fs::read(file).map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned())
}

/// plan_epic_verdicts: "file \t verdict" (plans::verdict) for each of `files` with an `epic: new`
/// line, those the board settles first. One read of the board's epics (`board`, a file a caller read
/// earlier, else `notes board --json --epics`) settles every plan whose epic is filed; the rest read
/// the record once: many plans trace the tags' shared prefix `#plan/`, whose events hold every one of
/// theirs (a trace per plan was 0.47 s each, ar-7871). `log` is that read a caller started earlier
/// (epic_plans, ar-9942); a file that is not there, a failed read or one jq could not parse is
/// `unknown` for every plan left.
pub(crate) fn verdicts(
    n: &dyn Notes,
    board: Option<&str>,
    log: Option<&str>,
    files: &[String],
) -> Vec<String> {
    let props: Vec<&String> = files
        .iter()
        .filter(|f| plans::read(f).is_some_and(|t| plans::epic_new(&t).is_some()))
        .collect();
    if props.is_empty() {
        return Vec::new();
    }
    let tags: Vec<String> = props.iter().map(|f| plans::epic_tag(f)).collect();
    let feed = match board {
        Some(b) => cat(b),
        None => {
            n.call("", &["board", "--json", "--epics"], &Extra::default())
                .1
        }
    };
    let filed = plans::board_epics(&feed, &tags);
    let (mut out, mut rest) = (Vec::new(), Vec::new());
    for (f, t) in props.iter().zip(&tags) {
        match filed.get(t) {
            Some(id) => out.push(format!("{f}\tepic {id}")),
            None => rest.push((*f, t.as_str())),
        }
    }
    if rest.is_empty() {
        return out;
    }
    let trace = if rest.len() == 1 { rest[0].1 } else { "#plan/" };
    let record = match log {
        Some(l) => plans::read(l),
        None => match n.call("", &["log", "--trace", trace, "--json"], &Extra::default()) {
            (0, o) => Some(o),
            _ => None,
        },
    };
    let events: Option<Vec<Value>> =
        record.and_then(|r| json::stream(&r).map(|v| v.ok().map(|(v, _)| v)).collect());
    let said: Option<Vec<String>> =
        events.and_then(|es| rest.iter().map(|(_, t)| plans::verdict(&es, t)).collect());
    match said {
        Some(vs) => out.extend(rest.iter().zip(vs).map(|((f, _), v)| format!("{f}\t{v}"))),
        None => out.extend(rest.iter().map(|(f, _)| format!("{f}\tunknown"))),
    }
    out
}

/// plan_epic: the `<code>-<N>` of the plan's `epic:` line, else the epic its `epic: new` proposal
/// was filed as or joined to; nothing while it waits, once dropped, or for no plan.
pub(crate) fn epic(n: &dyn Notes, file: &str) -> Option<String> {
    if let Some(id) = plans::read(file).and_then(|t| plans::epic_id(&t)) {
        return Some(id);
    }
    let v = verdicts(n, None, None, &[file.to_string()]);
    let said = v.first()?.split_once('\t')?.1;
    said.strip_prefix("epic ").map(String::from)
}

/// The plan's `epic: new` line reads `epic: <id>` (plans::settle_text); false for an
/// id that is not one, or a plan `rewrite` could not write.
pub(crate) fn settle(file: &str, id: &str) -> bool {
    plans::is_epic_id(id) && rewrite(file, false, |t| Some(plans::settle_text(t, id))).is_ok()
}

/// The wait for a plan file's lock, the one plan_phase_append takes.
const LOCK_S: u64 = 10; // mechanism: as long as plan_phase_append's flock -w

/// `plan` rewritten under its lock to what `edit` makes of its text, none for no change; whether it
/// changed. A file that is not UTF-8 is an error: a lossy read would write U+FFFD over its bytes.
pub(super) fn rewrite(
    plan: &str,
    keep_time: bool,
    edit: impl FnOnce(&str) -> Option<String>,
) -> std::io::Result<bool> {
    rewrite_bytes(plan, keep_time, |b| {
        // The kind read_to_string gives: planfollow.rs reads it as a fault that lasts, not one to retry.
        let bad = |e| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
        let new = edit(std::str::from_utf8(b).map_err(bad)?);
        Ok((new.is_some(), new.map(String::into_bytes)))
    })
}

/// `rewrite` over the file's bytes, answering what `edit` says beside the new text. The one write of
/// a plan here, so no writer loses another's line. `keep_time` leaves its modified time as it was.
pub(super) fn rewrite_bytes<T>(
    plan: &str,
    keep_time: bool,
    edit: impl FnOnce(&[u8]) -> std::io::Result<(T, Option<Vec<u8>>)>,
) -> std::io::Result<T> {
    let Some(_held) = flock_within(std::fs::File::open(plan)?, Mode::Exclusive, LOCK_S)? else {
        return Err(std::io::Error::other("its lock is busy"));
    };
    let (out, new) = edit(&std::fs::read(plan)?)?;
    let Some(new) = new else { return Ok(out) };
    let was = std::fs::metadata(plan)?.modified()?;
    // Written in place: a renamed copy would leave the next writer's lock on the old inode.
    std::fs::write(plan, new)?;
    if keep_time {
        let f = std::fs::File::options().write(true).open(plan)?;
        f.set_modified(was)?;
    }
    Ok(out)
}

/// The id notes printed for a row it added: `<!-- id:<code>-<N> -->`.
fn filed_id(out: &str) -> Option<&str> {
    out.match_indices("<!-- id:").find_map(|(i, m)| {
        let r = &out[i + m.len()..];
        let end = r
            .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
            .unwrap_or(r.len());
        (plans::is_epic_id(&r[..end]) && r[end..].starts_with(" -->")).then(|| &r[..end])
    })
}

/// plan_epic_propose: files the plan's `epic: new` proposal `title` on `board` through notes' one
/// intake path (agent-queue plan-approved at an approval, plan-epic-answer when the human approves an ask) and
/// says in one sentence what happened: filed (the plan's line now reads `epic: <id>`) or sent to the
/// outbox (add --plan holds the phases until inbox-triage's verdict), both exit 0; else why it was not
/// filed, exit 1, so a caller never queues a plan whose epic is not there.
pub(crate) fn propose(n: &dyn Notes, plan: &str, board: &str, title: &str) -> (i32, String) {
    if board.is_empty() {
        return (EX_NO, format!("epic: new {title} was not proposed: this project has no board. Name an epic by id on the epic: line."));
    }
    let tag = plans::epic_tag(plan);
    let text = format!("{title} {tag}");
    let merged = Extra {
        merged: true,
        ..Extra::default()
    };
    let (rc, out) = n.call("", &["ptask", board, "add", "--", &text], &merged);
    match (rc, filed_id(&out)) {
        (0, None) => (EX_NO, format!("epic: new was filed on {board} but its id was not in the output, so the plan still says epic: new. Find it with notes log --trace '{tag}' and write epic: <id>. Output: {out}")),
        (0, Some(id)) if settle(plan, id) => (0, format!("epic: new filed as {id} on {board}, and the plan's line now reads epic: {id}.")),
        (0, Some(id)) => (EX_NO, format!("epic: new filed as {id} on {board}, but the plan could not be rewritten: write epic: {id} on its epic: line.")),
        (4, _) => (0, format!("epic: new went to the outbox for inbox-triage: agent-queue add --plan holds its phases until the verdict, which notes log --trace '{tag}' shows.")),
        (rc, _) => (EX_NO, format!("epic: new was not filed (notes exit {rc}). Fix the plan (name the twin on the epic: line), then run: notes ptask {board} add -- \"{text}\", and write its id on the epic: line. Output: {out}")),
    }
}

/// plan_rows_add: `id` on the plan's `rows:` line (plans::rows_add_text); false for a plan `rewrite`
/// could not write. A row already on it is left as is.
pub(crate) fn rows_add(file: &str, id: &str) -> bool {
    rewrite(file, false, |t| plans::rows_add_text(t, id)).is_ok()
}

/// Each line, then exit 0.
fn lines(out: impl IntoIterator<Item = String>) -> i32 {
    out.into_iter().for_each(emit);
    0
}

/// How many phases are not done yet (0 once all are, and for a superseded plan), or `-` with no
/// checklist: the one "all phases done" test.
fn left(counts: &[String; 3]) -> String {
    match (counts[0].parse::<usize>(), counts[1].parse::<usize>()) {
        (Ok(d), Ok(t)) => t.saturating_sub(d).to_string(),
        _ => "-".into(),
    }
}

/// The phase a loose row gets on the plan whose epic or items found it, numbered `n`.
fn loose_phase(row: &Value, n: u64) -> String {
    let (id, title) = (
        json::truthy_text(row.at("row")),
        json::truthy_text(row.at("title")),
    );
    format!("- [ ] P{n} close out {id}: {title} (takes {id}) (independent)")
}

/// plan-take-loose: one open phase per loose row on stdin (`{row, title}` JSON a line) after the last
/// line of the plan's `## Phases`, each numbered past the highest the checklist holds, all under the
/// plan's lock so a box ticked meanwhile is not written back open (ar-9122). Prints `P<n>\t<row>` per
/// phase; exit 1 for a plan with no `## Phases` or one it could not write.
fn take_loose(plan: &str, rows: &str) -> i32 {
    let rows: Vec<Value> = rows.lines().filter_map(json::parse).collect();
    let mut said = Vec::new();
    let wrote = rewrite(plan, false, |t| {
        let ls: Vec<&str> = t.lines().collect();
        let head = ls
            .iter()
            .position(|l| crate::ere::Ere::new("^## Phases([[:space:]]|$)").is_match(l))?;
        let end = ls[head + 1..]
            .iter()
            .position(|l| l.starts_with("## "))
            .map_or(ls.len(), |e| head + 1 + e);
        let at = (head + 1..end)
            .rev()
            .find(|i| !ls[*i].trim().is_empty())
            .unwrap_or(head);
        let top = plans::phase_list_text(t)
            .iter()
            .filter_map(|p| {
                let n = json::truthy_text(p.at("n"));
                n[..n.bytes().take_while(u8::is_ascii_digit).count()]
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .unwrap_or(0);
        let added: Vec<String> = rows
            .iter()
            .zip(top + 1..)
            .map(|(r, n)| {
                said.push(format!("P{n}\t{}", json::truthy_text(r.at("row"))));
                loose_phase(r, n)
            })
            .collect();
        let mut out: Vec<&str> = ls[..=at].to_vec();
        out.extend(added.iter().map(String::as_str));
        out.extend(&ls[at + 1..]);
        Some(out.join("\n") + "\n")
    });
    match wrote {
        Ok(true) => lines(said),
        Ok(false) => {
            emit(format!("{plan} has no ## Phases section to add a phase to"));
            EX_NO
        }
        Err(e) => {
            emit(format!("could not add the phases to {plan}: {e}"));
            EX_NO
        }
    }
}

/// plan-headings' answer: `<path>\t<heading>` for each NUL-separated path on stdin whose plan has a
/// heading, in order; a path that is not a file is left out.
fn headings(stdin: &[u8]) -> Vec<String> {
    stdin
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let path = String::from_utf8_lossy(p);
            let h = plans::heading(&plans::read(&path)?)?;
            Some(format!("{path}\t{h}"))
        })
        .collect()
}

/// The checklist reads (module header).
fn checklist(c: &Call) -> Result<i32, String> {
    let w = |i: usize, what: &str| c.word(i, what);
    let home = || crate::env_set("HOME").unwrap_or_default();
    Ok(match c.op.as_str() {
        "plan-phases" => lines([plans::counts(w(0, "a plan file")?).join("\t")]),
        "plan-left" => lines([left(&plans::counts(w(0, "a plan file")?))]),
        "plan-superseded" => i32::from(!plans::superseded(w(0, "a plan file")?)),
        "plan-pointer" => lines(
            plans::pointer(w(0, "a plan file")?, &home()).map(|(plan, n)| format!("{plan}\t{n}")),
        ),
        "plan-open" => i32::from(!plans::open(w(0, "a plan file")?, &home())),
        "plan-phase-list" => lines([Value::Arr(plans::phase_list(w(0, "a plan file")?)).to_json()]),
        "plan-headings" => lines(headings(&c.stdin_bytes()?)),
        _ => unreachable!("run routes only the checklist ops here"),
    })
}

pub(crate) fn run(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let w = |i: usize, what: &str| c.word(i, what);
    Ok(match c.op.as_str() {
        "plan-epic" => lines(epic(n, w(0, "a plan file")?)),
        "plan-epic-new" => lines(match c.words.first() {
            Some(f) => plans::read(f).and_then(|t| plans::epic_new(&t)),
            None => plans::epic_new(&stdin_text(&c.op)?),
        }),
        "plan-epic-verdicts" => lines(verdicts(n, c.flag("--board"), c.flag("--log"), &c.words)),
        "plan-row-follow" => super::planfollow::run(c)?,
        "plan-epic-propose" => {
            let (rc, said) = propose(
                n,
                w(0, "a plan file")?,
                c.flag("--board").unwrap_or(""),
                c.need("--title")?,
            );
            emit(said);
            rc
        }
        "plan-rows" => {
            lines(plans::read(w(0, "a plan file")?).map_or(Vec::new(), |t| plans::rows(&t)))
        }
        "plan-phases" | "plan-superseded" | "plan-pointer" | "plan-open" | "plan-phase-list"
        | "plan-headings" | "plan-left" => checklist(c)?,
        "plan-epic-line" => {
            let key = c.flag("--key").unwrap_or("epic");
            lines(plans::read(w(0, "a plan file")?).and_then(|t| plans::key_id(&t, key)))
        }
        "plan-take-loose" => take_loose(w(0, "a plan file")?, &stdin_text(&c.op)?),
        "epic-plans" => lines(
            super::epicplans::read(n, c.need("--dirs")?)
                .iter()
                .map(Value::to_json),
        ),
        _ => unreachable!("OPS lists only the ops above"),
    })
}

#[cfg(test)]
mod tests {
    use super::super::storytest::Fake;
    use super::*;
    use crate::test_util::{write, Scratch};

    const TRACE: &str = r#"{"action":"dup","id":"gm-5","text":"epic(ui): thing a #plan/a"}
{"action":"added","lane":"agent","id":"gm-6","text":"epic(ui): thing b #plan/b"}
{"action":"dropped","text":"epic(ui): thing b #plan/b","why":"not one"}
{"action":"filed","text":"epic(ui): thing c #plan/c"}
{"action":"dup","id":"gm-7","text":"epic(ui): thing #plan/cc"}
"#;

    /// Plans a to d propose an epic, e names one; their paths.
    fn plans(s: &Scratch) -> Vec<String> {
        let mut v = Vec::new();
        for n in ["a", "b", "c", "d"] {
            let p = s.0.join(format!("{n}.md"));
            write(&p, &format!("# {n}\n\nepic: new epic(ui): thing {n}\n"));
            v.push(p.to_string_lossy().into_owned());
        }
        let e = s.0.join("e.md");
        write(&e, "# e\n\nepic: gm-1\n");
        v.push(e.to_string_lossy().into_owned());
        v
    }

    fn said(v: &[String], dir: &Scratch) -> String {
        let d = format!("{}/", dir.0.display());
        v.join("\n").replace(&d, "")
    }

    #[test]
    fn verdicts_read_the_record_once_for_many_plans_and_each_alone_alike() {
        let s = Scratch::new("planfile-verdicts");
        let ps = plans(&s);
        let n = Fake::new(&[("board --json --epics", 0, ""), ("log --trace", 0, TRACE)]);
        let all = verdicts(&n, None, None, &ps);
        assert_eq!(
            said(&all, &s),
            "a.md\tepic gm-5\nb.md\tdropped not one\nc.md\tpending\nd.md\tnone"
        );
        // one read of the board's epics and one trace of the shared prefix for the batch (ar-9144)
        assert_eq!(
            n.calls.borrow().as_slice(),
            ["|board --json --epics", "|log --trace #plan/ --json"]
        );
        // each plan alone reads the board and traces its own tag; e has no proposal and reads nothing
        n.calls.borrow_mut().clear();
        let alone: Vec<String> = ps
            .iter()
            .flat_map(|p| verdicts(&n, None, None, std::slice::from_ref(p)))
            .collect();
        assert_eq!(alone, all);
        assert_eq!(n.count("board --json --epics"), 4);
        for t in ["a", "b", "c", "d"] {
            assert!(n.saw(&format!("|log --trace #plan/{t} --json")), "{t}");
        }
        // plan_epic: the epic: line first, a filed proposal's epic next, nothing while it waits
        assert_eq!(epic(&n, &ps[4]).as_deref(), Some("gm-1"));
        assert_eq!(epic(&n, &ps[0]).as_deref(), Some("gm-5"));
        assert_eq!(epic(&n, &ps[1]), None);
        assert_eq!(epic(&n, "/no/such/plan.md"), None);
    }

    #[test]
    fn a_record_the_caller_read_is_the_log_and_a_missing_one_is_unknown() {
        let s = Scratch::new("planfile-log");
        let ps = plans(&s);
        let trace = s.0.join("trace");
        write(&trace, TRACE);
        let n = Fake::new(&[]);
        let t = trace.to_string_lossy();
        let v = verdicts(&n, Some("/dev/null"), Some(&t), &ps[..4]);
        assert_eq!(
            said(&v, &s),
            "a.md\tepic gm-5\nb.md\tdropped not one\nc.md\tpending\nd.md\tnone"
        );
        let none = s.0.join("none").to_string_lossy().into_owned();
        let v = verdicts(&n, Some("/dev/null"), Some(&none), &ps[..1]);
        assert_eq!(said(&v, &s), "a.md\tunknown");
        assert!(n.calls.borrow().is_empty(), "{:?}", n.calls.borrow());
    }

    #[test]
    fn an_epic_the_board_names_on_a_was_line_settles_its_plan_with_no_log_read() {
        let s = Scratch::new("planfile-board");
        let ps = plans(&s);
        // the board is synced, the log is the triaging machine's alone (ar-8334); a row that is no
        // epic names nothing
        let board = r#"{"rows": [{"id": "gm-8", "type": "epic", "state": "open", "text": "epic(ui): thing", "details": ["was: epic(ui): thing c #plan/c"]},
            {"id": "gm-7", "type": "epic", "state": "open", "text": null},
            {"id": "gm-9", "type": "fix", "state": "open", "text": "fix(ui): x", "details": ["was: epic(ui): thing d #plan/d"]}], "done": []}"#;
        let n = Fake::new(&[
            ("board --json --epics", 0, board),
            ("log --trace", 0, TRACE),
        ]);
        let v = verdicts(&n, None, None, &ps[2..4]);
        assert_eq!(said(&v, &s), "c.md\tepic gm-8\nd.md\tnone");
        let v = verdicts(&n, None, None, &ps[2..3]);
        assert_eq!(said(&v, &s), "c.md\tepic gm-8");
        assert_eq!(
            n.calls.borrow().as_slice(),
            [
                "|board --json --epics",
                "|log --trace #plan/d --json",
                "|board --json --epics"
            ]
        );
    }

    #[test]
    fn a_record_that_cannot_be_read_is_unknown_and_an_empty_one_none() {
        let s = Scratch::new("planfile-unread");
        let ps = plans(&s);
        let failing = Fake::new(&[("log --trace", 2, "notes: index locked")]);
        let v = verdicts(&failing, None, None, &ps[..2]);
        assert_eq!(said(&v, &s), "a.md\tunknown\nb.md\tunknown");
        let garbled = Fake::new(&[("log --trace", 0, "{\"action\": ")]);
        let v = verdicts(&garbled, None, None, &ps[..2]);
        assert_eq!(said(&v, &s), "a.md\tunknown\nb.md\tunknown");
        // --json with no event is an empty stream and exit 0 (ingest.rs trace())
        let empty = Fake::new(&[]);
        let v = verdicts(&empty, None, None, &ps[..2]);
        assert_eq!(said(&v, &s), "a.md\tnone\nb.md\tnone");
    }

    #[test]
    fn propose_files_the_epic_and_settles_the_plan_or_says_why_not() {
        let s = Scratch::new("planfile-propose");
        let ps = plans(&s);
        let filed = Fake::new(&[("ptask", 0, "added row\n<!-- id:gm-12 -->")]);
        let (rc, out) = propose(&filed, &ps[0], "ar", "epic(ui): thing a");
        assert_eq!(rc, 0, "{out}");
        assert!(out.starts_with("epic: new filed as gm-12 on ar"), "{out}");
        assert!(filed.saw("|ptask ar add -- epic(ui): thing a #plan/a"));
        let text = plans::read(&ps[0]).unwrap();
        assert_eq!(text, "# a\n\nepic: gm-12\n");
        let outbox = Fake::new(&[("ptask", 4, "")]);
        let (rc, out) = propose(&outbox, &ps[1], "ar", "t");
        assert!(rc == 0 && out.contains("went to the outbox"), "{out}");
        let no_id = Fake::new(&[("ptask", 0, "added <!-- id:Gm-1 -->")]);
        let (rc, out) = propose(&no_id, &ps[1], "ar", "t");
        assert!(
            rc == EX_NO && out.contains("its id was not in the output"),
            "{out}"
        );
        let refused = Fake::new(&[("ptask", 3, "a twin of ar-4")]);
        let (rc, out) = propose(&refused, &ps[1], "ar", "t");
        assert!(
            rc == EX_NO && out.contains("(notes exit 3)") && out.ends_with("a twin of ar-4"),
            "{out}"
        );
        let (rc, out) = propose(&refused, &ps[1], "", "t");
        assert!(
            rc == EX_NO && out.contains("this project has no board"),
            "{out}"
        );
        // an id the plan cannot take, or no plan, settles nothing
        assert!(!settle(&ps[1], "Gm-1"));
        assert!(!settle("/no/such/plan.md", "gm-1"));
        assert_eq!(
            filed_id("x <!-- id:ab-1-2 --> <!-- id:cd-3 -->"),
            Some("cd-3")
        );
    }

    #[test]
    fn rows_add_writes_the_line_in_place_and_refuses_no_plan() {
        let s = Scratch::new("planfile-rows");
        let p = s.0.join("p.md");
        write(&p, "# p\nepic: ar-1\n");
        let f = p.to_string_lossy();
        assert!(rows_add(&f, "ar-7"));
        assert!(rows_add(&f, "ar-7"));
        assert_eq!(plans::read(&f).unwrap(), "# p\nepic: ar-1\nrows: ar-7\n");
        assert!(!rows_add("/no/such/plan.md", "ar-7"));
        // a plan that is not UTF-8 is refused whole, never rewritten lossy
        let bad = s.0.join("bad.md");
        std::fs::write(&bad, b"# p\nepic: new epic(x): caf\xe9\n").unwrap();
        let b = bad.to_string_lossy();
        assert!(!rows_add(&b, "ar-7") && !settle(&b, "ar-8"));
        assert_eq!(
            std::fs::read(&bad).unwrap(),
            b"# p\nepic: new epic(x): caf\xe9\n"
        );
    }

    #[test]
    fn a_plan_write_waits_for_another_writers_lock_and_keeps_its_line() {
        use super::super::planfollow::{follow, Rows};
        use std::sync::mpsc::{channel, RecvTimeoutError};
        type Write = fn(&str) -> bool;
        let writes: [(Write, &str); 3] = [
            (|f| settle(f, "ar-9"), "epic: ar-9\n"),
            (|f| rows_add(f, "ar-7"), "rows: ar-7\n"),
            (
                |f| {
                    let rows = Rows {
                        epics: "",
                        ours: "port one",
                        theirs: "two",
                    };
                    follow("ar-1", "ar-2", &rows, &[f.to_string()]).0 == 0
                },
                "<!-- row:ar-2 -->",
            ),
        ];
        let s = Scratch::new("planfile-lock");
        for (i, (edit, want)) in writes.into_iter().enumerate() {
            let p = s.0.join(format!("p{i}.md"));
            let text =
                "# p\nepic: new epic(x): y\n\n## Phases\n- [ ] P1 port one <!-- row:ar-1 -->\n";
            write(&p, text);
            let held = std::fs::File::open(&p).unwrap();
            held.lock().unwrap();
            let (tx, rx) = channel();
            let f = p.to_string_lossy().into_owned();
            std::thread::spawn(move || tx.send(edit(&f)));
            // A write that takes no lock answers here; one that takes it cannot, however slow the host.
            let early = rx.recv_timeout(std::time::Duration::from_millis(200));
            assert_eq!(early, Err(RecvTimeoutError::Timeout), "write {i}");
            write(&p, &format!("{text}- [x] P2 two (#5)\n"));
            drop(held);
            assert!(rx.recv().unwrap(), "write {i}");
            let new = std::fs::read_to_string(&p).unwrap();
            assert!(
                new.contains(want) && new.contains("- [x] P2 two (#5)"),
                "{new}"
            );
        }
    }

    #[test]
    fn the_plan_reads_answer_as_the_bash_readers_did() {
        let s = Scratch::new("planfile-reads");
        let p = s.0.join("p.md");
        write(&p, "# Plan one\n## Phases\n- [x] a\n- [ ] b\n");
        let f = p.to_string_lossy();
        let canon = s.0.join("canon.md");
        write(&canon, "# C\n## Phases\n- [ ] x\n");
        let stub = s.0.join("stub.md");
        write(&stub, &format!("Phase 02 of {}.\n", canon.display()));
        let input = format!("{f}\0{}\0/no/such.md\0", stub.display());
        assert_eq!(headings(input.as_bytes()), [format!("{f}\tPlan one")]);
        assert_eq!(plans::counts(&f).join("\t"), "1\t2\tb");
        assert_eq!(
            plans::pointer(&stub.to_string_lossy(), "/h").map(|(_, n)| n),
            Some(2)
        );
    }
}
