//! release-state's Rust side: every read verb (`provenance`, `changelog`, `released`, `merged` in
//! verbs, `show` and `check` in view) runs native behind its front, and the bash entry keeps refresh
//! alone, which probes the targets and calls the front for the provenance word and the two store ops
//! below. The registry reads are scope, the git-release.sh rules the verbs need are tags, the
//! provenance rule is prov, an untagged project's changelog is board, and what refresh adds to its rows is facts and links. version is what a
//! project shipped and what owns its version number, which fleet-bench's release link reads.

mod board;
mod facts;
mod links;
pub mod prov;
pub mod scope;
pub mod tags;
pub mod verbs;
pub mod version;
mod view;

pub use verbs::VERBS;

use crate::call::{front, need, Call};
use std::io::Write;

/// The ops refresh calls: `telemetry <target>` and `facts <snapshot-file> --since <day> --fetched
/// <file>`.
pub fn store(args: &[String]) -> i32 {
    front("release-state", args, &[], answer)
}

fn answer(c: &Call) -> Result<i32, String> {
    let out = match c.op.as_str() {
        "telemetry" => {
            c.refuse_unless(|_| false)?;
            facts::telemetry(c.word(0, "a target")?)?
        }
        "facts" => {
            c.refuse_unless(|f| matches!(f, "--since" | "--fetched"))?;
            let snapshot = c.read_file("snapshot", c.word(0, "a snapshot file")?)?;
            let fetched = c.read_file("--fetched", need(c, "--fetched")?)?;
            facts::merged(&snapshot, need(c, "--since")?, &fetched)?.to_pretty()
        }
        op => return Err(format!("unknown op {op}")),
    };
    // refresh moves this answer into place on exit 0, so a write cut short must not read as one.
    let mut o = std::io::stdout().lock();
    writeln!(o, "{out}")
        .and_then(|()| o.flush())
        .map_err(|e| format!("{}: stdout: {e}", c.op))?;
    Ok(0)
}
