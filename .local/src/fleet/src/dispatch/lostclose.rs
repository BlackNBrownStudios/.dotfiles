//! The closes a landing lost: a done item whose PR merged while its board row stayed open. The reap
//! closes each on its merge proof (close_row), by the rule merged_open_rows counts
//! (crate::lost_closes), so a row the KPI names is a row the reap works.

use super::closers::{close_row, tell};
use super::promote_tags::title_of;
use super::{key_text, sys, verbs};
use crate::lost_closes::{lost_closes, Landings};
use crate::planlinks::{Commands, Feeds};
use crate::store_sync::renumber::words_of;
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::cmp::Reverse;

/// Close the lost closes of the last `orphan_hours` plus a day, newest landing first; the day past
/// lets a row that cannot close stand long enough for reap_stuck's ask. A landing inside the grace is
/// still agent-land's to close. A queue or board that does not read changes nothing.
pub(super) fn close_lost_rows(grace: i64, orphan_hours: i64) {
    if verbs::held("land") {
        return;
    }
    let days = orphan_hours / 24 + 1;
    let since = clock::day_of(clock::today_num() - days);
    // the closed rows too: a requested parent a child worked since the landing is no lost close
    let window = ["--done-days".to_string(), (days + 1).to_string()];
    let (Some(items), Some(done), Some(feed)) = (
        sys::queue_items(&["list", "--json"]),
        sys::queue_items(&["list", "--json", "--state", "done", "--since", &since]),
        Commands.board(&window).and_then(|b| json::parse(&b)),
    ) else {
        return;
    };
    let now = clock::now();
    let lost = lost_closes(&Landings {
        items: &Value::Arr(items),
        done: &Value::Arr(done),
        feed: &feed,
        // notes' one reopen stamps the row (closing.rs unclose_now), which the rule reads
        reopens: &Value::Obj(vec![]),
        from: now - days * 86400,
        to: now - grace,
    })
    .map(|rows| landings(rows.unwrap_or_default()));
    match lost {
        Ok(items) => {
            for it in items {
                let slug = key_text(&it, "slug");
                tell(&slug, &it, close_row(&slug, &it, true));
            }
        }
        Err(e) => sys::logline(&format!("close_lost_rows: {e}")),
    }
}

/// The items that landed their row whole, newest first. A partial landing is not the row's work (ar-1270).
fn landings(rows: Vec<(String, &Value)>) -> Vec<Value> {
    let mut items: Vec<Value> = rows
        .into_iter()
        .map(|(_, it)| it.clone())
        .filter(|it| !key_text(it, "pr").is_empty() && key_text(it, "partial") != "yes")
        .collect();
    items.sort_by_key(|it| Reverse(key_text(it, "finished")));
    items
}

/// Whether the open row `line` reads as the work of the item: they share at least half the words of
/// the shorter title, and more than one word unless the titles are the same. An item can name another row's id: two hosts gave one id to two rows, the merge
/// renumbered the item's own, and a landed telemetry fix named an open payments bug (pmp-639).
/// measured: 1407 of 1441 landed items match their row so, and 20 of 10,000 random pairs (2027-01-01).
pub(super) fn same_work(it: &Value, line: &str) -> bool {
    let subject = |s: &str| {
        let kind = Ere::new(r"^[a-z]+(\([^)]*\))?!?: *");
        words_of(&kind.replace(&title_of(s), "", false))
    };
    let title = match key_text(it, "title") {
        t if t.is_empty() => key_text(it, "task")
            .lines()
            .next()
            .unwrap_or("")
            .to_string(),
        t => t,
    };
    let (item, row) = (subject(&title), subject(line));
    let shared = item.iter().filter(|w| row.contains(w)).count();
    shared * 2 >= item.len().min(row.len()) && (shared > 1 || shared == 1 && item == row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    /// How many rows the reap went to close for an item that landed `ago` seconds ago, its open row
    /// carrying `marker`; the board's read exits `rc`. The owner check stops each close there.
    fn tried(ago: i64, marker: &str, rc: i32) -> usize {
        let s = Script::new();
        let finished = clock::utc_z(clock::now() - ago);
        let done = format!(
            r#"{{"slug":"s1","project":"game","row":"game:go-1","title":"fix the crash","pr":"o/game#1","outcome":"landed","finished":"{finished}"}}"#
        );
        let feed = format!(
            r#"{{"open_of":{{}},"done":[],"rows":[{{"project":"game","id":"go-1","state":"open","tags":[],"marker":"{marker}"}}]}}"#
        );
        // the registry names the land stage's hold; without it the stage reads as held
        let factory = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/factory/factory"
        );
        s.env("AGENT_FACTORY_DIR", factory)
            .ok("agent-hold check", "")
            .ok("--state done", &done)
            .ok("agent-queue list", "")
            .on("--done-days", rc, &feed, "")
            .ok("list --all", "a\tb\tgo-1\t- [ ] fix the crash")
            .on("owner-check", 1, "", "");
        close_lost_rows(600, 72);
        s.count("owner-check")
    }

    #[test]
    fn a_landed_items_open_row_is_closed_past_the_grace() {
        assert_eq!(tried(3600, "", 0), 1);
        // NEGATIVE CONTROL: a landing still inside the grace, one past the look-back, a row reopened
        // since, and a board that did not read
        assert_eq!(tried(60, "", 0), 0);
        assert_eq!(tried(6 * 86400, "", 0), 0);
        let reopened = format!("reopened:{}", clock::utc_z(clock::now() - 60));
        assert_eq!(tried(3600, &reopened, 0), 0);
        assert_eq!(tried(3600, "", 1), 0);
    }

    fn item(title: &str) -> Value {
        Value::Obj(vec![("title".into(), Value::Str(title.into()))])
    }

    #[test]
    fn a_row_is_the_items_work_by_its_words_not_its_id() {
        let it = item("fix(telemetry): accept screen_viewed for dashboard tabs");
        assert!(same_work(&it, "- [ ] fix(telemetry): accept screen_viewed for dashboard tabs #size/s <!-- id:pmp-640 -->"));
        // a triager's rewording keeps most words
        assert!(same_work(&it, "- [ ] fix(api): accept every dashboard tabs screen_viewed event #high <!-- id:pmp-640 -->"));
        // the row a renumber left on the item's old id (pmp-639): another bug, never closed by this item
        assert!(!same_work(&it, "- [ ] fix(payments): payment.ts processACH must charge a care request only once #size/m <!-- id:pmp-639 -->"));
        // one word of a short title is no shared work
        assert!(!same_work(
            &item("fix crash"),
            "- [ ] fix login redirect <!-- id:a-1 -->"
        ));
        assert!(same_work(
            &item("fix(ui): crash"),
            "- [ ] fix(ui): crash #high <!-- id:a-1 -->"
        ));
        // one type and area are no shared work, and no words are no proof
        assert!(!same_work(
            &it,
            "- [ ] fix(telemetry): drop the old exporter <!-- id:a-1 -->"
        ));
        assert!(!same_work(&item(""), "- [ ] fix crash <!-- id:a-1 -->"));
    }

    #[test]
    fn an_item_with_no_title_is_read_by_its_first_task_line() {
        let it = json::parse(r#"{"task":"fix crash on load #high\ngoal: other words"}"#).unwrap();
        assert!(same_work(&it, "- [ ] fix crash on load"));
        assert!(!same_work(&it, "- [ ] goal other words"));
    }

    #[test]
    fn whole_landings_go_newest_first() {
        let rows = json::values(
            r#"{"slug":"old","pr":"o/r#1","finished":"2027-01-01T00:00:00Z"}
               {"slug":"new","pr":"o/r#2","finished":"2027-01-02T00:00:00Z"}
               {"slug":"part","pr":"o/r#3","partial":"yes","finished":"2027-01-03T00:00:00Z"}
               {"slug":"bare","finished":"2027-01-04T00:00:00Z"}"#,
        );
        let named = rows.iter().map(|it| ("p:1".to_string(), it)).collect();
        let slugs: Vec<_> = landings(named)
            .iter()
            .map(|i| key_text(i, "slug"))
            .collect();
        assert_eq!(slugs, ["new", "old"]);
    }
}
