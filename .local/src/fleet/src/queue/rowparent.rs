//! `row-parent-unstart --slug <s> --key <row> --error <notes' words> -- <notes args>`: a board row
//! notes would not close because it still has open child rows (notes' settle says
//! ` open child row(s) (<ids>)`) is un-started instead, so it reads open and closes with its children.
//! The callers that close a row on an item (move.sh's close_row_on_item, agent-land's row closes,
//! fleet-dispatch reconcile) run it on a refused close; `<notes args>` are the ones the close ran with
//! (`--profile <p> ptask <project> <flags>`), and `unstart <row>` is added to them.
//!
//! Exit: 0 un-started (the line that says so on stdout); 1 any other refusal, or the unstart failed;
//! 64 a bad call.

use super::admitops::v;
use super::cli::EX_NO;
use super::story::{self, Notes};
use crate::call::{emit, Call};

pub(crate) const OPS: [(&str, &[&str]); 1] =
    [("row-parent-unstart", &["--slug", "--key", "--error"])];

/// The ids notes names after ` open child row(s) (`, up to the `)`.
const OPEN_KIDS: &str = " open child row(s) (";

pub(crate) fn run(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let key = c.need("--key")?;
    let Some((_, kids)) = v(c, "--error").split_once(OPEN_KIDS) else {
        return Ok(EX_NO);
    };
    let mut args: Vec<&str> = c.words.iter().map(String::as_str).collect();
    args.extend(["unstart", key]);
    if story::call(n, "", &args).0 != 0 {
        return Ok(EX_NO);
    }
    let kids = kids.split_once(')').map_or(kids, |(k, _)| k);
    emit(format!(
        "{}: board row {key} un-started, it closes with its open children ({kids})",
        v(c, "--slug")
    ));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::Fake;

    fn call(args: &[&str]) -> Call {
        Call::parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), &[]).unwrap()
    }

    const REFUSED: &str = "notes: fix it: 2 open child row(s) (hp-1 hp-2); close them first";

    #[test]
    fn a_parent_with_open_children_is_unstarted_with_the_close_args() {
        let n = Fake::new(&[]);
        let c = call(&[
            "row-parent-unstart",
            "--slug",
            "crasher",
            "--key",
            "fix it",
            "--error",
            REFUSED,
            "--",
            "--profile",
            "lab",
            "ptask",
            "game",
            "--owner",
            "agent",
        ]);
        assert_eq!(run(&c, &n), Ok(0));
        assert_eq!(
            *n.calls.borrow(),
            ["|--profile lab ptask game --owner agent unstart fix it"]
        );
    }

    #[test]
    fn any_other_refusal_or_a_failed_unstart_is_no() {
        let n = Fake::new(&[]);
        let c = call(&[
            "row-parent-unstart",
            "--slug",
            "s",
            "--key",
            "k",
            "--error",
            "no such row",
            "--",
            "ptask",
            "game",
        ]);
        assert_eq!(run(&c, &n), Ok(EX_NO));
        assert!(n.calls.borrow().is_empty(), "no unstart on another refusal");
        let n = Fake::new(&[("unstart", 1, "")]);
        let c = call(&[
            "row-parent-unstart",
            "--slug",
            "s",
            "--key",
            "k",
            "--error",
            REFUSED,
            "--",
            "ptask",
            "game",
        ]);
        assert_eq!(run(&c, &n), Ok(EX_NO));
        assert!(n.saw("ptask game unstart k"));
    }
}
