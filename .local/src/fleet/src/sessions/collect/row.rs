//! One session's row: its agent-panel line read into the values the tail
//! takes, step by step, then handed to `tail::row_tail` as `Cells`. Each step is a profile step of
//! its own name, its CPU the shard thread's. The values keep the names of the bash locals they
//! were, and the rules each read applies live in the module it calls, with their whys.

use super::super::gitfacts::{self, Checkout};
use super::super::handed::{self, Handed};
use super::super::health::{self, Activity};
use super::super::landing::{self, OpenPr, TrainWait};
use super::super::pass::Pass;
use super::super::plan_items;
use super::super::proof::{self, Claim};
use super::super::row::{self, AskPass, AskRow, ItemRow, WaitRow};
use super::super::tail::{self, first_of, Cells, Tail, CELLS};
use super::super::{fills, git, items, own_prs, probes, runs, waits};
use super::reads::Real;
use super::{append, Cfg, Cpu, Prof, QueueIndex};
use crate::json::{self, truthy_text, Value};
use crate::text::dash;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::Path;

/// What every row of a pass reads.
pub(super) struct Ctx<'a> {
    pub(super) cfg: &'a Cfg<'a>,
    pub(super) queue: &'a QueueIndex,
    /// `<slug>\t<project>: <slug>` per item dispatch started (dispatch_tag).
    pub(super) items: &'a str,
    /// The local agent-panel's rows.
    pub(super) panel: &'a [Value],
    /// The deployed checkouts off their default branch.
    pub(super) off: &'a [String],
    pub(super) asks: AskPass,
    /// The pending protected-file asks, by the PR each holds (ask/consent.rs waiting).
    pub(super) consent: HashMap<String, String>,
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
    prof.step("fields", Cpu::Thread, || r.fields(&v));
    step(prof, &mut r, "waits", Row::waits);
    step(prof, &mut r, "asks", Row::asks);
    step(prof, &mut r, "item", Row::item);
    r.chain_and_job();
    step(prof, &mut r, "git", Row::git);
    step(prof, &mut r, "plan", Row::plan);
    r.set("mine", health::own_slugs(r.v("item")).to_string());
    step(prof, &mut r, "plan_items", Row::plan_items);
    step(prof, &mut r, "main", Row::main);
    step(prof, &mut r, "activity", Row::activity);
    r.bitem();
    step(prof, &mut r, "wait", Row::wait);
    let out = prof.step("tail", Cpu::Thread, || r.tail(real));
    if blind.exists() {
        let _ = append(&p.file("blind"), r.v("sid"));
    }
    Some(out)
}

/// One of a row's steps, timed under its profile `name`.
fn step<'a>(prof: &Prof, r: &mut Row<'a>, name: &str, f: fn(&mut Row<'a>)) {
    prof.step(name, Cpu::Thread, || f(r));
}

/// A row being built: its values by bash name, the cells and the locals only its steps read.
struct Row<'a> {
    ctx: &'a Ctx<'a>,
    p: &'a Pass<'a>,
    line: &'a str,
    /// The row's slice of the queue (QueueIndex::row), every queue reader's input.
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
        self.set_all(&PANEL_CELLS, panel_cells(v));
        self.set("edited", edited_of(v));
        self.time_use(v);
        self.set("gd", self.s("cwd"));
    }

    /// The panel row's tab-read cells (TAB_CELLS): its transcript, time-use minutes and texts,
    /// split as the bash `read` over tabs split them.
    fn time_use(&mut self, v: &Value) {
        self.set_all(&TAB_CELLS.map(|(n, _)| n), tab_cells(v));
    }

    /// The plan approval and open job (row.rs row_waits, where the rules and their
    /// whys live), an idle session's detached gate and the idle minutes its gate's logs reset
    /// (probes.rs detached_gate, gate_log_idle), the session's PRs and its idle minutes. The row's
    /// processes are read only when a wait needs them, from the pass's /proc snapshot (probes.rs
    /// Snap), or a worker's wait in their place.
    fn waits(&mut self) {
        let (cfg, p, now) = (self.ctx.cfg, self.p, self.ctx.now);
        let idle = (now - int(self.v("since"))) / 60;
        let panel = p.file("panel").to_string_lossy().into_owned();
        let live = self.live();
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
        let w = row::row_waits(
            &r,
            &live,
            || waits::watched_gate(tx, cfg.gates, Some(cwd).filter(|d| !d.is_empty())),
            || waits::self_wait(if cpid.is_empty() { "0" } else { cpid }),
        );
        let k = self.knobs(&panel);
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
        let (ojob, dlive, bidle) = gate_probes(pr, &k, &live);
        let tsess = tmux_session(target);
        let me = format!("{}:{tsess}", first_of(target, '/'));
        let (prs, age) = (
            own_prs::transcript_prs(p, tx),
            age_min(self.v("started"), now),
        );
        drop(live);
        self.set_all(
            &[
                "plan", "inplan", "ojob", "dlive", "bidle", "idle", "prs", "tsess", "age", "me",
            ],
            vec![
                bit(w.plan),
                bit(w.inplan),
                ojob,
                dlive.into(),
                bidle.to_string(),
                idle.to_string(),
                prs,
                tsess,
                age,
                me,
            ],
        );
    }

    /// The pass's settings the probes read, its panel rows at `panel`.
    fn knobs<'b>(&'b self, panel: &'b str) -> probes::Knobs<'b> {
        let cfg = self.ctx.cfg;
        probes::Knobs {
            idle_min: cfg.rule.idle_min,
            logs: cfg.logs,
            conf: cfg.conf,
            panel,
            home: self.ctx.home,
            now: self.ctx.now,
        }
    }

    /// The row's live gate or test (waits.rs live_wait), read once and only when a wait asks: its
    /// processes from the pass's /proc snapshot (probes.rs Snap), or a worker's wait in their
    /// place. A worker's row with no wait has no processes here: its cwd is a path on the worker.
    fn live(&self) -> impl Fn() -> Option<&'static str> + '_ {
        let snap = self.p.file("procs").to_string_lossy().into_owned();
        let found = OnceCell::new();
        move || {
            *found.get_or_init(|| {
                let (wwait, cwd, cpid) = (self.v("wwait"), self.v("cwd"), self.v("cpid"));
                let procs = if self.local() || !wwait.is_empty() {
                    probes::session_procs(&snap, cwd, cpid, wwait)
                } else {
                    Vec::new()
                };
                waits::live_wait(&procs, self.ctx.cfg.gates, self.ctx.cfg.conf)
            })
        }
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
            &["item", "ownask", "askids", "asks", "hv", "parkn", "askfor"],
            vec![
                a.item,
                a.own.to_string(),
                a.ids.join(","),
                n.to_string(),
                bit(a.heavy),
                a.parked.to_string(),
                a.waited.join(" "),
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
            );
            (facts, Some((dash(&field("head")).to_string(), gd)))
        };
        if let Some((whead, gd)) = worker {
            self.set("whead", whead);
            self.set("gd", gd);
        }
        self.set_all(&GIT_CELLS, read_ws(&facts, GIT_CELLS.len(), &[' ', '\t']));
        self.drop_not_here();
        self.sibling_pr();
    }

    /// No PR for this branch here: an open PR of its own in another repo is the row's PR. Its
    /// conflict is not this clone's to measure, so it is unknown (-).
    fn sibling_pr(&mut self) {
        let p = self.p;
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
        let ctx = self.ctx;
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
        if g && self.handed_on() {
            self.set("ahead", "0");
        }
        if !g {
            return;
        }
        // A branch PR this session did not make is another session's (landing.rs pr_not_here):
        // drop it, and the commits it holds with it. An open one stays unless a validate fail
        // hands it back. One a validate item here reviews keeps all but its conflict: merging the
        // base in would move the head it reviews, and resolving it is the author's code.
        let (cwd, sid) = (self.v("cwd"), self.v("sid"));
        let others = other_plans(ctx.panel, cwd, sid);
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

    /// Its item moved on with commits here and nothing else to land: a run that handed its item
    /// off, or another run that landed it, left nothing here to land (handed.rs handed_on).
    fn handed_on(&self) -> bool {
        let moved = self.is("irel", "moved")
            && self.is("dirty", "0")
            && int_of(self.v("ahead")).is_some_and(|a| a > 0)
            && self.is("pr", "-");
        let w = [
            self.v("host"),
            self.v("islug"),
            self.v("cwd"),
            self.v("gd"),
            self.line,
        ];
        moved && handed::handed_on(self.p, &self.qrow, w)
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

    /// The pending ask the open PR's protected file waits on, or "-": looked up by the checkout's
    /// origin, which agent-land's ask names it by (`owner/repo#N`).
    fn consent_ask(&self, gd: &str) -> String {
        if self.ctx.consent.is_empty() || gd == "-" {
            return "-".into();
        }
        let of = format!("{}#{}", git::origin_repo(gd), self.v("pr"));
        let id = self.ctx.consent.get(&of.to_ascii_lowercase());
        id.map_or_else(|| "-".into(), String::clone)
    }

    /// What an open PR waits on (landing.rs pr_wait), and for a session waiting its
    /// landing turn how long its gate has waited and how deep its repo's landing queue is, so the
    /// shepherd names a multi-hour wait on its own line (ar-2525).
    fn wait(&mut self) {
        let (cfg, p) = (self.ctx.cfg, self.p);
        let (g, gd) = (self.is("g", "1"), self.s("gd"));
        if g && self.is("state", "OPEN") && self.is("xr", "-") {
            // An open PR here was read by pr_of_head or pr_holding_head, so its fill is a pass-cache hit.
            let k = prs_key(p, &gd);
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
                consent: &self.consent_ask(&gd),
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
            self.train_lapse(&gd);
        }
    }

    /// A wait on a landing train that nothing lands names the lapse (landing.rs train_lapse).
    fn train_lapse(&mut self, gd: &str) {
        let k = prs_key(self.p, gd);
        let t = TrainWait {
            wait: self.v("wait_on"),
            land: self.v("land_wait"),
            host: self.v("host"),
            qwait: self.v("qwait"),
            job: self.v("ojob"),
            dir: gd,
            key: &k,
            drivers: self.ctx.cfg.drivers,
        };
        let lapse = landing::train_lapse(&t);
        self.set("wait_on", lapse.trim_end_matches('\n'));
    }

    /// The row's bucket, fact and record (tail::row_tail, where each rule and its
    /// why live), from the cells the steps set and its queue lines.
    fn tail(&self, real: &Real) -> String {
        let cfg = self.ctx.cfg;
        let m: HashMap<&str, &str> = CELLS.iter().map(|k| (*k, self.v(k))).collect();
        let t = Tail {
            rule: &cfg.rule,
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
        if let Err(e) = append(&self.p.file(name), line) {
            eprintln!("fleet-sessions: {e}");
        }
    }
}

/// The panel row's own cells, in panel_cells' order.
const PANEL_CELLS: [&str; 18] = [
    "target", "pane", "status", "plan", "sid", "cwd", "since", "ctx", "planf", "started", "cpid",
    "host", "cwin", "shown", "mman", "wwait", "wend", "asked",
];

/// The panel row's own cells (PANEL_CELLS): a number a source left empty or null is 0, a text a
/// worker's row cannot mean here is `-`.
fn panel_cells(v: &Value) -> Vec<String> {
    let s = |x: &Value| one_line(&truthy_text(x), &['\n', '\x1f']);
    let or_dash = |t: String| if t.is_empty() { "-".to_string() } else { t };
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
    vec![
        s(v.at("target")),
        pane,
        s(v.at("status")),
        bit(v.at("plan_mode").truthy()),
        s(v.at("session_id")),
        s(v.at("cwd")),
        num_text(v.at("idle_since")),
        num_text(v.at("context_tokens")),
        planf,
        or_dash(s(v.at("started_at"))),
        num_text(v.at("pid")),
        or_dash(host_text),
        num_text(v.at("context_window")),
        bit(v.at("attached").truthy()),
        bit(v.at("manual_mode").truthy()),
        wwait,
        wend,
        bit(v.at("asks_human").truthy()),
    ]
}

/// Where a tab-read cell of a panel row comes from: a text field, a time-use minute or a count.
#[derive(Clone, Copy)]
enum Src {
    Text(&'static str),
    Min(&'static str),
    Num(&'static str),
}

/// The tab-read cells and their sources, in the order the bash read took them.
const TAB_CELLS: [(&str, Src); 15] = [
    ("transcript", Src::Text("transcript")),
    ("work", Src::Min("work_min")),
    ("jobs", Src::Min("jobs_min")),
    ("human", Src::Min("human_min")),
    ("parked", Src::Min("parked_min")),
    ("compactions", Src::Num("compactions")),
    ("topic", Src::Text("summary")),
    ("doing", Src::Text("doing")),
    ("said", Src::Text("said")),
    ("gate", Src::Min("gate_min")),
    ("test", Src::Min("test_min")),
    ("ojob", Src::Text("open_job")),
    ("acct", Src::Text("account")),
    ("mdl", Src::Text("model")),
    ("harn", Src::Text("harness")),
];

/// The panel row's TAB_CELLS values: a text left empty is `-`, a minute or count left empty or
/// null is 0.
fn tab_cells(v: &Value) -> Vec<String> {
    let text = |x: &Value| match truthy_text(x) {
        t if t.is_empty() => "-".to_string(),
        t => one_line(&t, &['\t', '\n']),
    };
    let joined = TAB_CELLS
        .iter()
        .map(|(_, src)| match *src {
            Src::Text(k) => text(v.at(k)),
            Src::Min(k) => or_zero(v.at("time_use").at(k)),
            Src::Num(k) => or_zero(v.at(k)),
        })
        .collect::<Vec<_>>()
        .join("\t");
    read_ws(&joined, TAB_CELLS.len(), &['\t'])
}

/// The git facts' cells, in git_facts' order.
const GIT_CELLS: [&str; 13] = [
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
];

/// The panel row's edited files, one a line.
fn edited_of(v: &Value) -> String {
    let f = v.at("edited_files");
    if !f.truthy() {
        return String::new();
    }
    let files = f.items().iter().map(Value::text).collect::<Vec<_>>();
    files.join("\n").trim_end_matches('\n').to_string()
}

/// An idle session's detached gate and the idle minutes its gate's logs reset (probes.rs
/// detached_gate, gate_log_idle): the open job, the gate (empty for none) and those minutes.
fn gate_probes(
    pr: probes::Row,
    k: &probes::Knobs,
    live: impl FnOnce() -> Option<&'static str>,
) -> (String, &'static str, i64) {
    let detached = probes::detached_gate(&pr, k, live);
    let ojob = detached.unwrap_or(pr.ojob).to_string();
    let pr = match detached {
        Some(_) => probes::Row {
            status: "detached",
            ojob: &ojob,
            ..pr
        },
        None => pr,
    };
    let bidle = probes::gate_log_idle(&pr, k);
    (ojob, detached.unwrap_or(""), bidle)
}

/// The tmux session of a target `[host@]server/session:window`.
fn tmux_session(target: &str) -> String {
    let t = crate::text::after_slash(target);
    t.rsplit_once(':').map_or(t, |(t, _)| t).to_string()
}

/// The minutes since `started` (epoch seconds), `-` when it is not a number.
fn age_min(started: &str, now: i64) -> String {
    if !started.is_empty() && started.bytes().all(|b| b.is_ascii_digit()) {
        ((now - int(started)) / 60).to_string()
    } else {
        "-".into()
    }
}

/// The plan files of the other local sessions in `cwd`, one a line.
fn other_plans(panel: &[Value], cwd: &str, sid: &str) -> String {
    panel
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
        .join("\n")
}

/// The PR store key of the repo at `gd`, empty for none (`-`) or one it cannot key.
fn prs_key(p: &Pass, gd: &str) -> String {
    if gd == "-" {
        String::new()
    } else {
        runs::prs_key(gd, p.cache).unwrap_or_default()
    }
}

fn bit(b: bool) -> String {
    if b { "1" } else { "0" }.into()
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

    /// agent-panel's row keys land in their cells: a field it knows passes through, an unknown or
    /// empty one is 0 or `-`, never a shifted neighbour (ar-1500: an empty cwd once moved
    /// plan_file's dash into context_tokens and killed the pass's row reader).
    #[test]
    fn a_panel_row_fills_each_cell_from_its_own_key_and_empty_ones_hold_their_slot() {
        let cells = |line: &str| {
            let v = json::parse(line).unwrap();
            let named = |names: &[&'static str], vals: Vec<String>| {
                names.iter().copied().zip(vals).collect::<HashMap<_, _>>()
            };
            let mut m = named(&PANEL_CELLS, panel_cells(&v));
            m.extend(named(&TAB_CELLS.map(|(n, _)| n), tab_cells(&v)));
            m
        };
        let m = cells(
            r#"{"target":"lab/s1:1","pane":"lab/%7","status":"shell","session_id":"sid-9","cwd":"/w","idle_since":100,
               "context_tokens":5,"context_window":200000,"attached":true,"manual_mode":true,"plan_file":"/p.md",
               "open_job":"queue","model":"claude-sonnet-5-5","harness":"claude","compactions":2,"doing":"Bash: Run the gate",
               "time_use":{"work_min":190,"gate_min":900,"test_min":7,"parked_min":620}}"#,
        );
        for (k, want) in [
            ("pane", "%7"),
            ("sid", "sid-9"),
            ("ctx", "5"),
            ("cwin", "200000"),
            ("shown", "1"),
            ("mman", "1"),
            ("planf", "/p.md"),
            ("ojob", "queue"),
            ("mdl", "claude-sonnet-5-5"),
            ("harn", "claude"),
            ("compactions", "2"),
            ("doing", "Bash: Run the gate"),
            ("work", "190"),
            ("gate", "900"),
            ("test", "7"),
            ("parked", "620"),
            ("jobs", "0"),
        ] {
            assert_eq!(m[k], want, "{k}");
        }
        // NEGATIVE CONTROL: empty strings and missing keys read 0 or the dash, each in its own slot
        let m = cells(
            r#"{"target":"lab/s3:1","pane":"lab/%4","status":"idle","session_id":"sid-3","cwd":"","idle_since":"","context_tokens":"","plan_file":""}"#,
        );
        for (k, want) in [
            ("sid", "sid-3"),
            ("pane", "%4"),
            ("cwd", ""),
            ("since", "0"),
            ("ctx", "0"),
            ("planf", "-"),
            ("cwin", "0"),
            ("shown", "0"),
            ("mman", "0"),
            ("ojob", "-"),
            ("mdl", "-"),
            ("harn", "-"),
            ("compactions", "0"),
        ] {
            assert_eq!(m[k], want, "{k}");
        }
    }

    #[test]
    fn a_checkout_holds_its_own_dir_and_those_under_it_only() {
        let off = vec![String::new(), "/h/.dotfiles".to_string()];
        assert!(in_checkout("/h/.dotfiles", &off));
        assert!(in_checkout("/h/.dotfiles/x", &off));
        assert!(!in_checkout("/h/.dotfiles-private", &off));
    }
}
