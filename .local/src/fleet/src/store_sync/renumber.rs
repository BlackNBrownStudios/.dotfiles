//! The follow of renumbered board rows: when a merge gave a row a new id, the queue items and plans that named it
//! follow. `follow-merges` (the sync's exit) reads each merge since the last sync; `follow-renumbered MERGE...`
//! reads the merges named.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::feed::args;
use super::Ctx;
use crate::queue::planfollow::{follow, store_plans, Rows};
use fleet_base::ere::Ere;
use fleet_base::json::{text_at, Value};

/// `follow-renumbered MERGE...`: follow the renumbers the merges named.
pub(super) fn follow_named(ctx: &Ctx, merges: &[&str]) -> i32 {
    follow_renumbered(ctx, &Here::find(), merges)
}

/// The sync's exit: follow the renumbers of each merge since the last sync.
pub(super) fn follow_since(ctx: &Ctx) -> i32 {
    follow_merges(ctx, &Here::find())
}

/// What a follow rewrites on this host: agent-queue for the items, none without its build (the phone), and the plan
/// store.
struct Here {
    aq: Option<PathBuf>,
    plans: PathBuf,
}

impl Here {
    fn find() -> Here {
        // Under systemd the login PATH is absent, as for notify.
        let home = format!("{}/.local/bin/agent-queue", fleet_base::var("HOME"));
        let aq = crate::which("agent-queue").unwrap_or_else(|| home.into());
        Here {
            aq: agent_core::paths::executable(&aq).then_some(aq),
            plans: crate::planlinks::store().into(),
        }
    }
}

/// A row a merge's board driver gave a new id: its project, both ids, each side's words, the epics an `epic(` row's
/// `#plan/<slug>` tags name (space-separated), each side's brief (a phase row's `Phase N of the plan <path>: ...`
/// detail line); `-` for a field it lacks; and whether the other host's row came in open.
#[derive(Debug, PartialEq)]
struct Moved {
    proj: String,
    old: String,
    new: String,
    ours: String,
    theirs: String,
    epics: String,
    mine: String,
    other: String,
    open: bool,
}

/// The patterns a sheet is read with, as the bash awk wrote them.
struct Sheet {
    boxed: Ere,
    id: Ere,
    any_id: Ere,
    taken: Ere,
    phase: Ere,
    epic: Ere,
    note: Ere,
    tag: Ere,
    plan: Ere,
}

impl Sheet {
    fn new() -> Sheet {
        Sheet {
            boxed: Ere::new("^[ \t]*- \\[.\\] "),
            id: Ere::new("<!-- id:[a-z][a-z0-9]*-[0-9]+"),
            any_id: Ere::new("[a-z][a-z0-9]*-[0-9]+"),
            taken: Ere::new("^[ \t]+(- )?taken by a plan phase, which runs on this row"),
            phase: Ere::new("Phases? [0-9]+( and [0-9]+)* of the plan "),
            epic: Ere::new("^[ \t]*- \\[.\\] epic\\("),
            note: Ere::new("<!--.*"),
            tag: Ere::new("#[^ ]+"),
            plan: Ere::new("#plan/[a-z0-9][a-z0-9._-]*"),
        }
    }

    fn row_id<'a>(&self, l: &'a str) -> Option<&'a str> {
        let (a, b) = self.id.captures(l)?[0]?;
        Some(&l[a + 8..b])
    }

    /// A row's text less its box, comment and tags.
    fn words(&self, l: &str) -> String {
        let l = self
            .note
            .replace(&self.boxed.replace(l, "", false), "", false);
        field(&self.tag.replace(&l, "", true))
    }

    fn plans(&self, l: &str) -> String {
        if !self.epic.is_match(l) {
            return field("");
        }
        let slugs = self.plan.each(&self.note.replace(l, "", false));
        field(&slugs.iter().map(|s| &s[6..]).collect::<Vec<_>>().join(" "))
    }

    /// One line's part in a file's briefs: a row line makes it the current row (a box with no id under a row is a
    /// step of it), and the first phase line under the current row is its brief, unless a plan phase took the row.
    fn brief_line<'a>(&self, l: &'a str, cur: &mut &'a str, brief: &mut HashMap<&'a str, &'a str>) {
        if self.boxed.is_match(l) {
            match self.row_id(l) {
                Some(id) => *cur = id,
                None if l.starts_with('-') => *cur = "",
                None => {}
            }
        }
        if !cur.is_empty() && self.taken.is_match(l) {
            brief.remove(*cur);
        }
        if !cur.is_empty() && l.starts_with([' ', '\t']) && !brief.contains_key(*cur) {
            if let Some(Some((a, _))) = self.phase.captures(l).map(|g| g[0]) {
                brief.insert(*cur, &l[a..]);
            }
        }
    }

    /// The rows of one project file renumbered: a row of the first parent (`one`) that stands in the merge (`three`)
    /// under an id neither parent has, where the second parent took the old id too, in any file of the project
    /// (`two`, git grep's `--heading` output, each file after a `<head>` line). Ids anywhere on the line are masked
    /// when lines are compared, since the driver moves `#after/` refs too.
    fn renumbered(&self, proj: &str, head: &str, texts: [&str; 3]) -> Vec<Moved> {
        let (mut one, mut two) = (HashMap::new(), HashMap::new());
        let (mut n, mut at) = (HashMap::<String, usize>::new(), HashMap::new());
        let mut brief: [HashMap<&str, &str>; 3] = Default::default();
        let mut out = Vec::new();
        for (fi, text) in texts.into_iter().enumerate() {
            // A row, then the detail lines under it: cur is the row they belong to.
            let mut cur = "";
            for l in text.split('\n') {
                if l.starts_with(head) {
                    cur = "";
                    continue;
                }
                self.brief_line(l, &mut cur, &mut brief[fi]);
                let Some(id) = self.row_id(l) else { continue };
                let k = self.any_id.replace(l, "#", true);
                match fi {
                    0 => {
                        one.insert(id, l);
                        *n.entry(k.clone()).or_default() += 1;
                        at.insert(k, id);
                    }
                    1 => {
                        two.insert(id, l);
                    }
                    _ if one.contains_key(id) || two.contains_key(id) || n.get(&k) != Some(&1) => {}
                    _ => {
                        let x = at[&k];
                        let Some(theirs) = two.get(x) else { continue };
                        let side = |i: usize| field(brief[i].get(x).copied().unwrap_or(""));
                        out.push(Moved {
                            proj: proj.into(),
                            old: x.into(),
                            new: id.into(),
                            ours: self.words(one[x]),
                            theirs: self.words(theirs),
                            epics: self.plans(one[x]),
                            mine: side(0),
                            other: side(1),
                            open: theirs.trim_start().starts_with("- [ ]"),
                        });
                    }
                }
            }
        }
        out
    }
}

/// A field as `read` keeps it: a tab is a blank there, so it is a space, and a blank field is `-`.
fn field(s: &str) -> String {
    let s = s.replace('\t', " ");
    if s.trim_matches(' ').is_empty() {
        "-".into()
    } else {
        s
    }
}

/// Each row the merge `m` renumbered (cmd_merge_board step 1), in every tree whose sheets renumber: the personal
/// one, a profile's, a job's.
fn renumbered_rows(ctx: &Ctx, m: &str) -> Vec<Moved> {
    let (p1, p2) = (format!("{m}^1"), format!("{m}^2"));
    if ctx
        .run(&["rev-parse", "-q", "--verify", &p2], None)
        .is_none()
    {
        return Vec::new();
    }
    let (sheet, head) = (Sheet::new(), format!("{p2}:"));
    let file = Ere::new("^(lab|lab/[^/]+|employment/jobs/[^/]+)/projects/[^/]+/[^/]+/README\\.md$");
    let changed = ctx.text(
        &args(
            "diff --no-renames --name-only",
            &[&p1, m, "--", "lab", "employment"],
        ),
        None,
    );
    let grep = "<!-- id:|^- \\[.\\] |^[[:space:]]+(- )?taken by a plan phase, which runs on this row|^[[:space:]].*Phases? [0-9]+( and [0-9]+)* of the plan ";
    let mut out = Vec::new();
    for f in changed
        .unwrap_or_default()
        .split('\n')
        .filter(|f| file.is_match(f))
    {
        let dir = &f[..f.len() - "/README.md".len()];
        let show = |rev: &str| {
            ctx.text(&["show", &format!("{rev}:{f}")], None)
                .unwrap_or_default()
        };
        let two = ctx.text(&args("grep --heading -E -e", &[grep, &p2, "--", dir]), None);
        let texts = [show(&p1), two.unwrap_or_default(), show(m)];
        let proj = dir.rsplit('/').next().unwrap_or(dir);
        out.extend(sheet.renumbered(proj, &head, texts.each_ref().map(String::as_str)));
    }
    out
}

/// Each queue item on a row a merge renumbered, active or done since the two sides parted (a landing adds and closes
/// its row seconds before the merge, ar-13375), follows it to the new id (agent-queue rehome --to) when its
/// words share more with this side's row than with the other host's: both hosts' items can name the old id, and
/// only this side's row moved. The plans that name the row follow too (follow_plans). 1 when the queue could not
/// be read or a rehome or plan rewrite failed, so follow_merges reads those merges again.
fn follow_renumbered(ctx: &Ctx, here: &Here, merges: &[&str]) -> i32 {
    if here.aq.is_none() {
        let none = "renumber: no agent-queue here, so no queue item followed a renumbered row";
        ctx.log(true, none);
    }
    let mut rc = 0;
    for m in merges {
        let short = ctx
            .text(&["rev-parse", "--short", m], None)
            .unwrap_or_default();
        for r in renumbered_rows(ctx, m) {
            let (p, x, y) = (&r.proj, &r.old, &r.new);
            rc |= follow_plans(ctx, &here.plans, &r, &short);
            let Some(aq) = &here.aq else { continue };
            let hint =
                format!("agent-queue rehome {x} --from {p} --board {p} --to {y} --slug <slug>");
            let items = match candidates(ctx, aq, m) {
                Ok(items) => items,
                Err(why) => {
                    ctx.log(
                        true,
                        &format!("renumber: {p}:{x} is now {y}, and {why}; its item needs {hint}"),
                    );
                    rc = 1;
                    continue;
                }
            };
            let found = followers(&items, &r);
            if found.is_empty() {
                ctx.log(true, &format!("renumber: {p}:{x} is now {y}, and no item followed it; an item that works it needs {hint}"));
            }
            for item in found {
                rc |= rehome_item(ctx, aq, &r, item, &hint, &short);
            }
            waits_on(ctx, &r, &items);
        }
    }
    rc
}

/// Points one item at its row's new id with agent-queue rehome. 1 when that failed, and the log then names the
/// command to run.
fn rehome_item(ctx: &Ctx, aq: &Path, r: &Moved, item: &Value, hint: &str, short: &str) -> i32 {
    let (p, x, y) = (&r.proj, &r.old, &r.new);
    let slug = &text_at(item, "slug");
    let more = rehome_flags(r, item);
    let mut words = vec![
        "rehome", x, "--from", p, "--board", p, "--to", y, "--slug", slug,
    ];
    words.extend(more.iter().map(String::as_str));
    let run = [&[hint.replace("<slug>", slug)], &more[..]]
        .concat()
        .join(" ");
    let said = fleet_base::output(Command::new(aq).args(words).stdin(Stdio::null()))
        .map(|o| [o.stdout, o.stderr].concat())
        .unwrap_or_default();
    let moved = String::from_utf8_lossy(&said).contains(&format!("{slug}: row {p}:{y}"));
    let line = if moved {
        format!("renumber: {slug} follows its row {p}:{x} to {y} (merge {short})")
    } else {
        format!("renumber: {slug} works {p}:{x}, now {y}, and rehome failed; run {run}")
    };
    ctx.log(true, &line);
    // The item moved, so no retry reaches the row it left: what rehome warned of that row is said here.
    for warn in String::from_utf8_lossy(&said).lines() {
        if moved && warn.starts_with("agent-queue: ") {
            ctx.log(true, &format!("renumber: {warn}"));
        }
    }
    i32::from(!moved)
}

/// What an item's rehome takes beside its ids: a done one is named by its file. An active one whose old id came in
/// as an open row takes back the mark it may have put there since (ar-13156); a row that came in started is the
/// other host's, whose item may not be synced yet.
fn rehome_flags(r: &Moved, item: &Value) -> Vec<String> {
    let flag = |k: &str, v: String| vec![k.to_string(), v];
    match (done(item), r.open) {
        (true, _) => flag("--file", text_at(item, "file")),
        (false, true) => flag("--left", "open".into()),
        (false, false) => Vec::new(),
    }
}

/// The items that can be on a row merge `m` renumbered, or why they could not be read.
fn candidates(ctx: &Ctx, aq: &Path, m: &str) -> Result<Vec<Value>, String> {
    let day = parted(ctx, m).ok_or(format!("git could not say when the sides of {m} parted"))?;
    items_since(aq, &day).ok_or("the queue could not be read".into())
}

/// The day the merge's two sides parted: both rows on the id were minted after it, so no item done before it is on
/// either.
fn parted(ctx: &Ctx, m: &str) -> Option<String> {
    let base = ctx.text(&["merge-base", &format!("{m}^1"), &format!("{m}^2")], None)?;
    let day = ctx.text(
        &[
            "show",
            "-s",
            "--date=format-local:%Y-%m-%d",
            "--format=%cd",
            base.trim(),
        ],
        None,
    )?;
    Some(day.trim().to_string())
}

/// Whether the item is a finished one.
fn done(i: &Value) -> bool {
    text_at(i, "state") == "done"
}

/// The active items and those done since `day`, as `agent-queue list --json` streams them; none when it fails or
/// prints a value that is not an item.
fn items_since(aq: &Path, day: &str) -> Option<Vec<Value>> {
    let mut c = Command::new(aq);
    c.args(["list", "--json", "--state", "active,done", "--since", day])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let o = fleet_base::output(&mut c)
        .ok()
        .filter(|o| o.status.success())?;
    let text = String::from_utf8_lossy(&o.stdout);
    let items: Result<Vec<_>, _> = fleet_base::json::stream(&text)
        .map(|v| v.map(|v| v.0))
        .collect();
    items
        .ok()
        .filter(|v| v.iter().all(|i| matches!(i, Value::Obj(_))))
}

/// The lowercased words of three or more letters and digits, sorted and unique.
pub(crate) fn words_of(s: &str) -> Vec<String> {
    let mut w = Ere::new("[a-z0-9]{3,}").each(&s.to_ascii_lowercase());
    w.sort();
    w.dedup();
    w
}

/// The items on the row's old id whose title and first task line share more words with this side's row
/// than with the other host's.
fn followers<'a>(items: &'a [Value], r: &Moved) -> Vec<&'a Value> {
    let row = format!("{}:{}", r.proj, r.old).to_ascii_lowercase();
    let (o, t) = (words_of(&r.ours), words_of(&r.theirs));
    let shared = |i: &[String], w: &[String]| i.iter().filter(|x| w.contains(x)).count();
    items
        .iter()
        .filter(|i| {
            let on = match text_at(i, "row") {
                r if r.is_empty() && !matches!(i.get("row"), Some(Value::Str(_))) => {
                    text_at(i, "from")
                }
                r => r,
            };
            let on = on.strip_prefix("board:").unwrap_or(&on);
            // jq splits an empty task into no lines, so its first line interpolates as "null".
            let task = text_at(i, "task");
            let first = if task.is_empty() {
                "null"
            } else {
                task.split('\n').next().unwrap_or("")
            };
            let w = words_of(&format!("{} {first}", text_at(i, "title")));
            on.to_ascii_lowercase() == row && shared(&w, &o) > shared(&w, &t)
        })
        .filter(|i| !text_at(i, "slug").is_empty())
        .collect()
}

/// Names each active item whose after: holds the old id when no item's slug is that id (agent-queue set after=,
/// ar-10810). Nothing on the item says which host's row it meant, and both rows exist, so the choice is said,
/// never guessed.
fn waits_on(ctx: &Ctx, r: &Moved, items: &[Value]) {
    let slug = |i: &Value| text_at(i, "slug");
    let live = || items.iter().filter(|i| !done(i));
    if live().any(|i| slug(i) == r.old) {
        return;
    }
    let after = |i: &&Value| text_at(i, "after").split(' ').any(|w| w == r.old);
    let w: Vec<String> = live().filter(after).map(slug).collect();
    if !w.is_empty() {
        let (p, x, y, w) = (&r.proj, &r.old, &r.new, w.join(" "));
        ctx.log(true, &format!("renumber: {p}:{x} is now {y}, and {w} waits after {x}; if it meant this side's row, run agent-queue set <slug> after={y}"));
    }
}

/// The plans that name the renumbered row, by the `epic:` line of its epics or a phase line's row mark, name its new
/// id (queue planfollow), so none points at the other host's row on the old id (ar-10171). A line that could be
/// either row's is said, never guessed. 1 when a rewrite failed, so the merge is read again; a host with no plan
/// store says so for a row a plan is known to name.
fn follow_plans(ctx: &Ctx, store: &Path, r: &Moved, short: &str) -> i32 {
    let (p, x, y) = (&r.proj, &r.old, &r.new);
    let (rc, said) = if !store.is_dir() {
        (2, Vec::new())
    } else {
        let files = store_plans(store, x, y, &r.epics).unwrap_or_default();
        let (ours, theirs) = (
            format!("{}\n{}", r.ours, r.mine),
            format!("{}\n{}", r.theirs, r.other),
        );
        let rows = Rows {
            epics: &r.epics,
            ours: &ours,
            theirs: &theirs,
        };
        if files.is_empty() {
            (0, Vec::new())
        } else {
            follow(x, y, &rows, &files)
        }
    };
    for l in &said {
        let (s, f) = l.split_once('\t').unwrap_or((l, ""));
        let msg = match s {
            "follows" => {
                let name = Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let name = name.strip_suffix(".md").filter(|n| !n.is_empty()).unwrap_or(&name);
                format!("plan {name} follows its row {p}:{x} to {y} (merge {short})")
            }
            "unsure" => format!("{p}:{x} is now {y}, and a phase line of {f} names {x} and could be either row's; if it means this side's row, write {y} there"),
            "unread" => format!("{p}:{x} is now {y}, and the plan {f}, so write {y} by hand where it means this side's row"),
            _ => s.to_string(),
        };
        ctx.log(true, &format!("renumber: {msg}"));
    }
    let known = r.epics != "-" || r.mine != "-";
    match rc {
        0 if said.is_empty() && known => ctx.log(true, &format!("renumber: {p}:{x} is now {y}, and no plan line that means this row still names {x}; if one does, it needs {y}")),
        2 if known => ctx.log(true, &format!("renumber: {p}:{x} is now {y}, and this host has no plan store or agent-queue build to rewrite its plan with; it needs {y} where it names {x}")),
        0 | 2 => {}
        _ => {
            ctx.log(true, &format!("renumber: {p}:{x} is now {y}, and a plan that names it could not be rewritten; the next sync tries again"));
            return 1;
        }
    }
    0
}

/// follow_renumbered over each merge on HEAD's first-parent line since the last sync read (`renumber-seen`), so a
/// merge made by hand in the store is followed too; the notes store alone. A first run, or a seen commit HEAD no
/// longer holds, only records HEAD; a follow that failed records nothing, so the next sync tries again.
fn follow_merges(ctx: &Ctx, here: &Here) -> i32 {
    if ctx.name != "notes" {
        return 0;
    }
    let seen_file = ctx.sync_dir.join("renumber-seen");
    let seen = super::read(&seen_file).trim_end_matches('\n').to_string();
    let held = || {
        ctx.run(&["merge-base", "--is-ancestor", &seen, "HEAD"], None)
            .is_some()
    };
    if !seen.is_empty() && held() {
        let range = format!("{seen}..HEAD");
        let ms = ctx.text(
            &args("rev-list --merges --first-parent --reverse", &[&range]),
            None,
        );
        let ms = ms.unwrap_or_default();
        let ms: Vec<&str> = ms.split('\n').filter(|m| !m.is_empty()).collect();
        if !ms.is_empty() && follow_renumbered(ctx, here, &ms) != 0 {
            return 0;
        }
    }
    let head = ctx
        .text(&["rev-parse", "HEAD"], None)
        .map(|h| h + "\n")
        .unwrap_or_default();
    agent_core::files::report_write(
        &seen_file,
        std::fs::create_dir_all(&ctx.sync_dir).and_then(|()| std::fs::write(&seen_file, head)),
    );
    0
}

#[cfg(test)]
mod tests {
    use super::super::feed::tests::{commit, git};
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const SHEET: &str = "lab/projects/area/proj/README.md";

    fn ctx(s: &Scratch) -> Ctx {
        Ctx {
            store: s.0.join("store"),
            sync_dir: s.0.join("sync"),
            host: "h".into(),
            name: "notes".into(),
        }
    }

    fn sheet(rows: &str) -> String {
        format!("# proj\n\n## Tasks\n\n{rows}")
    }

    /// A merge whose second parent took ab-1 for its own row, so this side's ab-1 stands as ab-2 in the merge.
    fn renumber_merge(s: &Scratch) -> String {
        let st = s.0.join("store");
        git(&s.0, &["init", "-q", "-b", "main", "store"]);
        write(&st.join(SHEET), &sheet(""));
        commit(&st, "base");
        git(&st, &["checkout", "-qb", "other"]);
        write(
            &st.join(SHEET),
            &sheet("- [ ] other host row <!-- id:ab-1 -->\n"),
        );
        commit(&st, "theirs");
        git(&st, &["checkout", "-q", "main"]);
        let mine = "- [ ] epic(fix the sync) #plan/sync-fix <!-- id:ab-1 -->\n  Phase 2 of the plan x.md: go\n";
        write(&st.join(SHEET), &sheet(mine));
        commit(&st, "ours");
        // The merge conflicts; the merged sheet is written below.
        let _ = fleet_base::output(&mut agent_core::git_fixture::command(
            &st,
            &["merge", "-q", "--no-commit", "other"],
        ));
        let both = "- [ ] epic(fix the sync) #plan/sync-fix <!-- id:ab-2 -->\n  Phase 2 of the plan x.md: go\n- [ ] other host row <!-- id:ab-1 -->\n";
        write(&st.join(SHEET), &sheet(both));
        commit(&st, "merge")
    }

    #[test]
    fn a_merge_that_moved_this_sides_row_names_both_ids() {
        let s = Scratch::new("renumber-rows");
        let m = renumber_merge(&s);
        let rows = renumbered_rows(&ctx(&s), &m);
        let want = Moved {
            proj: "proj".into(),
            old: "ab-1".into(),
            new: "ab-2".into(),
            ours: "epic(fix the sync)  ".into(),
            theirs: "other host row ".into(),
            epics: "sync-fix".into(),
            mine: "Phase 2 of the plan x.md: go".into(),
            other: "-".into(),
            open: true,
        };
        assert_eq!(rows, vec![want]);
        assert!(renumbered_rows(&ctx(&s), &format!("{m}^1")).is_empty());
    }

    #[test]
    fn an_item_after_the_old_id_is_named_unless_one_is_that_id() {
        let s = Scratch::new("renumber-waits");
        let c = ctx(&s);
        let r = Moved {
            proj: "p".into(),
            old: "ab-1".into(),
            new: "ab-2".into(),
            ours: "-".into(),
            theirs: "-".into(),
            epics: "-".into(),
            mine: "-".into(),
            other: "-".into(),
            open: false,
        };
        let items = fleet_base::json::values(
            r#"{"slug":"a","after":"zz ab-1"} {"slug":"b","after":"ab-10"} {"slug":"c","after":"ab-1"}"#,
        );
        waits_on(&c, &r, &items);
        let log = super::super::read(&c.sync_dir.join("sync.log"));
        assert!(
            log.contains("p:ab-1 is now ab-2, and a c waits after ab-1;"),
            "{log}"
        );
        let own = fleet_base::json::values(r#"{"slug":"ab-1"} {"slug":"c","after":"ab-1"}"#);
        std::fs::remove_file(c.sync_dir.join("sync.log")).unwrap();
        waits_on(&c, &r, &own);
        assert!(!c.sync_dir.join("sync.log").exists());
    }

    #[test]
    fn an_active_item_takes_its_mark_back_only_off_a_row_that_came_in_open() {
        let moved = |open: bool| Moved {
            proj: "p".into(),
            old: "ab-1".into(),
            new: "ab-2".into(),
            ours: "-".into(),
            theirs: "-".into(),
            epics: "-".into(),
            mine: "-".into(),
            other: "-".into(),
            open,
        };
        let items = fleet_base::json::values(
            r#"{"slug":"a","state":"running"} {"slug":"b","state":"done","file":"/q/b.md"}"#,
        );
        assert_eq!(rehome_flags(&moved(true), &items[0]), ["--left", "open"]);
        // NEGATIVE CONTROL: the other host started its row, and a done item marks none.
        assert!(rehome_flags(&moved(false), &items[0]).is_empty());
        assert_eq!(rehome_flags(&moved(true), &items[1]), ["--file", "/q/b.md"]);
    }

    #[test]
    fn an_item_follows_the_row_its_words_share_more_with() {
        let r = Moved {
            proj: "P".into(),
            old: "ab-1".into(),
            new: "ab-2".into(),
            ours: "fix the sync".into(),
            theirs: "other host row".into(),
            epics: "-".into(),
            mine: "-".into(),
            other: "-".into(),
            open: false,
        };
        let items = fleet_base::json::values(
            r#"{"slug":"a","row":"p:AB-1","title":"fix sync"} {"slug":"b","from":"board:p:ab-1","title":"host row"} {"slug":"c","row":"p:ab-3","title":"fix sync"}"#,
        );
        let got: Vec<_> = followers(&items, &r)
            .into_iter()
            .map(|i| text_at(i, "slug"))
            .collect();
        assert_eq!(got, ["a"]);
    }

    #[test]
    fn a_host_with_no_queue_or_plan_store_says_so_and_still_records_head() {
        let s = Scratch::new("renumber-phone");
        let m = renumber_merge(&s);
        let c = ctx(&s);
        write(
            &c.sync_dir.join("renumber-seen"),
            &format!("{}\n", git(&c.store, &["rev-parse", &format!("{m}^1")])),
        );
        let here = Here {
            aq: None,
            plans: s.0.join("no-plans"),
        };
        assert_eq!(follow_merges(&c, &here), 0);
        let log = super::super::read(&c.sync_dir.join("sync.log"));
        assert_eq!(log.matches("no agent-queue here").count(), 1, "{log}");
        assert!(
            log.contains("proj:ab-1 is now ab-2, and this host has no plan store"),
            "{log}"
        );
        assert_eq!(
            super::super::read(&c.sync_dir.join("renumber-seen")),
            format!("{m}\n")
        );
    }

    #[test]
    fn a_plan_store_plan_follows_and_the_rest_are_said() {
        let s = Scratch::new("renumber-plans");
        let m = renumber_merge(&s);
        let c = ctx(&s);
        let plans = s.0.join("plans");
        write(
            &plans.join("p/sync-fix.md"),
            "# Sync fix\n\nepic: ab-1\n\n## Phases\n\n- [ ] one\n",
        );
        write(&plans.join("p/other.md"), "# Other\n");
        assert_eq!(
            store_plans(&plans, "ab-1", "ab-2", "sync-fix").unwrap(),
            vec![plans.join("p/sync-fix.md").display().to_string()]
        );
        let here = Here { aq: None, plans };
        assert_eq!(follow_renumbered(&c, &here, &[&m]), 0);
        let log = super::super::read(&c.sync_dir.join("sync.log"));
        assert!(
            log.contains("renumber: plan sync-fix follows its row proj:ab-1 to ab-2"),
            "{log}"
        );
    }
}
