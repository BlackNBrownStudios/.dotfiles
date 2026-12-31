//! Whether an item is one dispatch handed back to its board row.

use fleet_base::json::Value;

/// A done item dispatch handed back to its board row (cancelled, `end_reason: returned`): the row waits
/// on its gate (an ask, a hold) and its promote reopens this item with its PR (addrun returned_work), so
/// it still owns that PR while the row is open (bench/native/prs.rs returned_items reads the row; fleet-dispatch's own_parked_pr reads it of a keeper's `keeps:`). Read as no owner, #7086 (ar-11496, waiting on the human's ask XIurjr) went
/// stranded and adopt-prs would have started a second lander on it (ar-12038).
pub fn returned(i: &Value) -> bool {
    i.at("state").as_str() == Some("done")
        && i.at("status").as_str() == Some("cancelled")
        && i.at("end_reason").as_str() == Some("returned")
}

/// A returned item whose board row is still open, so its promote can still reopen it with its PR. A row
/// closed or dropped since never reopens it, and its PR is nobody's (bench/native/prs.rs returned_items
/// reads the same). A board that cannot be read is no proof the row closed, so the item still waits.
pub fn waits(i: &Value) -> bool {
    let at = |k: &str| i.at(k).as_str().unwrap_or("");
    let Some((b, id)) = at("row").split_once(':') else {
        return false;
    };
    returned(i)
        && crate::queue::board::read(crate::queue::board::NOTES, at("profile"), &[id.to_string()])
            .is_none_or(|feed| {
                feed.rows
                    .iter()
                    .any(|r| r.project == b && r.id.as_deref() == Some(id) && r.open())
            })
}
