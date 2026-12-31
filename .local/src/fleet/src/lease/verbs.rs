//! fleet-lease's verbs past the gate: renew and the holder's units, the network-free reads (held,
//! tenure, holder, units, singletons, homes), and status, check, pin and log.

use super::take::{ok, Took};
use super::{
    die, hm, lane_word, sibling, words, Lease, LAPSE_PAGE_S, MARGIN_S, TEXTFILES, TOOLS_TEXTFILES,
    TTL_S, UNITS, VERBS,
};
use crate::core_cli::print_lines;
use fleet_base::json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `${XDG_CONFIG_HOME:-$HOME/.config}/<rel>`.
fn config(rel: &str) -> String {
    let home = agent_core::session::home().display().to_string();
    format!(
        "{}/{rel}",
        fleet_base::var_or("XDG_CONFIG_HOME", &format!("{home}/.config"))
    )
}

/// The hosts the human pins `fleet` to, the usual pin first, one a line, comments and blanks left out
/// (content: the private overlay's agentctl/lease-homes). Nothing reads it to move the lease: it says
/// which machines must stay ready to be pinned (fleet-node peers --homes) and log in to each other.
pub(super) fn homes() -> i32 {
    let file = fleet_base::var_or("FLEET_LEASE_HOMES_FILE", &config("agentctl/lease-homes"));
    let text = std::fs::read_to_string(file).unwrap_or_default();
    for l in text.lines() {
        let w: String = l
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "_.-".contains(*c))
            .collect();
        if w.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            println!("{w}");
        }
    }
    0
}

/// `systemctl --user <args>` exits 0, quiet.
fn systemctl(args: &[&str]) -> bool {
    let mut s = Command::new("systemctl");
    s.arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::status(&mut s).is_ok_and(|s| s.success())
}

/// One remote as status read it: None when it did not answer, else whether it has a lease, its holder
/// (None for none) and expiry.
type Read = (&'static str, Option<(bool, Option<String>, i64)>);

impl Lease {
    /// Each agentctl lane of the KIND asked (persistent, or any other) that is a singleton of the current
    /// lease, by its conf, in the shell's glob order.
    fn lanes(&self, persistent: bool) -> Vec<String> {
        crate::judge_eval::Confs::at(&self.conf_dir)
            .lanes()
            .into_iter()
            .filter(|n| self.conf_value(n, "KIND").starts_with("persistent") == persistent)
            .filter(|n| self.singleton(n) && self.lease_of(n) == self.name)
            .collect()
    }

    /// The current lease's persistent singleton units: FLEET_LEASE_UNITS (fleet's, default agent-web,
    /// only an enabled one started), and each KIND=persistent singleton lane whose conf names this lease.
    pub(super) fn units(&self) -> Vec<String> {
        let mut v = if self.name == "fleet" {
            words("FLEET_LEASE_UNITS", UNITS)
        } else {
            vec![]
        };
        v.extend(
            self.lanes(true)
                .iter()
                .map(|n| format!("agentctl@{n}.service")),
        );
        v
    }

    /// Every user unit the current lease's holder runs as its singletons, once each: units, each oneshot
    /// singleton lane's agentctl@<lane>.service, and each unit in FLEET_LEASE_UNIT_DIR (the stowed copies
    /// systemd runs) that gates itself on `fleet-lease <lane>` (an ExecCondition, or schedules-sync's
    /// ExecStart) for a singleton lane of this lease.
    pub(super) fn singletons(&self) -> Vec<String> {
        let mut v = self.units();
        v.extend(
            self.lanes(false)
                .iter()
                .map(|n| format!("agentctl@{n}.service")),
        );
        let dir = PathBuf::from(fleet_base::var_or(
            "FLEET_LEASE_UNIT_DIR",
            &config("systemd/user"),
        ));
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|d| {
                d.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "service"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| {
            fleet_base::ere::collate(&a.display().to_string(), &b.display().to_string())
        });
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            let gate = text.lines().find(|l| {
                (l.starts_with("ExecCondition=") || l.starts_with("ExecStart="))
                    && l.contains("fleet-lease ")
            });
            let Some(line) = gate else { continue };
            let after = &line[line.rfind("fleet-lease ").unwrap_or(0) + "fleet-lease ".len()..];
            let lane: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || "@._-".contains(*c))
                .collect();
            if lane.is_empty() || VERBS.contains(&lane.as_str()) {
                continue;
            }
            if self.singleton(&lane) && self.lease_of(&lane) == self.name {
                v.push(
                    f.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        let mut seen = std::collections::HashSet::new();
        v.retain(|u| seen.insert(u.clone())); // agent-web is in UNITS and gates its own start too
        v
    }

    /// Start the enabled persistent singleton units on the holder, stop them elsewhere. A stop leaves its
    /// reason in the unit's stop-reason file first, for the unit's stop hook (agent-web-exit).
    fn follow(&self, holds: bool) {
        for u in self.units() {
            if holds {
                if systemctl(&["is-enabled", "-q", &u])
                    && !systemctl(&["is-active", "-q", &u])
                    && systemctl(&["start", "--no-block", &u])
                {
                    println!("fleet-lease: started {u}");
                }
            } else if systemctl(&["is-active", "-q", &u]) {
                let why = format!("{} does not hold the {} lease", self.me, self.name);
                crate::stop_reason::note(&u, &format!("fleet-lease: {why}"));
                if systemctl(&["stop", "--no-block", &u]) {
                    println!("fleet-lease: stopped {u}: {why}");
                } else {
                    crate::stop_reason::drop(&u);
                }
            }
        }
    }

    /// Remove this machine's copy of each textfile of the current lease's lanes, and for fleet its own
    /// Sentinel state and the pool's failing-test ledger. Renew calls it where it stops the holder's
    /// units: another machine holds the lease, or this one never takes it. A peer that cannot tell (no
    /// remote answered) keeps its copy until one answers.
    fn unpublish(&self) {
        let gone = |what: &str| {
            println!(
                "fleet-lease: removed {what}: {} does not hold the {} lease",
                self.me, self.name
            )
        };
        let files = if self.name == "fleet" {
            // Sentinel's state (watch-companion-loop): the holder pushes its own to every peer with a
            // `.holder` file naming who pushed it. A set with none is this machine's own, from a tenure it
            // no longer holds, and every reader here would show its frozen verdicts as current (ar-7981).
            let home = agent_core::session::home().display().to_string();
            let state = PathBuf::from(fleet_base::var_or(
                "SENTINEL_STATE",
                &format!("{home}/.local/state/watch-companion"),
            ));
            if state.is_dir()
                && !state.join(".holder").exists()
                && std::fs::remove_dir_all(&state).is_ok()
            {
                gone("Sentinel's state");
            }
            // The pool ledger (pool-test-failures sync, run by fleet-state): a copy from a past tenure is
            // days old, and the next holder rebuilds it. The local gate's test-failures.tsv stays.
            let mut drop = Command::new(sibling("pool-test-failures"));
            if let Ok(o) = fleet_base::output(
                drop.arg("drop")
                    .stdin(Stdio::null())
                    .stderr(Stdio::inherit()),
            ) {
                String::from_utf8_lossy(&o.stdout).lines().for_each(gone);
            }
            words("FLEET_LEASE_TEXTFILES", TEXTFILES)
        } else {
            words("FLEET_LEASE_TOOLS_TEXTFILES", TOOLS_TEXTFILES)
        };
        let Some(d) = fleet_base::promtext::textfile_dir() else {
            return;
        };
        for f in files {
            let p = PathBuf::from(&d).join(&f);
            if p.exists() && std::fs::remove_file(&p).is_ok() {
                gone(&f);
            }
        }
    }

    /// The holder-down page, raised from every machine but the holder of a pinned lease once it is
    /// LAPSE_PAGE_S past `exp`, every renew while it lasts: agent-notify's key makes it one page per
    /// machine and one phone card for all. Cleared on the first renew that reads it held again. The mark
    /// says this machine raised it, so a healthy renew never calls agent-notify. Only a lapse read on the
    /// remote that decides pages (read_on): backup is written best effort, so a machine that reaches only
    /// backup may read an old expiry while the holder renews on origin.
    fn outside(&self, holder: &str, exp: i64) {
        if holder.is_empty() || holder == "-" {
            return;
        }
        let (me, name) = (&self.me, &self.name);
        let mark = self.sync.join(format!("paged-{name}"));
        let key = format!("fleet-lease-lapsed:{name}");
        let decides = if self.url_of("origin").is_some() {
            "origin"
        } else {
            "backup"
        };
        let notify = fleet_base::env_set("FLEET_LEASE_NOTIFY").unwrap_or_else(|| {
            fleet_base::which("agent-notify").map_or_else(
                || {
                    format!(
                        "{}/.local/bin/agent-notify",
                        agent_core::session::home().display()
                    )
                },
                |p| p.display().to_string(),
            )
        });
        let quiet = |c: &mut Command| {
            let _ = fleet_base::status(
                c.stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null()),
            );
        };
        if self.pinned()
            && holder != me
            && self.read_on == decides
            && exp + LAPSE_PAGE_S <= self.now()
        {
            if !agent_core::paths::executable(Path::new(&notify)) {
                eprintln!("fleet-lease: {holder} stopped renewing the pinned {name} lease, and no agent-notify at {notify} pages it");
                return;
            }
            let body = format!("{holder} holds the pinned {name} lease and stopped renewing it: it lapsed at {}, seen from {me}. Dispatch, Sentinel and agent-web run nowhere until {holder} is back, or until you pin another host: fleet-lease pin <host>.", hm(exp));
            let title = format!("Fleet lease holder down: {holder}");
            quiet(Command::new(&notify).args([
                "-p", "urgent", "-k", "safety", "-d", &key, "-t", &title, &body,
            ]));
            if !mark.exists() {
                println!("fleet-lease: paged urgent: {holder} stopped renewing the pinned {name} lease (lapsed at {})", hm(exp));
            }
            // lossy: a lost mark only re-prints the page line on the next run; the page itself went out.
            let _ = std::fs::write(&mark, "");
        } else if mark.exists() && (holder == me || exp > self.now() || !self.pinned()) {
            if agent_core::paths::executable(Path::new(&notify)) {
                quiet(Command::new(&notify).args(["clear", "-d", &key]));
            }
            if std::fs::remove_file(&mark).is_ok() {
                println!("fleet-lease: cleared the holder-down page: {holder} holds the {name} lease again");
            }
        }
    }

    /// renew_one's take: whether this machine holds the lease after it.
    fn renew_take(&mut self) -> bool {
        let me = self.me.clone();
        match self.take(&me) {
            Took::Held => true,
            Took::Other => {
                self.unpublish();
                if self.held_to <= self.now() {
                    println!("fleet-lease: {}", self.held_by());
                }
                false
            }
            // No remote took the write: keep what the last write says until it lapses, and say so. On
            // the holder (a live record, or a pinned lease its record names, which no other machine
            // takes) the renewal failed, so the unit fails too: silent, the pinned lease lapsed on
            // razer-laptop with three empty runs in the journal (2026-12-22, ar-11311). A lapsed
            // unpinned lease is no longer this machine's to renew.
            _ => {
                let holds = self.held(0);
                eprintln!(
                    "fleet-lease: {me} could not renew or take the {} lease: {}",
                    self.name, self.take_why
                );
                if holds || (self.own_record() && self.pinned()) {
                    self.failed = true;
                }
                holds
            }
        }
    }

    /// The current lease, renewed when held, taken when free and this machine may, and its units started
    /// or stopped to match; off the holder, the holder-down page.
    fn renew_one(&mut self) {
        (self.holder, self.held_to, self.read_on) = (String::new(), 0, String::new());
        let me = self.me.clone();
        // Not a peer, or never a holder: this machine runs none of the holder's units. A no-lease peer still
        // reads who holds it, so `holder` there names the machine agent-web runs on (agent-web-shot --login).
        if !self.peer() {
            self.follow(false);
            self.unpublish();
            return;
        }
        let off = |l: &mut Lease| {
            l.observe();
            l.follow(false);
            l.unpublish();
            l.outside(&l.holder.clone(), l.held_to);
        };
        if self.nolease().is_file() {
            return off(self);
        }
        let holds;
        if self.held(TTL_S / 2) {
            holds = self.verify();
            if !holds {
                self.unpublish();
            }
        // A holder keeps renewing what it holds even if a tool lapsed (a locked rbw): only a machine that
        // lacks what the lease needs does not take it, so the lanes there never start and fail.
        } else if !self.held(0) && self.lacks().is_some() {
            return off(self);
        } else {
            holds = self.renew_take();
        }
        self.follow(holds);
        if holds {
            self.outside(&me, 0);
        } else {
            self.outside(&self.holder.clone(), self.held_to);
        }
    }

    /// lease.git removed once its shallow list passes FLEET_LEASE_SHALLOW_MAX lines; the next fetch makes
    /// it again. It only caches tips the remotes hold, and each fetch --depth=1 of a tip another machine
    /// wrote adds a line every later fetch and push uploads: razer-laptop's 13,763 lines (about 700 KB a
    /// call) made its renewals overrun and the pinned lease lapse (2026-12-21, ar-11146). Renamed aside
    /// before the rm: a half-removed lease.git is no repo, so `git -C` there would find the store above it.
    fn drop_cache(&self) {
        let max = crate::env_i64("FLEET_LEASE_SHALLOW_MAX", 32); // limit(size): a cache reset size, no work waits on it
        let n = std::fs::read_to_string(self.ldir.join("shallow"))
            .map_or(0, |s| s.lines().count() as i64);
        if n > max {
            let old = self.ldir.with_extension("git.old");
            let _ = std::fs::remove_dir_all(&old);
            #[allow(
                clippy::disallowed_methods,
                reason = "moves the lease.git directory aside before its rm"
            )]
            let moved = std::fs::rename(&self.ldir, &old);
            if moved.is_ok() {
                let _ = std::fs::remove_dir_all(&old);
            }
        }
    }

    /// Every lease, under one lock, so the timer and a gate never race each other.
    pub(super) fn cmd_renew(&mut self) -> i32 {
        // A no-lease peer locks too: it reads the lease into lease.git, which drop_cache may remove.
        if self.peer() && !self.lock() {
            let wait = crate::env_i64("FLEET_LEASE_LOCK_WAIT_S", 30);
            eprintln!(
                "fleet-lease: the lease lock is busy past {wait}s (a gate or renew still holds {}), so {} renews no lease this time",
                self.sync.join("lease.lock").display(),
                self.me
            );
            return 1;
        }
        self.drop_cache();
        for l in self.leases.clone() {
            self.use_lease(&l);
            self.renew_one();
        }
        i32::from(self.failed)
    }

    /// `--lane <lane>` points at the lease that lane's conf names, as its gate does: Some(rc) when the
    /// verb is done already (an every-node lane is 0, a bad name a usage error).
    fn pick_lane(&mut self, verb: &str, args: &[String]) -> Option<i32> {
        if args.first().is_none_or(|a| a != "--lane") {
            return None;
        }
        let lane = args.get(1).map_or("", String::as_str);
        if !lane_word(lane) {
            return Some(die(&format!("usage: fleet-lease {verb} --lane <lane>")));
        }
        if !self.singleton(lane) {
            return Some(0);
        }
        let name = self.lease_of(lane);
        self.use_lease(&name);
        None
    }

    /// held's exit code and message: the lease as this machine last wrote or read it, no network or lock.
    fn held_answer(&self) -> (i32, String) {
        let (me, name) = (&self.me, &self.name);
        if self.held(0) {
            return (0, String::new());
        }
        if self.nolease().is_file() {
            return (
                1,
                format!(
                    "fleet-lease: {me} never holds the {name} lease ({})",
                    self.nolease().display()
                ),
            );
        }
        if !self.peer() {
            return (2, format!("fleet-lease: {} is not a peer clone (store-sync join), so {me} cannot hold the {name} lease", self.store.display()));
        }
        let rec = self.record();
        if let Some((h, e, r)) = &rec {
            if e.parse::<i64>().is_ok_and(|e| e > self.now()) {
                return (
                    1,
                    format!(
                        "fleet-lease: {h} holds the {name} lease until {} (on {r})",
                        hm(e.parse().unwrap_or(0))
                    ),
                );
            }
        }
        let last = match rec.map(|r| r.1).filter(|e| !e.is_empty()) {
            Some(e) => format!(
                " (the last one read lapsed at {})",
                e.parse().map_or(e.clone(), hm)
            ),
            None => String::new(),
        };
        (2, format!("fleet-lease: no machine is known to hold the {name} lease{last}: fleet-lease status --lease {name}"))
    }

    /// For callers that must answer fast (agentctl liveness, a hand fleet-dispatch verb): exit 0 this
    /// machine holds it, 1 another does, 2 no holder known.
    pub(super) fn cmd_held(&mut self, args: &[String]) -> i32 {
        if let Some(rc) = self.pick_lane("held", args) {
            return rc;
        }
        let (rc, msg) = self.held_answer();
        if !msg.is_empty() {
            println!("{msg}");
        }
        rc
    }

    /// held's exit code, its message on stderr, and on stdout only the epoch the holder's tenure began (a
    /// verdict a runner wrote before it belongs to an older tenure, ar-4272). Unlike held, a lapsed record
    /// that names another machine exits 1: this one's tenure ended when that one's began (ar-11049).
    pub(super) fn cmd_tenure(&mut self, args: &[String]) -> i32 {
        if let Some(rc) = self.pick_lane("tenure", args) {
            return rc;
        }
        let (mut rc, msg) = self.held_answer();
        if !msg.is_empty() {
            eprintln!("{msg}");
        }
        if rc == 2 && self.record().is_some_and(|(h, _, _)| h != self.me) {
            let h = self.record().map(|r| r.0).unwrap_or_default();
            eprintln!(
                "fleet-lease: {} last read the {} lease on {h}, so it is off the holder",
                self.me, self.name
            );
            rc = 1;
        }
        if rc != 0 {
            return rc;
        }
        let since = std::fs::read_to_string(self.since()).unwrap_or_default();
        if let Some(t) = since
            .lines()
            .next()
            .filter(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()))
        {
            println!("{t}");
        }
        0
    }

    /// The live holder this machine last read, alone; exit 2 with none.
    pub(super) fn cmd_holder(&self) -> i32 {
        match self.record() {
            Some((h, e, _)) if e.parse::<i64>().is_ok_and(|e| e > self.now()) => {
                println!("{h}");
                0
            }
            _ => 2,
        }
    }

    /// Each remote the store names, fetched: None when it did not answer.
    fn read_remotes(&mut self) -> Vec<Read> {
        let _ = self.lock();
        let mut v = Vec::new();
        for r in ["origin", "backup"] {
            if self.url_of(r).is_none() {
                continue;
            }
            if !self.fetch(r) {
                v.push((r, None));
                continue;
            }
            let (tip, h, e) = self.read_lease(r);
            v.push((r, Some((tip.is_some(), (h != "-").then_some(h), e))));
        }
        v
    }

    /// status --json: this machine's view and each remote's read.
    fn status_json(&self, reads: &[Read], t: i64) -> Value {
        let remotes = reads
            .iter()
            .map(|(r, read)| {
                let mut o = vec![("remote".to_string(), Value::Str(r.to_string()))];
                o.push(("reached".into(), Value::Bool(read.is_some())));
                if let Some((_, h, e)) = read {
                    o.push(("holder".into(), h.clone().map_or(Value::Null, Value::Str)));
                    o.push(("expires".into(), Value::Num(*e as f64)));
                    o.push(("live".into(), Value::Bool(*e > t)));
                }
                Value::Obj(o)
            })
            .collect();
        Value::Obj(vec![
            ("me".into(), Value::Str(self.me.clone())),
            ("lease".into(), Value::Str(self.name.clone())),
            ("held".into(), Value::Bool(self.held(0))),
            ("pinned".into(), Value::Bool(self.pinned())),
            ("candidate".into(), Value::Bool(!self.nolease().is_file())),
            ("remotes".into(), Value::Arr(remotes)),
        ])
    }

    /// Who holds it, until when, on which remote.
    pub(super) fn cmd_status(&mut self, json: bool) -> i32 {
        let t = self.now();
        let reads = self.read_remotes();
        let (me, name) = (self.me.clone(), self.name.clone());
        if json {
            println!("{}", self.status_json(&reads, t).to_json());
            return 0;
        }
        if self.held(0) {
            println!("this machine ({me}) holds the {name} lease");
        } else if self.nolease().is_file() {
            println!(
                "this machine ({me}) never holds the {name} lease ({})",
                self.nolease().display()
            );
        } else {
            println!("this machine ({me}) does not hold the {name} lease");
        }
        if self.pinned() {
            println!("the {name} lease is pinned: it moves only by fleet-lease pin <host>");
        }
        for (r, read) in reads {
            match read {
                None => println!("{r}: did not answer"),
                Some((false, _, _)) => println!("{r}: no lease yet"),
                Some((true, h, e)) => {
                    let h = h.unwrap_or_else(|| "-".into());
                    if e <= t && self.pinned() {
                        println!("{r}: pinned to {h}, whose lease lapsed at {}: its singletons run nowhere", hm(e));
                    } else if e <= t {
                        println!("{r}: free, {h}'s lease lapsed at {}", hm(e));
                    } else {
                        let mine = if h == me { " (this machine)" } else { "" };
                        println!("{r}: {h} holds it until {}{mine}", hm(e));
                    }
                }
            }
        }
        0
    }

    /// The watch probe, from any machine: the lease as the remote that decides (the first that answers)
    /// holds it. A fault is no holder, the expiry closing in (the renewer writes with half the TTL left, so
    /// a live one never gets within MARGIN_S), or this machine's own record disagreeing with the remote
    /// about whether this machine holds it. Another machine holding the lease is a state.
    pub(super) fn cmd_check(&mut self) -> i32 {
        let reads = self.read_remotes();
        let Some((r, (_, holder, exp))) =
            reads.into_iter().find_map(|(r, read)| read.map(|x| (r, x)))
        else {
            println!("unreadable: no lease remote answered");
            return 2;
        };
        let (t, me, name, held) = (self.now(), &self.me, &self.name, self.held(0));
        let mut faults = Vec::new();
        if held != (holder.as_deref() == Some(me.as_str())) {
            faults.push(if held {
                format!("{me} holds the {name} lease on its own record, but {r} names {}", holder.as_deref().unwrap_or("no one"))
            } else {
                format!("{r} names {me} as holder of the {name} lease, but its own record does not (fleet-lease held --lease {name})")
            });
        }
        match &holder {
            None => faults.push(format!("{r} names no holder of the {name} lease")),
            Some(h) if exp <= t => {
                let utc = exp.rem_euclid(fleet_base::clock::DAY);
                faults.push(format!("{r} lease lapsed at {:02}:{:02} UTC, so the renewer on {h} has stopped (fleet-lease.timer)", utc / 3600, utc % 3600 / 60));
            }
            Some(h) if exp - t < MARGIN_S => {
                faults.push(format!("{r} lease expires in {}s, so the renewer on {h} has stopped (fleet-lease.timer)", exp - t));
            }
            _ => {}
        }
        let failed = !faults.is_empty();
        print_lines(faults);
        i32::from(failed)
    }

    /// The human moves the lease (fleet by default) to `to`. Origin must answer and take the write;
    /// backup follows it as take does. Then renew runs on the old holder (verify stops its singletons)
    /// and on `to` (it renews what now names it and starts them), each best effort: a holder that is down
    /// stops nothing, and its record says the pin once it is back. An agent session is refused: an agent
    /// never moves the lease (2026-12-15).
    pub(super) fn cmd_pin(&mut self, args: &[String]) -> i32 {
        let to = match args {
            [to] if lane_word(to)
                && to.starts_with(|c: char| c.is_ascii_alphanumeric())
                && !to.contains('@') =>
            {
                to.clone()
            }
            _ => return die("usage: fleet-lease pin <host> [--lease L]"),
        };
        let (me, name) = (self.me.clone(), self.name.clone());
        if let Some(h) = agent_core::settings::agent_session() {
            eprintln!("fleet-lease: an agent session ({h}) never moves the {name} lease: the human runs fleet-lease pin {to} (ask with capability: fleet-lease-pin)");
            return 1;
        }
        if let Err(rc) = pin_target(&to) {
            return rc;
        }
        if self.url_of("origin").is_none() {
            return die("the store has no origin remote, so no pin can be written");
        }
        let exp = self.now() + TTL_S;
        self.pin_by = Some(me.clone());
        let _ = self.lock(); // keeps the timer's drop_cache out; past the wait the human's pin still writes, never refused
        let rc = self.take_on("origin", exp, true, &to);
        if rc != Took::Held {
            return die(&format!(
                "origin did not take the pin ({rc:?}): fleet-lease status --lease {name}"
            ));
        }
        let old = self.prev.clone();
        // Saved before backup is written, as take does: that write can hang (ar-11143).
        self.save(&to, exp, "origin");
        // A pin here starts this machine's tenure, as a take would; its renew below finds the lease held.
        if to == me {
            self.tenure(&to, true, &old);
        }
        if self.url_of("backup").is_some() && self.take_on("backup", exp, true, &to) != Took::Held {
            eprintln!("fleet-lease: backup did not take the pin; renew on {to} writes it there with the next take");
        }
        println!(
            "fleet-lease: pinned the {name} lease to {to} (was {})",
            if old.is_empty() { "-" } else { &old }
        );
        self.lock = None; // each renew below takes the lock itself
        let mut hosts = vec![old.clone()];
        if to != old {
            hosts.push(to);
        }
        for h in hosts.iter().filter(|h| !h.is_empty() && *h != "-") {
            renew_on(h, &me);
        }
        0
    }

    /// Each change of holder of the lease and each pin, oldest first, as "<local time> <subject> (written
    /// on <machine>)", from the lease branch on origin (backup when origin does not answer) since
    /// FLEET_LEASE_LOG_DAYS (14) ago. The branch moves only by fast-forward, so it holds every write in
    /// order; this machine's lease.git does not: it fetches each tip shallow, so a pin renewed over before
    /// its next fetch never reaches it (ar-10228).
    pub(super) fn cmd_log(&self) -> i32 {
        let days = crate::env_i64("FLEET_LEASE_LOG_DAYS", 14); // mechanism: the window a diagnosis read prints
        let tmp = Scratch(std::env::temp_dir().join(format!(
            "fleet-lease-log.{}.{}",
            std::process::id(),
            fleet_base::clock::nanos()
        )));
        let git = || {
            let mut g = Command::new("git");
            g.arg("-C").arg(&tmp.0);
            g
        };
        if !ok(Command::new("git")
            .args(["init", "-q", "--bare"])
            .arg(&tmp.0))
        {
            return die("cannot make a scratch repo");
        }
        let refspec = format!("+{}:refs/log", self.refname());
        for r in ["origin", "backup"] {
            let Some(u) = self.url_of(r) else { continue };
            // bounded: the window's writes; the fleet branch's 14,696 commits came in 12 s, 5 MB (2026-12-18).
            // A branch with no write in the window fails the windowed fetch ("error processing shallow
            // info"), so the tip alone then says who wrote it last and when.
            let fetch = |depth: &str| {
                let mut f = self.net(r);
                f.arg("-C").arg(&tmp.0).args([
                    "fetch",
                    "-q",
                    "--no-write-fetch-head",
                    depth,
                    &u,
                    &refspec,
                ]);
                ok(&mut f)
            };
            if fetch(&format!("--shallow-since={days} days ago")) || fetch("--depth=1") {
                break;
            }
        }
        if !ok(git().args(["rev-parse", "-q", "--verify", "refs/log"])) {
            return die(&format!("could not fetch the {0} lease branch from origin or backup: fleet-lease status --lease {0}", self.name));
        }
        let mut log = git();
        log.args([
            "log",
            "--reverse",
            "--date=format-local:%F %T",
            "--format=%cd %ce %s",
            "refs/log",
        ])
        .stdin(Stdio::null());
        let text = fleet_base::output(&mut log)
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        print_lines(moves(&text))
    }
}

/// The lines of `git log --format='%cd %ce %s'` (date and time first) where the holder changes or a pin
/// was written, as "<date> <time> <subject> (written on <machine>)".
pub(super) fn moves(log: &str) -> Vec<String> {
    let (mut out, mut last) = (Vec::new(), String::new());
    for line in log.lines() {
        let mut f = line.splitn(4, ' ');
        let (d, t, email, s) = (
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
            f.next().unwrap_or(""),
        );
        let h = s.split(' ').next().unwrap_or("").to_string();
        if h != last || s.contains(", pinned by ") {
            let w = email.strip_prefix("fleet-lease@").unwrap_or(email);
            out.push(format!("{d} {t} {s} (written on {w})"));
            last = h;
        }
    }
    out
}

/// pin's check of `to`: a pinned lease never moves on its own, so a typo or a machine that never renews
/// would leave every singleton down. Refuse a host with no fleet-node record, or one that never holds
/// the lease; warn on one not lease-ready.
fn pin_target(to: &str) -> Result<(), i32> {
    let rec = match agent_core::store::dir("lease-ready") {
        Ok(d) => d.join(to),
        Err(e) => return Err(die(&format!("cannot find the lease-ready records: {e}"))),
    };
    if !rec.is_file() {
        return Err(die(&format!("{to} has no lease-ready record (a typo, or fleet-node publish never ran there): fleet-node peers lists the machines")));
    }
    let r = fleet_base::json::parse(&std::fs::read_to_string(&rec).unwrap_or_default())
        .unwrap_or_default();
    let is_false = |k: &str| matches!(r.get(k), Some(Value::Bool(false)));
    if is_false("candidate") {
        return Err(die(&format!("{to} never holds the lease (its .sync/no-lease marker): fleet-node peers --names lists the ones that do")));
    }
    if is_false("ready") {
        let need = match r.get("needs") {
            Some(Value::Arr(a)) if !a.is_empty() => a[0].text(),
            _ => "see fleet-node ready there".into(),
        };
        eprintln!("fleet-lease: {to} is not lease-ready ({need}); pinning anyway");
    }
    Ok(())
}

/// After a pin, renew on host `h`, best effort. This machine (`me`) runs this binary itself, the one
/// that wrote the pin, never another on PATH.
fn renew_on(h: &str, me: &str) {
    let mut run = if h == me {
        let exe = fleet_base::checkout::own_exe();
        let mut c =
            Command::new(exe.map_or_else(|_| "fleet-lease".into(), |p| p.display().to_string()));
        c.arg("renew");
        c
    } else {
        let mut c = Command::new(fleet_store::hosts::host_run());
        c.args([h, "fleet-lease", "renew"]).env("FLEET_HOST", me);
        c
    };
    let rc = fleet_base::status(&mut run).map_or(127, fleet_base::rc_of);
    if rc == 0 {
        println!("fleet-lease: renewed on {h}");
    } else {
        eprintln!("fleet-lease: renew on {h} failed (exit {rc}: it is down, refused ssh, or its renew said why above): its fleet-lease.timer picks the pin up within a minute of it coming back");
    }
}

/// A scratch dir removed when it goes out of scope.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
