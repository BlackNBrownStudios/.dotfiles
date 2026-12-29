//! Reads of the active queue items once a pass (the call graph's depth 1 of settle and fill, plan
//! P128): each item's session line, and the live sessions each project class is short of its floor.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the items on stdin:
//! item-sessions --me HOST                a \x1f-joined line for each started item (settle.sh item_sessions)
//! session-reused --me HOST --session S --host H --started T --sessions IDS --closing SLUG
//!                                        exit 0 when another run holds that session (settle.sh session_reused);
//!                                        with a SLUG, when an item but it may be live there (session_held)
//! slot-holder --me HOST --slug X --session S --host H
//!                                        the other item past queued on that session (reconcile.sh reap_archive)

use super::op::{lines, text_out, verdict, Ops};
use fleet_base::call::{need, Call};
use fleet_base::json::{self, Value};

pub(crate) const OPS: &Ops = &[
    ("item-sessions", &["--me"], 0, item_sessions_op),
    (
        "session-reused",
        &[
            "--me",
            "--session",
            "--host",
            "--started",
            "--sessions",
            "--closing",
        ],
        0,
        session_reused_op,
    ),
    (
        "slot-holder",
        &["--me", "--slug", "--session", "--host"],
        0,
        slot_holder_op,
    ),
];

/// A cell as jq's `join` takes it: null as nothing, a string raw, a number or boolean as JSON; an
/// array or object is jq's error, None.
fn cell(v: &Value) -> Option<String> {
    match v {
        Value::Arr(_) | Value::Obj(_) => None,
        v => Some(json::join_cell(v)),
    }
}

/// One started item's line: slug, server, session, by, project, area, state, weight, agent,
/// started, sessions and host (empty when it is `me`), joined by \x1f. None where jq errored.
fn session_line(it: &Value, me: &str) -> Option<String> {
    let empty = Value::Str(String::new());
    let (server, sess) = match it.or("session", &empty) {
        Value::Str(s) => s.split_once(':').unwrap_or(("", "")),
        _ => return None,
    };
    let host = match it.or("host", &empty) {
        h if *h == Value::Str(me.to_string()) => &empty,
        h => h,
    };
    let (light, claude) = (Value::Str("light".into()), Value::Str("claude".into()));
    let cells = [
        it.at("slug"),
        &Value::Str(server.into()),
        &Value::Str(sess.into()),
        it.or("by", &empty),
        it.at("project"),
        it.or("area", &empty),
        it.at("state"),
        it.or("weight", &light),
        it.or("agent", &claude),
        it.or("started", &empty),
        it.or("sessions", &empty),
        host,
    ];
    Some(
        cells
            .iter()
            .map(|v| cell(v))
            .collect::<Option<Vec<_>>>()?
            .join("\u{1f}"),
    )
}

/// item_sessions: a line for each active item past queued and not a job, in stdin's order. An item
/// jq could not read ends the list there, as its error did.
pub fn item_sessions(items: &[Value], me: &str) -> Vec<String> {
    let queued = Value::Str("queued".into());
    let job = Value::Str("job".into());
    let empty = Value::Str(String::new());
    items
        .iter()
        .map_while(|it| match it {
            Value::Obj(_) | Value::Null => Some(it),
            _ => None,
        })
        .filter(|it| *it.at("state") != queued && *it.or("mode", &empty) != job)
        .map_while(|it| session_line(it, me))
        .collect()
}

/// An item's text field, empty when it has none.
fn text<'a>(it: &'a Value, key: &str) -> &'a str {
    it.at(key).as_str().unwrap_or("")
}

/// Whether an item records `session` (server:name) on `host`, which is empty for `me`, as the item's
/// own `host:` of that name reads.
fn on_session(it: &Value, me: &str, session: &str, host: &str) -> bool {
    let h = text(it, "host");
    text(it, "session") == session && (if h == me { "" } else { h }) == host
}

/// session_reused: whether an item holds the session for a run other than the one that started at
/// `started` as the Claude `sessions`: one started later. An item naming one of those Claude sessions
/// is one the same live session filed itself, and still owns the PR.
///
/// A session name is a worktree slot's (dotfiles-agent-17), and a later item reuses it once the slot
/// is free, so its live pane is another item's and the reviewed item has ended. Read as live, its PR
/// got no owner: has-our-agent-dr-iridescent-spin-p3 and giggly-beaming-pixel-p12 parked
/// .dotfiles#6148 and #6169 on hp-victus, a canary took lab:dotfiles-agent-17 there, and both PRs sat
/// in conflict 6h (ar-9893). Only a review item is asked (settle.sh session_reused).
pub fn session_reused(
    items: &[Value],
    me: &str,
    session: &str,
    host: &str,
    started: &str,
    sessions: &str,
) -> bool {
    let mine: Vec<&str> = sessions.split(' ').filter(|s| !s.is_empty()).collect();
    items.iter().any(|it| {
        on_session(it, me, session, host)
            && text(it, "started") > started
            && !text(it, "sessions").split(' ').any(|s| mine.contains(&s))
    })
}

/// session_held: whether an item but `slug` may be live on the session, so closing it would end that
/// run: one running or queued (a start between its two writes, or one whose move to running failed)
/// that records it, or one started after `started`. This is the read before a close (session-reused --closing), so a stale record
/// only leaves a session open. Unlike session_reused it needs no `started` and spares no shared Claude:
/// a running item on the session is live there whatever it shares. ar-11358's handoff close ended
/// plesa-wlak-me-through-expressive-p119's run two minutes after it took lab:dotfiles-agent-56 on
/// razer-laptop (2026-12-23, ar-11491).
pub fn session_held(
    items: &[Value],
    me: &str,
    slug: &str,
    session: &str,
    host: &str,
    started: &str,
) -> bool {
    items.iter().any(|it| {
        text(it, "slug") != slug
            && on_session(it, me, session, host)
            && (matches!(text(it, "state"), "running" | "queued") || text(it, "started") > started)
    })
}

/// slot_holder: the first item but `slug`, past queued, that records the session.
pub fn slot_holder<'a>(
    items: &'a [Value],
    me: &str,
    slug: &str,
    session: &str,
    host: &str,
) -> Option<&'a str> {
    items
        .iter()
        .find(|it| {
            text(it, "slug") != slug
                && text(it, "state") != "queued"
                && on_session(it, me, session, host)
        })
        .map(|it| text(it, "slug"))
}

/// project_gaps (fill.rs reads it): `<gap> <projects>` for each class of the mix whose min_live its projects' live
/// items do not reach; nothing while the mix is off. A live item is one not a job, not in review,
/// and not queued on a hold.
pub(super) fn project_gaps(mix: &Value, items: &[Value]) -> Vec<String> {
    if *mix.at("on") != Value::Bool(true) {
        return Vec::new();
    }
    let empty = Value::Str(String::new());
    let live = |it: &&Value| {
        let state = it.at("state");
        *it.or("mode", &empty) != Value::Str("job".into())
            && *state != Value::Str("review".into())
            && (*state != Value::Str("queued".into()) || *it.at("hold") == Value::Null)
    };
    mix.at("classes")
        .items()
        .iter()
        .filter_map(|class| {
            let min = class.at("min_live").as_f64()?;
            let ps = class.at("projects").items();
            if min <= 0.0 || ps.is_empty() {
                return None;
            }
            let n = items
                .iter()
                .filter(|it| ps.contains(it.or("project", &empty)))
                .filter(live)
                .count() as f64;
            let names: Vec<String> = ps.iter().map(json::join_cell).collect();
            (min > n).then(|| format!("{} {}", json::num(min - n), names.join(" ")))
        })
        .collect()
}

/// item-sessions --me <FLEET_HOST>, the active items on stdin.
fn item_sessions_op(c: &Call) -> Result<i32, String> {
    let me = need(c, "--me")?;
    lines(item_sessions(&json::values(&c.stdin_text()?), me))
}

/// session-reused, the active items on stdin: exit 0 when the session is another run's, or with a
/// --closing slug, when an item but that one may be live on it.
fn session_reused_op(c: &Call) -> Result<i32, String> {
    let items = json::values(&c.stdin_text()?);
    let (me, session, host) = (need(c, "--me")?, need(c, "--session")?, need(c, "--host")?);
    let started = need(c, "--started")?;
    let yes = match need(c, "--closing")? {
        "" => session_reused(&items, me, session, host, started, need(c, "--sessions")?),
        slug => session_held(&items, me, slug, session, host, started),
    };
    Ok(verdict(yes))
}

/// slot-holder, the active items on stdin.
fn slot_holder_op(c: &Call) -> Result<i32, String> {
    let items = json::values(&c.stdin_text()?);
    let holder = slot_holder(
        &items,
        need(c, "--me")?,
        need(c, "--slug")?,
        need(c, "--session")?,
        need(c, "--host")?,
    );
    Ok(text_out(holder.unwrap_or("")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn items(text: &str) -> Vec<Value> {
        json::values(text)
    }

    #[test]
    fn item_sessions_lists_started_items_with_their_session_split() {
        let its = items(
            r#"{"slug":"a","session":"agent:a-1","project":"p","state":"running","by":"dispatch","host":"razer","sessions":"s1 s2"}
{"slug":"q","session":"agent:q","project":"p","state":"queued"}
{"slug":"j","project":"p","state":"running","mode":"job"}
{"slug":"r","session":"nocolon","project":"p","state":"review","weight":"heavy","agent":"codex","host":"me"}"#,
        );
        let us = '\u{1f}';
        assert_eq!(
            item_sessions(&its, "me"),
            vec![
                format!("a{us}agent{us}a-1{us}dispatch{us}p{us}{us}running{us}light{us}claude{us}{us}s1 s2{us}razer"),
                format!("r{us}{us}{us}{us}p{us}{us}review{us}heavy{us}codex{us}{us}{us}"),
            ]
        );
        // NEGATIVE CONTROL: a host that is not `me` stays, and an item jq errors on ends the list
        let its = items(
            r#"{"slug":"b","state":"running","host":"me"} "x" {"slug":"c","state":"running"}"#,
        );
        assert_eq!(
            item_sessions(&its, "other"),
            vec![format!(
                "b{us}{us}{us}{us}{us}{us}running{us}light{us}claude{us}{us}{us}me"
            )]
        );
        let its = items(r#"{"slug":["x"],"state":"running"} {"slug":"c","state":"running"}"#);
        assert!(item_sessions(&its, "").is_empty());
    }

    #[test]
    fn a_session_is_another_runs_when_a_later_item_records_it() {
        let held = |line: &str| session_reused(&items(line), "me", "lab:a-1", "", "T2", "c1 c2");
        assert!(held(
            r#"{"session":"lab:a-1","state":"running","started":"T3","host":"me"}"#
        ));
        // NEGATIVE CONTROL: a queued record, an earlier run, another session or host, and the same Claude's own item
        for line in [
            r#"{"session":"lab:a-1","state":"queued"}"#,
            r#"{"session":"lab:a-1","state":"review","started":"T1"}"#,
            r#"{"session":"lab:a-2","state":"running","started":"T3"}"#,
            r#"{"session":"lab:a-1","state":"running","started":"T3","host":"razer"}"#,
            r#"{"session":"lab:a-1","state":"running","started":"T3","sessions":"c9 c2"}"#,
        ] {
            assert!(!held(line), "{line}");
        }
    }

    #[test]
    fn a_session_is_held_by_any_running_starting_or_later_item_on_it() {
        let read =
            |line: &str, started| session_held(&items(line), "me", "mine", "lab:a-1", "", started);
        for line in [
            // an earlier start, or one sharing this item's Claude, is live there all the same
            r#"{"slug":"p","session":"lab:a-1","state":"running","started":"T1","host":"me"}"#,
            r#"{"slug":"p","session":"lab:a-1","state":"running","sessions":"c1"}"#,
            r#"{"slug":"q","session":"lab:a-1","state":"queued"}"#,
            r#"{"slug":"r","session":"lab:a-1","state":"review","started":"T3"}"#,
        ] {
            assert!(read(line, "T2"), "{line}");
        }
        // with no start of its own, any other item on the session holds it
        assert!(read(
            r#"{"slug":"r","session":"lab:a-1","state":"review","started":"T1"}"#,
            ""
        ));
        // NEGATIVE CONTROL: itself, an earlier review item, another session or host
        for line in [
            r#"{"slug":"mine","session":"lab:a-1","state":"running","started":"T3"}"#,
            r#"{"slug":"r","session":"lab:a-1","state":"review","started":"T1"}"#,
            r#"{"slug":"p","session":"lab:a-2","state":"running","started":"T3"}"#,
            r#"{"slug":"p","session":"lab:a-1","state":"running","started":"T3","host":"razer"}"#,
        ] {
            assert!(!read(line, "T2"), "{line}");
        }
    }

    #[test]
    fn slot_holder_names_another_item_past_queued_on_the_session() {
        let its = items(
            r#"{"slug":"me1","session":"lab:a-1","state":"review"}
{"slug":"q","session":"lab:a-1","state":"queued"}
{"slug":"next","session":"lab:a-1","state":"running","host":"me"}"#,
        );
        assert_eq!(slot_holder(&its, "me", "me1", "lab:a-1", ""), Some("next"));
        // NEGATIVE CONTROL: on another host nothing holds it
        assert_eq!(slot_holder(&its, "me", "me1", "lab:a-1", "razer"), None);
    }

    #[test]
    fn project_gaps_counts_live_items_against_each_class_floor() {
        let mix = parse(
            r#"{"on":true,"classes":[{"min_live":3,"projects":["a","b"]},{"min_live":1,"projects":["c"]},{"min_live":0,"projects":["d"]},{"min_live":2,"projects":[]}]}"#,
        )
        .unwrap();
        let its = items(
            r#"{"project":"a","state":"running"}
{"project":"b","state":"queued"}
{"project":"b","state":"queued","hold":"pr"}
{"project":"a","state":"review"}
{"project":"a","state":"running","mode":"job"}
{"project":"c","state":"running"}"#,
        );
        assert_eq!(project_gaps(&mix, &its), vec!["1 a b".to_string()]);
        // NEGATIVE CONTROL: a mix that is off, or no items, reads no gap or every floor
        let off = parse(r#"{"on":"yes","classes":[{"min_live":3,"projects":["a"]}]}"#).unwrap();
        assert!(project_gaps(&off, &its).is_empty());
        assert_eq!(project_gaps(&mix, &[]), vec!["3 a b", "1 c"]);
    }
}
