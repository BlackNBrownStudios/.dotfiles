//! A row the plan split: one filed for phase 2 that its lines now give only part of (2a of 2a to 2c, or 2
//! of a joined 2 and 3). A row gated `#after/<it>` outside the plan waited on the whole of what it was
//! filed for, so `add --plan` gates it on the rows of the other parts too; the plan's own phases need none,
//! since their `(after ...)` words gate them. Open or running, the split row closes on its part alone. Why:
//! ar-10849 (P239) was split into P239a-f while it ran; ar-12456, gated on it from outside the plan, was
//! released when it closed on P239a and ran before P239f landed (ar-12634). A split row keeps its old brief
//! until each of its waiters is gated, so a later add still sees the split ([`Run::write_narrows`]).

use super::plan::Label;
use super::planhold::word_in;
use super::planrun::Run;
use fleet_base::json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// One open phase group as the add filed it: its phases and its board row, none while it has no row yet.
struct Part<'a> {
    phases: &'a str,
    row: Option<String>,
}

/// A row outside the plan that waits on a split row, and the gates it lacks.
#[derive(Debug, PartialEq)]
struct Waiter {
    id: String,
    split: String,
    /// The phases the split row was filed for and holds no more, ` and `-joined.
    from: String,
    add: Vec<String>,
    /// Parts with no board row yet, which it cannot be gated on now.
    rowless: Vec<String>,
}

/// Whether phase `n` is a part of `w`, a phase the split row was filed for and holds no more: a lettered
/// part of it (`2b` of `2`), or `w` itself once the row is narrowed to some of its joined phases.
fn part_of(n: &str, w: &str, now: &str, narrowed: bool) -> bool {
    if word_in(now, w) || word_in(now, n) {
        return false;
    }
    match (Label::parse(n), Label::parse(w)) {
        (Some(p), Some(f)) if f.sub.is_none() && p.sub.is_some() => p.n == f.n,
        _ => narrowed && n == w,
    }
}

/// What a split row was filed for and its parts no longer leave it: the phases it lost (` and `-joined),
/// the gates on the rows that carry them, and the parts that have no row yet.
#[derive(Debug, Default)]
struct Split {
    from: String,
    onto: Vec<String>,
    rowless: Vec<String>,
}

/// The [`Split`] of row `id`, filed for `was` and holding `now`, none when no part of `was` went elsewhere.
fn split_of(id: &str, was: &str, now: &str, parts: &[Part]) -> Option<Split> {
    let narrowed = !now.is_empty() && now.split_whitespace().all(|n| word_in(was, n));
    let (mut from, mut s) = (Vec::<&str>::new(), Split::default());
    for p in parts {
        for n in p.phases.split_whitespace() {
            let Some(w) = was
                .split_whitespace()
                .find(|w| part_of(n, w, now, narrowed))
            else {
                continue;
            };
            match &p.row {
                Some(row) if row == id => continue,
                Some(row) => {
                    let tag = format!("after/{row}");
                    if !s.onto.contains(&tag) {
                        s.onto.push(tag);
                    }
                }
                None => s.rowless.push(n.to_string()),
            }
            if !from.contains(&w) {
                from.push(w);
            }
        }
    }
    s.from = from.join(" and ");
    (!s.onto.is_empty() || !s.rowless.is_empty()).then_some(s)
}

/// The open board rows outside the plan that wait on a row of `filed` (row id -> the phases it was filed
/// for, where they differ from its lines), each with the gates on the other parts' rows it lacks. `held`
/// (row id -> the phases its marked lines carry) holds every row of the plan, whose own words gate it.
fn waiters(
    filed: &HashMap<String, String>,
    held: &HashMap<String, String>,
    parts: &[Part],
    board: &Value,
) -> Vec<Waiter> {
    let mut out = Vec::new();
    for (id, was) in filed.iter().collect::<BTreeMap<_, _>>() {
        let Some(s) = split_of(id, was, held.get(id).map_or("", String::as_str), parts) else {
            continue;
        };
        let gate = format!("after/{}", id.to_ascii_lowercase());
        let ours = |w: &str| {
            held.contains_key(w) || s.onto.iter().any(|t| t.strip_prefix("after/") == Some(w))
        };
        for r in board.at("rows").items() {
            let w = r.at("id").text();
            let tags: Vec<String> = r
                .at("tags")
                .items()
                .iter()
                .map(|t| t.text().to_ascii_lowercase())
                .collect();
            if r.at("state").as_str() != Some("open")
                || w.is_empty()
                || w == *id
                || ours(w.as_str())
                || !tags.contains(&gate)
            {
                continue;
            }
            let add: Vec<String> = s
                .onto
                .iter()
                .filter(|t| !tags.contains(&t.to_ascii_lowercase()))
                .cloned()
                .collect();
            if add.is_empty() && s.rowless.is_empty() {
                continue;
            }
            out.push(Waiter {
                id: w,
                split: id.to_string(),
                from: s.from.clone(),
                add,
                rowless: s.rowless.clone(),
            });
        }
    }
    out
}

impl Run<'_> {
    /// add_plan_split_waiters: gate each open board row outside the plan that waits on a split row on the
    /// rows of the parts it no longer holds ([`waiters`]). The split rows a waiter is not wholly gated for
    /// (a gate that failed, a part with no row yet) come back, so their briefs stay unsplit and the next add
    /// finds them again: the narrowed brief is what tells a later add the row was split.
    pub(super) fn gate_split_waiters(&self) -> HashSet<String> {
        let mut keep = HashSet::new();
        let Some(board) = &self.board else {
            return keep;
        };
        let parts: Vec<Part> = self
            .rows
            .iter()
            .map(|r| Part {
                phases: &r.phases,
                row: self
                    .phase_row(&r.slug)
                    .or_else(|| self.a.dry.then(|| format!("<row of {}>", r.slug))),
            })
            .collect();
        for w in waiters(&self.rowfiled, &self.rowph, &parts, board) {
            let why = format!(
                "row {}, which waits on {}, split from phase {} of {},",
                w.id, w.split, w.from, self.planf
            );
            if !w.rowless.is_empty() {
                eprintln!(
                    "agent-queue: {why} is not gated on phase(s) {}, which have no board row yet",
                    w.rowless.join(" ")
                );
                keep.insert(w.split.clone());
            }
            if w.add.is_empty() {
                continue;
            }
            if self.a.dry {
                println!("would gate {why} on {}", w.add.join(" "));
                continue;
            }
            let (proj, prof, lane) = self.row_where(&w.id);
            let (hint, ok) = self
                .n
                .gate(&format!("{proj}:{}", w.id), &prof, &lane, &w.add);
            if ok {
                println!("gated {why} on {}", w.add.join(" "));
            } else {
                eprintln!(
                    "agent-queue: {why} is not gated on {}: {hint}",
                    w.add.join(" ")
                );
                keep.insert(w.split);
            }
        }
        keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

    fn map(kv: &[(&str, &str)]) -> HashMap<String, String> {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn part<'a>(phases: &'a str, row: Option<&str>) -> Part<'a> {
        Part {
            phases,
            row: row.map(str::to_string),
        }
    }

    #[test]
    fn a_part_is_a_lettered_part_or_a_joined_phase_the_row_was_narrowed_off() {
        // The row filed for 239 holds 239a now; 239b to 239f carry the rest of it.
        assert!(part_of("239b", "239", "239a", false));
        assert!(part_of("239f", "239", "239a", false));
        // A joined row narrowed from 2 and 3 to 2: phase 3's row carries the rest.
        assert!(part_of("3", "3", "2", true));
        // NEGATIVE CONTROLS: the part the row holds, another phase's parts, a lettered row's own
        // number, and a renumbered row whose old number is new work (moved, not narrowed).
        assert!(!part_of("239a", "239", "239a", false));
        assert!(!part_of("24b", "239", "239a", false));
        assert!(!part_of("2", "2b", "2a", false));
        assert!(!part_of("2", "2", "3", false));
    }

    /// ar-12634, the board as it read: ar-10849 was filed for P239 and runs P239a; P239b-f are ar-12609 to
    /// ar-12613. ar-12456 waits on ar-10849 from outside the plan; ar-8113 is the plan's P39.
    #[test]
    fn a_row_outside_the_plan_that_waits_on_a_split_row_is_gated_on_every_other_part() {
        let board = json::parse(
            r#"{"rows":[
            {"id":"ar-10849","state":"doing","tags":[]},
            {"id":"ar-12456","state":"open","tags":["after/ar-10849","size/s"]},
            {"id":"ar-8113","state":"open","tags":["after/ar-10849","after/ar-12613"]},
            {"id":"ar-12609","state":"open","tags":["after/ar-10849"]},
            {"id":"ar-777","state":"open","tags":["after/ar-1"]},
            {"id":"ar-778","state":"doing","tags":["after/ar-10849"]}]}"#,
        )
        .unwrap();
        let filed = map(&[("ar-10849", "239")]);
        let held = map(&[
            ("ar-10849", "239a"),
            ("ar-12609", "239b"),
            ("ar-8113", "39"),
        ]);
        let parts = [
            part("239a", Some("ar-10849")),
            part("239b", Some("ar-12609")),
            part("239c", Some("ar-12610")),
            part("239d", Some("ar-12611")),
            part("239e", Some("ar-12612")),
            part("239f", Some("ar-12613")),
            part("39", Some("ar-8113")),
        ];
        let want: Vec<String> = (12609..=12613).map(|n| format!("after/ar-{n}")).collect();
        assert_eq!(
            waiters(&filed, &held, &parts, &board),
            vec![Waiter {
                id: "ar-12456".into(),
                split: "ar-10849".into(),
                from: "239".into(),
                add: want,
                rowless: vec![],
            }],
            "only ar-12456: ar-8113 and ar-12609 are the plan's own, ar-777 waits on other work, ar-778 runs"
        );
        // A part with no row yet is named for the waiter, which gets no gate it cannot have.
        let parts = [part("239a", Some("ar-10849")), part("239b", None)];
        let got = waiters(&filed, &held, &parts, &board);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!((got[0].id.as_str(), got[0].add.len()), ("ar-12456", 0));
        assert_eq!(got[0].rowless, vec!["239b".to_string()]);
        // NEGATIVE CONTROL: a row whose lines moved (filed for 2, now 3) is no split; its waiter keeps its gate.
        let moved = map(&[("ar-10849", "2")]);
        let held = map(&[("ar-10849", "3")]);
        let parts = [part("2", Some("ar-12609")), part("3", Some("ar-10849"))];
        assert_eq!(waiters(&moved, &held, &parts, &board), vec![]);
    }

    #[test]
    fn a_joined_row_narrowed_off_a_phase_gates_its_waiters_on_that_phases_row() {
        let board =
            json::parse(r#"{"rows":[{"id":"lv-30","state":"open","tags":["after/lv-9"]}]}"#)
                .unwrap();
        let got = waiters(
            &map(&[("lv-9", "2 3")]),
            &map(&[("lv-9", "2"), ("lv-10", "3")]),
            &[part("2", Some("lv-9")), part("3", Some("lv-10"))],
            &board,
        );
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(
            (got[0].id.as_str(), got[0].add.clone()),
            ("lv-30", vec!["after/lv-10".to_string()])
        );
    }

    #[test]
    fn a_row_with_no_id_is_no_waiter() {
        let board = json::parse(
            r#"{"rows":[{"id":"","state":"open","tags":["after/lv-9"]},{"state":"open","tags":["after/lv-9"]}]}"#,
        )
        .unwrap();
        let got = waiters(
            &map(&[("lv-9", "2 3")]),
            &map(&[("lv-9", "2"), ("lv-10", "3")]),
            &[part("2", Some("lv-9")), part("3", Some("lv-10"))],
            &board,
        );
        assert_eq!(got, vec![]);
    }
}
