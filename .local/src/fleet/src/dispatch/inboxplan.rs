//! The Inbox lines that need shaping before any board takes them (plan P280): each size L or `#plan`
//! line of a project's `## Inbox` gets a one-phase plan and its queue item in the pass that sees it,
//! whatever the board's intake (QUEUE.md "Inbox"). The item's session plans the line in S or M phases,
//! queues that plan and takes the line off the Inbox. Whoever files the line first (inbox-plan, once
//! intake runs, or this item's session) takes it off; the other finds it gone and files nothing.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! inbox-plan-items --shape RE --off PROJECTS   queue the lines `RE` (SHAPE_TAG_ERE) or `#plan` names, but for those of the space-separated off projects (reconcile.sh inbox_plan_items)

use super::closers::{self, BoardRow};
use super::key_text;
use super::op::Ops;
use super::sys::{self, TOOL};
use crate::ask::sys::{run, Opt};
use crate::call::{need, say};
use crate::ere::Ere;
use crate::json::{self, Value};
use crate::queue::admit::EX_HELD;
use std::path::Path;

pub(crate) const OPS: &Ops = &[("inbox-plan-items", &["--shape", "--off"], 0, |c| {
    let shape = Ere::icase(need(c, "--shape")?);
    if let Err(why) = plan_items(&shape, c.flag("--off").unwrap_or_default()) {
        say(TOOL, &format!("inbox plan: {why}"));
    }
    Ok(0)
})];

/// One Inbox line of a project, as `ptask <project> inbox --json` prints it.
struct Line {
    profile: String,
    project: String,
    text: String,
    details: Vec<String>,
}

impl Line {
    fn tagged(&self, is: impl Fn(&str) -> bool) -> bool {
        self.text.split_whitespace().any(is)
    }

    fn planned(&self) -> bool {
        self.tagged(|w| w.eq_ignore_ascii_case("#plan"))
    }

    /// Whether the line is dispatch's to shape. One the person typed `#plan` on with no `#go` is theirs
    /// to review: inbox-plan holds it in a plan-mode session.
    fn ours(&self, shape: &Ere) -> bool {
        let filed = self.tagged(|w| w.strip_prefix("#from/").is_some_and(|x| !x.is_empty()));
        let go = self.tagged(|w| w.eq_ignore_ascii_case("#go"));
        shape.is_match(&self.text) && (!self.planned() || filed || go)
    }

    /// The item's slug, a hash of the project and the line's words without its tags: a tag that triage or
    /// a person adds keeps it, so a line with an item, open or closed, never gets a second.
    fn slug(&self) -> String {
        let tag = |w: &&str| w.starts_with('#') && w.len() > 1;
        let words: Vec<&str> = self.text.split_whitespace().filter(|w| !tag(w)).collect();
        let key = crate::sha1::hex(format!("{}\t{}", self.project, words.join(" ")).as_bytes());
        format!("inbox-shape-{}", &key[..10])
    }

    /// The one-phase plan the item runs. Its phase is typed `check(inbox-shape)`, whose exit in kinds.json
    /// is a report, so its close reads unrated and not no-pr (ar-8837); the area is its own, so it names
    /// no file a row of a real inbox area could share.
    fn plan(&self) -> String {
        let p = &self.project;
        let why = if self.planned() { "#plan" } else { "size L" };
        let details = match self.details.is_empty() {
            true => String::new(),
            false => format!("Details:\n- {}\n\n", self.details.join("\n- ")),
        };
        let profile = match self.profile.as_str() {
            "" => String::new(),
            pf => format!(" --profile {pf}"),
        };
        format!(
            r##"# Shape the {p} Inbox line: {head}

fleet-dispatch filed this (inbox_plan_items, plan mighty-dawn P17): the line below waits in the {p} `## Inbox` as {why}, so the board door refuses it as one row (QUEUE.md "Board contract", shaping). The intake hold does not stop this item.

Line: {text}

{details}What the phase does: read the line, its epic (`#of/`) and the code it names, then write a plan for the work beside this one (<slug>.md in this plan's directory) that meets ~/.local/src/docs/planning.md, every phase #size/s or #size/m (plan-standard.sh refuses an L phase), with an `epic:` line naming the epic when the line has one, and queue it: `agent-queue add --plan <that plan> --project {p}`. Then take the line off the Inbox, its plan the record: `notes{profile} ptask {p} inbox drop --why "planned: <that plan path>" -- "<words of the line>"`. A line already gone from the Inbox (inbox-plan or a person filed it first) needs nothing: say so in Results and close. A line that is not agent work, or that its words cannot plan, stays in the Inbox: say why in this plan's Results. The phase is board work with no PR: tick it with the new plan's path, and close this item with `agent-queue move "$AGENT_QUEUE_ITEM" done --status ok`.

## Phases

- [ ] P1 check(inbox-shape): shape the {p} Inbox line into a plan of S or M phases and queue it #size/s
"##,
            head = json::head(&self.text, 80),
            text = self.text,
        )
    }
}

/// Queue each line, and say how many. A project switched `inbox off` (no sweep reads its Inbox) or off
/// dispatch is left; a switch read that fails reads no Inbox, never every one.
fn plan_items(shape: &Ere, off: &str) -> Result<(), String> {
    let switches = crate::switches::lines()
        .map_err(|_| "the project switches could not be read, so no Inbox is read".to_string())?;
    let feed = run(&["notes", "board", "--json"], &Opt::quiet());
    let board = json::parse(&feed.out)
        .filter(|_| feed.ok())
        .ok_or("notes board --json failed")?;
    let mut queued = 0;
    for page in open_inboxes(&board, &switches, off) {
        let inbox = closers::notes(&page, &["inbox", "--json"], &Opt::quiet());
        let lines = json::parse(&inbox.out).unwrap_or(Value::Null);
        for line in lines.items().iter().map(|l| line_of(&page, l)) {
            if line.ours(shape) && file(&line)? {
                queued += 1;
            }
        }
    }
    if queued > 0 {
        say(
            TOOL,
            &format!("queued a shaping item for {queued} size L or #plan Inbox line(s)"),
        );
    }
    Ok(())
}

/// The projects whose Inbox has a line and is read, each as its human sheet.
fn open_inboxes(board: &Value, switches: &str, off: &str) -> Vec<BoardRow> {
    let closed = |p: &str| {
        switches.lines().any(|l| l == format!("{p}\tinbox\toff"))
            || off.split_whitespace().any(|o| o == p)
    };
    let pages = board.at("projects").items().iter();
    pages
        .filter(|p| p.at("inbox").as_f64().unwrap_or(0.0) > 0.0)
        .map(|p| BoardRow {
            profile: key_text(p, "profile"),
            project: key_text(p, "project"),
            lane: "human".into(),
            key: String::new(),
        })
        .filter(|page| !closed(&page.project))
        .collect()
}

fn line_of(page: &BoardRow, line: &Value) -> Line {
    Line {
        profile: page.profile.clone(),
        project: page.project.clone(),
        text: key_text(line, "text"),
        details: line.at("details").items().iter().map(Value::text).collect(),
    }
}

/// Write the line's plan and queue it, true once it is. An add the queue refuses is logged, its plan
/// removed so no other filer reads it, and tried again next pass; Err stops the pass.
fn file(line: &Line) -> Result<bool, String> {
    let (slug, p) = (line.slug(), &line.project);
    if sys::show(&format!("{slug}-p1")).is_some() {
        return Ok(false);
    }
    let store = agent_core::store_write_dir!("plans")
        .map_err(|_| "the plans store did not resolve".to_string())?;
    let plan = store.join(p).join(format!("{slug}.md"));
    if let Err(e) = write(&plan, &line.plan()) {
        say(
            TOOL,
            &format!("inbox plan: could not write {}: {e}", plan.display()),
        );
        return Ok(false);
    }
    let path = plan.to_string_lossy();
    let add = ["add", "--plan", &path, "--project", p, "--slug", &slug];
    let mut words = add.to_vec();
    words.extend(["--from", "auto:inbox-shape"]);
    let ran = sys::queue(&words).env("AGENT_QUEUE_START", "0").run_both();
    let head = json::head(&line.text, 120);
    if took(ran.rc, &ran.out) {
        sys::logline(&format!(
            "inbox plan: queued {slug}-p1 for the {p} Inbox line: {head}"
        ));
        return Ok(true);
    }
    let _ = std::fs::remove_file(&plan);
    let last = ran.out.trim_end_matches('\n').rsplit('\n').next();
    sys::logline(&format!(
        "inbox plan: {p} Inbox line not queued ({}): {head}",
        last.unwrap_or("")
    ));
    Ok(false)
}

/// Whether the add filed the item: a hold on its start still files it.
fn took(rc: i32, out: &str) -> bool {
    rc == 0 || rc == EX_HELD && out.lines().any(|l| l.starts_with("held "))
}

fn write(plan: &Path, text: &str) -> std::io::Result<()> {
    plan.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    std::fs::write(plan, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: &str = "(^|[[:space:]])#(size/x?l|plan)([[:space:]]|$)";

    fn line(text: &str) -> Line {
        Line {
            profile: String::new(),
            project: "game".into(),
            text: text.into(),
            details: vec![],
        }
    }

    #[test]
    fn a_line_is_shaped_unless_the_person_kept_its_plan_to_review() {
        let ours = |t: &str| line(t).ours(&Ere::icase(SHAPE));
        assert!(ours("build it #size/l"));
        assert!(ours("build it #size/XL now"));
        assert!(ours("build it #plan #from/lab"));
        assert!(ours("build it #Plan #GO"));
        assert!(!ours("build it #plan"));
        assert!(!ours("build it #plan #from/"));
        assert!(!ours("build it #size/l #plan"));
        assert!(!ours("build it #size/m"));
        assert!(!ours("a size/l word #planned"));
    }

    #[test]
    fn a_lines_tags_leave_its_slug_as_it_was() {
        let slug = line("build  the thing #size/l").slug();
        assert_eq!(
            slug,
            line("#prio/high build the thing #of/ar-1 #size/l").slug()
        );
        assert_ne!(slug, line("build the other thing #size/l").slug());
        // The key the bash wrote: printf 'game\tbuild the thing' | sha1sum | cut -c1-10.
        assert_eq!(slug, "inbox-shape-b7290f826f");
    }

    #[test]
    fn a_plan_names_its_line_its_profile_and_its_details() {
        let mut l = line("build the thing #size/l");
        let plan = l.plan();
        assert!(plan.starts_with("# Shape the game Inbox line: build the thing #size/l\n\n"));
        assert!(plan.contains("`## Inbox` as size L, so"));
        assert!(plan.contains("\n\nLine: build the thing #size/l\n\nWhat the phase does: "));
        assert!(plan.contains("`notes ptask game inbox drop "));
        assert!(plan.ends_with("\n\n## Phases\n\n- [ ] P1 check(inbox-shape): shape the game Inbox line into a plan of S or M phases and queue it #size/s\n"));
        l.profile = "bnb".into();
        l.details = vec!["one".into(), "two".into()];
        l.text = "x #plan #go".into();
        let plan = l.plan();
        assert!(plan.contains("`## Inbox` as #plan, so"));
        assert!(plan.contains("\n\nDetails:\n- one\n- two\n\nWhat the phase does: "));
        assert!(plan.contains("`notes --profile bnb ptask game inbox drop "));
    }

    #[test]
    fn an_empty_switched_off_or_undispatched_inbox_is_left() {
        let board = json::parse(
            r#"{"projects":[{"project":"game","inbox":2,"profile":"bnb"},{"project":"empty","inbox":0},
            {"project":"none"},{"project":"shut","inbox":1},{"project":"offd","inbox":1}]}"#,
        )
        .unwrap();
        let open = open_inboxes(&board, "shut\tinbox\toff\ngame\tprio\tfocus\n", "x offd");
        let open: Vec<_> = open.iter().map(|p| (&*p.profile, &*p.project)).collect();
        assert_eq!(open, [("bnb", "game")]);
    }

    #[test]
    fn an_add_filed_the_item_when_it_ran_or_was_held_with_the_item_named() {
        assert!(took(0, ""));
        assert!(took(EX_HELD, "queued x\nheld x-p1: the intake is off"));
        assert!(!took(EX_HELD, "agent-queue: refused"));
        assert!(!took(1, "held x-p1"));
    }
}
