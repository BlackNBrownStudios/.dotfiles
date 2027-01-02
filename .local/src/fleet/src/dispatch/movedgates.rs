//! Where the work of a dropped row went, and the gates that follow it (plan P280). A row gated
//! `#after/<id>` on a row that reads dead (dropped, or gone from the board) waits on nothing, so its
//! gate moves to the row that took the work. The dead row's drop names its copies ("on the <sheet>
//! sheet as <id>", or the list after "moved:"); a row dropped before its drop named one is found by the
//! open human row whose text says "(agent row <id>)". A dead row closed as a duplicate is read through
//! its dup closes, itself first. Row ids are unique across profiles, so a copy may be on any board.
//! reconcile.rs follow_moved_gates calls it in the reap.

use super::closers::{self, BoardRow};
use super::key_text;
use super::sys::{self, TOOL};
use crate::ask::sys::Opt;
use fleet_base::call::say;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use fleet_store::links_rules::open_rows;
use std::collections::{HashMap, HashSet};

/// Each dead row with the open rows its work went to, for the row `gated` that waits on them, in the
/// order asked; None when a read failed (route's ungate move).
pub(super) fn copies(
    gated: &str,
    dead: &[String],
    board: &Value,
) -> Option<Vec<(String, Vec<String>)>> {
    let copies = Copies::load(dead, rows_by_id)?;
    Some(
        dead.iter()
            .map(|d| (d.clone(), copies.of(d, gated, board).1))
            .collect(),
    )
}

/// What the dead rows' drops say of where their work went, read once for a set of dead rows.
struct Copies {
    /// The dead rows, with each row their dup closes lead to.
    dead: Vec<Value>,
    /// The copies each dead row's drop names.
    named: HashMap<String, Vec<String>>,
    /// Those copies, read by id: the open board lists only the open release's rows, so a copy aimed
    /// past it was never found there and the gate stayed dead (ar-4825).
    read: Vec<Value>,
}

impl Copies {
    /// None when a read failed: an empty read would look like a closed copy, so the caller moves nothing.
    fn load(ids: &[String], rows: impl Fn(&[String]) -> Option<Vec<Value>>) -> Option<Copies> {
        let dead = dead_rows(ids, &rows)?;
        let named: HashMap<_, _> = dead
            .iter()
            .map(|r| (key_text(r, "id"), named_copies(&key_text(r, "marker"))))
            .filter(|(id, copies)| !id.is_empty() && !copies.is_empty())
            .collect();
        let ids: Vec<String> = named.values().flatten().cloned().collect();
        let read = rows(&ids)?;
        Some(Copies { dead, named, read })
    }

    /// The row of the dead row's dup chain that says where the work went, and the open rows it went to:
    /// none when no row of the chain says, or every copy its drop names has closed. A named copy counts
    /// in any lane and while doing, since that is where its work is; a row that is itself one of the
    /// named parts follows none, so split siblings never wait on each other.
    fn of(&self, dead: &str, gated: &str, board: &Value) -> (String, Vec<String>) {
        let mut end = dead.to_string();
        for id in self.chain(dead) {
            end = id;
            if let Some(named) = self.named.get(&end) {
                if named.iter().any(|c| c == gated) {
                    return (end, vec![]);
                }
                let live = self.read.iter().filter(|r| {
                    ["open", "doing"].contains(&key_text(r, "state").as_str())
                        && named.contains(&key_text(r, "id"))
                });
                let mut to: Vec<String> = live.map(|r| key_text(r, "id")).collect();
                to.sort();
                to.dedup();
                return (end, to);
            }
            let from = format!("(agent row {end})");
            let sheet = open_rows(board).find(|r| {
                let id = key_text(r, "id");
                key_text(r, "owner") == "human"
                    && !id.is_empty()
                    && id != gated
                    && key_text(r, "raw").contains(&from)
            });
            if let Some(row) = sheet {
                return (end, vec![key_text(row, "id")]);
            }
        }
        (end, vec![])
    }

    /// The row, then each row its dup closes lead to, up to the first that repeats.
    fn chain(&self, dead: &str) -> Vec<String> {
        let mut chain = vec![dead.to_string()];
        loop {
            let last = &chain[chain.len() - 1];
            let dup = self.dead.iter().filter(|r| key_text(r, "id") == *last);
            match dup.map(|r| key_text(r, "dup")).find(|d| !d.is_empty()) {
                Some(d) if !chain.contains(&d) => chain.push(d),
                _ => return chain,
            }
        }
    }
}

/// These rows and each row their dup closes lead to, read until every id of a chain was read; None when
/// a read fails. A row closed into one later dropped reads dead through that row, so its copy is named
/// in that row's drop: apo-181 waited on ucp-4157, folded into ucp-4232, dropped as ucp-4240 (ar-5747).
fn dead_rows(ids: &[String], read: impl Fn(&[String]) -> Option<Vec<Value>>) -> Option<Vec<Value>> {
    let (mut rows, mut want) = (vec![], ids.to_vec());
    let mut seen: HashSet<String> = ids.iter().cloned().collect();
    while !want.is_empty() {
        let more = read(&want)?;
        want = more.iter().map(|r| key_text(r, "dup")).collect();
        want.retain(|d| !d.is_empty() && seen.insert(d.clone()));
        rows.extend(more);
    }
    Some(rows)
}

/// The rows `ids`; with none asked for, none, since the feed with no id is the whole open board.
fn rows_by_id(ids: &[String]) -> Option<Vec<Value>> {
    if ids.is_empty() {
        return Some(vec![]);
    }
    Some(sys::board(ids)?.at("rows").items().to_vec())
}

/// The copies a drop's marker names. An id later in its free text is not one.
fn named_copies(marker: &str) -> Vec<String> {
    let sheet = Ere::new("dropped: on the [^:]* sheet as ([A-Za-z0-9_-]+):").group(marker, 1);
    let list = Ere::new(
        "dropped: moved: ((agent|human) )?rows? ([a-z]{2,4}-[0-9]+((, ?| and )[a-z]{2,4}-[0-9]+)*)",
    )
    .group(marker, 3);
    let mut copies = Ere::new("[a-z]{2,4}-[0-9]+").each(&list);
    if !sheet.is_empty() {
        copies.insert(0, sheet);
    }
    copies
}

/// follow_moved_gates: each open row gated on one of the dead rows waits on the open rows its work went
/// to instead, a part of a split each. An agent row whose dead gate leads nowhere open is route's (its
/// ungate move); a human row's gate stays for the human. On 2026-11-22 ucp-2693 waited on ucp-2691, sent
/// to the sheet as ucp-2983, and queue-starved paged (ar-3172).
pub(super) fn follow(dead: &[String]) {
    let Some(board) = sys::board(&[]) else {
        return;
    };
    let Some(copies) = Copies::load(dead, rows_by_id) else {
        return;
    };
    for row in open_rows(&board) {
        let lane = key_text(row, "owner");
        let id = key_text(row, "id");
        if id.is_empty() || !["agent", "human"].contains(&&*lane) {
            continue;
        }
        for gate in row.or("tags_cased", row.at("tags")).items() {
            let gate = gate.text();
            let old = gate.strip_prefix("after/").unwrap_or("");
            if !dead.iter().any(|d| d == old) {
                continue;
            }
            let (end, to) = copies.of(old, &id, &board);
            if !to.is_empty() {
                retag(row, &gate, &to, &end);
            }
        }
    }
}

/// Move one row's gate to the rows the work went to.
fn retag(row: &Value, gate: &str, to: &[String], end: &str) {
    let of = |key: &str| key_text(row, key);
    let (p, id) = (of("project"), of("id"));
    let adds: Vec<String> = to.iter().map(|c| format!("after/{c}")).collect();
    let mut words = vec!["tag", "--remove", gate];
    for a in &adds {
        words.extend(["--add", a]);
    }
    words.push(&id);
    let gates = format!("#{}", adds.join(" #"));
    let sheet = BoardRow {
        profile: of("profile"),
        project: p.clone(),
        lane: of("owner"),
        key: id.clone(),
    };
    if !closers::notes(&sheet, &words, &Opt::silent()).ok() {
        say(
            TOOL,
            &format!("follow_moved_gates: could not retag {p} row {id} from #{gate} to {gates}"),
        );
        return;
    }
    let old = &gate["after/".len()..];
    let folded = match end == old {
        true => String::new(),
        false => format!(" (folded into {end})"),
    };
    sys::logline(&format!(
        "moved {p} row {id} from #{gate} to {gates}: row {old}{folded} went there"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;
    use fleet_base::test_util::calls::Script;

    fn rows(text: &str) -> Vec<Value> {
        json::values(text)
    }

    fn ids(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    /// The copies of dead row a-1, read from these rows.
    fn copies(all: &str) -> Copies {
        let all = rows(all);
        let read = |want: &[String]| {
            let named = all.iter().filter(|r| want.contains(&key_text(r, "id")));
            Some(named.cloned().collect())
        };
        Copies::load(&ids(&["a-1"]), read).unwrap()
    }

    #[test]
    fn a_drop_names_its_sheet_copy_or_the_list_it_moved_to() {
        let named = |m: &str| named_copies(m).join(" ");
        assert_eq!(
            named("dropped: on the ucp sheet as ucp-4240: why"),
            "ucp-4240"
        );
        assert_eq!(
            named("dropped: moved: agent rows ucp-1, ucp-2 and ucp-3, not ucp-9"),
            "ucp-1 ucp-2 ucp-3"
        );
        assert_eq!(named("dropped: moved: row ar-7"), "ar-7");
        assert_eq!(named("dropped: moved: improvements.md, see ar-7"), "");
        assert_eq!(named("dropped: moot, ar-7 did it"), "");
    }

    #[test]
    fn dead_rows_follow_each_dup_close_once_and_a_failed_read_is_none() {
        let read = |want: &[String]| {
            let dup = |id: &str| match id {
                "a-1" => "a-2",
                "a-2" => "a-1",
                _ => "",
            };
            let row = |id: &String| rows(&format!(r#"{{"id":"{id}","dup":"{}"}}"#, dup(id)));
            Some(want.iter().flat_map(row).collect())
        };
        let got = dead_rows(&ids(&["a-1", "a-3"]), read).unwrap();
        let got: Vec<_> = got.iter().map(|r| key_text(r, "id")).collect();
        assert_eq!(got, ["a-1", "a-3", "a-2"]);
        assert!(dead_rows(&ids(&["a-1"]), |_| None).is_none());
    }

    #[test]
    fn work_went_to_the_open_copies_the_chain_names() {
        let c = copies(
            r#"{"id":"a-1","dup":"a-2"}
               {"id":"a-2","marker":"dropped: moved: rows bb-1, bb-2, bb-3"}
               {"id":"bb-2","state":"doing"}{"id":"bb-1","state":"open"}{"id":"bb-3","state":"done"}"#,
        );
        let none = json::parse(r#"{"rows":[]}"#).unwrap();
        assert_eq!(
            c.of("a-1", "x-1", &none),
            ("a-2".into(), ids(&["bb-1", "bb-2"]))
        );
        // A part of the split waits on no sibling.
        assert_eq!(c.of("a-1", "bb-1", &none), ("a-2".into(), vec![]));
        assert_eq!(c.of("a-9", "x-1", &none), ("a-9".into(), vec![]));
    }

    #[test]
    fn a_drop_that_names_no_copy_is_found_by_the_open_sheet_rows_text() {
        let c = copies(r#"{"id":"a-1","marker":"dropped: moot"}"#);
        let board = json::parse(
            r#"{"rows":[
            {"id":"h-0","owner":"agent","state":"open","raw":"x (agent row a-1)"},
            {"id":"h-1","owner":"human","state":"done","raw":"x (agent row a-1)"},
            {"id":"h-2","owner":"human","state":"open","raw":"x (agent row a-11)"},
            {"id":"h-3","owner":"human","state":"open","raw":"x (agent row a-1)"}]}"#,
        )
        .unwrap();
        assert_eq!(c.of("a-1", "x-1", &board).1, ids(&["h-3"]));
        assert_eq!(c.of("a-1", "h-3", &board).1, ids(&[]));
    }

    /// The open board's rows `open`, and what each by-id read answers in order: dead rows, then their copies.
    fn board(s: &Script, dead: &[&str], copies: &str, open: &str) {
        let feed = |rows: &str| format!(r#"{{"rows":[{rows}]}}"#);
        for d in dead {
            s.ok("notes board --json --id gm-", &feed(d));
        }
        s.ok("notes board --json --id hm-", &feed(copies))
            .ok("notes board --json", &feed(open))
            .ok("notes --profile bnb ptask game", "")
            .ok("logger", "");
    }

    /// An open agent row gated on `after`.
    fn gated(id: &str, after: &str) -> String {
        format!(
            r#"{{"id":"{id}","owner":"agent","state":"open","profile":"bnb","project":"game","raw":"x","tags":["size/m","after/{after}"]}}"#
        )
    }

    fn sheet(id: &str, from: &str) -> String {
        format!(
            r#"{{"id":"{id}","owner":"human","state":"open","profile":"bnb","project":"game","raw":"- [ ] x (agent row {from})","tags":[]}}"#
        )
    }

    #[test]
    fn a_gate_moves_to_the_copy_read_by_id_and_a_failed_read_moves_none() {
        let dead = r#"{"id":"gm-20","marker":"id:gm-20 dropped: on the game sheet as hm-20: waits"},
            {"id":"gm-22","marker":"id:gm-22 dropped: on the game sheet: waits"},
            {"id":"gm-24","marker":"id:gm-24 dropped: on the game sheet as hm-24: stage"}"#;
        // hm-20 is aimed past the open release, so only the by-id read holds it (ar-4825); hm-24 closed.
        let copies = r#"{"id":"hm-20","state":"open"},{"id":"hm-24","state":"done"}"#;
        let open = [
            gated("gm-21", "gm-20"),
            gated("gm-23", "gm-22"),
            gated("gm-25", "gm-24"),
            sheet("hm-25", "gm-24"),
        ]
        .join(",");
        let gone = ids(&["gm-20", "gm-22", "gm-24"]);
        let s = Script::new();
        board(&s, &[dead], copies, &open);
        follow(&gone);
        assert_eq!(
            s.count("ptask game --owner agent tag --remove after/gm-20 --add after/hm-20 gm-21"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(
            s.count("moved game row gm-21 from #after/gm-20 to #after/hm-20: row gm-20 went there"),
            1,
            "{:?}",
            s.log()
        );
        // A copy the human closed is not overridden by the sheet's text, and a drop that names none finds none.
        assert_eq!(s.count("tag --remove"), 1, "{:?}", s.log());
        drop(s);
        // NEGATIVE CONTROL: a by-id read that fails moves no gate, not even by the sheet's text.
        let s = Script::new();
        s.on("notes board --json --id", 1, "", "board locked");
        board(&s, &[], copies, &open);
        follow(&gone);
        assert_eq!(s.count("notes board --json --id"), 1, "{:?}", s.log());
        assert_eq!(s.count("tag --remove"), 0, "{:?}", s.log());
    }

    #[test]
    fn a_gate_follows_each_dup_close_to_the_dropped_rows_copy() {
        let open = [
            gated("gm-53", "gm-50"),
            gated("gm-62", "gm-60"),
            gated("gm-72", "gm-70"),
            gated("gm-81", "gm-80"),
            sheet("hm-80", "gm-80"),
        ]
        .join(",");
        let s = Script::new();
        board(
            &s,
            &[
                r#"{"id":"gm-50","dup":"gm-51"},{"id":"gm-60","dup":"gm-61"},
                   {"id":"gm-70","dup":"gm-71"},{"id":"gm-80","dup":"gm-71"}"#,
                r#"{"id":"gm-51","dup":"gm-52"},{"id":"gm-61","dup":"gm-60"},
                   {"id":"gm-71","marker":"id:gm-71 dropped: moved: improvements.md"}"#,
                r#"{"id":"gm-52","marker":"id:gm-52 dropped: on the game sheet as hm-52: too-big"}"#,
            ],
            r#"{"id":"hm-52","state":"open"}"#,
            &open,
        );
        follow(&ids(&["gm-50", "gm-60", "gm-70", "gm-80"]));
        for (tag, said) in [
            (
                "tag --remove after/gm-50 --add after/hm-52 gm-53",
                "moved game row gm-53 from #after/gm-50 to #after/hm-52: row gm-50 (folded into gm-52) went there",
            ),
            // Its own sheet copy comes before the row it was folded into.
            (
                "tag --remove after/gm-80 --add after/hm-80 gm-81",
                "moved game row gm-81 from #after/gm-80 to #after/hm-80: row gm-80 went there",
            ),
        ] {
            assert_eq!(s.count(tag), 1, "{:?}", s.log());
            assert_eq!(s.count(said), 1, "{:?}", s.log());
        }
        // NEGATIVE CONTROL: a dup cycle, and a fold into a drop with no copy, lead nowhere.
        assert_eq!(s.count("tag --remove"), 2, "{:?}", s.log());
    }
}
