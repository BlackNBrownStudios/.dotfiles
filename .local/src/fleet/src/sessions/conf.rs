//! fleet-sessions' settings, read once for a call: the env, else the settings registry for what the
//! human sets, else defaults.conf, where each default has its why. A verb, a pass and the `store
//! collect` child of a pass load the same Conf from the same env, so no setting crosses a command
//! line, and each version fleet-close-diff builds judges under its own. The structs each step reads (pass::Pass, collect::Cfg, driver::Cfg) are views of it.

use super::ledger::Ledger;
use super::pass::Pass;
use super::{browsers, bucket, close, collect, driver, facts, health};
use crate::acct::accounts::{env_set, which};
use crate::json::{self, Value};
use agent_core::settings::{checkout, Settings};
use agent_core::store;
use std::path::PathBuf;
use std::sync::OnceLock;

const DEFAULTS: &str = include_str!("defaults.conf");

/// The bucket vocabulary, written once: state.json `vocab` and the agent_session_bucket gauge carry
/// it to every reader (agent-web, hub, waybar, agent-panel, the phone), so none keeps its own list.
#[rustfmt::skip] // one line each: fact-owners and fleet_states_doc.bats read them by line
mod vocab {
    /// What needs the human first.
    pub const BUCKET_ORDER: [&str; 7] = ["NEEDS", "STALLED", "DONE", "LANDED", "CHAT", "WORKING", "PARKED"];
    /// A session whose work is done, so it is ready to wind down.
    pub const BUCKET_FINISHED: [&str; 2] = ["DONE", "LANDED"];
    /// A session an agent or the human still has to move.
    pub const BUCKET_IN_PROGRESS: [&str; 3] = ["WORKING", "NEEDS", "STALLED"];
}

/// A weekly canary eval item's slug (fleet-triage canary_slug): canary-<id>-<ISO week>, then the
/// lane for any lane but the baseline: -<harness>[-<model>], or -<model> alone for a claude lane with
/// a model, each with an effort's first two letters. canary_open (bucket.rs) tests it, for the
/// bucket's wording and the item's `canary` in the state document (row.rs row_item), which the
/// shepherd's takeover reads.
const CANARY_SLUG_RE: &str = r"^canary-[a-z0-9-]+-20[0-9]{2}w[0-9]{2}(-[a-z0-9-]+)?$";

/// The Playwright browsers the tick closes (browsers.rs): idle this long, then the least recently used
/// beyond session.AGENT_BROWSER_CAP. Idle is the newest write to the profile's history, cookies or
/// session store. The human's ask, 2026-11-30: 1h idle; revisit if a window closes mid-task.
const BROWSER_IDLE_MIN: i64 = 60; // mechanism: the human's ask, no env or setting moves it
/// The cap spares a browser used this recently, so a busy fleet loses no live one.
const BROWSER_GRACE_MIN: i64 = 10; // mechanism: a grace, not a policy

/// defaults.conf's value of `key` with its homes filled in; None for a key it does not carry.
fn default_of(key: &str) -> Option<String> {
    DEFAULTS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| l.split_once('=').filter(|(k, _)| *k == key))
        .map(|(_, v)| {
            let home = agent_core::session::home();
            v.replace("{home}", &home.to_string_lossy()).replace(
                "{state}",
                &agent_core::paths::state_home().to_string_lossy(),
            )
        })
}

/// `key` from the env when set and not empty, else its default.
fn value(key: &str) -> String {
    env_set(key).unwrap_or_else(|| default_of(key).unwrap_or_default())
}

/// `key` from the env when set, empty included (which turns it off), else its default.
fn switch(key: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default_of(key).unwrap_or_default())
}

fn text(p: PathBuf) -> String {
    p.to_string_lossy().into_owned()
}

/// `v` as a whole number, 0 or more; Err names the setting.
fn whole(key: &str, v: &str) -> Result<i64, String> {
    v.parse()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(|| format!("{key} {v:?} is not a whole number"))
}

fn number(key: &str, v: &str) -> Result<Value, String> {
    json::number(v).ok_or_else(|| format!("{key} {v:?} is not a number"))
}

/// A `session.<key>` threshold: the env, else the setting, in digits alone.
fn threshold(s: &Settings, key: &str) -> Result<String, String> {
    let v = env_set(key).map_or_else(|| s.get(&format!("session.{key}")), Ok);
    v.ok()
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .ok_or_else(|| {
            format!("{key} is not a whole number (the session.{key} setting, else the {key} env)")
        })
}

/// session.KEEP_HAND_OPEN (who: human, default false): false releases a stay or chat label once the
/// row is DONE (every plan phase ticked or queued, or its work landed) with no open ask, so the quiet
/// timer closes it. A `coordinator` row is never released: its ledger outlives its own item
/// (2026-12-18, the human). Any failed read stops the tool, as for the thresholds.
fn keep_hand_open(s: &Settings) -> Result<bool, String> {
    let v = env_set("FLEET_KEEP_HAND_OPEN").map_or_else(|| s.get("session.KEEP_HAND_OPEN"), Ok)?;
    match v.as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        v => Err(format!(
            "FLEET_KEEP_HAND_OPEN is not true or false (the session.KEEP_HAND_OPEN setting, else the env): {v}"
        )),
    }
}

/// Every setting a verb or a pass reads.
pub struct Conf {
    /// `<checkout>/.local`.
    pub local: PathBuf,
    /// The state document (agent_core::vocab).
    pub state: PathBuf,
    /// The shepherd's ledger (shepherd-stores.sh LEDGER). Its files are ledger.rs's: `labels/<sid>`
    /// (one label a line), `.closed/<sid>` (the close claim) and `nudges.jsonl` (every claim taken).
    pub ledger: PathBuf,
    closed: PathBuf,
    nudges: PathBuf,
    labels: PathBuf,
    takeovers: String,
    /// The bucket order, a space between.
    pub order: String,
    finished: String,
    progress: String,
    idle_min: String,
    idle_close: String,
    browser_cap: String,
    keep_hand_open: bool,
    chat_close_h: String,
    shell_stale: String,
    stale_hours: String,
    grace_h: String,
    overdue_min: String,
    ttl: String,
    pub bench: String,
    pub panel: String,
    sync: String,
    assess: String,
    main_cache: String,
    lib_dir: String,
    panel_secs: String,
    map: String,
    gated_re: String,
    edit_re: String,
    pub time_use: String,
    pub queue_gates: String,
    hung: String,
    ended: String,
    shared_own: String,
    gate_workflows: String,
    gate_steps: String,
    train_branch: String,
    queue_label: String,
    slot_label: String,
    partial: String,
    deploy_probes: String,
    drivers: String,
    logs: String,
    kinds: String,
    asks: String,
    pub plans: String,
    tops: OnceLock<String>,
    parked: String,
    checkouts: [String; 2],
    failures: [String; 2],
    browser_root: String,
    browser_proc: String,
}

impl Conf {
    /// The settings, or exit code 1 once a line on stderr has said which one cannot be read.
    pub fn load() -> Result<Conf, i32> {
        Conf::read().map_err(|e| {
            agent_core::settings::say("fleet-sessions", &e);
            1
        })
    }

    fn read() -> Result<Conf, String> {
        let local = crate::front::local()?;
        let settings = Settings::from_env(&checkout(&local))?;
        let ledger = store::env_dir("FLEET_SHEPHERD_DIR", "shepherd");
        let bin = |name: &str| text(local.join("bin").join(name));
        // Idle fewer minutes than FLEET_IDLE_MIN is still WORKING (it just ended a turn). The close verdict
        // (close.rs): a session with nothing left to land or answer in its pane closes once quiet
        // FLEET_IDLE_CLOSE_MIN, quiet being the smaller of idle and age (provisional, 2026-11-17: the human asked
        // for one static timer in place of the human and coordinator keeps; revisit if a window closes while the
        // human is mid-way through it). A session in manual permission mode is not on it: #2377 dropped that keep
        // unasked, and it closed the human's chat three times on 2026-11-30.
        Ok(Conf {
            state: agent_core::vocab::fleet_state_file(),
            closed: ledger.join(".closed"),
            nudges: ledger.join("nudges.jsonl"),
            labels: ledger.join("labels"),
            takeovers: text(ledger.join(".takeover")),
            order: vocab::BUCKET_ORDER.join(" "),
            finished: vocab::BUCKET_FINISHED.join(" "),
            progress: vocab::BUCKET_IN_PROGRESS.join(" "),
            keep_hand_open: keep_hand_open(&settings)?,
            idle_min: threshold(&settings, "FLEET_IDLE_MIN")?,
            idle_close: threshold(&settings, "FLEET_IDLE_CLOSE_MIN")?,
            browser_cap: threshold(&settings, "AGENT_BROWSER_CAP")?,
            chat_close_h: value("FLEET_CHAT_CLOSE_H"),
            shell_stale: value("FLEET_SHELL_STALE_MIN"),
            stale_hours: value("MAIN_STALE_HOURS"),
            grace_h: value("FLEET_LABEL_GRACE_H"),
            overdue_min: value("FLEET_OVERDUE_MIN"),
            ttl: value("FLEET_MAIN_TTL"),
            bench: value("FLEET_BENCH"),
            panel: value("AGENT_PANEL"),
            sync: env_set("SCHEDULES_SYNC").unwrap_or_else(|| bin("schedules-sync")),
            assess: which("fleet-assess").map_or_else(|| bin("fleet-assess"), text),
            main_cache: env_set("MAIN_CACHE").unwrap_or_else(|| text(cache_home().join("fleet"))),
            lib_dir: text(local.join("lib")),
            panel_secs: value("_FH_PANEL_SECS"),
            map: value("SO_PROJECT_MAP"),
            gated_re: value("BOARD_GATED_RE"),
            edit_re: agent_core::transcript::edit_tools_re(),
            time_use: value("FLEET_TIME_USE_CONF"),
            queue_gates: value("FLEET_QUEUE_GATES"),
            hung: value("HUNG_REASON"),
            ended: value("ENDED_REASON"),
            shared_own: switch("FLEET_SHARED_RED_OWN"),
            gate_workflows: value("FLEET_GATE_WORKFLOWS"),
            gate_steps: switch("FLEET_GATE_LINE_STEPS"),
            train_branch: switch("FLEET_TRAIN_BRANCH"),
            queue_label: switch("FLEET_QUEUE_LABEL"),
            slot_label: switch("FLEET_SLOT_LABEL"),
            partial: value("FLEET_PARTIAL_RUNS"),
            deploy_probes: switch("FLEET_DEPLOY_PROBES"),
            drivers: train_drivers(),
            logs: value("FLEET_GATE_LOGS"),
            kinds: value("DISPATCH_KINDS"),
            asks: text(agent_core::asks::root()),
            plans: text(store::path("plans")),
            tops: OnceLock::new(),
            parked: text(agent_core::parked::root()),
            checkouts: [value("DOTFILES"), value("DOTFILES_PRIVATE")],
            failures: [value("UNITY_TEST_FAILURES"), value("UNITY_POOL_FAILURES")],
            browser_root: browser_root(),
            browser_proc: value("AGENT_BROWSER_PROC"),
            ledger,
            local,
        })
    }

    /// The pass a read goes through: `cache` its scratch dir and `shard` its row's part of it.
    /// `close_self` makes the PR store catch up before each repo's read.
    pub fn pass<'a>(
        &'a self,
        cache: &'a str,
        shard: &'a str,
        close_self: bool,
    ) -> Result<Pass<'a>, String> {
        Ok(Pass {
            cache,
            main_cache: &self.main_cache,
            shard,
            sync: &self.sync,
            close_self,
            gate_workflows: &self.gate_workflows,
            gate_steps: &self.gate_steps,
            train_branch: &self.train_branch,
            slot_label: &self.slot_label,
            queue_label: &self.queue_label,
            map: &self.map,
            lib_dir: &self.lib_dir,
            ttl: whole("FLEET_MAIN_TTL", &self.ttl)? as u64,
            gated_re: &self.gated_re,
        })
    }

    /// What main health reads a default branch's runs by.
    pub fn rules(&self) -> Result<health::Rules<'_>, String> {
        let h = &self.stale_hours;
        let hours = h.parse::<f64>().ok().filter(|h| h.is_finite());
        Ok(health::Rules {
            partial: &self.partial,
            stale_hours: hours.ok_or_else(|| format!("MAIN_STALE_HOURS {h:?} is not a number"))?,
            deploy_probes: &self.deploy_probes,
        })
    }

    /// The bucket classifier's thresholds and words.
    pub fn rule(&self) -> Result<bucket::Rule, String> {
        Ok(bucket::Rule {
            idle_min: whole("FLEET_IDLE_MIN", &self.idle_min)?,
            stale_min: whole("FLEET_SHELL_STALE_MIN", &self.shell_stale)?,
            hung: self.hung.clone(),
            ended: self.ended.clone(),
            canary: CANARY_SLUG_RE.to_string(),
        })
    }

    pub fn ledger(&self) -> Ledger<'_> {
        Ledger {
            dir: &self.ledger,
            closed: &self.closed,
            nudges: &self.nudges,
            labels: &self.labels,
            state: &self.state,
        }
    }

    /// What `store collect` builds a pass's rows from; `close_self` names the one session to build.
    pub fn collect<'a>(
        &'a self,
        cache: &'a str,
        close_self: &'a str,
    ) -> Result<collect::Cfg<'a>, String> {
        let s = String::as_str;
        Ok(collect::Cfg {
            pass: self.pass(cache, "", !close_self.is_empty())?,
            rules: self.rules()?,
            rule: self.rule()?,
            ledger: self.ledger(),
            close_self,
            conf: &self.time_use,
            finished: &self.finished,
            tops: self
                .tops
                .get_or_init(|| facts::store_tops(&[text(store::root()), value("NOTES_DIR")])),
            kinds: &self.kinds,
            gates: &self.queue_gates,
            asks: &self.asks,
            plans: &self.plans,
            edit_re: &self.edit_re,
            drivers: &self.drivers,
            logs: &self.logs,
            assess: &self.assess,
            panel: &self.panel,
            parked: &self.parked,
            checkouts: self.checkouts.each_ref().map(s),
            panel_secs: &self.panel_secs,
            shared_own: &self.shared_own,
            failures: self.failures.each_ref().map(s),
        })
    }

    /// What the driver does with a pass's rows; `close_self` as in `collect`.
    pub fn driver<'a>(&'a self, close_self: &'a str) -> driver::Cfg<'a> {
        driver::Cfg {
            ledger: self.ledger(),
            takeovers: &self.takeovers,
            bench: &self.bench,
            grace_h: whole("FLEET_LABEL_GRACE_H", &self.grace_h),
            order: &self.order,
            finished: &self.finished,
            progress: &self.progress,
            idle_min: &self.idle_min,
            overdue_floor: number("FLEET_OVERDUE_MIN", &self.overdue_min),
            close_self,
            verdict: self.verdict(close_self),
            browsers: self.browsers(),
        }
    }

    /// The close verdict's settings, `asker` the session asking to close itself.
    pub fn verdict(&self, asker: &str) -> Result<close::Cfg, String> {
        Ok(close::Cfg {
            idle_close: number("FLEET_IDLE_CLOSE_MIN", &self.idle_close)?,
            chat_close_h: number("FLEET_CHAT_CLOSE_H", &self.chat_close_h)?,
            keep_hand_open: self.keep_hand_open,
            asker: asker.to_string(),
        })
    }

    fn browsers(&self) -> Result<driver::Browsers<'_>, String> {
        Ok(driver::Browsers {
            proc: &self.browser_proc,
            root: &self.browser_root,
            rule: browsers::Rule {
                idle_min: BROWSER_IDLE_MIN,
                cap: whole("AGENT_BROWSER_CAP", &self.browser_cap)?,
                grace_min: BROWSER_GRACE_MIN,
            },
        })
    }

    /// Where the shared bash libs are, for the checkout reads held.rs makes outside a pass.
    pub fn lib_dir(&self) -> &str {
        &self.lib_dir
    }

    pub fn edit_re(&self) -> &str {
        &self.edit_re
    }

    /// The age in seconds past which the state document is stale, or -1 (every document is) with the
    /// complaint on stderr.
    pub fn stale_secs(&self) -> i64 {
        use agent_core::fleet_state::{conf_path, stale_secs};
        stale_secs(&conf_path(&self.local)).unwrap_or_else(|e| {
            eprintln!("{e}");
            -1
        })
    }
}

fn cache_home() -> PathBuf {
    agent_core::paths::env_path("XDG_CACHE_HOME")
        .unwrap_or_else(|| agent_core::session::home().join(".cache"))
}

/// Where train.py land records its lander's pid, driver-<sha1 of the clone's origin URL, 10 chars>-<train
/// number> (unity-core-playground train.py drive, under gate-line.py's CACHE_DIR). A train wait is the
/// session's only while something lands the train (landing.rs train_lapse): its own gate, the train's own CI,
/// or that live lander. Train #3222 sat green with no lander 02:21Z-04:47Z on 2026-11-24 while every member's
/// gate-and-land had exited, and agent-8 (#3214) read WORKING idle 120m (ar-5089).
fn train_drivers() -> String {
    env_set("FLEET_TRAIN_DRIVERS")
        .or_else(|| env_set("GATE_LINE_CACHE"))
        .unwrap_or_else(|| text(agent_core::session::home().join(".cache/gate-line")))
}

fn browser_root() -> String {
    env_set("AGENT_BROWSER_ROOT")
        .or_else(|| env_set("PLAYWRIGHT_BROWSERS_PATH"))
        .unwrap_or_else(|| text(agent_core::session::home().join(".cache/ms-playwright")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_is_a_key_and_a_value() {
        for l in DEFAULTS
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (k, v) = l.split_once('=').expect(l);
            assert!(!v.is_empty() && default_of(k).is_some(), "{l}");
        }
        assert_eq!(default_of("NO_SUCH_KEY"), None);
        for k in [
            "FLEET_MAIN_TTL",
            "FLEET_SHELL_STALE_MIN",
            "FLEET_LABEL_GRACE_H",
        ] {
            whole(k, &default_of(k).unwrap()).unwrap();
        }
        assert!(default_of("NOTES_DIR").unwrap().ends_with("/.notes"));
    }

    /// The line a bash lib sets `key` by, under .local/lib, with this default in it.
    #[test]
    fn a_default_a_shared_lib_sets_too_is_that_libs() {
        let libs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib");
        for (lib, key, line) in [
            (
                "main-state.sh",
                "MAIN_STALE_HOURS",
                ": \"${MAIN_STALE_HOURS:={}}\"",
            ),
            ("fleet-hosts.sh", "_FH_PANEL_SECS", "_FH_PANEL_SECS={}"),
            ("plan-phases.sh", "BOARD_GATED_RE", "BOARD_GATED_RE='{}'"),
            (
                "fleet-worker-panel.sh",
                "FLEET_GATE_LOGS",
                ": \"${FLEET_GATE_LOGS:={}}\"",
            ),
        ] {
            let text = std::fs::read_to_string(libs.join(lib)).unwrap();
            let want = line.replace("{}", &default_of(key).unwrap());
            assert!(text.lines().any(|l| l == want), "{lib} has no line {want}");
        }
    }

    #[test]
    fn a_mistyped_number_names_its_setting() {
        assert_eq!(whole("K", "12"), Ok(12));
        assert!(whole("K", "-1").unwrap_err().starts_with("K \"-1\""));
        assert!(number("K", "x").is_err());
    }
}
