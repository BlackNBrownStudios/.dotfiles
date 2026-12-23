//! The steps of an add that need no other bash: the guards the entry runs before it (a work
//! machine queues nothing; a client's project is hidden off that client's machine), the project of
//! the working directory, the priority an add files at, and the item file it writes. The ops that
//! call them are in addops.rs; the add verb that calls every step in order is add.rs.

use project_map::Registry;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// A program's stdout, its trailing newlines cut, and its exit: `hold::run`'s shape.
pub type Runner<'a> = &'a dyn Fn(&str, &[&str]) -> (i32, String);

/// This machine's own notes profile (`notes config --machine-profile`), read once and kept.
/// `PROJECT_MACHINE_PROFILE` stands in for it when set. When notes cannot say, the warning goes on
/// stderr and the answer is `personal`, so the box hides work rather than listing it
/// (project_machine_profile in project-name.sh).
pub struct Machine<'a> {
    env: Option<String>,
    run: Runner<'a>,
    kept: Option<String>,
}

impl<'a> Machine<'a> {
    pub fn new(env: Option<String>, run: Runner<'a>) -> Self {
        Machine {
            env: env.filter(|p| !p.is_empty()),
            run,
            kept: None,
        }
    }

    pub fn profile(&mut self) -> String {
        if let Some(p) = self.kept.as_ref().or(self.env.as_ref()) {
            return p.clone();
        }
        let (_, out) = (self.run)("notes", &["config", "--machine-profile"]);
        let p = if out.is_empty() {
            eprintln!("project-name: `notes config --machine-profile` failed, so work projects are hidden here; rebuild notes (notes-bootstrap --build-only)");
            "personal".to_string()
        } else {
            out
        };
        self.kept = Some(p.clone());
        p
    }
}

/// Whether an add with these arguments files work: anything but a `--running` record or a plan
/// `--dry-run` or `--check`, read from the arguments before any `--`.
pub fn writes_work(args: &[String]) -> bool {
    !args
        .iter()
        .take_while(|a| *a != "--")
        .any(|a| matches!(a.as_str(), "--running" | "--dry-run" | "--check"))
}

/// The `--project` an add names, the last one before any `--`; empty when none does.
fn named_project(args: &[String]) -> String {
    let mut project = String::new();
    let mut it = args.iter().take_while(|a| *a != "--");
    while let Some(a) = it.next() {
        if a == "--project" {
            match it.next() {
                Some(p) => project = p.clone(),
                None => return String::new(),
            }
        }
    }
    project
}

/// client_refuse: a client's work project (its tracker names a `client`) is refused on every
/// machine but that client's. A project that names no client is visible everywhere, and no
/// profile is read for it.
pub fn client_refuse(reg: Option<&Registry>, key: &str, m: &mut Machine) -> Result<(), String> {
    let Some(reg) = reg else { return Ok(()) };
    if !reg.tracker(key).is_some_and(|t| t.contains_key("client")) {
        return Ok(());
    }
    let machine = m.profile();
    if reg.project_visible(key, &machine) {
        return Ok(());
    }
    Err(format!("{key} is a client's work project, hidden on this machine ({machine}): no agent here queues or runs work in it. Work it on that client's machine, or by hand"))
}

/// The key a project name spells, else the name itself (project_lookup's fallback in the guards).
pub fn key_of(reg: Option<&Registry>, name: &str) -> String {
    reg.and_then(|r| r.lookup(name)).unwrap_or(name).to_string()
}

/// The guards the entry runs before an add that files work. A work machine (its notes profile is a
/// `clients` entry's) queues nothing: no dispatcher runs there and home runners never take work.
/// A client's project is refused off its machine (`client_refuse`): a sweep of stale plans
/// re-queued a client repo's plan on the personal box, and its run pushed and admin-merged a PR in
/// the client's repo overnight (ar-6083). `cwd` is the project of the working directory, asked
/// only when the add names none.
pub fn add_guard(
    reg: Option<&Registry>,
    args: &[String],
    m: &mut Machine,
    cwd: impl FnOnce() -> String,
) -> Result<(), String> {
    if !writes_work(args) {
        return Ok(());
    }
    // A map with no client names no work machine: no notes call, so no warning, where none can match.
    if let Some(r) = reg {
        if r.work_profiles().next().is_some() {
            let machine = m.profile();
            if r.work_profiles().any(|p| p == machine) {
                return Err(format!("this is a work machine ({machine}): no dispatcher runs here and home runners never take work. Put the follow-up in the project's tracker (ticket), or work it in this session"));
            }
        }
    }
    let mut project = named_project(args);
    if project.is_empty() {
        project = cwd();
    }
    if project.is_empty() {
        return Ok(());
    }
    client_refuse(reg, &key_of(reg, &project), m)
}

/// The main checkout of the repo `dir` is in (main_checkout in origin-repo.sh): the parent of the
/// common `.git` dir, or the work tree a bare repo's `core.worktree` names.
pub fn main_checkout(git: Runner, dir: &str) -> Option<String> {
    let (rc, common) = git(
        "git",
        &[
            "-C",
            dir,
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ],
    );
    if rc != 0 {
        return None;
    }
    if let Some(top) = common.strip_suffix("/.git") {
        return Some(top.to_string());
    }
    let gd = format!("--git-dir={common}");
    if git("git", &[&gd, "config", "--get", "core.worktree"]).0 != 0 {
        return None;
    }
    let (rc, top) = git("git", &[&gd, "rev-parse", "--show-toplevel"]);
    (rc == 0 && Path::new(&top).is_dir()).then_some(top)
}

/// The project the map registers the working directory's main checkout under, else empty.
pub fn cwd_project(reg: Option<&Registry>, git: Runner) -> String {
    reg.zip(main_checkout(git, "."))
        .and_then(|(r, top)| r.path_key(&top).map(str::to_string))
        .unwrap_or_default()
}

/// What an add's priority is decided from.
pub struct Ask<'a> {
    /// The priority as given, or the default (high, the human's add by hand).
    pub given: &'a str,
    /// The caller named one (or adds --running, --want, --dry-run, --check).
    pub named: bool,
    pub plan: bool,
    pub tags: &'a str,
    pub from: &'a str,
    pub in_session: bool,
}

/// The priority an add files at, and a warning to say. A session decides: high is for what blocks a
/// release or a red on main, and a default high from sessions made most of the queue high (ar-2943).
/// A session's plan is agent-authored, so its phases are next in line (high) at most; urgent stays
/// for the human's own add (no session around it), a red, and dispatch's promote of a row (the row is
/// the source), and a phase that takes an urgent row still rises to it (plan_takes_rank). 63 of 85
/// urgent items in 3 days were session plan phases that inherited urgent (ar-4349). A machine
/// filer's plan (--from auto:*) names none: its phases go at normal, so a session that runs the
/// filer, or a dispatch pass that inherited AGENT_QUEUE_ITEM, is not refused for it. An approved
/// plan's (urgent) phase rises past this cap (may_mark_urgent).
pub fn priority(a: &Ask) -> Result<(String, Option<&'static str>), String> {
    let filer_plan = a.plan && a.from.len() > "auto:".len() && a.from.starts_with("auto:");
    if !a.named && a.in_session && !filer_plan {
        return Err("a session's add passes --priority: urgent for what the human needs now, high when it blocks a release or a red on main, normal for real work in its turn, low for upkeep or cleanup".into());
    }
    Ok(
        if a.plan
            && a.given == "urgent"
            && capped(a.in_session, a.tags)
            && !a.from.starts_with("board:")
        {
            (
                "high".into(),
                Some("a session's plan queues at high at most; urgent is the human's own add, a red or an approved plan's (urgent) phase"),
            )
        } else if filer_plan && !a.named {
            ("normal".into(), None)
        } else {
            (a.given.into(), None)
        },
    )
}

/// Whether the session cap holds an urgent ask: a session is around the add and it is no red.
fn capped(in_session: bool, tags: &str) -> bool {
    in_session && !format!(" {tags} ").contains(" red ")
}

/// Whether a plan phase marked `(urgent)` files at urgent; each phase's own add does not cap it. The
/// mark is for an urgent human bug, whose phases an approved plan files (`auto:plans`, the
/// plan-approved hook and its reconcile; `auto:plan-row`, dispatch's promote of a plan row). Any
/// other session's plan stays at high (ar-4349).
pub fn may_mark_urgent(from: &str, tags: &str, in_session: bool) -> bool {
    matches!(from, "auto:plans" | "auto:plan-row") || !capped(in_session, tags)
}

/// The priority an add with `--why <slug>` files at, checked against `reasons` (priority-reasons.tsv, the list
/// notes reads: `slug<TAB>priority<TAB>meaning`) before anything is written. Each reason names one priority:
/// a `--priority` the caller named must be it, and an add that named none takes it. notes refuses a row whose
/// reason and priority disagree, and the add used to write its item anyway, row-less (ar-9974).
pub fn why_priority(
    reasons: &str,
    why: &str,
    priority: &str,
    named: bool,
) -> Result<String, String> {
    let level = reasons
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| {
            let mut cols = l.split('\t');
            (cols.next() == Some(why)).then(|| cols.next()).flatten()
        })
        .ok_or_else(|| {
            format!("--why {why} is no reason in priority-reasons.tsv, so nothing was written")
        })?;
    if named && priority != level {
        return Err(format!(
            "--why {why} is a #{level} reason, but --priority is {priority}: give a {priority} reason or --priority {level}, so nothing was written"
        ));
    }
    Ok(level.to_string())
}

/// The header values of the item an add writes, each empty when the add has none.
#[derive(Default)]
pub struct Item<'a> {
    pub slug: &'a str,
    pub project: &'a str,
    pub mode: &'a str,
    pub priority: &'a str,
    pub weight: &'a str,
    pub run: &'a str,
    pub title: &'a str,
    pub ctype: &'a str,
    pub area: &'a str,
    pub tags: &'a str,
    pub after: &'a str,
    pub overlaps: &'a str,
    /// Non-empty when the add's row went to the outbox: intake owns its row from then.
    pub intake: &'a str,
    pub pr: &'a str,
    pub plan: &'a str,
    pub phases: &'a str,
    pub phase_keys: &'a str,
    pub from: &'a str,
    pub agent: &'a str,
    pub now: &'a str,
    /// Non-empty for a --running add: it is started as it is queued.
    pub running: &'a str,
    pub session: &'a str,
    pub window: &'a str,
    pub host: &'a str,
    pub sid: &'a str,
    pub account: &'a str,
    /// The model the session `sid` runs on (addops::model), empty when none reads.
    pub model: &'a str,
    /// `<board>:<id>` of its story row, with the row's notes profile.
    pub row: &'a str,
    pub profile: &'a str,
    pub takes: &'a str,
    pub shape_sig: &'a str,
    pub text: &'a str,
}

impl Item<'_> {
    /// The item file's text: its header in the order every reader has seen it, `---`, the task.
    pub fn text(&self) -> String {
        let has = |v: &str| !v.is_empty();
        let (plan, row, sid) = (has(self.plan), has(self.row), has(self.sid));
        // A validate item owns no PR: its --pr is the one it reviews (review_pr:, which hold_for stacks it on).
        let validate = format!(" {} ", self.tags).contains(" validate ");
        // Each key, its value, and whether the item has it.
        let header = [
            ("slug", self.slug, true),
            ("project", self.project, true),
            ("mode", self.mode, true),
            ("priority", self.priority, true),
            ("weight", self.weight, true),
            ("run", self.run, has(self.run)),
            ("title", self.title, has(self.title)),
            ("type", self.ctype, has(self.ctype)),
            ("area", self.area, has(self.ctype)),
            ("tags", self.tags, has(self.tags)),
            ("after", self.after, has(self.after)),
            ("overlaps", self.overlaps, has(self.overlaps)),
            ("intake", self.now, has(self.intake)),
            (
                if validate { "review_pr" } else { "pr" },
                self.pr,
                has(self.pr),
            ),
            ("plan", self.plan, plan),
            ("phases", self.phases, plan),
            ("phase_keys", self.phase_keys, plan && has(self.phase_keys)),
            ("from", self.from, true),
            ("agent", self.agent, true),
            ("queued", self.now, true),
            ("started", self.now, has(self.running)),
            ("session", self.session, has(self.session)),
            ("window", self.window, has(self.window)),
            ("host", self.host, has(self.host)),
            ("sessions", self.sid, sid),
            ("account", self.account, sid),
            ("model", self.model, sid && has(self.model)),
            ("row", self.row, row),
            ("owner", "agent", row),
            ("profile", self.profile, row),
            ("takes", self.takes, has(self.takes)),
            ("shape_sig", self.shape_sig, has(self.shape_sig)),
        ];
        let mut s: String = header
            .iter()
            .filter(|(_, _, on)| *on)
            .map(|(k, v, _)| format!("{k}: {v}\n"))
            .collect();
        s.push_str(&format!("---\n{}\n", self.text));
        s
    }
}

/// Write `text` as a new item of `slug` in `<dir>/<state>`, named by `stamp` (the local
/// `%Y%m%d-%H%M%S`): through a temp file renamed into place, so no reader sees half an item. The
/// file is 0600, as mktemp made it: an item holds its task and session ids. The
/// caller holds the queue lock. Err names what could not be written.
pub fn write(
    dir: &Path,
    state: &str,
    slug: &str,
    stamp: &str,
    text: &str,
) -> Result<PathBuf, String> {
    let to = dir.join(state);
    let cannot = || format!("cannot write in {}", to.display());
    std::fs::create_dir_all(&to).map_err(|_| cannot())?;
    let f = to.join(format!("{stamp}-{slug}.md"));
    let (tmp, mut file) = (0..100)
        .find_map(|n| {
            let t = to.join(format!(".add.{}.{n}", std::process::id()));
            std::fs::File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&t)
                .ok()
                .map(|h| (t, h))
        })
        .ok_or_else(cannot)?;
    let wrote = file
        .write_all(text.as_bytes())
        .and_then(|_| std::fs::rename(&tmp, &f));
    if wrote.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not write {}", f.display()));
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::cell::Cell;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn reg(json: &str) -> Registry {
        Registry::parse(json).unwrap()
    }

    const CLIENT: &str = r#"{"paths": {"/r/game": "game"},
        "clients": {"acme": {"profile": "acmework"}},
        "trackers": {"game": {"client": "acme", "names": ["gm"]}, "app": {}}}"#;

    #[test]
    fn a_record_or_a_plan_check_files_no_work() {
        assert!(writes_work(&args("--project p task")));
        for a in ["--running x", "--plan p --dry-run", "--plan p --check"] {
            assert!(!writes_work(&args(a)), "{a}");
        }
        assert!(
            writes_work(&args("task -- --running")),
            "a word after -- is task text"
        );
        assert_eq!(named_project(&args("--project a --project b x")), "b");
        assert_eq!(named_project(&args("x -- --project a")), "");
        assert_eq!(named_project(&args("x --project")), "");
    }

    #[test]
    fn a_work_machine_refuses_any_add_that_files_work() {
        let r = reg(CLIENT);
        let no = |_: &str, _: &[&str]| -> (i32, String) { panic!("no notes call") };
        let mut m = Machine::new(Some("acmework".into()), &no);
        let e = add_guard(Some(&r), &args("--project app x"), &mut m, String::new).unwrap_err();
        assert!(e.starts_with("this is a work machine (acmework):"), "{e}");
        assert!(add_guard(
            Some(&r),
            &args("--running --project app x"),
            &mut m,
            String::new
        )
        .is_ok());
        // Negative control: the personal profile, same map.
        let mut m = Machine::new(Some("personal".into()), &no);
        assert!(add_guard(Some(&r), &args("--project app x"), &mut m, String::new).is_ok());
    }

    #[test]
    fn a_clients_project_is_refused_off_its_machine_by_any_name_or_checkout() {
        let r = reg(CLIENT);
        let no = |_: &str, _: &[&str]| -> (i32, String) { panic!("no notes call") };
        let mut m = Machine::new(Some("personal".into()), &no);
        let e = add_guard(Some(&r), &args("--project gm x"), &mut m, String::new).unwrap_err();
        assert!(
            e.starts_with("game is a client's work project, hidden on this machine (personal)"),
            "{e}"
        );
        assert!(add_guard(Some(&r), &args("x"), &mut m, || "game".into()).is_err());
        assert!(add_guard(Some(&r), &args("x"), &mut m, String::new).is_ok());
        let mut m = Machine::new(Some("acmework".into()), &no);
        assert!(client_refuse(Some(&r), "game", &mut m).is_ok());
    }

    #[test]
    fn a_project_with_no_client_asks_notes_nothing() {
        let r = reg(r#"{"trackers": {"app": {}}}"#);
        let asked = Cell::new(0);
        let notes = |_: &str, _: &[&str]| -> (i32, String) {
            asked.set(asked.get() + 1);
            (1, String::new())
        };
        let mut m = Machine::new(None, &notes);
        assert!(add_guard(Some(&r), &args("--project app x"), &mut m, String::new).is_ok());
        assert_eq!(asked.get(), 0, "no client, no work profile: no notes call");
        // A notes that cannot say reads personal, once.
        assert_eq!(
            (m.profile(), m.profile()),
            ("personal".into(), "personal".into())
        );
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn the_cwd_project_is_the_main_checkouts_paths_key() {
        let r = reg(CLIENT);
        let worktree = |_: &str, a: &[&str]| -> (i32, String) {
            assert_eq!(a[0], "-C");
            (0, "/r/game/.git".into())
        };
        assert_eq!(cwd_project(Some(&r), &worktree), "game");
        let outside = |_: &str, _: &[&str]| -> (i32, String) { (128, String::new()) };
        assert_eq!(cwd_project(Some(&r), &outside), "");
        assert_eq!(cwd_project(None, &worktree), "");
        // A bare common dir with no core.worktree has no main checkout.
        let bare = |_: &str, a: &[&str]| -> (i32, String) {
            if a[0] == "-C" {
                (0, "/r/bare.git".into())
            } else {
                (1, String::new())
            }
        };
        assert_eq!(main_checkout(&bare, "."), None);
    }

    fn ask<'a>(
        given: &'a str,
        named: bool,
        plan: bool,
        tags: &'a str,
        from: &'a str,
        s: bool,
    ) -> Ask<'a> {
        Ask {
            given,
            named,
            plan,
            tags,
            from,
            in_session: s,
        }
    }

    #[test]
    fn a_why_reason_sets_the_priority_or_refuses_one_of_another_level() {
        let tsv = "# slug\tpriority\tmeaning\nblocks-work\thigh\tx\nfault\tnormal\ty\n";
        assert_eq!(
            why_priority(tsv, "blocks-work", "normal", true).unwrap_err(),
            "--why blocks-work is a #high reason, but --priority is normal: give a normal reason or --priority high, so nothing was written"
        );
        assert_eq!(
            why_priority(tsv, "fault", "normal", true).unwrap(),
            "normal"
        );
        assert_eq!(
            why_priority(tsv, "fault", "high", false).unwrap(),
            "normal",
            "an add that named no priority takes its reason's"
        );
        assert!(why_priority(tsv, "nope", "high", false)
            .unwrap_err()
            .starts_with("--why nope is no reason"));
        assert!(
            why_priority(tsv, "slug", "high", false).is_err(),
            "a comment line is no reason"
        );
    }

    #[test]
    fn a_session_names_its_priority_and_its_plan_tops_out_at_high() {
        assert!(priority(&ask("high", false, false, "", "human", true))
            .unwrap_err()
            .starts_with("a session's add passes --priority"));
        assert_eq!(
            priority(&ask("high", false, false, "", "human", false)).unwrap(),
            ("high".into(), None),
            "the human's add by hand keeps the default"
        );
        let (p, warn) = priority(&ask("urgent", true, true, "", "session", true)).unwrap();
        assert_eq!((p.as_str(), warn.is_some()), ("high", true));
        for (tags, from) in [("x red", "session"), ("", "board:p:k")] {
            assert_eq!(
                priority(&ask("urgent", true, true, tags, from, true))
                    .unwrap()
                    .0,
                "urgent",
                "{tags} {from}"
            );
        }
        assert_eq!(
            priority(&ask("high", false, true, "", "auto:epics", true)).unwrap(),
            ("normal".into(), None),
            "a filer's plan goes at normal"
        );
        assert!(
            priority(&ask("high", false, true, "", "auto:", true)).is_err(),
            "auto: names no filer"
        );
    }

    #[test]
    fn a_marked_phase_is_urgent_only_from_an_approved_plan_a_red_or_no_session() {
        for (from, tags, in_session) in [
            ("auto:plans", "", true),
            ("auto:plan-row", "", true),
            ("session", "x red", true),
            ("human", "", false),
        ] {
            assert!(may_mark_urgent(from, tags, in_session), "{from} {tags}");
        }
        for from in ["human", "auto:epics"] {
            assert!(!may_mark_urgent(from, "", true), "{from}");
        }
    }

    #[test]
    fn the_item_text_keeps_the_header_order_and_its_conditions() {
        let base = Item {
            slug: "s",
            project: "p",
            mode: "oneshot",
            priority: "high",
            weight: "light",
            from: "human",
            agent: "claude",
            now: "2026-12-09T00:00:00Z",
            text: "the task",
            ..Item::default()
        };
        assert_eq!(
            base.text(),
            "slug: s\nproject: p\nmode: oneshot\npriority: high\nweight: light\nfrom: human\nagent: claude\nqueued: 2026-12-09T00:00:00Z\n---\nthe task\n"
        );
        let full = Item {
            run: "r",
            title: "t",
            ctype: "fix",
            tags: "validate x",
            after: "a",
            overlaps: "o",
            intake: "1",
            pr: "o/r#1",
            plan: "/p.md",
            phase_keys: "k",
            running: "1",
            session: "hub:s",
            window: "w",
            host: "h",
            sid: "id",
            account: "acct",
            model: "opus",
            row: "ar:ar-1",
            profile: "pr",
            takes: "ar:ar-2",
            shape_sig: "sig",
            ..base
        };
        let t = full.text();
        let keys: Vec<&str> = t
            .lines()
            .take_while(|l| *l != "---")
            .map(|l| l.split(':').next().unwrap())
            .collect();
        assert_eq!(
            keys.join(" "),
            "slug project mode priority weight run title type area tags after overlaps intake review_pr plan phases phase_keys from agent queued started session window host sessions account model row owner profile takes shape_sig"
        );
        assert!(
            t.contains("\narea: \n") && t.contains("\nphases: \n"),
            "{t}"
        );
        assert!(t.contains("\nintake: 2026-12-09T00:00:00Z\n"));
    }

    #[test]
    fn write_puts_one_whole_file_and_leaves_no_temp() {
        let s = Scratch::new("additem-write");
        let f = write(&s.0, "queued", "a", "20261209-010203", "x\n").unwrap();
        assert_eq!(f, s.0.join("queued/20261209-010203-a.md"));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "x\n");
        let left: Vec<_> = std::fs::read_dir(s.0.join("queued")).unwrap().collect();
        assert_eq!(left.len(), 1);
    }
}
