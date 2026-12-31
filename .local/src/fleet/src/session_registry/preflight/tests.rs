//! `sessions preflight` end to end on a scratch tree: every program it runs is scripted
//! (`test_util::calls`), every variable it reads is set on the script, and the stores are dirs
//! under the scratch root.

use super::*;
use fleet_base::clock::utc_iso;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::{write, Scratch};

struct Fx {
    s: Scratch,
    script: Script,
    c: Ctx,
}

const SID: &str = "me-0000-0000";

impl Fx {
    fn new(name: &str) -> Fx {
        let s = Scratch::new(name);
        let root = s.0.clone();
        let script = Script::new();
        for d in [
            "repo", "lessons", "plans", "anchors", "compact", "holds", "daylog", "run", "gh",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let run = root.join("run").display().to_string();
        let gh = root.join("gh").display().to_string();
        let none = root.join("none.conf").display().to_string();
        for (k, v) in [
            ("XDG_RUNTIME_DIR", run.as_str()),
            ("AGENT_QUEUE_ITEM", ""),
            ("CLAUDE_ENV_FILE", ""),
            ("CARGO_BUILD_JOBS", ""),
            ("GH_TOKEN", ""),
            ("GITHUB_TOKEN", ""),
            ("GH_CONFIG_DIR", gh.as_str()),
            ("CLAUDE_CODE_SESSION_ATTENDED", ""),
            ("CLAUDE_CODE_ENTRYPOINT", ""),
            ("KNOWLEDGE_HINT_CONF", none.as_str()),
        ] {
            script.env(k, v);
        }
        let payload =
            json::parse(&format!(r#"{{"source":"startup","session_id":"{SID}"}}"#)).unwrap();
        let c = Ctx::new(root.join("repo").display().to_string(), None, payload).with(|c| {
            c.project = "toolrepo".into();
            c.lessons = root.join("lessons");
            c.plans = root.join("plans");
            c.anchors = root.join("anchors");
            c.compact = root.join("compact");
            c.holds = root.join("holds");
            c.orders = root.join("orders.md");
            c.daylog = root.join("daylog");
            c.hooks = root.join("hooks");
            c.build_scope = root.join("build-scope");
            c.gh = true;
            c.item = String::new();
            c.now = fleet_base::clock::now();
        });
        Fx { s, script, c }
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.s.0.join(rel)
    }

    /// Answers for the programs a test did not script, added after its own so its own win.
    fn defaults(&self) {
        for n in [
            "git ",
            "python3 ",
            "lessons ",
            "agent-queue ",
            "sessions ",
            "build-scope ",
        ] {
            self.script.ok(n, "");
        }
        self.script.on("timeout ", 1, "", "");
    }

    /// The SessionStart context, empty when it printed none.
    fn start(&self) -> String {
        self.defaults();
        session_start(&self.c).map_or_else(String::new, |o| context(&o))
    }

    /// The first-prompt context for `prompt` from session `sid`, empty when it printed none.
    fn prompt(&mut self, sid: &str, prompt: &str) -> String {
        self.defaults();
        self.c.payload = Value::obj(vec![
            ("hook_event_name", json::text("UserPromptSubmit")),
            ("session_id", json::text(sid)),
            ("prompt", json::text(prompt)),
        ]);
        first::run(&self.c).map_or_else(String::new, |o| context(&o))
    }

    /// The fleet state document with these session rows, written `ago` seconds back.
    fn state(&mut self, rows: &str, ago: i64) {
        let f = self.p("state.json");
        write(
            &f,
            &format!(
                r#"{{"generated_epoch":{},"vocab":{{"finished":["DONE"]}},"sessions":[{rows}]}}"#,
                self.c.now - ago
            ),
        );
        self.c.state = Some((f, 600));
    }

    fn hold(&self, name: &str, body: &str) {
        write(&self.p(&format!("holds/{name}")), body);
    }

    fn lessons_pick(&self, out: &str) {
        self.script.ok("lessons pick", out);
    }
}

fn context(out: &str) -> String {
    let v = json::parse(out).expect("the hook prints JSON");
    v.dig(&["hookSpecificOutput", "additionalContext"]).text()
}

const PICK: &str = "## Lessons (1 matched on: waybar)\n- 2026-10-01: **Waybar chips cost width.** A new chip costs 54 px.";

// -- the frame, the queue item ---------------------------------------------------------------

#[test]
fn a_hand_session_gets_the_title_line_and_the_end_marker_and_no_queue_item_line() {
    let fx = Fx::new("pf-hand");
    let ctx = fx.start();
    assert!(
        ctx.starts_with("=== Session Preflight: toolrepo ==="),
        "{ctx}"
    );
    assert!(ctx.ends_with("\n==="));
    assert!(!ctx.contains("Your queue item"));
    assert_eq!(fx.script.count("agent-queue"), 0);
}

#[test]
fn a_dispatched_session_gets_its_item_row_title_and_last_five_comments() {
    let mut fx = Fx::new("pf-item");
    fx.c.item = "ar-7".into();
    let comments: Vec<String> = (1..=7)
        .map(|i| format!(r#"{{"at":"t{i}","by":"human","text":"c{i}"}}"#))
        .collect();
    fx.script.ok(
        "agent-queue show ar-7 --json",
        &format!(
            r#"{{"title":"my-plan P3: fix the waybar chip","row":"ar-142","comments":[{}]}}"#,
            comments.join(",")
        ),
    );
    let ctx = fx.start();
    assert!(
        ctx.contains("Your queue item: ar-7 (board row ar-142): fix the waybar chip"),
        "{ctx}"
    );
    assert!(ctx.contains("a human comment is a direction to follow:\n  t3 human: c3\n"));
    assert!(!ctx.contains("t2 human"));
    assert!(ctx.contains("  t7 human: c7"));
}

#[test]
fn an_item_title_keeps_a_prefix_that_is_not_a_plan_phase() {
    let t = |s: &str| sections::item_title(&json::parse(&format!(r#"{{"title":"{s}"}}"#)).unwrap());
    assert_eq!(t("plan-x P12: do it"), "do it");
    assert_eq!(t("Plan P1: do it"), "Plan P1: do it");
    assert_eq!(t("fix: P1 thing"), "fix: P1 thing");
    assert_eq!(t("plan Px: y"), "plan Px: y");
}

#[test]
fn a_queue_miss_still_answers_with_the_rest() {
    let mut fx = Fx::new("pf-miss");
    fx.c.item = "ar-7".into();
    fx.script.on("agent-queue show", 75, "", "lock busy");
    let ctx = fx.start();
    assert!(!ctx.contains("Your queue item"));
    assert!(ctx.ends_with("==="));
}

// -- lessons --------------------------------------------------------------------------------

#[test]
fn matched_lessons_print_are_logged_and_kept_for_the_first_prompt() {
    let fx = Fx::new("pf-lessons");
    fx.lessons_pick(PICK);
    let ctx = fx.start();
    assert!(ctx.contains("Waybar chips cost width"), "{ctx}");
    assert_eq!(fx.script.count("lessons log toolrepo"), 1);
    let kept = std::fs::read_to_string(fx.p(&format!("run/lessons-shown/{SID}"))).unwrap();
    assert_eq!(kept, format!("{PICK}\n"));
}

#[test]
fn no_match_no_lessons_and_nothing_logged() {
    let fx = Fx::new("pf-nolessons");
    let ctx = fx.start();
    assert!(!ctx.contains("Lessons"));
    assert_eq!(fx.script.count("lessons log"), 0);
}

#[test]
fn the_work_text_is_the_title_the_branch_and_the_prefix_not_an_agent_branch() {
    let mut fx = Fx::new("pf-work");
    fx.c.item = "ar-7".into();
    fx.script
        .ok("agent-queue show", r#"{"title":"fix the chip"}"#);
    fx.script.ok("branch --show-current", "agent-21-261230\n");
    fx.script.ok("rev-parse --show-prefix", "apps/web/\n");
    fx.start();
    let log = fx.script.log();
    assert!(
        log.iter()
            .any(|l| l.starts_with("lessons pick --matched")
                && l.ends_with("fix the chip  apps/web/")),
        "{log:?}"
    );
}

#[test]
fn a_lesson_already_past_the_first_prompt_is_not_kept() {
    let fx = Fx::new("pf-done");
    fx.lessons_pick(PICK);
    std::fs::create_dir_all(fx.p("run/lessons-shown")).unwrap();
    write(&fx.p(&format!("run/lessons-shown/{SID}.done")), "");
    fx.start();
    assert!(!fx.p(&format!("run/lessons-shown/{SID}")).exists());
}

#[test]
fn an_app_session_gets_its_repos_lessons_as_parent_and_its_commits_scoped() {
    let mut fx = Fx::new("pf-app");
    fx.c.project = "web".into();
    fx.c.parent = "toolrepo".into();
    fx.c.filter = "apps/web".into();
    write(&fx.p("lessons/toolrepo.md"), "# repo\n");
    fx.script
        .ok("lessons pick --matched", "## Lessons\n- app lesson");
    fx.script.ok("log --oneline", "abc123 web: a fix\n");
    let ctx = fx.start();
    assert!(
        ctx.contains(&format!(
            "Parent (repo-wide) lessons from {}:\n  - app lesson",
            fx.p("lessons/toolrepo.md").display()
        )),
        "{ctx}"
    );
    assert!(ctx.contains("Recent commits (last 5, apps/web):\n  abc123 web: a fix"));
    assert!(fx
        .script
        .log()
        .iter()
        .any(|l| l.ends_with("-- :(top)apps/web")));
    assert_eq!(fx.script.count("lessons log toolrepo"), 1);
}

#[test]
fn a_whole_repo_session_gets_no_commit_list() {
    let fx = Fx::new("pf-nocommits");
    let ctx = fx.start();
    assert!(!ctx.contains("Recent commits"));
    assert_eq!(fx.script.count("log --oneline"), 0);
}

// -- anchor and budget ----------------------------------------------------------------------

#[test]
fn the_anchor_drops_its_log_lab_links_and_places_its_plans_after_the_lessons() {
    let fx = Fx::new("pf-anchor");
    write(&fx.p("anchors/toolrepo.md"), "# toolrepo\n## Key facts\n- a fact\n## Decisions log\n- **d** one\n## Active plans (most recent)\n- `p.md`\n## Lab\n- lab\n");
    fx.lessons_pick(PICK);
    let ctx = fx.start();
    assert!(ctx.contains("=== Anchor: toolrepo (project index) ===\n# toolrepo\n## Key facts\n- a fact\n## Decisions log: 1 entry"), "{ctx}");
    assert!(ctx.contains("=== end anchor ==="));
    assert!(!ctx.contains("- lab"));
    let (l, p) = (
        ctx.find("Waybar").unwrap(),
        ctx.find("## Active plans").unwrap(),
    );
    assert!(l < p);
}

#[test]
fn a_large_anchor_stays_under_the_budget_and_the_lessons_digest_is_named_not_logged() {
    let fx = Fx::new("pf-budget");
    write(
        &fx.p("anchors/toolrepo.md"),
        &format!(
            "## Key facts\n{}",
            "- a long fact line that fills the anchor\n".repeat(200)
        ),
    );
    fx.lessons_pick(PICK);
    let ctx = fx.start();
    assert!(ctx.len() <= BUDGET, "{}", ctx.len());
    assert!(
        ctx.contains(&format!(
            "+ omitted to fit the 9000 B turn-1 budget: key facts ({}), lessons digest (",
            fx.p("anchors/toolrepo.md").display()
        )),
        "{ctx}"
    );
    assert_eq!(fx.script.count("lessons log"), 0);
}

// -- fleet orders ---------------------------------------------------------------------------

#[test]
fn an_order_shows_until_its_end_and_a_policy_line_never() {
    let fx = Fx::new("pf-orders");
    let at = |s: i64| utc_iso(fx.c.now + s);
    write(
        &fx.p("orders.md"),
        &format!(
            "- 2026-11-02 human: a policy line\n- until {} | human: over\n- until {} | human: use the budget\n- until whenever | human: odd end\n",
            at(-60),
            at(3600)
        ),
    );
    let ctx = fx.start();
    assert!(ctx.contains("Fleet orders in force now"), "{ctx}");
    assert!(
        ctx.contains(&format!("  until {}: human: use the budget", at(3600))),
        "{ctx}"
    );
    assert!(
        ctx.contains("  (unreadable end time 'whenever') human: odd end"),
        "{ctx}"
    );
    assert!(
        !ctx.contains("human: over") && !ctx.contains("a policy line"),
        "{ctx}"
    );
}

#[test]
fn an_end_read_against_the_clock_is_unreadable_and_a_long_order_says_it_was_cut() {
    let fx = Fx::new("pf-orderforms");
    let end = utc_iso(fx.c.now + 3600);
    let whole = format!("human: {}. Do not release.", "a".repeat(230));
    let long = "b".repeat(400);
    write(
        &fx.p("orders.md"),
        &format!("- until 12 hours | x\n- until 20:00 | y\n- until 2099-01-01T20:00:00 | z\n- until {end} | {whole}\n- until {end} | {long}\n"),
    );
    let ctx = fx.start();
    assert!(ctx.contains("(unreadable end time '12 hours') x"), "{ctx}");
    assert!(ctx.contains("(unreadable end time '20:00') y"), "{ctx}");
    assert!(
        ctx.contains("(unreadable end time '2099-01-01T20:00:00') z"),
        "{ctx}"
    );
    assert!(ctx.contains(&whole), "{ctx}");
    assert!(
        ctx.contains("b... (cut: read the rest in the file)"),
        "{ctx}"
    );
}

#[test]
fn no_order_in_force_prints_no_block() {
    let fx = Fx::new("pf-noorders");
    assert!(!fx.start().contains("Fleet orders"));
    let ended = utc_iso(fx.c.now - 1);
    write(
        &fx.p("orders.md"),
        &format!("- until {ended} | human: over\n"),
    );
    assert!(!fx.start().contains("Fleet orders"));
}

// -- holds ----------------------------------------------------------------------------------

#[test]
fn a_load_hold_and_one_naming_this_project_print_another_projects_is_a_count() {
    let mut fx = Fx::new("pf-holds");
    fx.c.reg = project_map::Registry::parse(
        r#"{"trackers":{"toolrepo":{"repo":"toolrepo"},"labproj":{"repo":"toolrepo"},"otherproj":{"repo":"otherrepo"}}}"#,
    );
    let since = utc_iso(fx.c.now - 3 * 3600);
    fx.hold(
        "cpu",
        &format!("since: {since}\nby: coordinator\nreason: load is high\n"),
    );
    fx.hold("toolrepo-freeze", "kind: resource\nreason: release\n");
    fx.hold("labproj-pause", "kind: resource\nreason: x\n");
    fx.hold("otherproj-pause", "kind: resource\nreason: other work\n");
    fx.hold("claim-x", "kind: claim\nreason: mine\n");
    fx.hold("dispatch", "reason: a workflow pause\n");
    let ctx = fx.start();
    assert!(ctx.contains("STOP: Active holds"), "{ctx}");
    assert!(ctx.contains(&format!(
        "  cpu since {since} (held 3h) by coordinator: load is high"
    )));
    assert!(ctx.contains("  toolrepo-freeze since "));
    assert!(ctx.contains("  labproj-pause since "));
    assert!(ctx.contains("  dispatch since "));
    assert!(!ctx.contains("otherproj-pause since"));
    assert!(ctx.contains("  +2 hold(s) for other projects or claims"));
}

#[test]
fn only_other_projects_holds_give_the_count_line_alone_and_no_holds_no_block() {
    let mut fx = Fx::new("pf-otherholds");
    fx.c.reg = project_map::Registry::parse(r#"{"trackers":{"otherproj":{"repo":"otherrepo"}}}"#);
    let none = fx.start();
    assert!(
        !none.contains("Active holds") && !none.contains("hold(s)"),
        "{none}"
    );
    fx.hold("otherproj-pause", "kind: resource\nreason: r\n");
    let ctx = fx.start();
    assert!(!ctx.contains("Active holds"));
    assert!(ctx.contains("+1 hold(s)"));
}

#[test]
fn a_dotfile_in_the_holds_dir_is_not_a_hold() {
    let fx = Fx::new("pf-dotlock");
    fx.hold(".lock", "");
    let none = fx.start();
    assert!(
        !none.contains("Active holds") && !none.contains("hold(s)") && !none.contains(".lock"),
        "{none}"
    );
    fx.hold("cpu", "kind: load\nreason: busy\n");
    let ctx = fx.start();
    assert!(ctx.contains("cpu since"), "{ctx}");
    assert!(!ctx.contains(".lock"), "{ctx}");
}

#[test]
fn a_hold_past_its_until_is_over_and_grants_and_days_show() {
    let fx = Fx::new("pf-until");
    fx.hold(
        "old",
        &format!("until: {}\nreason: over\n", utc_iso(fx.c.now - 60)),
    );
    fx.hold(
        "new",
        &format!(
            "until: {}\nsince: {}\ngranted: ar-1\nreason: on\n",
            utc_iso(fx.c.now + 3600),
            utc_iso(fx.c.now - 3 * 86400)
        ),
    );
    let ctx = fx.start();
    assert!(!ctx.contains("over"));
    assert!(ctx.contains("(held 3d) by : on (granted: ar-1)"), "{ctx}");
}

#[test]
fn a_session_the_human_opened_reads_a_hold_as_a_warning_a_dispatched_one_is_stopped() {
    let mut fx = Fx::new("pf-attended");
    fx.hold("cpu", "reason: load\n");
    fx.script.env("CLAUDE_CODE_SESSION_ATTENDED", "1");
    assert!(fx
        .start()
        .contains("Active holds (a warning: the human opened this session"));
    fx.c.item = "ar-1".into();
    assert!(fx.start().contains("STOP: Active holds"));
}

#[test]
fn a_holds_setter_resolves_by_label_target_or_id_and_never_for_gone_rows() {
    let mut fx = Fx::new("pf-setter");
    fx.state(&format!(
        r#"{{"session_id":"s1","target":"hub/dotfiles:1","labels":["coordinator"]}},
           {{"session_id":"s2","target":"hub/dotfiles:2","harness":"codex","labels":["coordinator"]}},
           {{"session_id":"s3","target":"hub/dotfiles:3","bucket":"DONE","labels":["coordinator"]}},
           {{"session_id":"s4","target":"hub/dotfiles:4","host":"razer","labels":["coordinator"]}},
           {{"session_id":"{SID}","target":"hub/dotfiles:5","labels":["coordinator"]}},
           {{"session_id":"s6","labels":["coordinator"]}}"#
    ), 10);
    for by in ["coordinator", "hub/dotfiles:1", "dotfiles:1", "s1"] {
        std::fs::remove_dir_all(fx.p("holds")).unwrap();
        fx.hold("cpu", &format!("by: {by}\nreason: load\n"));
        let ctx = fx.start();
        assert!(
            ctx.contains(" (setter live: hub/dotfiles:1 - message it with SendMessage"),
            "{by}: {ctx}"
        );
    }
    fx.hold("cpu", "by: nobody\nreason: load\n");
    assert!(!fx.start().contains("setter live"));
    fx.hold("cpu", "by: coordinator\nreason: load\n");
    fx.state(
        r#"{"session_id":"s1","target":"hub/dotfiles:1","labels":["coordinator"]}"#,
        6000,
    );
    assert!(!fx.start().contains("setter live"));
}

// -- open sessions --------------------------------------------------------------------------

#[test]
fn open_sessions_are_one_count_line_by_project_or_checkout() {
    let mut fx = Fx::new("pf-open");
    let repo = std::fs::canonicalize(fx.p("repo"))
        .unwrap()
        .display()
        .to_string();
    fx.state(
        &format!(
            r#"{{"session_id":"a","cwd":"{repo}","project":"toolrepo"}},
           {{"session_id":"b","cwd":"{repo}/sub","project":"x"}},
           {{"session_id":"c","cwd":"/wt/toolrepo-agent-3","project":"toolrepo"}},
           {{"session_id":"d","cwd":"/elsewhere","project":"other"}},
           {{"session_id":"e","cwd":"{repo}","bucket":"PARKED"}},
           {{"session_id":"f","cwd":"{repo}","host":"razer"}},
           {{"session_id":"{SID}","cwd":"{repo}"}}"#
        ),
        10,
    );
    let ctx = fx.start();
    assert!(ctx.contains("3 other session(s) open on toolrepo (2 in this checkout) - `fleet-sessions` lists them."), "{ctx}");
    fx.c.project = "_unscoped".into();
    assert!(fx
        .start()
        .contains("2 other session(s) open in this checkout"));
}

#[test]
fn no_open_sessions_line_without_a_session_id_or_with_a_stale_document() {
    let mut fx = Fx::new("pf-open-none");
    let repo = std::fs::canonicalize(fx.p("repo"))
        .unwrap()
        .display()
        .to_string();
    fx.state(&format!(r#"{{"session_id":"a","cwd":"{repo}"}}"#), 6000);
    assert!(!fx.start().contains("other session"));
    fx.state(&format!(r#"{{"session_id":"a","cwd":"{repo}"}}"#), 10);
    fx.c.sid.clear();
    assert!(!fx.start().contains("other session"));
}

// -- gh, compaction, build jobs, snapshot ---------------------------------------------------

#[test]
fn a_signed_out_gh_is_said_once_and_a_login_or_token_or_no_config_says_nothing() {
    let mut fx = Fx::new("pf-gh");
    assert!(fx.start().contains("gh is signed out on "));
    write(&fx.p("gh/hosts.yml"), "github.com:\n  user: x\n");
    assert!(!fx.start().contains("signed out"));
    std::fs::remove_file(fx.p("gh/hosts.yml")).unwrap();
    fx.script.env("GH_TOKEN", "t");
    assert!(!fx.start().contains("signed out"));
    fx.script.env("GH_TOKEN", "");
    fx.c.gh = false;
    assert!(!fx.start().contains("signed out"));
}

#[test]
fn a_compaction_names_its_trigger_and_transcript() {
    let mut fx = Fx::new("pf-compact");
    fx.c.source = "compact".into();
    write(
        &fx.p("compact/toolrepo.pending"),
        "reason=auto\ntranscript=/t/x.jsonl\n",
    );
    let ctx = fx.start();
    assert!(
        ctx.contains("Context was just compacted.\n   Trigger: auto."),
        "{ctx}"
    );
    assert!(ctx.contains("against the full transcript:\n     /t/x.jsonl"));
    std::fs::remove_file(fx.p("compact/toolrepo.pending")).unwrap();
    assert!(fx
        .start()
        .contains("Run /compact-prep check if unsure nothing was lost."));
}

#[test]
fn the_build_job_count_is_written_once_and_a_set_one_wins() {
    let mut fx = Fx::new("pf-jobs");
    let env = fx.p("claude.env");
    write(&env, "export OTHER=1\n");
    fx.script.env("CLAUDE_ENV_FILE", &env.display().to_string());
    fx.script.ok("build-scope --jobs", "4\n");
    fx.start();
    fx.start();
    assert_eq!(
        std::fs::read_to_string(&env).unwrap(),
        "export OTHER=1\nexport CARGO_BUILD_JOBS=4\n"
    );
    write(&env, "");
    fx.script.env("CARGO_BUILD_JOBS", "2");
    fx.c.source = "clear".into();
    assert_eq!(session_start(&fx.c), None);
    assert_eq!(std::fs::read_to_string(&env).unwrap(), "");
}

#[test]
fn a_clear_or_fork_gets_the_count_and_injects_nothing() {
    let mut fx = Fx::new("pf-fork");
    let env = fx.p("claude.env");
    fx.script.env("CLAUDE_ENV_FILE", &env.display().to_string());
    fx.script.ok("build-scope --jobs", "3\n");
    fx.c.source = "fork".into();
    fx.defaults();
    assert_eq!(session_start(&fx.c), None);
    assert_eq!(
        std::fs::read_to_string(&env).unwrap(),
        "export CARGO_BUILD_JOBS=3\n"
    );
    assert_eq!(fx.script.count("python3"), 0);
}

#[test]
fn a_start_snapshots_the_checkout_for_its_session() {
    let fx = Fx::new("pf-snap");
    fx.start();
    let want = format!("stop-session-changes.py start {} {SID}", fx.c.dir);
    assert!(
        fx.script.log().iter().any(|l| l.ends_with(&want)),
        "{:?}",
        fx.script.log()
    );
}

// -- yesterday ------------------------------------------------------------------------------

fn daylog(fx: &Fx, day: &str, body: &str) {
    write(&fx.p(&format!("daylog/{day}.json")), body);
}

#[test]
fn the_first_hand_startup_of_the_day_gets_yesterdays_unfinished_phases_once() {
    let fx = Fx::new("pf-yday");
    daylog(
        &fx,
        "2020-01-02",
        r#"{"next":[{"project":"toolrepo","who":"agent-3","phase":"P2  build","done":1,"total":3},{"project":"toolrepo","who":"x","done":2,"total":2},{"project":"other","done":0,"total":1}],"open":[{"project":"toolrepo"},{"project":"toolrepo"}]}"#,
    );
    daylog(&fx, "2020-01-03", r#"{"next":[]}"#);
    let ctx = fx.start();
    assert!(ctx.contains("Yesterday (day-log 2020-01-02), unfinished on toolrepo:\n  agent-3: P2 build (1/3)\n2 PRs open: gh pr list"), "{ctx}");
    assert!(!fx.start().contains("Yesterday"));
}

#[test]
fn the_yesterday_block_keeps_to_900_bytes_and_5_rows() {
    let fx = Fx::new("pf-ycap");
    let rows: Vec<String> = (0..9)
        .map(|i| {
            format!(
                r#"{{"project":"toolrepo","who":"w{i}","phase":"{}","done":0,"total":1}}"#,
                "p".repeat(300)
            )
        })
        .collect();
    daylog(
        &fx,
        "2020-01-02",
        &format!(r#"{{"next":[{}]}}"#, rows.join(",")),
    );
    let ctx = fx.start();
    let block = &ctx[ctx.find("Yesterday").unwrap()..ctx.rfind("\n===").unwrap()];
    assert!(block.len() <= 900 && block.lines().count() <= 6, "{block}");
    assert!(block.lines().skip(1).all(|l| l.chars().count() <= 162));
}

#[test]
fn a_record_for_other_projects_only_shows_nothing_and_no_block_off_a_hand_startup() {
    let mut fx = Fx::new("pf-ynone");
    daylog(
        &fx,
        "2020-01-01",
        r#"{"next":[{"project":"toolrepo","done":0,"total":1}]}"#,
    );
    daylog(
        &fx,
        "2020-01-02",
        r#"{"next":[{"project":"other","done":0,"total":1}]}"#,
    );
    assert!(!fx.start().contains("Yesterday"));
    std::fs::remove_dir_all(fx.p("run/yesterday-shown")).unwrap();
    daylog(&fx, "2020-01-02", "not json");
    fx.c.source = "resume".into();
    assert!(!fx.start().contains("Yesterday"));
    fx.c.source = "startup".into();
    fx.script.env("CLAUDE_CODE_ENTRYPOINT", "sdk-cli");
    assert!(!fx.start().contains("Yesterday"));
    fx.script.env("CLAUDE_CODE_ENTRYPOINT", "");
    fx.c.item = "ar-1".into();
    assert!(!fx.start().contains("Yesterday"));
    fx.c.item.clear();
    assert!(fx.start().contains("Yesterday (day-log 2020-01-01)"));
}

// -- the first prompt -----------------------------------------------------------------------

const PROMPT: &str = "make the waybar chip narrower";

#[test]
fn the_first_prompt_gets_its_lessons_logged_and_the_second_gets_nothing() {
    let mut fx = Fx::new("pf-first");
    fx.lessons_pick(PICK);
    let ctx = fx.prompt("s1", PROMPT);
    assert_eq!(ctx, "## Lessons for this work (1 matched on the first prompt)\n- 2026-10-01: **Waybar chips cost width.** A new chip costs 54 px.");
    assert_eq!(fx.script.count("lessons log toolrepo"), 1);
    assert!(fx
        .script
        .log()
        .iter()
        .any(|l| l.starts_with("lessons pick -n 3 --matched") && l.ends_with(PROMPT)));
    assert_eq!(fx.prompt("s1", PROMPT), "");
}

#[test]
fn a_prompt_under_three_words_does_not_count_and_a_bad_session_id_writes_nothing() {
    let mut fx = Fx::new("pf-short");
    fx.lessons_pick(PICK);
    assert_eq!(fx.prompt("s1", "continue please"), "");
    assert!(!fx.p("run/lessons-shown/s1.done").exists());
    assert_eq!(fx.prompt("../evil", PROMPT), "");
    assert!(!fx.p("run/lessons-shown").exists());
    assert!(!fx.prompt("s1", PROMPT).is_empty());
}

#[test]
fn what_turn_one_showed_is_left_out_and_all_of_it_shown_adds_nothing() {
    let mut fx = Fx::new("pf-seen");
    std::fs::create_dir_all(fx.p("run/lessons-shown")).unwrap();
    write(&fx.p("run/lessons-shown/s1"), "- seen one\n");
    fx.lessons_pick("## Lessons\n- seen one\n- new one\n");
    assert_eq!(
        fx.prompt("s1", PROMPT),
        "## Lessons for this work (1 matched on the first prompt)\n- new one"
    );
    assert!(!fx.p("run/lessons-shown/s1").exists());
    write(&fx.p("run/lessons-shown/s2"), "- seen one\n- new one\n");
    assert_eq!(fx.prompt("s2", PROMPT), "");
}

#[test]
fn a_dispatched_first_prompt_matches_its_item_title_and_a_miss_retries_once() {
    let mut fx = Fx::new("pf-firstitem");
    fx.c.item = "ar-7".into();
    fx.script.on("agent-queue show", 75, "", "");
    fx.script
        .ok("agent-queue show", r#"{"title":"p P1: shrink the chip"}"#);
    fx.lessons_pick(PICK);
    assert_eq!(fx.prompt("s1", PROMPT), "");
    assert!(fx.p("run/lessons-shown/s1.retry").exists());
    assert!(!fx.p("run/lessons-shown/s1.done").exists());
    let ctx = fx.prompt("s1", PROMPT);
    assert!(
        ctx.starts_with("## Lessons for this work (1 matched on its queue item's title)"),
        "{ctx}"
    );
    assert!(fx
        .script
        .log()
        .iter()
        .any(|l| l.ends_with("--matched ".to_string().as_str()) || l.ends_with("shrink the chip")));
    assert_eq!(fx.script.count("sessions plans"), 0);
}

#[test]
fn a_prompt_past_the_argument_limit_is_cut_to_2000_chars() {
    let mut fx = Fx::new("pf-long");
    let long = format!("{PROMPT} {}", "x".repeat(5000));
    fx.prompt("s1", &long);
    let line = fx
        .script
        .log()
        .into_iter()
        .find(|l| l.starts_with("lessons pick"))
        .unwrap();
    let q = line.rsplit(".md ").next().unwrap();
    assert_eq!(q.chars().count(), 2000);
}

#[test]
fn the_first_prompt_gets_the_plans_whose_titles_match_it() {
    let mut fx = Fx::new("pf-plans");
    fx.script.ok(
        "sessions plans --brief --days 14 -n 3",
        "- board-cleanup.md: 3/4 phases\n",
    );
    let ctx = fx.prompt("s1", PROMPT);
    assert!(
        ctx.starts_with("## Plans whose titles match the first prompt"),
        "{ctx}"
    );
    assert!(ctx.ends_with("- board-cleanup.md: 3/4 phases"));
}

const CONF: &str =
    "# tuning\nMIN_SCORE=15\nQUERY_WORDS=3\nMAX_PAGES=2\nSUMMARY_CHARS=20\nTIMEOUT_S=1";

#[test]
fn the_first_prompt_names_up_to_two_hub_pages_core_and_its_own_with_summaries() {
    let mut fx = Fx::new("pf-hub");
    write(&fx.p("hint.conf"), CONF);
    fx.script.env(
        "KNOWLEDGE_HINT_CONF",
        &fx.p("hint.conf").display().to_string(),
    );
    fx.script.ok(
        "knowledge search --json -n 20 -- make the waybar",
        r#"[{"name":"core/waybar","score":30},{"name":"core/waybar","score":29},{"name":"projects/other/x","score":40},{"name":"health/y","score":40},{"name":"projects/toolrepo/chips","score":20},{"name":"core/low","score":10},{"name":"core/third","score":18}]"#,
    );
    fx.script.ok(
        "knowledge list core --json",
        r#"[{"name":"core/waybar","summary":"The bar,  its chips and\nwidths, all of them"}]"#,
    );
    fx.script.on("knowledge list projects/toolrepo", 1, "", "");
    let ctx = fx.prompt("s1", PROMPT);
    assert_eq!(ctx, "Hub page for this work: `kblab knowledge show core/waybar`: The bar, its chips...\nHub page for this work: `kblab knowledge show projects/toolrepo/chips`");
}

#[test]
fn a_failed_search_or_a_bad_conf_names_no_hub_page() {
    let mut fx = Fx::new("pf-hubfail");
    write(
        &fx.p("hint.conf"),
        &CONF.replace("MAX_PAGES=2", "MAX_PAGES=two"),
    );
    fx.script.env(
        "KNOWLEDGE_HINT_CONF",
        &fx.p("hint.conf").display().to_string(),
    );
    assert_eq!(fx.prompt("s1", PROMPT), "");
    assert_eq!(fx.script.count("kblab"), 0);
    write(&fx.p("hint.conf"), CONF);
    fx.script.on("knowledge search", 124, "", "");
    assert_eq!(fx.prompt("s2", PROMPT), "");
}
