//! The lease on the store's remotes: fetch its tip into this machine's own bare repo, read it, write a
//! new one by a push without force, and take it (origin decides while it answers, backup follows).

use super::{Lease, TTL_S};
use std::io::Write;
use std::process::{Command, Stdio};

/// What [`Lease::take`] and [`Lease::take_on`] found: this machine (or the pinned host) holds it, another
/// holds it, the remote did not answer, it refused both writes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Took {
    Held,
    Other,
    NoAnswer,
    Refused,
}

/// `cmd`'s stdout with the trailing newline gone, None unless it exits 0; `input` goes to its stdin.
fn out(cmd: &mut Command, input: Option<&str>) -> Option<String> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    let mut child = fleet_base::spawn(cmd).ok()?;
    if let (Some(text), Some(mut w)) = (input, child.stdin.take()) {
        let _ = w.write_all(text.as_bytes());
    }
    let o = child.wait_with_output().ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim_end().to_string())
}

/// `cmd` exits 0, its output thrown away.
pub(super) fn ok(cmd: &mut Command) -> bool {
    out(cmd, None).is_some()
}

impl Lease {
    /// git in the lease cache, with no hooks and this machine as the committer.
    fn lgit(&self) -> Command {
        let mut g = Command::new("git");
        g.arg("-C").arg(&self.ldir).args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=fleet-lease",
            "-c",
            &format!("user.email=fleet-lease@{}", self.me),
        ]);
        g
    }

    /// git for `remote` as store-remote.sh's `net` runs it, sharing store-sync's connection.
    pub(super) fn net(&self, remote: &str) -> Command {
        crate::store_remote::net(remote, &self.key, true)
    }

    /// The remote's URL: store.env's, else the store clone's own.
    pub(super) fn url_of(&self, remote: &str) -> Option<String> {
        let u = if remote == "origin" {
            &self.urls.0
        } else {
            &self.urls.1
        };
        if !u.is_empty() {
            return Some(u.clone());
        }
        let mut g = Command::new("git");
        g.arg("-C")
            .arg(&self.store)
            .args(["remote", "get-url", remote]);
        out(&mut g, None).filter(|u| !u.is_empty())
    }

    fn rref(&self, remote: &str) -> String {
        format!("refs/lease/{remote}/{}", self.name)
    }

    /// Its lease tip into refs/lease/<remote>/<lease>, removed when it has none. A tip this machine
    /// already has (its own last write) costs one ls-remote; any other comes in shallow.
    pub(super) fn fetch(&self, remote: &str) -> bool {
        let Some(u) = self.url_of(remote) else {
            return false;
        };
        if !self.ldir.is_dir() {
            let mut init = Command::new("git");
            if !ok(init.args(["init", "-q", "--bare"]).arg(&self.ldir)) {
                return false;
            }
        }
        let Some(tip) = out(
            self.net(remote).args(["ls-remote", &u, &self.refname()]),
            None,
        ) else {
            return false;
        };
        let tip = tip.split_whitespace().next().unwrap_or_default();
        let local = self.rref(remote);
        if tip.is_empty() {
            ok(self.lgit().args(["update-ref", "-d", &local]));
            true
        } else if ok(self
            .lgit()
            .args(["cat-file", "-e", &format!("{tip}^{{commit}}")]))
        {
            ok(self.lgit().args(["update-ref", &local, tip]))
        } else {
            let mut f = self.net(remote);
            f.arg("-C").arg(&self.ldir).args([
                "fetch",
                "-q",
                "--depth=1",
                "--no-write-fetch-head",
                &u,
            ]);
            ok(f.arg(format!("+{}:{local}", self.refname())))
        }
    }

    /// The lease as last fetched from `remote`: its tip, holder ("-" for none) and expiry (0 for none).
    pub(super) fn read_lease(&self, remote: &str) -> (Option<String>, String, i64) {
        let mut rev = self.lgit();
        let Some(tip) = out(
            rev.args(["rev-parse", "-q", "--verify", &self.rref(remote)]),
            None,
        ) else {
            return (None, "-".into(), 0);
        };
        let body =
            out(self.lgit().args(["show", &format!("{tip}:lease")]), None).unwrap_or_default();
        let get = |k: &str| {
            body.lines()
                .find_map(|l| l.strip_prefix(k))
                .unwrap_or_default()
                .to_string()
        };
        let h = get("holder=");
        let e = get("expires=").parse().unwrap_or(0);
        (Some(tip), if h.is_empty() { "-".into() } else { h }, e)
    }

    /// A lease commit on `parent` naming `who` until `exp`, pushed to `remote` without force: true only
    /// when the remote took it.
    fn push(&self, remote: &str, parent: Option<&str>, exp: i64, who: &str) -> bool {
        let mut msg = format!("{who} holds {} until {}", self.name, super::hm(exp));
        if let Some(by) = &self.pin_by {
            msg.push_str(&format!(", pinned by {by}"));
        }
        let lease = format!("holder={who}\nexpires={exp}\n");
        let Some(blob) = out(
            self.lgit().args(["hash-object", "-w", "--stdin"]),
            Some(&lease),
        ) else {
            return false;
        };
        let Some(tree) = out(
            self.lgit().arg("mktree"),
            Some(&format!("100644 blob {blob}\tlease\n")),
        ) else {
            return false;
        };
        let mut commit = self.lgit();
        commit.args(["commit-tree", &tree]);
        if let Some(p) = parent {
            commit.args(["-p", p]);
        }
        let (Some(c), Some(u)) = (out(commit.args(["-m", &msg]), None), self.url_of(remote)) else {
            return false;
        };
        let mut p = self.net(remote);
        ok(p.arg("-C")
            .arg(&self.ldir)
            .args(["push", "-q", &u, &format!("{c}:{}", self.refname())]))
    }

    /// This machine (or `who`, a pin) holds the lease on `remote` until `exp`, or another holds it
    /// (holder, held_to; for a pinned lease, lapsed or not). With `over` it writes whatever is there.
    /// prev is the holder the last fetch read. A pinned lease with no holder yet is taken, so a new
    /// store bootstraps.
    pub(super) fn take_on(&mut self, remote: &str, exp: i64, over: bool, who: &str) -> Took {
        for _ in 0..2 {
            if !self.fetch(remote) {
                return Took::NoAnswer;
            }
            let (tip, h, e) = self.read_lease(remote);
            self.prev = h.clone();
            if !over
                && tip.is_some()
                && h != "-"
                && h != self.me
                && (self.pinned() || e > self.now())
            {
                (self.holder, self.held_to) = (h, e);
                return Took::Other;
            }
            if self.push(remote, tip.as_deref(), exp, who) {
                return Took::Held;
            }
            // Rejected: another machine moved the branch since the fetch; the next fetch reads who.
        }
        // It answered but never took a write: no other remote may decide for it.
        Took::Refused
    }

    /// This machine (or `who`, a pin) holds the lease (on source), another does (holder, held_to), or no
    /// remote answered with a lease to go by or took the write (take_why says which). origin decides
    /// while it answers, and its holder's lease goes over backup's.
    pub(super) fn take(&mut self, who: &str) -> Took {
        let exp = self.now() + TTL_S;
        let mine = self.own_record();
        (self.holder, self.held_to, self.source, self.take_why) =
            (String::new(), 0, String::new(), String::new());
        let mut o = "the store names no origin";
        if self.url_of("origin").is_some() {
            match self.take_on("origin", exp, false, who) {
                Took::Held => {
                    // Saved before backup is written: that write can hang until the unit's timeout kills
                    // this run, and a record saved after it then read lapsed while origin named this
                    // machine (ar-11143).
                    self.source = "origin".into();
                    self.save(who, exp, "origin");
                    let prev = self.prev.clone();
                    self.tenure(who, mine, &prev);
                    if self.url_of("backup").is_some() {
                        self.take_on("backup", exp, true, who);
                    }
                    return Took::Held;
                }
                Took::Other => {
                    let (h, e) = (self.holder.clone(), self.held_to);
                    self.save(&h, e, "origin");
                    self.read_on = "origin".into();
                    return Took::Other;
                }
                Took::Refused => {
                    self.take_why =
                        "origin answered but refused both writes of the lease branch".into();
                    return Took::NoAnswer;
                }
                Took::NoAnswer => o = "origin did not answer",
            }
        }
        if self.url_of("backup").is_none() {
            self.take_why = format!("{o} and the store names no backup");
            return Took::NoAnswer;
        }
        self.take_backup(who, exp, mine, o)
    }

    /// take's fallback when origin did not answer: backup's write, where `o` says why origin failed.
    fn take_backup(&mut self, who: &str, exp: i64, mine: bool, o: &str) -> Took {
        match self.take_on("backup", exp, false, who) {
            Took::Held => {
                self.source = "backup".into();
                self.save(who, exp, "backup");
                let prev = self.prev.clone();
                self.tenure(who, mine, &prev);
                Took::Held
            }
            // A write backup missed leaves it behind origin, so a read older than this machine's record
            // never replaces it: the record stands, another's lease (live or pinned) or nothing to go by.
            Took::Other if self.outlives(self.held_to) => {
                let (h, e, _) = self.record().unwrap_or_default();
                self.held_to = e.parse().unwrap_or(0);
                self.holder = h;
                if self.holder != self.me && (self.held_to > self.now() || self.pinned()) {
                    return Took::Other;
                }
                self.take_why =
                    format!("{o}, and backup's lease is older than this machine's record");
                Took::NoAnswer
            }
            Took::Other => {
                let (h, e) = (self.holder.clone(), self.held_to);
                self.save(&h, e, "backup");
                self.read_on = "backup".into();
                Took::Other
            }
            Took::NoAnswer => {
                self.take_why = format!("{o}, nor did backup");
                Took::NoAnswer
            }
            Took::Refused => {
                self.take_why = format!("{o}, and backup answered but refused both writes");
                Took::NoAnswer
            }
        }
    }

    /// Record who holds the lease, writing nothing, on a machine that may not take it (no-lease, or
    /// lacking what it needs). Without it `held` there says no holder is known (exit 2), which liveness
    /// and the stop hook read as a fault, and `holder` names none.
    pub(super) fn observe(&mut self) {
        for r in ["origin", "backup"] {
            if !self.fetch(r) {
                continue;
            }
            let (tip, h, e) = self.read_lease(r);
            if tip.is_some() {
                (self.holder, self.held_to, self.read_on) = (h.clone(), e, r.into());
                // backup may lag, so a read of it older than the record never replaces it (take, above).
                if e > self.now() && !(r == "backup" && self.outlives(e)) {
                    self.save(&h, e, r);
                }
            }
            return;
        }
    }

    /// False, the remote's holder saved, when the remote that decides names another holder than this
    /// machine: a pin made elsewhere. The holder renews only once half the TTL is gone, so without it a
    /// pin would leave both machines running the singletons for up to that long. Only the remote take
    /// writes first decides: backup alone when the store has no origin, never a backup read because
    /// origin did not answer, since a backup write a pin missed still names the old holder.
    pub(super) fn verify(&mut self) -> bool {
        let r = if self.url_of("origin").is_some() {
            "origin"
        } else {
            "backup"
        };
        if !self.fetch(r) {
            return true;
        }
        let (tip, h, e) = self.read_lease(r);
        if tip.is_none() || h == "-" || h == self.me {
            return true;
        }
        // A lapsed unpinned lease (tools) is free: this machine may have taken it on backup while origin was down.
        if !self.pinned() && e <= self.now() {
            return true;
        }
        self.save(&h, e, r);
        println!(
            "fleet-lease: {r} names {h} as the holder of the {} lease, so {} stops its singletons",
            self.name, self.me
        );
        (self.holder, self.held_to, self.read_on) = (h, e, r.into());
        false
    }
}
