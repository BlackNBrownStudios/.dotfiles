//! One session's row: its agent-panel line read into the values the tail
//! takes, step by step, then handed to `tail::row_tail` as `Cells`. Each step is a profile step of
//! its own name, its CPU the shard thread's. The values keep the names of the bash locals they
//! were, and the rules each read applies live in the module it calls, with their whys.

use super::super::gitfacts::{self, dash, Checkout};
use super::super::handed::{self, Handed};
use super::super::health::{self, Activity};
use super::super::landing::{self, OpenPr, TrainWait};
use super::super::pass::Pass;
use super::super::plan_items;
use super::super::proof::{self, Claim};
use super::super::row::{self, AskPass, AskRow, ItemRow, WaitRow};
use super::super::tail::{self, Cells, Tail, CELLS};
use super::super::{fills, git, items, own_prs, probes, runs, waits};
use super::reads::Real;
use super::{append, Cfg, Cpu, Prof, Queue};
use crate::json::{self, Value};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::Path;

/// What every row of a pass reads.
pub(super) struct Ctx<'a> {
    pub(super) cfg: &'a Cfg<'a>,
    pub(super) queue: &'a Queue,
    /// `<slug>\t<project>: <slug>` per item dispatch started (dispatch_tag).
    pub(super) items: &'a str,
    /// The local agent-panel's rows.
    pub(super) panel: &'a [Value],
    /// The deployed checkouts off their default branch.
    pub(super) off: &'a [String],
    pub(super) asks: AskPass,
    /// The queue read failed: each row's item is unknown.
    pub(super) qblind: bool,
    /// The pass's clock, one for every row.
    pub(super) now: i64,
    pub(super) home: &'a str,
    /// FLEET_HOST.
    pub(super) host: String,
}

/// The row of one agent-panel `line`, built on shard `p`; None for a line that is not JSON.
pub(super) fn build(ctx: &Ctx, p: &Pass, real: &Real, line: &str, prof: &Prof) -> Option<String> {
    let blind = p.file(&format!("blind_row{}", p.shard));
    let _ = std::fs::remove_file(&blind);
    let Some(v) = json::parse(line) else {
        let head: String = line.chars().take(80).collect();
        eprintln!("fleet-sessions: an agent-panel line is not JSON, so it has no row: {head}");
        return None;
    };
    let mut r = Row::new(ctx, p, line);
    macro_rules! step {
        ($name:literal, $f:ident) => {
            prof.step($name, Cpu::Thread, || r.$f())
        };
    }
    prof.step("fields", Cpu::Thread, || r.fields(&v));
    step!("waits", waits);
    step!("asks", asks);
    step!("item", item);
    r.chain_and_job();
    step!("git", git);
    step!("plan", plan);
    r.set("mine", health::own_slugs(r.v("item")).to_string());
    step!("plan_items", plan_items);
    step!("main", main);
    step!("activity", activity);
    r.bitem();
    step!("wait", wait);
    let out = prof.step("tail", Cpu::Thread, || r.tail(real));
    if blind.exists() {
        let _ = append(p, "blind", r.v("sid"));
    }
    Some(out)
}

/// A row being built: its values by bash name, the cells and the locals only its steps read.
struct Row<'a> {
    ctx: &'a Ctx<'a>,
    p: &'a Pass<'a>,
    line: &'a str,
    /// The row's slice of the queue (Queue::row), every queue reader's input.
    qrow: String,
    m: HashMap<&'static str, String>,
}

impl<'a> Row<'a> {
    fn new(ctx: &'a Ctx<'a>, p: &'a Pass<'a>, line: &'a str) -> Row<'a> {
        let mut m: HashMap<&'static str, String> =
            CELLS.iter().map(|k| (*k, String::new())).collect();
        for k in [
            "islug", "islugs", "irel", "irow", "iby", "carried", "landers", "icanary", "iat",
            "sjob", "whead", "xr", "dsp", "prun", "pwq", "red", "mh", "act_dir", "qwait", "qdepth",
            "qslot", "qrepo", "qpr", "qdir",
        ] {
            m.insert(k, "-".into());
        }
        m.insert("parkn", "0".into());
        m.insert("now", ctx.now.to_string());
        Row {
            ctx,
            p,
            line,
            qrow: String::new(),
            m,
        }
    }

    /// `$name`, empty when unset.
    fn v(&self, name: &str) -> &str {
        self.m.get(name).map_or("", String::as_str)
    }

    fn set(&mut self, name: &'static str, value: impl Into<String>) {
        self.m.insert(name, value.into());
    }

    /// Several values at once, in `names`' order.
    fn set_all(&mut self, names: &[&'static str], values: Vec<String>) {
        for (k, v) in names.iter().zip(values) {
            self.set(k, v);
        }
    }

    fn is(&self, name: &str, value: &str) -> bool {
        self.v(name) == value
    }

    fn local(&self) -> bool {
        self.is("host", "-")
    }

    /// An owned copy of `$name`, for a step that sets values from it.
    fn s(&self, name: &str) -> String {
        self.v(name).to_string()
    }

    /// The panel row's own fields and its transcript time-use. A number a source
    /// left empty or null is 0; a text cell the row's tab read takes is `-` when empty.
    fn fields(&mut self, v: &Value) {
        let s = |x: &Value| one_line(&truthy_text(x), &['\n', '\x1f']);
        let or_dash = |t: String| if t.is_empty() { "-".to_string() } else { t };
        let bit = |x: &Value| if x.truthy() { "1" } else { "0" }.to_string();
        let host_text = s(v.at("host"));
        let worker = !host_text.is_empty();
        let pane = truthy_text(v.at("pane"));
        let pane = one_line(pane.rsplit('/').next().unwrap_or(""), &['\n', '\x1f']);
        // A worker's session: its cwd, pid, plan file and panes are paths and ids on that machine,
        // so nothing here reads them (a worktree of the same name here is another session's). Its
        // row says what its agent-panel says; its PR is its queue item's.
        let planf = if worker {
            "-".to_string()
        } else {
            or_dash(s(v.at("plan_file")))
        };
        // wwait: a worker row's live processes, read on the worker (wp_wait); empty for a local
        // row, which reads /proc here.
        let wwait = match v.at("wait") {
            w @ Value::Obj(_) if worker => w.to_json(),
            _ => String::new(),
        };
        let wend = if worker {
            s(v.at("end"))
        } else {
            String::new()
        };
        self.set_all(
            &[
                "target", "pane", "status", "plan", "sid", "cwd", "since", "ctx", "planf",
                "started", "cpid", "host", "cwin", "shown", "mman", "wwait", "wend",
            ],
            vec![
                s(v.at("target")),
                pane,
                s(v.at("status")),
                bit(v.at("plan_mode")),
                s(v.at("session_id")),
                s(v.at("cwd")),
                num_text(v.at("idle_since")),
                num_text(v.at("context_tokens")),
                planf,
                or_dash(s(v.at("started_at"))),
                num_text(v.at("pid")),
                or_dash(host_text),
                num_text(v.at("context_window")),
                bit(v.at("attached")),
                bit(v.at("manual_mode")),
                wwait,
                wend,
            ],
        );
        let edited = match v.at("edited_files") {
            f if f.truthy() => f
                .items()
                .iter()
                .map(Value::text)
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        self.set("edited", edited.trim_end_matches('\n'));
        let text = |x: &Value| match truthy_text(x) {
            t if t.is_empty() => "-".to_string(),
            t => one_line(&t, &['\t', '\n']),
        };
        let min = |k: &str| or_zero(v.at("time_use").at(k));
        let joined = [
            text(v.at("transcript")),
            min("work_min"),
            min("jobs_min"),
            min("human_min"),
            min("parked_min"),
            or_zero(v.at("compactions")),
            text(v.at("summary")),
            text(v.at("doing")),
            text(v.at("said")),
            min("gate_min"),
            min("test_min"),
            text(v.at("open_job")),
            text(v.at("account")),
            text(v.at("model")),
            text(v.at("harness")),
        ]
        .join("\t");
        self.set_all(
            &[
                "transcript",
                "work",
                "jobs",
                "human",
                "parked",
                "compactions",
                "topic",
                "doing",
                "said",
                "gate",
                "test",
                "ojob",
                "acct",
                "mdl",
                "harn",
            ],
            read_ws(&joined, 15, &['\t']),
        );
        self.set("gd", self.s("cwd"));
    }

    /// The plan approval and open job (row.rs row_waits, where the rules and their
    /// whys live), an idle session's detached gate and the idle minutes its gate's logs reset
    /// (probes.rs detached_gate, gate_log_idle), the session's PRs and its idle minutes. The row's
    /// processes are read only when a wait needs them, from the pass's /proc snapshot (probes.rs
    /// Snap), or a worker's wait in their place.
    fn waits(&mut self) {
        let (cfg, p, now) = (self.ctx.cfg, self.p, self.ctx.now);
        let idle = (now - int(self.v("since"))) / 60;
        let snap = p.file("procs").to_string_lossy().into_owned();
        let panel = p.file("panel").to_string_lossy().into_owned();
        let (local, wwait, cwd, cpid) =
            (self.local(), self.v("wwait"), self.v("cwd"), self.v("cpid"));
        let (status, tx, target) = (self.v("status"), self.v("transcript"), self.v("target"));
        let r = WaitRow {
            plan: self.is("plan", "1"),
            status,
            doing: self.v("doing"),
            local,
            me: local && self.v("sid") == cfg.close_self,
            listed: !wwait.is_empty(),
            ojob: self.v("ojob"),
        };
        // A worker's row with no wait has no processes here: its cwd is a path on the worker.
        let found = OnceCell::new();
        let live = || {
            *found.get_or_init(|| {
                let procs = if local || !wwait.is_empty() {
                    probes::session_procs(&snap, cwd, cpid, wwait)
                } else {
                    Vec::new()
                };
                waits::live_wait(&procs, cfg.gates, cfg.conf)
            })
        };
        let w = row::row_waits(
            &r,
            live,
            || waits::watched_gate(tx, cfg.gates, Some(cwd).filter(|d| !d.is_empty())),
            || waits::self_wait(if cpid.is_empty() { "0" } else { cpid }),
        );
        let k = probes::Knobs {
            idle_min: cfg.rule.idle_min,
            logs: cfg.logs,
            conf: cfg.conf,
            panel: &panel,
            home: self.ctx.home,
            now,
        };
        let pr = probes::Row {
            local,
            status,
            ojob: &w.ojob,
            cwd,
            target,
            idle,
            tx,
            wait: wwait,
        };
        let detached = probes::detached_gate(&pr, &k, live);
        let ojob = detached.unwrap_or(&w.ojob).to_string();
        let pr = match detached {
            Some(_) => probes::Row {
                status: "detached",
                ojob: &ojob,
                ..pr
            },
            None => pr,
        };
        let bidle = probes::gate_log_idle(&pr, &k);
        let prs = own_prs::transcript_prs(p, tx);
        let tsess = target.split_once('/').map_or(target, |(_, t)| t);
        let tsess = tsess.rsplit_once(':').map_or(tsess, |(t, _)| t).to_string();
        let started = self.v("started");
        let age = if !started.is_empty() && started.bytes().all(|b| b.is_ascii_digit()) {
            ((now - int(started)) / 60).to_string()
        } else {
            "-".into()
        };
        let me = format!("{}:{tsess}", first_of(target, '/'));
        self.set_all(
            &[
                "plan", "inplan", "ojob", "dlive", "bidle", "idle", "prs", "tsess", "age", "me",
            ],
            vec![
                bit(w.plan),
                bit(w.inplan),
                ojob.clone(),
                detached.unwrap_or("").into(),
                bidle.to_string(),
                idle.to_string(),
                prs,
                tsess,
                age,
                me,
            ],
        );
    }

    /// The session's queue item, its own asks and a handed-off doc ask (row.rs
    /// row_asks). A pass whose queue read failed cannot say which item is the row's.
    fn asks(&mut self) {
        let (ctx, cfg) = (self.ctx, self.ctx.cfg);
        let r = AskRow {
            target: self.v("target"),
            pane: self.v("pane"),
            local: self.local(),
            sid: self.v("sid"),
            me: self.v("me"),
            started: self.v("started"),
        };
        let a = row::row_asks(&ctx.asks, &r, Path::new(cfg.asks), &ctx.host, ctx.home);
        let n = a.ids.len();
        self.set_all(
            &["item", "ownask", "askids", "asks", "hv", "parkn"],
            vec![
                a.item,
                a.own.to_string(),
                a.ids.join(","),
                n.to_string(),
                bit(a.heavy),
                a.parked.to_string(),
            ],
        );
        if ctx.qblind {
            self.p.blind_row();
        }
    }

    /// The queue item's board row and starter, the session's carried asks, its
    /// landers and canary, the landed PRs and where a moved item went (row.rs row_item). islugs
    /// keeps every item running here (own:a,b). It sets qrow, the row's slice of the queue, which
    /// every later queue reader takes.
    fn item(&mut self) {
        let item = self.v("item");
        let islugs = ["own:", "moved:", "review:"]
            .iter()
            .find_map(|p| item.strip_prefix(p))
            .map(|rest| first_of(rest, ' ').to_string());
        if let Some(s) = islugs {
            self.set("islugs", s);
        }
        self.qrow = self.ctx.queue.row(self.v("islugs"));
        let r = ItemRow {
            item: self.v("item"),
            slugs: self.v("islugs"),
            sid: self.v("sid"),
            me: self.v("me"),
        };
        let prs = format!("{}\n", self.v("prs"));
        let canary = &self.ctx.cfg.rule.canary;
        let f = row::row_item(self.p, &self.qrow, &prs, &r, canary, self.ctx.now);
        self.set_all(
            &[
                "irel", "islug", "irow", "iby", "carried", "landers", "icanary", "landed", "iat",
            ],
            vec![
                f.rel, f.slug, f.row, f.by, f.carried, f.landers, f.canary, f.landed, f.at,
            ],
        );
    }

    /// The open `after:` item of another session that holds the row's PR (items.rs chain_hold),
    /// and the job a shell or detached gate runs (sjob), which git_facts reads.
    fn chain_and_job(&mut self) {
        let chain = items::chain_hold(&self.qrow, self.v("islugs"), self.v("irel"));
        self.set("chain", chain.unwrap_or_default());
        if self.is("status", "shell") || !self.v("dlive").is_empty() {
            self.set("sjob", self.s("ojob"));
        }
    }

    /// The clone's git facts (a worker's through its panel row; gd is the clone
    /// repo-wide reads go through, `-` when there is none, and whead a worker's HEAD), the parts
    /// that are not this session's dropped (`drop_not_here`), and a sibling repo's PR.
    fn git(&mut self) {
        let (p, cfg) = (self.p, self.ctx.cfg);
        // Its own PRs in the clone's repo: one holding HEAD is the row's PR, never another
        // session's (ar-10315).
        let own = |dir: &str| {
            proof::own_prs(
                &self.qrow,
                self.v("islugs"),
                self.v("prs"),
                &git::origin_repo(dir),
            )
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(" ")
        };
        let (facts, worker) = if self.local() {
            let own = own(self.v("cwd"));
            let c = Checkout {
                dir: self.v("cwd"),
                edited: self.v("edited"),
                shell: dash(self.v("sjob")),
                chain: self.v("chain"),
                foreign: "",
                own: &own,
                tops: cfg.tops,
                names: cfg.names,
            };
            (gitfacts::git_facts(p, &c), None)
        } else {
            let g = json::parse(self.line).map(|v| v.at("git").clone());
            let field = |k: &str| g.as_ref().map_or(String::new(), |g| truthy_text(g.at(k)));
            let gd = gitfacts::worker_clone(&field("main"), &field("origin"));
            let gd = gd.filter(|d| !d.is_empty()).unwrap_or_else(|| "-".into());
            let own = if gd == "-" { String::new() } else { own(&gd) };
            let facts = gitfacts::worker_git_facts(
                p,
                self.line,
                &gd,
                dash(self.v("sjob")),
                self.v("chain"),
                &own,
                cfg.names,
            );
            (facts, Some((dash(&field("head")).to_string(), gd)))
        };
        if let Some((whead, gd)) = worker {
            self.set("whead", whead);
            self.set("gd", gd);
        }
        self.set_all(
            &[
                "g",
                "dirty",
                "ahead",
                "pr",
                "state",
                "ci",
                "inpr",
                "branch",
                "behind",
                "conflicts",
                "fork",
                "oid",
                "names",
            ],
            read_ws(&facts, 13, &[' ', '\t']),
        );
        self.drop_not_here();
        // No PR for this branch here: an open PR of its own in another repo is the row's PR. Its
        // conflict is not this clone's to measure, so it is unknown (-).
        if self.local() && self.is("g", "1") && self.is("pr", "-") {
            let row = own_prs::sibling_pr(p, self.v("cwd"), self.v("prs")).unwrap_or_default();
            let mut f = read_ws(&row, 4, &['\t']).into_iter();
            let mut next = || f.next().unwrap_or_default();
            let (xr, xpr, xci, xoid) = (next(), next(), next(), next());
            if xpr.is_empty() {
                self.set("xr", "-");
            } else {
                self.set_all(
                    &["xr", "pr", "state", "ci", "oid", "conflicts"],
                    vec![xr, xpr, "OPEN".into(), xci, xoid, "-".into()],
                );
            }
        }
    }

    /// The parts of the row's git facts that are not this session's work.
    fn drop_not_here(&mut self) {
        let (ctx, p) = (self.ctx, self.p);
        let g = self.is("g", "1");
        // What a deployed checkout off its default branch holds is one fault, its CHECKOUT row,
        // and no session's work: 2026-11-06 it read 9 files ahead on all 16 sessions there, each
        // one STALLED.
        if self.local() && g && in_checkout(self.v("cwd"), ctx.off) {
            self.set_all(
                &["ahead", "pr", "state", "ci", "oid", "inpr"],
                ["0", "-", "-", "-", "-", "1"].map(String::from).to_vec(),
            );
        }
        // A run that handed its item off, or another run that landed it, left nothing here to
        // land (handed.rs handed_on).
        if g && self.is("irel", "moved")
            && self.is("dirty", "0")
            && int_of(self.v("ahead")).is_some_and(|a| a > 0)
            && self.is("pr", "-")
        {
            let w = [
                self.v("host"),
                self.v("islug"),
                self.v("cwd"),
                self.v("gd"),
                self.line,
            ];
            if handed::handed_on(p, &self.qrow, w) {
                self.set("ahead", "0");
            }
        }
        if !g {
            return;
        }
        // A branch PR this session did not make is another session's (landing.rs pr_not_here):
        // drop it, and the commits it holds with it. An open one stays unless a validate fail
        // hands it back. One a validate item here reviews keeps all but its conflict: merging the
        // base in would move the head it reviews, and resolving it is the author's code.
        let (cwd, sid) = (self.v("cwd"), self.v("sid"));
        let others = ctx
            .panel
            .iter()
            .filter(|r| {
                let h = r.at("host");
                r.at("cwd").as_str() == Some(cwd)
                    && r.at("session_id").as_str() != Some(sid)
                    && (!h.truthy() || h.as_str() == Some("-"))
            })
            .filter(|r| r.at("plan_file").truthy())
            .map(|r| r.at("plan_file").text())
            .collect::<Vec<_>>()
            .join("\n");
        let claim = Claim {
            dir: cwd,
            n: self.v("pr"),
            branch: self.v("branch"),
            prs: self.v("prs"),
            transcript: self.v("transcript"),
            plan: self.v("planf"),
            others: &others,
        };
        let part = landing::pr_not_here(
            &self.qrow,
            self.v("host"),
            self.v("state"),
            self.v("islugs"),
            &claim,
        );
        match part {
            Some("pr") => {
                if self.is("inpr", "1") {
                    self.set("ahead", "0");
                }
                self.set_all(
                    &["pr", "state", "ci", "oid"],
                    ["-", "-", "-", "-"].map(String::from).to_vec(),
                );
            }
            Some("conflict") => self.set("conflicts", "-"),
            _ => {}
        }
    }

    /// The plan's phases and its copy under another file name (items.rs plan_facts,
    /// where the rule and its why live).
    fn plan(&mut self) {
        let w = [
            self.v("host"),
            self.v("islugs"),
            self.v("started"),
            self.v("planf"),
            self.v("inplan"),
        ];
        let out = items::plan_facts(
            w,
            self.ctx.home,
            self.ctx.cfg.plans,
            Path::new(self.p.cache),
        );
        self.set_all(
            &[
                "planf", "pdone", "ptotal", "pnext", "phases", "plist", "plj",
            ],
            read_sep(&out, 7, '\x1f'),
        );
    }

    /// Which open phases the queue's items hold (the pq, prun and pwq the row
    /// shows; plan_items.rs, where the rule and its whys live) and the landed list a phase names.
    fn plan_items(&mut self) {
        let (ctx, p) = (self.ctx, self.p);
        let dsp = items::dispatch_tag(
            &format!("{}\n", ctx.items),
            self.v("irel"),
            self.v("islugs"),
        );
        self.set("dsp", dsp);
        self.set("pq", self.s("pnext"));
        let open = match (int_of(self.v("pdone")), int_of(self.v("ptotal"))) {
            (Some(d), Some(t)) => d < t,
            _ => false,
        };
        if !self.v("phases").contains('/') || !open {
            return;
        }
        // With a phase open, a merged PR is a landed phase only when the plan names it: a side
        // item's PR (2026-11-16 the chore #2118 of hub/dotfiles:1's own done item, named by no
        // phase of its plan) is not the plan's, so the row never claims it (proof.rs
        // landed_named). A closed PR keeps its list: the PR that replaced it (a landing train's)
        // is the one that closed it (ar-1324).
        if !self.is("landed", "-") && !self.is("state", "CLOSED") {
            let planf = self.s("planf");
            let canonical =
                crate::plans::pointer(&planf, ctx.home).map_or(String::new(), |(f, _)| f);
            let plans = [planf, self.s("plist"), canonical];
            let landed = proof::landed_named(self.v("landed"), &plans);
            self.set("landed", landed);
        }
        let sid: String = self.v("sid").chars().take(8).collect();
        let dsp = self.v("dsp");
        let r = plan_items::Row {
            plan: self.v("planf"),
            list: self.v("plist"),
            own: dsp.split_once(": ").map_or(dsp, |(_, o)| o),
            mine: self.v("mine"),
            sid: &sid,
            target: self.v("target"),
        };
        let qd = plan_items::plan_items(p, &r, &format!("{}\n", self.v("plj")), ctx.home);
        if !qd.trim_end_matches('\n').is_empty() {
            self.set_all(&["pq", "prun", "pwq"], read_ws(&qd, 3, &['\t']));
        }
    }

    /// The repo's main health (mh: RED, OK, UNKNOWN; - outside git), and its owner
    /// row when the session's merged PR left main red; a local row's worktree names the owners of
    /// the pass's SHARED rows.
    fn main(&mut self) {
        let (cfg, p) = (self.ctx.cfg, self.p);
        let gd = self.s("gd");
        if self.is("g", "1") && gd != "-" {
            let health = health::main_health(p, &gd, &cfg.rules);
            let mh = read_ws(&health, 2, &['\t']).swap_remove(0);
            if self.is("state", "MERGED") && mh == "RED" {
                if let Some(wfs) = health::main_blame(p, &gd, self.v("pr"), &cfg.rules) {
                    self.set("red", wfs);
                    let slug = git::repo_slug(&gd, p.cache).unwrap_or_default();
                    self.append("owners", &format!("{slug}\t{}", self.v("sid")));
                }
            }
            self.set("mh", mh);
        }
        if self.local() {
            let cwd = self.v("cwd");
            let wt = cwd.rsplit('/').next().unwrap_or(cwd);
            self.append("cwds", &format!("{wt}\t{}", self.v("sid")));
        }
    }

    /// CI on the row's branch, read on a branch off the default one, at its PR
    /// head, else at HEAD (health.rs activity).
    fn activity(&mut self) {
        let (cfg, p) = (self.ctx.cfg, self.p);
        let (gd, branch) = (self.v("gd"), self.v("branch"));
        let dir = if self.is("g", "1") && branch != "-" && gd != "-" {
            let base = git::default_base(gd, &p.base());
            let base = base.split_once('/').map_or(base.as_str(), |(_, b)| b);
            if branch == base {
                "-"
            } else {
                gd
            }
        } else {
            "-"
        };
        let head = if self.is("oid", "-") {
            self.v("whead")
        } else {
            self.v("oid")
        };
        let a = Activity {
            status: dash(self.v("status")),
            job: self.v("ojob"),
            doing: self.v("doing"),
            dir,
            branch,
            head,
            now: self.ctx.now,
            edit_re: cfg.edit_re,
        };
        let act = health::activity(p, &a);
        let dir = dir.to_string();
        self.set("act", act);
        self.set("act_dir", dir);
    }

    /// The item the bucket reads (handed.rs handed_item).
    fn bitem(&mut self) {
        let h = Handed {
            answer: self.v("item"),
            rel: self.v("irel"),
            state: self.v("state"),
            clone: self.v("gd"),
            xr: self.v("xr"),
            pr: self.v("pr"),
            dirty: self.v("dirty"),
            in_pr: self.v("inpr"),
            job: self.v("ojob"),
            sid: self.v("sid"),
            me: self.v("me"),
            row: dash(self.v("irow")),
        };
        let b = handed::handed_item(self.p, &self.qrow, &h);
        self.set("bitem", b.trim_end_matches('\n'));
    }

    /// What an open PR waits on (landing.rs pr_wait), and for a session waiting its
    /// landing turn how long its gate has waited and how deep its repo's landing queue is, so the
    /// shepherd names a multi-hour wait on its own line (ar-2525).
    fn wait(&mut self) {
        let (cfg, p) = (self.ctx.cfg, self.p);
        let (g, gd) = (self.is("g", "1"), self.s("gd"));
        let key = |gd: &str| {
            if gd == "-" {
                String::new()
            } else {
                runs::prs_key(gd, p.cache).unwrap_or_default()
            }
        };
        if g && self.is("state", "OPEN") && self.is("xr", "-") {
            // An open PR here was read by pr_of_head or pr_holding_head, so its fill is a pass-cache hit.
            let k = key(&gd);
            if !k.is_empty() {
                fills::prs_fill(p, &gd, &k);
            }
            let o = OpenPr {
                g: self.v("g"),
                state: self.v("state"),
                xr: self.v("xr"),
                gd: &gd,
                ci: self.v("ci"),
                pr: self.v("pr"),
                oid: self.v("oid"),
                chain: self.v("chain"),
                islugs: dash(self.v("islugs")),
                health: dash(self.v("mh")),
            };
            let [land, wait] = landing::pr_wait(&self.qrow, &o, &k, p.queue_label, &p.base());
            self.set("land_wait", land);
            self.set("wait_on", wait);
        }
        let queued = self.is("ojob", "queue") || !self.v("land_wait").is_empty();
        let wwait = self.v("wwait");
        if (self.local() || !wwait.is_empty()) && queued {
            let snap = p.file("procs").to_string_lossy().into_owned();
            let qall = p.file("qall").to_string_lossy().into_owned();
            let procs = probes::session_procs(&snap, self.v("cwd"), self.v("cpid"), wwait);
            let gate = probes::queue_gate_of(&procs, cfg.gates, wwait, &qall);
            let own = || {
                if gd == "-" {
                    String::new()
                } else {
                    git::origin_repo(&gd)
                }
            };
            let q = probes::queue_wait(gate, own).join("\t");
            self.set_all(&["qwait", "qrepo", "qpr", "qdir"], read_ws(&q, 4, &['\t']));
        }
        // The depth and slot are those of the repo the gate lands in (qrepo, set only when it is
        // not the checkout's own).
        if !p.queue_label.is_empty() && queued && (!self.is("qrepo", "-") || (g && gd != "-")) {
            let l = fills::landing_of(p, &gd, dash(self.v("qrepo")));
            self.set_all(&["qdepth", "qslot"], read_ws(&l, 2, &['\t']));
        }
        if self.v("wait_on").starts_with("train #") {
            let k = key(&gd);
            let t = TrainWait {
                wait: self.v("wait_on"),
                land: self.v("land_wait"),
                host: self.v("host"),
                qwait: self.v("qwait"),
                job: self.v("ojob"),
                dir: &gd,
                key: &k,
                drivers: cfg.drivers,
            };
            let lapse = landing::train_lapse(&t);
            self.set("wait_on", lapse.trim_end_matches('\n'));
        }
    }

    /// The row's bucket, fact and record (tail::row_tail, where each rule and its
    /// why live), from the cells the steps set and its queue lines.
    fn tail(&self, real: &Real) -> String {
        let cfg = self.ctx.cfg;
        let m: HashMap<&str, &str> = CELLS.iter().map(|k| (*k, self.v(k))).collect();
        let t = Tail {
            rule: &cfg.rule,
            api_idle_min: cfg.api_idle_min,
            close_self: cfg.close_self,
            finished: cfg.finished,
        };
        match Cells::new(m) {
            Ok(c) => tail::row_tail(&c, &self.qrow, &t, real),
            Err(e) => {
                eprintln!("fleet-sessions: a row's tail: {e}");
                String::new()
            }
        }
    }

    /// One line appended to the pass file `name`; a write that fails says so.
    fn append(&self, name: &str, line: &str) {
        if let Err(e) = append(self.p, name, line) {
            eprintln!("fleet-sessions: {e}");
        }
    }
}

fn bit(b: bool) -> String {
    if b { "1" } else { "0" }.into()
}

/// `${s%%<sep>*}`.
fn first_of(s: &str, sep: char) -> &str {
    s.split_once(sep).map_or(s, |(a, _)| a)
}

/// `text` with each of `chars` a space.
fn one_line(text: &str, chars: &[char]) -> String {
    text.replace(chars, " ")
}

/// jq's `tonumber? // 0`, as text.
fn num_text(v: &Value) -> String {
    match v {
        Value::Num(_) | Value::Lit(..) => v.to_json(),
        Value::Str(s) => json::tonumber(s).map_or("0".into(), |n| n.to_json()),
        _ => "0".into(),
    }
}

/// jq's `(. // 0) | tostring`.
fn or_zero(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        "0".into()
    }
}

/// A whole number of `s`, a fraction cut off; None for text that is not a number.
fn int_of(s: &str) -> Option<i64> {
    s.parse::<i64>().ok().or_else(|| {
        s.parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| f as i64)
    })
}

/// `int_of`, 0 for text that is not a number.
fn int(s: &str) -> i64 {
    int_of(s).unwrap_or(0)
}

/// `<dir>` is one of the `checkouts` or inside one.
fn in_checkout(dir: &str, checkouts: &[String]) -> bool {
    let d = format!("{dir}/");
    checkouts
        .iter()
        .filter(|c| !c.is_empty())
        .any(|c| d.starts_with(&format!("{c}/")))
}

/// `(v // "")` as text: empty for null or false.
fn truthy_text(v: &Value) -> String {
    if v.truthy() {
        v.text()
    } else {
        String::new()
    }
}

/// `read -r` of `text` into `n` names with an IFS of whitespace `seps`: its first line split on runs
/// of them, leading ones dropped, the last name taking the rest less its trailing ones; a name past
/// the fields is empty.
fn read_ws(text: &str, n: usize, seps: &[char]) -> Vec<String> {
    let mut rest = text
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_start_matches(seps);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        if i + 1 == n {
            out.push(rest.trim_end_matches(seps).to_string());
            break;
        }
        match rest.find(seps) {
            Some(j) => {
                out.push(rest[..j].to_string());
                rest = rest[j..].trim_start_matches(seps);
            }
            None => {
                out.push(rest.to_string());
                rest = "";
            }
        }
    }
    out
}

/// `read -r` of `text` into `n` names with an IFS of one separator `sep` that is not whitespace:
/// its first line split at each, empty fields kept, the last name taking the rest less one trailing
/// `sep`; a name past the fields is empty.
fn read_sep(text: &str, n: usize, sep: char) -> Vec<String> {
    let line = text.split('\n').next().unwrap_or("");
    let mut out: Vec<String> = line.splitn(n, sep).map(String::from).collect();
    if out.len() == n {
        if let Some(last) = out.last_mut() {
            if last.ends_with(sep) {
                last.pop();
            }
        }
    }
    out.resize(n, String::new());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whitespace_read_trims_collapses_and_gives_the_last_name_the_rest() {
        assert_eq!(
            read_ws("  a  b\tc d \nx", 3, &[' ', '\t']),
            ["a", "b", "c d"]
        );
        assert_eq!(read_ws("a\t\tb", 3, &['\t']), ["a", "b", ""]);
        assert_eq!(read_ws("", 2, &['\t']), ["", ""]);
    }

    #[test]
    fn a_separator_read_keeps_empty_fields_and_drops_one_trailing_separator() {
        assert_eq!(read_sep("a\x1f\x1fc\x1f\nz", 3, '\x1f'), ["a", "", "c"]);
        assert_eq!(read_sep("a\x1fb\x1fc\x1f", 2, '\x1f'), ["a", "b\x1fc"]);
        assert_eq!(read_sep("a", 3, '\x1f'), ["a", "", ""]);
    }

    #[test]
    fn a_number_reads_as_jq_tonumber_or_zero() {
        let n = |s: &str| num_text(&json::parse(s).unwrap());
        assert_eq!(n("12"), "12");
        assert_eq!(n(r#""7""#), "7");
        assert_eq!(n(r#""x""#), "0");
        assert_eq!(n("null"), "0");
        assert_eq!(n("true"), "0");
        assert_eq!(int("1734.9"), 1734);
        assert_eq!(int_of("x"), None);
    }

    #[test]
    fn a_checkout_holds_its_own_dir_and_those_under_it_only() {
        let off = vec![String::new(), "/h/.dotfiles".to_string()];
        assert!(in_checkout("/h/.dotfiles", &off));
        assert!(in_checkout("/h/.dotfiles/x", &off));
        assert!(!in_checkout("/h/.dotfiles-private", &off));
    }
}
