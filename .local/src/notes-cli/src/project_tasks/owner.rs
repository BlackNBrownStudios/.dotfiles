//! The board door's owner check (ar-9810): a machine filing that names its cause or its PR is
//! refused (exit 3) when a live agent-queue item already owns either, so one fault has one owner.
//! The queue answers (`agent-queue owner-check`); a promoted item knows its board row, not the
//! row's cause, so the door also names every row on the board that carries the same cause.

use super::*;

/// The `agent-queue owner-check` argv for a row filed on board `name` (its sheet `content`): asked
/// when the writer is no person and names a cause or a PR; none, the door does not ask.
fn owner_args(name: &str, content: &str, writer: &Writer) -> Option<Vec<String>> {
    if writer.person || (writer.cause.is_none() && writer.pr.is_none()) {
        return None;
    }
    let mut args = vec!["owner-check".to_string()];
    if let Some(own) = writer.from.as_deref() {
        args.extend(["--self".to_string(), own.to_string()]);
    }
    if let Some(c) = &writer.cause {
        args.extend(["--cause".to_string(), c.id.clone()]);
        for id in content
            .lines()
            .filter(|l| Cause::of(l).is_some_and(|o| o.id == c.id))
            .filter_map(md::row_id)
        {
            args.extend(["--row".to_string(), format!("{name}:{id}")]);
        }
    }
    if let Some(pr) = &writer.pr {
        args.extend(["--pr".to_string(), pr.clone()]);
    }
    Some(args)
}

/// Whether a live queue item other than the writer's own owns this filing's cause or PR: the
/// queue's answer is named on stderr and the filing is refused (exit 3). A queue that cannot be
/// asked is warned about and the row files without the check, as [`overlap`] does.
pub(super) fn owned_elsewhere(name: &str, content: &str, writer: &Writer) -> bool {
    let (Some(bin), Some(args)) = (writer.queue.as_deref(), owner_args(name, content, writer))
    else {
        return false;
    };
    let out = match std::process::Command::new(bin).args(&args).output() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("could not ask {bin} whether a live item owns this row's cause or PR ({e}), so it was not checked");
            return false;
        }
    };
    match out.status.code() {
        Some(0) => false,
        Some(3) => {
            let said = String::from_utf8_lossy(&out.stdout);
            let mut f = said.lines().next().unwrap_or("").split('\t');
            let (what, slug) = (f.next().unwrap_or("?"), f.next().unwrap_or("?"));
            eprintln!("owned by live item {slug} ({what}), so nothing was added");
            true
        }
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let why = err
                .lines()
                .last()
                .unwrap_or("no reason given")
                .trim()
                .to_string();
            eprintln!("could not ask {bin} whether a live item owns this row's cause or PR ({why}), so it was not checked");
            false
        }
    }
}
