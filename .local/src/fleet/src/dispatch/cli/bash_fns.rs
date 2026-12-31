//! Ops that each replace one fleet-dispatch bash function whole, its body now one call to the op
//! (the call graph's band 0 of settle, status, adopt, reconcile, fill, queue and pass, plan P127).
//! The logic lives in its domain module; an arm here reads the flags and stdin and prints.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! held-why --full --chit --mhit --head --waits   a held pass's PICK_WHY from the cause lines on stdin (queue.sh)
//! unowned-last --file F --stale M        the last pass's unowned-row count (row-facts.sh unowned_last)
//! parked-by --dir D WHY                  `<parked>\t<ledger>` of each parked ledger of that cause, oldest first (queue.sh)

use super::Call;
use crate::dispatch::held::{self, Held};
use crate::dispatch::op::Ops;
use crate::dispatch::{ledgers, starve};
use fleet_base::call::{need, whole};
use fleet_base::clock;
use std::io::Write;
use std::path::Path;

pub(super) const OPS: &Ops = &[
    (
        "held-why",
        &["--full", "--chit", "--mhit", "--head", "--waits"],
        0,
        held_why,
    ),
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
}
