//! A drop of an ask already routed to the human's sheet: the close, then the end of what it stands
//! for, since nobody will do the action for it now: the mark that no close of its row answers it.
//! Routing itself is route.rs's.

use super::route;
use super::state::{self, Said};
use super::sys::{fm_set, Env};
use std::path::Path;

/// `drop`, from the CLI or the questions panel: close ask `id` as `status`, stamped `by`, in one
/// locked rewrite that tells the boards (state.rs), and end what one that was routed stood for
/// (`drop_row`).
pub fn close(env: &Env, status: &str, (id, by): (&str, &str), reason: &[String]) -> Said {
    let f = env.find(id);
    // Read before the write: route_physical's own close finds the ask pending, so routing never
    // drops what it filed.
    let routed = f.as_deref().is_some_and(|f| env.ask(f).routed());
    let said = state::close_ask(&env.root, status, (id, by), reason, env.now())?;
    if let (true, Some(f)) = (routed, f) {
        drop_row(env, &f);
        env.changed();
    }
    Ok(said)
}

/// The ask in `f` was routed to a sheet row and cancelled. Unless the row is closed already (the
/// human did the action), the ask is marked `routed_cancelled:`, so the row's close answers nothing
/// and runs no resume, and fleet-dispatch never poses it again. The row stays on the sheet for the
/// human, and an ask that joined its row keeps waiting on it.
fn drop_row(env: &Env, f: &Path) {
    let ask = env.ask(f);
    let (id, row) = (ask.get("id"), ask.get("routed_row"));
    if !route::row_open(row) {
        return;
    }
    fm_set(f, &[("routed_cancelled", &env.now_iso())]);
    eprintln!("agent-ask: {id} cancelled; the sheet row of ask {row} stays for the human to close, and answers nothing now");
}
