//! Two steps of an add (add.rs) as one call each: `resolve`, the project, credit, named row,
//! weight and slug of the add, and `admit`, whether it may be filed and on what it waits. Each composes
//! the ops the bash steps used to call one by one (named_row, slugify, add_gates, board_gates, start_gate,
//! check_after, land_step, job_keep_gates), with the project, weight and landing-after reads they made in
//! bash. What add.rs reads from bash before the call and passes in: the caller (lib/caller.sh), the tmux
//! and host probes of a hand start (glue hand-session), and from add --plan a plan's epic (planfile::epic).

use super::addcheck::named_row;
use super::gate::find_item;
use super::hold::{Eval, World};
use super::owners::own_refs;
use super::takes::{slugify, word_list, SLUG_MAX, SLUG_TEXT_MAX};
use super::{admit, store, writers};
use crate::queue_item::refs::land_objects;
use crate::queue_item::refs::pr_list;
use project_map::Registry;
use std::path::Path;

/// `trackers.<name>.<key>` as a non-empty string, the scalar `agent-core project field` read.
fn field<'a>(reg: &'a Registry, name: &str, key: &str) -> Option<&'a str> {
    reg.tracker(name)?
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

/// The project an item is filed under, or None when dispatch could not start it: another spelling becomes
/// its project (an unknown name stays as given), a repo key with an `owner` becomes that lab project
/// (dotfiles has no sheet; its work counts on agent-runtime's), and the project must reach a checkout
/// through the registry. With no map file there is nothing to ask; one that cannot be read resolves nothing.
pub fn project_resolve(map: &Path, reg: Option<&Registry>, name: &str) -> Option<String> {
    if !map.is_file() {
        return Some(name.to_string());
    }
    let reg = reg?;
    let key = reg.lookup(name).unwrap_or(name);
    let key = field(reg, key, "owner").unwrap_or(key);
    (!key.is_empty() && reg.repo_path(key).is_some()).then(|| key.to_string())
}

/// The project the item's own evidence names: the sheet its row is on (`from: board:<p>:<key>`), else the
/// sheet whose row code `epic` (`<code>-<N>`) carries; when that project shares `project`'s checkout.
/// Else `project`.
pub fn project_credit(
    map: &Path,
    reg: Option<&Registry>,
    project: &str,
    from: &str,
    epic: &str,
) -> String {
    let own = || project.to_string();
    let Some(r) = reg else { return own() };
    let named = match from.strip_prefix("board:") {
        Some(b) => b.split(':').next().unwrap_or("").to_string(),
        None if !epic.is_empty() => {
            let code = epic.rsplit_once('-').map_or(epic, |(c, _)| c);
            r.of_code(code).unwrap_or("").to_string()
        }
        None => String::new(),
    };
    if named.is_empty() || named == project {
        return own();
    }
    let Some(p) = project_resolve(map, reg, &named) else {
        return own();
    };
    match (r.repo_path(project), r.repo_path(&p)) {
        (Some(a), Some(b)) if a == b => p,
        _ => own(),
    }
}

/// heavy or light, for an item added without --weight. Heavy: a plan session (it holds the whole plan), an
/// item that carries two or more phases, or a checkout that is a Unity project (a session there runs an
/// editor and pool gates). A job holds no run unit. Else light.
pub fn weight_of(reg: Option<&Registry>, project: &str, mode: &str, phases: &str) -> &'static str {
    if mode == "job" {
        return "light";
    }
    if mode == "plan" || phases.split_whitespace().count() >= 2 {
        return "heavy";
    }
    let unity = reg.and_then(|r| r.repo_path(project)).is_some_and(|d| {
        Path::new(d)
            .join("ProjectSettings/ProjectVersion.txt")
            .is_file()
    });
    if unity {
        "heavy"
    } else {
        "light"
    }
}

/// What `resolve` reads: cmd_add's options as given, and its task text.
pub struct Resolve<'a> {
    pub project: &'a str,
    pub from: &'a str,
    pub row: &'a str,
    /// The epic as given, else the plan's (planfile::epic).
    pub epic: &'a str,
    pub want: &'a str,
    /// AQ_ITEM_PLAN: the add is a phase of this plan.
    pub plan: &'a str,
    pub title: &'a str,
    pub slug: &'a str,
    pub weight: &'a str,
    pub mode: &'a str,
    /// AQ_ITEM_PHASES.
    pub phases: &'a str,
    pub text: &'a str,
}

/// The add resolved: what cmd_add's locals become.
#[derive(Debug, PartialEq, Eq)]
pub struct Resolved {
    /// The project the item is credited to (project_credit of `resolved`).
    pub project: String,
    /// The project as given, resolved through the map.
    pub resolved: String,
    /// The one row the title names, linked at the story step, and the project its code credits.
    pub named: String,
    pub named_project: String,
    pub weight: String,
    pub slug: String,
    /// The slug was cut from the task text, no --slug given.
    pub slug_from_text: bool,
}

/// add_resolve: the project (the working directory's when none is given), its credit, the row a title
/// names, the weight and the slug. `cwd`: the project of the working directory, asked only with none given.
pub fn resolve(
    map: &Path,
    reg: Option<&Registry>,
    r: &Resolve,
    cwd: impl FnOnce() -> String,
) -> Result<Resolved, String> {
    let given = if r.project.is_empty() {
        cwd()
    } else {
        r.project.to_string()
    };
    if given.is_empty() {
        return Err("no --project, and this directory is not a repo project-map knows".into());
    }
    let resolved = project_resolve(map, reg, &given).ok_or_else(|| {
        format!(
            "unknown project: {given} (no checkout for it in {})",
            map.display()
        )
    })?;
    let row_or_epic = if r.row.is_empty() { r.epic } else { r.row };
    let project = project_credit(map, reg, &resolved, r.from, row_or_epic);
    // A title naming one row is linked at the story step, after admission, on the board of the project
    // that row's code credits.
    let (mut named, mut named_project) = (String::new(), String::new());
    if [r.row, r.epic, r.want, r.plan].iter().all(|s| s.is_empty()) {
        let title = if r.title.is_empty() {
            r.text.split('\n').next().unwrap_or("")
        } else {
            r.title
        };
        if let Some(id) = named_row(title) {
            named_project = project_credit(map, reg, &resolved, r.from, &id);
            named = id;
        }
    }
    let weight = if r.weight.is_empty() {
        weight_of(reg, &project, r.mode, r.phases).to_string()
    } else {
        r.weight.to_string()
    };
    let slug_from_text = r.slug.is_empty();
    let slug = if slug_from_text {
        slugify(r.text, SLUG_TEXT_MAX)
    } else {
        slugify(r.slug, SLUG_MAX)
    };
    if slug.is_empty() {
        return Err("could not derive a slug; pass --slug".into());
    }
    Ok(Resolved {
        project,
        resolved,
        named,
        named_project,
        weight,
        slug,
        slug_from_text,
    })
}

/// The text names a landing: `land` or `landing`, either case of its first letter, as a word of its own
/// (`(^|[^A-Za-z])[Ll]and(ing)?([^A-Za-z]|$)`).
fn names_landing(text: &str) -> bool {
    let b = text.as_bytes();
    let not_alpha = |i: usize| b.get(i).is_none_or(|c| !c.is_ascii_alphabetic());
    (0..b.len()).any(|i| {
        let start = i == 0 || !b[i - 1].is_ascii_alphabetic();
        let land = matches!(b[i], b'L' | b'l') && b[i + 1..].starts_with(b"and");
        start && land && (not_alpha(i + 4) || (b[i + 4..].starts_with(b"ing") && not_alpha(i + 7)))
    })
}

/// landing_after: the `after:` of a queue item's session's landing of its own open PR (the item has a `pr:`
/// or `open_pr:`, the text names a landing): the item's own `after:` slugs that are still live, or are a
/// review of another PR not merged yet, so the landing waits on what its item waited on. Nothing for a board pull (`pull`) or any other follow-up.
pub fn landing_after(w: &World, item: &str, pull: bool, text: &str) -> String {
    if item.is_empty() || pull {
        return String::new();
    }
    let Ok(Some(f)) = find_item(&w.dir, item) else {
        return String::new();
    };
    let head = |k: &str| store::header(&f, k).unwrap_or_default();
    if format!("{}{}", head("pr"), head("open_pr")).is_empty() || !names_landing(text) {
        return String::new();
    }
    let mut e = Eval::new(w);
    let own = own_refs(&f);
    word_list(&head("after"))
        .into_iter()
        .filter(|s| match e.after_status(s).as_str() {
            "" => true,
            "ok" => e.unmerged_review(s, &own).is_some(),
            _ => false,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What `admit` reads: the add as resolved, and the caller as lib/caller.sh derives it.
pub struct Admit<'a> {
    pub slug: &'a str,
    pub running: bool,
    pub after: &'a str,
    pub tags: &'a str,
    pub mode: &'a str,
    pub from: &'a str,
    pub from_given: bool,
    /// The row type's title and the first line (add_row_type), and --pr: what land_step reads.
    pub title: &'a str,
    pub line: &'a str,
    pub pr: &'a str,
    pub text: &'a str,
    /// caller_item: the queue item the caller's session works, empty with none.
    pub caller_item: &'a str,
    /// caller_pull: the board's own pull.
    pub pull: bool,
    /// pull_ok on the caller's signals, the land step aside (it is decided here).
    pub pulled: bool,
    /// AQ_ROWS_FILED, as add_gates reads it.
    pub rows_filed: &'a str,
    /// The gates holding a row the phase takes in Waiting: the add waits on them too, filed as that row.
    pub held: &'a str,
    /// The caller's own machinery may queue an item still held: dispatch's adds (a validate item waits
    /// on its author).
    pub queue_holds: bool,
}

/// The add admitted: what cmd_add's locals become.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Admitted {
    pub from: String,
    /// The item slugs the add waits on (the item slugs add_gates kept, else `after` as given).
    pub after: String,
    /// The add is a queue item's landing of its open PR (land_step): work under way.
    pub under_way: bool,
    pub rows: String,
    pub hold: String,
    /// The board gate tags of an add filed as its row.
    pub gates: String,
    /// A pulled add that cannot start now: it goes to the board with `gates`, not into queued/.
    pub held_board: bool,
}

/// add_admit: whether an add may be filed at all, and what it waits on. A --running record is already
/// started: an `after:` it names must have closed ok. Any other add, but a board pull of its own row
/// (promote judged that row's gates the moment before), is gated (add_gates): on queue items it waits in
/// queued/, and on a board row, or with no pull_ok signal, as its row with board gates. A pulled add the
/// human or agent-land makes (not `queue_holds`, not a job, which no row can carry) that waits on anything
/// goes to the board too: the queue holds only work that can start now (the human, 2026-12-18, ar-10197).
/// `land_pull`: the
/// admission row of a land step is on, asked only for a land step. A queue item's session adding with no
/// --from is from the item.
pub fn admit(w: &World, a: &Admit, land_pull: impl FnOnce() -> bool) -> Result<Admitted, String> {
    // The PRs that are the add's own work, as owners.rs own_refs reads them once it is an item.
    let head = if a.title.is_empty() { a.line } else { a.title };
    let mut own = pr_list(a.pr);
    own.extend(land_objects(head));
    let own = own.join(" ");
    let mut out = Admitted {
        from: a.from.to_string(),
        after: a.after.to_string(),
        ..Admitted::default()
    };
    if a.running && !a.after.is_empty() {
        writers::check_after(&w.dir, "", a.after, a.slug)?;
        writers::start_gate(
            Eval::new(w).owning(&own),
            a.slug,
            a.after,
            "",
            "start --running",
            "add it without --running, and it starts once that clears",
            "",
        )?;
    }
    if !a.running {
        let e = Eval::new(w);
        out.under_way = admit::land_step(a.caller_item, a.title, a.line, a.pr, |r| e.pr_state(r));
    }
    if !a.running && (!a.held.is_empty() || !a.pull || !a.from.starts_with("board:")) {
        let after = if a.after.is_empty() {
            landing_after(w, a.caller_item, a.pull, a.text)
        } else {
            a.after.to_string()
        };
        let g = writers::add_gates(w, a.slug, &after, a.tags, a.rows_filed, &own)?;
        let pulled = a.pulled || (out.under_way && land_pull());
        admit::job_keep_gates(a.mode, pulled, &g.rows)?;
        out.held_board = !a.held.is_empty()
            || (a.pulled && !a.queue_holds && a.mode != "job" && !g.hold.is_empty());
        if !g.rows.is_empty() || !pulled || out.held_board {
            let p = writers::Pending {
                slug: a.slug,
                after: &g.items,
                tags: a.tags,
                chain: "",
                verb: "hold",
                keep_after: "",
                own_pr_set: &own,
            };
            let own = writers::board_gates(w, &p, !g.hold.is_empty(), &g.rows)?;
            out.gates = word_list(&format!("{own} {}", a.held)).join(" ");
        }
        (out.after, out.rows, out.hold) = (g.items, g.rows, g.hold);
    }
    if !a.running && !a.from_given && !a.caller_item.is_empty() {
        out.from = format!("item:{}", a.caller_item);
    }
    Ok(out)
}

/// A landing follow-up (`under_way`) inherits at least its parent item's priority, so a finished
/// high/urgent PR is never starved at `low` behind new normal work (ar-12598 / #7773).
pub fn land_priority(dir: &Path, parent: &str, current: &str) -> Option<String> {
    if parent.is_empty() {
        return None;
    }
    let file = find_item(dir, parent).ok()??;
    let p = super::store::field(&file, "priority");
    let (pr, cur) = (
        agent_core::priority::rank(&p)?,
        agent_core::priority::rank(current)?,
    );
    (pr < cur).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::super::writers::fixture::{done, item, world};
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    /// A map with a dotfiles repo owned by agent-runtime (code ar), a game sharing no checkout (code gm),
    /// and a Unity checkout.
    fn map(s: &Scratch) -> (std::path::PathBuf, Registry) {
        let d = &s.0;
        let unity = d.join("unity");
        write(
            &unity.join("ProjectSettings/ProjectVersion.txt"),
            "m_EditorVersion: 6\n",
        );
        let json = format!(
            r#"{{"paths":{{"{d}/dot":"dotfiles","{d}/game":"game","{u}":"uni"}},
            "trackers":{{"agent-runtime":{{"repo":"dotfiles","code":"ar"}},"dotfiles":{{"owner":"agent-runtime","names":["dots"]}},
            "game":{{"code":"gm"}},"uni":{{}},"notes-only":{{"code":"no"}}}}}}"#,
            d = d.display(),
            u = unity.display()
        );
        let p = d.join("map.json");
        write(&p, &json);
        (p.clone(), Registry::from_path(&p).unwrap())
    }

    #[test]
    fn project_resolve_follows_owner_and_needs_a_checkout() {
        let s = Scratch::new("addsteps-resolve");
        let (m, r) = map(&s);
        let r = Some(&r);
        assert_eq!(
            project_resolve(&m, r, "dotfiles").as_deref(),
            Some("agent-runtime")
        );
        assert_eq!(project_resolve(&m, r, "game").as_deref(), Some("game"));
        assert_eq!(project_resolve(&m, r, "notes-only"), None, "no checkout");
        assert_eq!(project_resolve(&m, r, "nope"), None);
        let none = s.0.join("absent.json");
        assert_eq!(
            project_resolve(&none, None, "nope").as_deref(),
            Some("nope"),
            "no map, nothing to ask"
        );
        assert_eq!(
            project_resolve(&m, None, "game"),
            None,
            "an unread map resolves nothing"
        );
    }

    #[test]
    fn credit_goes_to_a_board_or_epic_project_on_the_same_checkout() {
        let s = Scratch::new("addsteps-credit");
        let (m, r) = map(&s);
        let r = Some(&r);
        // dotfiles resolves to agent-runtime; credit from a game board does not share its checkout.
        assert_eq!(
            project_credit(&m, r, "agent-runtime", "board:game:k", ""),
            "agent-runtime"
        );
        assert_eq!(
            project_credit(&m, r, "agent-runtime", "human", "gm-4"),
            "agent-runtime"
        );
        assert_eq!(project_credit(&m, r, "uni", "board:dotfiles:k", ""), "uni");
        // A board on the same checkout (dotfiles's rows are agent-runtime's) credits it.
        assert_eq!(
            project_credit(&m, r, "dotfiles", "board:agent-runtime:k", ""),
            "agent-runtime"
        );
        assert_eq!(
            project_credit(&m, r, "dotfiles", "human", "ar-12"),
            "agent-runtime"
        );
        assert_eq!(project_credit(&m, r, "game", "human", ""), "game");
    }

    #[test]
    fn weight_is_heavy_for_a_plan_two_phases_or_unity() {
        let s = Scratch::new("addsteps-weight");
        let (_, r) = map(&s);
        let r = Some(&r);
        assert_eq!(weight_of(r, "uni", "job", ""), "light");
        assert_eq!(weight_of(r, "game", "plan", ""), "heavy");
        assert_eq!(weight_of(r, "game", "oneshot", "1 2"), "heavy");
        assert_eq!(weight_of(r, "game", "oneshot", "1"), "light");
        assert_eq!(weight_of(r, "uni", "oneshot", ""), "heavy");
        assert_eq!(weight_of(None, "uni", "oneshot", ""), "light");
    }

    fn ask<'a>(text: &'a str) -> Resolve<'a> {
        Resolve {
            project: "dots",
            from: "human",
            row: "",
            epic: "",
            want: "",
            plan: "",
            title: "",
            slug: "",
            weight: "",
            mode: "oneshot",
            phases: "",
            text,
        }
    }

    #[test]
    fn resolve_reads_the_project_credit_named_row_weight_and_slug() {
        let s = Scratch::new("addsteps-add");
        let (m, r) = map(&s);
        let got = resolve(
            &m,
            Some(&r),
            &ask("Fix the thing (ar-12)\nmore"),
            String::new,
        )
        .unwrap();
        assert_eq!(
            got,
            Resolved {
                project: "agent-runtime".into(),
                resolved: "agent-runtime".into(),
                named: "ar-12".into(),
                named_project: "agent-runtime".into(),
                weight: "light".into(),
                slug: "fix-the-thing-ar-12".into(),
                slug_from_text: true,
            }
        );
        let mut a = ask("t");
        (a.slug, a.epic) = ("My Slug", "ar-1");
        let got = resolve(&m, Some(&r), &a, String::new).unwrap();
        assert_eq!(
            (got.slug.as_str(), got.slug_from_text, got.named.as_str()),
            ("my-slug", false, "")
        );
        // An explicit --slug is a join key (validate-<item>-<head8>): it keeps its whole name, cut only
        // at SLUG_MAX, while one cut from the text stops at slugify's 40.
        let long = "a".repeat(60);
        let mut a = ask(&long);
        assert_eq!(
            resolve(&m, Some(&r), &a, String::new).unwrap().slug.len(),
            40
        );
        a.slug = &long;
        assert_eq!(resolve(&m, Some(&r), &a, String::new).unwrap().slug, long);
    }

    #[test]
    fn resolve_refuses_no_project_an_unknown_one_and_no_slug() {
        let s = Scratch::new("addsteps-refuse");
        let (m, r) = map(&s);
        let mut a = ask("t");
        a.project = "";
        let e = resolve(&m, Some(&r), &a, String::new).unwrap_err();
        assert!(e.starts_with("no --project"), "{e}");
        assert_eq!(
            resolve(&m, Some(&r), &a, || "game".into()).unwrap().project,
            "game",
            "the cwd's"
        );
        a.project = "nope";
        let e = resolve(&m, Some(&r), &a, String::new).unwrap_err();
        assert!(
            e.starts_with("unknown project: nope (no checkout for it in "),
            "{e}"
        );
        let e = resolve(&m, Some(&r), &ask("!!!"), String::new).unwrap_err();
        assert_eq!(e, "could not derive a slug; pass --slug");
    }

    #[test]
    fn names_landing_is_the_word_land_or_landing() {
        for t in ["land #5", "Land it", "x landing", "go: land", "(landing)"] {
            assert!(names_landing(t), "{t}");
        }
        for t in ["landed", "island", "landings", "Lander", "lan"] {
            assert!(!names_landing(t), "{t}");
        }
    }

    #[test]
    fn landing_after_keeps_the_items_live_after_slugs() {
        let s = Scratch::new("addsteps-landing");
        let w = world(&s);
        item(&w, "running", "me", "pr: o/r#5\nafter: live, gone\n");
        item(&w, "queued", "live", "");
        done(&w, "gone", "ok", "");
        assert_eq!(landing_after(&w, "me", false, "land #5"), "live");
        assert_eq!(landing_after(&w, "me", true, "land #5"), "", "a board pull");
        assert_eq!(landing_after(&w, "me", false, "fix it"), "", "no landing");
        assert_eq!(landing_after(&w, "", false, "land"), "");
        item(&w, "running", "nopr", "after: live\n");
        assert_eq!(
            landing_after(&w, "nopr", false, "land"),
            "",
            "no PR to land"
        );
    }

    fn add<'a>() -> Admit<'a> {
        Admit {
            slug: "new",
            running: false,
            after: "",
            tags: "",
            mode: "oneshot",
            from: "human",
            from_given: false,
            title: "a task",
            line: "a task",
            pr: "",
            text: "a task",
            caller_item: "",
            pull: false,
            pulled: true,
            rows_filed: "",
            held: "",
            queue_holds: true,
        }
    }

    // ar-11105: an add waits for the merge of a PR it only follows, never of the one it lands.
    #[test]
    fn admit_holds_an_add_on_a_review_only_when_the_pr_is_not_its_own() {
        let s = Scratch::new("addsteps-review");
        let w = world(&s);
        done(&w, "v", "ok", "tags: validate\nreview_pr: o/r#7\n");
        let try_add = |running: bool, line: &str, pr: &str| {
            let mut a = add();
            (a.running, a.after, a.queue_holds) = (running, "v", true);
            (a.title, a.line, a.text, a.pr) = (line, line, line, pr);
            admit(&w, &a, || false)
        };
        let held = try_add(false, "land o/s#1 once o/r#7 merges", "").unwrap();
        assert_eq!(held.hold, "pr/o/r/7 not merged, which v reviewed");
        assert_eq!(try_add(false, "land o/r#7 (b)", "").unwrap().hold, "");
        assert!(try_add(true, "carry on", "").is_err());
        assert!(try_add(true, "carry on", "o/r#7").is_ok());
        // A landing its session files waits on what its item waits on: that merge, unless it is the item's own.
        let after = |pr: &str| {
            item(&w, "running", "me", &format!("after: v\npr: {pr}\n"));
            landing_after(&w, "me", false, "land it")
        };
        assert_eq!(after("o/s#1"), "v");
        assert_eq!(after("o/r#7"), "");
    }

    #[test]
    fn admit_gates_an_add_and_names_board_gates_only_off_the_pull() {
        let s = Scratch::new("addsteps-admit");
        let w = world(&s);
        item(&w, "queued", "dep", "row: ar:ar-7\n");
        let mut a = add();
        a.after = "dep";
        let got = admit(&w, &a, || unreachable!("no land step")).unwrap();
        assert_eq!((got.after.as_str(), got.gates.as_str()), ("dep", ""));
        assert!(!got.hold.is_empty(), "it waits on dep");
        a.pulled = false;
        let got = admit(&w, &a, || false).unwrap();
        assert!(!got.gates.is_empty(), "filed as its row, gated: {got:?}");
        a.after = "nosuch";
        let e = admit(&w, &a, || false).unwrap_err();
        assert!(e.contains("no item has that slug"), "{e}");
    }

    #[test]
    fn admit_sends_a_held_pulled_add_to_the_board_with_its_gate() {
        let s = Scratch::new("addsteps-held");
        let w = world(&s);
        item(&w, "queued", "dep", "row: ar:ar-7\n");
        item(&w, "queued", "rowless", "");
        let mut a = add();
        (a.after, a.queue_holds) = ("dep", false);
        let got = admit(&w, &a, || unreachable!("no land step")).unwrap();
        assert!(got.held_board, "the human's add waits on dep: {got:?}");
        assert!(got.gates.split(' ').any(|g| g == "after/ar-7"), "{got:?}");
        a.after = "rowless";
        let got = admit(&w, &a, || unreachable!("no land step")).unwrap();
        assert_eq!(
            (got.held_board, got.gates.as_str()),
            (true, "after/rowless")
        );
        // NEGATIVE CONTROL: a job keeps its hold in queued/ (no row carries --run), dispatch's own add
        // is the reap's, and an add that can start now is queued.
        (a.after, a.mode) = ("dep", "job");
        assert!(!admit(&w, &a, || unreachable!()).unwrap().held_board);
        (a.mode, a.queue_holds) = ("oneshot", true);
        assert!(!admit(&w, &a, || unreachable!()).unwrap().held_board);
        done(&w, "ok1", "ok", "");
        (a.after, a.queue_holds) = ("ok1", false);
        let got = admit(&w, &a, || unreachable!()).unwrap();
        assert_eq!((got.held_board, got.gates.as_str()), (false, ""));
    }

    #[test]
    fn admit_a_running_record_waits_on_nothing_and_a_session_add_is_from_its_item() {
        let s = Scratch::new("addsteps-running");
        let w = world(&s);
        item(&w, "queued", "dep", "row: ar:ar-7\n");
        let mut a = add();
        (a.running, a.after) = (true, "dep");
        let e = admit(&w, &a, || false).unwrap_err();
        assert!(e.contains("so it cannot start --running"), "{e}");
        done(&w, "ok1", "ok", "");
        a.after = "ok1";
        let got = admit(&w, &a, || false).unwrap();
        assert_eq!((got.from.as_str(), got.gates.as_str()), ("human", ""));
        let mut a = add();
        a.caller_item = "sess";
        assert_eq!(admit(&w, &a, || false).unwrap().from, "item:sess");
        a.from_given = true;
        assert_eq!(admit(&w, &a, || false).unwrap().from, "human");
    }

    #[test]
    fn admit_skips_the_gates_of_a_board_pull_and_keeps_a_job_off_the_board() {
        let s = Scratch::new("addsteps-pull");
        let w = world(&s);
        let mut a = add();
        (a.pull, a.from, a.after) = (true, "board:ar:ar-1", "nosuch");
        assert_eq!(
            admit(&w, &a, || false).unwrap().after,
            "nosuch",
            "promote judged the gates"
        );
        let mut a = add();
        (a.mode, a.pulled) = ("job", false);
        let e = admit(&w, &a, || false).unwrap_err();
        assert!(
            e.starts_with("--mode job goes straight into the queue only"),
            "{e}"
        );
    }

    #[test]
    fn admit_reads_a_land_step_as_pulled_when_its_row_is_on() {
        let s = Scratch::new("addsteps-land");
        let w = world(&s);
        let mut a = add();
        (a.caller_item, a.title, a.line, a.pr, a.pulled) =
            ("me", "land #5", "land o/r#5", "o/r#5", false);
        let got = admit(&w, &a, || true).unwrap();
        assert!(got.under_way);
        assert_eq!(got.gates, "", "its land step is pulled");
        let mut a = add();
        (a.pulled, a.after) = (false, "");
        item(&w, "queued", "dep", "row: ar:ar-7\n");
        a.after = "dep";
        let got = admit(&w, &a, || panic!("no land step, so its row is never asked")).unwrap();
        assert!(!got.under_way);
        assert!(!got.gates.is_empty(), "no signal: filed as its row");
    }

    #[test]
    fn land_priority_raises_low_lander_to_parents_priority() {
        let s = Scratch::new("addsteps-land-prio");
        let w = world(&s);
        item(&w, "running", "parent-high", "priority: high\n");
        item(&w, "running", "parent-low", "priority: low\n");
        assert_eq!(
            land_priority(&w.dir, "parent-high", "low").as_deref(),
            Some("high"),
            "low lander rises to high parent"
        );
        assert_eq!(
            land_priority(&w.dir, "parent-high", "normal").as_deref(),
            Some("high"),
            "normal lander rises to high parent"
        );
        assert_eq!(
            land_priority(&w.dir, "parent-high", "high"),
            None,
            "same priority unchanged"
        );
        assert_eq!(
            land_priority(&w.dir, "parent-high", "urgent"),
            None,
            "higher explicit priority never lowered"
        );
        assert_eq!(
            land_priority(&w.dir, "parent-low", "normal"),
            None,
            "low parent never lowers normal lander"
        );
        assert_eq!(land_priority(&w.dir, "", "low"), None);
    }
}
