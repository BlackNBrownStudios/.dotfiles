//! Ops that each replace one fleet-dispatch bash function whole, its body now one call to the op
//! (the call graph's band 0 of settle, status, adopt, reconcile, fill, queue and pass, plan P127).
//! The logic lives in its domain module; an arm here reads the flags and stdin and prints.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! held-why --full --chit --mhit --head --waits   a held pass's PICK_WHY from the cause lines on stdin (queue.sh)
//! queue-twins --dir D                    a line for each slug two active queue files hold (headroom.sh)
//! starve-record --file F                 the starve record rewritten from the run's marks on stdin (headroom.sh)
//! unowned-last --file F --stale M        the last pass's unowned-row count (headroom.sh)
//! parked-by --dir D WHY                  `<parked>\t<ledger>` of each parked ledger of that cause, oldest first (queue.sh)

use super::Call;
use fleet_base::call::{need, whole};
use fleet_base::clock;
use crate::dispatch::held::{self, Held};
use crate::dispatch::op::Ops;
use crate::dispatch::{ledgers, starve};
use std::io::Write;
use std::path::Path;

pub(super) const OPS: &Ops = &[
    (
        "held-why",
        &["--full", "--chit", "--mhit", "--head", "--waits"],
        0,
        held_why,
    ),
    ("queue-twins", &["--dir"], 0, queue_twins),
    ("starve-record", &["--file"], 0, starve_record),
    ("unowned-last", &["--file", "--stale"], 0, unowned_last),
    ("parked-by", &["--dir"], 1, parked_by),
];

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
    let h = Held {
        full: need(c, "--full")? == "1",
        chit: whole(c, "--chit")?,
        mhit: whole(c, "--mhit")?,
        head: need(c, "--head")?,
        waits: need(c, "--waits")?,
    };
    print(&(held::why(&h, &c.stdin_text()?) + "\n"))
}

/// queue-twins --dir <queue>: a line for each slug two active queue files hold.
fn queue_twins(c: &Call) -> Result<i32, String> {
    let lines = starve::queue_twins(Path::new(need(c, "--dir")?));
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// starve-record --file <STARVED_REC>, the run's marks on stdin: the record rewritten whole.
fn starve_record(c: &Call) -> Result<i32, String> {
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

/// unowned-last --file <UNOWNED_LOG> --stale <min>: the last pass's unowned-row count, one line.
fn unowned_last(c: &Call) -> Result<i32, String> {
    let stale = whole(c, "--stale")?;
    let path = need(c, "--file")?;
    let log = file_text(c, "--file").ok().flatten().unwrap_or_default();
    print(&(starve::unowned_last(&log, path, clock::now(), stale) + "\n"))
}

/// parked-by --dir <PARKED_DIR> <why>: `<parked>\t<ledger>` of each ledger of that cause, oldest
/// park first.
fn parked_by(c: &Call) -> Result<i32, String> {
    let lines = ledgers::parked_by(Path::new(need(c, "--dir")?), c.word(0, "a why")?);
    print(&lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::cli::dispatch as op;

    fn call(a: &[&str]) -> Call {
        Call::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap()
    }

    #[test]
    fn each_op_refuses_a_flag_or_word_it_does_not_take() {
        let e = op(&call(&["unowned-last", "--file", "x", "--bogus", "1"]));
        assert_eq!(e, Err("unowned-last: no flag --bogus".to_string()));
        let e = op(&call(&[
            "parked-by",
            "--dir",
            "/nonexistent",
            "pr",
            "extra",
        ]));
        assert_eq!(e, Err("parked-by: no word extra".to_string()));
        // NEGATIVE CONTROL: the same op with only its own flags runs
        assert_eq!(
            op(&call(&[
                "unowned-last",
                "--file",
                "/nonexistent",
                "--stale",
                "1"
            ])),
            Ok(0)
        );
    }

    #[test]
    fn a_record_is_written_through_a_missing_directory() {
        let d = std::env::temp_dir().join(format!("fleet-dispatch-fns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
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
