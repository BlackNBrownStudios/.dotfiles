//! Who already holds a piece of work: the one rule and reader of the queue for "is this taken" (the
//! store op `owners`, the native `overlaps` and `owner-check` (tallies) and `row_last_done`, and the
//! plan phase a task names). An add, a set, a plan's queueing, notes' overlap report, dispatch's PR
//! twin and row close, agent-land's row close and fleet-sessions' PR owner all ask it, so one red,
//! one row, one PR and one plan phase each have one live item. It reads the active item files as
//! item-list lists them (the header's last value of a key wins, `row` as items.rs derive_row
//! derives it), under the shared lock the store op takes unless the caller passes `--held`.

use super::admit::{land_objects, land_step_refs};
use super::{board, store};
use agent_core::caller::base;
use fleet_base::json::Value;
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
mod tests;
