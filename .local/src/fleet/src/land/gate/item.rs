//! The gates on the item's own record: the rows its phase left loose, the PR it is parked on, and its watch.

use std::path::Path;

use super::ctx::Ctx;
use super::{fail, Gate};
use fleet_store::planlinks;
use fleet_store::plans;

/// A phase of a plan (an item with plan:, agent-queue add --plan) lands only once each open agent row its item filed has
/// a home in that plan: a found blocker is a `takes <row id>` phase line (planning.md, Found work:), so the chain does the
/// work and closes the row, never a row left loose while the plan reads done. The rows are planlinks::loose_rows's: the
/// chain event log says who filed a row, as the board keeps no #from/ tag. A --partial landing is not checked (the final
/// one is), nor is an item of no plan, nor a PR already merged (only recorded; P3's reconcile_plans finds a row left loose
/// that way). A record or board it cannot read refuses, so a broken read never passes a loose row.
// gate: al-loose-gate
pub fn loose(c: &Ctx) -> Gate {
    let plan = c.of("plan");
    if c.partial || plan.is_empty() || !Path::new(&plan).is_file() {
        return Ok(());
    }
    let (item, row) = (&c.item, c.of("row"));
    let own = row.split_once(':').map_or(row.as_str(), |(_, id)| id);
    let Some(rows) = planlinks::loose_rows(&plan, item, own, &planlinks::Commands) else {
        // gate: al-loose-gate
        return fail("loose", format!("could not read the rows {item} filed (notes log, notes board); re-run once notes reads"));
    };
    if rows.is_empty() {
        return Ok(());
    }
    let rows = rows.join(" ");
    // gate: al-loose-gate
    fail("loose", format!("{item} filed open row(s) {rows} that no phase of {plan} takes. Two ways out: take each into the plan, a phase line \"- [ ] P<N> <what> takes <row id> (after N; needs ...)\" then agent-queue add --plan {plan} (or \"takes <row id>\" on this phase's own line when this PR does that work); or ask the human to drop it (agent-ask post). Then re-run agent-land; nothing was merged"))
}

/// " -<ref>" for each PR but this one the item's `open_pr:` names that --supersedes closes (`sup_ref`) or its forge
/// reads merged, closed or missing (agent-core forge view's exit 3). One the forge cannot say stays: nothing else names an
/// unmerged PR (ar-11430).
pub fn gone_prs(c: &Ctx, sup_ref: &str) -> String {
    let project = c.of("project");
    let mut gone = String::new();
    for r in c.of("open_pr").split_whitespace() {
        if r == c.pr_ref || r == c.pr {
            continue;
        }
        let done = r == sup_ref || {
            let dir = c.forge_pr(&["dir", r, &project]).unwrap_or_default();
            match c.forge(&["view", r, &dir, "state,mergeCommit", ".state"]) {
                v if v.code == 0 => matches!(v.out.trim(), "MERGED" | "CLOSED"),
                v => v.code == 3,
            }
        };
        if done {
            gone += &format!(" -{r}");
        }
    }
    gone
}

/// This PR put first in the item's own `open_pr:` before the gates run, so a landing that ends unmerged leaves its item
/// parked on it (fleet-dispatch settle, ar-4551). The store edits the list under its lock, so the item's other open PRs
/// stay on it and only the finished ones go (gone_prs, ar-11430).
pub fn record_open(c: &Ctx, sup_ref: &str) {
    if !c.done_as.is_empty() {
        return;
    }
    let edit = format!("open_pr=+{}{}", c.pr_ref, gone_prs(c, sup_ref));
    if c.aq(&["set", &c.item, &edit]).rc != 0 {
        eprintln!("item: could not record open_pr:{} on {}", c.pr_ref, c.item);
    }
}

/// A red item for a Sentinel watch cannot close ok while its watch's probe still trips; the PR merged (and autopull ran
/// for dotfiles), so it resolves the watch with this PR as the fix watermark (fix-red step 5). Still red means the fix
/// did not clear it, or waits on a deploy: re-running agent-land once it clears closes the item and its board row. The
/// move to done that follows rechecks it once more (queue/moveverbs.rs). It also resolves the watch of each cause the
/// item took over (ar-9891) and rechecks ADOPT_WATCHES for an item adopt-prs filed (ar-9842), never refusing on those.
/// A failed unit's fix, red tag or not, is refused while systemctl still lists the unit as failed (ar-13034, ar-13566).
/// The rules, routes and quarantines: queue/redclose.rs watch_gate, whose last line is the refusal when it exits 1. Any
/// other exit is no verdict, so it fails naming the op rather than a blank refusal.
// gate: al-watch-gate
pub fn watch(c: &Ctx) -> Gate {
    let call = fleet_store::queue::TOOL.call(&["store", "watch-gate", "--pr", &c.pr_ref]);
    let r = call.stdin(&format!("{}\n", c.it.to_json())).run_shown();
    let out = r.out.trim_end_matches('\n');
    let (notes, why) = match r.rc {
        0 => (out, ""),
        1 => out.rsplit_once('\n').unwrap_or(("", out)),
        // gate: al-watch-gate
        rc => return fail("item", format!("agent-queue store watch-gate could not run (exit {rc}), so the watch was not checked; re-run once agent-queue is current")),
    };
    if !notes.is_empty() {
        println!("{notes}");
    }
    if r.rc == 0 {
        Ok(())
    } else {
        // gate: al-watch-gate
        fail("item", why)
    }
}

/// The ids of the rows this landing closes, lower case: the item's own row and the rows it takes, less a row another
/// open item still works, which the board step and close_rows leave open, and the rows of a plan whose last phase it
/// lands. None for a --partial landing or another PR of a done item. A queue that cannot be read leaves every row in, so
/// no check on them is skipped for it.
pub fn closing_rows(c: &Ctx) -> Vec<String> {
    if c.partial || matches!(c.done_as.as_str(), "more" | "again") {
        return Vec::new();
    }
    let free = |r: &String| c.row_worker(r).is_none_or(|w| w.is_empty());
    let mine = rows(c).into_iter().filter(free);
    let mut ids: Vec<String> = mine
        .filter_map(|r| r.split_once(':').map(|(_, id)| id.to_lowercase()))
        .collect();
    ids.extend(last_phase_rows(c));
    ids.sort();
    ids.dedup();
    ids
}

/// The rows of --plan, which close with this landing, when it has one phase left to land.
pub fn last_phase_rows(c: &Ctx) -> Vec<String> {
    let [done, all, _] = plans::counts(&c.plan);
    match (done.parse::<usize>(), all.parse::<usize>()) {
        (Ok(done), Ok(all)) if all == done + 1 => {
            plans::read(&c.plan).map_or(Vec::new(), |t| plans::rows(&t))
        }
        _ => Vec::new(),
    }
}

/// The rows the item's record gives this landing, each with its board: its own row and the rows it takes.
fn rows(c: &Ctx) -> Vec<String> {
    let (own, takes) = (c.of("row"), c.of("takes"));
    let mut rows: Vec<String> = std::iter::once(own.as_str())
        .chain(takes.split(' '))
        .filter(|r| r.contains(':'))
        .map(str::to_string)
        .collect();
    rows.sort();
    rows.dedup();
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_finished_pr_leaves_open_pr_and_one_the_forge_cannot_read_stays() {
        // NEGATIVE CONTROL: record_open wrote open_pr: whole, so a re-run on the first of two PRs dropped the
        // second (ar-11107, 2026-12-22); now only a PR the forge reads done, or --supersedes closes, goes (ar-11430).
        // view prints the state its ref's number names: 1 merged, 2 closed, 3 open, 4 gone (exit 3), 5 and 6 unread (exit 1).
        // dir answers a line, and view is asked in that checkout, its newline dropped: a dir read with it named no
        // directory, so every Forgejo PR read unread.
        let x = Script::new();
        x.ok("agent-core forge dir ", "/co\n");
        x.ok("agent-core forge view o/p#1 /co ", "MERGED\n");
        x.ok("agent-core forge view o/p#2 /co ", "CLOSED\n");
        x.ok("agent-core forge view o/p#3 /co ", "OPEN\n");
        x.on("agent-core forge view o/p#4 /co ", 3, "", "");
        x.on("agent-core forge view ", 1, "", "");
        let c = Ctx {
            pr: "42".into(),
            pr_ref: "o/r#42".into(),
            it: fleet_base::json::parse(
                r#"{"open_pr":"o/r#42 o/p#1 o/p#2 o/p#3 o/p#4 o/p#5 o/p#6"}"#,
            )
            .unwrap(),
            ..Ctx::default()
        };
        assert_eq!(gone_prs(&c, ""), " -o/p#1 -o/p#2 -o/p#4");
        assert_eq!(gone_prs(&c, "o/p#3"), " -o/p#1 -o/p#2 -o/p#3 -o/p#4");
    }

    #[test]
    fn a_landing_closes_its_own_row_and_the_ones_it_takes() {
        let it = r#"{"row":"b:ar-9","takes":"b:ar-2 loose b:ar-9 b:ar-1"}"#;
        let c = Ctx {
            it: fleet_base::json::parse(it).unwrap(),
            ..Ctx::default()
        };
        assert_eq!(rows(&c), ["b:ar-1", "b:ar-2", "b:ar-9"]);
        assert!(rows(&Ctx::default()).is_empty());
    }

    #[test]
    fn a_plan_s_rows_close_with_its_last_phase_only() {
        let s = fleet_base::test_util::Scratch::new("land-last-phase");
        let at = |name: &str, phases: &str| {
            let plan = s.0.join(name).display().to_string();
            let text = format!("# T\nrows: AR-7 ar-8\n## Phases\n{phases}");
            std::fs::write(&plan, text).unwrap();
            Ctx {
                plan,
                ..Ctx::default()
            }
        };
        let last = at("last.md", "- [x] P1 a (#1)\n- [ ] P2 b\n");
        assert_eq!(last_phase_rows(&last), ["ar-7", "ar-8"]);
        assert_eq!(closing_rows(&last), ["ar-7", "ar-8"]);
        // NEGATIVE CONTROLS: a phase after this one, none left, no plan; and a landing that closes no row
        assert!(last_phase_rows(&at("two.md", "- [ ] P1 a\n- [ ] P2 b\n")).is_empty());
        assert!(last_phase_rows(&at("done.md", "- [x] P1 a (#1)\n")).is_empty());
        assert!(last_phase_rows(&Ctx::default()).is_empty());
        for (partial, done_as) in [(true, ""), (false, "more"), (false, "again")] {
            let c = Ctx {
                plan: last.plan.clone(),
                partial,
                done_as: done_as.into(),
                ..Ctx::default()
            };
            assert!(closing_rows(&c).is_empty(), "{partial} {done_as}");
        }
    }

    /// The log and board of loose_fixture in the old bats: ship filed ar-77 (by inbox-triage, #from/ship) and ar-78 to
    /// ar-82; ar-79 is another item's, ar-80 a phase row of another plan, ar-81 closed, ar-82 on the human lane. The board
    /// read is narrowed to the agent-lane ids ship filed, so it holds only those.
    const LOG: &str = concat!(
        r#"{"action":"filed","id":"ar-77","lane":"agent","by":"inbox-triage","to":"agent-runtime","text":"the blocker #from/ship #size/s"}"#,
        "\n",
        r#"{"action":"added","id":"ar-78","lane":"agent","by":"ship","to":"agent-runtime","text":"a second blocker"}"#,
        "\n",
        r#"{"action":"filed","id":"ar-79","lane":"agent","by":"inbox-triage","to":"agent-runtime","text":"not ours #from/shipper"}"#,
        "\n",
        r#"{"action":"added","id":"ar-80","lane":"agent","by":"ship","to":"agent-runtime","text":"a phase row"}"#,
        "\n",
        r#"{"action":"added","id":"ar-81","lane":"agent","by":"ship","to":"agent-runtime","text":"closed already"}"#,
        "\n",
        r#"{"action":"added","id":"ar-82","lane":"human","by":"ship","to":"agent-runtime","text":"the human's"}"#,
        "\n",
        r#"{"action":"added","lane":"agent","by":"ship","text":"an outbox add has no id"}"#,
        "\n",
    );
    const BOARD: &str = r#"{"rows":[{"project":"agent-runtime","owner":"agent","id":"ar-77","state":"open"},{"project":"agent-runtime","owner":"agent","id":"ar-78","state":"open"},{"project":"agent-runtime","owner":"agent","id":"ar-80","state":"open","details":["Phase 3 of the plan /x/other.md: three."]}],"done":[{"project":"agent-runtime","owner":"agent","id":"ar-81","state":"done"}]}"#;

    /// The loose gate on item ship, whose record names PLAN (none for ""), holding TEXT; its failure, "" for a pass.
    fn loose_of(text: &str, named: bool, partial: bool) -> (String, String) {
        let s = fleet_base::test_util::Scratch::new("land-loose");
        let plan = s.0.join("p.md");
        std::fs::write(&plan, text).unwrap();
        let plan = plan.display().to_string();
        let it = if named {
            format!(r#"{{"plan":"{plan}"}}"#)
        } else {
            "{}".into()
        };
        let c = Ctx {
            item: "ship".into(),
            it: fleet_base::json::parse(&it).unwrap(),
            partial,
            ..Ctx::default()
        };
        let why = match loose(&c) {
            Ok(()) => String::new(),
            Err(super::super::Stop::Fail("loose", why)) => why,
            Err(other) => panic!("{other:?}"),
        };
        (why, plan)
    }

    const OPEN: &str = "# plan\n\n## Phases\n\n- [x] 1. first (#1)\n- [ ] 2. last\n";

    #[test]
    fn a_phase_whose_item_filed_open_rows_no_phase_takes_is_refused_naming_both_ways_out() {
        let c = Script::new();
        c.ok("notes log --days 7 --json", LOG).ok(
            "notes board --json --id ar-77 --id ar-78 --id ar-80 --id ar-81",
            BOARD,
        );
        let (why, plan) = loose_of(OPEN, true, false);
        assert!(why.starts_with(&format!("ship filed open row(s) ar-77 ar-78 that no phase of {plan} takes. Two ways out: take each into the plan")), "{why}");
        assert!(
            why.contains("or ask the human to drop it (agent-ask post)"),
            "{why}"
        );
        // NEGATIVE CONTROL: each row taken, by a phase line or the plan's rows: line, passes
        let taken = "# plan\nrows: ar-78\n\n## Phases\n\n- [x] 1. first (#1)\n- [ ] 3. fix the blocker, takes ar-77 (after 1)\n- [ ] 2. last\n";
        assert_eq!(loose_of(taken, true, false).0, "");
    }

    #[test]
    fn a_record_it_cannot_read_refuses_and_a_partial_or_an_item_of_no_plan_is_not_checked() {
        let c = Script::new();
        c.on("notes log --days 7 --json", 1, "", "");
        let (why, _) = loose_of(OPEN, true, false);
        assert!(
            why.starts_with("could not read the rows ship filed (notes log, notes board)"),
            "{why}"
        );
        // the plan is the item's plan:, not --plan; with none, or on a --partial landing, nothing is read
        let c = Script::new();
        assert_eq!(loose_of(OPEN, false, false).0, "");
        assert_eq!(loose_of(OPEN, true, true).0, "");
        assert!(c.log().is_empty());
    }
}
