//! The Inbox lines that need shaping before any board takes them (plan P280): each size L or `#plan`
//! line of a project's `## Inbox` gets a one-phase plan and its queue item in the pass that sees it,
//! whatever the board's intake (agent-queue/docs/board.md "Inbox"). The item's session plans the line in S or M phases,
//! queues that plan and takes the line off the Inbox. Whoever files the line first (inbox-plan, once
//! intake runs, or this item's session) takes it off; the other finds it gone and files nothing.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! inbox-plan-items --shape RE --off PROJECTS   queue the lines `RE` (SHAPE_TAG_ERE) or `#plan` names, but for those of the space-separated off projects (pass.sh exits_pass)

use super::closers::{self, BoardRow};
use super::key_text;
use super::op::Ops;
use super::sys::{self, TOOL};
use crate::ask::sys::Opt;
use crate::queue::admit::EX_HELD;
use crate::switches::{self, off_of};
use fleet_base::call::{need, say};
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

pub(crate) const OPS: &Ops = &[("inbox-plan-items", &["--shape", "--off"], 0, |c| {
    let shape = Ere::icase(need(c, "--shape")?);
    if let Err(why) = plan_items(&shape, c.flag("--off").unwrap_or_default(), plans_store) {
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
        let key =
            fleet_base::sha1::hex(format!("{}\t{}", self.project, words.join(" ")).as_bytes());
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

fleet-dispatch filed this (inbox_plan_items, plan mighty-dawn P17): the line below waits in the {p} `## Inbox` as {why}, so the board door refuses it as one row (agent-queue/docs/board.md "Board contract", shaping). The intake hold does not stop this item.

Line: {text}

{details}What the phase does: read the line, its epic (`#of/`) and the code it names, then write a plan for the work beside this one (<slug>.md in this plan's directory) that meets ~/.local/src/docs/planning.md, every phase #size/s or #size/m (agent-queue plan-standard refuses an L phase), with an `epic:` line naming the epic when the line has one, and queue it: `agent-queue add --plan <that plan> --project {p}`. Then take the line off the Inbox, its plan the record: `notes{profile} ptask {p} inbox drop --why "planned: <that plan path>" -- "<words of the line>"`. A line already gone from the Inbox (inbox-plan or a person filed it first) needs nothing: say so in Results and close. A line that is not agent work, or that its words cannot plan, stays in the Inbox: say why in this plan's Results. The phase is board work with no PR: tick it with the new plan's path, and close this item with `agent-queue move "$AGENT_QUEUE_ITEM" done --status ok`.

## Phases

- [ ] P1 check(inbox-shape): shape the {p} Inbox line into a plan of S or M phases and queue it #size/s
"##,
            head = json::head(&self.text, 80),
            text = self.text,
        )
    }
}

/// Queue each line, and say how many. A project switched `inbox off` (no sweep reads its Inbox) or off
/// dispatch is left; a switch read that fails reads no Inbox, never every one. STORE is asked once a line needs it.
fn plan_items(shape: &Ere, off: &str, store: Store) -> Result<(), String> {
    let switches = switches::lines()
        .map_err(|_| "the project switches could not be read, so no Inbox is read".to_string())?;
    let board = sys::board(&[]).ok_or("notes board --json failed")?;
    let mut queued = 0;
    let shut = format!("{off} {}", off_of(&switches, "inbox"));
    for page in open_inboxes(&board, &shut) {
        let inbox = closers::notes(&page, &["inbox", "--json"], &Opt::quiet());
        let lines = json::parse(&inbox.out).unwrap_or(Value::Null);
        for line in lines.items().iter().map(|l| line_of(&page, l)) {
            if line.ours(shape) && file(&line, store)? {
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

/// The projects whose Inbox has a line, but for the `shut` ones, each as its human sheet.
fn open_inboxes(board: &Value, shut: &str) -> Vec<BoardRow> {
    let pages = board.at("projects").items().iter();
    pages
        .filter(|p| p.at("inbox").as_f64().unwrap_or(0.0) > 0.0)
        .map(|p| BoardRow {
            profile: key_text(p, "profile"),
            project: key_text(p, "project"),
            lane: "human".into(),
            key: String::new(),
        })
        .filter(|page| !shut.split_whitespace().any(|p| p == page.project))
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

/// Where the plans go, or why that did not resolve.
type Store = fn() -> Result<PathBuf, String>;

fn plans_store() -> Result<PathBuf, String> {
    agent_core::store_write_dir!("plans").map_err(|_| "the plans store did not resolve".to_string())
}

/// Write the line's plan and queue it, true once it is. An add the queue refuses is logged, its plan
/// removed so no other filer reads it, and tried again next pass; Err stops the pass.
fn file(line: &Line, store: Store) -> Result<bool, String> {
    let (slug, p) = (line.slug(), &line.project);
    if sys::show(&format!("{slug}-p1")).is_some() {
        return Ok(false);
    }
    let plan = store()?.join(p).join(format!("{slug}.md"));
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
    use fleet_base::test_util::calls::{self, Script};
    use fleet_base::test_util::Scratch;

    const SHAPE: &str = crate::board_keys::SHAPE_TAG_ERE;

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
        let open = open_inboxes(&board, "x offd shut");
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

    /// A pass over the game Inbox LINES, each its text, and the scratch its plans went to.
    struct Inbox(Scratch, Script);

    impl Inbox {
        fn of(name: &str, lines: &[&str]) -> Inbox {
            let (d, s) = (Scratch::new(name), Script::new());
            s.env("PLANS", &d.0.to_string_lossy());
            let board = r#"{"projects":[{"project":"game","profile":"work","inbox":2}]}"#;
            let lines: Vec<String> = lines
                .iter()
                .map(|t| format!(r#"{{"text":"{t}"}}"#))
                .collect();
            s.ok("notes board --json", board).ok("logger", "");
            s.ok("ptask game inbox --json", &format!("[{}]", lines.join(",")));
            Inbox(d, s)
        }

        fn pass(&self) -> Result<(), String> {
            let store: Store = || {
                calls::var("PLANS")
                    .map(PathBuf::from)
                    .ok_or_else(String::new)
            };
            plan_items(&Ere::icase(SHAPE), "", store)
        }

        fn plan(&self, text: &str) -> PathBuf {
            self.0 .0.join(format!("game/{}.md", line(text).slug()))
        }
    }

    #[test]
    fn a_line_with_no_item_gets_its_plan_and_one_add_and_one_with_an_item_gets_neither() {
        let (new, old) = (
            "rework the save system #size/l",
            "split the loader #size/l #of/gm-9",
        );
        let i = Inbox::of("inbox-add", &[new, old, "tidy a test #size/s"]);
        let (slug, had) = (line(new).slug(), line(old).slug());
        i.1.ok("projects --switches", "");
        i.1.ok(&format!("show {had}-p1 --json"), "{}");
        i.1.on("agent-queue show", 1, "", "no item")
            .ok("agent-queue add", "queued");
        assert_eq!(i.pass(), Ok(()));
        let plan = i.plan(new);
        let add = format!(
            "agent-queue add --plan {} --project game --slug {slug} --from auto:inbox-shape",
            plan.display()
        );
        assert_eq!(
            (i.1.count(&add), i.1.count("agent-queue add")),
            (1, 1),
            "{:?}",
            i.1.log()
        );
        assert_eq!(
            i.1.count("agent-queue show"),
            2,
            "a size S line is not asked of"
        );
        assert_eq!(i.1.count("notes --profile work ptask game inbox --json"), 1);
        let text = std::fs::read_to_string(&plan).unwrap();
        // ar-8832: move to done refuses with no --status, so the plan names one.
        assert!(text.contains(r#"`agent-queue move "$AGENT_QUEUE_ITEM" done --status ok`."#));
        assert!(!i.plan(old).exists());
    }

    #[test]
    fn a_refused_add_leaves_no_plan_stops_no_other_line_and_is_tried_next_pass() {
        let (one, two) = ("one big thing #size/l", "two big thing #size/xl");
        let i = Inbox::of("inbox-refused", &[one, two]);
        i.1.ok("projects --switches", "")
            .on("agent-queue show", 1, "", "");
        i.1.on("agent-queue add", 2, "", "refused")
            .on("agent-queue add", 2, "", "refused");
        i.1.ok("agent-queue add", "queued");
        assert_eq!(i.pass(), Ok(()));
        assert_eq!(i.1.count("agent-queue add"), 2);
        assert!(!i.plan(one).exists() && !i.plan(two).exists());
        assert_eq!(i.pass(), Ok(()));
        assert_eq!(i.1.count("agent-queue add"), 4);
        assert!(i.plan(one).exists() && i.plan(two).exists());
    }

    #[test]
    fn switches_that_do_not_read_or_shut_the_project_read_no_inbox() {
        let i = Inbox::of("inbox-switches", &["big thing #size/l"]);
        i.1.on("projects --switches", 1, "", "");
        i.1.ok("projects --switches", "game\tinbox\toff");
        let why = "the project switches could not be read, so no Inbox is read";
        assert_eq!(i.pass(), Err(why.into()));
        assert_eq!(i.1.count("notes board"), 0);
        assert_eq!(i.pass(), Ok(()));
        assert_eq!(
            (i.1.count("notes board"), i.1.count("ptask game inbox")),
            (1, 0)
        );
    }
}
