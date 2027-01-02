//! A pass's rows (`fleet-sessions store collect`): one per session the local
//! agent-panel, the park ledgers and every worker's panel name, then the pass's NIGHTLY, CHECKOUT
//! and SHARED rows. The sources are read once into the pass cache (`sources`): the queue (`qall`,
//! indexed for each row's slice, `QueueIndex::row`), its live items, held asks, handed doc+ask items and
//! item lines, the local panel and its restored panes, the PR store's checks. The rows are built in
//! `ROW_SHARDS` shards at once, each taking the next line as it frees up, so a slow row holds one
//! shard, and printed in line order. A row's own steps: `row`.
//!
//! With FLEET_SESSIONS_PROFILE set, each step appends `<step>\t<wall ms>\t<cpu ms>` there, as the
//! bash `prof` does: the pass's steps with this process's CPU and its reaped children's, a row's
//! with its shard thread's own, `remote@<host>` with each peer's (remote.rs).

mod reads;
pub(super) use reads::text_of;
mod remote;
mod row;

use super::bucket::Rule;
use super::health::Rules;
use super::pass::Pass;
use super::row::AskPass;
use super::{facts, fills, git, gitfacts, rows};
use crate::queue;
use crate::shepherd::marks::Ledger;
use fleet_base::clock;
use fleet_base::json::{self, truthy_text, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::Instant;

/// How many rows a pass builds at once. One at a time, a pass of 88 to 137 rows ran
/// fleet-state.service past its 120 s timeout on 2026-12-07 (ar-646).
const ROW_SHARDS: usize = 4; // mechanism: how a pass fits its unit's timeout, not a policy
/// Days of done queue items read to see that a session's item moved on.
const ITEM_DAYS: i64 = 7; // mechanism: how far back a pass looks, not a policy
/// One test failing on this many branches within this many minutes is a SHARED row: a shared cause
/// (the base, a runner, a flaky test), not any one branch's work. 3 in 2h hit about 4 tests a day
/// in the week to 2026-11-06.
const SHARED_RED_BRANCHES: usize = 3; // mechanism: with the window, measured above
const SHARED_RED_MIN: i64 = 120; // mechanism: with the branches, measured above

/// What a pass reads beside its `Pass`: the settings (Conf::collect).
pub struct Cfg<'a> {
    pub pass: Pass<'a>,
    pub rules: Rules<'a>,
    pub rule: Rule,
    pub ledger: Ledger<'a>,
    /// Not empty: a close --self pass builds only the row that names it, and no other rows.
    pub close_self: &'a str,
    /// FLEET_TIME_USE_CONF.
    pub conf: &'a str,
    /// BUCKET_FINISHED.
    pub finished: &'a str,
    /// STORE_TOPS.
    pub tops: &'a str,
    /// KINDS, the item kinds file.
    pub kinds: &'a str,
    /// FLEET_QUEUE_GATES.
    pub gates: &'a str,
    /// ASK_ROOT.
    pub asks: &'a str,
    /// PLANS_STORE.
    pub plans: &'a str,
    /// EDIT_TOOLS_RE.
    pub edit_re: &'a str,
    /// FLEET_GATE_LOGS.
    pub logs: &'a str,
    /// fleet-assess.
    pub assess: &'a str,
    /// agent-panel.
    pub panel: &'a str,
    /// PARKED_DIR.
    pub parked: &'a str,
    /// The two checkouts stow deploys (PUB, PRIV).
    pub checkouts: [&'a str; 2],
    /// hosts.rs's PANEL_SECS, the worker walk's.
    pub panel_secs: &'a str,
    /// FLEET_SHARED_RED_OWN.
    pub shared_own: &'a str,
    /// TEST_FAILURES and POOL_FAILURES.
    pub failures: [&'a str; 2],
}

/// The pass's rows, each a line on `out`.
pub fn run(cfg: &Cfg, out: &mut dyn Write) -> Result<(), String> {
    let prof = Prof::from_env();
    let p = &cfg.pass;
    let now = clock::now();
    let src = prof.step("sources", Cpu::Process, || sources(cfg, now))?;
    write(p, "heavy", &facts::heavy_panes(cfg.assess))?;
    let home = fleet_base::var("HOME");
    match facts::pending_asks(Path::new(cfg.asks), now as u64) {
        Some(text) => write(p, "pending", &text)?,
        None => {
            write(p, "pending", "")?;
            p.unreadable("agent-ask");
            append(&p.file("blind"), "*")?;
        }
    }
    let ctx = row::Ctx {
        cfg,
        queue: &src.queue,
        items: &src.items,
        panel: &src.panel_rows,
        off: &src.off,
        asks: AskPass::read(Path::new(p.cache)),
        consent: crate::ask::consent::waiting(Path::new(cfg.asks)),
        qblind: src.qblind,
        now,
        home: &home,
        host: crate::hosts::this_host(),
    };
    let built = prof.step("rows", Cpu::Process, || shards(&ctx, &src.panel, &prof))?;
    for r in built {
        out.write_all(r.as_bytes())
            .and_then(|()| out.write_all(b"\n"))
            .map_err(|e| format!("collect: {e}"))?;
    }
    if !cfg.close_self.is_empty() {
        return Ok(());
    }
    let mut emit = |lines: Vec<String>| -> Result<(), String> {
        lines
            .iter()
            .try_for_each(|l| writeln!(out, "{l}"))
            .map_err(|e| format!("collect: {e}"))
    };
    emit(prof.step("main_rows", Cpu::Process, || main_rows(cfg, src.qblind))?)?;
    emit(prof.step("checkout_rows", Cpu::Process, || {
        checkout_rows(cfg, &src.off)
    }))?;
    emit(prof.step("shared_rows", Cpu::Process, || shared_rows(cfg)))?;
    Ok(())
}

/// What `sources` read for the rows.
struct Sources {
    queue: QueueIndex,
    /// `<slug>\t<project>: <slug>` per item dispatch started in a tmux session (dispatch_tag).
    items: String,
    /// The local agent-panel's output, its trailing newlines dropped.
    panel: String,
    /// Its rows, parsed.
    panel_rows: Vec<Value>,
    /// The deployed checkouts off their default branch.
    off: Vec<String>,
    /// The queue read failed: every row's item is unknown.
    qblind: bool,
}

/// The pass's one read of the queue and the panel, written to the cache the rows and the tick read.
fn sources(cfg: &Cfg, now: i64) -> Result<Sources, String> {
    let p = &cfg.pass;
    let off = gitfacts::off_default_checkouts(p, &cfg.checkouts);
    // A week of done items too: a session whose item finished, was requeued or moved to another
    // session has to see that, or it reads as never started (ar-343). A failed read (the queue
    // refuses when its lock stays busy past LOCK_WAIT) is not "no items": every row
    // reads its item through row_asks, so each row is blind (ar-2839).
    let since = clock::local_day(now - ITEM_DAYS * 86400);
    let qall_path = p.file("qall");
    let qblind = !queue_read(&qall_path, &since);
    if qblind {
        p.unreadable("agent-queue");
    }
    let qall = reads::text_of(&qall_path);
    let all = json::values(&qall);
    let queue = QueueIndex::index(&all);
    fills::prs_prefetch(p);
    let live: Vec<&Value> = all
        .iter()
        .filter(|v| v.at("state").as_str() != Some("done"))
        .collect();
    write_lines(p, "qlive", live.iter().map(|v| v.to_json()))?;
    write_lines(p, "qhand", handed_doc_asks(cfg.kinds, &all))?;
    write_lines(p, "qheld", live.iter().flat_map(|v| held_asks(v)))?;
    write_lines(p, "qitems", all.iter().map(item_line))?;
    let items = live
        .iter()
        .filter(|v| v.at("state").as_str() != Some("queued"))
        .filter(|v| v.at("session").as_str().is_some_and(|s| s.contains(':')))
        .map(|v| {
            let slug = v.at("slug").text();
            let short: String = slug.chars().take(60).collect();
            format!("{slug}\t{}: {short}", v.at("project").text())
        })
        .collect::<Vec<_>>()
        .join("\n");
    let panel = facts::vacated_lines(&panel_read(p, cfg.panel)?);
    write(p, "panel", &format!("{panel}\n"))?;
    write(p, "restored", &facts::restored_panes(&format!("{panel}\n")))?;
    let panel_rows = json::values(&panel);
    Ok(Sources {
        queue,
        items,
        panel,
        panel_rows,
        off,
        qblind,
    })
}

/// The queue's `list --state all --since <day>` into `to`, left empty when the read fails; false then.
fn queue_read(to: &Path, since: &str) -> bool {
    let items = queue::TOOL
        .call(&["list", "--json", "--state", "all", "--since", since])
        .run();
    let read = items.rc == 0;
    std::fs::write(to, if read { &items.out } else { "" }).is_ok() && read
}

/// The local agent-panel's rows. Every harness (claude, codex, opencode, agy) is a row, its session
/// id as session_id, so item_of (row.rs) joins it by sessions, like a Claude. A read that failed
/// says so in `unreadable` and marks the pass blind (`*` when it printed nothing; exit 3 with rows
/// is a gap, `+`, like a worker's), so tick never logs a blink as a change; the rows it printed
/// are kept.
fn panel_read(p: &Pass, panel: &str) -> Result<String, String> {
    let (rc, rows) = fleet_base::code_and_out(
        Command::new(panel)
            .args(["list", "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    let rows = rows.trim_end_matches('\n').to_string();
    if rc != 0 {
        p.unreadable("agent-panel");
        append(
            &p.file("blind"),
            if rc == 3 && !rows.is_empty() {
                "+"
            } else {
                "*"
            },
        )?;
    }
    Ok(rows)
}

/// `truthy_text`, `-` for empty.
fn text_or_dash(v: &Value) -> String {
    match truthy_text(v) {
        s if s.is_empty() => "-".into(),
        s => s,
    }
}

/// The items of a doc+ask kind that filed their report and ask (items.rs handoff_of): read once,
/// not per row. None when the kinds file cannot be read.
fn handed_doc_asks(kinds: &str, all: &[Value]) -> Vec<String> {
    let Some(k) = std::fs::read_to_string(kinds)
        .ok()
        .and_then(|t| json::parse(&t))
    else {
        return Vec::new();
    };
    let filed = |v: &Value| v.truthy() && v.as_str() != Some("");
    all.iter()
        .filter(|v| {
            let t = truthy_text(v.at("type"));
            !t.is_empty()
                && k.at(&t).at("exit").as_str() == Some("doc+ask")
                && filed(v.at("report"))
                && filed(v.at("ask"))
        })
        .map(Value::to_json)
        .collect()
}

/// The asks a live item holds through its `ask:<id>[=<option>]` tag, `<ask id>\t<its sessions>`
/// each. That item carries the ask on, so it is no longer an open question of the session it took
/// it from, whatever state the item reaches before the answer (ar-764); facts.rs handed_asks says
/// which sessions those are.
fn held_asks(v: &Value) -> Vec<String> {
    let sessions = truthy_text(v.at("sessions"));
    v.at("tags")
        .as_str()
        .unwrap_or("")
        .split_whitespace()
        .filter_map(crate::queue::gatetag::ask_id)
        .map(|id| format!("{id}\t{sessions}"))
        .collect()
}

/// item_of's line of one item: state, session, sessions, slug, finished epoch, PR number, outcome
/// (agent-queue stamps it on every close) and host, tab-separated and escaped as @tsv.
fn item_line(v: &Value) -> String {
    let finished = v
        .at("finished")
        .as_str()
        .filter(|s| s.len() == 20 && s.ends_with('Z'))
        .and_then(clock::iso_epoch)
        .unwrap_or(0);
    let pr = truthy_text(v.at("pr"));
    let pr = pr.rsplit_once('#').map_or(pr.as_str(), |(_, n)| n);
    [
        v.at("state").text(),
        text_or_dash(v.at("session")),
        text_or_dash(v.at("sessions")),
        v.at("slug").text(),
        finished.to_string(),
        if pr.is_empty() { "-" } else { pr }.to_string(),
        text_or_dash(v.at("outcome")),
        text_or_dash(v.at("host")),
    ]
    .iter()
    .map(|f| json::tsv_escape(f))
    .collect::<Vec<_>>()
    .join("\t")
}

/// The pass's one queue read, indexed for the rows' slices. A row reads its slice, never the
/// whole queue: a week of items is 3,500 lines and 7.5 MB (ar-6918).
pub(super) struct QueueIndex {
    /// Each item's JSON, in queue order.
    lines: Vec<String>,
    /// Its `validate:` slug, empty for none.
    valid: Vec<String>,
    /// The indices of each slug.
    idx: HashMap<String, Vec<usize>>,
    /// The indices of every item not done.
    live: Vec<usize>,
}

impl QueueIndex {
    fn index(all: &[Value]) -> QueueIndex {
        let mut q = QueueIndex {
            lines: Vec::new(),
            valid: Vec::new(),
            idx: HashMap::new(),
            live: Vec::new(),
        };
        for (i, v) in all.iter().enumerate() {
            q.lines.push(v.to_json());
            q.valid.push(truthy_text(v.at("validate")));
            if truthy_text(v.at("state")) != "done" {
                q.live.push(i);
            }
            let slug = truthy_text(v.at("slug"));
            if !slug.is_empty() {
                q.idx.entry(slug).or_default().push(i);
            }
        }
        q
    }

    /// The queue lines a row's readers can join, in queue order, one a line: every item not done,
    /// every item of `slugs` (a comma list, `-` for none) and the item each of those names as its
    /// validate:. Each reader selects from these alone (a live state, an own slug, or the own item's
    /// validate item), so its first() picks what it would in the whole queue.
    pub(super) fn row(&self, slugs: &str) -> String {
        let mut pick = vec![false; self.lines.len()];
        for &i in &self.live {
            pick[i] = true;
        }
        let own = if slugs.is_empty() || slugs == "-" {
            ""
        } else {
            slugs
        };
        for s in own.split(',').filter(|s| !s.is_empty()) {
            for &i in self.idx.get(s).into_iter().flatten() {
                pick[i] = true;
                let v = &self.valid[i];
                if !v.is_empty() {
                    for &j in self.idx.get(v).into_iter().flatten() {
                        pick[j] = true;
                    }
                }
            }
        }
        let mut out = String::new();
        for (i, l) in self.lines.iter().enumerate() {
            if pick[i] {
                out.push_str(l);
                out.push('\n');
            }
        }
        out
    }
}

/// The rows of every line in `ROW_SHARDS` shards at once, in line order: the local panel's, then the
/// park ledgers' (parked_lines), then each worker's as its read ends (remote.rs). Each shard is a
/// `Pass` of its own `.k` suffix, which names its row's blind mark (`row::build`).
fn shards(ctx: &row::Ctx, panel: &str, prof: &Prof) -> Result<Vec<String>, String> {
    let cfg = ctx.cfg;
    let cache = Path::new(cfg.pass.cache);
    let mut walked = Ok(0);
    let work = |k: usize, next: &dyn Fn() -> Option<(usize, String)>| {
        let shard = format!(".{k}");
        let p = Pass {
            shard: &shard,
            ..cfg.pass
        };
        let real = reads::Real {
            p: &p,
            rules: &cfg.rules,
            rule: &cfg.rule,
            ledger: &cfg.ledger,
            conf: cfg.conf,
            tops: cfg.tops,
            reg: project_map::cached(),
            sentinel: crate::queue::redclose::sentinel_state(),
        };
        let mut out = Vec::new();
        while let Some((i, line)) = next() {
            if let Some(r) = guarded(|| row::build(ctx, &p, &real, &line, prof), &p, &line) {
                out.push((i, r));
            }
        }
        out
    };
    let rows = pool(ROW_SHARDS, work, |send| {
        // close --self reads one row: the others' git, gh and transcript reads cost a minute (54 rows).
        let mut send = |text: &str| {
            text.lines()
                .filter(|l| wanted(cfg.close_self, l))
                .for_each(&mut *send)
        };
        send(panel);
        let parked = prof.step("parked", Cpu::Thread, || {
            facts::parked_lines(&format!("{panel}\n"), Path::new(cfg.parked))
        });
        send(&parked);
        let t0 = Instant::now();
        let c0 = cpu_ms(Cpu::Thread);
        walked = remote::walk(cache, cfg.panel_secs, &mut send);
        let peers = *walked.as_ref().unwrap_or(&0);
        prof.line("remote", t0, cpu_ms(Cpu::Thread).saturating_sub(c0) + peers);
    });
    // A walk that fails costs the workers' rows, never the pass's own.
    if let Err(e) = walked {
        eprintln!("fleet-sessions: {e}");
    }
    Ok(rows)
}

/// Whether a pass builds the row of this panel `line`: every one, or with a `close_self` session only
/// the line that names it.
fn wanted(close_self: &str, line: &str) -> bool {
    close_self.is_empty() || line.contains(close_self)
}

/// `build`'s row, or None, its session blind, when it panics: one row's bad input costs that row,
/// which keeps its last cells (its id and `+` in `blind`, keep_blind's), never the pass's other
/// rows. The panic hook has already printed where it failed.
fn guarded(build: impl FnOnce() -> Option<String>, p: &Pass, line: &str) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(build)).unwrap_or_else(|_| {
        let sid =
            json::parse(line).map_or_else(|| "-".into(), |v| text_or_dash(v.at("session_id")));
        eprintln!(
            "fleet-sessions: the row of session {sid} failed to build, so it keeps its last cells"
        );
        note_or_say(&p.file("blind"), &format!("{sid}\n+"));
        None
    })
}

/// The lines `feed` sends, each a non-empty line numbered in send order, built on `n` threads at
/// once by `work(k, next)`: worker k (1..=n) takes the next line from `next` as it frees up, so a
/// slow line holds one worker, and returns what it built. The answer is in send order. `feed`
/// runs on the calling thread while the workers build, so a line is built as soon as it is sent.
fn pool<W>(n: usize, work: W, feed: impl FnOnce(&mut dyn FnMut(&str))) -> Vec<String>
where
    W: Fn(usize, &dyn Fn() -> Option<(usize, String)>) -> Vec<(usize, String)> + Sync,
{
    let (tx, rx) = mpsc::channel::<(usize, String)>();
    let rx = Mutex::new(rx);
    std::thread::scope(|s| {
        let workers: Vec<_> = (1..=n)
            .map(|k| {
                let (rx, work) = (&rx, &work);
                s.spawn(move || {
                    let next = || rx.lock().ok().and_then(|r| r.recv().ok());
                    work(k, &next)
                })
            })
            .collect();
        let mut i = 0;
        feed(&mut |line: &str| {
            if !line.is_empty() {
                let _ = tx.send((i, line.to_string()));
                i += 1;
            }
        });
        drop(tx);
        let mut rows: Vec<(usize, String)> = workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect();
        rows.sort_by_key(|(i, _)| *i);
        rows.into_iter().map(|(_, r)| r).collect()
    })
}

/// The pass's NIGHTLY rows (rows.rs main_rows, each rule and its why there: ar-151, ar-230,
/// ar-2467, ar-7198, ar-9632, ar-10615), their owners the sessions whose merge is a suspect
/// (CACHE/owners) and those running a nightly item for the repo. A failed queue read lost the item
/// owners, so each row's id goes to the pass's `blind` and the row keeps its last cells.
fn main_rows(cfg: &Cfg, qblind: bool) -> Result<Vec<String>, String> {
    let (p, l) = (&cfg.pass, &cfg.ledger);
    let dir = Path::new(p.cache);
    let read = |n: &str| reads::text_of(&dir.join(n));
    let reg = project_map::cached();
    let mut owners: Vec<String> = read("owners").lines().map(String::from).collect();
    owners.extend(rows::item_owners(&read("qlive"), |proj| {
        git::repo_slug(reg.as_ref()?.repo_path(proj)?, p.cache)
    }));
    let mut out = Vec::new();
    for r in rows::main_rows(&rows::Sources::read(dir, owners)) {
        if qblind {
            append(&p.file("blind"), &r.sid)?;
        }
        out.push(r.line(l.nudged(&r.sid, &r.fact), l.escalated(&r.sid, &r.fact)));
    }
    Ok(out)
}

/// One CHECKOUT row per deployed checkout off its default branch, born escalated, its fact the
/// HEAD, its actor from the ledger dir's `checkout-moves.tsv` (rows.rs, ar-185).
fn checkout_rows(cfg: &Cfg, off: &[String]) -> Vec<String> {
    let base = cfg.pass.base();
    let moves = cfg.ledger.dir.join(crate::shepherd::checkout::MOVES);
    off.iter()
        .map(|d| rows::Checkout::read(d, &base, &moves).line())
        .collect()
}

/// One SHARED row per test red on SHARED_RED_BRANCHES branches within SHARED_RED_MIN
/// minutes of the two failure ledgers, owned by the live sessions in the failing worktrees
/// (CACHE/cwds), none for a test FLEET_SHARED_RED_OWN names (rows.rs, ar-623, ar-2448, ar-7454).
/// Nothing when neither ledger changed within the window.
fn shared_rows(cfg: &Cfg) -> Vec<String> {
    // `find -mmin -MIN`: find rounds an age up to whole minutes, so fresh is at most MIN-1 of them.
    let fresh =
        |p: &Path| git::age_secs(p).is_some_and(|a| (a as i64) <= (SHARED_RED_MIN - 1) * 60);
    let files: Vec<&Path> = cfg
        .failures
        .iter()
        .map(Path::new)
        .filter(|p| p.is_file())
        .collect();
    if !files.iter().any(|p| fresh(p)) {
        return Vec::new();
    }
    let texts: Vec<String> = files.iter().map(|p| reads::text_of(p)).collect();
    let cwds = reads::text_of(&cfg.pass.file("cwds"));
    let sc = rows::SharedCfg {
        min: SHARED_RED_MIN,
        branches: SHARED_RED_BRANCHES,
        own: cfg.shared_own,
        now: clock::now(),
    };
    let l = &cfg.ledger;
    rows::shared_rows(&texts, &cwds, &sc)
        .iter()
        .map(|r| {
            let (sid, fact) = (r.sid(), r.fact());
            r.line(l.nudged(&sid, &fact), l.escalated(&sid, &fact))
        })
        .collect()
}

/// The pass file `name`, written whole, each line with its newline.
fn write_lines(p: &Pass, name: &str, it: impl IntoIterator<Item = String>) -> Result<(), String> {
    write(
        p,
        name,
        &it.into_iter().map(|l| l + "\n").collect::<String>(),
    )
}

/// The pass file `name`, written whole.
fn write(p: &Pass, name: &str, text: &str) -> Result<(), String> {
    let f = p.file(name);
    std::fs::write(&f, text).map_err(|e| format!("collect: {}: {e}", f.display()))
}

/// One line appended to the pass file `f`, in one write, so shards (and the remote walk beside
/// them) that append at once never interleave.
pub(super) fn append(f: &Path, line: &str) -> Result<(), String> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(f)
        .and_then(|mut o| o.write_all(format!("{line}\n").as_bytes()))
        .map_err(|e| format!("collect: {}: {e}", f.display()))
}

/// [`append`] for a caller that goes on without the line: a write that fails is said on stderr.
pub(super) fn note_or_say(f: &Path, line: &str) {
    if let Err(e) = append(f, line) {
        eprintln!("fleet-sessions: {e}");
    }
}

/// Whose CPU a step counts.
#[derive(Clone, Copy)]
pub(super) enum Cpu {
    /// This process's and its reaped children's: a pass step.
    Process,
    /// The calling thread's alone: a row's step, built on its shard's thread.
    Thread,
}

/// User plus sys ms of `who`, from its /proc stat: utime and stime (fields 14 and 15), and for the
/// process cutime and cstime (16 and 17), in clock ticks of 10 ms (USER_HZ, 100 on Linux). 0 when
/// the file cannot be read.
pub(super) fn cpu_ms(who: Cpu) -> u64 {
    let (path, fields): (&str, &[usize]) = match who {
        Cpu::Process => ("/proc/self/stat", &[14, 15, 16, 17]),
        Cpu::Thread => ("/proc/thread-self/stat", &[14, 15]),
    };
    let Ok(st) = std::fs::read_to_string(path) else {
        return 0;
    };
    // Fields 3 on follow the last ") ": the comm before it may hold a space.
    let rest = st.rsplit_once(") ").map_or("", |(_, r)| r);
    let f: Vec<&str> = rest.split_whitespace().collect();
    fields
        .iter()
        .filter_map(|n| f.get(n - 3)?.parse::<u64>().ok())
        .sum::<u64>()
        * 10
}

/// The profile file, when FLEET_SESSIONS_PROFILE names one. Why: the pass cost 66.7 s of CPU a
/// minute (ar-6797) and nothing said which step spent it (ar-7540).
pub(super) struct Prof(Option<PathBuf>);

impl Prof {
    pub(super) fn from_env() -> Prof {
        Prof(
            std::env::var_os("FLEET_SESSIONS_PROFILE")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
        )
    }

    /// `f`, its wall and `who`'s CPU appended as step `name`.
    pub(super) fn step<T>(&self, name: &str, who: Cpu, f: impl FnOnce() -> T) -> T {
        if self.0.is_none() {
            return f();
        }
        let (t0, c0) = (Instant::now(), cpu_ms(who));
        let out = f();
        self.line(name, t0, cpu_ms(who).saturating_sub(c0));
        out
    }

    /// The line of step `name`, started at `t0`, that spent `cpu` ms; a write that fails drops it.
    fn line(&self, name: &str, t0: Instant, cpu: u64) {
        let Some(p) = &self.0 else { return };
        let wall = t0.elapsed().as_millis();
        // lossy: a profile line, no state.
        let _ = append(p, &format!("{name}\t{wall}\t{cpu}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sessions::fills::tests::pass;
    use crate::sessions::landing;
    use fleet_base::test_util::{write, Scratch};

    /// A pass's settings with every optional source empty, its caches and ledger all in `dir`.
    pub(super) fn cfg<'a>(pass: Pass<'a>, dir: &'a Path) -> Cfg<'a> {
        Cfg {
            pass,
            rules: Rules {
                partial: "",
                stale_hours: 24.0,
                deploy_probes: "",
            },
            rule: Rule {
                idle_min: 30,
                stale_min: 60,
                hung: String::new(),
                ended: String::new(),
            },
            ledger: Ledger {
                dir,
                closed: dir,
                nudges: dir,
                labels: dir,
                state: dir,
            },
            close_self: "",
            conf: "",
            finished: "",
            tops: "",
            kinds: "",
            gates: "",
            asks: "",
            plans: "",
            edit_re: "",
            logs: "",
            assess: "",
            panel: "",
            parked: "",
            checkouts: ["", ""],
            panel_secs: "",
            shared_own: "",
            failures: ["", ""],
        }
    }

    fn queue(lines: &[&str]) -> QueueIndex {
        let all: Vec<Value> = lines.iter().filter_map(|l| json::parse(l)).collect();
        QueueIndex::index(&all)
    }

    fn slugs(rows: &str) -> String {
        rows.lines()
            .filter_map(json::parse)
            .map(|v| v.at("slug").text())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// ar-6918: 2026-11-30 a week of items was 7.5 MB, and each of 60 rows passed it into ten jq
    /// calls: the tick took 275 s. A row reads the live items, its own and their validate items, in
    /// queue order, and each reader picks in that slice what it would in the whole queue.
    #[test]
    fn a_row_reads_the_live_items_its_own_and_their_validate_items_in_queue_order() {
        let q = queue(&[
            r#"{"slug":"old","state":"done"}"#,
            r#"{"slug":"a","state":"done","validate":"validate-a-1"}"#,
            r#"{"slug":"live","state":"running"}"#,
            r#"{"slug":"validate-a-1","state":"done","verdict":"fail","verdict_head":"abc"}"#,
            r#"{"slug":"a","state":"done","project":"other"}"#,
            r#"{"slug":"b","state":"queued"}"#,
            r#"{"slug":"c","state":"done","validate":"gone"}"#,
        ]);
        assert_eq!(slugs(&q.row("-")), "live b");
        assert_eq!(slugs(&q.row("")), "live b");
        assert_eq!(slugs(&q.row("a")), "a live validate-a-1 a b");
        // A validate slug with no item, an empty slug and an unknown one add nothing.
        assert_eq!(slugs(&q.row(",c,zz")), "live b c");
        let base = git::Base {
            cache: "",
            main_cache: "",
            ttl: 0,
        };
        let pr = landing::OpenPr {
            g: "1",
            state: "OPEN",
            xr: "-",
            gd: "-",
            ci: "PASS",
            pr: "9",
            oid: "abc",
            chain: "",
            islugs: "a",
            consent: "-",
            base_reds: &[],
        };
        let wait = landing::pr_wait(&q.row("a"), &pr, "", &base, std::path::Path::new("/none"));
        assert_eq!(wait, "failed validate-a-1");
    }

    #[test]
    fn an_item_line_reads_as_item_of_does() {
        let v = json::parse(
            r#"{"state":"done","session":"","slug":"s","finished":"2026-12-21T00:00:00Z","pr":"o/r#12","host":null}"#,
        )
        .unwrap();
        let want = format!(
            "done\t-\t-\ts\t{}\t12\t-\t-",
            clock::iso_epoch("2026-12-21T00:00:00Z").unwrap()
        );
        assert_eq!(item_line(&v), want);
        let v = json::parse(r#"{"state":"queued","slug":"t","finished":"soon","pr":5}"#).unwrap();
        assert_eq!(item_line(&v), "queued\t-\t-\tt\t0\t5\t-\t-");
    }

    #[test]
    fn a_row_that_panics_costs_its_own_row_and_keeps_its_last_cells() {
        let dir = fleet_base::test_util::Scratch::new("collect-guarded");
        let cache = dir.0.to_string_lossy().into_owned();
        let p = crate::sessions::fills::tests::pass(&cache, "");
        let blind = dir.0.join("blind");
        let line = r#"{"session_id":"s1"}"#;
        assert_eq!(
            guarded(|| Some("row".into()), &p, line).as_deref(),
            Some("row")
        );
        assert!(!blind.exists(), "a row that builds marks nothing");
        assert_eq!(guarded(|| panic!("bad input"), &p, line), None);
        assert_eq!(std::fs::read_to_string(&blind).unwrap(), "s1\n+\n");
    }

    /// ar-646 (why: ROW_SHARDS). Lines 0 and 1 meet at a barrier: each waits for the other,
    /// so they meet only when two lines are built at once. The answer keeps the send order however
    /// the workers finish, and each worker's lines carry its own number.
    #[test]
    fn a_pool_builds_its_lines_at_once_and_answers_in_send_order() {
        let meet = std::sync::Barrier::new(2);
        let work = |k: usize, next: &dyn Fn() -> Option<(usize, String)>| {
            let mut out = Vec::new();
            while let Some((i, line)) = next() {
                if i < 2 {
                    meet.wait();
                }
                out.push((i, format!("{line}@{k}")));
            }
            out
        };
        let rows = pool(3, work, |send| {
            send("a");
            send("");
            send("b");
            send("c");
            send("");
            send("d");
        });
        let lines: Vec<&str> = rows.iter().map(|r| r.split('@').next().unwrap()).collect();
        assert_eq!(lines, ["a", "b", "c", "d"]);
        let ks: std::collections::HashSet<&str> = rows[..2]
            .iter()
            .map(|r| r.split('@').nth(1).unwrap())
            .collect();
        assert_eq!(
            ks.len(),
            2,
            "lines 0 and 1 were built by two workers: {rows:?}"
        );
        // One worker builds every line, in order.
        let one = pool(
            1,
            |k, next: &dyn Fn() -> Option<(usize, String)>| {
                std::iter::from_fn(next)
                    .map(|(i, l)| (i, format!("{l}@{k}")))
                    .collect()
            },
            |send| ["x", "y", "z"].iter().for_each(|l| send(l)),
        );
        assert_eq!(one, ["x@1", "y@1", "z@1"]);
    }

    #[test]
    fn a_held_ask_is_its_id_without_the_option() {
        let v =
            json::parse(r#"{"tags":" x ask:a1=yes ask:b2 #size/s","sessions":"hub:1"}"#).unwrap();
        assert_eq!(held_asks(&v), ["a1\thub:1", "b2\thub:1"]);
    }

    #[test]
    fn a_close_self_pass_builds_only_the_line_that_names_its_session() {
        assert!(wanted("", "any line"));
        assert!(wanted("s1", r#"{"session_id":"s1"}"#));
        assert!(!wanted("s1", r#"{"session_id":"s2"}"#));
    }

    #[test]
    fn a_doc_ask_item_is_handed_off_once_both_its_report_and_its_ask_are_filed() {
        let s = Scratch::new("collect-doc-asks");
        let kinds = s.0.join("kinds.json");
        write(
            &kinds,
            r#"{"research":{"exit":"doc+ask"},"code":{"exit":"pr"}}"#,
        );
        let all: Vec<Value> = [
            r#"{"slug":"both","type":"research","report":"r.md","ask":"a1"}"#,
            r#"{"slug":"no-ask","type":"research","report":"r.md","ask":""}"#,
            r#"{"slug":"no-report","type":"research","ask":"a1"}"#,
            r#"{"slug":"other-kind","type":"code","report":"r.md","ask":"a1"}"#,
            r#"{"slug":"no-kind","report":"r.md","ask":"a1"}"#,
        ]
        .iter()
        .filter_map(|l| json::parse(l))
        .collect();
        assert_eq!(all.len(), 5);
        let got = handed_doc_asks(&kinds.to_string_lossy(), &all);
        assert_eq!(slugs(&got.join("\n")), "both");
        // no kinds file hands nothing off
        assert!(handed_doc_asks(&s.0.join("none").to_string_lossy(), &all).is_empty());
    }

    #[test]
    fn a_shared_red_is_read_only_from_a_failure_ledger_that_changed_within_the_window() {
        let s = Scratch::new("collect-shared");
        let dir = s.0.to_string_lossy().into_owned();
        let file = s.0.join("failures.tsv");
        let at = clock::now() - 60;
        let text: String = ["b1", "b2", "b3"]
            .iter()
            .map(|b| format!("{at}\t/w/{b}\t{b}\tT\n"))
            .collect();
        write(&file, &text);
        let path = file.to_string_lossy().into_owned();
        let c = Cfg {
            failures: [&path, ""],
            ..cfg(pass(&dir, ""), &s.0)
        };
        let rows = shared_rows(&c);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].contains("T red on 3 branches"), "{rows:?}");
        // the same lines in a file untouched for longer than the window are not read
        let old = std::time::SystemTime::now()
            - std::time::Duration::from_secs(SHARED_RED_MIN as u64 * 60);
        let ledger = std::fs::File::options().write(true).open(&file).unwrap();
        ledger.set_modified(old).unwrap();
        assert!(shared_rows(&c).is_empty());
    }
}
