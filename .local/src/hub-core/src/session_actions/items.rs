//! Which queue items each session works, for its row and for Cancel.

use super::Session;
use crate::queue;

/// Name each session's queue items once they have started (`worked_by`).
pub fn with_items(sessions: &mut [Session], items: &[queue::Item]) {
    let here = agent_core::host::this_host();
    for i in items {
        if i.slug.is_empty() || i.state == queue::State::Queued {
            continue;
        }
        for s in sessions.iter_mut() {
            if !s.parked && worked_by(i, s, &here) {
                s.item_ids.push(i.slug.clone());
            }
        }
    }
}

/// Whether session `s` of machine `here` works item `i`, by fleet-sessions' `item_of` rule. Tmux
/// names are reused, and the same ones exist on every machine, so a name alone never says whose an
/// item is when the item recorded the Claude sessions that worked it:
/// - its `sessions` hold this session's id: the newest id is its own; an older one only while the
///   item still names this tmux session on this machine, or names none (one added by hand).
/// - it recorded no id: its `session` (`<server>:<tmux-session>`) names this one on this machine,
///   narrowed to the `window` it recorded.
fn worked_by(i: &queue::Item, s: &Session, here: &str) -> bool {
    let at = i.session.as_deref().filter(|n| !n.is_empty());
    let named = at
        .and_then(|n| n.split_once(':'))
        .is_some_and(|(srv, sess)| s.server == srv && s.tmux_session == sess);
    let on_host = i
        .extra_str("host")
        .is_none_or(|h| matches!(h, "" | "-") || h == here);
    let newest = i.session_ids().last();
    if newest.is_none() {
        let window = i.window.as_deref().filter(|w| !w.is_empty());
        return on_host && named && window.is_none_or(|w| w == s.window_id);
    }
    if s.session_id.is_empty() || !i.session_ids().any(|id| id == s.session_id) {
        return false;
    }
    newest == Some(s.session_id.as_str()) || (on_host && (named || at.is_none()))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{live, parked};
    use super::*;

    #[test]
    fn a_queue_item_names_its_running_session_on_its_server() {
        let mut s = vec![live(), parked()];
        let mut other = live();
        other.server = "hub".into();
        s.push(other);
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"running\"}\n\
                 {\"slug\":\"b\",\"session\":\"lab:dotfiles-agent-9\",\"state\":\"running\"}\n\
                 {\"slug\":\"c\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"queued\"}\n\
                 {\"slug\":\"e\",\"session\":\"dotfiles-agent-3\",\"state\":\"running\"}\n",
            ),
        );
        assert_eq!(s[0].item_ids, ["a"]);
        assert!(
            s[1].item_ids.is_empty(),
            "a parked row is unparked, not cancelled"
        );
        assert!(s[2].item_ids.is_empty(), "same name on another server");

        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"d\",\"session\":\"hub:dotfiles-agent-3\",\"state\":\"running\"}\n",
            ),
        );
        assert_eq!(s[2].item_ids, ["d"], "<server>:<session> names its server");
        assert_eq!(s[0].item_ids, ["a"]);
    }

    #[test]
    fn a_shared_session_lists_every_item_and_cancel_takes_the_last() {
        let mut s = vec![live()];
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"review\"}\n\
                 {\"slug\":\"b\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"running\"}\n",
            ),
        );
        assert_eq!(s[0].item_ids, ["a", "b"]);
        assert_eq!(s[0].item_ids.last().map(String::as_str), Some("b"));
    }

    #[test]
    fn an_item_that_recorded_its_window_joins_only_that_pane() {
        let mut other = live();
        other.window_id = "@8".into();
        let mut s = vec![live(), other];
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"window\":\"@8\",\"state\":\"review\"}\n\
                 {\"slug\":\"b\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"review\"}\n",
            ),
        );
        assert_eq!(
            s[0].item_ids,
            ["b"],
            "no window recorded: every pane of the session"
        );
        assert_eq!(s[1].item_ids, ["a", "b"]);
    }

    #[test]
    fn an_item_added_by_hand_joins_the_session_it_names_by_id() {
        let mut mine = live();
        mine.session_id = "sid-9".into();
        let mut other = live();
        other.window_id = "@8".into();
        other.session_id = "sid-8".into();
        let mut s = vec![mine, other];
        with_items(
            &mut s,
            &queue::parse(
                "{\"slug\":\"h\",\"sessions\":\"sid-1 sid-9\",\"state\":\"running\"}\n\
                 {\"slug\":\"q\",\"sessions\":\"sid-9\",\"state\":\"queued\"}\n",
            ),
        );
        assert_eq!(s[0].item_ids, ["h"], "its id among the item's sessions");
        assert!(
            s[1].item_ids.is_empty(),
            "another Claude session in the same tmux session"
        );
    }

    /// A tmux name is reused, and razer has the same ones: Cancel on this session must never drop
    /// the item another session works.
    #[test]
    fn an_item_of_another_session_never_joins_by_tmux_name() {
        let mut mine = live();
        mine.session_id = "sid-9".into();
        let mut s = vec![mine, live()];
        let joined = |s: &mut Vec<Session>, rest: &str| {
            s.iter_mut().for_each(|s| s.item_ids.clear());
            let item = format!(
                "{{\"slug\":\"a\",\"session\":\"lab:dotfiles-agent-3\",\"state\":\"running\"{rest}}}\n"
            );
            with_items(s, &queue::parse(&item));
            s.iter().map(|s| !s.item_ids.is_empty()).collect::<Vec<_>>()
        };
        let here = agent_core::host::this_host();
        for (rest, want) in [
            // Another Claude session had this name before, or has it on razer.
            (r#","sessions":"sid-1""#.to_string(), [false, false]),
            (r#","host":"elsewhere""#.into(), [false, false]),
            // It worked the item first, and another machine has it now.
            (
                r#","sessions":"sid-9 sid-1","host":"elsewhere""#.into(),
                [false, false],
            ),
            // Its own: the newest id, an older id still on this name, or no id and this machine.
            (r#","sessions":"sid-1 sid-9""#.into(), [true, false]),
            (r#","sessions":"sid-9 sid-1""#.into(), [true, false]),
            (format!(r#","host":"{here}""#), [true, true]),
        ] {
            assert_eq!(joined(&mut s, &rest), want, "{rest}");
        }
    }
}
