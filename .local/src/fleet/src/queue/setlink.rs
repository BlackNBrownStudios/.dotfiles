//! agent-queue `set` and `link`, native (the bash set they replace is gone). `set` writes an item's
//! fields: each key=value is checked before the queue lock (its shape, a hold tag, a job, a priority, an
//! after:, an end, a PR's claim on the item, a project), then under the lock the owner checks run (a red, a
//! plan phase, a taken row: one live item each) and every field goes on in one rename. The lock is let go
//! before notes writes a row (the priority, a moved row, taken rows), as move does (ar-3025). `link` gives an
//! item with no board row its row and marks it by the item's state. A `project=` is refused for a client's
//! project off its machine, as add is. Forge reads (a PR's body, whether it exists) are still bash, run as
//! `agent-queue glue pr-dir` and `glue pr-view` until the forge client is native (plan P43).

use super::add::{self, Setting};
use super::addcheck::{self, Checks};
use super::additem;
use super::addops::{self, die};
use super::cancelverbs::{stranded, unlanded};
use super::moveverbs::{fatal, stamp_outcome, world, Ends};
use super::owners::{self, Ask, Item};
use super::setverbs::{env, exclusive, find, item_set, synced, who};
use super::{
    addsteps, admit, admitops, closerows, gate, hold, setops, setrows, store, story, storyprio,
    takes, writers,
};
use crate::machine::Machine;
use crate::store::set::{pair, write_header};
use crate::store::text::oneline;
use project_map::Registry;
use std::path::{Path, PathBuf};

const SET_USAGE: &str = "usage: agent-queue set <slug> [--file <done item file>] <key=value>...";
const TAG_USAGE: &str = "usage: agent-queue tag <slug> +<tag>|-<tag>...";
const LINK_USAGE: &str =
    "usage: agent-queue link <slug> <board>:<id> [profile=<p>] [owner=<o>] [--free]";
/// The exit of a forge read that found no such PR or repo (so_pr_view's 3, gh's answer).
const EX_NO_PR: i32 = 3; // mechanism: lib/forge-pr.sh so_pr_view's exit contract

/// The fields a set may write. Identity fields (slug, queued) are not settable: they are what the item is.
/// `from` is, so a project rename can move a board origin, and `title` is, so an item whose plan changed
/// stops showing its old title (one line, as add --title writes it). The board row's own words are its
/// sheet's: `notes ptask edit`.
const SETTABLE: &[&str] = &[
    "asked",
    "asker",
    "title",
    "project",
    "mode",
    "run",
    "priority",
    "tags",
    "type",
    "after",
    "agent",
    "started",
    "review",
    "finished",
    "session",
    "window",
    "account",
    "model",
    "pin",
    "effort",
    "context",
    "size",
    "lane_run",
    "end_reason",
    "salvage",
    "branch",
    "lost",
    "oom",
    "plan",
    "phases",
    "pr",
    "open_pr",
    "merged",
    "landed_by",
    "partial",
    "closing_pr",
    "fix_tries",
    "land_tries",
    "headless_land",
    "partial_parked",
    "own_pr",
    "takeover_tries",
    "provider_tries",
    "rerun_tries",
    "regate_wait",
    "queue_stall",
    "queue_stall_given",
    "steps_read",
    "pr_owner",
    "held_prs",
    "fix_human",
    "merge_ask",
    "cost_usd",
    "gateway_cost_usd",
    "work_min",
    "report",
    "ask",
    "note",
    "status",
    "area",
    "origin",
    "owner",
    "profile",
    "from",
    "touches",
    "row",
    "takes",
    "host",
    "routed",
    "canary",
    "trainee",
    "direct",
    "review_fix",
    "proves_at",
    "validate",
    "review_pr",
    "verdict",
    "verdict_head",
    "outside_hold",
    "outside_cleared",
    "overlaps",
    "intake",
];

/// The keys --file refuses: each one's check or row write reads the slug's own item (the PR claim, the
/// hold tags, the after: cycle, the plan owner, takes, the repoint-row op), so it would judge the wrong run.
const FILE_REFUSED: [&str; 9] = [
    "pr", "open_pr", "tags", "after", "plan", "phases", "takes", "row", "from",
];

/// One `set` call: its slug, the --file it names (empty for none) and its key=value words. A `tag` call
/// has `edits` instead (+tag, -tag), and its one tags= word is made from the item's tags as they read.
#[derive(Debug, PartialEq)]
struct SetCall {
    slug: String,
    file: String,
    kvs: Vec<String>,
    edits: Vec<String>,
}

impl SetCall {
    /// This tag call as a set of tags=: `old` with its edits applied.
    fn tagged(&self, old: &str) -> SetCall {
        SetCall {
            slug: self.slug.clone(),
            file: String::new(),
            kvs: vec![format!("tags={}", edit_tags(old, &self.edits))],
            edits: self.edits.clone(),
        }
    }
}

/// One `tag` call: its slug and its words, each +<tag> or -<tag>, one tag with no blank in it.
fn tag_call(args: &[String]) -> Result<SetCall, String> {
    let Some((slug, edits)) = args
        .split_first()
        .filter(|(s, e)| !s.is_empty() && !e.is_empty())
    else {
        return Err(TAG_USAGE.into());
    };
    let edit = |e: &str| {
        e.len() > 1
            && (e.starts_with('+') || e.starts_with('-'))
            && !e.contains(char::is_whitespace)
    };
    if let Some(bad) = edits.iter().find(|e| !edit(e.as_str())) {
        return Err(format!("{bad}: each word is +<tag> or -<tag>; {TAG_USAGE}"));
    }
    Ok(SetCall {
        slug: slug.clone(),
        file: String::new(),
        kvs: Vec::new(),
        edits: edits.to_vec(),
    })
}

/// The tag string `old` with each +tag added after the rest (once) and each -tag taken off, in order.
fn edit_tags(old: &str, edits: &[String]) -> String {
    let mut tags: Vec<&str> = old.split_whitespace().collect();
    for e in edits {
        let (op, t) = e.split_at(1);
        if op == "-" {
            tags.retain(|w| *w != t);
        } else if !tags.contains(&t) {
            tags.push(t);
        }
    }
    tags.join(" ")
}

fn set_call(args: &[String]) -> Result<SetCall, String> {
    let (slug, mut rest) = match args.split_first() {
        Some((s, r)) if !s.is_empty() => (s.clone(), r),
        _ => return Err(SET_USAGE.into()),
    };
    let mut file = String::new();
    if rest.first().is_some_and(|a| a == "--file") {
        file = rest
            .get(1)
            .filter(|f| !f.is_empty())
            .cloned()
            .ok_or("usage: agent-queue set <slug> --file <done item file> <key=value>...")?;
        rest = &rest[2..];
        file_keys(rest)?;
    }
    if rest.is_empty() {
        return Err(SET_USAGE.into());
    }
    Ok(SetCall {
        slug,
        file,
        kvs: rest.to_vec(),
        edits: Vec::new(),
    })
}

/// file_keys: with --file, a key that reads the slug's own item is refused.
fn file_keys(kvs: &[String]) -> Result<(), String> {
    match kvs.iter().map(|kv| key(kv)).find(|k| FILE_REFUSED.contains(k)) {
        Some(k) => Err(format!("--file writes a run's record fields; {k}= reads the slug's own item, so set it without --file")),
        None => Ok(()),
    }
}

fn key(kv: &str) -> &str {
    kv.split_once('=').map_or(kv, |(k, _)| k)
}

fn val(kv: &str) -> &str {
    kv.split_once('=').map_or("", |(_, v)| v)
}

/// The words of a set that are shaped key=value and name a settable field: the first that is not, refused.
fn settable(kvs: &[String]) -> Result<(), String> {
    for kv in kvs {
        let Some((k, _)) = kv.split_once('=') else {
            return Err(format!("not key=value: {kv}"));
        };
        if !SETTABLE.contains(&k) {
            return Err(format!("not a settable field: {k}"));
        }
    }
    Ok(())
}

/// client_guard: a `project=<p>` moves an item into a project, refused for a client's project off its
/// machine as an add is (additem::client_refuse). Every word is read, as the bash guard read them.
fn client_guard(reg: Option<&Registry>, args: &[String], m: &mut Machine) -> Result<(), String> {
    for p in args.iter().filter_map(|a| a.strip_prefix("project=")) {
        if !p.is_empty() {
            additem::client_refuse(reg, &additem::key_of(reg, p), m)?;
        }
    }
    Ok(())
}

/// A PR word with an owner and repo before its number (`*/*#*`).
fn repo_ref(r: &str) -> bool {
    r.find('/').is_some_and(|i| r[i + 1..].contains('#'))
}

/// Whether `old` (the item's pr: and open_pr: words) already lists `r`, case aside.
fn listed(old: &str, r: &str) -> bool {
    old.split_whitespace().any(|o| o.eq_ignore_ascii_case(r))
}

/// Whether a PR body names the item: a line, trailing blanks and carriage returns cut, that is
/// `Item: <slug>`, or `Task: <row id>` when the item works a row.
fn body_names(body: &str, slug: &str, row: &str) -> bool {
    let item = format!("Item: {slug}");
    let task = format!("Task: {row}");
    body.replace('\r', "")
        .lines()
        .map(str::trim_end)
        .any(|l| l == item || (!row.is_empty() && l == task))
}

/// What the item a PR check reads holds: its pr: and open_pr: words, the row id it works (after the board)
/// and its project.
#[derive(Debug, Default)]
struct PrItem {
    old: String,
    row: String,
    project: String,
}

impl PrItem {
    fn of(f: &Path) -> PrItem {
        let f = f.to_string_lossy();
        let row = hold::item_row(&f);
        PrItem {
            old: format!("{} {}", hold::head(&f, "pr"), hold::head(&f, "open_pr")),
            row: row.rsplit(':').next().unwrap_or("").to_string(),
            project: hold::head(&f, "project"),
        }
    }
}

/// pr_claim: pr: lists the PRs an item opened or whose body names it, never one that only waits on it.
/// A queue item's session (`me`, its own item or another's) adds a PR to pr: or open_pr: only when its body
/// has the line "Item: <slug>" or "Task: <the item's row id>"; a ref the item lists already passes (taking one off
/// is pr_refusal's). `read` gives a PR's body (the ref and the item's project), None when it could
/// not be read. agent-land and fleet-dispatch prove their own ties and pass AQ_PR_PROVEN, which skips this.
/// Why: ten sessions whose PRs waited on ucp-3913's red appended them to its pr: by hand (2026-12-01/02), and
/// ar-8864's own session set pr= to a repo that does not exist, so reap proved no merge (ar-5747). Work
/// another item's merged PR did is agent-queue drop --done-by.
fn pr_claim(
    me: &str,
    slug: &str,
    item: Option<&PrItem>,
    refs: &[String],
    read: &dyn Fn(&str, &str) -> Option<String>,
) -> Result<(), String> {
    let Some(it) = item.filter(|_| !me.is_empty()) else {
        return Ok(());
    };
    let drop = if me == slug {
        format!(". Another item's merged PR that did this work: agent-queue drop {slug} --done-by <its ref> --why \"<what it did>\"")
    } else {
        String::new()
    };
    let task = if it.row.is_empty() {
        String::new()
    } else {
        format!(" or \"Task: {}\"", it.row)
    };
    for r in refs.iter().filter(|r| !listed(&it.old, r)) {
        if !repo_ref(r) {
            return Err(format!("pr={r}: {me} cannot add a PR to {slug} without its <owner>/<repo>, so its body cannot be read"));
        }
        let Some(body) = read(r, &it.project) else {
            return Err(format!("pr={r}: {me} adds a PR to {slug}, and its body could not be read to find an \"Item: {slug}\" line; check the <owner>/<repo> (gh repo view) and retry, or land it with agent-land --item {slug}{drop}"));
        };
        if body_names(&body, slug, &it.row) {
            continue;
        }
        return Err(if me == slug {
            format!("pr={r}: its body has no \"Item: {slug}\"{task} line, so it is not {slug}'s work. Your own PR: add the line to its body, then set it again. Another item's merged PR that did this work: agent-queue drop {slug} --done-by {r} --why \"<what it did>\"")
        } else {
            format!("pr={r}: its body has no \"Item: {slug}\"{task} line, so it is not {slug}'s work. A PR that waits on {slug} stays on its own item: queue its landing with agent-queue add --after {slug}")
        });
    }
    Ok(())
}

/// pr_known: a pr: written outside a queue item's session (set pr= with no AGENT_QUEUE_ITEM, and add
/// --pr) names a PR its forge knows. A ref whose repo has a checkout here (`dir_of` names one), or one the item
/// already lists (`old`), passes with no read: close_row proves by that name, and GitHub redirects a moved
/// owner. Any other is read once (`view` gives its exit), and one gh says does not exist (exit 3) is refused:
/// no merge proof can find it, so its row would sit open. A failed read passes, since a forge that did not
/// answer proves nothing. Why: a session recorded ar-8864's pr: under a repo that is not its own, and its
/// row read as open work for 2h22m (2026-12-11, ar-6521).
fn pr_known(
    refs: &[String],
    old: &str,
    dir_of: &dyn Fn(&str) -> String,
    view: &dyn Fn(&str) -> i32,
) -> Result<(), String> {
    for r in refs {
        if repo_ref(r) && !listed(old, r) && dir_of(r).is_empty() && view(r) == EX_NO_PR {
            return Err(format!("pr={r}: gh says there is no such PR or repo (or this token cannot see it), so no merge proof can find it and the item's row stays open; record the <owner>/<repo>#<N> of the PR's URL (gh pr view <N> -R <owner>/<repo> --json url)"));
        }
    }
    Ok(())
}

/// The forge reads of the PR checks, through agent-queue's own glue verb (`entry`) until the forge client is native.
struct Forge<'a>(&'a Path);

impl Forge<'_> {
    /// so_pr_dir: the checkout a ref's repo has here, empty for none.
    fn dir(&self, r: &str, project: &str) -> String {
        add::probe(self.0, &["glue", "pr-dir", r, project]).1
    }

    /// so_pr_view of one field: its exit and its value.
    fn view(&self, r: &str, dir: &str, field: &str) -> (i32, String) {
        add::probe(self.0, &["glue", "pr-view", r, dir, field])
    }

    fn body(&self, r: &str, project: &str) -> Option<String> {
        match self.view(r, &self.dir(r, project), "body") {
            (0, b) => Some(b),
            _ => None,
        }
    }

    /// pr_known over the real forge, unless agent-land or fleet-dispatch proved the refs (AQ_PR_PROVEN).
    fn known(&self, refs: &[String], old: &str) -> Result<(), String> {
        if !env("AQ_PR_PROVEN").is_empty() {
            return Ok(());
        }
        pr_known(refs, old, &|r| self.dir(r, ""), &|r| {
            self.view(r, "", "number").0
        })
    }
}

/// add --pr's check of its refs (no item lists any yet).
pub(super) fn pr_known_add(entry: &Path, refs: &[String]) -> Result<(), String> {
    Forge(entry).known(refs, "")
}

/// takes_owned: a row this item would take that another live item already works or takes.
fn takes_owned(items: &[Item], rows: &[String], slug: &str) -> Result<(), String> {
    for t in rows {
        let ask = Ask {
            kind: "row",
            value: t,
            me: slug,
            own_plan: "",
            ..Ask::default()
        };
        if let Some(own) = owners::owners(items, &ask)?.first() {
            let id = t.split_once(':').map_or(t.as_str(), |(_, id)| id);
            return Err(format!(
                "takes {id}: {} already works that row; to take it over: agent-queue claim {}",
                own.slug, own.slug
            ));
        }
    }
    Ok(())
}

/// Whether a set that writes `pr=` drops the item's merged:. merged: is the merge of each PR in pr:, so a new
/// pr: drops it unless the set names merged= too (agent-land sets both), or done ok would pass on the last PR's
/// merge. A done ok item has passed that check, so its merged: is the proof it shipped: a pr: fixed or cleared
/// after the PR record is gone keeps it, unless the new pr: lists a different number of PRs, which would put
/// the lists out of step for reopen --unland (ar-3899).
fn drops_merged(new_pr: &str, old_pr: &str, old_merged: &str, done_ok: bool) -> bool {
    let n = new_pr.split_whitespace().count();
    new_pr != old_pr && !(done_ok && (n == 0 || n == old_merged.split_whitespace().count()))
}

/// A ref as two spellings of one PR compare: lower case, its owner cut, since agent-land writes a
/// renamed repo's refs under the new owner.
pub(crate) fn ref_id(r: &str) -> String {
    let (repo, n) = r.rsplit_once('#').unwrap_or((r, ""));
    let name = repo.rsplit('/').next().unwrap_or(repo);
    format!("{}#{n}", name.to_lowercase())
}

/// The PRs a set's new pr: drops from the old pr: that landed_by says landed on the item: on an open item they are
/// its partial landings, and the set would erase them. ar-10626's session ran `set pr=<its open Forgejo PR>` after landing
/// BlackNBrownStudios/.dotfiles#6428 --partial, so pr: lost #6428 and reap's brief called the open PR merged
/// (ar-10646). A ref counts as kept by its repo name and number, so agent-land's write of refs under a renamed
/// repo (canon_item_refs) still matches the old name landed_by keeps.
fn drops_landed(old_pr: &str, new_pr: &str, landed_by: &str) -> Vec<String> {
    let kept: Vec<String> = new_pr.split_whitespace().map(ref_id).collect();
    let held: Vec<String> = old_pr.split_whitespace().map(ref_id).collect();
    let mut gone: Vec<String> = Vec::new();
    for r in landed_by
        .split_whitespace()
        .map(|w| w.split_once('=').map_or(w, |(_, r)| r))
    {
        let i = ref_id(r);
        if !r.is_empty()
            && held.contains(&i)
            && !kept.contains(&i)
            && !gone.iter().any(|g| ref_id(g) == i)
        {
            gone.push(r.to_string());
        }
    }
    gone
}

/// Why a set's pr= on an open item is refused, when it drops a PR landed_by records (drops_landed): the
/// landed_by this set writes, else the item's, so a set that also rewrites landed_by says what landed. A set
/// that writes merged= too records landings (agent-land, reap's landed-by-other close and its rollback), so
/// only a hand set of pr: alone is checked.
fn landed_refusal(c: &SetCall, item_landed_by: &str, old_pr: &str, new_pr: &str) -> Option<String> {
    if c.kvs.iter().any(|kv| key(kv) == "merged") {
        return None;
    }
    let landed_by = c
        .kvs
        .iter()
        .rev()
        .find(|kv| key(kv) == "landed_by")
        .map_or(item_landed_by, |kv| val(kv));
    let gone = drops_landed(old_pr, new_pr, landed_by);
    let them = match gone.len() {
        0 => return None,
        1 => "it",
        _ => "them",
    };
    let keep = format!("{} {new_pr}", gone.join(" "));
    Some(format!(
        "pr={new_pr}: {} landed on {} (landed_by), and this pr: drops {them}; list every PR, the landed ones too: agent-queue set {} pr=\"{}\"",
        gone.join(" "),
        c.slug,
        c.slug,
        keep.trim()
    ))
}

/// The written form of each key=value: takes the resolved rows, session its qualified name, after a word
/// list, pr and open_pr a PR list (a space list, as agent-land and reap split it, ar-1228), phases a word
/// list, title one line. `has_keys`: the item has phase_keys: (add --plan wrote them), so a hand after= is
/// marked after_by_hand and a hand phases= drops the keys, as a number set by hand wins. The pairs to write and
/// the header keys to drop.
fn writes(
    kvs: &[String],
    takes_set: &str,
    sessions: &[String],
    mut has_keys: bool,
) -> (Vec<(String, String)>, Vec<&'static str>) {
    let (mut pairs, mut drop) = (Vec::new(), Vec::new());
    let mut sessions = sessions.iter();
    for kv in kvs {
        let (k, v) = (key(kv), val(kv));
        let v = match k {
            "takes" => takes_set.to_string(),
            "session" => sessions.next().cloned().unwrap_or_default(),
            "after" => {
                if has_keys {
                    pairs.push(pair("after_by_hand", "yes"));
                }
                takes::word_list(v).join(" ")
            }
            "pr" | "open_pr" => admit::pr_list(v).join(" "),
            "phases" => {
                drop.push("phase_keys");
                has_keys = false;
                takes::word_list(v).join(" ")
            }
            "title" => oneline(v),
            _ => v.to_string(),
        };
        pairs.push(pair(k, &v));
    }
    (pairs, drop)
}

/// The checks of each key=value before the lock, in the order the bash set ran them, and what they resolve:
/// the rows a takes= names, and each session='s name qualified with its world.
struct Pre {
    takes_set: String,
    sessions: Vec<String>,
}

fn pre(s: &Setting, c: &SetCall, ends: &Ends) -> Result<Pre, i32> {
    settable(&c.kvs).map_err(die)?;
    let mut p = Pre {
        takes_set: String::new(),
        sessions: Vec::new(),
    };
    let me = env("AGENT_QUEUE_ITEM");
    let own_set = admit::pr_list(
        &c.kvs
            .iter()
            .filter(|kv| matches!(key(kv), "pr" | "open_pr"))
            .map(|kv| val(kv))
            .collect::<Vec<_>>()
            .join(" "),
    )
    .join(" ");
    for kv in &c.kvs {
        let (k, v) = (key(kv), val(kv));
        match k {
            "tags" if !v.trim().is_empty() => {
                let w = world(s)?;
                let own = gate::own_prs(&s.dir, &c.slug, &own_set).map_err(die)?;
                let board = !env("AQ_BOARD_GATE").is_empty();
                gate::check_tags(&w, v, Some(&c.slug), &own, board).map_err(die)?;
            }
            "takes" if !v.is_empty() => {
                let r = takes::takes_resolve(&story::Real, v, false);
                if let Some(e) = r.err {
                    return Err(die(e));
                }
                p.takes_set = r.rows.join(" ");
            }
            "run" if !v.is_empty() => {
                admit::job_check(v, "", &admitops::conf_dir()).map_err(die)?;
            }
            "priority" if agent_core::priority::rank(v).is_none() => {
                return Err(die(format!("priority is {}, not {v}", add::prio_list())));
            }
            "after" => after_check(s, c, v)?,
            _ => {}
        }
        if let Some(why) = setops::check_field(k, v) {
            return Err(die(why));
        }
        match k {
            "end_reason" if !v.is_empty() => {
                if let Some(why) = ends.end_refusal(v) {
                    return Err(die(why));
                }
            }
            "pr" | "open_pr" => pr_checks(s, &c.slug, &me, v)?,
            "project" => project_check(s, v)?,
            "session" => p.sessions.push(qualified(s, v)?),
            _ => {}
        }
    }
    Ok(p)
}

/// set_after_check: each after: slug or board row known, not the item and not a cycle back to it (a --file record is
/// finished, no node of a live cycle, so only that each exists is checked), and never empty on a
/// validate item, which reviews its after: author's PR: cleared, it validates nothing and every start
/// refuses it (ar-10087). Its tags are a tags= in the same set, else the active item's.
fn after_check(s: &Setting, c: &SetCall, v: &str) -> Result<(), i32> {
    let after = takes::word_list(v).join(" ");
    let own = if c.file.is_empty() {
        c.slug.as_str()
    } else {
        ""
    };
    writers::check_set_after(&world(s)?, &after, own).map_err(die)?;
    if !c.file.is_empty() || !after.is_empty() {
        return Ok(());
    }
    let tags = match c.kvs.iter().rev().find(|kv| key(kv) == "tags") {
        Some(kv) => val(kv).to_string(),
        None => find(s, &c.slug, false)?
            .map(|f| hold::head(&f.to_string_lossy(), "tags"))
            .unwrap_or_default(),
    };
    if tags.split_whitespace().any(|t| t == "validate") {
        let slug = &c.slug;
        return Err(die(format!("{slug} is a validate item: after= leaves it no author to review, so no start would take it; drop it instead (agent-queue drop {slug} --why \"<its author closed, or its PR landed>\")")));
    }
    Ok(())
}

/// A pr= or open_pr= a queue item's session adds must name the item (pr_claim); one written outside a
/// session must name a PR its forge knows (pr_known). Both read the forge, so both run before the lock.
fn pr_checks(s: &Setting, slug: &str, me: &str, v: &str) -> Result<(), i32> {
    let refs = admit::pr_list(v);
    let forge = Forge(s.entry());
    let item = find(s, slug, true)?.map(|f| PrItem::of(&f));
    if env("AQ_PR_PROVEN").is_empty() {
        pr_claim(me, slug, item.as_ref(), &refs, &|r, p| forge.body(r, p)).map_err(die)?;
    }
    if me.is_empty() {
        let old = item.map(|i| i.old).unwrap_or_default();
        forge.known(&refs, &old).map_err(die)?;
    }
    Ok(())
}

/// A project= names a canonical project of the map (addsteps::project_resolve gives it back unchanged).
fn project_check(s: &Setting, v: &str) -> Result<(), i32> {
    let reg = Registry::from_path(&s.map);
    if addsteps::project_resolve(&s.map, reg.as_ref(), v).as_deref() == Some(v) {
        return Ok(());
    }
    Err(die(format!(
        "unknown project: {v} (not a canonical project in {})",
        s.map.display()
    )))
}

/// qualified: `session:` is always <server>:<session>; a bare name is on the agent world (`glue
/// hand-session`, which says why when no world declares one).
fn qualified(s: &Setting, v: &str) -> Result<String, i32> {
    if v.is_empty() || v.contains(':') {
        return Ok(v.to_string());
    }
    match s.glue(&["hand-session", v]) {
        (0, out) => Ok(out.split('\t').next().unwrap_or("").to_string()),
        (rc, _) => Err(fatal(rc)),
    }
}

/// target_item: the item a set writes: with no --file, the slug's active item, else its newest finished one;
/// a --file only when it is a finished item of that slug (under done/, holding slug: <slug>).
fn target_item(s: &Setting, slug: &str, file: &str) -> Result<PathBuf, i32> {
    if file.is_empty() {
        return find(s, slug, true)?.ok_or_else(|| die(format!("no item: {slug}")));
    }
    let f = Path::new(file)
        .canonicalize()
        .ok()
        .filter(|_| file.ends_with(".md"))
        .ok_or_else(|| die(format!("--file {file}: no such item file")))?;
    let under_done = s.dir.join("done").canonicalize().is_ok_and(|d| {
        f.strip_prefix(&d)
            .is_ok_and(|rel| rel.components().count() == 2)
    });
    if !under_done {
        return Err(die(format!("--file {file} is no finished item: it names a file under {}/done/ (agent-queue list --json --state done gives .file)", s.dir.display())));
    }
    let its = hold::head(&f.to_string_lossy(), "slug");
    if its != slug {
        return Err(die(format!(
            "--file {file} is not an item of {slug} (its slug: is {its})"
        )));
    }
    Ok(f)
}

/// live_owners: the owner checks of a set on a live item, under the lock: a tags= with a cause: another item
/// owns, a takes= of a row another item works, and a plan= or phases= that puts it on a phase another item
/// holds. A claim by set is how a session that takes on a phase's scope says so. A pr= is never refused here
/// for another item listing the PR: agent-land and reap record the PR an item opened or merged (pr_claim,
/// before the lock, refuses only a PR a session adds whose body does not name the item).
fn live_owners(s: &Setting, f: &Path, c: &SetCall, takes_set: &str) -> Result<(), i32> {
    let reads = |k: &str| matches!(k, "tags" | "takes" | "plan" | "phases");
    if !c.kvs.iter().any(|kv| reads(key(kv))) {
        return Ok(());
    }
    let items = owners::active_items(&s.dir);
    let me = env("AGENT_QUEUE_ITEM");
    let fs = f.to_string_lossy();
    let (mut plan, mut phases) = (hold::head(&fs, "plan"), hold::head(&fs, "phases"));
    let mut planned = false;
    for kv in &c.kvs {
        match key(kv) {
            "tags" => addcheck::held(
                &items,
                &Checks {
                    slug: &c.slug,
                    me: &me,
                    tags: val(kv),
                    ..Checks::default()
                },
            )?,
            "takes" => {
                let rows: Vec<String> = takes_set.split_whitespace().map(String::from).collect();
                takes_owned(&items, &rows, &c.slug).map_err(die)?;
            }
            "plan" => (plan, planned) = (val(kv).to_string(), true),
            "phases" => (phases, planned) = (takes::word_list(val(kv)).join(" "), true),
            _ => {}
        }
    }
    if !planned || plan.is_empty() {
        return Ok(());
    }
    addcheck::held(
        &items,
        &Checks {
            slug: &c.slug,
            me: &me,
            plan: &plan,
            phases: &phases,
            ..Checks::default()
        },
    )
}

/// What a set left behind for the writes after the lock: the row the item worked before (with its profile
/// and owner) when the set names row= or from=, and the rows it took.
struct Before {
    row: String,
    profile: String,
    owner: String,
    takes: Vec<String>,
}

/// Under the lock: the item found, its owners checked and every field written in one rename; a done item's
/// outcome stamped again (status, pr, type or from can change). The item's file and what it was before.
/// A tags= that takes `shaping` off a live item that still records how its row read (shape_sig:): its task is
/// still the shaping brief, and only the tag lets the gateless `return --why "shaped in place"` that brief names
/// pass (returnverbs.rs held_check). hc-2277's session took it off by hand, and two later sessions were handed the
/// same brief and refused that return (ar-10651). The refusal, or None.
fn drops_shaping(old_tags: &str, shape_sig: &str, kvs: &[String]) -> Option<String> {
    let has = |t: &str| t.split_whitespace().any(|w| w == "shaping");
    let new = kvs
        .iter()
        .rev()
        .find(|kv| key(kv) == "tags")
        .map(|kv| val(kv))?;
    (has(old_tags) && !shape_sig.is_empty() && !has(new)).then(|| {
        "a shaping item keeps its shaping tag while it records how its row read (shape_sig:), since its task is still \
         the shaping brief: return it shaped in place (agent-queue return <slug> --why \"shaped in place\"), close it \
         split (agent-queue move <slug> done --status ok), or return it behind what it waits on (--gate)"
            .to_string()
    })
}

/// What a set does to a live item's PRs: the refs it takes off (in the old pr: or open_pr:, in neither after it), and
/// the refs a merged= it writes says landed (pr: after it, which may name none), None when it writes no merged=.
fn pr_moves(pr: &str, open_pr: &str, kvs: &[String]) -> (String, Option<String>) {
    let last = |k: &str| kvs.iter().rev().find(|kv| key(kv) == k).map(|kv| val(kv));
    let new_pr = admit::pr_list(last("pr").unwrap_or(pr)).join(" ");
    let new_open = admit::pr_list(last("open_pr").unwrap_or(open_pr)).join(" ");
    let kept = format!("{new_pr} {new_open}");
    let gone: Vec<&str> = pr
        .split_whitespace()
        .chain(open_pr.split_whitespace())
        .filter(|r| !listed(&kept, r))
        .collect();
    let claims = last("merged").is_some_and(|v| !v.trim().is_empty());
    (gone.join(" "), claims.then_some(new_pr))
}

/// Why a session's set of pr=, open_pr= or merged= on a live item is refused (ar-11262), or None: it would take off
/// a PR still open that no other live item owns, so a later cancel or failed close strands it unseen, or record a
/// merge its forge does not read, so a close ok passes on an open PR. A merged= with no pr: names nothing to read,
/// and would vouch for whatever pr: comes later. `missing` is whether the forge says a ref does
/// not exist: a mistyped one comes off, but no merged= is true of it.
fn pr_refusal(
    w: &hold::World,
    slug: &str,
    (gone, claimed): (&str, Option<&str>),
    missing: &dyn Fn(&str) -> bool,
) -> Result<Option<String>, i32> {
    if claimed == Some("") {
        return Ok(Some(format!(
            "{slug}: merged= says a PR landed, and the item has no pr: to read: set pr=<owner>/<repo>#<N> with it"
        )));
    }
    if let Some((r, st)) = unlanded(w, claimed.unwrap_or("")).first() {
        let n = r.rsplit('#').next().unwrap_or("");
        return Ok(Some(format!(
            "{slug}: merged= says PR {r} landed, and it is {st} here: land it (agent-land {n} --item {slug}), which records the merge"
        )));
    }
    let left = stranded(w, slug, gone)?;
    Ok(left.iter().find(|(r, _)| !missing(r)).map(|(r, st)| {
        let (repo, n) = r.split_once('#').unwrap_or((r, ""));
        format!("{slug}: this set takes PR {r}, {st} here, off the item, and no other live item owns it, so nothing would land it: keep it in the pr= or open_pr= you set, land it (agent-land {n} --item {slug}), close it (gh pr close {n} -R {repo}) and try again, or hand it first to the live item that takes it over (agent-queue set <that item> open_pr={r}, its PR body naming that item)")
    }))
}

/// pr_refusal over the item, for a session or script. A validate item owns no PR, and agent-land and fleet-dispatch
/// read the forge themselves (AQ_PR_PROVEN: agent-land swaps open_pr: between the halves of a split).
fn prs_check(s: &Setting, f: &str, c: &SetCall) -> Result<(), i32> {
    let head = |k: &str| hold::head(f, k);
    if who().is_empty()
        || !env("AQ_PR_PROVEN").is_empty()
        || head("tags").split_whitespace().any(|t| t == "validate")
    {
        return Ok(());
    }
    let (gone, claimed) = pr_moves(&head("pr"), &head("open_pr"), &c.kvs);
    if gone.is_empty() && claimed.is_none() {
        return Ok(());
    }
    let forge = Forge(s.entry());
    let missing = |r: &str| forge.view(r, &forge.dir(r, ""), "number").0 == EX_NO_PR;
    // gate: aq-cancel-guard
    pr_refusal(&world(s)?, &c.slug, (&gone, claimed.as_deref()), &missing)?
        .map_or(Ok(()), |why| Err(die(why)))
}

fn set_locked(s: &Setting, c: &SetCall, p: &Pre, ends: &Ends) -> Result<(PathBuf, Before), i32> {
    let _lock = exclusive(s)?;
    let f = target_item(s, &c.slug, &c.file)?;
    let fs = f.to_string_lossy().into_owned();
    // A tag call reads the tags it edits here, under the lock, so a concurrent tag's add is kept (ar-11809).
    let fresh;
    let c = if c.edits.is_empty() {
        c
    } else {
        fresh = c.tagged(&hold::head(&fs, "tags"));
        &fresh
    };
    let done = |f: &str| !c.file.is_empty() || store::state_of(&s.dir, f) == "done";
    if !done(&fs) {
        live_owners(s, &f, c, &p.takes_set)?;
        prs_check(s, &fs, c)?;
        let (tags, sig) = (hold::head(&fs, "tags"), hold::head(&fs, "shape_sig"));
        if let Some(why) = drops_shaping(&tags, &sig, &c.kvs) {
            return Err(die(format!("{}: {why}", c.slug)));
        }
    }
    let moves_row = c.kvs.iter().any(|kv| matches!(key(kv), "row" | "from"));
    let before = Before {
        row: if moves_row {
            hold::item_row(&fs)
        } else {
            String::new()
        },
        profile: hold::head(&fs, "profile"),
        owner: hold::head(&fs, "owner"),
        takes: takes::item_takes(&fs),
    };
    let (pairs, mut drop) = writes(
        &c.kvs,
        &p.takes_set,
        &p.sessions,
        !hold::head(&fs, "phase_keys").is_empty(),
    );
    let set_merged = c.kvs.iter().any(|kv| key(kv) == "merged");
    if let Some(kv) = c.kvs.iter().rev().find(|kv| key(kv) == "pr") {
        let new_pr = admit::pr_list(val(kv)).join(" ");
        let done_ok = done(&fs) && hold::head(&fs, "status") == "ok";
        let (old_pr, old_merged) = (hold::head(&fs, "pr"), hold::head(&fs, "merged"));
        if let Some(m) = (!done(&fs))
            .then(|| landed_refusal(c, &hold::head(&fs, "landed_by"), &old_pr, &new_pr))
            .flatten()
        {
            return Err(die(m));
        }
        if !set_merged && drops_merged(&new_pr, &old_pr, &old_merged, done_ok) {
            drop.push("merged");
        }
    }
    write_header(&f, &pairs, &drop).map_err(|e| die(format!("{fs}: {e}")))?;
    if done(&fs) {
        stamp_outcome(s, &fs, ends)?;
    }
    let why: Vec<String> = pairs
        .iter()
        .filter(|(k, _)| k != "after_by_hand")
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    item_set(s, &f, &why.join(" "));
    Ok((f, before))
}

/// A store op of the row writes, called in process; its exit as the wrapper's store_rc ended the verb.
fn row_op(s: &Setting, op: &str, more: Vec<String>) -> Result<i32, i32> {
    let c = add::call(op, &add::world_args(s), more).map_err(die)?;
    let rc = match op {
        "close-row" => closerows::run(&c, &story::Real),
        _ => setrows::run(&c, &story::Real),
    }
    .map_err(die)?;
    Ok(rc)
}

/// set's run: checks, the locked write, then (the lock gone, the item read where it is now) the said line,
/// the row's priority, a moved row and the rows taken or let go. Its exit.
fn set_run(s: &Setting, c: &SetCall) -> Result<(), i32> {
    let ends = Ends::read(s)?;
    // A tag call's checks see the whole string as it reads now; set_locked makes it again under the lock.
    let early;
    let c = if c.edits.is_empty() {
        c
    } else {
        let f = target_item(s, &c.slug, "")?;
        early = c.tagged(&hold::head(&f.to_string_lossy(), "tags"));
        &early
    };
    let p = pre(s, c, &ends)?;
    let (mut f, before) = set_locked(s, c, &p, &ends)?;
    if c.file.is_empty() {
        if let Some(cur) = find(s, &c.slug, true)? {
            f = cur;
        }
    }
    let fs = f.to_string_lossy().into_owned();
    if c.edits.is_empty() {
        println!("{}: {}", c.slug, c.kvs.join(" "));
    } else {
        println!("{}: tags={}", c.slug, hold::head(&fs, "tags"));
    }
    let done = !c.file.is_empty() || store::state_of(&s.dir, &fs) == "done";
    // priority= goes on the row too, as bump writes it: the order reads the row (item-list --order).
    for kv in c.kvs.iter().filter(|kv| key(kv) == "priority" && !done) {
        if let Some(w) = storyprio::row_prio_write(&story::Real, &fs, val(kv)) {
            eprintln!("{w}");
        }
    }
    if !before.row.is_empty() && before.row != hold::item_row(&fs) {
        let more = [
            ("--slug", c.slug.as_str()),
            ("--file", &fs),
            ("--row", &before.row),
            ("--profile", &before.profile),
            ("--owner", &before.owner),
        ];
        let more = more
            .iter()
            .flat_map(|(k, v)| [k.to_string(), v.to_string()]);
        match row_op(s, "repoint-row", more.collect())? {
            0 => {}
            rc => return Err(fatal(rc)),
        }
    }
    if !done && c.kvs.iter().any(|kv| key(kv) == "takes") {
        mark_new_takes(s, &fs, &before.takes);
    }
    Ok(())
}

/// mark_new_takes: a `set takes=` marks each row the item newly takes as a move to its state would mark it,
/// and un-starts each it no longer takes (not one another live item holds). Warns, never fails: the item is
/// the state.
fn mark_new_takes(s: &Setting, f: &str, old: &[String]) {
    let new = takes::item_takes(f);
    let add: Vec<String> = new.iter().filter(|t| !old.contains(t)).cloned().collect();
    let gone: Vec<String> = old.iter().filter(|t| !new.contains(t)).cloned().collect();
    let verb = if store::state_of(&s.dir, f) == "queued" {
        "start"
    } else {
        "run"
    };
    if !add.is_empty() {
        for w in takes::takes_do(&story::Real, verb, &add) {
            eprintln!("{w}");
        }
    }
    if !gone.is_empty() {
        let _ = row_op(s, "unstart-takes", vec!["--rows".into(), gone.join(" ")]);
    }
}

/// `agent-queue set <slug> [--file <done item file>] <key=value>...`: write the item's fields. --file names
/// one finished item of the slug by its file: a slug reaches only its active item or its newest finished
/// one, so an older run of a reused slug could never take its own end_reason (ar-8502).
pub fn set(args: &[String]) -> i32 {
    synced(|s| {
        let reg = Registry::from_path(&s.map);
        if let Err(e) = client_guard(reg.as_ref(), args, &mut addops::machine()) {
            return die(e);
        }
        let c = match set_call(args) {
            Ok(c) => c,
            Err(e) => return die(e),
        };
        set_run(s, &c).map_or_else(|rc| rc, |()| 0)
    })
}

/// `agent-queue tag <slug> +<tag>|-<tag>...`: add or take off single tags under the queue lock. The item's
/// tags are read under the lock and written whole in the same rename, so two tags at once both land, where
/// two `set tags="<read> <new>"` each wrote over the other's (14 hand-overs to hc-2121 on 2026-12-28, ar-11809).
/// It checks and refuses as set tags= does: a cause: another live item owns, a hold tag that is not clear.
pub fn tag(args: &[String]) -> i32 {
    synced(|s| match tag_call(args) {
        Ok(c) => set_run(s, &c).map_or_else(|rc| rc, |()| 0),
        Err(e) => die(e),
    })
}

/// A link target, `<board>:<id>`: `^[a-z0-9][a-z0-9._-]*:[a-z][a-z0-9]*-[0-9]+$`.
fn link_target(to: &str) -> bool {
    let Some((board, id)) = to.split_once(':') else {
        return false;
    };
    let Some((code, n)) = id.rsplit_once('-') else {
        return false;
    };
    let lower_digit = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    board.bytes().next().is_some_and(lower_digit)
        && board.bytes().all(|b| lower_digit(b) || b"._-".contains(&b))
        && code.bytes().next().is_some_and(|b| b.is_ascii_lowercase())
        && code.bytes().all(lower_digit)
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// One `link` call: its slug, its row, the set words it writes (row=, owner=, any profile=) and --free.
#[derive(Debug, PartialEq)]
struct LinkCall {
    slug: String,
    to: String,
    kvs: Vec<String>,
    free: bool,
}

fn link_call(args: &[String]) -> Result<LinkCall, String> {
    let slug = args.first().filter(|s| !s.is_empty()).ok_or(LINK_USAGE)?;
    let to = args.get(1).filter(|t| link_target(t)).ok_or(LINK_USAGE)?;
    let (mut owner, mut kept, mut free) = ("agent".to_string(), Vec::new(), false);
    for a in &args[2..] {
        match a.split_once('=') {
            Some(("profile", v)) if !v.is_empty() => kept.push(a.clone()),
            Some(("owner", v)) if !v.is_empty() => owner = v.to_string(),
            _ if a == "--free" => free = true,
            _ => return Err(LINK_USAGE.into()),
        }
    }
    let mut kvs = vec![format!("row={to}"), format!("owner={owner}")];
    kvs.extend(kept);
    Ok(LinkCall {
        slug: slug.clone(),
        to: to.clone(),
        kvs,
        free,
    })
}

/// --free: the active item, not this one, that already works or takes the row (owners.rs `works_row`).
fn row_worker<'a>(items: &'a [Item], row: &str, slug: &str) -> Option<&'a str> {
    let ask = Ask {
        kind: "row",
        value: row,
        me: slug,
        ..Ask::default()
    };
    owners::owners(items, &ask)
        .ok()?
        .into_iter()
        .next()
        .map(|it| it.slug.as_str())
}

fn link_run(s: &Setting, l: &LinkCall) -> Result<(), i32> {
    let f = find(s, &l.slug, true)?.ok_or_else(|| die(format!("no item: {}", l.slug)))?;
    let had = hold::item_row(&f.to_string_lossy());
    if !had.is_empty() {
        return Err(die(format!(
            "{} already works row {had}: agent-queue set {} row={} moves it",
            l.slug, l.slug, l.to
        )));
    }
    if l.free {
        let c = add::call("item-list", &add::world_args(s), vec![]).map_err(die)?;
        let Some(items) = setrows::items(&c).map_err(die)? else {
            return Err(die(format!(
                "could not read the queue to link {} to {}",
                l.slug, l.to
            )));
        };
        if let Some(had) = row_worker(&items, &l.to, &l.slug) {
            return Err(die(format!(
                "row {} is worked by active item {had}, not linked to {}",
                l.to, l.slug
            )));
        }
    }
    let c = SetCall {
        slug: l.slug.clone(),
        file: String::new(),
        kvs: l.kvs.clone(),
        edits: Vec::new(),
    };
    set_run(s, &c)?;
    let Some(f) = find(s, &l.slug, true)? else {
        return Ok(());
    };
    if !story::Notes::present(&story::Real) {
        return Ok(());
    }
    let fs = f.to_string_lossy().into_owned();
    let mark = |verb: &str| {
        for w in takes::mark_row(&story::Real, &fs, verb) {
            eprintln!("{w}");
        }
    };
    match store::state_of(&s.dir, &fs).as_str() {
        "queued" => mark("start"),
        "done" if hold::head(&fs, "status") == "ok" => {
            let more = ["--slug", &l.slug, "--file", &fs, "--linked"];
            match row_op(s, "close-row", more.iter().map(|a| a.to_string()).collect())? {
                0 => {}
                rc => return Err(fatal(rc)),
            }
        }
        "done" => {}
        _ => mark("run"),
    }
    Ok(())
}

/// `agent-queue link <slug> <board>:<id> [profile=<p>] [owner=<o>] [--free]`: give an item with no board row
/// the row filed or named for it (inbox-triage, when a line from the outbox lands, ar-7103; agent-land, the
/// row its PR body's Task: line names), and mark that row by the item's state as a move to it would: started
/// for a queued item, running for an active one, closed for one done ok (close-row with --linked: done ok
/// with a PR means merged, and its landing found no row to close). Marked, the row reads taken: one an item
/// works but left open read free, and a promote queued a second item on it (ar-6521). A failed or dropped
/// item's row stands. An item that already has a row is refused: `set row=` is how it moves, and stays a
/// record that marks nothing, since its other callers write the row's state themselves. The owner is agent
/// unless named. --free also refuses a row another active item works: fleet-dispatch route links from a
/// record a kick may have overtaken (ar-6518).
pub fn link(args: &[String]) -> i32 {
    let l = match link_call(args) {
        Ok(l) => l,
        Err(e) => return die(e),
    };
    synced(|s| link_run(s, &l).map_or_else(|rc| rc, |()| 0))
}

#[cfg(test)]
mod tests {
    use super::super::hold::tests::{item as item_file, pr_glue, world as hold_world};
    use super::super::moveverbs::owned;
    use super::*;
    use crate::test_util::Scratch;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn item(slug: &str, row: &str, takes: &str) -> Item {
        Item {
            slug: slug.into(),
            state: "running".into(),
            row: row.into(),
            takes: takes.into(),
            ..Item::default()
        }
    }

    #[test]
    fn a_set_moves_prs_off_only_when_neither_field_keeps_them() {
        let m = |pr: &str, open: &str, kvs: &[&str]| pr_moves(pr, open, &owned(kvs));
        let is = |gone: &str, claimed: &str| {
            let claimed = (!claimed.is_empty()).then(|| claimed.to_string());
            (gone.to_string(), claimed)
        };
        assert_eq!(m("o/r#1", "", &["pr="]), is("o/r#1", ""));
        assert_eq!(m("", "o/r#1", &["open_pr="]), is("o/r#1", ""));
        assert_eq!(m("", "o/r#1", &["open_pr=o/r#2"]), is("o/r#1", ""));
        assert_eq!(m("o/r#1", "", &["merged=deadbeef"]), is("", "o/r#1"));
        assert_eq!(m("o/r#1", "", &["pr=o/r#1", "pr="]), is("o/r#1", ""));
        let unread = (String::new(), Some(String::new()));
        assert_eq!(m("", "o/r#1", &["merged=deadbeef"]), unread);
        // Negative controls: moved between the fields, written as its URL, cleared merged=, no PR key.
        assert_eq!(m("", "O/r#1", &["open_pr=", "pr=o/r#1"]), is("", ""));
        let url = "pr=https://github.com/o/r/pull/1,o/r#2";
        assert_eq!(m("o/r#1", "", &[url]), is("", ""));
        assert_eq!(m("o/r#1", "", &["merged="]), is("", ""));
        assert_eq!(m("o/r#1", "o/r#2", &["note=x"]), is("", ""));
    }

    #[test]
    fn a_set_that_drops_or_claims_an_open_pr_is_refused_and_a_landed_missing_or_owned_one_passes() {
        let s = Scratch::new("set-pr-refusal");
        let mut w = hold_world(&s);
        w.glue = pr_glue(&s);
        let why = |gone: &str, claimed: &str| {
            let claimed = (!claimed.is_empty()).then_some(claimed);
            pr_refusal(&w, "x", (gone, claimed), &|r| r == "o/gone#4").unwrap()
        };
        let e = why("o/r#1", "").unwrap();
        assert!(
            e.starts_with("x: this set takes PR o/r#1, OPEN here"),
            "{e}"
        );
        let e = why("", "o/r#1").unwrap();
        assert!(
            e.starts_with("x: merged= says PR o/r#1 landed, and it is OPEN here"),
            "{e}"
        );
        assert!(why("o/r#4", "").unwrap().contains("unreadable here"));
        assert!(why("o/gone#4 o/r#1", "").unwrap().contains("PR o/r#1"));
        assert!(why("", "o/gone#4").is_some(), "no merge of a missing PR");
        // With no pr: there is nothing to read, and move review would put open_pr: beside that merged:.
        let e = pr_refusal(&w, "x", ("", Some("")), &|_| false)
            .unwrap()
            .unwrap();
        assert!(e.contains("the item has no pr: to read"), "{e}");
        // Negative controls: closed, merged, and one the forge says does not exist.
        assert_eq!(why("o/r#2 o/r#3 o/gone#4", "o/r#2 o/r#3"), None);
        // Handed to another live item it may come off, but its merge is still not read.
        item_file(&w, "queued", "taker", "open_pr: o/r#1\n");
        assert_eq!(why("o/r#1", ""), None);
        assert!(why("", "o/r#1").is_some());
    }

    #[test]
    fn a_tags_set_keeps_shaping_on_an_item_that_records_its_shape_sig() {
        // hc-2277: tags=needs:cluster took shaping off a shaping item whose task was still the brief (ar-10651).
        let why = drops_shaping(
            "shaping needs:cluster",
            "6308f4bf6870",
            &words("tags=needs:cluster"),
        )
        .unwrap();
        assert!(why.contains("keeps its shaping tag"), "{why}");
        assert!(drops_shaping("shaping", "6308f4bf6870", &words("tags=")).is_some());
        // Negative controls: a set that keeps it, one with no tags=, an item with no sig, or none tagged.
        assert_eq!(
            drops_shaping("shaping", "6308f4bf6870", &words("tags=shaping sprint")),
            None
        );
        assert_eq!(
            drops_shaping("shaping", "6308f4bf6870", &words("owner=agent")),
            None
        );
        assert_eq!(drops_shaping("shaping", "", &words("tags=x")), None);
        assert_eq!(drops_shaping("x", "6308f4bf6870", &words("tags=y")), None);
    }

    #[test]
    fn a_set_call_needs_a_slug_and_a_key_value_and_file_refuses_the_keys_that_read_its_own_item() {
        let c = set_call(&words("ar-1 --file /q/done/d/x.md status=ok")).unwrap();
        assert_eq!(
            (c.slug.as_str(), c.file.as_str()),
            ("ar-1", "/q/done/d/x.md")
        );
        assert_eq!(c.kvs, words("status=ok"));
        assert_eq!(set_call(&words("ar-1")).unwrap_err(), SET_USAGE);
        assert!(set_call(&words("ar-1 --file"))
            .unwrap_err()
            .contains("--file <done item file>"));
        for k in FILE_REFUSED {
            let e = set_call(&words(&format!("ar-1 --file f.md {k}=x"))).unwrap_err();
            assert!(
                e.starts_with(&format!("--file writes a run's record fields; {k}=")),
                "{e}"
            );
        }
        // Negative control: the same keys pass with no --file.
        assert!(set_call(&words("ar-1 pr=o/r#1 tags=x")).is_ok());
    }

    #[test]
    fn a_word_with_no_equals_or_an_unknown_key_is_refused() {
        assert_eq!(settable(&words("note")).unwrap_err(), "not key=value: note");
        assert_eq!(
            settable(&words("slug=x")).unwrap_err(),
            "not a settable field: slug"
        );
        assert!(settable(&words("note= title=a pr=o/r#1 overlaps=b")).is_ok());
    }

    const CLIENT: &str = r#"{"paths": {"/r/game": "game"},
        "clients": {"acme": {"profile": "acmework"}},
        "trackers": {"game": {"client": "acme", "names": ["gm"]}, "app": {}}}"#;

    #[test]
    fn client_guard_refuses_a_move_into_a_clients_project_off_its_machine() {
        let r = Registry::parse(CLIENT).unwrap();
        let no = |_: &str, _: &[&str]| -> (i32, String) { panic!("no notes call") };
        let mut m = Machine::new(Some("personal".into()), &no);
        let e = client_guard(Some(&r), &words("ar-1 project=gm"), &mut m).unwrap_err();
        assert!(
            e.starts_with("game is a client's work project, hidden on this machine (personal)"),
            "{e}"
        );
        // Negative controls: another project, an empty project=, and the client's own machine.
        assert!(client_guard(Some(&r), &words("ar-1 project=app project="), &mut m).is_ok());
        let mut m = Machine::new(Some("acmework".into()), &no);
        assert!(client_guard(Some(&r), &words("ar-1 project=gm"), &mut m).is_ok());
    }

    #[test]
    fn a_prs_body_names_the_item_by_an_item_or_a_task_line() {
        assert!(body_names("Summary\r\nItem: ar-1  \r\n", "ar-1", ""));
        assert!(body_names("Task: ar-9\n", "ar-1", "ar-9"));
        assert!(!body_names("Task: ar-9\n", "ar-1", ""));
        assert!(!body_names("Item: ar-10\n  Item: ar-1\n", "ar-1", ""));
    }

    #[test]
    fn pr_claim_refuses_a_session_adding_a_pr_whose_body_does_not_name_the_item() {
        let it = PrItem {
            old: "o/r#1 ".into(),
            row: "ar-9".into(),
            project: "p".into(),
        };
        let read = |r: &str, p: &str| -> Option<String> {
            assert_eq!(p, "p");
            match r {
                "o/r#2" => Some("Item: ar-1\n".into()),
                "o/r#3" => Some("Task: ar-9".into()),
                "o/r#4" => Some("waits on ar-1".into()),
                _ => None,
            }
        };
        let refs = |s: &str| words(s);
        assert!(pr_claim("ar-1", "ar-1", Some(&it), &refs("O/R#1 o/r#2 o/r#3"), &read).is_ok());
        let e = pr_claim("ar-1", "ar-1", Some(&it), &refs("o/r#4"), &read).unwrap_err();
        assert!(
            e.contains("no \"Item: ar-1\" or \"Task: ar-9\" line") && e.contains("Your own PR"),
            "{e}"
        );
        let e = pr_claim("ar-2", "ar-1", Some(&it), &refs("o/r#4"), &read).unwrap_err();
        assert!(
            e.ends_with("queue its landing with agent-queue add --after ar-1"),
            "{e}"
        );
        let e = pr_claim("ar-1", "ar-1", Some(&it), &refs("7"), &read).unwrap_err();
        assert!(e.contains("without its <owner>/<repo>"), "{e}");
        let e = pr_claim("ar-1", "ar-1", Some(&it), &refs("o/r#5"), &read).unwrap_err();
        assert!(
            e.contains("could not be read") && e.contains("agent-queue drop ar-1"),
            "{e}"
        );
        // Negative controls: no session, or no item, checks nothing.
        assert!(pr_claim("", "ar-1", Some(&it), &refs("o/r#4"), &read).is_ok());
        assert!(pr_claim("ar-1", "ar-1", None, &refs("o/r#4"), &read).is_ok());
    }

    #[test]
    fn pr_known_refuses_only_a_ref_its_forge_says_does_not_exist() {
        let dir = |r: &str| {
            if r == "me/here#1" {
                "/c".to_string()
            } else {
                String::new()
            }
        };
        let view = |r: &str| match r {
            "x/gone#1" | "me/here#1" | "o/r#1" => EX_NO_PR,
            "x/down#1" => 1,
            _ => 0,
        };
        let e = pr_known(&words("x/ok#1 x/gone#1"), "", &dir, &view).unwrap_err();
        assert!(
            e.starts_with("pr=x/gone#1: gh says there is no such PR"),
            "{e}"
        );
        // A failed read, a checkout here, a listed ref and a bare number pass.
        assert!(pr_known(&words("x/down#1 me/here#1 O/R#1 12"), "o/r#1", &dir, &view).is_ok());
    }

    #[test]
    fn takes_is_refused_for_a_row_another_live_item_works_or_takes() {
        let items = [item("ar-2", "ar:ar-5", ""), item("ar-3", "", "ar:ar-6")];
        let e = takes_owned(&items, &words("ar:ar-5"), "ar-1").unwrap_err();
        assert_eq!(
            e,
            "takes ar-5: ar-2 already works that row; to take it over: agent-queue claim ar-2"
        );
        assert!(takes_owned(&items, &words("ar:ar-6"), "ar-1")
            .unwrap_err()
            .contains("ar-3"));
        // Negative controls: its own row, and a free one.
        assert!(takes_owned(&items, &words("ar:ar-5"), "ar-2").is_ok());
        assert!(takes_owned(&items, &words("ar:ar-7"), "ar-1").is_ok());
    }

    #[test]
    fn a_tags_cause_or_a_plan_phase_another_item_owns_is_refused() {
        let mut red = item("ar-2", "", "");
        red.tags = "red cause:w1".into();
        let mut phase = item("ar-3", "", "");
        phase.plan = "/p/plan.md".into();
        phase.phases = "4".into();
        let items = [red, phase];
        let q = Checks {
            slug: "ar-1",
            tags: "cause:w1",
            ..Checks::default()
        };
        assert_eq!(addcheck::held(&items, &q), Err(1));
        let q = Checks {
            slug: "ar-1",
            plan: "/p/plan.md",
            phases: "4",
            ..Checks::default()
        };
        assert_eq!(addcheck::held(&items, &q), Err(1));
        // Negative controls: another cause and another phase pass.
        let q = Checks {
            slug: "ar-1",
            tags: "cause:w2",
            ..Checks::default()
        };
        assert_eq!(addcheck::held(&items, &q), Ok(()));
        let q = Checks {
            slug: "ar-1",
            plan: "/p/plan.md",
            phases: "5",
            ..Checks::default()
        };
        assert_eq!(addcheck::held(&items, &q), Ok(()));
    }

    // ar-10646: a hand set pr= of the open Forgejo PR erased the partial landing of #6428.
    #[test]
    fn a_new_pr_that_drops_a_landed_pr_names_it() {
        let (lb, old) = (
            "s1=BlackNBrownStudios/.dotfiles#6428",
            "BlackNBrownStudios/.dotfiles#6428",
        );
        assert_eq!(
            drops_landed(old, "kblack0610/.dotfiles-private#583", lb),
            ["BlackNBrownStudios/.dotfiles#6428"]
        );
        assert!(drops_landed(
            old,
            "BlackNBrownStudios/.dotfiles#6428 kblack0610/.dotfiles-private#583",
            lb
        )
        .is_empty());
        // A renamed repo's ref (canon_item_refs) keeps the landing; another repo's same number does not.
        assert!(drops_landed(old, "kblack0610/.dotfiles#6428 o/x#1", lb).is_empty());
        assert_eq!(
            drops_landed(old, "kblack0610/.dotfiles-private#6428", lb).len(),
            1
        );
        assert!(drops_landed(old, "o/r#1", "").is_empty());
        // Only a landed PR the old pr: lists is erased: an empty pr: loses nothing (reap's item_with_branch_pr).
        assert!(drops_landed("", "o/r#9", lb).is_empty());
        let both = "o/r#1 O/R#1 o/r#2";
        assert_eq!(
            drops_landed(both, "", "s1=o/r#1 s2=O/R#1 s3=o/r#2"),
            ["o/r#1", "o/r#2"]
        );
    }

    #[test]
    fn a_new_pr_drops_merged_unless_a_done_ok_item_keeps_the_count() {
        assert!(drops_merged("o/r#2", "o/r#1", "abc", false));
        assert!(!drops_merged("o/r#2", "o/r#1", "abc", true));
        assert!(!drops_merged("", "o/r#1", "abc", true));
        assert!(drops_merged("o/r#2 o/r#3", "o/r#1", "abc", true));
        assert!(!drops_merged("o/r#1", "o/r#1", "abc", false));
    }

    #[test]
    fn writes_shape_each_value_and_drop_phase_keys_on_a_hand_phases() {
        let kvs = words("after=a,b,a pr=https://github.com/o/r/pull/7,o/r#8 session=x title=t");
        let (pairs, drop) = writes(&kvs, "", &["w:x".into()], true);
        let get = |k: &str| pairs.iter().find(|(p, _)| p == k).map(|(_, v)| v.as_str());
        assert_eq!(get("after"), Some("a b"));
        assert_eq!(get("after_by_hand"), Some("yes"));
        assert_eq!(get("pr"), Some("o/r#7 o/r#8"));
        assert_eq!(get("session"), Some("w:x"));
        assert!(drop.is_empty());
        let (pairs, drop) = writes(&words("phases=3,4 after=a takes=x"), "ar:ar-1", &[], true);
        assert_eq!(drop, ["phase_keys"]);
        assert!(
            !pairs.iter().any(|(k, _)| k == "after_by_hand"),
            "phases= first: no keys left"
        );
        assert!(pairs.contains(&pair("takes", "ar:ar-1")));
        assert!(pairs.contains(&pair("phases", "3 4")));
    }

    #[test]
    fn tag_adds_once_and_takes_off_each_word_in_order() {
        let e = |old: &str, w: &str| edit_tags(old, &words(w));
        assert_eq!(e("red cause:a", "+cause:b"), "red cause:a cause:b");
        assert_eq!(e("red cause:a", "+cause:a"), "red cause:a", "added once");
        assert_eq!(e("red cause:a", "-red +x"), "cause:a x");
        assert_eq!(e("", "+cause:b"), "cause:b");
        assert_eq!(e("a", "+b -b"), "a", "in order");
        let c = tag_call(&words("ar-1 +cause:b -red")).unwrap();
        assert_eq!(c.tagged("red cause:a").kvs, words("tags=cause:a cause:b"));
        // Negative controls: no words, a bare tag, a lone sign, a key=value.
        for bad in ["ar-1", "ar-1 cause:b", "ar-1 +", "ar-1 tags=x"] {
            assert!(tag_call(&words(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn link_takes_a_board_row_and_only_profile_owner_and_free() {
        let l = link_call(&words("ar-1 agent-runtime:ar-9 profile=lab --free")).unwrap();
        assert_eq!(
            l.kvs,
            words("row=agent-runtime:ar-9 owner=agent profile=lab")
        );
        assert!(l.free);
        let l = link_call(&words("ar-1 ar:ar-9 owner=human")).unwrap();
        assert_eq!(l.kvs, words("row=ar:ar-9 owner=human"));
        for bad in [
            "ar-1 ar-9",
            "ar-1 Ar:ar-9",
            "ar-1 ar:9",
            "ar-1 ar:ar-9 profile=",
            "ar-1 ar:ar-9 x=y",
            "ar-1",
        ] {
            assert_eq!(link_call(&words(bad)).unwrap_err(), LINK_USAGE, "{bad}");
        }
        let items = [item("ar-2", "ar:ar-9", "")];
        assert_eq!(row_worker(&items, "ar:ar-9", "ar-1"), Some("ar-2"));
        assert_eq!(row_worker(&items, "ar:ar-9", "ar-2"), None);
        let taker = [item("ar-3", "", "ar:ar-7 ar:ar-9")];
        assert_eq!(
            row_worker(&taker, "AR:ar-9", "ar-1"),
            Some("ar-3"),
            "a row held only through takes: is worked"
        );
    }
}
