mod items;
mod rows_memo;

use super::*;
use std::cell::RefCell;

/// Serves canned output per verb and records every argv.
#[derive(Default)]
struct Fake {
    list: Option<&'static str>,
    stats: Option<&'static str>,
    calls: RefCell<Vec<String>>,
}

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.calls.borrow_mut().push(argv.join(" "));
        let out = match argv.get(1).map(String::as_str) {
            Some("list") => self.list,
            Some("stats") => self.stats,
            _ => Some(""),
        };
        out.map(String::from)
            .ok_or_else(|| "agent-queue: no".into())
    }
}

const LIST: &str = concat!(
    r#"{"slug":"w","project":"game","mode":"plan","priority":"high","from":"human","agent":"claude","queued":"2026-11-03T10:00:00Z","session":"lab:game-agent-2","state":"waiting","file":"/q/waiting/w.md","task":"Pick a side\nthen more"}"#,
    "\n",
    "not json\n",
    r#"{"slug":"q","project":"dotfiles","mode":"oneshot","priority":"high","tags":"night at:02:30","after":"w","queued":"2026-11-03T11:00:00Z","state":"queued","task":"later","hold":"after w"}"#,
    "\n",
    r#"{"slug":"nostate","task":"x"}"#,
    "\n",
    r#"{"slug":"d","project":"game","priority":"low","state":"done","status":"cancelled","finished":"2026-11-03T12:00:00Z","pr":"812","task":"t"}"#,
    "\n",
);

fn add_of(project: &str, mode: &str, priority: &str, tags: &str, task: &str) -> Add {
    Add {
        project: project.into(),
        mode: mode.into(),
        priority: priority.into(),
        tags: tags.into(),
        item_text: task.into(),
        ..Add::default()
    }
}

/// A `list --state all --since 2026-11-16` made of every kind: active items, done ones on
/// three days, and one done item with no `file`.
const SNAPSHOT: &str = concat!(
    r#"{"slug":"r","state":"running","file":"/q/running/r.md"}"#,
    "\n",
    r#"{"slug":"q","state":"queued","file":"/q/queued/q.md"}"#,
    "\n",
    r#"{"slug":"d22","state":"done","file":"/q/done/2026-11-22/a-d22.md"}"#,
    "\n",
    r#"{"slug":"d21","state":"done","file":"/q/done/2026-11-21/a-d21.md"}"#,
    "\n",
    r#"{"slug":"d16","state":"done","file":"/q/done/2026-11-16/a-d16.md"}"#,
    "\n",
    r#"{"slug":"nofile","state":"done","finished":"2026-11-22T01:02:03Z"}"#,
);

fn slugs(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.slug.as_str()).collect()
}

const SUGGEST: &str = concat!(
    r##"{"profile":"bnb","project":"shape-city","stage":"beta","owner":"agent","key":"bar-17","text":"- [ ] fix the jump arc #high #size/s <!-- id:bar-17 -->","repo":"/r","prio":1,"priority":"high","tier":2,"line":"f508","worker":"requested","wrank":0,"due":0,"due_in":0,"age":5,"why":"due today, #high, beta","auto":true,"area":"","verdict":"dispatch","held":false}"##,
    "\n",
    "not json\n",
    r##"{"profile":"personal","project":"trader","stage":"alpha","owner":"human","key":"backtest report","text":"- [ ] backtest report","why":"#high, alpha, 9d old","auto":false,"verdict":"unjudged","held":true,"area":"unity"}"##,
    "\n",
);

fn timed(json: &str) -> Timing {
    parse(json)[0].timing(at("2026-11-06T12:00:00Z"))
}

fn table() -> Queue {
    Queue {
        items: parse(concat!(
            r#"{"slug":"a","state":"running","project":"dotfiles","type":"fix","size":"s","account":"k1","started":"2026-11-06T11:00:00Z","task":"fix(hub): sort the queue"}"#,
            "\n",
            r#"{"slug":"b","state":"queued","project":"playground","type":"feat","queued":"2026-11-06T09:00:00Z","task":"feat(ci): nightly table"}"#,
            "\n",
            r#"{"slug":"c","state":"done","project":"dotfiles","type":"feat","size":"m","account":"k2","started":"2026-11-06T08:00:00Z","finished":"2026-11-06T10:00:00Z","task":"feat(hub): timing"}"#,
            "\n",
            r#"{"slug":"d","state":"queued","tags":"ask:x1","project":"dotfiles","type":"fix","started":"2026-11-06T10:00:00Z","task":"fix(ask): pick one"}"#,
        )),
        ..Queue::default()
    }
}

/// Four running items and two on a PR, each a case of the state cell.
fn stuck_queue() -> Queue {
    let item = |slug: &str, state: &str, extra: &str| {
        format!(
            r#"{{"slug":"{slug}","state":"{state}","started":"2026-11-06T10:00:00Z","task":"t {slug}"{extra}}}"#
        )
    };
    let items = [
        item("ok", "running", ""),
        item("stuck", "running", ""),
        item("gone", "running", r#","session":"lab:x-agent-1""#),
        item("fresh", "running", "").replace("10:00", "11:55"),
        item(
            "red",
            "review",
            r#","fix_human":"abc","fix_tries":"2 abc","note":"PR #7 red after 2 fix-ci tries""#,
        ),
        item(
            "green",
            "review",
            r#","fix_human":"abc land","pr_owner":"land""#,
        ),
        item(
            "landing",
            "review",
            r#","fix_human":"abc fix","pr_owner":"land""#,
        ),
        item(
            "handed",
            "review",
            r#","fix_human":"abc fix land","pr_owner":"land""#,
        ),
        item("plain", "review", ""),
    ]
    .join("\n");
    let health = |bucket: &str| Health {
        bucket: bucket.into(),
        idle_min: Some(42),
        reason: crate::display::Shown::note("PR #7 CI red"),
        target: "lab/x-agent-3:1".into(),
        ci: Some("FAIL".into()),
    };
    Queue {
        items: parse(&items),
        sessions: Some(HashMap::from([
            ("ok".to_string(), health("WORKING")),
            ("stuck".to_string(), health("STALLED")),
        ])),
        ..Queue::default()
    }
}

/// A store and a board root on disk (`root/queue/{queued,..}`, `root/boards/<project>`), a
/// runner that counts what it runs, and the `Memo` over them.
struct Rig {
    root: PathBuf,
    memo: Memo,
    runs: std::sync::atomic::AtomicUsize,
    fail: std::sync::atomic::AtomicBool,
    with_memo: bool,
    /// Offer itself as `Runner::shared`, so the memo reads its two lists on two threads.
    shared: bool,
}

impl Rig {
    fn new(tag: &str, with_memo: bool) -> Rig {
        let root = std::env::temp_dir().join(format!("hubcore-memo-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in [
            "queue/queued",
            "queue/running",
            "queue/review",
            "queue/done",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::create_dir_all(root.join("boards/game")).unwrap();
        let memo = Memo::new(
            root.join("queue"),
            vec![root.join("boards")],
            Duration::from_secs(3600),
        );
        Rig {
            root,
            memo,
            runs: Default::default(),
            fail: Default::default(),
            with_memo,
            shared: false,
        }
    }

    fn runs(&self) -> usize {
        self.runs.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A change in the store or on a board: a file written, its mtime moved, so a key made
    /// of mtimes sees it however fast the test runs.
    fn touch(&self, rel: &str, body: &str, secs: u64) {
        let p = self.root.join(rel);
        std::fs::write(&p, body).unwrap();
        let t = SystemTime::now() + Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(&p)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const ONE: &str = r#"{"slug":"q","project":"dotfiles","state":"queued","task":"t"}"#;
const STATS: &str = r#"{"since":"2026-11-21"}"#;

/// What the rig's agent-queue prints for `argv`, its done items' task `task`.
fn rig_answer(root: &Path, argv: &[String], task: &str) -> Result<String, String> {
    match argv.get(1).map(String::as_str) {
        // A done list: one item finished two days ago and one today, each under its day.
        Some("list") if argv.iter().any(|a| a == "done") => Ok([(2, "old"), (0, "new")]
            .map(|(n, slug)| {
                let file = root.join(format!("queue/done/{}/{slug}.md", days_ago(n)));
                serde_json::json!({"slug": slug, "state": "done", "task": task, "file": file})
                    .to_string()
            })
            .join("\n")),
        Some("list") => Ok(format!("{ONE}\n")),
        Some("stats") => Ok(STATS.into()),
        _ => Ok(String::new()),
    }
}

/// The memo's background runner over a rig's store: its done items' task reads `again`, so a
/// list shows which read it holds.
struct Again {
    root: PathBuf,
    runs: std::sync::atomic::AtomicUsize,
}

impl Runner for Again {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        rig_answer(&self.root, argv, "again")
    }
}

impl Runner for Rig {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("agent-queue: store unreadable".into());
        }
        rig_answer(&self.root, argv, "t")
    }

    fn memo(&self) -> Option<&Memo> {
        self.with_memo.then_some(&self.memo)
    }

    fn shared(&self) -> Option<&(dyn Runner + Sync)> {
        self.shared.then_some(self as &(dyn Runner + Sync))
    }
}

fn at(s: &str) -> chrono::DateTime<chrono::Utc> {
    stamp(s).unwrap()
}

#[test]
fn parsed_items_read_back_the_same_so_a_restart_can_load_them() {
    let items = parse(concat!(
        r#"{"slug":"a","state":"running","project":"dotfiles","type":"fix","title":"fix(agent-web): kept hot snapshots for home, the queue list, alerts, schedules and projects, so the first visitor after a restart is answered from memory (ar-8182)","started":"2026-11-06T11:00:00Z","task":"fix(hub): sort the queue"}"#,
        "\n",
        r#"{"slug":"b","state":"queued","project":"dotfiles","title":"why-are-load-times-jiggly-breeze P5: floors and kept reads","queued":"2026-11-06T09:00:00Z","task":"/one-shot the plan"}"#,
        "\n",
        r#"{"slug":"c","state":"done","project":"playground","finished":"2026-11-06T10:00:00Z","task":"Fix the nightly table at docs/ci/nightly.md, then land it.\nlog line"}"#,
    ));
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|i| !i.title.is_empty()));
    crate::assert_reads_back(&items);
}

#[test]
fn only_agent_queue_read_verbs_run_in_process() {
    let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(in_process(&argv(&["agent-queue", "cancel", "ar-1", "--why", "x"])).is_none());
    assert!(in_process(&argv(&["agent-queue", "show", "ar-1"])).is_none());
    assert!(in_process(&argv(&["agent-queue", "list"])).is_none());
    assert!(runs_in_process(&argv(&["agent-queue", "list", "--json"])));
    assert!(!runs_in_process(&argv(&["notes", "list", "--json"])));
    assert!(in_process(&argv(&["notes", "list", "--json"])).is_none());
    assert!(in_process(&[]).is_none());
    // A refusal comes back as the verb's words, with nothing spawned.
    let r = in_process(&argv(&["agent-queue", "list", "--json", "--bogus"]))
        .expect("list runs in process");
    assert_eq!(r, Err("agent-queue: unknown option: --bogus".to_string()));
}
