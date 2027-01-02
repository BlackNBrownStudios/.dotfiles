//! agent-queue called from the crate's other fronts (land's stages, dispatch), run in this process and read
//! back as a child's answer is.

use crate::child::Ran;
use crate::kept::Call;
use fleet_base::json::{self, Value};

/// `agent-queue <args>`, run in this process and not started yet.
pub fn queue(args: &[&str]) -> Call {
    super::TOOL.call(args)
}

/// What a call left, both streams kept, as a child's.
pub fn call_ran(call: Call) -> Ran {
    let r = call.run();
    Ran {
        code: r.rc,
        out: r.out,
        err: r.err,
    }
}

/// `$(agent-queue <args> 2>/dev/null)`: its stdout, the trailing newlines cut, and its exit.
pub fn queue_read(args: &[&str]) -> Ran {
    let mut r = call_ran(queue(args));
    r.out.truncate(r.out.trim_end_matches('\n').len());
    r
}

/// `agent-queue show <slug> --json`: the item, None when the queue has none or answers no JSON.
pub fn show(slug: &str) -> Option<Value> {
    let r = queue_read(&["show", slug, "--json"]);
    if !r.ok() {
        return None;
    }
    json::parse(&r.out)
}

/// The last line a failed child printed, as `${out##*$'\n'}` reads its `2>&1`: stderr's when it
/// said anything there, else stdout's.
pub fn last_line(r: &Ran) -> String {
    let text = if r.err.trim().is_empty() {
        &r.out
    } else {
        &r.err
    };
    let text = text.trim_end_matches('\n');
    text.rsplit('\n').next().unwrap_or("").to_string()
}
