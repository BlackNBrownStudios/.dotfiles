//! A red's family and the texts triage keeps about it, with no reads: which items are a cause's or its alert's
//! family, the closes a red came back after (backs), the owner a loop got, the final try, a pass's row groups,
//! the open row an alert's new label joins, the row a key is filed on, the live items that hold a row, and the
//! spent, held and reds files' lines.
//! promote_run reads the queue, the board and the asks and hands them here.

use super::upsert::Row;
use super::WRITER;
use crate::bench::findings_text::field as col;
use crate::bench::native::reds;
use agent_core::sheet_rows::row_id;
use fleet_base::clock::jq_epoch;
use fleet_base::json::{self, Value};
use fleet_store::board_keys::key_cause;
use std::collections::{HashMap, HashSet};

/// The title prefix of a firing alert's red.
pub(super) const ALERT: &str = "check(alert): ";

/// triage_queues: an agent route, or a tripped watch on any route but a human's, gets an item.
pub(super) fn queues(watch: bool, route: &str) -> bool {
    route == "agent" || (watch && !route.starts_with("human:"))
}

/// triage_kind: " watch" for a tripped watch's red, " alert" for a firing alert's, else "".
pub(super) fn kind(watch: bool, key: &str) -> &'static str {
    if watch {
        " watch"
    } else if key.starts_with(ALERT) {
        " alert"
    } else {
        ""
    }
}

/// An alert key's first word after `check(alert): ` (its alert name), None for any other key.
pub(super) fn alert_name(key: &str) -> Option<&str> {
    let w = key.strip_prefix(ALERT)?;
    Some(&w[..w.find(' ').unwrap_or(w.len())])
}

/// `^check\(alert\): ([^ ]+) ([^ ]+)`: an alert title's name and label.
fn alert_of(s: &str) -> Option<(&str, &str)> {
    let w = s.strip_prefix(ALERT)?;
    let (n, rest) = w.split_once(' ')?;
    let i = &rest[..rest.find(' ').unwrap_or(rest.len())];
    (!n.is_empty() && !i.is_empty()).then_some((n, i))
}

/// `.k // ""` as jq reads a string: null and false are "".
fn text<'a>(i: &'a Value, k: &str) -> &'a str {
    i.str_at(k)
}

/// family_items: the cause's items (tagged `cause:<cause>`) plus, for an alert key, the items of its alert
/// name whose label is its own or one in `firing` (`<name> <label>`), every label when `firing` is None. An
/// alert's other labels count only while they fire with it (ar-10125).
pub(super) fn family<'a>(
    items: &'a Value,
    cause: &str,
    key: &str,
    firing: Option<&[String]>,
) -> Vec<&'a Value> {
    let c = format!(" cause:{cause} ");
    let k = alert_of(key);
    items
        .items()
        .iter()
        .filter(|i| {
            format!(" {} ", text(i, "tags")).contains(&c)
                || k.is_some_and(|(kn, ki)| {
                    let t = i.or("title", i.at("task"));
                    alert_of(t.as_str().unwrap_or("")).is_some_and(|(mn, mi)| {
                        mn == kn
                            && (firing.is_none()
                                || mi == ki
                                || firing
                                    .is_some_and(|f| f.iter().any(|a| *a == format!("{mn} {mi}"))))
                    })
                })
        })
        .collect()
}

/// One close a red came back after: its slug, its fix (a merged PR, else `-`) and when it finished.
#[derive(Debug, PartialEq)]
pub(super) struct Back {
    pub slug: String,
    pub fix: String,
    pub finished: String,
}

/// A field as jq's `@tsv` writes it.
pub(super) fn cell(v: &Value) -> String {
    json::tsv_cell(v).unwrap_or_default()
}

/// cause_backs: the family's items that closed ok at or after `since` and before `trip`, oldest first; a PR
/// several items record is one fix, at its oldest.
pub(super) fn backs(
    items: &Value,
    cause: &str,
    key: &str,
    firing: Option<&[String]>,
    trip: i64,
    since: i64,
) -> Vec<Back> {
    let mut closed: Vec<(i64, &Value)> = family(items, cause, key, firing)
        .into_iter()
        .map(|i| (jq_epoch(text(i, "finished")).unwrap_or(0), i))
        .filter(|(f, i)| {
            text(i, "state") == "done" && text(i, "status") == "ok" && *f >= since && *f < trip
        })
        .collect();
    closed.sort_by_key(|(f, _)| *f);
    let mut out: Vec<Back> = Vec::new();
    for (_, i) in closed {
        let present = |k: &str| i.at(k).truthy() && i.at(k).as_str() != Some("");
        let fix = if present("merged") && present("pr") {
            cell(i.at("pr"))
        } else {
            "-".into()
        };
        if fix != "-" && out.iter().any(|b| b.fix == fix) {
            continue;
        }
        out.push(Back {
            slug: cell(i.at("slug")),
            fix,
            finished: cell(i.at("finished")),
        });
    }
    out
}

/// `[.note, .cancel_why]`, those set and not empty, space-joined.
fn note(i: &Value) -> String {
    ["note", "cancel_why"]
        .iter()
        .filter_map(|k| i.at(k).as_str().filter(|s| !s.is_empty()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// gsub("[\t\n\r]+"; " ").
fn one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for ch in s.chars() {
        if matches!(ch, '\t' | '\n' | '\r') {
            if !gap {
                out.push(' ');
            }
            gap = true;
        } else {
            out.push(ch);
            gap = false;
        }
    }
    out
}

/// A loop's owner: the family's newest item tagged `cause`, how many it has, and what it found.
#[derive(Debug, PartialEq)]
pub(super) struct Owner {
    pub slug: String,
    pub state: String,
    pub found: String,
    pub status: String,
    pub n: usize,
}

/// loop_owner: the newest (by queued) family item tagged `cause`; None when the family has none.
pub(super) fn loop_owner(
    items: &Value,
    cause: &str,
    key: &str,
    firing: Option<&[String]>,
) -> Option<Owner> {
    let mut own: Vec<&Value> = family(items, cause, key, firing)
        .into_iter()
        .filter(|i| crate::bench::reds::tagged(i, "cause").unwrap_or(false))
        .collect();
    own.sort_by_key(|i| jq_epoch(text(i, "queued")).unwrap_or(0));
    let n = own.len();
    let last = own.last()?;
    Some(Owner {
        slug: cell(last.at("slug")),
        state: cell(last.at("state")),
        found: one_line(&note(last)).chars().take(600).collect(),
        status: cell(last.at("status")),
        n,
    })
}

/// A cause's final try: its slug, the `capability: <key>` keys its note names, and what it found.
#[derive(Debug, PartialEq)]
pub(super) struct Final {
    pub slug: String,
    pub keys: String,
    pub found: String,
}

/// Each `capability: <key>` in `f` at its start or after a character outside `[A-Za-z0-9_-]`.
fn capability_keys(f: &str) -> Vec<&str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = f[from..].find("capability:").map(|a| a + from) {
        from = at + "capability:".len();
        let before = f[..at].chars().next_back();
        if before.is_some_and(|c| word(c) || c == '_') {
            continue;
        }
        let rest = f[from..].trim_start_matches(' ');
        let k = &rest[..rest.find(|c: char| !word(c)).unwrap_or(rest.len())];
        if !k.is_empty() {
            out.push(k);
        }
    }
    out
}

/// cause_final: the newest of `tried` tagged `final`.
pub(super) fn final_of(tried: &[&Value]) -> Option<Final> {
    let last = tried
        .iter()
        .rev()
        .find(|i| crate::bench::reds::tagged(i, "final").unwrap_or(false))?;
    let f = note(last);
    Some(Final {
        slug: cell(last.at("slug")),
        keys: capability_keys(&f).join(" "),
        found: one_line(&f).replace("; ", ", "),
    })
}

/// The tries' slugs, comma-joined (cause_slugs).
pub(super) fn slugs(tried: &[&Value]) -> String {
    tried
        .iter()
        .map(|i| i.at("slug").text())
        .collect::<Vec<_>>()
        .join(",")
}

/// The `#urgent` to `#low` rank triage_group raises a group's priority by.
fn rank(p: &str) -> u8 {
    match p {
        "#urgent" => 4,
        "#high" => 3,
        "#normal" => 2,
        "#low" => 1,
        _ => 0,
    }
}

/// The lines awk reads of a here-string's text: none for empty text, else each line, the one newline at its
/// end no line of its own.
fn records(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect()
}

/// The group of each of a pass's `rows`, as the number of the group's first row. Rows that share a route cause
/// (column 5; `-` or empty is none) are one fault, and so is one alert name on every label it fires on: 16 bots'
/// TraderWatchBotBlind opened 16 sessions for one cause (ar-13569).
pub(super) fn groups(rows: &[&str]) -> Vec<usize> {
    let mut of: Vec<usize> = Vec::new();
    let mut by: HashMap<String, usize> = HashMap::new();
    for (n, line) in rows.iter().enumerate() {
        let f = cols(line);
        let mut marks: Vec<String> = Vec::new();
        if !matches!(col(&f, 4), "" | "-") {
            marks.push(format!("cause {}", col(&f, 4)));
        }
        if let Some(a) = alert_name(col(&f, 0)) {
            marks.push(format!("alert {a}"));
        }
        let met: Vec<usize> = marks.iter().filter_map(|m| by.get(m).copied()).collect();
        let g = met.iter().copied().min().unwrap_or(n);
        // a row whose cause and alert name are in two groups makes them one
        for old in of.iter_mut().chain(by.values_mut()) {
            if met.contains(old) {
                *old = g;
            }
        }
        by.extend(marks.into_iter().map(|m| (m, g)));
        of.push(g);
    }
    of
}

/// triage_group: one board_upsert line a group (`key TAB text TAB priority TAB route TAB members`): its first
/// row leads, the priority is the group's highest, the route the lead's, and members each other row as
/// `key \036 text`, joined by \037.
pub(super) fn group(rows: &str) -> String {
    struct G {
        id: usize,
        lead: String,
        pri: String,
        route: String,
        more: String,
    }
    let mut out: Vec<G> = Vec::new();
    let rows = records(rows);
    for (line, id) in rows.iter().zip(groups(&rows)) {
        let f = cols(line);
        let at = |i: usize| col(&f, i);
        match out.iter_mut().find(|g| g.id == id) {
            None => out.push(G {
                id,
                lead: format!("{}\t{}", at(0), at(1)),
                pri: at(2).to_string(),
                route: at(3).to_string(),
                more: String::new(),
            }),
            Some(g) => {
                if !g.more.is_empty() {
                    g.more.push('\u{1f}');
                }
                g.more += &format!("{}\u{1e}{}", at(0), at(1));
                if rank(at(2)) > rank(&g.pri) {
                    g.pri = at(2).to_string();
                }
            }
        }
    }
    out.iter()
        .map(|g| format!("{}\t{}\t{}\t{}\n", g.lead, g.pri, g.route, g.more))
        .collect()
}

/// The member lines (`id TAB key`) that put each alert of `rows` with no open row of its own, and on no row's
/// members, on the open agent row its alert name already has: a label that starts firing later joins that row, so
/// the item in hand there holds it back.
pub(super) fn joins(board: &[(String, Row)], members: &str, rows: &str) -> String {
    let ours = || {
        board
            .iter()
            .filter(|(lane, r)| lane == "agent" && r.origin == WRITER)
            .map(|(_, r)| r)
    };
    let mut open: HashMap<String, String> = HashMap::new();
    for r in ours() {
        let key = reds::cause_key(&r.cause).unwrap_or_default().to_lowercase();
        if let (Some(a), Some(id)) = (alert_name(&key), r.id()) {
            open.entry(a.to_string()).or_insert(id);
        }
    }
    let mut out = String::new();
    for line in records(rows) {
        let key = col(&cols(line), 0).to_lowercase();
        let Some(id) = alert_name(&key).and_then(|a| open.get(a)) else {
            continue;
        };
        let own = key_cause(&key).is_some_and(|c| ours().any(|r| r.cause == c));
        let member = members
            .lines()
            .any(|l| l.split_once('\t').is_some_and(|(_, k)| k == key));
        if !own && !member {
            out += &format!("{id}\t{key}\n");
        }
    }
    out
}

/// key_row_id: the id of the first open row fleet-bench filed with the key's cause.
pub(super) fn key_row_id(rows: &[Row], key: &str) -> Option<String> {
    let c = key_cause(key)?;
    rows.iter()
        .filter(|r| r.cause == c && r.origin == WRITER)
        .find_map(Row::id)
}

/// The live items (not done) that hold the row its id names (`.row` that id or ending `:<id>`); None when the
/// row names no id.
fn holders<'a>(items: &'a Value, raw: &str) -> Option<Vec<&'a Value>> {
    let id = row_id(raw)?;
    let tail = format!(":{id}");
    Some(
        items
            .items()
            .iter()
            .filter(|i| {
                let row = text(i, "row");
                text(i, "state") != "done" && (row == id || row.ends_with(&tail))
            })
            .collect(),
    )
}

/// row_in_hand: a live item holds the row, or the row names no id. A `[/]` row no item holds is orphaned, so
/// triage queues it again (ar-4654).
pub(super) fn in_hand(items: &Value, raw: &str) -> bool {
    holders(items, raw).is_none_or(|h| !h.is_empty())
}

/// The slugs of the items that hold the row when no run of any has started; none when one has, so its work is
/// never dropped. A requeued item is queued again but ran (`first_started`).
pub(super) fn unstarted(items: &Value, raw: &str) -> Vec<String> {
    let held = holders(items, raw).unwrap_or_default();
    let waits = |i: &&Value| text(i, "state") == "queued" && text(i, "first_started").is_empty();
    if !held.iter().all(waits) {
        return Vec::new();
    }
    held.iter().map(|i| text(i, "slug").to_string()).collect()
}

/// A field of `agent-ask show`: the rest of its first `<name>: ` line.
pub(super) fn field<'a>(show: &'a str, name: &str) -> Option<&'a str> {
    let p = format!("{name}: ");
    show.lines().find_map(|l| l.strip_prefix(p.as_str()))
}

/// The words `[A-Za-z0-9]+(-[A-Za-z0-9]+)*` of `s`, sorted and unique.
pub(super) fn words(s: &str) -> Vec<String> {
    let b = s.as_bytes();
    let al = |i: usize| b.get(i).is_some_and(u8::is_ascii_alphanumeric);
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !al(i) {
            i += 1;
            continue;
        }
        let start = i;
        loop {
            while al(i) {
                i += 1;
            }
            if b.get(i) == Some(&b'-') && al(i + 1) {
                i += 1;
            } else {
                break;
            }
        }
        out.push(s[start..i].to_string());
    }
    out.sort();
    out.dedup();
    out
}

/// A word that may be an ask id: six letters or digits, a capital or a digit among them.
pub(super) fn ask_like(w: &str) -> bool {
    w.len() == 6
        && w.bytes().all(|c| c.is_ascii_alphanumeric())
        && w.bytes()
            .any(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// An ask id: letters and digits only.
pub(super) fn ask_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// The tab fields of a file line, awk -F'\t' style.
fn cols(l: &str) -> Vec<&str> {
    l.split('\t').collect()
}

/// The ask recorded for `cause` in a spent (column 3) or held (column 2) file's text.
pub(super) fn recorded(file: &str, cause: &str, at: usize) -> String {
    file.lines()
        .map(cols)
        .find(|f| col(f, 0) == cause && !col(f, at).is_empty())
        .map_or_else(String::new, |f| col(&f, at).to_string())
}

/// A cause that left the spent set with its ask: `(cause, ask, kept)`, kept when a cause still spent carries
/// the same ask (one family's reds share one).
pub(super) fn left(spent: &str, old: &str) -> Vec<(String, String, bool)> {
    let now: Vec<Vec<&str>> = spent.lines().filter(|l| !l.is_empty()).map(cols).collect();
    let causes: HashSet<&str> = now.iter().map(|f| col(f, 0)).collect();
    let kept: HashSet<&str> = now
        .iter()
        .map(|f| col(f, 2))
        .filter(|a| !a.is_empty())
        .collect();
    old.lines()
        .map(cols)
        .filter(|f| !col(f, 2).is_empty() && !causes.contains(col(f, 0)))
        .map(|f| {
            (
                col(&f, 0).to_string(),
                col(&f, 2).to_string(),
                kept.contains(col(&f, 2)),
            )
        })
        .collect()
}

/// TRIAGE_HELD_FILE's new text: each cause that left with an ask, stamped `now`, then the old lines of a
/// cause neither spent nor leaving now and stamped at or after `cut`.
pub(super) fn held_text(
    spent: &str,
    left: &[(String, String, bool)],
    old: &str,
    now: i64,
    cut: i64,
) -> String {
    let mut out: String = left
        .iter()
        .filter(|(_, a, _)| !a.is_empty())
        .map(|(c, a, _)| format!("{c}\t{a}\t{now}\n"))
        .collect();
    let drop: HashSet<&str> = spent
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| col(&cols(l), 0))
        .chain(left.iter().map(|(c, _, _)| c.as_str()))
        .collect();
    for l in old.lines() {
        let f = cols(l);
        let at = col(&f, 2);
        let recent = match at.trim().parse::<i64>() {
            Ok(t) if !at.trim().is_empty() => t >= cut,
            _ => at >= cut.to_string().as_str(),
        };
        if !drop.contains(col(&f, 0)) && recent {
            out += l;
            out.push('\n');
        }
    }
    out
}

/// TRIAGE_SPENT_FILE's new text: one line a cause (`cause TAB key TAB ask TAB keys`), keys every key of the
/// cause in the routed rows (column 1 where column 5 is the cause), \037 between them, else its own key.
pub(super) fn spent_text(spent: &str, routed: &str) -> String {
    let mut keys: Vec<(String, Vec<String>)> = Vec::new();
    for f in routed.lines().map(cols) {
        let (k, c) = (col(&f, 0), col(&f, 4));
        if c.is_empty() || c == "-" {
            continue;
        }
        match keys.iter_mut().find(|(x, _)| x == c) {
            Some((_, ks)) if !ks.iter().any(|x| x == k) => ks.push(k.to_string()),
            Some(_) => {}
            None => keys.push((c.to_string(), vec![k.to_string()])),
        }
    }
    let mut seen = HashSet::new();
    let mut out = String::new();
    for f in spent.lines().filter(|l| !l.is_empty()).map(cols) {
        if !seen.insert(col(&f, 0)) {
            continue;
        }
        let all = keys
            .iter()
            .find(|(c, _)| c == col(&f, 0))
            .map_or_else(|| col(&f, 1).to_string(), |(_, ks)| ks.join("\u{1f}"));
        out += &format!("{}\t{}\t{}\t{all}\n", col(&f, 0), col(&f, 1), col(&f, 2));
    }
    out
}

/// TRIAGE_REDS_FILE's text: `cut -f1,3` of the routed rows, each row's key and priority.
pub(super) fn reds_text(routed: &str) -> String {
    routed
        .split('\n')
        .map(|l| {
            let f = cols(l);
            match f.len() {
                1 => format!("{l}\n"),
                2 => format!("{}\n", f[0]),
                _ => format!("{}\t{}\n", f[0], f[2]),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_family_takes_its_alerts_labels_only_while_they_fire_with_it() {
        let items = v(
            r#"[{"slug":"a","tags":"red cause:c1"},{"slug":"b","title":"check(alert): Disk h1 firing"},
            {"slug":"c","title":"check(alert): Disk h2 firing"},{"slug":"d","title":"check(alert): Cpu h1 firing"}]"#,
        );
        let slugs = |f: Option<&[String]>| {
            family(&items, "c1", "check(alert): Disk h1 firing", f)
                .iter()
                .map(|i| i.str_at("slug").to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(slugs(Some(&[])), ["a", "b"]);
        assert_eq!(slugs(Some(&["Disk h2".into()])), ["a", "b", "c"]);
        assert_eq!(slugs(None), ["a", "b", "c"]);
        assert_eq!(family(&items, "c1", "fix(x): y", None).len(), 1);
    }

    #[test]
    fn backs_are_the_ok_closes_before_the_trip_one_a_pr() {
        let items = v(
            r#"[{"slug":"a","tags":"cause:c","state":"done","status":"ok","finished":"1970-01-01T00:05:00Z","merged":"x","pr":"o/r#5"},
            {"slug":"b","tags":"cause:c","state":"done","status":"ok","finished":"1970-01-01T00:03:20Z","merged":"x","pr":"o/r#5"},
            {"slug":"c","tags":"cause:c","state":"done","status":"ok","finished":"1970-01-01T00:04:10Z"},
            {"slug":"d","tags":"cause:c","state":"done","status":"failed","finished":"1970-01-01T00:04:20Z"},
            {"slug":"e","tags":"cause:c","state":"done","status":"ok","finished":"1970-01-01T00:15:00Z"}]"#,
        );
        let b = backs(&items, "c", "", None, 500, 1);
        let got: Vec<(&str, &str)> = b
            .iter()
            .map(|b| (b.slug.as_str(), b.fix.as_str()))
            .collect();
        assert_eq!(got, [("b", "o/r#5"), ("c", "-")]);
    }

    #[test]
    fn the_final_try_names_its_capability_keys_on_one_line() {
        let items = v(
            r#"[{"slug":"a","tags":"final","note":"needs capability: sudo-workstation;\tthen x","cancel_why":"xcapability: no"}]"#,
        );
        let tried: Vec<&Value> = items.items().iter().collect();
        let f = final_of(&tried).unwrap();
        assert_eq!(f.keys, "sudo-workstation");
        assert_eq!(
            f.found,
            "needs capability: sudo-workstation, then x xcapability: no"
        );
    }

    #[test]
    fn a_group_is_led_by_its_first_row_at_its_highest_priority() {
        let rows = "k1\tt1\t#normal\tagent\tc\nk2\tt2\t#high\thuman:x\tc\nk3\tt3\t#low\t-\t-\n";
        assert_eq!(
            group(rows),
            "k1\tt1\t#high\tagent\tk2\u{1e}t2\nk3\tt3\t#low\t-\t\n"
        );
        assert_eq!(group(""), "");
    }

    #[test]
    fn one_alert_name_is_one_group_on_every_label_and_cause() {
        let rows = [
            "check(alert): Disk h1\tt\t#low\tagent\tc1",
            "check(alert): Cpu h1\tt\t#low\tagent\tc2",
            "check(alert): Disk h2\tt\t#high\tagent\tc3",
            "fix(unit): x\tt\t#low\tagent\tc3",
            "fix(unit): y\tt\t#low\tagent\t-",
            "fix(unit): z\tt\t#low\tagent\t-",
        ];
        assert_eq!(groups(&rows), [0, 1, 0, 0, 4, 5]);
        // a later row that shares one group's cause and another's alert name joins the two
        let joined = [
            rows[1],
            rows[0],
            "check(alert): Disk h3\tt\t#low\tagent\tc2",
        ];
        assert_eq!(groups(&joined), [0, 0, 0]);
    }

    #[test]
    fn a_new_label_joins_the_open_row_of_its_alert_name() {
        let row = |lane: &str, cause: &str, id: &str| {
            let row = Row {
                text: String::new(),
                raw: format!("- [/] x <!-- id:{id} -->"),
                cause: cause.into(),
                origin: WRITER.into(),
            };
            (lane.to_string(), row)
        };
        let cause = |k: &str| key_cause(k).unwrap();
        let board = [
            row("-", &cause("check(alert): Cpu h1"), "ar-1"),
            row("agent", &cause("check(alert): Disk h1"), "ar-2"),
        ];
        let rows = "check(alert): Disk h1\tt\ncheck(alert): Disk h2\tt\ncheck(alert): Disk h3\tt\ncheck(alert): Cpu h2\tt\n";
        assert_eq!(
            joins(&board, "ar-9\tcheck(alert): disk h3\n", rows),
            "ar-2\tcheck(alert): disk h2\n"
        );
    }

    #[test]
    fn only_items_no_run_started_are_unstarted() {
        let raw = "- [/] x <!-- id:ar-12 -->";
        let of = |s: &str| unstarted(&v(s), raw);
        assert_eq!(
            of(
                r#"[{"slug":"a","state":"queued","row":"p:ar-12"},{"slug":"b","state":"done","row":"ar-12"}]"#
            ),
            ["a"]
        );
        for held in [
            r#"[{"slug":"a","state":"queued","row":"ar-12"},{"slug":"b","state":"running","row":"ar-12"}]"#,
            r#"[{"slug":"a","state":"queued","row":"ar-12","first_started":"2026-12-01T00:00:00Z"}]"#,
            r#"[{"slug":"a","state":"queued","row":"ar-13"}]"#,
        ] {
            assert!(of(held).is_empty(), "{held}");
        }
    }

    #[test]
    fn a_row_is_in_hand_while_a_live_item_holds_its_id() {
        let items = v(
            r#"[{"state":"running","row":"agent-runtime:ar-12"},{"state":"done","row":"ar-13"}]"#,
        );
        assert!(in_hand(&items, "- [/] x <!-- id:ar-12 -->"));
        assert!(!in_hand(&items, "- [/] x <!-- id:ar-13 -->"));
        assert!(in_hand(&items, "- [/] x"));
        // only the marker's whole id counts: a near id, or one in the row's words, names no row
        assert!(in_hand(&items, "- [/] x <!-- id:ar-13z -->"));
        assert!(in_hand(&items, "- [/] x id:ar-13 <!-- id:ar-12 -->"));
    }

    #[test]
    fn words_and_ask_ids_read_as_grep_did() {
        assert_eq!(
            words("see hc-1133, mHHGUX and fix-ci-runner- x"),
            ["and", "fix-ci-runner", "hc-1133", "mHHGUX", "see", "x"]
        );
        assert!(ask_like("mHHGUX") && !ask_like("lowers") && !ask_like("hc-113"));
    }

    #[test]
    fn the_spent_held_and_reds_files_keep_what_the_awk_kept() {
        let left = left(
            "c1\tk1\tA1\n",
            "c1\tk1\tA1\nc2\tk2\tA1\nc3\tk3\tB2\nc4\tk4\t\n",
        );
        assert_eq!(
            left,
            [
                ("c2".into(), "A1".into(), true),
                ("c3".into(), "B2".into(), false)
            ]
        );
        let held = held_text(
            "c1\tk1\tA1\n",
            &left,
            "c1\tX\t50\nc9\tY\t150\nc8\tZ\t10\n",
            200,
            100,
        );
        assert_eq!(held, "c2\tA1\t200\nc3\tB2\t200\nc9\tY\t150\n");
        let routed = "k1\tt\t#high\tagent\tc1\nk5\tt\t#low\tagent\tc1\nk6\tt\t#low\tagent\t-";
        assert_eq!(
            spent_text("c1\tk1\tA1\nc1\tk1\tA1\n", routed),
            "c1\tk1\tA1\tk1\u{1f}k5\n"
        );
        assert_eq!(reds_text(routed), "k1\t#high\nk5\t#low\nk6\t#low\n");
        assert_eq!(reds_text(""), "\n");
        assert_eq!(recorded("c1\tk\t\nc1\tk\tA9\n", "c1", 2), "A9");
    }
}
