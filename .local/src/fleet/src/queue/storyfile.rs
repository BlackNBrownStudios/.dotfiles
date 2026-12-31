//! file_story, link_row, prior_story and brief_to_row: an add's row filed or linked.

use super::planscan::{is_mark, is_taken, taken_mark};
use super::story::{
    bare_words, board_feed, board_waiting, call, feed_row, in_waiting, last_line, merged,
    project_board, row_brief, triple, Extra, Notes, Said,
};
use super::writers::row_shaped;
use super::{hold, store};
use agent_core::priority;
use fleet_base::json::Value;
use project_map::Registry;
use std::path::Path;

/// epic_tag: whether a row may be tagged `#of/<epic>`: the epic's code is the board's, or the board's own
/// sheet holds it open (ar-4938 sits on the home-config sheet, so its verify row got no #of/).
pub fn epic_tag(n: &dyn Notes, epic: &str, code: &str, lab: &str, project: &str) -> bool {
    if epic.is_empty() {
        return false;
    }
    if epic.rsplit_once('-').map_or(epic, |(c, _)| c) == code {
        return true;
    }
    let (_, out) = call(n, lab, &["ptask", project, "epics"]);
    out.contains(&format!("id:{epic} "))
}

/// story_overlap: the live item notes reported the new row is like (`overlaps <slug> (...)`, ar-7421).
fn story_overlap(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let rest = l.strip_prefix("overlaps ")?;
        let (slug, _) = rest.split_once(' ')?;
        Some(slug.to_string())
    })
}

// ---------------------------------------------------------------------------------------------
// Filing a row

/// What file_story is given: the add's values, each as the bash arguments and environment held it.
#[derive(Default)]
pub struct Filing<'a> {
    pub project: &'a str,
    pub title: &'a str,
    pub priority: &'a str,
    pub epic: &'a str,
    /// The channel of a human's want, or empty.
    pub want: &'a str,
    pub body: &'a str,
    /// Non-empty files the row un-started (an add the queue does not take).
    pub keep: &'a str,
    /// Board gate tags, space-separated, no `#`.
    pub gates: &'a str,
    /// The item's tags.
    pub tags: &'a str,
    pub item: &'a str,
    /// AQ_ITEM_PLAN, AQ_ITEM_TAKES, AQ_STORY_WHY.
    pub plan: &'a str,
    pub takes: &'a str,
    pub why: &'a str,
    /// AQ_STORY_OWED, AQ_ADD_REPEAT, AQ_OVERLAP_OUT and caller_in_session as set.
    pub owed: bool,
    pub repeat: bool,
    pub overlap_out: bool,
    pub in_session: bool,
}

/// Whether a row's item goes through a locked sprint's interrupt lane.
fn interrupt_tag(tags: &str) -> bool {
    let t = format!(" {tags} ");
    t.contains(" interrupt ") || t.contains(" #interrupt ")
}

/// The board tag (no `#`) of each `needs:<x>` item tag, `needs/<x>`: a needs tag routes the item, it is no
/// gate, so it rides on the row. A row that goes to the outbox is filed by triage and promoted as a new item
/// whose tags come from the row (dispatch/promote_tags.rs), so without it the tag is lost (ar-9651: a
/// needs:workflow-scope row could start on a host whose gh token cannot push workflows).
fn needs_tags(tags: &str) -> Vec<String> {
    tags.split_whitespace()
        .filter_map(|t| t.strip_prefix("needs:"))
        .filter(|x| hashtag(x))
        .map(|x| format!("needs/{x}"))
        .collect()
}

/// A gate or tag a hashtag can carry: `^[A-Za-z0-9][A-Za-z0-9_/-]*$`.
fn hashtag(s: &str) -> bool {
    let mut cs = s.chars();
    cs.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && cs.all(|c| c.is_ascii_alphanumeric() || "_/-".contains(c))
}

/// The rows a phase takes that are open on the board or in Waiting, each with its project, in the order the
/// phase lists them, one gated on another of them after the rest: the first is the one the rest wait on. One
/// another phase left on the board runs on is that phase's.
fn open_takes(n: &dyn Notes, takes: &str) -> Vec<(String, String)> {
    let Some(feed) = board_waiting(n) else {
        return Vec::new();
    };
    let mut rows: Vec<(&str, &Value)> = takes
        .split_whitespace()
        .filter(|id| row_shaped(id))
        .filter_map(|id| {
            let r = feed.at("rows").items().iter().find(|r| {
                r.at("id").as_str() == Some(id) && r.at("state").as_str() == Some("open")
            })?;
            (!is_taken(r)).then_some((id, r))
        })
        .collect();
    let ids: Vec<&str> = rows.iter().map(|(id, _)| *id).collect();
    rows.sort_by_key(|(_, r)| {
        let mut tags = r.at("tags").items().iter().filter_map(Value::as_str);
        let behind = tags.any(|t| t.strip_prefix("after/").is_some_and(|a| ids.contains(&a)));
        (behind, in_waiting(r))
    });
    rows.into_iter()
        .map(|(id, r)| (id.to_string(), r.at("project").text()))
        .collect()
}

/// The first taken row a phase runs on and the others it makes wait: what `take_rows` found.
struct Taken {
    take: (String, String, String),
    rest: Vec<(String, String, String)>,
}

/// A phase that takes rows runs on the first open one no live item runs (ar-6672); each other open
/// taken row waits on it. `owned` says whether a live item already works `<board>:<id>`, or `Err` when
/// the queue could not be read: no row is then taken or filed, since an owner that cannot be seen is
/// not a free row.
fn take_rows(
    n: &dyn Notes,
    reg: &Registry,
    owned: &dyn Fn(&str) -> Result<bool, ()>,
    takes: &str,
) -> Result<Option<Taken>, ()> {
    let mut take = None;
    let mut rest = Vec::new();
    for (r, tp) in open_takes(n, takes) {
        let (rp, rl, _) = project_board(reg, &tp);
        if rl.is_empty() || owned(&format!("{rp}:{r}"))? {
            continue;
        }
        if take.is_none() {
            take = Some((rp, rl, r));
        } else {
            rest.push((rp, rl, r));
        }
    }
    Ok(take.map(|take| Taken { take, rest }))
}

/// What one filing works with: its notes, its values, the board it goes on and its gate tags.
struct Target<'a> {
    n: &'a dyn Notes,
    f: &'a Filing<'a>,
    project: String,
    lab: String,
    /// The row is left on the board, not started.
    keep: bool,
    gates: String,
    gate_tags: Vec<String>,
}

impl Target<'_> {
    fn start(&self, id: &str) -> bool {
        call(
            self.n,
            &self.lab,
            &["ptask", &self.project, "--owner", "agent", "start", id],
        )
        .0 == 0
    }

    /// A held add's new row an `after/`, `at/` or `ask/` gate holds goes off the board into its sheet's
    /// `## Waiting`, as `gate_row` moves a gated twin, so no open Tasks row is held (ar-10591). A move that fails
    /// leaves the row open and held on the board, which `agent-queue held-tasks` names; said with the command.
    fn wait(&self, id: &str, said: &mut Said) {
        let waits = self
            .gate_tags
            .iter()
            .any(|g| super::waiting::waiting_gate(g.trim_start_matches('#')));
        if !waits {
            return;
        }
        let (rc, out) = call(
            self.n,
            &self.lab,
            &["ptask", &self.project, "--owner", "agent", "wait", id],
        );
        if rc != 0 {
            said.err.push(format!(
                "agent-queue: story row {id} on {} stays on the board, held: {}; move it by hand: notes ptask {} --owner agent wait {id}",
                self.project,
                last_line(&out),
                self.project
            ));
        }
    }

    fn no_row(&self, said: &mut Said, tail: &str) {
        said.err.push(format!(
            "agent-queue: no story row filed on {}: {tail}",
            self.project
        ));
    }
}

/// The board's gate tags: the add's, then `interrupt` for an item that goes through a locked sprint's lane.
fn gate_list(f: &Filing) -> (String, Vec<String>) {
    let mut gates = f.gates.to_string();
    if interrupt_tag(f.tags) {
        if !gates.is_empty() {
            gates.push(' ');
        }
        gates.push_str("interrupt");
    }
    let tags = gates.split_whitespace().map(String::from).collect();
    (gates, tags)
}

/// The `--why` of a plan phase's own pass, which notes' intake gate admits from that phase's item
/// (gate.rs `split_admits`, admission row `notes-gate-split`).
pub const PHASE_PASS: &str = "epic-turn";

/// Whether an add is the timed remainder of the caller's own plan phase: the calling item has a
/// plan (`plan`), the add waits on a time (an at gate) and its text names that plan's file. That
/// is the one-shot "Work that can only run later" add, a phase's part sent to run later (P1b of a
/// P1): with no reason the gate refused its outbox line and triage dropped it (ar-11894).
pub fn phase_remainder(plan: &str, tags: &str, text: &str) -> bool {
    let file = plan.rsplit('/').next().unwrap_or_default();
    file.ends_with(".md")
        && tags.split_whitespace().any(super::gatetag::is_time)
        && text.contains(file)
}

/// Who files the row, as notes' `--origin` says it: a want names its channel instead, an add by hand none.
fn origin_of(f: &Filing, keep: bool) -> Option<&'static str> {
    if !f.want.is_empty() {
        None
    } else if !f.plan.is_empty() {
        Some("plan")
    } else if !keep && f.owed {
        Some("agent-queue")
    } else {
        None
    }
}

/// file_story: the row the item closes on merge, as `<board>\t<profile>\t<id>` in `out`, else nothing
/// (a failed write never stops the add), or `gated` (the board's intake refused the row), or
/// `intake` / `inbox` (the row went to the outbox: notes' one intake path, exit 4). With
/// `overlap_out`, `overlaps\t<slug>` comes first when notes names a live item the row is like.
pub fn file_story(
    n: &dyn Notes,
    reg: &Registry,
    owned: &dyn Fn(&str) -> Result<bool, ()>,
    f: &Filing,
) -> Said {
    let mut said = Said::default();
    let (project, lab, code) = project_board(reg, f.project);
    if lab.is_empty() || code.is_empty() {
        return said;
    }
    if !n.present() {
        said.err
            .push("agent-queue: no story row filed: no notes on PATH".into());
        return said;
    }
    let (gates, gate_tags) = gate_list(f);
    let keep = !f.keep.is_empty();
    let t = Target {
        n,
        f,
        project,
        lab,
        keep,
        gates,
        gate_tags,
    };
    if !f.takes.trim().is_empty() {
        match take_rows(n, reg, owned, f.takes) {
            Err(()) => said.err.push(
                "agent-queue: no story row filed: could not check which of the taken rows a live item works"
                    .into(),
            ),
            Ok(Some(taken)) => file_taken(&t, &taken, &mut said),
            Ok(None) => file_new(&t, &code, &mut said),
        }
        return said;
    }
    file_new(&t, &code, &mut said);
    said
}

/// The row a phase takes is the item's row: gated and started, and each other taken row made to wait on it.
/// One left on the board carries the phase's brief, after [`taken_mark`] and the other rows, its priority and
/// its needs, so its promote runs the phase as the add would have queued it and a later add finds it.
fn file_taken(t: &Target, taken: &Taken, said: &mut Said) {
    let (tproj, tlab, take) = &taken.take;
    let row = format!("{tproj}:{take}");
    if !t.gate_tags.is_empty() {
        let (hint, ok) = t.n.gate(&row, tlab, "agent", &t.gate_tags);
        if !ok {
            said.err.push(format!(
                "agent-queue: taken row {take} did not take its gates ({}); add them by hand: {hint}",
                t.gates
            ));
            return;
        }
    }
    if t.keep {
        let closes: Vec<&str> = taken.rest.iter().map(|(_, _, r)| r.as_str()).collect();
        let brief = format!("{}\n{}", taken_mark(&closes), t.f.body);
        said.err
            .extend(brief_to_row(t.n, tproj, tlab, take, &brief).err);
        // Apart from the gates: notes can refuse a priority on a row a sprint holds, and the row waits either way.
        let mut tags = needs_tags(t.f.tags);
        tags.extend(priority::is_word(t.f.priority).then(|| t.f.priority.to_string()));
        if !tags.is_empty() {
            let (hint, ok) = t.n.gate(&row, tlab, "agent", &tags);
            if !ok {
                said.err.push(format!(
                    "agent-queue: taken row {take} did not take the phase's {}, so it is promoted without: {hint}",
                    tags.join(" ")
                ));
            }
        }
    } else if call(
        t.n,
        tlab,
        &["ptask", tproj, "--owner", "agent", "start", take],
    )
    .0 != 0
    {
        said.err.push(format!(
            "agent-queue: taken row {take} on {tproj} could not be started"
        ));
    }
    for (rp, rl, r) in &taken.rest {
        let after = [format!("after/{take}")];
        let (hint, ok) = t.n.gate(&format!("{rp}:{r}"), rl, "agent", &after);
        if !ok {
            said.err.push(format!(
                "agent-queue: taken row {r} on {rp} did not take #after/{take}, so dispatch may pick it beside the phase: {hint}"
            ));
        }
    }
    said.out.push(triple(tproj, tlab, take));
}

/// The arguments of the `ptask ... --owner agent add` that files the row: its details, who files it, then its text.
fn add_args(t: &Target, brief: &str, text: &str) -> Vec<String> {
    let f = t.f;
    let mut args: Vec<String> = ["ptask", &t.project, "--owner", "agent", "add"]
        .map(String::from)
        .to_vec();
    if !brief.is_empty() {
        args.push(format!("--detail={brief}"));
    }
    if !f.item.is_empty() {
        args.push(format!("--detail=item: {}", f.item));
    }
    if !f.want.is_empty() {
        args.extend(["--want".into(), f.want.into()]);
    }
    if let Some(o) = origin_of(f, t.keep) {
        args.extend(["--origin".into(), o.into()]);
    }
    if !f.why.is_empty() {
        args.extend(["--why".into(), f.why.into()]);
    }
    args.extend(["--".into(), text.into()]);
    args
}

/// The hashtags a new row carries after its words: its gates, its needs tags (`needs_tags`), its size
/// (plantags::size_tag; only a new row takes it: a taken or twin row keeps its own).
fn row_tags(t: &Target) -> String {
    let needs = needs_tags(t.f.tags);
    t.gate_tags
        .iter()
        .map(String::as_str)
        .chain(needs.iter().map(String::as_str))
        .chain(super::plantags::size_tag(t.f.tags))
        .map(|g| format!(" #{g}"))
        .collect()
}

/// A new row: proposed, added with the item's brief and tags, then started (or its twin or refusal dealt with).
fn file_new(t: &Target, code: &str, said: &mut Said) {
    let f = t.f;
    let of = if epic_tag(t.n, f.epic, code, &t.lab, &t.project) {
        format!(" #of/{}", f.epic)
    } else {
        String::new()
    };
    // The row's words: no markers or #tags of the task's own, cut to the board's 80 by `notes`.
    let text = bare_words(f.title);
    if text.is_empty() {
        return;
    }
    let (rc, row) = merged(
        t.n,
        &t.lab,
        &[
            "ptask", &t.project, "--owner", "agent", "propose", "--", &text,
        ],
    );
    if rc != 0 {
        t.no_row(said, last_line(&row));
        return;
    }
    let brief = row_brief(&row, f.body).trim_end_matches('\n').to_string();
    let prio_tag = if f.priority.is_empty() {
        String::new()
    } else {
        format!(" #{}", f.priority)
    };
    let args = add_args(t, &brief, &format!("{row}{prio_tag}{of}{}", row_tags(t)));
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let (rc, out) = t.n.call(
        &t.lab,
        &argv,
        &Extra {
            env: vec![("AQ_OVERLAP_SELF", f.item), ("AQ_OVERLAP_PLAN", f.plan)],
            merged: true,
            ..Extra::default()
        },
    );
    let (_, ids) = t.n.call(
        "",
        &["row", "id"],
        &Extra {
            stdin: Some(&format!("{out}\n")),
            ..Extra::default()
        },
    );
    let id = ids.split('\n').next().unwrap_or_default();
    if f.overlap_out {
        if let Some(slug) = story_overlap(&out) {
            said.out.push(format!("overlaps\t{slug}"));
        }
    }
    if added(t, rc, &out, id, &brief, said) {
        said.out.push(triple(&t.project, &t.lab, id));
    }
}

/// What the add's exit means: whether the row is the item's (`id` is it) or nothing is filed.
fn added(t: &Target, rc: i32, out: &str, id: &str, brief: &str, said: &mut Said) -> bool {
    let project = &t.project;
    match rc {
        4 if t.keep => {
            said.refused = last_line(out).to_string();
            said.out.push("inbox".into());
        }
        4 => {
            t.no_row(said, if t.f.want.is_empty() {
                "new work from a session or runner goes to the outbox for triage, so the item has no row"
            } else {
                "a session's want goes to the outbox for triage, so the item has no row"
            });
            said.out.push("intake".into());
        }
        0 if id.is_empty() => said.err.push(format!(
            "agent-queue: story row on {project} has no id, not linked: {}",
            last_line(out)
        )),
        0 => {
            if !t.keep && !t.start(id) {
                said.err.push(format!(
                    "agent-queue: story row {id} on {project} could not be started"
                ));
            }
            if t.keep {
                t.wait(id, said);
            }
            return true;
        }
        3 if id.is_empty() => said.err.push(format!(
            "agent-queue: no story row filed: {}",
            last_line(out)
        )),
        3 => return open_twin(t, out.contains(": - [ ] "), id, brief, said),
        6 => {
            // The board's intake refused it (notes EXIT_GATED): nothing was written.
            let why = last_line(out);
            t.no_row(said, why);
            said.refused = why.to_string();
            said.out.push("gated".into());
        }
        _ => t.no_row(said, last_line(out)),
    }
    false
}

/// The row is already open (notes' exit 3): start it unless a live item already did, or the row is left on
/// the board, and gate it. Whether it is the item's row. A row left on the board (a held add) is never one
/// already started: gating it would hold the work under way and file nothing for the add (`taken`, ar-9798).
fn open_twin(t: &Target, untouched: bool, id: &str, brief: &str, said: &mut Said) -> bool {
    if t.keep && !untouched {
        said.err.push(format!(
            "agent-queue: notes matched this add to the started row {id} on {}, so nothing was filed or gated: if it is the same work, that row already runs; else reword the title so it names its own work",
            t.project
        ));
        said.out.push("taken".into());
        return false;
    }
    if !t.keep && untouched {
        t.start(id);
    }
    if !t.gate_tags.is_empty() {
        let (hint, ok) = t.n.gate(
            &format!("{}:{id}", t.project),
            &t.lab,
            "agent",
            &t.gate_tags,
        );
        if !ok {
            said.err.push(format!(
                "agent-queue: the open row {id} on {} did not take its gates, so nothing was filed: {hint}",
                t.project
            ));
            return false;
        }
    }
    // A --repeat add is new work under its slug, so a twin no item had started takes the add's
    // brief, priority and tags (ar-5138); a session's add leaves the twin as it is (ar-2943).
    if t.f.repeat && untouched && !t.f.in_session {
        refresh_twin(t, id, brief, said);
    }
    true
}

/// A twin that no item had started takes the add's brief, priority and tags; a failure says what to run.
fn refresh_twin(t: &Target, id: &str, brief: &str, said: &mut Said) {
    let (project, lab) = (&t.project, &t.lab);
    if !brief.is_empty() {
        let edit = [
            "ptask",
            project,
            "--owner",
            "agent",
            "edit",
            id,
            &format!("--brief={brief}"),
            "--allow-unbriefed",
        ];
        if call(t.n, lab, &edit).0 != 0 {
            said.err.push(format!(
                "agent-queue: the open row {id} on {project} kept its old brief: rewrite it with notes --profile {lab} ptask {project} --owner agent edit {id} --allow-unbriefed --brief=<the task>"
            ));
        }
    }
    let mut tags: Vec<String> = Some(t.f.priority)
        .filter(|p| !p.is_empty())
        .map(String::from)
        .into_iter()
        .collect();
    for g in t.f.tags.split_whitespace() {
        let g = g.strip_prefix('#').unwrap_or(g);
        if hashtag(g) {
            tags.push(g.to_string());
        }
    }
    tags.extend(needs_tags(t.f.tags));
    if tags.is_empty() {
        return;
    }
    let (hint, ok) = t.n.gate(&format!("{project}:{id}"), lab, "agent", &tags);
    if !ok {
        said.err.push(format!(
            "agent-queue: the open row {id} on {project} kept its old priority and tags: {hint}"
        ));
    }
}

// ---------------------------------------------------------------------------------------------
// Linking a row already filed

/// link_row: an open row of the project's agent board, started now, for an item that works a row already
/// filed: `<board>\t<profile>\t<id>`, or the refusal as `die` said it. `owner` is the slug of a live item that
/// already works `<board>:<id>`, or `Err` when the queue could not be read.
pub fn link_row(
    n: &dyn Notes,
    reg: &Registry,
    map: &str,
    owner: &dyn Fn(&str) -> Result<Option<String>, ()>,
    id: &str,
    project: &str,
) -> Result<String, String> {
    let given = project;
    let (project, lab, code) = project_board(reg, given);
    if lab.is_empty() || code.is_empty() {
        return Err(format!(
            "--row {id}: {given} has no agent board (no lab or code in {map}, nor a board key naming one)"
        ));
    }
    match owner(&format!("{project}:{id}")) {
        Err(()) => {
            return Err(format!(
                "--row {id}: could not check the queue for an item on that row"
            ))
        }
        Ok(Some(taken)) => {
            return Err(format!(
                "--row {id}: {taken} already works that row; to take it over: agent-queue claim {taken}"
            ))
        }
        Ok(None) => {}
    }
    if !n.present() {
        return Err(format!("--row {id}: no notes on PATH"));
    }
    let (rc, out) = merged(
        n,
        &lab,
        &["ptask", &project, "--owner", "agent", "start", id],
    );
    if rc != 0 {
        return Err(format!(
            "--row {id}: not an open row on the {project} agent board: {}",
            last_line(&out)
        ));
    }
    Ok(triple(&project, &lab, id))
}

/// is_epic_row: whether the open or started row `id` of the board project `project` is an epic. An epic is a bundle of rows,
/// never one item's row: an add whose title names one files a row of its own, so a `return --drop` of
/// that item cannot drop the epic (ar-10697). A board that cannot be read says no: link_row then fails
/// on its own `start` as before.
pub fn is_epic_row(n: &dyn Notes, project: &str, id: &str) -> bool {
    board_feed(n, id)
        .and_then(|f| fleet_base::json::parse(&f))
        .is_some_and(|v| {
            v.at("rows").items().iter().any(|r| {
                r.at("project").as_str() == Some(project)
                    && r.at("id").as_str() == Some(id)
                    && agent_core::rows::is_epic(r.at("type").as_str())
                    && matches!(r.at("state").as_str(), Some("open" | "doing"))
            })
        })
}

/// prior_story: the row this slug's last item recorded, when that row is still open on this project's board
/// (started now if it was not): `<board>\t<profile>\t<id>`. A re-queue keeps its row by its id, not its words.
pub fn prior_story(
    n: &dyn Notes,
    reg: &Registry,
    dir: &Path,
    slug: &str,
    project: &str,
) -> Option<String> {
    let f = store::latest_done(dir, slug)?;
    let f = f.to_str()?;
    let row = hold::item_row(f);
    let prof = hold::head(f, "profile");
    let (board, _, _) = project_board(reg, project);
    let key = row.split_once(':').map_or(row.as_str(), |(_, k)| k);
    let from = row.split_once(':').map_or(row.as_str(), |(b, _)| b);
    if from != board || prof.is_empty() || !n.present() {
        return None;
    }
    (call(
        n,
        &prof,
        &["ptask", &board, "--owner", "agent", "start", key],
    )
    .0 == 0)
        .then(|| triple(&board, &prof, key))
}

/// brief_to_row: an item linked to a row already filed carries its task onto it: each line of its brief the
/// row's details lack goes on as a detail line, after the row's own (ar-3159). A brief under a mark line lacks
/// what is not under that mark: a goal the row had before is not the phase's. Warns, never stops.
pub fn brief_to_row(n: &dyn Notes, project: &str, prof: &str, id: &str, task: &str) -> Said {
    let mut said = Said::default();
    let Some(row) = board_feed(n, id).and_then(|f| feed_row(&f, project, id)) else {
        said.err.push(format!(
            "agent-queue: row {id} on {project} was not read, so the item's task is not on it"
        ));
        return said;
    };
    let brief = row_brief(&row.at("text").text(), task);
    let details: Vec<&str> = row
        .at("details")
        .items()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let has = match brief.lines().find(|l| is_mark(l)) {
        Some(mark) => match details.iter().rposition(|d| *d == mark) {
            Some(i) => &details[i..],
            None => &[],
        },
        None => &details[..],
    };
    let add: Vec<String> = brief
        .trim_end_matches('\n')
        .split('\n')
        .filter(|l| !l.trim().is_empty() && !has.contains(l))
        .map(|l| format!("--detail={l}"))
        .collect();
    if add.is_empty() {
        return said;
    }
    let mut args = vec!["ptask", project, "--owner", "agent", "edit", id];
    args.extend(add.iter().map(String::as_str));
    let (rc, out) = merged(n, prof, &args);
    if rc != 0 {
        said.err.push(format!(
            "agent-queue: row {id} on {project} did not take the item's task: {}",
            last_line(&out)
        ));
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::{reg, Fake};
    use crate::queue::writers::fixture::{done, world};
    use fleet_base::test_util::Scratch;

    fn filing<'a>() -> Filing<'a> {
        Filing {
            project: "dotfiles",
            title: "Fix the thing #size/m",
            priority: "high",
            body: "Fix the thing\nmore words",
            item: "fix-thing",
            ..Filing::default()
        }
    }

    fn free(_: &str) -> Result<bool, ()> {
        Ok(false)
    }

    #[test]
    fn a_filed_row_is_proposed_added_and_started() {
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 0, "row ar-9\nfiled"),
        ]);
        let said = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                gates: "after/ar-1",
                tags: "interrupt",
                ..filing()
            },
        );
        assert_eq!(said.out, ["ar\thome\tar-9"]);
        assert!(said.err.is_empty(), "{:?}", said.err);
        assert!(n.saw("home|ptask ar --owner agent propose -- Fix the thing"));
        assert!(
            n.saw("-- Fix the thing #high #after/ar-1 #interrupt"),
            "{:?}",
            n.calls
        );
        assert!(n.saw("--detail=item: fix-thing"));
        assert!(n.saw("env AQ_OVERLAP_SELF=fix-thing"));
        assert!(n.saw("home|ptask ar --owner agent start ar-9"));
        assert!(!n.saw("--origin"), "no plan, no owed work: no origin");
        assert!(n.saw("--detail=more words --detail=item: fix-thing"));
        // Words that are not the body's first line keep the body whole as the brief.
        let n = Fake::new(&[
            ("propose", 0, "Short words"),
            ("--owner agent add", 0, "row ar-9"),
        ]);
        file_story(&n, &reg(), &free, &filing());
        assert!(n.saw("--detail=Fix the thing\nmore words --detail=item: fix-thing"));
    }

    #[test]
    fn a_timed_add_naming_the_callers_plan_is_its_phase_pass() {
        let plan = "/h/.agent/plans/home-config/pi5-master-cut-ci-api-load.md";
        let text = "P1b read one CI peak's senders from ~/.agent/plans/home-config/pi5-master-cut-ci-api-load.md";
        let at = "at:2026-12-29T11:30 needs:cluster";
        assert!(phase_remainder(plan, at, text));
        // NEGATIVE CONTROLS: no hold, no plan on the caller, another plan's file.
        assert!(!phase_remainder(plan, "needs:cluster", text));
        assert!(!phase_remainder("", at, text));
        assert!(!phase_remainder(
            "/h/.agent/plans/home-config/other.md",
            at,
            text
        ));
        let n = Fake::new(&[("--owner agent add", 0, "row ar-9")]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                why: PHASE_PASS,
                tags: at,
                ..filing()
            },
        );
        assert!(n.saw("--why epic-turn"), "{:?}", n.calls);
    }

    #[test]
    fn who_files_a_row_names_its_origin_and_a_want_names_the_channel() {
        let add = |f: &Filing| {
            let n = Fake::new(&[("--owner agent add", 0, "row ar-9")]);
            file_story(&n, &reg(), &free, f);
            n
        };
        assert!(add(&Filing {
            plan: "p.md",
            ..filing()
        })
        .saw("--origin plan"));
        assert!(add(&Filing {
            owed: true,
            ..filing()
        })
        .saw("--origin agent-queue"));
        assert!(!add(&Filing {
            owed: true,
            keep: "keep",
            ..filing()
        })
        .saw("--origin"));
        let w = add(&Filing {
            want: "chat",
            plan: "p.md",
            owed: true,
            ..filing()
        });
        assert!(w.saw("--want chat") && !w.saw("--origin"));
        assert!(add(&Filing {
            why: "because",
            ..filing()
        })
        .saw("--why because"));
        assert!(
            !add(&Filing {
                keep: "1",
                ..filing()
            })
            .saw("--owner agent start"),
            "a kept row is not started"
        );
    }

    #[test]
    fn a_row_with_no_board_no_words_or_no_notes_files_nothing() {
        let n = Fake::new(&[]);
        assert_eq!(
            file_story(
                &n,
                &reg(),
                &free,
                &Filing {
                    project: "nolab",
                    ..filing()
                }
            ),
            Said::default()
        );
        assert_eq!(
            file_story(
                &n,
                &reg(),
                &free,
                &Filing {
                    title: "#only #tags",
                    ..filing()
                }
            ),
            Said::default()
        );
        assert!(n.calls.borrow().is_empty(), "{:?}", n.calls);
    }

    #[test]
    fn a_proposal_notes_refuses_is_said_with_its_last_line() {
        let n = Fake::new(&[("propose", 2, "first\nno good")]);
        let said = file_story(&n, &reg(), &free, &filing());
        assert_eq!(said.err, ["agent-queue: no story row filed on ar: no good"]);
        assert!(said.out.is_empty());
    }

    #[test]
    fn the_outbox_gate_and_cap_exits_print_what_their_caller_reads() {
        let run = |rc: i32, f: &Filing| {
            let n = Fake::new(&[
                ("propose", 0, "t"),
                ("--owner agent add", rc, "why\nlast line"),
            ]);
            file_story(&n, &reg(), &free, f)
        };
        let s = run(4, &filing());
        assert_eq!(s.out, ["intake"]);
        assert!(s.err[0].ends_with("new work from a session or runner goes to the outbox for triage, so the item has no row"));
        let s = run(
            4,
            &Filing {
                want: "chat",
                ..filing()
            },
        );
        assert!(s.err[0].contains("a session's want goes to the outbox"));
        assert_eq!(
            run(
                4,
                &Filing {
                    keep: "1",
                    ..filing()
                }
            ),
            Said {
                out: vec!["inbox".into()],
                err: vec![],
                refused: "last line".into(),
            }
        );
        let s = run(6, &filing());
        assert_eq!(s.out, ["gated"]);
        assert_eq!(s.err, ["agent-queue: no story row filed on ar: last line"]);
        // The refusal carries notes' own line, since notes' output is read and never printed.
        assert_eq!(s.refused, "last line");
        assert!(run(9, &filing()).refused.is_empty());
        assert_eq!(
            run(9, &filing()).err,
            ["agent-queue: no story row filed on ar: last line"]
        );
        let s = run(0, &filing());
        assert_eq!(
            s.err,
            ["agent-queue: story row on ar has no id, not linked: last line"]
        );
        assert!(s.out.is_empty());
    }

    #[test]
    fn an_inboxed_add_keeps_its_needs_tags_on_the_line_triage_files() {
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 4, "inboxed"),
        ]);
        let said = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                tags: "validate needs:workflow-scope needs:cluster",
                ..filing()
            },
        );
        assert_eq!(said.out, ["intake"]);
        assert!(
            n.saw("-- Fix the thing #high #needs/workflow-scope #needs/cluster"),
            "{:?}",
            n.calls
        );
        assert!(needs_tags("validate size/s").is_empty());
    }

    #[test]
    fn overlaps_come_before_the_row_when_asked() {
        let n = Fake::new(&[(
            "--owner agent add",
            0,
            "row ar-9\noverlaps other-item (like ar-2)",
        )]);
        let f = Filing {
            overlap_out: true,
            ..filing()
        };
        assert_eq!(
            file_story(&n, &reg(), &free, &f).out,
            ["overlaps\tother-item", "ar\thome\tar-9"]
        );
        assert_eq!(
            file_story(&n, &reg(), &free, &filing()).out,
            ["ar\thome\tar-9"]
        );
    }

    #[test]
    fn an_open_twin_takes_the_interrupt_tag_and_no_plain_one() {
        let twin = "row ar-5\nar-5: - [ ] same words";
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, twin),
        ]);
        let f = Filing {
            tags: "research interrupt",
            ..filing()
        };
        file_story(&n, &reg(), &free, &f);
        assert_eq!(
            n.gated.borrow().as_slice(),
            ["ar:ar-5 home agent interrupt"]
        );
    }

    #[test]
    fn an_open_twin_is_started_gated_and_on_a_repeat_brought_up_to_date() {
        let twin = "row ar-5\nar-5: - [ ] same words";
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, twin),
        ]);
        let f = Filing {
            gates: "hold/x",
            ..filing()
        };
        assert_eq!(file_story(&n, &reg(), &free, &f).out, ["ar\thome\tar-5"]);
        assert!(n.saw("--owner agent start ar-5"));
        assert_eq!(n.gated.borrow().as_slice(), ["ar:ar-5 home agent hold/x"]);
        assert!(
            !n.saw("--owner agent edit"),
            "an add that is not a repeat leaves the twin's brief"
        );

        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, twin),
        ]);
        let f = Filing {
            repeat: true,
            tags: "docs #cleanup cause:x needs:workflow-scope",
            ..filing()
        };
        file_story(&n, &reg(), &free, &f);
        assert!(n.saw("--owner agent edit ar-5 --brief=more words"));
        assert_eq!(
            n.gated.borrow().as_slice(),
            ["ar:ar-5 home agent high,docs,cleanup,needs/workflow-scope"]
        );

        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, twin),
        ]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                in_session: true,
                ..f
            },
        );
        assert!(
            !n.saw("--owner agent edit") && n.gated.borrow().is_empty(),
            "a session's add leaves the twin"
        );
    }

    #[test]
    fn a_twin_a_live_item_started_stays_as_it_is_and_one_that_refuses_its_gates_files_nothing() {
        let twin = "row ar-5\nar-5: - [ ] same words";
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, "row ar-5\nar-5: - [/] started"),
        ]);
        let f = Filing {
            repeat: true,
            ..filing()
        };
        assert_eq!(file_story(&n, &reg(), &free, &f).out, ["ar\thome\tar-5"]);
        assert!(!n.saw("--owner agent start ar-5") && !n.saw("--owner agent edit"));

        let mut n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, twin),
        ]);
        n.gate_ok = false;
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                gates: "hold/x",
                ..filing()
            },
        );
        assert!(s.out.is_empty());
        assert_eq!(s.err, ["agent-queue: the open row ar-5 on ar did not take its gates, so nothing was filed: notes ptask tag ar:ar-5"]);
    }

    /// ar-10591: a held add's new row an after/, at/ or ask/ gate holds goes into its sheet's Waiting at once.
    #[test]
    fn a_held_add_on_a_waiting_gate_moves_its_row_into_waiting() {
        let add = |gates: &str, wait_rc: i32| {
            let n = Fake::new(&[
                ("--owner agent add", 0, "row ar-9"),
                ("--owner agent wait", wait_rc, "no open row ar-9"),
            ]);
            let s = file_story(
                &n,
                &reg(),
                &free,
                &Filing {
                    keep: "1",
                    gates,
                    ..filing()
                },
            );
            (n, s)
        };
        let (n, s) = add("after/ar-1", 0);
        assert!(n.saw("home|ptask ar --owner agent wait ar-9"));
        assert_eq!(s.out, ["ar\thome\tar-9"]);
        assert!(s.err.is_empty(), "{:?}", s.err);
        let (_, s) = add("at/2026-12-22/0900", 1);
        assert_eq!(s.out, ["ar\thome\tar-9"], "the row is still the item's");
        assert_eq!(s.err, ["agent-queue: story row ar-9 on ar stays on the board, held: no open row ar-9; move it by hand: notes ptask ar --owner agent wait ar-9"]);
        // NEGATIVE CONTROL: a gate that is no Waiting family, or a row that is started, stays on the board.
        let (n, _) = add("hold/x", 0);
        assert!(!n.saw("--owner agent wait"));
        let n = Fake::new(&[("--owner agent add", 0, "row ar-9")]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                gates: "after/ar-1",
                ..filing()
            },
        );
        assert!(!n.saw("--owner agent wait") && n.saw("--owner agent start ar-9"));
    }

    /// ar-9798: a held add (the next pass of a stream) whose words notes matched to the pass under way
    /// gates nothing and is no hold on that row.
    #[test]
    fn a_held_add_whose_twin_is_started_files_and_gates_nothing() {
        let twin = "row ar-5\nar-5: - [ ] same words";
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, "row ar-5\nar-5: - [/] started"),
        ]);
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                keep: "1",
                gates: "at/2026-12-22/0900",
                ..filing()
            },
        );
        assert_eq!(s.out, ["taken"]);
        assert!(
            s.err.iter().any(|e| e.contains("started row ar-5")),
            "{:?}",
            s.err
        );
        assert!(n.gated.borrow().is_empty() && !n.saw("--owner agent start"));
        let n = Fake::new(&[
            ("propose", 0, "Fix the thing"),
            ("--owner agent add", 3, twin),
        ]);
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                keep: "1",
                gates: "hold/x",
                ..filing()
            },
        );
        assert_eq!(
            s.out,
            ["ar\thome\tar-5"],
            "NEGATIVE CONTROL: a held add still gates an un-started twin"
        );
        assert_eq!(n.gated.borrow().as_slice(), ["ar:ar-5 home agent hold/x"]);
    }

    #[test]
    fn an_epic_of_the_boards_code_or_one_its_sheet_holds_tags_the_row() {
        let n = Fake::new(&[("ptask ar epics", 0, "id:hc-4 open")]);
        assert!(epic_tag(&n, "ar-12", "ar", "home", "ar"));
        assert!(!n.saw("epics"), "the board's own code needs no read");
        assert!(epic_tag(&n, "hc-4", "ar", "home", "ar"));
        assert!(!epic_tag(&n, "hc-44", "ar", "home", "ar"));
        assert!(!epic_tag(&n, "", "ar", "home", "ar"));
        let n = Fake::new(&[
            ("--owner agent add", 0, "row ar-9"),
            ("epics", 0, "id:hc-4 x"),
        ]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                epic: "hc-4",
                ..filing()
            },
        );
        assert!(n.saw("#high #of/hc-4"));
    }

    #[test]
    fn a_phase_that_takes_rows_runs_on_the_first_free_open_one_and_the_rest_wait_on_it() {
        let board = r#"{"rows":[{"id":"ar-3","state":"open","project":"dotfiles"},
            {"id":"ar-4","state":"open","project":"ar"},{"id":"ar-5","state":"open","project":"ar"},
            {"id":"ar-6","state":"done","project":"ar"}]}"#;
        let n = Fake::new(&[("board --json", 0, board)]);
        let busy = |r: &str| Ok(r == "ar:ar-3");
        let f = Filing {
            takes: "ar-3 ar-4 ar-5 ar-6 bad:id",
            gates: "hold/x",
            ..filing()
        };
        let s = file_story(&n, &reg(), &busy, &f);
        assert_eq!(s.out, ["ar\thome\tar-4"], "{:?}", s.err);
        assert!(n.saw("home|ptask ar --owner agent start ar-4"));
        assert_eq!(
            n.gated.borrow().as_slice(),
            ["ar:ar-4 home agent hold/x", "ar:ar-5 home agent after/ar-4"]
        );
        assert!(
            !n.saw("propose"),
            "a phase files no stand-in for a row it takes"
        );
    }

    #[test]
    fn a_kept_phase_leaves_its_row_and_one_with_nothing_open_to_take_files_its_own() {
        let board = r#"{"rows":[{"id":"ar-4","state":"open","project":"ar"},
            {"id":"ar-6","state":"done","project":"ar"}]}"#;
        let n = Fake::new(&[("board --json", 0, board)]);
        file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                keep: "1",
                takes: "ar-4",
                ..filing()
            },
        );
        assert!(!n.saw("--owner agent start"));
        let n = Fake::new(&[
            ("board --json", 0, board),
            ("--owner agent add", 0, "row ar-9"),
        ]);
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                takes: "ar-6",
                ..filing()
            },
        );
        assert_eq!(s.out, ["ar\thome\tar-9"]);

        let mut n = Fake::new(&[("board --json", 0, board)]);
        n.gate_ok = false;
        let s = file_story(
            &n,
            &reg(),
            &free,
            &Filing {
                takes: "ar-4",
                gates: "hold/x",
                ..filing()
            },
        );
        assert!(
            s.out.is_empty()
                && s.err[0]
                    .starts_with("agent-queue: taken row ar-4 did not take its gates (hold/x)")
        );
    }

    /// ar-3 waits on ar-4, ar-5 on ar-3, and ar-6 on other work.
    const WAITING: &str = r#"{"rows":[{"id":"ar-4","state":"open","project":"ar","text":"Fix x","details":["its own"]}],
            "waiting":[{"id":"ar-3","state":"open","project":"ar","section":"waiting","text":"Fix y","details":["y"],"tags":["after/ar-4"]},
                       {"id":"ar-5","state":"open","project":"ar","section":"waiting","text":"Fix z","tags":["after/ar-3","after/ar-8"]},
                       {"id":"ar-6","state":"open","project":"ar","section":"waiting","text":"Fix w","tags":["after/ar-8"]}]}"#;

    /// A phase that takes `takes` of [`WAITING`] left on the board.
    fn kept(owned: &dyn Fn(&str) -> Result<bool, ()>, takes: &str) -> (Said, Fake) {
        let one = r#"{"rows":[{"id":"ar-3","state":"open","project":"ar","section":"waiting","text":"Fix y","details":["y"]}]}"#;
        let rules = [
            ("board --json --id ar-3", 0, one),
            ("board --json", 0, WAITING),
            ("--owner agent add", 0, "row ar-9"),
        ];
        let n = Fake::new(&rules);
        let f = Filing {
            keep: "keep",
            gates: "after/ar-8",
            priority: "high",
            tags: "needs:cluster",
            body: "Phase 2 of the plan /p.md: do y",
            takes,
            ..filing()
        };
        (file_story(&n, &reg(), owned, &f), n)
    }

    #[test]
    fn a_phase_kept_on_a_row_in_waiting_briefs_it_and_the_next_one_to_take_it_files_its_own() {
        let (s, n) = kept(&free, "ar-3");
        assert_eq!(s.out, ["ar\thome\tar-3"], "{:?}", s.err);
        assert!(n.saw(&format!(
            "edit ar-3 --detail={} --detail=Phase 2 of the plan /p.md: do y",
            taken_mark(&[])
        )));
        assert_eq!(
            n.gated.borrow().as_slice(),
            [
                "ar:ar-3 home agent after/ar-8",
                "ar:ar-3 home agent needs/cluster,high"
            ]
        );
        // NEGATIVE CONTROL: a row another phase is on, live or left on the board, is not taken twice.
        let held = WAITING.replace(r#"["y"]"#, &format!(r#"["y","{}"]"#, taken_mark(&[])));
        let n = Fake::new(&[("board --json", 0, held.as_str())]);
        let got: Vec<String> = open_takes(&n, "ar-3 ar-6")
            .into_iter()
            .map(|t| t.0)
            .collect();
        assert_eq!(got, ["ar-6"]);
        let (s, n) = kept(&|_| Ok(true), "ar-3");
        assert_eq!(s.out, ["ar\thome\tar-9"], "{:?}", s.err);
        assert!(!n.saw("edit ar-3"));
    }

    #[test]
    fn a_phase_kept_on_the_board_runs_on_the_taken_row_the_others_wait_on() {
        // The row the others wait on goes first, so no two of them wait on each other: on Tasks or in Waiting.
        let (s, n) = kept(&free, "ar-5 ar-3 ar-6");
        assert_eq!(s.out, ["ar\thome\tar-3"], "{:?}", s.err);
        assert!(!n
            .gated
            .borrow()
            .iter()
            .any(|g| g == "ar:ar-3 home agent after/ar-5"));
        // A row on Tasks goes before one a gate of its own holds.
        let (s, _) = kept(&free, "ar-6 ar-4");
        assert_eq!(s.out, ["ar\thome\tar-4"], "{:?}", s.err);
        let (s, n) = kept(&free, "ar-3 ar-4");
        assert_eq!(s.out, ["ar\thome\tar-4"], "{:?}", s.err);
        assert_eq!(
            n.gated.borrow().as_slice(),
            [
                "ar:ar-4 home agent after/ar-8",
                "ar:ar-4 home agent needs/cluster,high",
                "ar:ar-3 home agent after/ar-4"
            ]
        );
    }

    #[test]
    fn a_taken_row_whose_owner_cannot_be_seen_is_not_free_and_files_nothing() {
        let board = r#"{"rows":[{"id":"ar-4","state":"open","project":"ar"}]}"#;
        let n = Fake::new(&[("board --json", 0, board)]);
        let blind = |_: &str| Err(());
        let f = Filing {
            takes: "ar-4",
            gates: "hold/x",
            ..filing()
        };
        let s = file_story(&n, &reg(), &blind, &f);
        assert!(s.out.is_empty(), "{:?}", s.out);
        assert_eq!(
            s.err,
            ["agent-queue: no story row filed: could not check which of the taken rows a live item works"]
        );
        assert!(!n.saw("propose") && !n.saw("start") && n.gated.borrow().is_empty());
    }

    #[test]
    fn an_epic_row_is_told_from_an_ordinary_one_by_its_board_type() {
        let feed = r#"{"rows":[{"project":"ar","id":"ar-1","type":"epic","state":"open"},{"project":"ar","id":"ar-2","type":"fix","state":"open"},{"project":"ar","id":"ar-3","type":"epic","state":"done"},{"project":"ar","id":"ar-5","type":"epic","state":"doing"},{"project":"other","id":"x-5","type":"epic","state":"open"},{"project":"ar","id":"x-5","type":"fix","state":"open"}]}"#;
        let n = Fake::new(&[("board --json --id", 0, feed)]);
        assert!(is_epic_row(&n, "ar", "ar-1"));
        assert!(is_epic_row(&n, "ar", "ar-5"), "a started epic is one");
        assert!(!is_epic_row(&n, "ar", "ar-2"), "a fix row is a row");
        assert!(!is_epic_row(&n, "ar", "ar-3"), "a closed epic is not open");
        assert!(!is_epic_row(&n, "ar", "ar-4"), "no such row");
        assert!(
            !is_epic_row(&n, "ar", "x-5"),
            "the epic of another board is not this board's row"
        );
        assert!(
            !is_epic_row(&Fake::new(&[("board", 1, "")]), "ar", "ar-1"),
            "an unread board"
        );
    }

    #[test]
    fn a_row_is_linked_only_when_open_and_free() {
        let r = reg();
        fn own(o: Option<&'static str>) -> impl Fn(&str) -> Result<Option<String>, ()> {
            move |_: &str| Ok(o.map(String::from))
        }
        let n = Fake::new(&[]);
        assert_eq!(
            link_row(&n, &r, "m.json", &own(None), "ar-7", "dotfiles").unwrap(),
            "ar\thome\tar-7"
        );
        assert!(n.saw("home|ptask ar --owner agent start ar-7"));
        let e = link_row(&n, &r, "m.json", &own(Some("other")), "ar-7", "dotfiles").unwrap_err();
        assert_eq!(
            e,
            "--row ar-7: other already works that row; to take it over: agent-queue claim other"
        );
        let e = link_row(&n, &r, "m.json", &|_: &str| Err(()), "ar-7", "dotfiles").unwrap_err();
        assert_eq!(
            e,
            "--row ar-7: could not check the queue for an item on that row"
        );
        assert_eq!(
            n.count("--owner agent start"),
            1,
            "a refused link starts no row"
        );
        let e = link_row(&n, &r, "m.json", &own(None), "x-1", "nolab").unwrap_err();
        assert_eq!(e, "--row x-1: nolab has no agent board (no lab or code in m.json, nor a board key naming one)");
        let n = Fake::new(&[("--owner agent start", 1, "a\nrow is closed")]);
        let e = link_row(&n, &r, "m.json", &own(None), "ar-7", "dotfiles").unwrap_err();
        assert_eq!(
            e,
            "--row ar-7: not an open row on the ar agent board: row is closed"
        );
    }

    #[test]
    fn a_requeue_keeps_the_row_its_last_item_recorded_while_that_row_is_on_the_board() {
        let s = Scratch::new("prior-story");
        let w = world(&s);
        let r = reg();
        let n = Fake::new(&[]);
        assert_eq!(
            prior_story(&n, &r, &w.dir, "x", "dotfiles"),
            None,
            "no done item"
        );
        done(&w, "x", "ok", "row: ar:ar-8\nprofile: home\n");
        assert_eq!(
            prior_story(&n, &r, &w.dir, "x", "dotfiles").unwrap(),
            "ar\thome\tar-8"
        );
        assert!(n.saw("home|ptask ar --owner agent start ar-8"));
        done(&w, "y", "ok", "from: board:ar:ar-2\nprofile: home\n");
        assert!(
            prior_story(&n, &r, &w.dir, "y", "dotfiles").is_some(),
            "a promoted item's row"
        );
        done(&w, "z", "ok", "row: other:ar-8\nprofile: home\n");
        assert_eq!(
            prior_story(&n, &r, &w.dir, "z", "dotfiles"),
            None,
            "another board's row"
        );
        done(&w, "p", "ok", "row: ar:ar-8\n");
        assert_eq!(
            prior_story(&n, &r, &w.dir, "p", "dotfiles"),
            None,
            "no profile"
        );
        let gone = Fake::new(&[("--owner agent start", 1, "")]);
        assert_eq!(
            prior_story(&gone, &r, &w.dir, "x", "dotfiles"),
            None,
            "a row notes will not start"
        );
    }

    #[test]
    fn a_linked_item_adds_the_brief_lines_its_row_lacks() {
        let feed = r#"{"rows":[{"id":"ar-7","project":"ar","state":"open","text":"Do X","details":["kept line"]}]}"#;
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        let s = brief_to_row(
            &n,
            "ar",
            "home",
            "ar-7",
            "Do X\nkept line\n\n  \nnew line\nlast",
        );
        assert!(s.err.is_empty(), "{:?}", s.err);
        assert!(n.saw("home|ptask ar --owner agent edit ar-7 --detail=new line --detail=last"));
        assert_eq!(n.count("--detail=kept line"), 0);
        // Under a mark the brief goes on whole, and once.
        let mark = taken_mark(&[]);
        let brief = format!("{mark}\nPhase 2 of the plan /p.md: y\nkept line");
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        brief_to_row(&n, "ar", "home", "ar-7", &brief);
        assert!(
            n.saw("of the plan /p.md: y --detail=kept line"),
            "{:?}",
            n.calls
        );
        let lines = brief.replace('\n', r#"",""#);
        let held = feed.replace("kept line", &format!(r#"kept line","{lines}"#));
        let n = Fake::new(&[("board --json --id ar-7", 0, held.as_str())]);
        brief_to_row(&n, "ar", "home", "ar-7", &brief);
        assert!(!n.saw("edit"), "{:?}", n.calls);
        let n = Fake::new(&[("board --json --id ar-7", 0, feed)]);
        brief_to_row(&n, "ar", "home", "ar-7", "Do X\nkept line");
        assert!(!n.saw("edit"), "nothing missing, nothing written");
        let n = Fake::new(&[("board --json --id ar-7", 0, feed), ("edit", 2, "no\nbad")]);
        assert_eq!(
            brief_to_row(&n, "ar", "home", "ar-7", "z\nnew").err,
            ["agent-queue: row ar-7 on ar did not take the item's task: bad"]
        );
        let n = Fake::new(&[("board --json --id ar-7", 1, "")]);
        assert_eq!(
            brief_to_row(&n, "ar", "home", "ar-7", "z").err,
            ["agent-queue: row ar-7 on ar was not read, so the item's task is not on it"]
        );
    }
}
