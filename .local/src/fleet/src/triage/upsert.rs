//! The board upsert's reading and deciding, no process: the rows it reads off the board, the lead
//! of a cause group, a key's rows and twins, the closed rows it reopens, the reason a row takes, and
//! the report line. upsert_run.rs does the writes.

use super::WRITER;
use crate::board_keys::{key_cause, BOARD_KEY_ERE, BOARD_TAGS_ERE, WATCH_KEY_ERE};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};

/// One open row of a board as board-keys.sh's board_key_rows reads it: the text lowercased with its
/// leading #tags cut, the raw line, and the cause and origin of its marker (both empty unless it
/// has both).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub text: String,
    pub raw: String,
    pub cause: String,
    pub origin: String,
}

impl Row {
    /// The id that opens its marker (`<!-- id:<id>`), None for a row with none.
    pub fn id(&self) -> Option<&str> {
        let at = self.raw.find("<!-- id:")? + "<!-- id:".len();
        let id = &self.raw[at..];
        let id = &id[..id.find(' ').unwrap_or(id.len())];
        (!id.is_empty()).then_some(id)
    }

    /// Whether it is being done (`- [/]`).
    pub fn started(&self) -> bool {
        self.raw
            .trim_start_matches([' ', '\t'])
            .starts_with("- [/]")
    }

    /// Whether fleet-bench filed it with `cause`.
    pub(super) fn caused(&self, cause: &str) -> bool {
        self.cause == cause && self.origin == WRITER
    }
}

/// The value of `<k>:` in a marker, after its `<!--` or a space.
fn token(marker: &str, k: &str) -> String {
    let want = format!("{k}:");
    let mut from = 0;
    while let Some(i) = marker[from..].find(&want).map(|i| i + from) {
        let before = &marker[..i];
        if before.ends_with("<!--") || before.ends_with(' ') {
            let v = &marker[i + want.len()..];
            let v = &v[..v.find(' ').unwrap_or(v.len())];
            if !v.is_empty() {
                return v.to_string();
            }
        }
        from = i + 1;
    }
    String::new()
}

/// The rows of board_key_rows lines as bash keeps them (file, line, text, raw, cause, origin), so
/// a caller in bash hands over the board it read.
pub fn key_lines(text: &str) -> Vec<Row> {
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let at = |i: usize| f.get(i).copied().unwrap_or("").to_string();
            Row {
                text: at(2),
                raw: at(3),
                cause: at(4),
                origin: at(5),
            }
        })
        .collect()
}

/// board_key_rows of a `notes ptask <board> list --all`.
pub fn rows(list: &str) -> Vec<Row> {
    let tags = Ere::new(BOARD_TAGS_ERE);
    list.lines()
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            let at = |i: usize| f.get(i).copied().unwrap_or("");
            let raw = at(3);
            let marker = match (raw.find("<!--"), raw.rfind("-->")) {
                (Some(a), Some(b)) if b >= a => &raw[a..b + 3],
                _ => "",
            };
            let (mut cause, mut origin) = (token(marker, "cause"), token(marker, "origin"));
            if cause.is_empty() || origin.is_empty() {
                cause.clear();
                origin.clear();
            }
            Row {
                text: tags.replace(at(2), "", false),
                raw: raw.to_string(),
                cause,
                origin,
            }
        })
        .collect()
}

/// upsert_why: the priority reason (priority-reasons.tsv) of a triage row at `pri`: a firing alert at
/// #high is a firing-alert, a lesson at #low upkeep, any other red at #high a runtime fault, at
/// #normal a fault, at #low a minor fault; "" for any other priority, which the nightly pass judges.
pub fn why(key: &str, pri: &str) -> &'static str {
    match pri {
        "#high" if key.starts_with("check(alert)") => "firing-alert",
        "#low" if key.starts_with("check(lesson)") => "upkeep",
        "#high" => "runtime-fault",
        "#normal" => "fault",
        "#low" => "minor-fault",
        _ => "",
    }
}

/// triage_kind's question: whether `key` is a watch's or a firing alert's, the alarms a row below
/// #high is never reopened for (a reopen skips the intake gate, ar-10988).
pub fn alarm(key: &str) -> bool {
    Ere::new(WATCH_KEY_ERE).is_match(key) || key.starts_with("check(alert): ")
}

/// " <id> ... ", the rows `members` (board_members lines, "id TAB key") read `key` off as a group
/// member.
fn member_ids(members: &str, key: &str) -> Vec<String> {
    let k = key.to_lowercase();
    members
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, m)| *m == k)
        .map(|(id, _)| id.to_string())
        .collect()
}

/// key_rows: the open fleet-bench rows that are `key`'s, board order: the rows its cause marks, else
/// (none marked) those that record it as a member of the group they hold, so a key with a row of its
/// own never resolves to an older group row (ar-9866).
pub fn key_rows<'a>(board: &'a [Row], key: &str, members: &str) -> Vec<&'a Row> {
    let Some(c) = key_cause(key) else {
        return Vec::new();
    };
    let own: Vec<&Row> = board.iter().filter(|r| r.caused(&c)).collect();
    if !own.is_empty() {
        return own;
    }
    let ids = member_ids(members, key);
    board
        .iter()
        .filter(|r| r.origin == WRITER)
        .filter(|r| r.id().is_some_and(|id| ids.iter().any(|i| i == id)))
        .collect()
}

/// A closed fleet-bench-caused row of the board feed (upsert_closed).
#[derive(Debug, PartialEq)]
pub struct Closed {
    pub id: String,
    pub cause: String,
    pub origin: String,
}

/// A row of `board` in the feed's `profile`, on the agent lane, with an id.
fn ours(r: &Value, board: &str, profile: &str) -> bool {
    r.at("project").as_str() == Some(board)
        && r.at("owner").as_str() == Some("agent")
        && r.at("profile").as_str() == Some(profile)
        && r.at("id").as_str().is_some_and(|i| !i.is_empty())
}

/// upsert_closed: each `board` agent row of `profile` with a cause marker, closed in the feed's
/// window, newest first. A row closed before it had a cause is never reopened (ar-9808).
pub fn closed(feed: &Value, board: &str, profile: &str) -> Vec<Closed> {
    let mut done: Vec<(String, Closed)> = feed
        .at("done")
        .items()
        .iter()
        .filter(|r| ours(r, board, profile))
        .map(|r| {
            let m = r.at("marker").as_str().unwrap_or("");
            let lead = format!(" {m}");
            (
                r.at("closed").as_str().unwrap_or("").to_string(),
                Closed {
                    id: r.at("id").text(),
                    cause: scan(&lead, "cause"),
                    origin: scan(&lead, "origin"),
                },
            )
        })
        .filter(|(_, c)| !c.cause.is_empty())
        .collect();
    done.sort_by(|a, b| a.0.cmp(&b.0));
    done.into_iter().rev().map(|(_, c)| c).collect()
}

/// jq's `scan("(?:^| )<k>:([^ ]+)")[0]`, on a marker read with a space before it.
fn scan(spaced: &str, k: &str) -> String {
    let want = format!(" {k}:");
    spaced
        .match_indices(&want)
        .map(|(i, _)| {
            let v = &spaced[i + want.len()..];
            &v[..v.find(' ').unwrap_or(v.len())]
        })
        .find(|v| !v.is_empty())
        .unwrap_or("")
        .to_string()
}

/// upsert_unreasoned: "id, priority" of each open or closed agent row of `board` (`profile`) with a
/// priority and no #why/<reason>.
pub fn unreasoned(feed: &Value, board: &str, profile: &str) -> Vec<(String, String)> {
    feed.at("rows")
        .items()
        .iter()
        .chain(feed.at("done").items())
        .filter(|r| ours(r, board, profile))
        .filter(|r| *r.at("untriaged") == Value::Bool(false) && r.at("prio_why").is_null())
        .filter_map(|r| {
            let p = r.at("priority").as_str().filter(|p| !p.is_empty())?;
            Some((r.at("id").text(), p.to_string()))
        })
        .collect()
}

/// upsert_reason: " #why/<reason>" for a kept row `id` with a priority and no reason, the reason of
/// its own priority (a person may have moved it); "" for a row with one, or a priority with none.
pub fn reason(key: &str, id: &str, bare: &[(String, String)]) -> String {
    bare.iter()
        .find(|(i, _)| i == id)
        .map(|(_, p)| why(key, &format!("#{p}")))
        .filter(|r| !r.is_empty())
        .map(|r| format!(" #why/{r}"))
        .unwrap_or_default()
}

/// upsert_lead: a cause group's members ("key", "text"), its lead first: the first member whose cause
/// has an open fleet-bench row, else the first an open row records as a member, else the first with a
/// closed row, else `key`. `more` is triage_group's members, each `key 0x1e text`, joined by 0x1f.
pub fn lead(
    board: &[Row],
    closed: &[Closed],
    members_read: &str,
    key: &str,
    text: &str,
    more: &str,
) -> Vec<(String, String)> {
    let mut members = vec![(key.to_string(), text.to_string())];
    if more.is_empty() {
        return members;
    }
    let mut parts: Vec<&str> = more.split('\x1f').collect();
    if parts.last() == Some(&"") {
        parts.pop();
    }
    for m in parts {
        let (k, t) = m.split_once('\x1e').unwrap_or((m, ""));
        members.push((k.to_string(), t.to_string()));
    }
    let open = |k: &str| key_cause(k).is_some_and(|c| board.iter().any(|r| r.caused(&c)));
    let recorded = |k: &str| !key_rows(board, k, members_read).is_empty();
    let shut = |k: &str| {
        key_cause(k).is_some_and(|c| closed.iter().any(|r| r.cause == c && r.origin == WRITER))
    };
    let pick = [&open as &dyn Fn(&str) -> bool, &recorded, &shut]
        .iter()
        .find_map(|f| members.iter().find(|(k, _)| f(k)))
        .unwrap_or(&members[0])
        .clone();
    let mut out = vec![pick.clone()];
    out.extend(members.into_iter().filter(|(k, _)| *k != pick.0));
    out
}

/// One open fleet-bench row of a group's cause: its id, whether it is being done, its text.
#[derive(Debug, PartialEq)]
pub struct Twin {
    pub id: String,
    pub doing: bool,
    pub text: String,
}

/// upsert_twins: each open fleet-bench row with a member's cause, board order within a cause, the
/// lead's (the first key) first; a row is listed once, so the lead's row is never its own twin.
pub fn twins(board: &[Row], keys: &[&str], members: &str) -> Vec<Twin> {
    let mut out: Vec<Twin> = Vec::new();
    for k in keys {
        for r in key_rows(board, k, members) {
            let Some(id) = r.id() else { continue };
            let t = Twin {
                id: id.to_string(),
                doing: r.started(),
                text: r.text.clone(),
            };
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

/// What upsert_split makes of `text` given the title `propose` gave its head (up to its first
/// ", "): the title and the detail line, or None when the title no longer opens with `key`.
pub fn split(key: &str, text: &str, title: &str) -> Option<(String, String)> {
    if title.is_empty() || !title.to_lowercase().starts_with(&key.to_lowercase()) {
        return None;
    }
    let head = head(text);
    let rest = if title == head {
        let r = &text[head.len()..];
        r.strip_prefix(", ").unwrap_or(r)
    } else {
        text
    };
    Some((title.to_string(), rest.to_string()))
}

/// The text up to its first ", ".
pub fn head(text: &str) -> &str {
    &text[..text.find(", ").unwrap_or(text.len())]
}

/// Whether `rows` (board_key_rows of a human sheet) hold `cause`'s fleet-bench row started there.
pub fn started_on(rows: &[Row], cause: &str) -> bool {
    rows.iter().any(|r| r.started() && r.caused(cause))
}

/// upsert_owned's read of an exit-3 add's stderr: the id of the open row notes named.
pub fn named_row(err: &str) -> Option<String> {
    err.lines()
        .filter(|l| {
            l.starts_with("already open on ") || l.starts_with("near-duplicate of an open row on ")
        })
        .find_map(|l| {
            // sed's greedy `.*<!-- ([^>]* )?id:`: the last marker that names an id, and its last id
            l.rmatch_indices("<!-- ").find_map(|(at, _)| {
                let marker = &l[at + 5..];
                let marker = &marker[..marker.find('>').unwrap_or(marker.len())];
                marker
                    .rmatch_indices("id:")
                    .find(|(i, _)| *i == 0 || marker.as_bytes()[i - 1] == b' ')
                    .map(|(i, _)| {
                        let v = &marker[i + 3..];
                        v[..v.find(' ').unwrap_or(v.len())].to_string()
                    })
                    .filter(|v| !v.is_empty())
            })
        })
}

/// Whether a line of `rows` carries `id` in a marker (`<!-- ([^>]* )?id:<id> `).
pub fn marks(rows: &[Row], id: &str) -> bool {
    let re = Ere::new(&format!(
        "<!-- ([^>]* )?id:{} ",
        fleet_base::ere::re_quote(id)
    ));
    rows.iter().any(|r| re.is_match(&r.raw))
}

/// board_members' read of `notes board --json --id ...`: "id, key" for each detail line of a row
/// that opens with a key (BOARD_KEY_ERE, lowercased, its leading #tags and trailing spaces cut).
pub fn members(feed: &Value) -> Vec<(String, String)> {
    let (key, tags) = (Ere::new(BOARD_KEY_ERE), Ere::new(BOARD_TAGS_ERE));
    let mut out = Vec::new();
    for r in feed.at("rows").items() {
        let id = r.at("id").text();
        for d in r.at("details").items().iter().filter_map(Value::as_str) {
            let d = tags.replace(&d.to_lowercase(), "", false);
            let Some(g) = key.captures(&d) else { continue };
            let k = g
                .get(1)
                .copied()
                .flatten()
                .and_then(|(a, b)| d.get(a..b))
                .unwrap_or_default();
            out.push((id.clone(), k.trim_end_matches(' ').to_string()));
        }
    }
    out
}

/// What a board upsert did: board_upsert's UPSERT_* counts, the keys a live item or an open row
/// holds, and the keys whose write failed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub added: u32,
    pub edited: u32,
    pub reopened: u32,
    pub dropped: u32,
    pub capped: u32,
    pub owned: Vec<String>,
    pub failed: Vec<String>,
}

impl State {
    pub fn to_json(&self) -> String {
        let n = |v: u32| Value::Num(f64::from(v));
        let list = |v: &[String]| Value::Arr(v.iter().map(|s| json::text(s)).collect());
        Value::obj(vec![
            ("added", n(self.added)),
            ("edited", n(self.edited)),
            ("reopened", n(self.reopened)),
            ("dropped", n(self.dropped)),
            ("capped", n(self.capped)),
            ("owned", list(&self.owned)),
            ("failed", list(&self.failed)),
        ])
        .to_json()
    }

    /// The state `to_json` wrote; an empty text is a pass that wrote nothing (triage_act sets it so).
    pub fn parse(text: &str) -> Result<State, String> {
        if text.trim().is_empty() {
            return Ok(State::default());
        }
        let v = json::parse(text).ok_or("the upsert state is not JSON")?;
        let n = |k: &str| v.at(k).as_f64().unwrap_or(0.0) as u32;
        let list = |k: &str| v.at(k).items().iter().map(Value::text).collect();
        Ok(State {
            added: n("added"),
            edited: n("edited"),
            reopened: n("reopened"),
            dropped: n("dropped"),
            capped: n("capped"),
            owned: list("owned"),
            failed: list("failed"),
        })
    }
}

/// upsert_report's words: the lines it says, then the verdict and words of the pass's outcome;
/// `due` is the count of rows due, `more` what else the pass did, `part` a note after it, `ops` the
/// pass's failed store ops ("triage-filed failed (status 1)", `; ` between), said last and FAILED, so a
/// pass records one outcome however many steps failed (ar-12814).
pub fn report(
    s: &State,
    due: usize,
    more: &str,
    part: &str,
    ops: &str,
) -> (Vec<String>, &'static str, String) {
    let mut did = format!("{} added, {} refreshed", s.added, s.edited);
    if s.reopened > 0 {
        did += &format!(", {} reopened", s.reopened);
    }
    if s.dropped > 0 {
        did += &format!(", {} twins dropped", s.dropped);
    }
    if s.capped > 0 {
        did += &format!(", {} refused by the board's intake gate or pause", s.capped);
    }
    if !s.owned.is_empty() {
        did += &format!(", {} owned already", s.owned.len());
    }
    if !more.is_empty() {
        did += &format!(", {more}");
    }
    if !part.is_empty() {
        did += &format!("; {part}");
    }
    let mut said = vec![format!("{due} rows due: {did}")];
    let mut fails = Vec::new();
    if !s.failed.is_empty() {
        let f = format!("board write failed for {}", s.failed.join(";"));
        said.push(f.clone());
        fails.push(f);
    }
    if !ops.is_empty() {
        said.push(format!("triage: {ops}"));
        fails.push(ops.to_string());
    }
    if !fails.is_empty() {
        fails.push(did);
        return (said, "FAILED", fails.join("; "));
    }
    if s.added + s.edited + s.reopened + s.dropped == 0 && more.is_empty() {
        let words = if s.capped == 0 && s.owned.is_empty() {
            let tail = if part.is_empty() {
                String::new()
            } else {
                format!("; {part}")
            };
            format!("every row already current{tail}")
        } else {
            did
        };
        return (said, "NOOP", words);
    }
    (said, "WORKED", did)
}

/// say_rowless: the line said for a tripped watch or firing alert (`kind` not empty) with no open row
/// (`raw` empty) that no live item or row holds (`owned`), since a silent skip left a red with no
/// row, no item and no log line (ar-8684); None otherwise.
pub fn rowless(kind: &str, raw: &str, key: &str, owned: &[String]) -> Option<String> {
    (!kind.is_empty() && raw.is_empty() && !owned.iter().any(|o| o == key))
        .then(|| format!("triage: {key} has no open board row, so no red item yet"))
}
