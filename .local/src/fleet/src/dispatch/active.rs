//! Reads of the active queue items once a pass (bash-callgraph's depth 1 of settle and fill, plan
//! P128): each item's session line, and the live sessions each project class is short of its floor.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the items on stdin:
//! item-sessions --me HOST                a \x1f-joined line for each started item (settle.sh item_sessions)
//! project-gaps --mix JSON                `<gap> <projects>` for each class under its min_live (fill.sh project_gaps)

use super::op::{lines, Ops};
use fleet_base::call::{need, Call};
use fleet_base::json::{self, Value};

pub(crate) const OPS: &Ops = &[
    ("item-sessions", &["--me"], 0, item_sessions_op),
    ("project-gaps", &["--mix"], 0, project_gaps_op),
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

/// project_gaps: `<gap> <projects>` for each class of the mix whose min_live its projects' live
/// items do not reach; nothing while the mix is off. A live item is one not a job, not in review,
/// and not queued on a hold.
pub fn project_gaps(mix: &Value, items: &[Value]) -> Vec<String> {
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

/// project-gaps --mix <agent-queue mix --json>, the active items on stdin. A mix that is no JSON
/// is no gap, as jq's failure printed none.
fn project_gaps_op(c: &Call) -> Result<i32, String> {
    let mix = json::values(need(c, "--mix")?);
    let Some(mix) = mix.first() else {
        return Ok(0);
    };
    lines(project_gaps(mix, &json::values(&c.stdin_text()?)))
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
