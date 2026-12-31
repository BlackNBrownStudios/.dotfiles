//! Who already holds a piece of work: the one rule and reader of the queue for "is this taken" (the
//! store op `owners`, the native `overlaps` and `owner-check` (tallies) and `row_last_done`, and the
//! plan phase a task names). An add, a set, a plan's queueing, notes' overlap report, dispatch's PR
//! twin and row close, agent-land's row close and fleet-sessions' PR owner all ask it, so one red,
//! one row, one PR and one plan phase each have one live item. It reads the active item files as
//! item-list lists them (the header's last value of a key wins, `row` as items.rs derive_row
//! derives it), under the shared lock the store op takes unless the caller passes `--held`.

use super::admit::{land_objects, land_step_refs};
use super::{board, store};
use crate::json::Value;
use agent_core::caller::base;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The fields of an active item an owner check reads.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Item {
    pub slug: String,
    pub state: String,
    pub session: String,
    pub sessions: String,
    pub project: String,
    pub area: String,
    pub tags: String,
    /// `<board>:<key>`: its `row:`, else the board row it was promoted from (`from: board:`).
    pub row: String,
    pub takes: String,
    /// The items and board rows it waits on.
    pub after: String,
    pub pr: String,
    pub open_pr: String,
    /// The PRs whose merge a queued land step waits for: those its `after:` validate items review, its
    /// own aside (`awaits`, which `active_items` and the item JSON's `awaits` give; empty for any other).
    pub awaits: Vec<String>,
    pub plan: String,
    pub phases: String,
    pub from: String,
    pub title: String,
    pub queued: String,
    pub host: String,
    /// Its file's path, as `list --json` and `show --json` give it (empty for JSON with none): a
    /// `--repeat` rerun keeps the slug and often the file name, so its path tells it from the item it
    /// repeats.
    pub file: String,
    /// The body after the header, its trailing newlines cut.
    pub task: String,
}

impl Item {
    /// The item in `text`, or `None` for a file with no `slug:` value (items.rs skips one too).
    /// A header line is `<key>:<value>` with a key of one character or more, the value's leading
    /// spaces cut; the header ends at the first line that is exactly `---`.
    pub fn parse(state: &str, text: &str) -> Option<Item> {
        let mut it = Item {
            state: state.to_string(),
            ..Item::default()
        };
        let mut has_slug = false;
        let mut lines = text.split('\n');
        for line in lines.by_ref() {
            if line == "---" {
                break;
            }
            let Some((k, v)) = line.split_once(':').filter(|(k, _)| !k.is_empty()) else {
                continue;
            };
            let v = v.trim_start_matches(' ').to_string();
            match k {
                "slug" => {
                    has_slug |= !v.is_empty();
                    it.slug = v;
                }
                "session" => it.session = v,
                "sessions" => it.sessions = v,
                "project" => it.project = v,
                "area" => it.area = v,
                "tags" => it.tags = v,
                "row" => it.row = v,
                "takes" => it.takes = v,
                "after" => it.after = v,
                "pr" => it.pr = v,
                "open_pr" => it.open_pr = v,
                "plan" => it.plan = v,
                "phases" => it.phases = v,
                "from" => it.from = v,
                "title" => it.title = v,
                "queued" => it.queued = v,
                "host" => it.host = v,
                _ => {}
            }
        }
        if !has_slug {
            return None;
        }
        it.task = lines
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end_matches('\n')
            .to_string();
        if it.row.is_empty() {
            if let Some(r) = it.from.strip_prefix("board:") {
                it.row = r.to_string();
            }
        }
        Some(it)
    }

    /// The tag is one of its space-separated `tags:`.
    fn tagged(&self, t: &str) -> bool {
        format!(" {} ", self.tags).contains(&format!(" {t} "))
    }

    /// The item file at `path`, bytes that are no UTF-8 replaced, never dropped. None for one with no
    /// slug or that cannot be read.
    pub fn read(state: &str, path: &Path) -> Option<Item> {
        Item::parse(state, &String::from_utf8_lossy(&fs::read(path).ok()?))
    }

    /// It works the board row `id`: its `row:` or one it `takes:`.
    pub fn works(&self, id: &str) -> bool {
        names_row(&self.row, id) || words(&self.takes).iter().any(|t| names_row(t, id))
    }

    /// A canary (a done item of the run type ar-12044 deleted, kept in the queue's history, which the
    /// epics join reads) replayed a landed phase's task word for word and owns no phase.
    pub fn replay(&self) -> bool {
        self.from == "canary"
    }

    /// Its `plan:` is a file of that name, or (a canary aside) its task
    /// names the file.
    pub fn names_plan(&self, plan: &str) -> bool {
        self.names_base(base(plan))
    }

    /// names_plan for a plan file's name, which a caller that tests many
    /// plans against many items has cut once (bench/epics.rs, ar-8853).
    pub fn names_base(&self, b: &str) -> bool {
        base(&self.plan) == b || (!self.replay() && self.task.contains(&format!("/{b}")))
    }

    /// The item a JSON line names (a queue item, or a board row shaped like one), each field as
    /// jq's `.<key> // ""` reads it; `row` as written, not derived.
    pub fn from_json(v: &Value) -> Item {
        let f = |k: &str| {
            let x = v.at(k);
            if x.truthy() {
                x.text()
            } else {
                String::new()
            }
        };
        Item {
            slug: f("slug"),
            state: f("state"),
            session: f("session"),
            sessions: f("sessions"),
            project: f("project"),
            area: f("area"),
            tags: f("tags"),
            row: f("row"),
            takes: f("takes"),
            after: f("after"),
            pr: f("pr"),
            open_pr: f("open_pr"),
            awaits: words(&f("awaits")),
            plan: f("plan"),
            phases: f("phases"),
            from: f("from"),
            title: f("title"),
            queued: f("queued"),
            host: f("host"),
            file: f("file"),
            task: f("task"),
        }
    }

    /// Its headline: its title, else the first non-blank line of its task, leading spaces cut
    /// (store.rs `headline`).
    fn headline(&self) -> &str {
        if !self.title.trim().is_empty() {
            return &self.title;
        }
        self.task
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim_start()
    }

    /// The PRs that are its own work, space-separated: its `pr:` and `open_pr:`, and those its headline
    /// lands (admit.rs `land_objects`). It never waits on the merge of one.
    pub fn own_refs(&self) -> String {
        let lands = land_objects(self.headline()).join(" ");
        format!("{} {} {lands}", self.pr, self.open_pr)
    }

    /// It is a land step of `pr` (lowercased): admit.rs `land_step_refs` reads its headline and
    /// `pr:`. A blocked session files one to land its item's PR behind the blocker, and it rarely
    /// carries the PR in `pr:` (ar-9523).
    pub fn lands_pr(&self, pr: &str) -> bool {
        let head = self.headline();
        land_step_refs(
            head,
            &head.to_ascii_lowercase(),
            &self.pr.to_ascii_lowercase(),
        )
        .iter()
        .any(|r| r.eq_ignore_ascii_case(pr))
    }

    /// The PR rule: with `lists` its `pr:` or `open_pr:` (agent-land sets it before its checks; a
    /// stacked item's base holds its PR there, ar-10339) lists `pr` (lowercased), or with `steps` it
    /// is a land step of it. A validate item reviews a PR and owns none, and nor does a land step that
    /// `awaits` its merge: as its owner it would keep the lander from the PR it waits for (ar-11105).
    pub fn owns_pr(&self, pr: &str, lists: bool, steps: bool) -> bool {
        !self.tagged("validate")
            && ((lists
                && (words(&self.pr).iter().any(|w| w == pr)
                    || words(&self.open_pr).iter().any(|w| w == pr)))
                || (steps
                    && !self.awaits.iter().any(|r| r.eq_ignore_ascii_case(pr))
                    && self.lands_pr(pr)))
    }

    /// A land step in review with no PR of its own: it owns its PR only while its session lives,
    /// which the caller probes (ar-9850: ar-8863's step sat in review with no pr: and held its land
    /// try 2).
    pub fn step_only(&self) -> bool {
        self.state == "review" && self.pr.is_empty() && self.open_pr.is_empty()
    }

    /// The row rule: its `row:` is `row`, or its `takes:` lists it, in any case. A row two items
    /// name closes with the last of them to land (ar-1793).
    pub fn works_row(&self, row: &str) -> bool {
        self.row.eq_ignore_ascii_case(row) || words(&self.takes).contains(&row.to_ascii_lowercase())
    }

    /// The asker's own item, which owns nothing for it: its `session:` is `me`, or `reads_sessions`
    /// and its `sessions:` lists `sid`.
    pub fn of_session(&self, me: &str, sid: &str) -> bool {
        (!me.is_empty() && self.session == me) || (self.reads_sessions(me) && self.builds_for(sid))
    }

    /// The session `sid` works this item: its `sessions:` lists it (bare ids, as the plan ledger writes
    /// them). False for no id.
    pub fn builds_for(&self, sid: &str) -> bool {
        !sid.is_empty() && self.sessions.split(' ').any(|x| x == sid)
    }

    /// `of_session` reads its `sessions:`: its `session:` is not `me` but is empty or `me` past
    /// its `<host>@`.
    pub fn reads_sessions(&self, me: &str) -> bool {
        let bare = match me.split_once('@') {
            Some((host, rest)) if !host.contains(':') => rest,
            _ => me,
        };
        !(self.session == me && !me.is_empty()) && (self.session.is_empty() || self.session == bare)
    }

    /// It holds phases of `plan` for a session reading its own plan's
    /// open phases: its `plan:` is a file of that name, or (a canary aside) its task says
    /// `Phase N of <path>` with the file's name in that path, before any `: `, `; ` or `.md ` (a
    /// later path is cited, not held). A task that only cites the path holds none (ar-288).
    pub fn holds_plan(&self, plan: &str) -> bool {
        let b = format!("/{}", base(plan));
        base(&self.plan) == &b[1..]
            || (!self.replay()
                && phase_refs(&self.task).iter().any(|r| {
                    r.find(&b).is_some_and(|i| {
                        let lead = &r[..i];
                        ![": ", "; ", ".md "].iter().any(|s| lead.contains(s))
                    })
                }))
    }

    /// True of every item `holds_plan` is true of for some plan, so
    /// fleet-sessions keeps only those once a pass and tests each row's plan on them alone (ar-8333).
    pub fn holds_any_plan(&self) -> bool {
        !self.plan.is_empty() || (!self.replay() && !phase_refs(&self.task).is_empty())
    }

    /// live_owner's `holds_phase`: the item holds phase `n` of `file`: `phases:` of its `plan:`,
    /// else its task's first line, "P4 of <plan>" or "Plan: <plan> phase 4", or a line of its task
    /// that opens with add_plan's brief, "Phase 4 of the plan <plan>" (a phase promoted from its
    /// board row carries the row's title first and the brief below it: ar-8087 held P13 so).
    pub(super) fn holds_phase(&self, file: &str, n: &str) -> bool {
        if !self.plan.is_empty() {
            return words(&self.phases).iter().any(|w| w == n) && self.names_plan(file);
        }
        let b = base(file).to_ascii_lowercase();
        let task = self.task.to_ascii_lowercase();
        let first = task.split('\n').next().unwrap_or("");
        phase_of_plan(first, n, &b)
            || plan_phase(first, n, &b)
            || task.split('\n').any(|l| brief_phase(l, n, &b))
    }
}

/// `s` with `p` cut from its front, in any ASCII case.
pub(crate) fn strip_icase<'a>(s: &'a str, p: &str) -> Option<&'a str> {
    s.get(..p.len())
        .filter(|h| h.eq_ignore_ascii_case(p))
        .map(|_| &s[p.len()..])
}

/// The byte length of the `[^\s:,]+` run `s` opens with, 0 for none.
pub(crate) fn token(s: &str) -> usize {
    s.find(|c: char| c.is_whitespace() || c == ':' || c == ',')
        .unwrap_or(s.len())
}

/// `(?i)phases? <t>( and <t>)* of (the plan )?[~/]` at the front of `s` (`<t>` a `[^\s:,]+` run):
/// the offset of that `~` or `/`. Each `<t>` runs to the next space, so the greedy reading is the
/// only one a regex could find.
fn phase_ref(s: &str) -> Option<usize> {
    let r = strip_icase(s, "phase")?;
    let r = r
        .strip_prefix(['s', 'S'])
        .filter(|r| r.starts_with(' '))
        .unwrap_or(r);
    let mut r = r.strip_prefix(' ')?;
    loop {
        let t = token(r);
        if t == 0 {
            return None;
        }
        r = &r[t..];
        match strip_icase(r, " and ") {
            Some(next) => r = next,
            None => break,
        }
    }
    let r = strip_icase(r, " of ")?;
    let r = strip_icase(r, "the plan ")
        .filter(|p| p.starts_with(['~', '/']))
        .unwrap_or(r);
    r.starts_with(['~', '/']).then(|| s.len() - r.len())
}

/// Every phase reference in `task`, as its global match finds them (each at a word
/// boundary, the next search from the end of the last): the text from the path's `~` or `/` to the
/// end of its line.
fn phase_refs(task: &str) -> Vec<&str> {
    let mut refs = Vec::new();
    let mut i = 0;
    while let Some(c) = task[i..].chars().next() {
        let bound = !task[..i]
            .chars()
            .next_back()
            .is_some_and(|p| p.is_alphanumeric() || p == '_');
        if let Some(at) = phase_ref(&task[i..]).filter(|_| bound) {
            let r = &task[i + at..];
            let r = &r[..r.find('\n').unwrap_or(r.len())];
            refs.push(r);
            i += at + r.len();
        } else {
            i += c.len_utf8();
        }
    }
    refs
}

/// What may follow a plan file named in a task: `[.,;:) ]` or the end.
fn ends_ref(t: &str) -> bool {
    t.is_empty() || t.starts_with(['.', ',', ';', ':', ')', ' '])
}

/// `s` with `opt` cut from its front when it starts so, then `s`: a regex's `(opt)?`.
fn maybe<'a>(s: &'a str, opt: &str) -> impl Iterator<Item = &'a str> {
    [s.strip_prefix(opt), Some(s)].into_iter().flatten()
}

/// A field's words, as jq's `ascii_downcase | split("[ ,]+")` read them, empties dropped.
fn words(f: &str) -> Vec<String> {
    f.to_ascii_lowercase()
        .split([' ', ','])
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// The places `rest` can start `(\S*/)?<b>`: the offsets just past the optional path, where `b`
/// must follow. Offset 0 always; else each `/` in the run before the first whitespace.
fn path_starts(rest: &str) -> impl Iterator<Item = usize> + '_ {
    let run = rest.find(char::is_whitespace).unwrap_or(rest.len());
    std::iter::once(0).chain(rest[..run].match_indices('/').map(|(i, _)| i + 1))
}

/// `^(phase |p)<n> of (the plan )?(\S*/)?<b>([.,;:) ]|$)` on a lowercased line.
fn phase_of_plan(line: &str, n: &str, b: &str) -> bool {
    ["phase ", "p"].iter().any(|lead| {
        let Some(rest) = line
            .strip_prefix(lead)
            .and_then(|r| r.strip_prefix(n))
            .and_then(|r| r.strip_prefix(" of "))
        else {
            return false;
        };
        maybe(rest, "the plan ")
            .any(|r| path_starts(r).any(|i| r[i..].strip_prefix(b).is_some_and(ends_ref)))
    })
}

/// add_plan's brief, `^phases? <n>( and <m>)* of the plan (\S*/)?<b>([.,;:) ]|$)` on a lowercased
/// line, `n` one of its numbers.
fn brief_phase(line: &str, n: &str, b: &str) -> bool {
    let Some((nums, rest)) = ["phases ", "phase "]
        .iter()
        .find_map(|lead| line.strip_prefix(lead))
        .and_then(|r| r.split_once(" of the plan "))
    else {
        return false;
    };
    let mut ns = nums.split(" and ");
    ns.clone()
        .all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()))
        && ns.any(|x| x == n)
        && path_starts(rest).any(|i| rest[i..].strip_prefix(b).is_some_and(ends_ref))
}

/// `plan: (\S*/)?<b> phase p?<n>\b` anywhere in a lowercased line.
fn plan_phase(line: &str, n: &str, b: &str) -> bool {
    line.match_indices("plan: ").any(|(at, m)| {
        let r = &line[at + m.len()..];
        path_starts(r).any(|i| {
            let Some(t) = r[i..]
                .strip_prefix(b)
                .and_then(|t| t.strip_prefix(" phase "))
            else {
                return false;
            };
            maybe(t, "p").any(|t| {
                t.strip_prefix(n).is_some_and(|after| {
                    !after
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_')
                })
            })
        })
    })
}

/// The active items in `dir`, in listing order: by state (queued, running, review), then
/// by file name. A file gone or unreadable by the time it is read is no item; one with no `slug:`
/// is none either, and is reported (skip_unslugged).
pub fn active_items(dir: &Path) -> Vec<Item> {
    store::ACTIVE
        .iter()
        .flat_map(|st| {
            store::items_in(&dir.join(st))
                .into_iter()
                .filter_map(move |f| {
                    let it = Item::parse(st, &String::from_utf8_lossy(&fs::read(&f).ok()?));
                    if it.is_none() {
                        skip_unslugged(&f);
                    }
                    it.map(|mut it| {
                        it.file = f.to_string_lossy().into_owned();
                        it.awaits = awaits(dir, &it);
                        it
                    })
                })
        })
        .collect()
}

/// `own_refs` of the item at `file`; empty for no file, or one that is no item.
pub(super) fn own_refs(file: &Path) -> String {
    fs::read(file)
        .ok()
        .and_then(|b| Item::parse("", &String::from_utf8_lossy(&b)))
        .map_or(String::new(), |it| it.own_refs())
}

/// `Item::awaits` of `it`: read only for a queued land step with an `after:`, the one item it bears on.
pub(super) fn awaits(dir: &Path, it: &Item) -> Vec<String> {
    if it.state != "queued" || it.after.is_empty() {
        return Vec::new();
    }
    let head = it.headline();
    if land_step_refs(head, head, "").is_empty() {
        return Vec::new();
    }
    let own = words(&it.own_refs());
    it.after
        .split_whitespace()
        .filter_map(|s| {
            let live = store::active_copies(dir, s).pop();
            live.or_else(|| store::latest_done(dir, s))
        })
        .map(|f| store::reviewed_pr(&f))
        .filter(|r| !r.is_empty() && !own.contains(&r.to_ascii_lowercase()))
        .collect()
}

/// The one answer for an active file with no `slug:` header (here and items.rs): say so on
/// stderr at every read.
pub(crate) fn skip_unslugged(f: &Path) {
    eprintln!(
        "agent-queue: skipping {}: no slug header (not listed)",
        f.display()
    );
}

/// What one owner check asks: the kind, the value it owns, the item not counted (by slug, and by
/// file path), the plan an add --plan is queueing (`AQ_ITEM_PLAN`), whose later phases share a
/// cause with it, whether a land step owns the PR it names, and whether `me` stays parked on the PR
/// beside its owner (`twin`, dispatch's pr_twin_owner: one PR, one lander) rather than leaving it.
#[derive(Default)]
pub struct Ask<'a> {
    pub kind: &'a str,
    pub value: &'a str,
    pub me: &'a str,
    pub me_file: &'a str,
    pub own_plan: &'a str,
    pub steps: bool,
    pub twin: bool,
}

/// The order PR owners rank in: queued and running ones first, as listed, then review ones by
/// `(queued, slug)`, so of two items parked on one PR the first queued owns it; a stand-in last.
pub fn rank(found: &mut [&Item]) {
    found.sort_by_key(|it| rank_key(it));
}

/// An owner's `rank` key: a stand-in after every other owner, and none for a queued or running
/// one, which keeps its listed place first.
pub fn rank_key(it: &Item) -> (bool, Option<(String, String)>) {
    (
        stand_in(it),
        (it.state == "review").then(|| (it.queued.clone(), it.slug.clone())),
    )
}

/// An item adopt-prs filed (`from: auto:adopt`) for a PR no item named, with no session running: it
/// stands in for the PR's own item, so any other owner of the PR outranks it. ar-11167 named
/// .dotfiles#6832 after its adopted item pr-<owner>-dotfiles-6832 was filed, and the
/// earlier-queued adopted item outranked it, so both got authors and validators (ar-11516).
pub fn stand_in(it: &Item) -> bool {
    it.from == "auto:adopt" && it.state != "running"
}

/// live_owner: the items, `me` aside, that own the value. Kinds, by value:
/// `area <project>:<area>`, `cause cause:<id>`, `row <board>:<id>` (`works_row`), `plan
/// <file>[#<phase>]`, and `pr <owner>/<repo>#<N>` (`owns_pr`). With `twin` the PR owners are
/// ranked by `rank`, and for a `me` in the queue a review item owns it only when it was queued
/// before `me` (ucp-486 and ucp-486-finish-landing both parked on #2127 and each got a lander,
/// ar-6427); a `stand_in` owns it over no other item, and any other item owns it over a stand-in.
pub fn owners<'a>(items: &'a [Item], q: &Ask) -> Result<Vec<&'a Item>, String> {
    let lv = q.value.to_ascii_lowercase();
    let mut hash = q.value.split('#');
    let (file, phase) = (hash.next().unwrap_or(""), hash.next());
    // jq's `$lv[:i]`, `$lv[i+1:]`: with no colon, the project is empty and the area drops one char.
    let (area_project, area) = lv.split_once(':').unwrap_or_else(|| {
        let rest = lv.char_indices().nth(1).map_or("", |(j, _)| &lv[j..]);
        ("", rest)
    });
    let owns = |it: &Item| -> Result<bool, String> {
        Ok(match q.kind {
            "area" => {
                it.project.eq_ignore_ascii_case(area_project) && it.area.eq_ignore_ascii_case(area)
            }
            "cause" => it.tagged(q.value) && (q.own_plan.is_empty() || !it.names_plan(q.own_plan)),
            "row" => it.works_row(q.value),
            "pr" => it.owns_pr(&lv, true, q.steps),
            "plan" => it.names_plan(file) && phase.is_none_or(|n| it.holds_phase(file, n)),
            k => return Err(format!("live_owner: no kind {k}")),
        })
    };
    let mine = items.iter().find(|it| it.slug == q.me);
    let before_me = |it: &Item| {
        let Some(m) = mine else { return true };
        match (stand_in(it), stand_in(m)) {
            (true, false) => false,
            (false, true) => true,
            _ => it.state != "review" || (&it.queued, &it.slug) < (&m.queued, &m.slug),
        }
    };
    let mut out = Vec::new();
    for it in items
        .iter()
        .filter(|it| it.slug != q.me && (q.me_file.is_empty() || it.file != q.me_file))
    {
        if owns(it)? && (q.kind != "pr" || !q.twin || before_me(it)) {
            out.push(it);
        }
    }
    if q.kind == "pr" && q.twin {
        rank(&mut out);
    }
    Ok(out)
}

/// The first board row of `mine`, its own or one it `takes:`, that `o` works too and may not share, so a
/// row never has two items at work (ar-11242: a failed item put back after its row was promoted again ran
/// beside the new item). Not another phase of its plan: phases may share a row, run side by side or in
/// after: order, and the phase owner check keeps two items off one phase. None for an ask's resume item,
/// which shares its asking item's row by design.
pub fn shared_row(mine: &Item, o: &Item) -> Option<String> {
    if mine.from.starts_with("ask:") || o.slug == mine.slug {
        return None;
    }
    let row = std::iter::once(mine.row.clone())
        .chain(words(&mine.takes))
        .find(|r| !r.is_empty() && o.works_row(r))?;
    let (phases, theirs) = (words(&mine.phases), words(&o.phases));
    let sibling = !mine.plan.is_empty()
        && base(&o.plan) == base(&mine.plan)
        && !phases.is_empty()
        && !theirs.is_empty()
        && !theirs.iter().any(|p| phases.contains(p));
    (!sibling).then_some(row)
}

/// The item a queued `mine` waits behind, and the row they share: a running or review one, and of two
/// queued ones the newer. Never a queued one that waits on `mine` down its after: chain, which would hold
/// both for ever; a started one waits on nothing, so it always holds.
pub fn row_ahead<'a>(items: &'a [Item], mine: &Item) -> Option<(&'a Item, String)> {
    items.iter().find_map(|o| {
        let row = shared_row(mine, o)?;
        let newer = || (&o.queued, &o.slug) > (&mine.queued, &mine.slug);
        let ahead = o.state != "queued" || (newer() && !waits_on(items, o, mine));
        ahead.then_some((o, row))
    })
}

/// Why the queued `mine` waits on a board row it works: the item ahead of it there (row_ahead).
pub fn row_wait(items: &[Item], mine: &Item) -> Option<String> {
    let (o, row) = row_ahead(items, mine)?;
    Some(format!("row {row}: {} is {} on it", o.slug, o.state))
}

/// `o` waits on `mine`, by its slug or a row it works, directly or down the after: chain of the active
/// items, a name read as waitpath reads it: the item of that slug, else the items working that board row.
fn waits_on(items: &[Item], o: &Item, mine: &Item) -> bool {
    let slugged = |name: &str| items.iter().any(|it| it.slug == name);
    let rows = std::iter::once(mine.row.clone()).chain(words(&mine.takes));
    let ids = rows.filter_map(|r| r.rsplit(':').next().map(String::from));
    let own: Vec<String> = std::iter::once(mine.slug.clone())
        .chain(ids.filter(|id| !id.is_empty() && !slugged(id)))
        .collect();
    let afters = |name: &String| -> Vec<String> {
        let slugged = slugged(name);
        items
            .iter()
            .filter(|it| match slugged {
                true => it.slug == *name,
                false => it.works(name),
            })
            .flat_map(|it| it.after.split_whitespace().map(String::from))
            .collect()
    };
    board::walk(&o.slug, &own, |level| {
        level.iter().map(|n| (n.clone(), afters(n))).collect()
    })
    .is_some()
}

/// overlaps: `<id><TAB><slug><TAB><state><TAB><sessions>` for each row id an item works or
/// takes, none of `me` (the item filing) and none of their plans or `own_plan` (one plan's phases
/// share words by design).
pub fn overlaps(items: &[Item], me: &[&str], own_plan: &str, ids: &[&str]) -> Vec<String> {
    let mut plans: Vec<&str> = items
        .iter()
        .filter(|it| me.contains(&it.slug.as_str()) && !it.plan.is_empty())
        .map(|it| it.plan.as_str())
        .collect();
    if !own_plan.is_empty() {
        plans.push(own_plan);
    }
    // Who may overlap does not hang on the id: decide it, and read each one's takes, once.
    let others: Vec<(&Item, Vec<String>)> = items
        .iter()
        .filter(|it| !me.contains(&it.slug.as_str()) && !plans.iter().any(|p| it.names_plan(p)))
        .map(|it| (it, words(&it.takes)))
        .collect();
    let mut out = Vec::new();
    for id in ids {
        for (it, takes) in &others {
            if names_row(&it.row, id) || takes.iter().any(|t| names_row(t, id)) {
                out.push(format!("{id}\t{}\t{}\t{}", it.slug, it.state, it.sessions));
            }
        }
    }
    out
}

/// Whether the row `v`, `<board>:<id>` or a bare id, is the row `id`.
fn names_row(v: &str, id: &str) -> bool {
    v == id || v.strip_suffix(id).is_some_and(|p| p.ends_with(':'))
}

/// task_plan_phase: `(<plan file>, <phase>)` when a task's first line opens "P6 of <plan>" or "Phase
/// 6 of the plan <plan>", or carries "Plan: <plan> phase P3" (plan_landed reads the same two forms).
pub fn task_plan_phase(line: &str) -> Option<(String, String)> {
    let first = ["Phase ", "P"].iter().find_map(|lead| {
        let (n, rest) = super::hold::split_digits(line.strip_prefix(lead)?)?;
        let rest = rest.strip_prefix(" of ")?;
        maybe(rest, "the plan ")
            .find_map(md_path_shortest)
            .map(|p| (p.to_string(), n.to_string()))
    });
    first.or_else(|| {
        line.match_indices("Plan: ").find_map(|(at, m)| {
            let r = &line[at + m.len()..];
            let p = md_path_then(r, |t| phase_after(t).is_some())?;
            let (n, _) = phase_after(&r[p.len()..])?;
            Some((p.to_string(), n.to_string()))
        })
    })
}

/// The shortest start of `s` that ends in `.md` with `[.,;:) ]` or the end after it, so a directory with a
/// space in it still reads (bash `_md_path`).
fn md_path_shortest(s: &str) -> Option<&str> {
    md_path_then(s, ends_ref)
}

/// The shortest start of `s` that ends in `.md` with `ok` true of what follows it (bash `_md_path`).
fn md_path_then(s: &str, ok: impl Fn(&str) -> bool) -> Option<&str> {
    s.match_indices(".md")
        .map(|(i, _)| i + 3)
        .find(|&e| e > 3 && ok(&s[e..]))
        .map(|e| &s[..e])
}

/// The phase number and the rest of `t` when it opens " phase P3" or " phase 3".
fn phase_after(t: &str) -> Option<(&str, &str)> {
    let t = t.strip_prefix(" phase ")?;
    super::hold::split_digits(t.strip_prefix('P').unwrap_or(t))
}

/// task_plan_phases: each `(<plan file>, <phases>)` a task or row brief says it runs: its first line's
/// `task_plan_phase`, else each line opening "Phases 6 and 7 of the plan <plan>" ("6 7"). A path is as
/// written (a leading `~` unexpanded).
pub(crate) fn task_plan_phases(task: &str) -> Vec<(String, String)> {
    let first = task.split('\n').next().unwrap_or("");
    if let Some((p, n)) = task_plan_phase(first) {
        return vec![(p, n)];
    }
    task.split('\n')
        .filter_map(|line| {
            let r = line
                .strip_prefix("Phases ")
                .or_else(|| line.strip_prefix("Phase "))?;
            let (nums, path) = r.split_once(" of the plan ")?;
            let ok = nums
                .split(" and ")
                .all(|x| !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit()));
            let p = md_path_shortest(path).filter(|_| ok)?;
            Some((p.to_string(), nums.replace(" and ", " ")))
        })
        .collect()
}

/// row_last_done: the newest done item naming the row `<board>:<key>`, by a whole line `row:
/// <row>` or `from: board:<row>` anywhere in the file, any case (as `grep -lixF` matched it).
pub fn row_last_done(dir: &Path, row: &str) -> Option<PathBuf> {
    let want = [format!("from: board:{row}"), format!("row: {row}")];
    let named = store::done_days(dir)
        .into_iter()
        .flat_map(|d| store::items_in(&d))
        .filter(|f| {
            fs::read(f).is_ok_and(|b| {
                String::from_utf8_lossy(&b)
                    .split('\n')
                    .any(|l| want.iter().any(|w| l.eq_ignore_ascii_case(w)))
            })
        });
    store::newest_done(named.collect::<Vec<_>>())
}

/// A done item dispatch handed back to its board row (cancelled, `end_reason: returned`): the row waits
/// on its gate (an ask, a hold) and its promote reopens this item with its PR (addrun returned_work), so
/// it still owns that PR while the row is open (bench/native/prs.rs returned_items reads the row; fleet-dispatch's own_parked_pr reads it of a keeper's `keeps:`). Read as no owner, #7086 (ar-11496, waiting on the human's ask XIurjr) went
/// stranded and adopt-prs would have started a second lander on it (ar-12038).
pub fn returned(i: &Value) -> bool {
    i.at("state").as_str() == Some("done")
        && i.at("status").as_str() == Some("cancelled")
        && i.at("end_reason").as_str() == Some("returned")
}

/// Whether a returned item holds what a new item filed from its row would lose, so the row's promote
/// reopens it (addrun returned_work): a PR, a pushed branch, a salvage, a reviewed PR (a validate item's
/// work, with its verdict), a command (`run`: a job's, admitted once, which a row cannot carry), or the
/// origin of an item another item filed (`from: item:`, with its `takes`).
pub fn carries_work(field: &dyn Fn(&str) -> String) -> bool {
    ["pr", "branch", "salvage", "review_pr", "run"]
        .iter()
        .any(|k| !field(k).is_empty())
        || field("from").starts_with("item:")
}

/// The rows, `<board>:<key>` lowercased, whose newest done item (newest_done's order) went back to them
/// holding what a new item would lose (carries_work), which the row's promote reopens (addrun returned_work). Read in one pass
/// over the done items: a board walk asks it of every row a file lock holds.
pub fn rows_with_returned_work(dir: &Path) -> HashSet<String> {
    let mut newest = HashMap::new();
    let days = store::done_days(dir);
    for f in days.iter().flat_map(|d| store::items_in(d)) {
        let Ok(text) = fs::read(&f) else { continue };
        let text = String::from_utf8_lossy(&text);
        let field = |k: &str| {
            let head = text.lines().take_while(|l| *l != "---");
            let mut at = head.filter_map(|l| l.strip_prefix(k)?.strip_prefix(':'));
            at.next().unwrap_or("").trim()
        };
        let work = field("end_reason") == "returned" && carries_work(&|k| field(k).to_string());
        let mtime = fs::metadata(&f).and_then(|m| m.modified()).ok();
        let run = (field("finished").to_string(), mtime, f.clone(), work);
        let from = field("from").strip_prefix("board:").unwrap_or("");
        for row in [field("row"), from].into_iter().filter(|r| !r.is_empty()) {
            let kept = newest
                .entry(row.to_ascii_lowercase())
                .or_insert_with(|| run.clone());
            if run > *kept {
                *kept = run.clone();
            }
        }
    }
    let with_work = newest.into_iter().filter(|(_, run)| run.3);
    with_work.map(|(row, _)| row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn item(head: &str, task: &str) -> Item {
        Item::parse("queued", &format!("{head}\n---\n{task}\n")).unwrap()
    }

    fn slugs(items: &[Item], kind: &str, value: &str, me: &str, own_plan: &str) -> Vec<String> {
        let q = Ask {
            kind,
            value,
            me,
            own_plan,
            ..Ask::default()
        };
        owners(items, &q)
            .unwrap()
            .into_iter()
            .map(|it| it.slug.clone())
            .collect()
    }

    #[test]
    fn a_queued_item_waits_behind_the_one_ahead_on_its_row() {
        let head = |slug: &str, at: &str, more: &str| {
            item(
                &format!("slug: {slug}\nrow: a:ar-1\nqueued: {at}\n{more}"),
                "t",
            )
        };
        let ahead = |mine: &Item, other: Item| {
            row_ahead(&[mine.clone(), other], mine).map(|(o, _)| o.slug.clone())
        };
        let (old, new) = (head("old", "1", ""), head("new", "2", ""));
        assert_eq!(ahead(&old, new.clone()).as_deref(), Some("new"));
        let mut elsewhere = item("slug: else\nrow: a:ar-8\nqueued: 3", "t");
        elsewhere.state = "running".into();
        assert_eq!(ahead(&old, elsewhere), None, "another row holds nothing");
        assert_eq!(
            ahead(&new, old.clone()),
            None,
            "the older one does not hold"
        );
        let mut review = old.clone();
        review.state = "review".into();
        assert_eq!(ahead(&new, review).as_deref(), Some("old"), "at work holds");
        let takes = head("t", "1", "row: a:ar-2\ntakes: a:ar-1");
        assert_eq!(ahead(&takes, new.clone()).as_deref(), Some("new"));
        let chain = [
            old.clone(),
            head("new", "2", "after: mid"),
            head("mid", "0", "after: x old"),
        ];
        assert!(row_ahead(&chain, &old).is_none(), "it would never start");
        let by_row = [
            old.clone(),
            head("new", "2", "after: ar-9"),
            head("z", "0", "row: a:ar-9\nafter: old"),
        ];
        assert!(row_ahead(&by_row, &old).is_none(), "through a row's item");
        let phase =
            |slug: &str, at: &str, n: &str| head(slug, at, &format!("plan: p.md\nphases: {n}"));
        let (p1, p2) = (phase("p1", "1", "1"), phase("p2", "2", "2"));
        assert_eq!(ahead(&p1, p2), None, "phases of a plan share its row");
        let again = phase("p1-2", "2", "1");
        assert_eq!(
            ahead(&p1, again).as_deref(),
            Some("p1-2"),
            "one phase twice"
        );
        let resume = head("res", "1", "from: ask:x1");
        assert_eq!(ahead(&resume, new), None, "it shares the asker's row");
    }

    #[test]
    fn a_newer_item_waiting_on_a_row_of_the_older_one_does_not_hold_it() {
        let ahead = |after: &str, state: &str, third: &str| {
            let old = item("slug: old\nrow: a:ar-1\ntakes: a:ar-2\nqueued: 1", "t");
            let mut new = item(
                &format!("slug: new\nrow: a:ar-1\nqueued: 2\nafter: {after}"),
                "t",
            );
            new.state = state.into();
            let items = [old.clone(), new, item(third, "t")];
            row_ahead(&items, &old).map(|(o, _)| o.slug.clone())
        };
        let mid = "slug: mid\nrow: a:ar-3\nafter: ar-2";
        assert_eq!(ahead("ar-2", "queued", mid), None, "a row old takes");
        assert_eq!(ahead("ar-3", "queued", mid), None, "down the chain");
        for (after, state, third, why) in [
            ("ar-9", "queued", mid, "a row old does not work"),
            ("ar-2", "running", mid, "a started item waits on nothing"),
            (
                "ar-2",
                "queued",
                "slug: ar-2\nrow: a:ar-4",
                "a live slug is that item",
            ),
        ] {
            assert_eq!(ahead(after, state, third).as_deref(), Some("new"), "{why}");
        }
    }

    #[test]
    fn the_header_keeps_the_last_value_and_the_body_is_the_task() {
        let it = Item::parse(
            "running",
            "slug: a\ntags: x\ntags:   red cause:c1\n:no key\nnot a header\n---\nline one\n---\nline two\n\n\n",
        )
        .unwrap();
        assert_eq!(it.slug, "a");
        assert_eq!(it.state, "running");
        assert_eq!(
            it.tags, "red cause:c1",
            "the last tags: wins, leading spaces cut"
        );
        assert_eq!(it.task, "line one\n---\nline two", "a later --- is body");
        assert!(Item::parse("queued", "slug:\nproject: p\n---\nx\n").is_none());
        assert!(Item::parse("queued", "project: p\n---\nslug: a\n").is_none());
    }

    #[test]
    fn row_is_the_row_line_else_the_board_it_came_from() {
        assert_eq!(
            item("slug: a\nrow: ar:ar-1\nfrom: board:x:y", "t").row,
            "ar:ar-1"
        );
        assert_eq!(
            item("slug: a\nrow:\nfrom: board:ar:ar-2", "t").row,
            "ar:ar-2"
        );
        assert_eq!(item("slug: a\nfrom: human", "t").row, "");
    }

    #[test]
    fn cause_owners_skip_me_and_a_later_phase_of_the_plan_being_queued() {
        let items = [
            item("slug: a\ntags: red cause:c1", "t"),
            item("slug: b\ntags: cause:c1x", "t"),
            item("slug: p-p1\ntags: cause:c2\nplan: /x/plans/p.md", "t"),
        ];
        assert_eq!(slugs(&items, "cause", "cause:c1", "", ""), ["a"]);
        assert!(slugs(&items, "cause", "cause:c1", "a", "").is_empty());
        assert_eq!(slugs(&items, "cause", "cause:c2", "", ""), ["p-p1"]);
        assert!(
            slugs(&items, "cause", "cause:c2", "", "/y/p.md").is_empty(),
            "a phase of the plan being queued is the same work"
        );
        assert_eq!(slugs(&items, "cause", "cause:c2", "", "/y/q.md"), ["p-p1"]);
    }

    #[test]
    fn a_row_is_owned_by_the_item_on_it_or_taking_it() {
        let items = [
            item("slug: a\nrow: ar:ar-1", "t"),
            item("slug: b\ntakes: ar:ar-2, AR:AR-3", "t"),
            item("slug: c\nfrom: board:ar:ar-4", "t"),
        ];
        assert_eq!(slugs(&items, "row", "ar:ar-1", "", ""), ["a"]);
        assert_eq!(slugs(&items, "row", "ar:ar-3", "", ""), ["b"]);
        assert_eq!(
            slugs(&items, "row", "AR:AR-2", "", ""),
            ["b"],
            "takes reads any case"
        );
        assert_eq!(slugs(&items, "row", "ar:ar-4", "", ""), ["c"]);
        assert_eq!(
            slugs(&items, "row", "AR:AR-1", "", ""),
            ["a"],
            "row: reads any case, as takes: does"
        );
        assert!(slugs(&items, "row", "ar:ar-11", "", "").is_empty());
    }

    #[test]
    fn a_pr_is_owned_by_pr_or_open_pr_and_never_by_a_validate_item() {
        let items = [
            item("slug: a\npr: o/game#7", "t"),
            item("slug: b\nopen_pr: o/game#8 o/app#1", "t"),
            item("slug: v\ntags: validate\npr: o/game#9", "t"),
        ];
        assert_eq!(slugs(&items, "pr", "o/game#7", "", ""), ["a"]);
        assert_eq!(slugs(&items, "pr", "O/App#1", "", ""), ["b"]);
        assert!(slugs(&items, "pr", "o/game#70", "", "").is_empty());
        assert!(slugs(&items, "pr", "o/app#7", "", "").is_empty());
        assert!(slugs(&items, "pr", "o/game#9", "", "").is_empty());
    }

    #[test]
    fn a_land_step_owns_its_pr_only_when_asked_and_a_review_twin_queued_later_owns_none() {
        let items = [
            item("slug: me\nqueued: 2026-12-13T10:00:00Z\npr: o/game#12", "t"),
            item(
                "slug: a-step\nqueued: 2026-12-13T10:00:00Z\ntitle: land o/game#12 once it is green",
                "t",
            ),
            item("slug: bare\ntitle: land o/game#12 after #3", "t"),
            item("slug: v\ntags: validate\ntitle: land o/game#12", "t"),
        ];
        let ask = |me: &'static str, steps: bool| Ask {
            kind: "pr",
            value: "o/game#12",
            me,
            steps,
            twin: steps,
            ..Ask::default()
        };
        let of = |items: &[Item], q: &Ask| -> Vec<String> {
            owners(items, q)
                .unwrap()
                .into_iter()
                .map(|it| it.slug.clone())
                .collect()
        };
        assert_eq!(of(&items, &ask("me", false)), Vec::<String>::new());
        assert_eq!(
            of(&items, &ask("me", true)),
            ["a-step"],
            "a headline with a bare #3 names no repo, and a validate item owns nothing"
        );
        // Both in review on one stamp: the earlier slug owns, the later one owns nothing for it.
        let mut parked = items.clone();
        for it in &mut parked {
            it.state = "review".into();
        }
        assert_eq!(of(&parked, &ask("me", true)), ["a-step"]);
        assert_eq!(of(&parked, &ask("a-step", true)), Vec::<String>::new());
        let leaving = Ask {
            twin: false,
            ..ask("a-step", true)
        };
        assert_eq!(
            of(&parked, &leaving),
            ["me"],
            "an item leaving the PR (a cancel) is no twin: the later one takes it over"
        );
        assert!(parked[1].step_only() && !parked[0].step_only());
        // An asker not in the queue (an add) meets every owner, queued ones first.
        assert_eq!(of(&parked[..2], &ask("new", true)), ["a-step", "me"]);
        let mut mixed = parked[..2].to_vec();
        mixed[1].state = "running".into();
        assert_eq!(of(&mixed, &ask("new", true)), ["a-step", "me"]);
        mixed[0].state = "queued".into();
        mixed[1].state = "review".into();
        assert_eq!(of(&mixed, &ask("new", true)), ["me", "a-step"]);
    }

    #[test]
    fn a_row_held_only_through_takes_is_owned_and_a_repeat_is_told_by_its_file() {
        let mut items = [
            item("slug: fix\nrow: game:gm-1", "t"),
            item("slug: other\ntakes: game:GM-2", "t"),
        ];
        items[0].file = "/q/queued/20261220-100000-fix.md".into();
        let ask = |me: &'static str, me_file: &'static str, value: &'static str| Ask {
            kind: "row",
            value,
            me,
            me_file,
            ..Ask::default()
        };
        assert_eq!(
            owners(&items, &ask("", "", "game:gm-2")).unwrap()[0].slug,
            "other"
        );
        assert!(owners(&items, &ask("other", "", "game:gm-2"))
            .unwrap()
            .is_empty());
        // The item done and its --repeat rerun queued under the same slug: only the file tells them apart.
        let found = owners(
            &items,
            &ask("", "/q/done/2026-12/20261220-100000-fix.md", "game:gm-1"),
        )
        .unwrap();
        assert_eq!(found[0].slug, "fix");
        assert!(owners(
            &items,
            &ask("", "/q/queued/20261220-100000-fix.md", "game:gm-1")
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn the_asker_owns_nothing_for_itself_unless_its_session_differs() {
        let it = item("slug: a\nsession: w:agent-1\nsessions: s1 s2", "t");
        assert!(it.of_session("w:agent-1", ""));
        assert!(
            it.of_session("box@w:agent-1", "s2"),
            "a worker's row is its bare session"
        );
        assert!(!it.of_session("box@w:agent-1", ""));
        assert!(!it.of_session("w:agent-2", "s2"));
        let bare = item("slug: b\nsessions: s1", "t");
        assert!(bare.of_session("w:agent-9", "s1") && !bare.of_session("", ""));
    }

    #[test]
    fn an_area_is_project_and_area_in_any_case() {
        let items = [
            item("slug: a\nproject: Game\narea: UI", "t"),
            item("slug: b\nproject: game\narea: net", "t"),
        ];
        assert_eq!(slugs(&items, "area", "game:ui", "", ""), ["a"]);
        assert!(slugs(&items, "area", "app:ui", "", "").is_empty());
        assert!(slugs(&items, "area", "game:u", "", "").is_empty());
        // No colon: the project is empty and the area loses one char, a multi-byte one whole (jq's slice).
        let bare = [item("slug: c\nproject: \narea: ui", "t")];
        assert_eq!(slugs(&bare, "area", "\u{e9}ui", "", ""), ["c"]);
        assert!(slugs(&bare, "area", "\u{e9}u", "", "").is_empty());
    }

    #[test]
    fn a_plan_phase_is_held_by_phases_or_the_tasks_first_line() {
        let items = [
            item(
                "slug: own-p1\nplan: /p/own.md\nphases: 1, 3",
                "P1 of /p/own.md",
            ),
            item("slug: hand", "P4 of the plan /p/own.md: by hand"),
            item("slug: named", "fix it\nPlan: ~/p/own.md phase P5"),
            item("slug: inline", "Work on it. Plan: ~/p/own.md phase p6 now"),
            item("slug: canary\nfrom: canary", "P7 of /p/own.md"),
            item("slug: other", "P8 of /p/own.mdx"),
            item(
                "slug: ar-9\nfrom: board:lv:ar-9",
                "feat(x): the row title (P9)\nwas: #agent P9\nPhase 9 of the plan /p/own.md: brief",
            ),
            item(
                "slug: two",
                "row title\nPhases 10 and 11 of the plan /p/own.md: brief\nsee Phase 12 of the plan /p/own.md",
            ),
        ];
        assert_eq!(slugs(&items, "plan", "/q/own.md#1", "", ""), ["own-p1"]);
        assert_eq!(slugs(&items, "plan", "/q/own.md#3", "", ""), ["own-p1"]);
        assert!(slugs(&items, "plan", "/q/own.md#2", "", "").is_empty());
        assert_eq!(slugs(&items, "plan", "/p/own.md#4", "", ""), ["hand"]);
        assert!(
            slugs(&items, "plan", "/p/own.md#5", "", "").is_empty(),
            "only the first line of the task names a phase"
        );
        assert_eq!(slugs(&items, "plan", "/p/own.md#6", "", ""), ["inline"]);
        assert!(
            slugs(&items, "plan", "/p/own.md#7", "", "").is_empty(),
            "a canary holds none"
        );
        assert!(slugs(&items, "plan", "/p/own.md#8", "", "").is_empty());
        assert!(slugs(&items, "plan", "/p/own.md#40", "", "").is_empty());
        assert_eq!(
            slugs(&items, "plan", "/p/own.md#9", "", ""),
            ["ar-9"],
            "a promoted row holds the phase its brief line names, below the row's title"
        );
        assert_eq!(slugs(&items, "plan", "/p/own.md#10", "", ""), ["two"]);
        assert_eq!(slugs(&items, "plan", "/p/own.md#11", "", ""), ["two"]);
        assert!(
            slugs(&items, "plan", "/p/own.md#12", "", "").is_empty(),
            "a brief holds a phase only on a line it opens"
        );
        assert_eq!(
            slugs(&items, "plan", "/p/own.md", "", ""),
            ["own-p1", "hand", "named", "inline", "other", "ar-9", "two"],
            "with no phase, every item naming the file"
        );
        assert_eq!(
            slugs(&items, "plan", "/p/own.md#4", "hand", ""),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_phase_patterns_need_their_terminators() {
        let b = "own.md";
        assert!(phase_of_plan("p4 of own.md", "4", b));
        assert!(phase_of_plan(
            "phase 4 of the plan ~/x/own.md, then",
            "4",
            b
        ));
        assert!(phase_of_plan("p4 of ~/x/y/own.md)", "4", b));
        assert!(!phase_of_plan("p4 of own.mdx", "4", b));
        assert!(!phase_of_plan("p4 of x-own.md", "4", b));
        assert!(!phase_of_plan("p44 of own.md", "4", b));
        assert!(!phase_of_plan("see p4 of own.md", "4", b));
        assert!(plan_phase("plan: own.md phase 4", "4", b));
        assert!(plan_phase("x plan: a/own.md phase p4.", "4", b));
        assert!(!plan_phase("plan: own.md phase 45", "4", b));
        assert!(!plan_phase("plan: own.md phase 4x", "4", b));
        assert!(!plan_phase("plan: a b/own.md phase 4", "4", b));
        assert!(brief_phase("phase 4 of the plan /x/own.md: do it", "4", b));
        assert!(brief_phase(
            "phases 3 and 4 of the plan /x/own.md: do",
            "4",
            b
        ));
        assert!(!brief_phase(
            "phases 3 and 44 of the plan /x/own.md:",
            "4",
            b
        ));
        assert!(!brief_phase("phase 4 of /x/own.md:", "4", b));
        assert!(!brief_phase("phase 4 of the plan /x/own.mdx:", "4", b));
        assert!(!brief_phase("see phase 4 of the plan /x/own.md:", "4", b));
    }

    #[test]
    fn an_unknown_kind_is_an_error() {
        let q = Ask {
            kind: "nope",
            value: "x",
            ..Ask::default()
        };
        assert!(owners(&[item("slug: a", "t")], &q).is_err());
    }

    #[test]
    fn overlaps_skip_me_my_plan_and_the_plan_being_filed() {
        let items = [
            item("slug: me\nplan: /p/mine.md", "t"),
            item("slug: sib\nplan: /p/mine.md\nrow: ar:ar-1", "t"),
            item("slug: hand\nrow: ar:ar-1\nsessions: s1 s2", "t"),
            item("slug: taker\ntakes: ar:ar-2", "t"),
            item("slug: filed\nrow: ar:ar-2\nplan: /p/new.md", "t"),
        ];
        assert_eq!(
            overlaps(&items, &["me"], "", &["ar-1", "ar-2", "ar-9"]),
            [
                "ar-1\thand\tqueued\ts1 s2",
                "ar-2\ttaker\tqueued\t",
                "ar-2\tfiled\tqueued\t"
            ]
        );
        assert_eq!(
            overlaps(&items, &[], "/x/new.md", &["ar:ar-2"]),
            ["ar:ar-2\ttaker\tqueued\t"]
        );
        assert_eq!(
            overlaps(&items, &[], "", &["ar-1"]),
            ["ar-1\tsib\tqueued\t", "ar-1\thand\tqueued\ts1 s2"],
            "negative control: with no self, the plan's own item overlaps"
        );
    }

    #[test]
    fn task_plan_phase_reads_both_forms() {
        let tp = |l: &str| task_plan_phase(l);
        let some = |p: &str, n: &str| Some((p.to_string(), n.to_string()));
        assert_eq!(tp("P6 of /p/x.md: do it"), some("/p/x.md", "6"));
        assert_eq!(tp("Phase 12 of the plan ~/p/x.md"), some("~/p/x.md", "12"));
        assert_eq!(
            tp("P6 of /p/a.md.md now"),
            some("/p/a.md", "6"),
            "the shortest path, as bash _md_path reads it"
        );
        assert_eq!(
            tp("Do it. Plan: /p/x.md phase P3 next"),
            some("/p/x.md", "3")
        );
        assert_eq!(tp("Plan: /p/x.md phase 3"), some("/p/x.md", "3"));
        assert_eq!(
            tp("p6 of /p/x.md"),
            None,
            "the bash pattern is case-sensitive"
        );
        assert_eq!(
            tp("P1 of /sb space/lp.md. Read it first."),
            some("/sb space/lp.md", "1"),
            "a directory with a space still reads"
        );
        assert_eq!(
            tp("Plan: /sb space/x.md phase P2"),
            some("/sb space/x.md", "2")
        );
        assert_eq!(tp("P6 of /p/x.mdx"), None);
        assert_eq!(tp("P of /p/x.md"), None);
        assert_eq!(
            tp("P6 of .md"),
            None,
            "a path is one character or more before .md"
        );
        assert_eq!(tp("Plan: /p/x.md phase"), None);
        assert_eq!(tp("fix the add"), None);
    }

    #[test]
    fn row_last_done_reads_whole_lines_in_any_case_across_days() {
        let s = Scratch::new("owners-rowdone");
        let d = &s.0;
        write(
            &d.join("done/2026-12-01/a.md"),
            "slug: a\nfinished: 2026-12-01T10:00:00Z\nrow: ar:ar-1\n---\nt\n",
        );
        write(
            &d.join("done/2026-12-02/b.md"),
            "slug: b\nfinished: 2026-12-02T10:00:00Z\nFROM: BOARD:AR:AR-1\n---\nt\n",
        );
        write(
            &d.join("done/2026-12-03/c.md"),
            "slug: c\nfinished: 2026-12-03T10:00:00Z\nrow: ar:ar-10\n---\nsee row: ar:ar-1 here\n",
        );
        write(&d.join("queued/q.md"), "slug: q\nrow: ar:ar-1\n---\nt\n");
        assert_eq!(
            row_last_done(d, "ar:ar-1"),
            Some(d.join("done/2026-12-02/b.md"))
        );
        assert_eq!(
            row_last_done(d, "ar:ar-10"),
            Some(d.join("done/2026-12-03/c.md"))
        );
        assert_eq!(row_last_done(d, "ar:ar-2"), None);
    }

    #[test]
    fn a_row_has_returned_work_by_its_newest_run_alone() {
        let s = Scratch::new("owners-returned");
        let done = |name: &str, head: &str| {
            write(
                &s.0.join(format!("done/2026-12-0{name}.md")),
                &format!("slug: x\n{head}\n---\nbranch: said in the brief\n"),
            )
        };
        let back = "end_reason: returned\nfinished: 2026-12-02T10:00:00Z";
        done("2/a", &format!("{back}\nrow: ar:AR-1\nbranch: b"));
        done("2/b", &format!("{back}\nfrom: board:ar:ar-2\npr: o/r#1"));
        done("2/f", &format!("{back}\nrow: ar:ar-5\nfrom: item:other"));
        done("2/g", &format!("{back}\nrow: ar:ar-6\nrun: deploy-step x"));
        // none of these: no work on it, and a later run that ended
        done("2/c", &format!("{back}\nrow: ar:ar-3"));
        done("2/d", &format!("{back}\nrow: ar:ar-4\nbranch: b"));
        done(
            "3/e",
            "finished: 2026-12-03T10:00:00Z\nrow: ar:ar-4\npr: o/r#2",
        );
        let want = ["ar:ar-1", "ar:ar-2", "ar:ar-5", "ar:ar-6"].map(String::from);
        assert_eq!(rows_with_returned_work(&s.0), HashSet::from(want));
    }

    #[test]
    fn active_items_list_by_state_then_name_and_skip_a_file_with_no_slug() {
        let s = Scratch::new("owners-active");
        let d = &s.0;
        write(&d.join("running/1-r.md"), "slug: r\n---\nt\n");
        write(&d.join("queued/2-q.md"), "slug: q2\n---\nt\n");
        write(&d.join("queued/1-q.md"), "slug: q1\n---\nt\n");
        write(&d.join("queued/3-x.md"), "project: p\n---\nt\n");
        write(&d.join("review/1-v.md"), "slug: v\n---\nt\n");
        write(&d.join("done/2026-12-01/1-d.md"), "slug: d\n---\nt\n");
        let got: Vec<_> = active_items(d)
            .into_iter()
            .map(|i| format!("{}:{}", i.state, i.slug))
            .collect();
        assert_eq!(got, ["queued:q1", "queued:q2", "running:r", "review:v"]);
    }

    #[test]
    fn a_queued_land_step_after_a_review_of_the_pr_leaves_it_to_its_author() {
        let s = Scratch::new("owners-awaits");
        let d = &s.0;
        let v = "slug: v\ntags: validate\nreview_pr: O/r#7\nstatus: ok\n---\nt\n";
        write(&d.join("done/2026-12-01/1-v.md"), v);
        let step = "slug: s\nafter: v\ntitle: land o/s#1 once o/r#7 merges\n";
        write(&d.join("queued/1-s.md"), &format!("{step}---\nt\n"));
        let owns = |pr: &str| active_items(d)[0].owns_pr(pr, true, true);
        assert!(!owns("o/r#7"), "it waits for that merge");
        assert!(owns("o/s#1"), "the PR it lands is its own");
        // The step that lands the reviewed PR itself is its worker, not a waiter.
        write(
            &d.join("queued/1-s.md"),
            "slug: s\nafter: v\ntitle: land o/r#7 (its author) once reviewed\n---\nt\n",
        );
        assert!(owns("o/r#7"));
        // Named in its pr:, or once it runs, the PR is its work.
        write(
            &d.join("queued/1-s.md"),
            &format!("{step}pr: o/r#7\n---\nt\n"),
        );
        assert!(owns("o/r#7"));
        fs::remove_file(d.join("queued/1-s.md")).unwrap();
        write(&d.join("running/1-s.md"), &format!("{step}---\nt\n"));
        assert!(owns("o/r#7"));
    }

    fn items_of(list: &str) -> Vec<Item> {
        crate::json::parse(list)
            .unwrap()
            .items()
            .iter()
            .map(Item::from_json)
            .collect()
    }

    #[test]
    fn holds_plan_takes_a_phase_of_the_plan_and_holds_any_plan_any_phase_reference() {
        let items = items_of(concat!(
            r#"[{"plan":"/a/p.md"},{"task":"Phase 2 of /a/p.md"},"#,
            r#"{"task":"Phases 2 and 3 of the plan ~/x/p.md: go"},{"from":"canary","task":"Phase 1 of /a/p.md"},"#,
            r#"{"task":"Execute /a/p.md"},{"task":"phase 2: see /a/p.md"},{"plan":""},{"task":"Phase 2 of /a/q.md"}]"#
        ));
        let holds: Vec<_> = items.iter().map(|i| i.holds_plan("/b/p.md")).collect();
        assert_eq!(holds, [true, true, true, false, false, false, false, false]);
        let any: Vec<_> = items.iter().map(Item::holds_any_plan).collect();
        assert_eq!(any, [true, true, true, false, false, false, false, true]);
        // a canary's plan: field holds its plan; only its task is a replay
        let canary = items_of(concat!(
            r#"[{"from":"canary","task":"Phase 1 of /a/my-plan.md"},{"from":"session","task":"Phase 1 of /a/my-plan.md"},"#,
            r#"{"from":"canary","plan":"/a/my-plan.md"}]"#
        ));
        let holds: Vec<_> = canary
            .iter()
            .map(|i| i.holds_plan("/b/my-plan.md"))
            .collect();
        assert_eq!(holds, [false, true, true]);
    }

    #[test]
    fn a_phase_reference_starts_a_word_and_a_cited_path_after_it_is_not_held() {
        let held = |task: &str| {
            let it = Item {
                task: task.into(),
                ..Item::default()
            };
            it.holds_plan("/b/p.md")
        };
        assert!(held("(PHASE 2 of the plan /a/p.md)"));
        assert!(held("row title\nbody\nPhase 2 of the plan /a/p.md: go"));
        assert!(held("see phase 1 of /a/q.md\nPhase 4 of /a/p.md"));
        assert!(!held("subphase 2 of /a/p.md"));
        assert!(!held("Phase 2 of /a/q.md and /a/p.md"));
        assert!(!held("Phase 2 of /a/q.md: see /a/p.md"));
        assert!(!held("Phase 2 and  3 of /a/p.md"));
        assert!(!held("Phase 2 of the plan p.md"));
    }

    #[test]
    fn an_adopted_stand_in_yields_its_pr_to_the_item_that_names_it_unless_its_session_runs() {
        // ar-11516: the adopted item was queued first, so by queue order alone it outranked ar-11167.
        let mut items = [
            item(
                "slug: pr-o-r-6832\nfrom: auto:adopt\nqueued: 2026-12-22T13:41:07Z\npr: o/r#6832",
                "t",
            ),
            item(
                "slug: ar-11167\nfrom: board:agent-runtime:ar-11167\nqueued: 2026-12-22T14:36:26Z\nopen_pr: o/r#6832",
                "t",
            ),
        ];
        let of = |items: &[Item], me: &'static str| -> Vec<String> {
            let q = Ask {
                kind: "pr",
                value: "o/r#6832",
                me,
                twin: true,
                ..Ask::default()
            };
            owners(items, &q)
                .unwrap()
                .into_iter()
                .map(|it| it.slug.clone())
                .collect()
        };
        for st in ["review", "queued"] {
            items.iter_mut().for_each(|it| it.state = st.into());
            assert_eq!(of(&items, "pr-o-r-6832"), ["ar-11167"], "{st}");
            assert_eq!(of(&items, "ar-11167"), Vec::<String>::new(), "{st}");
            assert_eq!(of(&items, "new"), ["ar-11167", "pr-o-r-6832"], "{st}");
        }
        // NEGATIVE CONTROL: a running adopted item is a live session on the PR, so it owns it.
        items[0].state = "running".into();
        items[1].state = "review".into();
        assert_eq!(of(&items, "ar-11167"), ["pr-o-r-6832"]);
        assert!(!stand_in(&items[0]) && !stand_in(&items[1]));
    }
}
