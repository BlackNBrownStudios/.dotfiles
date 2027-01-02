//! One queue item as its file or JSON line gives it, and what its own text says it works: its rows, its
//! PRs ([`refs`]) and its plan phases ([`Label`]). It reads no queue, so the modules below the queue
//! (plan links, link rules) and every reader above it share it; who owns a piece of work across the
//! queue is `queue::owners`.

mod label;
pub mod refs;

pub use label::Label;
pub(crate) use label::{digits_end, label_at};

use agent_core::caller::base;
use fleet_base::json::Value;
use refs::{land_objects, land_step_refs};
use std::fs;
use std::path::Path;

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
    pub(crate) fn tagged(&self, t: &str) -> bool {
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
    pub(crate) fn headline(&self) -> &str {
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
    /// lands ([`land_objects`]). It never waits on the merge of one.
    pub fn own_refs(&self) -> String {
        let lands = land_objects(self.headline()).join(" ");
        format!("{} {} {lands}", self.pr, self.open_pr)
    }

    /// It is a land step of `pr` (lowercased): [`land_step_refs`] reads its headline and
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
    pub(crate) fn holds_phase(&self, file: &str, n: &str) -> bool {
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
pub(crate) fn ends_ref(t: &str) -> bool {
    t.is_empty() || t.starts_with(['.', ',', ';', ':', ')', ' '])
}

/// `s` with `opt` cut from its front when it starts so, then `s`: a regex's `(opt)?`.
pub(crate) fn maybe<'a>(s: &'a str, opt: &str) -> impl Iterator<Item = &'a str> {
    [s.strip_prefix(opt), Some(s)].into_iter().flatten()
}

/// A field's words, as jq's `ascii_downcase | split("[ ,]+")` read them, empties dropped.
pub(crate) fn words(f: &str) -> Vec<String> {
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

/// add_plan's brief, `^phases? <label>( and <label>)* of the plan (\S*/)?<b>([.,;:) ]|$)` on a lowercased
/// line, `n` one of its numbers.
fn brief_phase(line: &str, n: &str, b: &str) -> bool {
    let Some((nums, rest)) = ["phases ", "phase "]
        .iter()
        .find_map(|lead| line.strip_prefix(lead))
        .and_then(|r| r.split_once(" of the plan "))
    else {
        return false;
    };
    Label::joined(nums).is_some_and(|ns| ns.contains(&n))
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

/// Whether the row `v`, `<board>:<id>` or a bare id, is the row `id`.
pub(crate) fn names_row(v: &str, id: &str) -> bool {
    v == id || v.strip_suffix(id).is_some_and(|p| p.ends_with(':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(head: &str, task: &str) -> Item {
        crate::queue::fixture::parsed("queued", &format!("{head}\n"), &format!("{task}\n"))
    }

    fn items_of(list: &str) -> Vec<Item> {
        fleet_base::json::parse(list)
            .unwrap()
            .items()
            .iter()
            .map(Item::from_json)
            .collect()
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
                ..crate::queue::fixture::owned("", "")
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
}
