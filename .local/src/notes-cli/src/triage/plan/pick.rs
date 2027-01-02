//! The rows a planner pass takes: the Inbox lines triage left for the planner (`left`), or the open
//! rows a `--backfill` briefs.

use super::super::{field, line::is_session, model::jstr};
use fleet_base::ere::Ere;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

/// A line left for the planner: its lane, the board it is filed on, when, and the board whose
/// paused intake turned it away (gate_kept).
#[derive(Debug, PartialEq)]
pub(super) struct Left {
    pub owner: String,
    pub project: String,
    pub since: String,
    pub paused: Option<String>,
}

/// Every JSON value of a record or answer text, None when any does not parse (`jq -n inputs`).
pub(super) fn values(text: &str) -> Option<Vec<Value>> {
    let it = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    it.collect::<Result<_, _>>().ok()
}

/// The record's lines left for the planner (inbox-triage leave_for_plan), keyed `from<TAB>text`.
/// The newest `left` wins; a `planned` or `refused` of the same words after it takes the line
/// off, so a later pass skips it until its words change, and one before it does not count.
/// The record's order decides, never its stamps. A line a paused board turned away
/// is left out while `paused` lists that board. None when the record does not parse.
pub(super) fn left_map(record: &str, paused: &[String]) -> Option<BTreeMap<String, Left>> {
    let plan = Ere::new("^plan: lane (agent|human)(; project ([^;]+))?");
    let pause = Ere::new("^paused: ([^:]+):");
    let mut left = BTreeMap::<String, Left>::new();
    for r in values(record)? {
        let (action, why) = (field(&r, "action"), field(&r, "why"));
        let Some(text) = r.get("text").and_then(Value::as_str) else {
            continue;
        };
        let k = format!("{}\t{text}", field(&r, "from"));
        match action {
            "planned" | "refused" => {
                left.remove(&k);
            }
            "left" if why.starts_with("paused: ") => {
                if let Some(l) = left.get_mut(&k) {
                    let p = pause.group(why, 1);
                    l.paused = (!p.is_empty()).then_some(p);
                }
            }
            "left" if why.starts_with("plan: ") => {
                let (lane, p) = (plan.group(why, 1), plan.group(why, 3));
                let owner = if lane.is_empty() {
                    "human".into()
                } else {
                    lane
                };
                let project = if p.is_empty() {
                    field(&r, "from").into()
                } else {
                    p
                };
                let since = jstr(r.get("ts"));
                let paused = None;
                left.insert(
                    k,
                    Left {
                        owner,
                        project,
                        since,
                        paused,
                    },
                );
            }
            _ => {}
        }
    }
    left.retain(|_, l| l.paused.as_ref().is_none_or(|p| !paused.contains(p)));
    Some(left)
}

/// The projects whose Inbox holds a line of `left`: the board's projects with an Inbox count, sorted.
pub(super) fn left_projects(left: &BTreeMap<String, Left>, board: &Value) -> Vec<String> {
    let from: HashSet<&str> = left.keys().filter_map(|k| k.split('\t').next()).collect();
    let ps = board["projects"].as_array().into_iter().flatten();
    let held = |r: &&Value| r["inbox"].as_f64().is_some_and(|n| n > 0.0);
    let mut out: Vec<String> = ps
        .filter(held)
        .map(|r| field(r, "project").to_string())
        .collect();
    out.retain(|p| from.contains(p.as_str()));
    out.sort();
    out.dedup();
    out
}

/// The Inbox lines of `from` (`ptask inbox --json`) left for the planner, as rows: {project, from,
/// owner, text, raw, details, since, requested, hold}. A line with no #from/ is the person's want
/// (requested); hold when they typed #plan and no #go. `only` keeps one board's or Inbox's lines.
pub(super) fn waiting_of(
    left: &BTreeMap<String, Left>,
    from: &str,
    inbox: &Value,
    only: &str,
) -> Vec<Value> {
    let word = |w: &str| Ere::icase(&format!("(^|[[:space:]]){w}([[:space:]]|$)"));
    let (plan, go) = (word("#plan"), word("#go"));
    let mut out = Vec::new();
    for i in inbox.as_array().into_iter().flatten() {
        let text = field(i, "text");
        let Some(l) = left.get(&format!("{from}\t{text}")) else {
            continue;
        };
        if !only.is_empty() && l.project != only && from != only {
            continue;
        }
        let requested = !is_session(text);
        let hold = requested && plan.is_match(text) && !go.is_match(text);
        let details = i
            .get("details")
            .filter(|d| !d.is_null())
            .cloned()
            .unwrap_or(json!([]));
        out.push(json!({"project": l.project, "from": from, "owner": l.owner, "text": text,
            "raw": i.get("raw"), "details": details, "since": l.since, "requested": requested, "hold": hold}));
    }
    out
}

/// The rows of every waiting Inbox, oldest first (a stable sort, as jq's `sort_by`).
pub(super) fn by_since(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by(|a, b| field(a, "since").cmp(field(b, "since")));
    rows
}

/// A row's detail lines as `<count>/<length>`: a backfill refusal carries it, so a row given more
/// detail lines is briefed again.
pub(super) fn sig(row: &Value) -> String {
    let d: Vec<String> = row["details"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| jstr(Some(v)))
        .collect();
    format!("{}/{}", d.len(), d.join("\n").chars().count())
}

/// The rows the record's backfill refusals name, as `project<TAB>words<TAB>sig`; none when any
/// record line does not parse.
pub(super) fn seen(record: &str) -> HashSet<String> {
    let re = Ere::new(r"^backfill: .* \(details ([0-9]+/[0-9]+)\)$");
    let refused = |r: &&Value| field(r, "action") == "refused" && re.is_match(field(r, "why"));
    let key = |r: &Value| {
        format!(
            "{}\t{}\t{}",
            field(r, "from"),
            field(r, "text"),
            re.group(field(r, "why"), 1)
        )
    };
    values(record)
        .unwrap_or_default()
        .iter()
        .filter(refused)
        .map(key)
        .collect()
}

/// `--backfill`: the open agent rows the feed marks `unbriefed`, those aimed at a later release
/// too, with no #plan and not refused with these details, board by board, each board's
/// open-version rows first (so `--max` spends its calls on rows dispatch can take now), oldest first.
pub(super) fn backfill_rows(board: &Value, only: &str, seen: &HashSet<String>) -> Vec<Value> {
    let plan = Ere::icase("(^| )#plan( |$)");
    let tagged = |key: &str, later: bool| {
        let rows = board[key].as_array().into_iter().flatten().cloned();
        rows.map(move |mut r| {
            r["aimed_later"] = later.into();
            r
        })
    };
    let take = |r: &Value| {
        field(r, "state") == "open"
            && !r["id"].is_null()
            && r["unbriefed"] == true
            && !plan.is_match(field(r, "text"))
            && (only.is_empty() || field(r, "project") == only)
            && !seen.contains(&format!(
                "{}\t{}\t{}",
                field(r, "project"),
                field(r, "text"),
                sig(r)
            ))
    };
    let mut rows: Vec<Value> = tagged("rows", false)
        .chain(tagged("later", true))
        .filter(take)
        .collect();
    rows.iter_mut().for_each(|r| r["hold"] = false.into());
    let key = |r: &Value| {
        (
            field(r, "project").to_string(),
            r["aimed_later"] == true,
            field(r, "since").to_string(),
        )
    };
    rows.sort_by_key(key);
    rows
}

/// The boards `notes projects --switches` lists with intake paused.
pub(super) fn paused_boards(switches: &str) -> Vec<String> {
    let paused = |l: &str| {
        let f: Vec<&str> = l.split('\t').collect();
        (f.len() > 2 && f[1] == "intake" && f[2] == "paused").then(|| f[0].to_string())
    };
    switches.lines().filter_map(paused).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(lines: &[Value]) -> String {
        lines.iter().map(|l| format!("{l}\n")).collect()
    }

    fn left(a: &str, why: &str, ts: &str) -> Value {
        json!({"action": a, "from": "scratch", "why": why, "ts": ts, "text": "a brand kit"})
    }

    const LANE: &str = "plan: lane agent; needs a plan";

    #[test]
    fn a_refusal_before_left_does_not_hold_the_line_and_one_after_does() {
        let before = rec(&[left("refused", "x", "2"), left("left", LANE, "1")]);
        let m = left_map(&before, &[]).unwrap();
        assert_eq!(m["scratch\ta brand kit"].owner, "agent");
        assert_eq!(m["scratch\ta brand kit"].since, "1");
        let after = rec(&[left("left", LANE, "1"), left("refused", "x", "0")]);
        assert!(left_map(&after, &[]).unwrap().is_empty());
    }

    #[test]
    fn planned_takes_the_line_off_and_a_later_left_restores_it() {
        let r = [left("left", LANE, "1"), left("planned", "p", "2")];
        assert!(left_map(&rec(&r), &[]).unwrap().is_empty());
        let r = [
            r[0].clone(),
            r[1].clone(),
            left("left", "plan: lane human; project home-config", "3"),
        ];
        let m = left_map(&rec(&r), &[]).unwrap();
        let want = Left {
            owner: "human".into(),
            project: "home-config".into(),
            since: "3".into(),
            paused: None,
        };
        assert_eq!(m["scratch\ta brand kit"], want);
        assert!(left_map("not json\n", &[]).is_none());
    }

    #[test]
    fn a_paused_board_holds_its_line_only_while_the_switch_says_paused() {
        let r = rec(&[
            left("left", LANE, "1"),
            left("left", "paused: home-config: is paused for intake", "2"),
        ]);
        let paused = paused_boards("home-config\tintake\tpaused\nscratch\tdispatch\toff\n");
        assert_eq!(paused, ["home-config"]);
        assert!(left_map(&r, &paused).unwrap().is_empty());
        assert_eq!(left_map(&r, &["other".into()]).unwrap().len(), 1);
        assert_eq!(
            left_map(&r, &paused_boards("home-config\tdispatch\tpaused\n"))
                .unwrap()
                .len(),
            1
        );
        // A pause with no line left before it records nothing.
        let r = rec(&[left("left", "paused: home-config: x", "2")]);
        assert!(left_map(&r, &paused).unwrap().is_empty());
    }

    #[test]
    fn waiting_lines_read_the_lane_the_want_and_the_hold() {
        let m = left_map(&rec(&[left("left", LANE, "1")]), &[]).unwrap();
        let board =
            json!({"projects": [{"project": "scratch", "inbox": 2}, {"project": "x", "inbox": 3}]});
        assert_eq!(left_projects(&m, &board), ["scratch"]);
        let inbox = json!([{"text": "a brand kit", "raw": "- a brand kit"}, {"text": "other", "raw": "- other"}]);
        let w = waiting_of(&m, "scratch", &inbox, "");
        assert_eq!(w.len(), 1);
        assert_eq!(
            (w[0]["owner"].as_str(), w[0]["requested"].as_bool()),
            (Some("agent"), Some(true))
        );
        assert_eq!(
            (w[0]["hold"].as_bool(), w[0]["details"].clone()),
            (Some(false), json!([]))
        );
        assert!(waiting_of(&m, "scratch", &inbox, "other").is_empty());
        let m = left_map(
            &rec(&[json!({"action": "left", "from": "s", "why": LANE, "text": "x #PLAN"})]),
            &[],
        )
        .unwrap();
        let held = waiting_of(
            &m,
            "s",
            &json!([{"text": "x #PLAN", "raw": "- x #PLAN"}]),
            "",
        );
        assert_eq!(held[0]["hold"], true);
        let ordered = by_since(vec![
            json!({"since": "2", "n": 1}),
            json!({"since": "1"}),
            json!({"since": "2", "n": 2}),
        ]);
        assert_eq!(
            (ordered[0]["since"].clone(), ordered[2]["n"].clone()),
            (json!("1"), json!(2))
        );
    }

    #[test]
    fn backfill_takes_open_version_rows_first_and_skips_a_refused_signature() {
        let row = |id: &str, since: &str| json!({"id": id, "project": "scratch", "state": "open", "unbriefed": true, "text": id, "since": since, "details": ["a"]});
        let board = json!({"rows": [row("sc-1", "1"), row("sc-3", "3"), json!({"id": "sc-4", "state": "open", "unbriefed": true, "text": "x #plan"})],
            "later": [row("sc-2", "2")]});
        let ids = |rows: Vec<Value>| {
            rows.iter()
                .map(|r| field(r, "id").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(backfill_rows(&board, "", &HashSet::new())),
            ["sc-1", "sc-3", "sc-2"]
        );
        let mut record = rec(&[
            json!({"action": "refused", "from": "scratch", "text": "sc-1", "why": "backfill: needs info: x (details 1/1)"}),
        ]);
        for _ in 0..4000 {
            record.push_str("{\"action\":\"planned\",\"from\":\"scratch\",\"text\":\"y\"}\n");
        }
        assert_eq!(
            ids(backfill_rows(&board, "", &seen(&record))),
            ["sc-3", "sc-2"]
        );
        assert!(seen("bad\n").is_empty());
        assert!(backfill_rows(&board, "other", &HashSet::new()).is_empty());
        assert_eq!(sig(&json!({"details": ["ab", "c"]})), "2/4");
    }

    #[test]
    fn a_left_line_keeps_its_pause_details_and_inbox() {
        // a left for another reason says nothing of the pause
        let r = rec(&[
            left("left", LANE, "1"),
            left("left", "paused: home-config: x", "2"),
            left("left", "dup of sc-1", "3"),
        ]);
        assert!(left_map(&r, &["home-config".into()]).unwrap().is_empty());
        let m = left_map(&r, &[]).unwrap();
        let board = json!({"projects": [{"project": "scratch", "inbox": 0}]});
        assert!(left_projects(&m, &board).is_empty(), "an empty Inbox");
        let inbox = json!([{"text": "a brand kit", "raw": "- a", "details": ["goal: g"]}]);
        let w = waiting_of(&m, "scratch", &inbox, "");
        assert_eq!(w[0]["details"], json!(["goal: g"]));
        assert!(paused_boards("scratch\tintake\n").is_empty());
    }
}
