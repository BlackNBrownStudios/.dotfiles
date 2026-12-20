//! Ops that each replace one fleet-dispatch bash function whole, its body now one call to the op
//! (bash-callgraph's band 0 of settle, status, adopt, reconcile, fill, queue and pass, plan P127).
//! The logic lives in its domain module; an arm here reads the flags and stdin and prints.

use super::Call;
use crate::clock;
use crate::dispatch::held::{self, Held};
use crate::dispatch::verdicts::{self, Row};
use crate::dispatch::{ledgers, pass_log, starve};
use std::io::Write;
use std::path::Path;

/// The ops; None for an op that is not one, else the exit code.
pub(super) fn op(c: &Call) -> Option<Result<i32, String>> {
    let run = match c.op.as_str() {
        "held-why" => held_why,
        "steps-cut" => steps_cut,
        "slowest" => slowest,
        "row-tries" => row_tries,
        "queue-twins" => queue_twins,
        "starve-record" => starve_record,
        "starve-fresh" => starve_fresh,
        "unowned-last" => unowned_last,
        "parked-by" => parked_by,
        "shorts-keep" => shorts_keep,
        _ => return None,
    };
    Some(run(c))
}

/// Refuses a flag outside `known`, and any word past `words`.
fn takes(c: &Call, known: &[&str], words: usize) -> Result<(), String> {
    c.refuse_unless(|k| known.contains(&k))?;
    match c.words.get(words) {
        Some(w) => Err(format!("{}: no word {w}", c.op)),
        None => Ok(()),
    }
}

fn need<'a>(c: &'a Call, flag: &str) -> Result<&'a str, String> {
    c.flag(flag).ok_or_else(|| format!("{} needs {flag}", c.op))
}

fn whole(c: &Call, flag: &str) -> Result<i64, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a whole number", c.op))
}

/// A file's text; None when it is missing (each caller's answer for no log yet).
fn file_text(c: &Call, flag: &str) -> Result<Option<String>, String> {
    let path = need(c, flag)?;
    match std::fs::read(path) {
        Ok(b) => Ok(Some(String::from_utf8_lossy(&b).into_owned())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {path}: {e}", c.op)),
    }
}

fn print(text: &str) -> Result<i32, String> {
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(format!("stdout: {e}")),
        _ => Ok(0),
    }
}

/// `text` through a temp file beside `path` and a rename, so a reader never sees half of it.
fn replace(path: &str, text: &str) -> std::io::Result<()> {
    let tmp = format!("{path}.{}", std::process::id());
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// held-why --full 0|1 --chit N --mhit N --head <list> --waits <line>, the cause lines on stdin:
/// a held pass's PICK_WHY (queue.sh pick_items).
fn held_why(c: &Call) -> Result<i32, String> {
    takes(c, &["--full", "--chit", "--mhit", "--head", "--waits"], 0)?;
    let h = Held {
        full: need(c, "--full")? == "1",
        chit: whole(c, "--chit")?,
        mhit: whole(c, "--mhit")?,
        head: need(c, "--head")?,
        waits: need(c, "--waits")?,
    };
    print(&(held::why(&h, &c.stdin_text()?) + "\n"))
}

/// steps-cut --file <PASS_STEPS_LOG>: how many newest passes in a row stopped having started
/// nothing; 0 with no log.
fn steps_cut(c: &Call) -> Result<i32, String> {
    takes(c, &["--file"], 0)?;
    let n = file_text(c, "--file")?.map_or(0, |t| pass_log::steps_cut(&t));
    print(&format!("{n}\n"))
}

/// slowest --times <PASS_TIMES> --open <secs>: the pass's longest step.
fn slowest(c: &Call) -> Result<i32, String> {
    takes(c, &["--times", "--open"], 0)?;
    let s = pass_log::slowest(need(c, "--times")?, whole(c, "--open")?);
    print(&(s + "\n"))
}

/// row-tries --file <VERDICTS> --tries N <project> <owner> <key> [<item>]: the fix tries the row has
/// left; all of them with no verdicts file.
fn row_tries(c: &Call) -> Result<i32, String> {
    takes(c, &["--file", "--tries"], 4)?;
    let tries = whole(c, "--tries")?;
    let row = Row {
        project: c.word(0, "a project")?,
        owner: c.word(1, "an owner")?,
        key: c.word(2, "a key")?,
        item: c.words.get(3).map_or("", String::as_str),
    };
    let n = file_text(c, "--file")?.map_or(tries, |t| verdicts::row_tries(&t, &row, tries));
    print(&format!("{n}\n"))
}

/// queue-twins --dir <queue>: a line for each slug two active queue files hold.
fn queue_twins(c: &Call) -> Result<i32, String> {
    takes(c, &["--dir"], 0)?;
    let lines = starve::queue_twins(Path::new(need(c, "--dir")?));
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// starve-record --file <STARVED_REC>, the run's marks on stdin: the record rewritten whole.
fn starve_record(c: &Call) -> Result<i32, String> {
    takes(c, &["--file"], 0)?;
    record_marks(c, &c.stdin_text()?)
}

/// starve-record's write of <marks>, apart from stdin so a test feeds it its own.
fn record_marks(c: &Call, marks: &str) -> Result<i32, String> {
    let path = need(c, "--file")?;
    let rec = starve::starve_record(marks, clock::now());
    let dir = Path::new(path)
        .parent()
        .filter(|d| !d.as_os_str().is_empty());
    let wrote = dir
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| replace(path, &(rec.to_json() + "\n")));
    wrote.map(|()| 0).or_else(|e| {
        eprintln!("fleet-dispatch: store: {}: {path}: {e}", c.op);
        Ok(1)
    })
}

/// starve-fresh --file <STARVED_REC> --min <DISPATCH_STARVED_MIN>: the record without its ts while
/// it is fresh; nothing when it is missing, torn or old.
fn starve_fresh(c: &Call) -> Result<i32, String> {
    takes(c, &["--file", "--min"], 0)?;
    let min: f64 = need(c, "--min")?
        .parse()
        .map_err(|_| format!("{}: --min is a number", c.op))?;
    let fresh =
        file_text(c, "--file")?.and_then(|t| starve::starve_fresh(&t, clock::now_f64(), min));
    print(&fresh.map_or(String::new(), |v| v.to_json() + "\n"))
}

/// unowned-last --file <UNOWNED_LOG> --stale <min>: the last pass's unowned-row count, one line.
fn unowned_last(c: &Call) -> Result<i32, String> {
    takes(c, &["--file", "--stale"], 0)?;
    let stale = whole(c, "--stale")?;
    let path = need(c, "--file")?;
    let log = file_text(c, "--file").ok().flatten().unwrap_or_default();
    print(&(starve::unowned_last(&log, path, clock::now(), stale) + "\n"))
}

/// parked-by --dir <PARKED_DIR> <why>: `<parked>\t<ledger>` of each ledger of that cause, oldest
/// park first.
fn parked_by(c: &Call) -> Result<i32, String> {
    takes(c, &["--dir"], 1)?;
    let lines = ledgers::parked_by(Path::new(need(c, "--dir")?), c.word(0, "a why")?);
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// shorts-keep --file <FLOOR_SHORTS> --keep <projects>: the floor shortfall stamps of every other
/// project dropped; no file is nothing to drop.
fn shorts_keep(c: &Call) -> Result<i32, String> {
    takes(c, &["--file", "--keep"], 0)?;
    let path = need(c, "--file")?;
    let Some(text) = file_text(c, "--file")?.filter(|t| !t.is_empty()) else {
        return Ok(0);
    };
    replace(path, &ledgers::shorts_keep(&text, need(c, "--keep")?))
        .map(|()| 0)
        .map_err(|e| format!("{}: {path}: {e}", c.op))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(a: &[&str]) -> Call {
        Call::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap()
    }

    #[test]
    fn each_op_refuses_a_flag_or_word_it_does_not_take() {
        let e = op(&call(&["steps-cut", "--file", "x", "--bogus", "1"])).unwrap();
        assert_eq!(e, Err("steps-cut: no flag --bogus".to_string()));
        let e = op(&call(&[
            "parked-by",
            "--dir",
            "/nonexistent",
            "pr",
            "extra",
        ]))
        .unwrap();
        assert_eq!(e, Err("parked-by: no word extra".to_string()));
        assert_eq!(
            op(&call(&[
                "row-tries",
                "--file",
                "/nonexistent",
                "--tries",
                "x",
                "p",
                "o",
                "k"
            ]))
            .unwrap(),
            Err("row-tries: --tries is a whole number".to_string())
        );
        // NEGATIVE CONTROL: an op outside the table is not one of these
        assert!(op(&call(&["pick"])).is_none());
    }

    #[test]
    fn a_missing_file_reads_as_none_yet() {
        let d = std::env::temp_dir().join(format!("fleet-dispatch-fns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let f = d.join("shorts").display().to_string();
        assert_eq!(
            op(&call(&["shorts-keep", "--file", &f, "--keep", "a"])).unwrap(),
            Ok(0)
        );
        assert!(!Path::new(&f).exists());
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(&f, "a\t1\t9\nb\t1\t9\n").unwrap();
        assert_eq!(
            op(&call(&["shorts-keep", "--file", &f, "--keep", "a"])).unwrap(),
            Ok(0)
        );
        // NEGATIVE CONTROL: a file that is there is rewritten, the other project's stamp gone
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "a\t1\t9\n");
        let rec = d.join("sub/starved.json").display().to_string();
        assert_eq!(
            record_marks(&call(&["starve-record", "--file", &rec]), "twin\n"),
            Ok(0)
        );
        assert!(std::fs::read_to_string(&rec)
            .unwrap()
            .contains("\"starve_twin\":1"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
