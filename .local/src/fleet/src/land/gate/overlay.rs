//! A public dotfiles PR waits for the private row it needs (hc-1859). The private queue doc job runs this repo's main
//! against private main, so a public PR that adds what only a private row satisfies (an admission id, a QUEUE.md-checked
//! fact, a settings or flow row) turns private main red from its merge until that row lands. Why: 13716a44 went red
//! between public #4298, which named aq-pull-plan, and private #92, its row (2026-12-01).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use super::ctx::{cut, git, run, Ctx};
use super::{die, fail, handoff, hold, split, Gate};
use crate::land::outage;
use crate::land::plumb::{lastline, origin_owner, Forge};

/// The workflow that names the suites: the private repo calls it on every push to its main, with this repo's main.
pub const WORKFLOW: &str = ".github/workflows/queue-doc.yml";
/// A guard on one suite run, the workflow's own job timeout: a hung suite never holds the landing.
const SUITE_TIMEOUT: &str = "300"; // mechanism: a guard on a hung run
/// A guard on one fetch from the private forge, so an unreachable host falls back to the cached main (`private_main`) at
/// once. measured: about 1.1s a fetch of private main (6 runs, 2026-12-16).
const FETCH_TIMEOUT: &str = "30"; // mechanism: a guard on a hung fetch
/// A guard on one agent-core build, counted from when build-scope starts it. The wait for a build job has no limit:
/// it ends when a running build exits, and a limit on it failed a passed PR behind another session's 27 minute job (ar-11171).
/// The wait for room in the user slice is build-scope.sh's, and the landing is then refused, to be re-run (ar-11029).
/// measured: a cold dev build, which each gate's own target makes every build, took 145s, the fleet crate alone 130s
/// (razer-laptop at load 10, 2026-12-30, ar-12445); a no-op one 0s.
const BUILD_TIMEOUT: &str = "600"; // mechanism: a guard on a hung build, about 4x the cold build
/// A guard on one GitHub call for a CI build of agent-core: past it the gate builds here. measured: a download of the
/// 61M fleet-bin artifact took 21.5s (workstation, 2026-12-28).
const CI_TIMEOUT: &str = "120"; // mechanism: a guard on a hung download, about 6x the measured one

/// How often the PR is read for a conflict with the base while the build waits for its turn or runs.
/// No event says the base moved: a push to the forge reaches this host through no hook, so the one loop samples it.
const WATCH_SECS: u64 = 30; // mechanism: one fetch and a local merge-tree, about the pace of build-scope's own waiting line

/// The wait for a build's processes to exit after TERM, before KILL.
const END_SECS: u64 = 10; // mechanism: a guard on a build that ignores TERM

/// The public repo whose landings are checked, unless `AGENT_LAND_OVERLAY_REPO` names another.
pub const REPO: &str = "BlackNBrownStudios/.dotfiles";

/// The search for the open private PR whose first Item: line names the landing's item, under the owner given.
pub type Search = Box<dyn Fn(&Ctx, &str) -> Result<Option<String>, String>>;

/// What one gate reads from where it runs: its checkout, the environment and the forge. Read once a landing
/// (`Conf::from_env`), so a test gives each gate its own and runs them side by side.
pub struct Conf {
    /// The public repo whose landings are checked.
    pub repo: String,
    /// The private checkout they are checked against.
    pub private: String,
    /// The PR's checkout, where agent-land runs.
    pub dir: String,
    /// The directory the gate's `overlay.<pid>` goes in.
    pub root: PathBuf,
    /// A bats vendor directory tried before the checkout's own.
    pub vendor: String,
    pub fetch_timeout: String,
    pub suite_timeout: String,
    pub build_timeout: String,
    /// build-scope's wait for room in the user slice, "" for its own.
    pub room: String,
    /// How often the PR is read for a conflict while a build runs.
    pub watch: Duration,
    pub search: Search,
    /// Every line the gate printed, in order.
    said: RefCell<Vec<String>>,
}

impl Conf {
    pub fn from_env(c: &Ctx) -> Conf {
        let cache = crate::var_or("XDG_CACHE_HOME", &format!("{}/.cache", crate::var("HOME")));
        Conf {
            repo: crate::var_or("AGENT_LAND_OVERLAY_REPO", REPO),
            private: crate::var_or("AGENT_LAND_OVERLAY_PRIVATE", &c.priv_dir),
            dir: ".".into(),
            root: PathBuf::from(cache).join("agent-land"),
            vendor: crate::var("AGENT_LAND_OVERLAY_VENDOR"),
            fetch_timeout: FETCH_TIMEOUT.into(),
            suite_timeout: SUITE_TIMEOUT.into(),
            build_timeout: BUILD_TIMEOUT.into(),
            room: String::new(),
            watch: watch_tick(),
            search: Box::new(split::item_pr),
            said: RefCell::default(),
        }
    }

    /// Prints LINE, kept for `said`.
    fn say(&self, line: String) {
        println!("{line}");
        self.said.borrow_mut().push(line);
    }

    #[cfg(test)]
    fn said(&self) -> Vec<String> {
        self.said.borrow().clone()
    }
}

/// The suites the workflow TEXT runs from the public checkout.
fn suites(text: &str) -> BTreeSet<String> {
    let ok = |ch: char| ch.is_ascii_alphanumeric() || "_/.-".contains(ch);
    let mut out = BTreeSet::new();
    for at in text.split("public/tests/").skip(1) {
        let path = &at[..at.find(|ch| !ok(ch)).unwrap_or(at.len())];
        if let Some(end) = path.rfind(".bats").filter(|end| *end > 0) {
            out.insert(format!("tests/{}.bats", &path[..end]));
        }
    }
    out
}

/// The cases of one suite's TAP that failed or skipped (the workflow fails a skip too), or why it did not run. A failed
/// case carries a digest of its diagnostic (`failure`), so a case red at both the base and the head counts as new when it
/// fails differently. Why: with private main red on settings_registry's byte-for-byte case while #719 waited, #7048 and
/// #7102 each added drift under that same case name, both landed, and their three private halves could then only pass
/// together (ar-11865). A case whose drift should count prints all of it (that case runs diff, not cmp).
fn cases(suite: &str, tap: &str) -> Vec<String> {
    let plan = |l: &str| {
        l.strip_prefix("1..")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    if !tap.lines().any(plan) {
        return vec![format!("{suite}: did not run ({})", lastline(tap))];
    }
    let name = |l: &str| {
        let (n, rest) = l.split_once(' ')?;
        n.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| rest.to_string())
    };
    let red = |l: &str| match (l.strip_prefix("not ok "), l.strip_prefix("ok ")) {
        (Some(l), _) => name(l),
        (_, Some(l)) => name(l)?
            .rsplit_once(" # skip")
            .map(|(case, _)| format!("{case} (skipped)")),
        _ => None,
    };
    let lines: Vec<&str> = tap.lines().collect();
    let mut out = Vec::new();
    for (i, l) in lines.iter().copied().enumerate() {
        let Some(case) = red(l) else { continue };
        if !l.starts_with("not ok ") {
            out.push(format!("{suite}: {case}"));
            continue;
        }
        let detail = lines[i + 1..].iter().take_while(|d| d.starts_with('#'));
        let digest = crate::sha256::hex(failure(detail.copied()).as_bytes());
        out.push(format!("{suite}: {case} [detail {}]", &digest[..8]));
    }
    out
}

/// A failed case's `# ` lines as the same failure reads at any rev and in any run: bats' location lines go (a line moved
/// in the suite is no new failure) and a token under a temp dir reads `<tmp>` (bats and mktemp name one per run).
fn failure<'a>(detail: impl Iterator<Item = &'a str>) -> String {
    let located = |t: &str| {
        ["(in test file ", "(from function ", "in test file "]
            .iter()
            .any(|p| t.starts_with(p))
    };
    detail
        .map(|l| l.trim_start_matches('#').trim_start())
        .filter(|t| !located(t))
        .map(|t| {
            t.split(' ')
                .map(|w| {
                    if w.contains("/tmp/") || w.contains("bats-run-") {
                        "<tmp>"
                    } else {
                        w
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The reds of the head that the base does not have. A suite that skips, did not run or is missing at the head is never
/// the base's: it ran nothing, so it counts.
fn new_reds(base: &BTreeSet<String>, head: &BTreeSet<String>) -> Vec<String> {
    let ran_nothing = |l: &str| {
        l.ends_with(" (skipped)") || l.ends_with(": missing") || l.contains(": did not run ")
    };
    head.iter()
        .filter(|l| ran_nothing(l) || !base.contains(*l))
        .cloned()
        .collect()
}

/// Two clones that share their repo's objects (no worktree to register or reap) under the cache, and the bats the suites
/// load. The clones go when this drops, at every end of the gate.
struct Trees<'a> {
    c: &'a Ctx,
    conf: &'a Conf,
    /// The public base tip, whose CI build may be the landed tree's too (`ci_core`).
    base: String,
    dir: PathBuf,
    vendor: PathBuf,
    suites: BTreeSet<String>,
    /// The command paths the landing adds or deletes (`calls::changed`), read for private callers at every pair.
    changed: Vec<String>,
    /// The files and functions the landing deletes (`docs::gone`), read for docs that still name them at every pair.
    gone: docs::Gone,
    seen: HashMap<(String, String), BTreeSet<String>>,
}

impl Drop for Trees<'_> {
    fn drop(&mut self) {
        // The next gate's sweep takes what stays.
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A gate killed outright (SIGKILL, an OOM kill, a reboot) leaves its `overlay.<pid>`, a 1G build with it, so every
/// overlay entry in ROOT that is not a live gate's goes first (ar-10933).
fn sweep(root: &Path) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("overlay") else {
            continue;
        };
        let pid = rest.strip_prefix('.').and_then(|p| p.parse().ok());
        if !pid.is_some_and(crate::signals::running) {
            // What cannot be removed is tried again by the next gate.
            let _ = std::fs::remove_dir_all(e.path()).or_else(|_| std::fs::remove_file(e.path()));
        }
    }
}

fn has_bats(v: &Path) -> bool {
    let bats = v.join("bats-core/bin/bats");
    bats.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        && ["bats-support", "bats-assert"]
            .iter()
            .all(|d| v.join(d).is_dir())
}

impl<'a> Trees<'a> {
    // gate: none
    fn new(
        c: &'a Ctx,
        conf: &'a Conf,
        suites: BTreeSet<String>,
        (base, landed): (&str, &str),
    ) -> Gate<Trees<'a>> {
        let changed = calls::changed(&conf.dir, base, landed)?;
        let gone = docs::gone(&conf.dir, base, landed)?;
        let dir = conf.root.join(format!("overlay.{}", std::process::id()));
        sweep(&conf.root);
        if dir.exists() && std::fs::remove_dir_all(&dir).is_err()
            || std::fs::create_dir_all(&dir).is_err()
        {
            // gate: none
            return fail("overlay", format!("making {}", dir.display()));
        }
        let mut t = Trees {
            c,
            conf,
            base: base.to_string(),
            dir,
            vendor: PathBuf::new(),
            suites,
            changed,
            gone,
            seen: HashMap::new(),
        };
        let clone = |from: &str, to: &str| {
            git(&[
                "clone",
                "-q",
                "--shared",
                "--no-checkout",
                from,
                &t.path(to),
            ])
        };
        let at = &conf.dir;
        git(&[
            "-C",
            at,
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ])
        .and_then(|own| clone(&own, "pub"))
        .and_then(|_| clone(&conf.private, "priv"))
        // gate: none
        .or_else(|e| fail("overlay", format!("cloning the two trees: {e}")))?;
        t.vendor = t.bats()?;
        Ok(t)
    }

    fn path(&self, sub: &str) -> String {
        self.dir.join(sub).display().to_string()
    }

    /// The vendored bats of this checkout or the stowed one, else the ones the head's own setup steps vendor.
    // gate: none
    #[allow(
        clippy::disallowed_methods,
        reason = "moves the vendored tests and a built binary into the overlay"
    )]
    fn bats(&self) -> Gate<PathBuf> {
        let top = git(&["-C", &self.conf.dir, "rev-parse", "--show-toplevel"]).unwrap_or_default();
        let known = [
            self.conf.vendor.clone(),
            format!("{top}/tests/vendor"),
            format!("{}/tests/vendor", self.c.pub_dir),
        ];
        if let Some(v) = known
            .iter()
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .find(|v| has_bats(v))
        {
            return Ok(v);
        }
        let (public, vendor) = (self.path("pub"), self.dir.join("vendor"));
        git(&["-C", &public, "checkout", "-q", "--detach", &self.c.head])
            .and_then(|_| outage::set_up(&public, "HEAD"))
            .and_then(|_| {
                std::fs::rename(self.dir.join("pub/tests/vendor"), &vendor)
                    .map_err(|e| e.to_string())
            })
            // gate: none
            .or_else(|e| fail("overlay", format!("vendoring bats: {e}")))?;
        Ok(vendor)
    }

    /// The commit REF is on the private checkout's origin, fetched into its objects (a fetch of main also moves its
    /// origin/main). It is read from a ref this gate alone writes, never FETCH_HEAD: the fetch's turn on the lock ends
    /// with the fetch, so another fetch in the shared checkout could rewrite FETCH_HEAD before the read, and a gate read
    /// main as the private PR's head and refused a green change as "still red with #650 applied" (ar-11558).
    fn fetch(&self, r: &str) -> Result<String, String> {
        let own = format!("refs/agent-land/overlay/{}", std::process::id());
        let spec = format!("+{r}:{own}");
        let private = &self.conf.private;
        self.c
            .forge_pr(&["fetch", private, &self.conf.fetch_timeout, "origin", &spec])?;
        let sha = git(&[
            "-C",
            private,
            "rev-parse",
            "--verify",
            &format!("{own}^{{commit}}"),
        ]);
        // The commit stays in the objects the clones share; the ref is only the read.
        let _ = git(&["-C", private, "update-ref", "-d", &own]);
        sha
    }

    /// Private main as the private checkout's origin has it, fetched live, else the checkout's cached origin/main, which
    /// every fetch and dotfiles-autopull move. Why: the private forge answered 403 from 2026-12-12 to 12-14 and every
    /// public dotfiles landing stopped here, though the cached main answers the same question (ar-9726). The cache has no
    /// age bound: private main cannot move while its forge is down.
    fn private_main(&self) -> Gate<String> {
        let why = match self.fetch("main") {
            Ok(sha) => return Ok(sha),
            Err(why) => why,
        };
        let own = &self.conf.private;
        let Ok(sha) = git(&[
            "-C",
            own,
            "rev-parse",
            "-q",
            "--verify",
            "refs/remotes/origin/main^{commit}",
        ]) else {
            hold::pair_held(self.c, "fetching private main", "")?;
            // gate: al-overlay-gate
            return die(format!("overlay: fetching private main failed and {own} has no cached origin/main, nothing touched: {why}; re-run"));
        };
        let date = git(&["-C", own, "log", "-1", "--format=%cI", &sha])
            .unwrap_or_else(|_| "unknown".into());
        self.conf.say(format!("overlay: fetching private main failed ({why}), so the gate reads the cached origin/main {}, committed {date}", cut(&sha)));
        Ok(sha)
    }

    /// The cases red with HEAD (public, private) and green with BASE.
    fn new_in(&mut self, base: (&str, &str), head: (&str, &str)) -> Gate<Vec<String>> {
        let base = self.reds(base)?;
        Ok(new_reds(&base, &self.reds(head)?))
    }

    /// "<suite>: <case>" for each case that is red with the public tree at PUBLIC and the private one at PRIVATE.
    fn reds(&mut self, (public, private): (&str, &str)) -> Gate<BTreeSet<String>> {
        let key = (public.to_string(), private.to_string());
        if let Some(seen) = self.seen.get(&key) {
            return Ok(seen.clone());
        }
        self.core(public)?;
        let rows = self.path("priv");
        git(&["-C", &rows, "checkout", "-qf", "--detach", private])
            .and_then(|_| git(&["-C", &rows, "clean", "-qfd"]))
            // gate: none
            .or_else(|e| {
                fail(
                    "overlay",
                    format!("checking out private {}: {e}", cut(private)),
                )
            })?;
        let link = self.dir.join("pub/tests/vendor");
        if !link.exists() {
            // With no link no suite runs, which reads as red.
            let _ = std::os::unix::fs::symlink(&self.vendor, &link);
        }
        let mut reds: BTreeSet<String> = self
            .suites
            .iter()
            .flat_map(|s| self.suite(s, &rows))
            .collect();
        let (public, private) = (self.dir.join("pub"), self.dir.join("priv"));
        reds.extend(calls::missing(&public, &private, &self.changed)?);
        reds.extend(docs::named(&public, &private, &self.gone, &self.changed)?);
        self.seen.insert(key, reds.clone());
        Ok(reds)
    }

    fn suite(&self, suite: &str, rows: &str) -> Vec<String> {
        let public = self.dir.join("pub");
        if !public.join(suite).is_file() {
            return vec![format!("{suite}: missing")];
        }
        let mut cmd = Command::new("timeout");
        cmd.arg(&self.conf.suite_timeout);
        cmd.args(["nice", "tests/vendor/bats-core/bin/bats", "--tap", suite])
            .current_dir(public);
        for key in [
            "QUEUE_DOC_PRIVATE_REPO",
            "SETTINGS_PRIVATE_REPO",
            "DOTFILES_PRIVATE",
        ] {
            cmd.env(key, rows);
        }
        let (_, out, err) = run(&mut cmd);
        cases(suite, &format!("{out}{err}"))
    }

    /// The public clone checked out at REV, with REV's agent-core where its .local/bin/agent-core link points, built in
    /// the dev profile as queue-doc.yml builds it. Why: the tests' sandbox runs that link, the clone has no build, and
    /// every `agent-core settings` call there exited 127, so settings_registry.bats read red on both sides (ar-10754).
    /// Each REV builds once per gate, in the clones' own target: cargo hashes the clone's absolute path, so a target kept
    /// across landings was never reused and left about 1G each, 80G on hp-victus in two days (ar-10933).
    #[allow(
        clippy::disallowed_methods,
        reason = "moves the vendored tests and a built binary into the overlay"
    )]
    fn core(&self, rev: &str) -> Gate {
        let public = self.path("pub");
        git(&["-C", &public, "checkout", "-qf", "--detach", rev])
            .and_then(|_| git(&["-C", &public, "clean", "-qfd", "-e", "tests/vendor"]))
            // gate: none
            .or_else(|e| fail("overlay", format!("checking out {}: {e}", cut(rev))))?;
        // Read after the checkout: the link is REV's own, and a REV from before the one workspace points elsewhere.
        let bin = self.dir.join("pub/.local/bin");
        let into = bin.join(
            std::fs::read_link(bin.join("agent-core"))
                .unwrap_or_else(|_| "../src/target/release/agent-core".into()),
        );
        // The copy an earlier REV left outlives the clean (target/ is ignored), and must not run as this one's.
        let _ = std::fs::remove_file(&into);
        let manifest = format!("{public}/.local/src/fleet/Cargo.toml");
        if !Path::new(&manifest).is_file() {
            return Ok(());
        }
        let kept = self.dir.join(format!("core.{rev}"));
        if !kept.is_file() {
            match self.ci_core(rev) {
                Ok(ci) => {
                    std::fs::copy(&ci, &kept)
                        // gate: none
                        .or_else(|e| {
                            fail(
                                "overlay",
                                format!("keeping CI's agent-core for {}: {e}", cut(rev)),
                            )
                        })?;
                }
                Err(why) => {
                    self.build(rev, &manifest, &why)?;
                    std::fs::rename(self.dir.join("target/debug/agent-core"), &kept)
                        // gate: none
                        .or_else(|e| {
                            fail(
                                "overlay",
                                format!("building agent-core at {}: {e}", cut(rev)),
                            )
                        })?;
                }
            }
        }
        std::fs::create_dir_all(into.parent().unwrap_or(&bin))
            .and_then(|()| std::fs::copy(&kept, &into).map(|_| ()))
            // gate: none
            .or_else(|e| {
                fail(
                    "overlay",
                    format!("copying agent-core into the clone at {}: {e}", cut(rev)),
                )
            })
    }

    /// The agent-core a tests.yml run on REV, the base tip or the PR's head built (queue-bin's `fleet-bin` artifact) from
    /// the inputs REV has: the run wrote each input's git id beside the fronts (`fleet-bin.sh ids`, `fleet-bin.ids`), and
    /// each must be REV's (`same_inputs`), so a CI build of other inputs is never taken. Every run is tried in that order
    /// and the first that fits is taken. Why: the overlay gate waited 5 to 34 minutes for the host's build slot after
    /// green checks (#6887, #7164) to build what CI had built (ar-11875); and the landed tree `merged` writes has no run
    /// of its own, the head's run built the head with an older base, so it missed on the first input the base had moved
    /// since and was built here even under the rust-builds hold, while the base tip's merge-queue run fits it whenever
    /// the PR changes no input (#7631, #7639, #7644, ar-12467). Err says why none fits. CI's is a release build and this
    /// gate's a dev one: the suites read only what its verbs print, which the profile does not change.
    fn ci_core(&self, rev: &str) -> Result<PathBuf, String> {
        let (mut shas, mut ids) = (Vec::new(), Vec::new());
        for sha in [rev, self.base.as_str(), self.c.head.as_str()] {
            if shas.contains(&sha) {
                continue;
            }
            shas.push(sha);
            if let Some(id) = ci_run(self.conf, sha).filter(|id| !ids.contains(id)) {
                ids.push(id);
            }
        }
        if ids.is_empty() {
            return Err(format!(
                "no tests.yml run on {}, the base tip or the PR's head kept a fleet-bin artifact",
                cut(rev)
            ));
        }
        let mut whys = Vec::new();
        for id in &ids {
            match self.fits(rev, id) {
                Ok(core) => {
                    self.conf.say(format!(
                        "overlay: agent-core at {} is tests.yml run {id}'s build of the same inputs, so it builds nothing here",
                        cut(rev)
                    ));
                    return Ok(core);
                }
                Err(e) => whys.push(format!("run {id}: {e}")),
            }
        }
        Err(whys.join("; "))
    }

    /// Run ID's agent-core, downloaded once a gate, when its fleet-bin.ids are REV's inputs and it runs here.
    fn fits(&self, rev: &str, id: &str) -> Result<PathBuf, String> {
        let got = self.dir.join(format!("ci.{id}"));
        if !got.join("fleet-bin.ids").is_file() {
            let _ = std::fs::remove_dir_all(&got);
            gh(&[
                "run",
                "download",
                id,
                "-R",
                &self.conf.repo,
                "-n",
                "fleet-bin",
                "-D",
                &got.display().to_string(),
            ])
            .map_err(|e| format!("downloading its fleet-bin: {e}"))?;
        }
        let ids = std::fs::read_to_string(got.join("fleet-bin.ids"))
            .map_err(|_| "its fleet-bin has no fleet-bin.ids".to_string())?;
        same_inputs(&self.path("pub"), rev, &ids)?;
        let core = got.join("agent-core");
        std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("its agent-core: {e}"))?;
        super::ctx::out_or_why(Command::new(&core).arg("--version"))
            .map_err(|e| format!("its agent-core --version failed: {e}"))?;
        Ok(core)
    }

    /// The build, in its turn and scope on the host (`build-scope`), whose waiting line shows as it waits; cargo's
    /// own output is kept for the failure. WHY says why no CI build fits; while the rust-builds hold stands nothing
    /// starts (`hold::builds_held`).
    fn build(&self, rev: &str, manifest: &str, why: &str) -> Gate {
        hold::builds_held(
            self.c,
            &format!("overlay: agent-core at {} was not built here", cut(rev)),
            &format!("no CI build fits: {why}"),
        )?;
        self.conf.say(format!(
            "overlay: agent-core at {} builds here: {why}",
            cut(rev)
        ));
        let limit = &self.conf.build_timeout;
        let mut cmd = Command::new(format!("{}/build-scope", self.c.land_bin));
        cmd.args([
            &self.conf.room,
            limit,
            "sh",
            "-c",
            "exec \"$@\" 2>&1",
            "sh",
            "cargo",
            "build",
            "--profile",
            "dev",
            "--locked",
            "--quiet",
        ]);
        cmd.args(["--manifest-path", manifest, "--bin", "agent-core"]);
        cmd.env("CARGO_TARGET_DIR", self.dir.join("target"))
            .stdin(Stdio::null())
            .stderr(Stdio::inherit());
        let (rc, out) = match watched(self.c, &self.conf.dir, self.conf.watch, &mut cmd)? {
            Ok(o) => (
                crate::rc_of(o.status),
                String::from_utf8_lossy(&o.stdout).into_owned(),
            ),
            Err(e) => (127, e.to_string()), // mechanism: the shell's exit for a command that did not start
        };
        crate::signals::stop_if_caught();
        let why = match rc {
            0 => return Ok(()),
            // build-scope's two: a build job or the room never came, so cargo did not run.
            // gate: al-overlay-gate
            75 | 76 => {
                return die(format!(
                    "overlay: {}, so agent-core at {} was not built, nothing touched; re-run",
                    lastline(&out),
                    cut(rev)
                ))
            }
            124 => format!("timed out after {limit}s"),
            _ if out.trim().is_empty() => format!("exit {rc}"),
            _ => lastline(&out).to_string(),
        };
        // gate: none
        fail(
            "overlay",
            format!("building agent-core at {}: {why}", cut(rev)),
        )
    }
}

/// The processes under PID, found by walking `pgrep -P`: a `timeout` or a scope in the build's chain has a group of its
/// own, so ending the build's group alone left cargo running (ar-11882 review).
fn tree(pid: u32) -> Vec<String> {
    let mut all = vec![pid.to_string()];
    let mut at = 0;
    while at < all.len() {
        let (_, kids, _) = run(Command::new("pgrep").args(["-P", &all[at]]));
        all.extend(kids.lines().map(str::to_string));
        at += 1;
    }
    all
}

/// Ends the build under GROUP with TERM, then KILL when `ended` has no answer in `END_SECS`; said on stderr when `kill`
/// itself fails. The wait is the reader thread's, whose pipe closes when the last process of the tree exits.
fn end_tree(group: u32, ended: &mpsc::Receiver<std::io::Result<std::process::Output>>) {
    let pids = tree(group);
    for sig in ["-TERM", "-KILL"] {
        let mut kill = Command::new("kill");
        kill.arg(sig).arg("--").args(&pids).stderr(Stdio::null());
        if !matches!(crate::status(&mut kill), Ok(s) if s.success()) {
            eprintln!("overlay: kill {sig} of the build's processes failed");
        }
        if ended.recv_timeout(Duration::from_secs(END_SECS)).is_ok() {
            return;
        }
    }
}

/// The seconds between reads of the PR for a conflict with the base, `AGENT_LAND_OVERLAY_WATCH` or `WATCH_SECS`.
fn watch_tick() -> Duration {
    Duration::from_secs(
        crate::var("AGENT_LAND_OVERLAY_WATCH")
            .parse()
            .ok()
            .filter(|s| *s > 0)
            .unwrap_or(WATCH_SECS),
    )
}

/// CMD to its end, in a process group of its own, while the PR (the checkout DIR) is read for a conflict with the base
/// every TICK: a PR that conflicts meanwhile ends the command and the landing exits 3 at once, not after a wait for the
/// build slot that ran 87 minutes behind other builds (#7182, ar-11882). The inner Err is a command that did not start.
fn watched(
    c: &Ctx,
    dir: &str,
    tick: Duration,
    cmd: &mut Command,
) -> Gate<std::io::Result<std::process::Output>> {
    use std::os::unix::process::CommandExt;
    cmd.stdout(Stdio::piped()).process_group(0);
    let child = match crate::spawn(cmd) {
        Ok(child) => child,
        Err(e) => return Ok(Err(e)),
    };
    let group = child.id();
    crate::signals::end_on_signal(group as i32);
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(child.wait_with_output());
    });
    let out = loop {
        match ended.recv_timeout(tick) {
            Ok(out) => break out,
            Err(RecvTimeoutError::Disconnected) => {
                break Err(std::io::Error::other(
                    "the build's wait ended without an answer",
                ))
            }
            Err(RecvTimeoutError::Timeout) => {
                let Some(why) = conflict(c, dir) else {
                    continue;
                };
                end_tree(group, &ended);
                crate::signals::release_group();
                return handoff::conflicted(c, &why).map(|()| Err(std::io::Error::other(why)));
            }
        }
    };
    crate::signals::release_group();
    Ok(out)
}

/// Why the head no longer merges with the base as it stands now, None while it does (or the base cannot be read: the
/// checks after the build say so then).
fn conflict(c: &Ctx, dir: &str) -> Option<String> {
    let onto = c.onto();
    c.fetch(dir, &[&c.remote, &c.base]).ok()?;
    let tip = git(&[
        "-C",
        dir,
        "rev-parse",
        "--verify",
        &format!("{onto}^{{commit}}"),
    ])
    .ok()?;
    if git(&["-C", dir, "merge-base", "--is-ancestor", &tip, &c.head]).is_ok() {
        return None;
    }
    let (rc, _, _) =
        run(Command::new("git").args(["-C", dir, "merge-tree", "--write-tree", &c.head, &tip]));
    (rc == 1).then(|| format!("#{} conflicts with {onto} at {} while the overlay gate's build waited or ran, so the build was ended; merge {onto}, resolve, push, then re-run agent-land", c.pr, cut(&tip)))
}

/// `gh ARGS` under the guard, its stdout or why it failed.
fn gh(args: &[&str]) -> Result<String, String> {
    #[cfg(test)]
    if let Some(r) = crate::test_util::calls::answer("gh", &crate::call::strs(args)) {
        return if r.rc == 0 {
            Ok(r.out)
        } else {
            Err(lastline(&format!("{}{}", r.out, r.err)).to_string())
        };
    }
    let mut cmd = Command::new("timeout");
    super::ctx::out_or_why(cmd.arg(CI_TIMEOUT).arg("gh").args(args))
}

/// Whether IDS (`fleet-bin.sh ids`: the machine, then "<input> <git id>" a line, the first the script that lists the
/// inputs, so a list REV has that the run did not is never passed unchecked) are REV's in the repo at DIR, on this
/// machine: Err names the first that is not.
fn same_inputs(dir: &str, rev: &str, ids: &str) -> Result<(), String> {
    let mut lines = ids.lines().filter(|l| !l.trim().is_empty());
    let arch = lines.next().unwrap_or_default().trim();
    if arch != std::env::consts::ARCH {
        return Err(format!("built on {arch}, not {}", std::env::consts::ARCH));
    }
    let mut pairs = Vec::new();
    for l in lines {
        match l.trim().rsplit_once(' ') {
            Some((p, id)) if !p.is_empty() && !id.is_empty() => pairs.push((p, id)),
            _ => return Err(format!("its fleet-bin.ids has a line with no id: {l}")),
        }
    }
    if pairs.is_empty() {
        return Err("its fleet-bin.ids names no input".into());
    }
    let ask: String = pairs.iter().map(|(p, _)| format!("{rev}:{p}\n")).collect();
    let (rc, out, err) = super::ctx::piped(
        Command::new("git").args(["-C", dir, "cat-file", "--batch-check=%(objectname)"]),
        &ask,
    );
    if rc != 0 {
        return Err(format!("git cat-file: {}", lastline(&err)));
    }
    let here: Vec<&str> = out.lines().collect();
    for (i, (path, theirs)) in pairs.iter().enumerate() {
        // A missing path reads "<rev>:<path> missing", fleet-bin.sh's "missing".
        let mine = here
            .get(i)
            .map(|l| {
                if l.ends_with(" missing") {
                    "missing"
                } else {
                    l.trim()
                }
            })
            .unwrap_or_default();
        if mine != *theirs {
            return Err(format!("{path} is {mine} here, CI built {theirs}"));
        }
    }
    Ok(())
}

/// The newest tests.yml run on SHA that kept an unexpired `fleet-bin` artifact.
fn ci_run(conf: &Conf, sha: &str) -> Option<String> {
    let repo = &conf.repo;
    let runs = gh(&[
        "api",
        &format!("repos/{repo}/actions/workflows/tests.yml/runs?head_sha={sha}&per_page=10"),
        "--jq",
        ".workflow_runs[].id",
    ])
    .ok()?;
    runs.lines()
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .find(|id| {
            gh(&[
                "api",
                &format!("repos/{repo}/actions/runs/{id}/artifacts?name=fleet-bin"),
                "--jq",
                ".artifacts[] | select(.expired | not) | .id",
            ])
            .is_ok_and(|a| !a.trim().is_empty())
        })
        .map(str::to_string)
}

/// Before the merge, the suites `WORKFLOW` names at the head run here with the tree that lands (`merged`) against private
/// main, with each private caller of a `.local/bin` command the tree adds or deletes that the pair lacks (`calls`) as one more red, and a case red there that is green with the base tip refuses, naming the open private PR for the item, which lands first. A fact checked
/// both ways (the private PR is red against the base too, and the head is green against it) cannot land private first, so
/// the two land back to back and the line says so, and only while the private PR can land at once (`ready`). A gate that cannot run (no private checkout, no cached main, a clone or
/// a fetch of the private PR that failed) refuses with nothing recorded and never passes unchecked.
pub fn gate(c: &Ctx) -> Gate {
    checked(c, &Conf::from_env(c))
}

/// [`gate`] with what it reads from where it runs in CONF.
fn checked(c: &Ctx, conf: &Conf) -> Gate {
    if !c
        .pr_ref
        .rsplit_once('#')
        .is_some_and(|(me, _)| me.eq_ignore_ascii_case(&conf.repo))
    {
        return Ok(());
    }
    let (pr, private, at) = (&c.pr, &conf.private, conf.dir.as_str());
    let workflow = git(&["-C", at, "show", &format!("{}:{WORKFLOW}", c.head)]);
    let suites = suites(&workflow.unwrap_or_default());
    if suites.is_empty() {
        // gate: al-overlay-gate
        return die(format!("overlay: {WORKFLOW} at {} names no public/tests/*.bats suite to run against private main", cut(&c.head)));
    }
    let real = std::fs::canonicalize(private)
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    if real.is_empty() || git(&["-C", private, "rev-parse", "--show-toplevel"]).ok() != Some(real) {
        // gate: al-overlay-gate
        return die(format!("overlay: no private checkout at {private}, so #{pr} cannot be checked against private main; land it from a machine that has one"));
    }
    let onto = c.onto();
    // gate: none
    let base = git(&[
        "-C",
        at,
        "rev-parse",
        "--verify",
        &format!("{onto}^{{commit}}"),
    ])
    .or_else(|e| fail("overlay", format!("reading {onto}: {e}")))?;
    let landed = merged(
        conf,
        at,
        (
            &format!("#{}", c.pr),
            &onto,
            &format!("merge {onto} and re-run"),
        ),
        &c.head,
        &base,
    )?;
    let mut t = Trees::new(c, conf, suites, (&base, &landed))?;
    // Both builds, and any wait for their turn, come before private main is read, so a row that lands meanwhile counts.
    t.core(&base)?;
    t.core(&landed)?;
    let main = t.private_main()?;
    let new = t.new_in((&base, &main), (&landed, &main))?;
    if new.is_empty() {
        conf.say(format!(
            "overlay: the queue doc suites pass with #{pr} against private main {}",
            cut(&main)
        ));
        return Ok(());
    }
    docs::public(pr, &new)?;
    private_first(&mut t, (&base, &landed), &main, &new)
}

/// The tree that lands: the head when it already holds BASE (the base tip), else the head merged with BASE, in the repo
/// at DIR. WHAT names the head, ONTO the base and FIX the remedy in a refusal. Why: a head behind main read against its merge base
/// compared both sides with a tree main had moved past, so a case red on both hid what the private PR needs and the gate
/// said to land it first (#6823 and dotfiles-private#670, ar-11510); the paired private PR is read the same way, merged
/// with private main, so one behind main no longer reads red on rows main already fixed (ar-11931).
fn merged(
    conf: &Conf,
    dir: &str,
    (what, onto, fix): (&str, &str, &str),
    head: &str,
    base: &str,
) -> Gate<String> {
    if git(&["-C", dir, "merge-base", "--is-ancestor", base, head]).is_ok() {
        return Ok(head.to_string());
    }
    let (rc, out, err) =
        run(Command::new("git").args(["-C", dir, "merge-tree", "--write-tree", head, base]));
    if rc == 1 {
        // gate: al-overlay-gate
        return die(format!("overlay: {what} conflicts with {onto} at {}, so the tree it lands cannot be checked against private main; {fix}", cut(base)));
    }
    let Some(tree) = out.lines().next().filter(|_| rc == 0) else {
        let why = lastline(if err.is_empty() { &out } else { &err });
        // gate: none
        return fail(
            "overlay",
            format!("git merge-tree {} {}: {why}", cut(head), cut(base)),
        );
    };
    let msg = format!("overlay: {what} merged with {}", cut(base));
    let sha = git(&[
        "-C",
        dir,
        "-c",
        "user.name=agent-land",
        "-c",
        "user.email=agent-land@localhost",
        "commit-tree",
        tree,
        "-p",
        head,
        "-p",
        base,
        "-m",
        &msg,
    ])
    // gate: none
    .or_else(|e| {
        fail(
            "overlay",
            format!("committing {what}'s merge with {}: {e}", cut(base)),
        )
    })?;
    conf.say(format!(
        "overlay: {what} is behind {onto}, so the gate checks it merged with {} ({})",
        cut(base),
        cut(&sha)
    ));
    Ok(sha)
}

/// The landed tree is red against private MAIN with NEW, BASE being the public base tip: whether the item's private PR
/// clears it, and which lands first.
fn private_first(t: &mut Trees, (base, head): (&str, &str), main: &str, new: &[String]) -> Gate {
    let c = t.c;
    let (pr, item, at, reds) = (&c.pr, &c.item, cut(main).to_string(), new.join("; "));
    let conf = t.conf;
    let found = origin_owner(&conf.private, Forge::Any)
        .ok_or_else(|| format!("the origin of {} names no owner", conf.private))
        .and_then(|owner| (conf.search)(c, &owner));
    let found = found.or_else(|why| {
        hold::pair_held(c, &format!("the search for private PRs naming {item}"), "")?;
        // gate: al-overlay-gate
        die(format!(
            "overlay: the search for open PRs naming {item} failed, nothing touched: {}; re-run",
            lastline(&why)
        ))
    })?;
    let Some(ppr) = found else {
        // gate: al-overlay-gate
        return die(format!("overlay: #{pr} is red against private main {at}, where a private row is missing, one it drops is still listed, a private file still calls a command it deletes, or a private doc still names what it deletes: {reds}; no open Forgejo .dotfiles-private PR names {item} on its first Item: line, so open one that adds or drops that row or call, land it (agent-land <N> --repo <owner>/.dotfiles-private --item {item} --partial), then re-run this landing"));
    };
    let (of, n) = ppr.rsplit_once('#').unwrap_or((&ppr, ""));
    let own = t.fetch(&format!("refs/pull/{n}/head")).or_else(|why| {
        hold::pair_held(c, &format!("fetching {ppr}'s head"), "")?;
        // gate: al-overlay-gate
        die(format!(
            "overlay: fetching {ppr}'s head failed, nothing touched: {why}; re-run"
        ))
    })?;
    // In the gate's own clone, so the shared private checkout gains no objects.
    let fix = format!("merge private main into {ppr}, push, then re-run this landing");
    let theirs = merged(
        conf,
        &t.path("priv"),
        (ppr.as_str(), "private main", &fix),
        &own,
        main,
    )?;
    let still = t.new_in((base, main), (head, &theirs))?;
    if !still.is_empty() {
        // gate: al-overlay-gate
        return die(format!("overlay: #{pr} is red against private main {at} and still red with {ppr} applied: {}; fix {ppr} or this head so the two pass together, then re-run", still.join("; ")));
    }
    if !t.new_in((base, main), (base, &theirs))?.is_empty() {
        ready::ready(t, pr, &ppr, (&own, main))?;
        conf.say(format!("overlay: #{pr} and {ppr} each need the other (a fact checked both ways), so private main is red from this merge until {ppr} lands: land it next (agent-land {n} --repo {of} --item {item}), once its queue doc check has run again against the new public main (dotfiles-land: sync the mirror, push a new head)"));
        return Ok(());
    }
    // gate: al-overlay-gate
    die(format!("overlay: #{pr} is red against private main {at} until {ppr} lands: {reds}; land it first (agent-land {n} --repo {of} --item {item} --partial), then re-run this landing"))
}

mod calls;
mod docs;
mod ready;

#[cfg(test)]
mod flow;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::gate::Stop;

    fn set(lines: &[&str]) -> BTreeSet<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn the_workflow_names_the_suites() {
        let text = "run: public/tests/vendor/bats-core/bin/bats public/tests/unit/ids.bats 'public/tests/a.bats'\n public/tests/a.bats";
        assert_eq!(suites(text), set(&["tests/a.bats", "tests/unit/ids.bats"]));
    }

    #[test]
    fn a_tap_gives_its_red_and_skipped_cases() {
        let tap = "1..4\nok 1 fine\nnot ok 2 a row\n# why\nok 3 later # skip no jq\nok 4 x";
        assert_eq!(
            cases("s", tap),
            ["s: a row [detail 2be23c58]", "s: later (skipped)"]
        );
        assert_eq!(
            cases("s", "bats: no such file"),
            ["s: did not run (bats: no such file)"]
        );
    }

    #[test]
    fn a_case_red_on_both_sides_that_fails_differently_is_new() {
        let tap = |byte: &str| {
            format!(
                "1..1\nnot ok 1 the fixture is the private registry\n# differ: byte {byte}\nok 2 x"
            )
        };
        let base: BTreeSet<String> = cases("s", &tap("43909")).into_iter().collect();
        let same: BTreeSet<String> = cases("s", &tap("43909")).into_iter().collect();
        let more: BTreeSet<String> = cases("s", &tap("51200")).into_iter().collect();
        assert!(new_reds(&base, &same).is_empty());
        assert_eq!(new_reds(&base, &more).len(), 1);
    }

    #[test]
    fn a_failure_reads_the_same_at_any_line_and_in_any_temp_dir() {
        let at = |line: &str, tmp: &str| {
            let d = format!("# (in test file tests/a.bats, line {line})\n#   `cmp' failed\n# output : {tmp}/x differs");
            failure(d.lines().collect::<Vec<_>>().into_iter())
        };
        assert_eq!(at("12", "/tmp/bats-run-a1"), at("40", "/tmp/bats-run-b2"));
        assert_ne!(
            at("12", "/tmp/a"),
            failure(["# output : other"].into_iter())
        );
    }

    #[test]
    fn a_suite_that_ran_nothing_is_never_the_bases() {
        let both = set(&["s: old", "s: later (skipped)", "t: missing"]);
        let head = set(&["s: old", "s: new", "s: later (skipped)", "t: missing"]);
        assert_eq!(
            new_reds(&both, &head),
            ["s: later (skipped)", "s: new", "t: missing"]
        );
        assert!(new_reds(&set(&["s: old"]), &set(&["s: old"])).is_empty());
    }

    fn sh(dir: &str, args: &[&str]) -> String {
        let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let mut all = vec!["-C", dir];
        all.extend(id);
        all.extend(args);
        git(&all).unwrap()
    }

    /// An origin, a clone of it on a PR branch that rewrites the file main has, and a forge-pr that fetches.
    fn waiting(name: &str) -> (crate::test_util::Scratch, String, Ctx) {
        use std::os::unix::fs::PermissionsExt;
        let s = crate::test_util::Scratch::new(name);
        let top = s.0.to_string_lossy().to_string();
        let (origin, work) = (format!("{top}/origin"), format!("{top}/work"));
        git(&["init", "-q", "--bare", "-b", "main", &origin]).unwrap();
        git(&["clone", "-q", &origin, &work]).unwrap();
        std::fs::write(format!("{work}/f"), "a\n").unwrap();
        sh(&work, &["add", "f"]);
        sh(&work, &["commit", "-qm", "base"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);
        sh(&work, &["checkout", "-qb", "pr"]);
        std::fs::write(format!("{work}/f"), "b\n").unwrap();
        sh(&work, &["commit", "-qam", "pr"]);
        let tool = format!("{top}/forge-pr");
        std::fs::write(&tool, "#!/bin/sh\ngit -C \"$2\" fetch -q \"$4\" \"$5\"\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let c = Ctx {
            land_bin: top,
            remote: "origin".into(),
            base: "main".into(),
            head: sh(&work, &["rev-parse", "HEAD"]),
            pr: "42".into(),
            dry: true,
            ..Ctx::default()
        };
        (s, work, c)
    }

    /// Main takes another line for the file, pushed from a second clone, as a landing ahead of the PR does.
    fn main_moves(s: &crate::test_util::Scratch) {
        let top = s.0.to_string_lossy().to_string();
        let other = format!("{top}/other");
        git(&["clone", "-q", &format!("{top}/origin"), &other]).unwrap();
        std::fs::write(format!("{other}/f"), "x\n").unwrap();
        sh(&other, &["commit", "-qam", "main moves"]);
        sh(&other, &["push", "-q", "origin", "HEAD:main"]);
    }

    const TICK: Duration = Duration::from_millis(50); // mechanism: the test's own cadence, a few ticks inside the first one

    #[test]
    fn a_pr_that_conflicts_while_its_build_waits_ends_the_wait_with_exit_3() {
        let (s, work, c) = waiting("overlay-watch-conflict");
        main_moves(&s);
        // A build that never gets its slot: the watch is the only thing that ends it.
        let mut hang = Command::new("sh");
        hang.args(["-c", "exec tail -f /dev/null"]);
        let got = watched(&c, &work, TICK, &mut hang);
        assert_eq!(got.err(), Some(Stop::Exit(3)));
    }

    #[test]
    fn a_pr_whose_base_moved_clear_of_it_waits_on_and_gets_its_output() {
        let (s, work, c) = waiting("overlay-watch-clear");
        let other = format!("{}/other", s.0.display());
        git(&["clone", "-q", &format!("{}/origin", s.0.display()), &other]).unwrap();
        std::fs::write(format!("{other}/g"), "x\n").unwrap();
        sh(&other, &["add", "g"]);
        sh(&other, &["commit", "-qm", "an unrelated file"]);
        sh(&other, &["push", "-q", "origin", "HEAD:main"]);
        assert_eq!(conflict(&c, &work), None);
        let mut quick = Command::new("echo");
        quick.arg("built");
        let out = watched(&c, &work, TICK, &mut quick).unwrap().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "built\n");
    }

    #[test]
    fn a_private_pr_behind_main_is_read_merged_with_main() {
        let (s, work, c) = waiting("overlay-private-behind");
        let top = s.0.display().to_string();
        let other = format!("{top}/other");
        git(&["clone", "-q", &format!("{top}/origin"), &other]).unwrap();
        std::fs::write(format!("{other}/g"), "fixed\n").unwrap();
        sh(&other, &["add", "g"]);
        sh(&other, &["commit", "-qm", "main fixes a row"]);
        sh(&other, &["push", "-q", "origin", "HEAD:main"]);
        sh(&work, &["fetch", "-q", "origin"]);
        let main = sh(&work, &["rev-parse", "origin/main"]);
        let conf = super::flow::conf(&work, "", s.0.join("cache"));
        let got = merged(
            &conf,
            &work,
            ("p#1", "private main", "fix it"),
            &c.head,
            &main,
        )
        .unwrap();
        assert_ne!(got, c.head);
        assert_eq!(sh(&work, &["show", &format!("{got}:g")]), "fixed");
        assert_eq!(sh(&work, &["show", &format!("{got}:f")]), "b");
        // A head that already holds main is read as it is.
        assert_eq!(
            merged(&conf, &work, ("p#1", "private main", "fix it"), &got, &main).unwrap(),
            got
        );
    }

    #[test]
    fn a_private_pr_that_conflicts_with_main_is_refused_with_its_remedy() {
        let (s, work, c) = waiting("overlay-private-conflict");
        main_moves(&s);
        sh(&work, &["fetch", "-q", "origin"]);
        let main = sh(&work, &["rev-parse", "origin/main"]);
        let conf = super::flow::conf(&work, "", s.0.join("cache"));
        assert!(merged(
            &conf,
            &work,
            ("p#1", "private main", "fix it"),
            &c.head,
            &main
        )
        .is_err());
    }
}
