//! Where an item goes while it waits on a pending ask (plan P280): back to its board row gated on the
//! ask, or, when the row cannot carry the wait, queued on it (ask_home). Either way the answer starts
//! the work again with the decision in its brief.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! ask-home --tag T --state S --why W SLUG   where the item on stdin went; exit 1 when neither took it (settle.sh ask_home)
//! queue-on-ask --tags TAGS --tag T --state S SLUG   exit 0 once the item waits queued on the ask (asks.sh queue_on_ask)
//! reap-ask-held --hours H --fields F   send each queued item a pending ask holds back to a row that can carry the wait now; a stuck one prints as closers::tell prints it, (stuck.rs reap_stuck); then withdraw each pending protected-file ask whose PR, read by F, broke (mergeask.rs consent_withdraw) (reaploop.rs reap_steps)
//! T is item_ask's `<id>[=<option>[+<option>]]`.

use super::closers::{tell, Did};
use super::heldrows::active;
use super::key_text;
use super::op::{int, item, text_out, verdict, Ops};
use super::sys::{self, TOOL};
use crate::queue::close::note_over;
use crate::queue::gatetag::{self, Gate};
use crate::queue::heldrows::{boards, row_home, Queue, PENDING_ASK};
use fleet_base::call::{need, say};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};

pub(crate) const OPS: &Ops = &[
    ("ask-home", &["--tag", "--state", "--why"], 1, |c| {
        let wait = Wait {
            tag: need(c, "--tag")?,
            state: need(c, "--state")?,
        };
        let home = ask_home(
            c.word(0, "the item's slug")?,
            &item(c)?,
            &wait,
            need(c, "--why")?,
        );
        Ok(home.map_or(1, |went| text_out(&went)))
    }),
    ("queue-on-ask", &["--tags", "--tag", "--state"], 1, |c| {
        let wait = Wait {
            tag: need(c, "--tag")?,
            state: need(c, "--state")?,
        };
        let tags = c.flag("--tags").unwrap_or_default();
        let slug = c.word(0, "the item's slug")?;
        Ok(verdict(queue_on_ask(slug, tags, &wait)))
    }),
    ("reap-ask-held", &["--hours", "--fields"], 0, |c| {
        reap(int(c, "--hours")?);
        super::mergeask::consent_withdraw(need(c, "--fields")?);
        Ok(0)
    }),
];

const QUEUED: [&str; 4] = ["list", "--json", "--state", "queued,held"];

/// The ask an item waits on, and the state the item was read in: a move is made only from that state.
pub(super) struct Wait<'a> {
    pub(super) tag: &'a str,
    pub(super) state: &'a str,
}

impl Wait<'_> {
    fn ask(&self) -> &str {
        self.tag.split('=').next().unwrap_or("")
    }
}

/// ask_home: with a board row that can carry the wait (row_carries; one the return files for an item
/// with none counts) the item goes back to it gated
/// `#ask/<id>[/<option>...]`, its PR, pushed branch or salvage kept on the returned item, which the
/// row's promote reopens (ar-11992); else it is queued on the ask. None when neither took it, or when
/// the ask's gate read clear or dead (answered or closed meanwhile: the next pass settles it).
pub(super) fn ask_home(slug: &str, it: &Value, wait: &Wait, why: &str) -> Option<String> {
    let ask = wait.ask();
    if row_carries(it) {
        let gate = Gate::Ask(wait.tag.to_string()).board();
        let back =
            format!("{why}: its board row waits on that ask, and the answer starts it again");
        // A queued item is returned only while still queued.
        let queued = if wait.state == "queued" { "1" } else { "" };
        let back = sys::queue(&["return", slug, "--gate", &gate, "--why", &back]);
        let ran = sys::call_ran(back.env("AQ_RETURN_QUEUED", queued));
        if ran.ok() {
            return Some(format!("returned to its board row behind ask {ask}"));
        }
        let state = sys::item_state(slug);
        if state == "done" {
            // The item closed with its row unfinished, and leaves no item to park.
            let but = sys::last_line(&ran);
            return Some(format!("returned behind ask {ask}, but: {but}"));
        }
        let settled = ["already clear", "can never clear"];
        if state != wait.state || settled.iter().any(|s| ran.err.contains(s)) {
            return None;
        }
    }
    if !queue_on_ask(slug, &key_text(it, "tags"), wait) {
        return None;
    }
    let note = format!("{why}; it waits queued on that ask, and the answer starts it again");
    let note = note_over(&note, &key_text(it, "note"));
    sys::queue_quiet(sys::queue(&["set", slug, &format!("note={note}")]));
    Some(format!("queued on ask {ask}"))
}

/// Whether the item's board row can carry its wait on the human: it has one (row_home), and each queued
/// item after it, which the return takes along, may go back to its own (Queue::followers_carried).
fn row_carries(it: &Value) -> bool {
    if !row_home(it, &boards()) {
        return false;
    }
    // Fail closed: no slug or an unread queue counts as followers, so the item is never returned blind.
    let slug = key_text(it, "slug");
    let read = active();
    let items = json::values(&read.out);
    !slug.is_empty() && read.ok() && Queue::of(&items).followers_carried(&slug)
}

/// queue_on_ask: the one writer of a wait on an ask in the queue. The tag is the hold: dispatch starts
/// nothing held on a pending ask, and the answer releases it. False, the tag taken off again, when the
/// move was refused (the item left its state meanwhile). Its cause is blocked, so the run files unrated:
/// a wait on the human is no model's redo. The pipeline's ask loop matches the why on the ledger line.
pub(super) fn queue_on_ask(slug: &str, tags: &str, wait: &Wait) -> bool {
    let set = |tags: &str| {
        let tags = format!("tags={tags}");
        sys::call_ran(sys::queue(&["set", slug, &tags])).ok()
    };
    let tagged = holds_ask(tags, wait.ask());
    let tag = Gate::Ask(wait.tag.to_string()).board();
    if !tagged && !set(format!("{tags} {tag}").trim_start()) {
        return false;
    }
    let why = format!("on ask {}", wait.ask());
    let queued = ["move", slug, "queued", "--cause", "blocked", "--if"];
    let mut words = queued.to_vec();
    words.extend([wait.state, "--why", &why]);
    if sys::call_ran(sys::queue(&words)).ok() {
        return true;
    }
    if !tagged && !set(tags) {
        say(
            TOOL,
            &format!("queue_on_ask: queue item {slug} keeps a stray {tag} tag"),
        );
    }
    false
}

fn holds_ask(tags: &str, ask: &str) -> bool {
    tags.split(' ')
        .filter_map(gatetag::ask_id)
        .any(|id| id == ask)
}

/// reap_ask_held: a queued item a pending ask holds goes back to its row once the row can carry the wait
/// (its followers closed, say). An answered ask releases its item, and a cancelled one is a dead hold
/// (settle-after).
pub(super) fn reap(hours: i64) {
    for (slug, tag) in pending(&sys::queue_items(&QUEUED).unwrap_or_default()) {
        let Some(it) = sys::show(&slug).filter(row_carries) else {
            continue;
        };
        let wait = Wait {
            tag: &tag,
            state: "queued",
        };
        let ask = wait.ask();
        if let Some(went) = ask_home(&slug, &it, &wait, &format!("queued on ask {ask}")) {
            sys::logline(&format!("reap: queue item {slug} {went}"));
            continue;
        }
        tell(&slug, &it, Did::Stuck {
            reason: format!("reap: queue item {slug} stays queued on ask {ask}: its row did not take it"),
            title: format!("chore(review): queue item {slug} has stayed queued on ask {ask} for {hours}h, its row refusing it; return it or close it"),
        });
    }
}

/// The items a pending ask holds, each with that ask's spec (`<id>[=<option>...]`), its hold read in
/// either gate spelling.
fn pending(queued: &[Value]) -> Vec<(String, String)> {
    let hold = Ere::new(PENDING_ASK);
    let tag =
        |it: &Value| gatetag::ask_spec(&hold.group(&key_text(it, "hold"), 1)).unwrap_or_default();
    let held = queued.iter().map(|it| (key_text(it, "slug"), tag(it)));
    held.filter(|(_, tag)| !tag.is_empty()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::heldrows::follows;
    use fleet_base::json;

    fn v(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    #[test]
    fn a_row_carries_an_item_with_a_row_and_its_work() {
        let row_home = |it: &Value| row_home(it, &|p| p != "nosheet");
        assert!(row_home(&v(r#"{"slug":"s","row":"p:1"}"#)));
        assert!(row_home(&v(r#"{"slug":"s","from":"board:p:1"}"#)));
        assert!(!row_home(&v(r#"{"slug":"s","from":"auto:red"}"#)));
        // no row yet, but the return behind the ask files one (ar-12008)
        assert!(row_home(&v(r#"{"slug":"s","from":"session"}"#)));
        assert!(row_home(&v(r#"{"slug":"s","from":"auto:validate"}"#)));
        assert!(row_home(&v(r#"{"slug":"s","from":"auto:adopt"}"#)));
        // unless its project has no lab sheet
        let nosheet = r#"{"slug":"s","from":"session","project":"nosheet"}"#;
        assert!(!row_home(&v(nosheet)));
        // its PR, branch or salvage stays on the returned item (ar-11992)
        for kept in ["pr", "branch", "salvage"] {
            assert!(row_home(&v(&format!(r#"{{"row":"p:1","{kept}":"x"}}"#))));
        }
    }

    #[test]
    fn a_follower_names_the_slug_whole_in_its_after() {
        assert!(follows(&v(r#"{"after":"a, s"}"#), "s"));
        assert!(follows(&v(r#"{"after":"s a"}"#), "s"));
        assert!(!follows(&v(r#"{"after":"s-p1"}"#), "s"));
        assert!(!follows(&v("{}"), "s"));
    }

    #[test]
    fn an_ask_tag_is_held_with_or_without_its_options() {
        assert!(holds_ask("x ask:Ab1", "Ab1"));
        assert!(holds_ask("ask:Ab1=yes+no x", "Ab1"));
        assert!(!holds_ask("ask:Ab12 task:Ab1", "Ab1"));
        assert!(!holds_ask("", "Ab1"));
        assert!(holds_ask("x ask/Ab1/yes/no", "Ab1"));
    }

    #[test]
    fn only_a_pending_ask_holds_an_item_for_the_sweep() {
        let items = json::values(
            r#"{"slug":"a","hold":"ask:Ab1=yes (pending)"}{"slug":"b","hold":"ask:Ab1 (dead)"}
               {"slug":"c","hold":"after:a (queued)"}{"slug":"d"}
               {"slug":"e","hold":"ask/Cd2/go/later (pending)"}"#,
        );
        assert_eq!(
            pending(&items),
            [
                ("a".to_string(), "Ab1=yes".to_string()),
                ("e".to_string(), "Cd2=go+later".to_string())
            ]
        );
    }
}
