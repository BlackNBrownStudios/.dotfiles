//! A public dotfiles PR waits for the private row it needs (hc-1859). The private queue doc job runs this repo's main
//! against private main, so a public PR that adds what only a private row satisfies (an admission id, a QUEUE.md-checked
//! fact, a settings or flow row) turns private main red from its merge until that row lands. Why: 13716a44 went red
//! between public #4298, which named aq-pull-plan, and private #92, its row (2026-12-01).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::ctx::{cut, git, run, Ctx};
use super::{die, fail, hold, split, Gate};
use crate::land::outage;
use crate::land::plumb::{lastline, origin_owner, Forge};
use fleet_base::json::{self, Value};

/// The workflow that names the suites: the private repo calls it on every push to its main, with this repo's main.
pub const WORKFLOW: &str = ".github/workflows/queue-doc.yml";
/// A guard on one suite run, the workflow's own job timeout: a hung suite never holds the landing.
const SUITE_TIMEOUT: &str = "300"; // mechanism: a guard on a hung run
/// A guard on one fetch from the private forge, so an unreachable host falls back to the cached main (`private_main`) at
/// once. measured: about 1.1s a fetch of private main (6 runs, 2026-12-16).
const FETCH_TIMEOUT: &str = "30"; // mechanism: a guard on a hung fetch
/// How many green base-branch runs the gate reads for a fit, each a download of about 20s.
const BRANCH_RUNS: usize = 5; // mechanism: bounds the gate's added wait
/// A guard on one GitHub call for a CI build of agent-core: past it that build does not fit. measured: a download of the
/// 61M fleet-bin artifact took 21.5s (workstation, 2026-12-28).
const CI_TIMEOUT: &str = "120"; // mechanism: a guard on a hung download, about 6x the measured one

/// The public repo whose landings are checked, unless `AGENT_LAND_OVERLAY_REPO` names another.
pub const REPO: &str = "BlackNBrownStudios/.dotfiles";

/// The search for the open private PR whose first Item: line names the landing's item, under the owner given.
pub type Search = Box<dyn Fn(&Ctx, &str) -> Result<Option<String>, String>>;

/// Whether the PR is the public repo's, the one this gate checks.
fn ours(c: &Ctx, conf: &Conf) -> bool {
    c.pr_ref
        .rsplit_once('#')
        .is_some_and(|(me, _)| me.eq_ignore_ascii_case(&conf.repo))
}

/// Whether the PR waits in its base's merge queue; Err is a failed read.
pub type Queued = Box<dyn Fn(&Ctx) -> Result<bool, String>>;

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
    pub search: Search,
    pub queued: Queued,
    /// Every line the gate printed, in order.
    said: RefCell<Vec<String>>,
    /// The base tip the gate refused on while a tests.yml run builds it (`base_run`): the landing waits for that run.
    building: RefCell<Option<String>>,
}

impl Conf {
    pub fn from_env(c: &Ctx) -> Conf {
        let cache = crate::var_or(
            "XDG_CACHE_HOME",
            &format!("{}/.cache", fleet_base::var("HOME")),
        );
        Conf {
            repo: crate::var_or("AGENT_LAND_OVERLAY_REPO", REPO),
            private: crate::var_or("AGENT_LAND_OVERLAY_PRIVATE", &c.priv_dir),
            dir: ".".into(),
            root: PathBuf::from(cache).join("agent-land"),
            vendor: fleet_base::var("AGENT_LAND_OVERLAY_VENDOR"),
            fetch_timeout: FETCH_TIMEOUT.into(),
            suite_timeout: SUITE_TIMEOUT.into(),
            search: Box::new(split::item_pr),
            queued: Box::new(|c| crate::land::queue::in_queue(&c.pr_ref)),
            said: RefCell::default(),
            building: RefCell::default(),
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
        let digest = fleet_base::sha256::hex(failure(detail.copied()).as_bytes());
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
    /// Set once a CI build of the base tip's own inputs fit it (`ci_core`), the proof `behind` asks for.
    base_fit: std::cell::Cell<bool>,
    /// The runs `ci_runs` found for the base tip and the head, read once for both trees the gate builds (`ci_core`).
    runs: std::cell::OnceCell<HashMap<String, Result<String, String>>>,
    /// The base branch's green runs (`branch_runs`), read once and only when no run of the base tip or the head fits.
    branch: std::cell::OnceCell<Result<Vec<String>, String>>,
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
        if !pid.is_some_and(fleet_base::signals::running) {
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
            base_fit: std::cell::Cell::new(false),
            runs: std::cell::OnceCell::new(),
            branch: std::cell::OnceCell::new(),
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

    /// The public clone checked out at REV, with CI's agent-core for REV (`ci_core`) where its .local/bin/agent-core
    /// link points. Why: the tests' sandbox runs that link, the clone has no build, and every `agent-core settings` call
    /// there exited 127, so settings_registry.bats read red on both sides (ar-10754). No CI build that fits fails the
    /// gate: it never compiles here, since a landing's cargo build held the host's build slot and CPU for what CI builds
    /// anyway (ar-12458).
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
            // A refusal, not a fail: the remedy is CI's run or a merge of the base, then a re-run.
            // gate: al-overlay-gate
            let ci = self.ci_core(rev).or_else(|why| die(format!("overlay: agent-core at {} has no CI build of the same inputs ({why}), and the gate builds none here, nothing touched: {}", cut(rev), self.remedy(rev))))?;
            std::fs::copy(&ci, &kept)
                // gate: none
                .or_else(|e| {
                    fail(
                        "overlay",
                        format!("keeping CI's agent-core for {}: {e}", cut(rev)),
                    )
                })?;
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
    /// and the first that fits is taken, then the green runs on the base branch (`main_runs`, ar-13170); with none, a landed tree behind a base tip whose own build fit takes the head's
    /// run (`behind`). Why: the overlay gate waited 5 to 34 minutes for the host's build slot after
    /// green checks (#6887, #7164) to build what CI had built (ar-11875); and the landed tree `merged` writes has no run
    /// of its own, the head's run built the head with an older base, so it missed on the first input the base had moved
    /// since, while the base tip's merge-queue run fits it whenever the PR changes no input (#7631, #7639, #7644,
    /// ar-12467). Err says why none fits. CI's is a release build: the suites read only what its verbs print, which the
    /// profile does not change.
    fn ci_core(&self, rev: &str) -> Result<PathBuf, String> {
        let (mut ids, mut whys, head_run) = self.own_runs(rev);
        let (mut stand_in, mut tried) = (None, 0);
        // The branch's runs are read only once no nearer run fits: up to 6 App reads (ar-13150).
        for wider in [false, true] {
            if wider {
                self.main_runs(&mut ids, &mut whys);
            }
            for id in &ids[tried..] {
                match self.fit(rev, id) {
                    Ok(core) => return Ok(core),
                    Err((e, core)) => {
                        whys.push(format!("run {id}: {e}"));
                        if head_run.as_ref() == Some(id) {
                            stand_in = core.map(|core| (id.clone(), core));
                        }
                    }
                }
            }
            tried = ids.len();
        }
        match stand_in.filter(|_| self.behind(rev)) {
            Some((id, core)) => self.stand_in(rev, &id, core),
            None => Err(whys.join("; ")),
        }
    }

    /// The runs of REV, the base tip and the head to try for REV, why any is missing, and which run is the head's.
    fn own_runs(&self, rev: &str) -> (Vec<String>, Vec<String>, Option<String>) {
        let (mut shas, mut ids, mut whys) = (Vec::new(), Vec::new(), Vec::new());
        let mut head_run = None;
        // REV is the base tip, the head, or the tree `merged` wrote, which has no run, so it is never asked for.
        let (base, head) = (self.base.as_str(), self.c.head.as_str());
        let runs = self.runs.get_or_init(|| ci_runs(self.conf, &[base, head]));
        for sha in [rev, base, head] {
            if shas.contains(&sha) {
                continue;
            }
            shas.push(sha);
            match runs.get(sha) {
                Some(Ok(id)) => {
                    let id = id.clone();
                    if sha == self.c.head {
                        head_run = Some(id.clone());
                    }
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                None => {}
                // A failed read is said as such, never as a run CI did not make.
                Some(Err(e)) => whys.push(format!(
                    "reading the fleet-bin artifacts for {}: {e}",
                    cut(sha)
                )),
            }
        }
        if ids.is_empty() {
            whys.insert(
                0,
                format!(
                    "no tests.yml run on {}, the base tip or the PR's head kept a fleet-bin artifact",
                    cut(rev)
                ),
            );
        }
        (ids, whys, head_run)
    }

    /// Adds the green base-branch runs to IDS after the tip's and head's own: the tip's run is often cancelled by the next
    /// push, and an earlier one fits whenever the tree has the same inputs (ar-13170).
    fn main_runs(&self, ids: &mut Vec<String>, whys: &mut Vec<String>) {
        let runs = self
            .branch
            .get_or_init(|| branch_runs(self.conf, &self.c.base));
        match runs {
            Ok(runs) => {
                for id in runs {
                    if !ids.contains(id) {
                        ids.push(id.clone());
                    }
                }
            }
            Err(e) => whys.push(format!(
                "reading the tests.yml runs on {}: {e}",
                self.c.base
            )),
        }
    }

    /// Run ID's agent-core when its fleet-bin.ids are REV's inputs; Err says why not, with the build when it fetched and
    /// runs here but was built from other inputs (the head's may stand in, `behind`).
    fn fit(&self, rev: &str, id: &str) -> Result<PathBuf, (String, Option<PathBuf>)> {
        let (core, built) = self.fetched(id).map_err(|e| (e, None))?;
        same_inputs(&self.path("pub"), rev, &built).map_err(|e| (e, Some(core.clone())))?;
        self.conf.say(format!(
            "overlay: agent-core at {} is tests.yml run {id}'s build of the same inputs, so it builds nothing here",
            cut(rev)
        ));
        if rev == self.base {
            self.base_fit.set(true);
        }
        Ok(core)
    }

    /// Whether REV is the head merged with a base tip whose CI build fit (`base_fit`: the tip's own run, or an earlier
    /// base run of the same inputs, `main_runs`), so the head's run may stand
    /// for it. Why: a PR run builds the head merged with the main of its moment, and an input both sides touch (the one
    /// `.local/src/fleet` tree) gets a new id in each merge-up, so on a main that keeps touching fleet the merge-up was
    /// stale again by the time CI built it and #7854 failed 3 runs (ar-12798). What that build lacks is main's newer
    /// commits, and each of those passed the merge queue, whose build of the base tip fit; the queue's own run then tests
    /// the head and main together. The base is read first (`checked`), so with it unread this is false and the gate
    /// refuses.
    fn behind(&self, rev: &str) -> bool {
        rev != self.c.head && rev != self.base && self.base_fit.get()
    }

    /// The head's run ID's CORE for REV (`behind`), kept for the base tip too, so both sides of the comparison run one
    /// build and a red that only main's newer agent-core clears reads on both, never as the head's.
    fn stand_in(&self, rev: &str, id: &str, core: PathBuf) -> Result<PathBuf, String> {
        let base = self.dir.join(format!("core.{}", self.base));
        std::fs::copy(&core, &base)
            .map_err(|e| format!("keeping the head's run {id} for the base tip: {e}"))?;
        self.conf.say(format!(
            "overlay: agent-core at {} and at the base tip {} is the head's tests.yml run {id}, built before main's newest commits, which the tip's own build covers, so it builds nothing here",
            cut(rev),
            cut(&self.base)
        ));
        Ok(core)
    }

    /// What a refusal for REV, which no CI build fits, asks for. tests.yml has no push trigger, so a base tip may have
    /// no run of its own: a port branch's tip has only its own PR's, which built it merged with main and never fit
    /// (#7745 onto port/dispatch-switch at 4b3e8018, ar-12663), and main's tip has none when it was merged around the
    /// queue and main-fronts.yml found its fronts cached, as it starts tests.yml only on a miss (#7809 stalled three times
    /// on 2026-12-31, ar-12958). For any base tip the gate gets a run (`base_run`); any other tree's run is the head's, or
    /// comes once a head behind its base merges it.
    fn remedy(&self, rev: &str) -> String {
        if rev != self.base {
            return format!("re-run agent-land once tests.yml has built the head and, for a head behind {}, its tip", self.c.onto());
        }
        let (run, green) = self.base_run();
        if green {
            run
        } else {
            format!("{run}{}", self.ci_gate())
        }
    }

    /// The queue gate that holds the item until main has a green build of the base tip, for a session that will not wait:
    /// its question to the human would only wait on that build (`ask/heldwait`). Empty on any other base, since a ci gate
    /// reads main's builds only.
    fn ci_gate(&self) -> String {
        if self.c.base != "main" {
            return String::new();
        }
        let slug = if self.c.item.is_empty() {
            "<slug>"
        } else {
            self.c.item.as_str()
        };
        format!("; to wait without a session, `agent-queue return {slug} --why \"main has no build\" --gate ci/{}/tests.yml/{}`", self.conf.repo, self.base)
    }

    /// A tests.yml run on the base branch, which builds its tip: the newest run on the branch at the tip that is not a
    /// pull request's (those build a merge with main; `tip_run`), named whatever its state, else one the gate starts.
    /// Any event counts, so a schedule run or main-fronts.yml's dispatch already building main's tip is named, never
    /// doubled; a merge_group run is never on main's tip until it passed. A green one that still fits nothing (its
    /// fleet-bin expired, another arch) is named with a rerun, never answered with another dispatch, so a re-run of
    /// agent-land never starts a second suite on one tip (ar-12958 review). The flag: that run is green, so a gate on
    /// main's build would hold nothing.
    fn base_run(&self) -> (String, bool) {
        let (repo, branch, tip) = (&self.conf.repo, &self.c.base, cut(&self.base));
        let start = format!("gh workflow run tests.yml -R {repo} --ref {branch}");
        let building = || {
            self.conf.building.replace(Some(self.base.clone()));
        };
        let newest = match newest_run(repo, branch, &self.base) {
            Ok(run) => run,
            Err(e) => return (format!("reading the tests.yml runs on {branch} at {tip} failed ({e}): run `{start}`, then re-run agent-land once it is green"), false),
        };
        let green = matches!(&newest, Some((_, status, conclusion)) if status == "completed" && conclusion == "success");
        let run = match newest {
            Some((id, status, _)) if status != "completed" => {
                // One that kept its build already fits nothing here, and its end brings no other.
                if !kept_bin(repo, &id) {
                    building();
                }
                format!("tests.yml run {id} on {branch} is building its tip {tip} ({status}): re-run agent-land once it is green")
            }
            Some((id, _, conclusion)) if conclusion == "success" => format!("tests.yml run {id} on {branch} built its tip {tip} green but left no fleet-bin that fits: `gh run rerun {id} -R {repo}`, then re-run agent-land once it is green"),
            Some((id, _, conclusion)) => format!("tests.yml run {id} on {branch} built its tip {tip} and ended {conclusion}: fix it or `gh run rerun {id} -R {repo}`, then re-run agent-land once it is green"),
            None => match gh(&["api", "-X", "POST", &format!("repos/{repo}/actions/workflows/tests.yml/dispatches"), "-f", &format!("ref={branch}")]) {
                Ok(_) => {
                    building();
                    format!("the gate started tests.yml on {branch} (workflow_dispatch), which builds its tip {tip}: re-run agent-land once it is green (`gh run list -R {repo} -w tests.yml -b {branch}`)")
                }
                Err(e) => format!("starting tests.yml on {branch} failed ({e}): run `{start}`, then re-run agent-land once it is green"),
            },
        };
        (run, green)
    }

    /// Run ID's agent-core, downloaded once a machine (`cibin`) and linked into this gate, and its fleet-bin.ids, when it
    /// was built for this machine and runs.
    fn fetched(&self, id: &str) -> Result<(PathBuf, String), String> {
        let got = self.dir.join(format!("ci.{id}"));
        if !got.join("fleet-bin.ids").is_file() {
            // gh stages the artifact as gh-artifact.*.zip in $TMPDIR and leaves it there (41 zips, 6.6G in the tmpfs
            // /tmp, which failed agent-land on #8020 with ENOSPC, ar-13054), so its TMPDIR is this gate's own dir,
            // removed after the download and, at any other end, with the gate's dir (`Drop`, `sweep`).
            let tmp = self.dir.join(format!("tmp.{id}"));
            cibin::fetch(&self.conf.root, id, &got, &|into| {
                std::fs::create_dir_all(&tmp)
                    .map_err(|e| format!("making {} for its download: {e}", tmp.display()))?;
                let into_dir = into.display().to_string();
                let args = [
                    "run",
                    "download",
                    id,
                    "-R",
                    &self.conf.repo,
                    "-n",
                    "fleet-bin",
                    "-D",
                    &into_dir,
                ];
                let done = gh_in(Some(&tmp), &args);
                let _ = std::fs::remove_dir_all(&tmp);
                done.map_err(|e| format!("downloading its fleet-bin: {e}"))?;
                kept_whole(into)
            })?;
        }
        let ids = fleet_ids(&got)?;
        built_here(&ids)?;
        Ok((got.join("agent-core"), ids))
    }
}

/// Whether the fleet-bin downloaded in DIR may be kept for every gate on the machine: it has its fleet-bin.ids and, when
/// built for this machine, an agent-core that runs. Why: a download can exit 0 short (ar-12659), and a short copy kept
/// would refuse every landing of its run (ar-13078 review). One built elsewhere is kept, since it is refused the same way
/// whenever it is downloaded.
fn kept_whole(dir: &Path) -> Result<(), String> {
    if built_here(&fleet_ids(dir)?).is_err() {
        return Ok(());
    }
    let core = dir.join("agent-core");
    std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("its agent-core: {e}"))?;
    super::ctx::out_or_why(Command::new(&core).arg("--version"))
        .map(|_| ())
        .map_err(|e| format!("its agent-core --version failed: {e}"))
}

/// The fleet-bin.ids of the fleet-bin in DIR.
fn fleet_ids(dir: &Path) -> Result<String, String> {
    std::fs::read_to_string(dir.join("fleet-bin.ids"))
        .map_err(|_| "its fleet-bin has no fleet-bin.ids".to_string())
}

/// Whether IDS (`fleet-bin.sh ids`, its first line the machine) were built for this machine; Err says where they were.
fn built_here(ids: &str) -> Result<(), String> {
    let arch = ids
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default()
        .trim();
    if arch == std::env::consts::ARCH {
        Ok(())
    } else {
        Err(format!("built on {arch}, not {}", std::env::consts::ARCH))
    }
}

/// `gh ARGS` under the guard, its stdout or why it failed.
fn gh(args: &[&str]) -> Result<String, String> {
    gh_in(None, args)
}

/// [`gh`] with its temp files in TMP when given, a dir the caller removes. A call `timeout` cut with no word, while
/// the wrapper marks a GitHub rate limit, fails as held until that reset, never as a timeout (ar-13251).
fn gh_in(tmp: Option<&Path>, args: &[&str]) -> Result<String, String> {
    #[cfg(test)]
    let (rc, out, err) =
        match fleet_base::test_util::calls::answer("gh", &fleet_base::call::strs(args)) {
            Some(r) => (r.rc, r.out, r.err),
            None => super::ctx::run(gh_cmd(tmp, args).stdin(std::process::Stdio::null())),
        };
    #[cfg(not(test))]
    let (rc, out, err) = super::ctx::run(gh_cmd(tmp, args).stdin(std::process::Stdio::null()));
    gh_said(rc, out, &err)
}

/// The guarded `gh ARGS` command, its TMPDIR set to TMP when given.
fn gh_cmd(tmp: Option<&Path>, args: &[&str]) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.arg(CI_TIMEOUT).arg("gh").args(args);
    if let Some(tmp) = tmp {
        cmd.env("TMPDIR", tmp);
    }
    cmd
}

/// A gh call's stdout on exit 0, else why (`exit_why`). The guard's cut (`timeout` exits 124) is named by its limit
/// (#7955 refused 3 times with an empty error, ar-13078), or by GitHub's reset when it printed nothing under a mark.
fn gh_said(rc: i32, out: String, err: &str) -> Result<String, String> {
    if rc == 0 {
        return Ok(out);
    }
    if rc != 124 {
        return Err(super::ctx::exit_why(rc, &out, err));
    }
    let silent = format!("{out}{err}").trim().is_empty();
    Err(match silent.then(crate::gh_wrap::limited_until).flatten() {
        Some(reset) => format!(
            "it timed out (exit 124) and printed nothing, while GitHub is marked rate limited until {} (in {} min), which its wait likely ran into; re-run agent-land after it, or at once if that passes",
            fleet_base::clock::local_clock(reset),
            (reset - fleet_base::clock::now() + 59) / 60
        ),
        None => format!("cut by the overlay gate's {CI_TIMEOUT} s limit on a gh call"),
    })
}

/// The newest tests.yml run on BRANCH at its tip SHA (`tip_run`).
fn newest_run(
    repo: &str,
    branch: &str,
    sha: &str,
) -> Result<Option<(String, String, String)>, String> {
    let runs = format!(
        "repos/{repo}/actions/workflows/tests.yml/runs?branch={branch}&head_sha={sha}&per_page=10"
    );
    gh(&["api", &runs]).and_then(|out| tip_run(&out))
}

/// Whether the tests.yml run on the base branch's tip SHA kept its fleet-bin, which its first job uploads long before the
/// run ends, or ended, whatever its conclusion: the gate's next run reads which.
pub fn tip_built(c: &Ctx, sha: &str) -> Result<bool, String> {
    let repo = Conf::from_env(c).repo;
    let run = newest_run(&repo, &c.base, sha)?;
    Ok(run.is_some_and(|(id, status, _)| status == "completed" || kept_bin(&repo, &id)))
}

/// The newest run in OUT (the runs API's answer, newest first) that is not a pull request's, as (id, status,
/// conclusion, "" while it has none); `None` when there is none.
fn tip_run(out: &str) -> Result<Option<(String, String, String)>, String> {
    let v = json::parse(out).ok_or("its answer is not JSON")?;
    let runs = v
        .get("workflow_runs")
        .ok_or("its answer has no workflow_runs")?;
    let field = |r: &Value, k: &str| {
        r.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Ok(runs
        .items()
        .iter()
        .find(|r| field(r, "event") != "pull_request")
        .map(|r| {
            let id = r
                .get("id")
                .and_then(Value::as_f64)
                .map(|n| format!("{n:.0}"))
                .unwrap_or_default();
            (id, field(r, "status"), field(r, "conclusion"))
        }))
}

/// Whether IDS (`fleet-bin.sh ids`: the machine, which `fetched` checks, then "<input> <git id>" a line, the first the
/// script that lists the inputs, so a list REV has that the run did not is never passed unchecked) are REV's in the repo
/// at DIR: Err names the first that is not.
fn same_inputs(dir: &str, rev: &str, ids: &str) -> Result<(), String> {
    let lines = ids.lines().filter(|l| !l.trim().is_empty()).skip(1);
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
        &mut agent_core::forge::remote::git_cmd(dir, &["cat-file", "--batch-check=%(objectname)"]),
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

/// The newest run that kept an unexpired `fleet-bin` artifact, for each of SHAS that has one, or why its read failed; a
/// sha with no such run is left out. ONE read of the repo's newest 100 artifacts answers a recent sha, and only a sha
/// not among them is asked for by itself (`ci_run`). Why: that lookup costs 1+N App reads a sha, 2285 a day (ar-13150),
/// but the list alone is no proof of a missing run: 100 artifacts span under two hours (measured 2027-01-01) and each
/// is kept 14 days. Only tests.yml uploads the name `fleet-bin`.
fn ci_runs(conf: &Conf, shas: &[&str]) -> HashMap<String, Result<String, String>> {
    let rows = gh(&[
        "api",
        &format!(
            "repos/{}/actions/artifacts?name=fleet-bin&per_page=100",
            conf.repo
        ),
        "--jq",
        r#".artifacts[] | select(.expired | not) | "\(.workflow_run.head_sha) \(.workflow_run.id)""#,
    ]);
    let run = |sha: &str| match &rows {
        Ok(rows) => {
            let listed = rows
                .lines()
                .filter_map(|row| row.split_once(' '))
                .filter(|(of, _)| *of == sha)
                .filter_map(|(_, id)| id.parse::<u64>().ok())
                .max();
            match listed {
                Some(id) => Ok(Some(id.to_string())),
                None => ci_run(conf, sha),
            }
        }
        Err(e) => Err(e.clone()),
    };
    shas.iter()
        .filter_map(|sha| Some((sha.to_string(), run(sha).transpose()?)))
        .collect()
}

/// The ids in OUT, gh's one-id-a-line answer.
fn run_ids(out: &str) -> impl Iterator<Item = &str> {
    out.lines()
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// The newest tests.yml run on SHA that kept an unexpired `fleet-bin` artifact, None when none did; Err when the runs
/// could not be read.
fn ci_run(conf: &Conf, sha: &str) -> Result<Option<String>, String> {
    let repo = &conf.repo;
    let runs = gh(&[
        "api",
        &format!("repos/{repo}/actions/workflows/tests.yml/runs?head_sha={sha}&per_page=10"),
        "--jq",
        ".workflow_runs[].id",
    ])?;
    let found = run_ids(&runs)
        .find(|id| kept_bin(repo, id))
        .map(str::to_string);
    Ok(found)
}

/// The newest green tests.yml runs that built a commit of BRANCH, up to `BRANCH_RUNS`, each with an unexpired
/// `fleet-bin`: the queue's merge_group runs (head_branch `gh-readonly-queue/BRANCH/...`, tests.yml has no push trigger)
/// and a schedule or dispatch run on BRANCH itself, never a pull request's. Why: a tip's own build is cancelled by the
/// next push while main moves faster than tests.yml finishes (3 tips in a row on 2026-12-31, ar-13170), yet the build of
/// an earlier main commit fits the tip whenever they share every input, which `fit` reads, so it is not guessed here.
fn branch_runs(conf: &Conf, branch: &str) -> Result<Vec<String>, String> {
    if !branch
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    {
        return Err(format!("the base {branch:?} is not a plain branch name"));
    }
    let repo = &conf.repo;
    let keep = format!(
        r#"[.workflow_runs[] | select(.head_branch == "{branch}" or (.head_branch | startswith("gh-readonly-queue/{branch}/"))) | .id][:{BRANCH_RUNS}][]"#
    );
    let runs = gh(&[
        "api",
        &format!("repos/{repo}/actions/workflows/tests.yml/runs?status=success&per_page=40"),
        "--jq",
        &keep,
    ])?;
    let found = run_ids(&runs)
        .filter(|id| kept_bin(repo, id))
        .map(str::to_string)
        .collect();
    Ok(found)
}

/// Whether tests.yml run ID kept an unexpired `fleet-bin` artifact; a failed read is no.
fn kept_bin(repo: &str, id: &str) -> bool {
    gh(&[
        "api",
        &format!("repos/{repo}/actions/runs/{id}/artifacts?name=fleet-bin"),
        "--jq",
        ".artifacts[] | select(.expired | not) | .id",
    ])
    .is_ok_and(|a| !a.trim().is_empty())
}

/// Before the merge, the suites `WORKFLOW` names at the head run here with the tree that lands (`merged`) against private
/// main, with each private caller of a `.local/bin` command the tree adds or deletes that the pair lacks (`calls`) as one more red, and a case red there that is green with the base tip refuses, naming the open private PR for the item, which lands first. A fact checked
/// both ways (the private PR is red against the base too, and the head is green against it) cannot land private first, so
/// the two land back to back and the line says so, and only while the private PR can land at once (`ready`). A gate that cannot run (no private checkout, no cached main, a clone or
/// a fetch of the private PR that failed) refuses with nothing recorded and never passes unchecked.
pub fn gate(c: &Ctx) -> Gate {
    checked(c, &Conf::from_env(c))
}

/// [`gate`], and the base tip it refused on when a tests.yml run is building that tip, which the landing waits for
/// (`Land::overlay_gate`).
pub fn gate_or_tip(c: &Ctx) -> (Gate, Option<String>) {
    let conf = Conf::from_env(c);
    let got = checked(c, &conf);
    (got, conf.building.take())
}

/// [`gate`] with what it reads from where it runs in CONF.
fn checked(c: &Ctx, conf: &Conf) -> Gate {
    if !ours(c, conf) || queued(c, conf) {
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
    // Both cores, and their downloads, come before private main is read, so a row that lands meanwhile counts.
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

/// Whether the PR waits in its base's merge queue, said either way it matters. A queued head passed this gate in the run
/// that enqueued it, GitHub refuses a push to its branch, and the queue builds it merged with the base itself, so a
/// re-run that waits on the queue is not refused on a check the queue already covers (dotfiles#7884, ar-12802). A
/// failed read runs the gate.
fn queued(c: &Ctx, conf: &Conf) -> bool {
    let pr = &c.pr;
    match (conf.queued)(c) {
        Ok(true) => {
            conf.say(format!("overlay: #{pr} is in the merge queue, which a run gated at this head and which builds it merged with {} itself, so it is not checked again", c.onto()));
            true
        }
        Ok(false) => false,
        Err(why) => {
            conf.say(format!(
                "overlay: whether #{pr} is in the merge queue could not be read ({why}), so the gate runs"
            ));
            false
        }
    }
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
    let (rc, out, err) = run(&mut agent_core::forge::remote::git_cmd(
        dir,
        &["merge-tree", "--write-tree", head, base],
    ));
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
mod cibin;
mod docs;
mod ready;

#[cfg(test)]
mod flow;
#[cfg(test)]
mod limited;
#[cfg(test)]
mod main_run;

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::git as sh;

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

    /// An origin and a clone of it on a PR branch that rewrites the file main has; the gate fetches in process.
    fn waiting(name: &str) -> (fleet_base::test_util::Scratch, String, Ctx) {
        let s = fleet_base::test_util::Scratch::new(name);
        let top = s.0.to_string_lossy().to_string();
        let (origin, work) = (format!("{top}/origin"), format!("{top}/work"));
        sh(&s.0, &["init", "-q", "--bare", "-b", "main", &origin]);
        sh(&s.0, &["clone", "-q", &origin, &work]);
        std::fs::write(format!("{work}/f"), "a\n").unwrap();
        sh(&work, &["add", "f"]);
        sh(&work, &["commit", "-qm", "base"]);
        sh(&work, &["push", "-q", "origin", "HEAD:main"]);
        sh(&work, &["checkout", "-qb", "pr"]);
        std::fs::write(format!("{work}/f"), "b\n").unwrap();
        sh(&work, &["commit", "-qam", "pr"]);
        let c = Ctx {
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
    fn main_moves(s: &fleet_base::test_util::Scratch) {
        let top = s.0.to_string_lossy().to_string();
        let other = format!("{top}/other");
        sh(&s.0, &["clone", "-q", &format!("{top}/origin"), &other]);
        std::fs::write(format!("{other}/f"), "x\n").unwrap();
        sh(&other, &["commit", "-qam", "main moves"]);
        sh(&*other, &["push", "-q", "origin", "HEAD:main"]);
    }

    #[test]
    fn a_private_pr_behind_main_is_read_merged_with_main() {
        let (s, work, c) = waiting("overlay-private-behind");
        let top = s.0.display().to_string();
        let other = format!("{top}/other");
        sh(&s.0, &["clone", "-q", &format!("{top}/origin"), &other]);
        std::fs::write(format!("{other}/g"), "fixed\n").unwrap();
        sh(&other, &["add", "g"]);
        sh(&other, &["commit", "-qm", "main fixes a row"]);
        sh(&*other, &["push", "-q", "origin", "HEAD:main"]);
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
