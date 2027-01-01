//! agent-mqtt-publish: mirror the agent fleet's status into Home Assistant over MQTT.
//!
//! Three topics are not HA entities: agents/<host>/summary/bar, the lease holder's `hub bar --json`
//! for the chip hovers, agents/<host>/summary/projects, its `hub projects --json` for the projects
//! chip, and agents/<host>/summary/feed, whether this host holds the fleet lease. Every other topic
//! uses HA MQTT discovery: runners, watches, the dispatch queue, the shepherd, the pager, the fleet
//! overview and the fleet cards appear as sensors with no HA-side config, and one that disappears
//! is deleted, not left as a ghost. mqtt2prom keeps only numeric and boolean keys, so each text
//! fact Prometheus needs has a number beside it.
//!
//! The cache under `~/.local/state/agent-mqtt` holds one file per topic in `sent/` (the last payload the
//! broker took, the topic with / as %), the slow readers' last reads in `read/` with a `.lock`
//! beside each (held while that reader runs, its mtime the last start), and `pending/`, the
//! runners a `--runner` run found the publish lock busy for.

use agent_core::digits;
use fleet_base::clock;
use fleet_base::json::{self, Value};
use std::cell::OnceCell;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

const HELP: &str = "agent-mqtt-publish - mirror the agent fleet's status into Home Assistant over MQTT.

  agent-mqtt-publish            publish what changed since the last run
  agent-mqtt-publish --full     republish everything (the timer; refreshes expire_after)
  agent-mqtt-publish --bar      summary/bar, read now, and summary/projects after a newer dispatch record (agent-mqtt-bar.timer, every minute)
  agent-mqtt-publish --dry-run  print `topic<TAB>payload` lines, touch nothing
  agent-mqtt-publish --runner <name>  that runner's entity and the feed line, deleting nothing (agentctl's status hook)

Entities use HA MQTT discovery: runners, watches, the dispatch queue, the shepherd, the pager, the
fleet overview and the fleet cards appear as sensors with no HA-side config, and one that
disappears is deleted. Each text fact Prometheus needs has a number beside it: runner
updated_epoch, duration_s (null while one runs) and outcome_code (0 ok, 1 warn, 2 fail, null when
none is recorded), and watch since_epoch.
Triggers: agentctl after every status write (--runner), sentinel on a watch state change,
agent-mqtt-publish.timer (--full, every 5 minutes) and agent-mqtt-bar.timer (--bar, every minute).
Broker comes from ~/.config/agent-mqtt.env (private overlay); with none set this is a no-op.";

/// The hidden mode a detached slow reader runs in: `--land-read <secs> <read file> <cmd...>`.
const LAND_READ: &str = "--land-read";
/// 3x the timer cadence (agent-mqtt-publish.timer, 5 min): a workstation that is off or asleep
/// turns its sensors `unavailable` instead of leaving them stale-but-green.
const EXPIRE_AFTER: i64 = 900; // mechanism: three timer ticks
/// Seconds each slow reader may run by default. They read the agent-queue store, so a locked store
/// must not hold the publish lock or the --full run past TimeoutStartSec=60: the lock wait (20s) plus
/// this and its KILL grace leaves 13s for the publishes, which took under 5s on 2026-11-27 (ar-1486).
const READER_TIMEOUT: u64 = 25; // mechanism: a guard that fits the unit's TimeoutStartSec
/// Seconds between a cut-off reader's TERM and its KILL (timeout -k).
const READER_GRACE: u64 = 2; // mechanism: the TERM-to-KILL grace
/// Under fleet-state.timer's minute, so the slow readers render at least once a tick.
const READER_TTL: i64 = 45; // mechanism: under the state timer's minute
/// The publish lock's wait: under the --full unit's TimeoutStartSec, with the snapshot after it.
const LOCK_WAIT: u64 = 20; // mechanism: under the unit's TimeoutStartSec
/// A --runner run's: two --runner runs back to back, well under agentctl's 5s hook budget (ar-8477).
const RUNNER_LOCK_WAIT: u64 = 2; // mechanism: under agentctl's 5s budget

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Diff,
    Full,
    Bar,
    Dry,
}

impl Mode {
    fn word(self) -> &'static str {
        match self {
            Mode::Diff => "diff",
            Mode::Full => "full",
            Mode::Bar => "bar",
            Mode::Dry => "dry",
        }
    }
}

/// One `topic<TAB>payload` message.
type Line = (String, String);

struct Ctx {
    mode: Mode,
    quiet: bool,
    runner: String,
    conf_dir: PathBuf,
    state_dir: PathBuf,
    watches: String,
    wstate: String,
    cache: PathBuf,
    manifest_reader: PathBuf,
    reader_timeout: u64,
    host: String,
    port: String,
    pub_timeout: String,
    retries: u32,
    backoff: u64,
    host_name: String,
    host_id: String,
    web: String,
    web_auth: Vec<String>,
    held: OnceCell<bool>,
}

/// `[[ $s =~ ^[1-9][0-9]*$ ]]`.
fn positive(s: &str) -> bool {
    s.as_bytes()
        .first()
        .is_some_and(|b| (b'1'..=b'9').contains(b))
        && digits(s)
}

/// Topic-safe id: lowercase, [a-z0-9_] only, as `tr '[:upper:]' '[:lower:]' | tr -c 'a-z0-9_\n' '_'`.
fn slug(s: &str) -> String {
    s.bytes()
        .map(|b| {
            let l = b.to_ascii_lowercase();
            if l.is_ascii_lowercase() || l.is_ascii_digit() || l == b'_' || l == b'\n' {
                l as char
            } else {
                '_'
            }
        })
        .collect()
}

/// `<text>` as `$(cat <file>)` reads it: trailing newlines dropped, empty for no file.
fn cat(p: impl AsRef<Path>) -> String {
    fleet_base::text::cat(p).unwrap_or_default()
}

/// `<p>` exists and was written under `<within>` seconds ago.
fn young(p: &Path, within: i64) -> bool {
    agent_core::files::written_ago(p).is_some_and(|ago| ago < within)
}

/// A command's output as `$(cmd 2>/dev/null)` gives it, and whether it exited 0.
fn read_cmd(cmd: &mut Command) -> (bool, String) {
    let (rc, out) = fleet_base::code_and_out(cmd.stdin(Stdio::null()).stderr(Stdio::null()));
    (rc == 0, out.trim_end_matches('\n').to_string())
}

/// Whether a command exits 0, its output dropped.
fn ok(cmd: &mut Command) -> bool {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::status(cmd).is_ok_and(|s| s.success())
}

/// The widget key as curl options (`agent_web::key_args`); none when there is no curl.
fn web_auth() -> Vec<String> {
    if fleet_base::which("curl").is_none() {
        return Vec::new();
    }
    crate::agent_web::key_args().unwrap_or_default()
}

/// The broker settings file's assignments (`AGENT_MQTT_CONF`), which win over the environment, as
/// sourcing it did.
fn conf_file() -> Vec<(String, String)> {
    let home = agent_core::session::home().display().to_string();
    let base = fleet_base::env_set("XDG_CONFIG_HOME").unwrap_or_else(|| format!("{home}/.config"));
    let path = fleet_base::var_or("AGENT_MQTT_CONF", &format!("{base}/agent-mqtt.env"));
    fs::read_to_string(path)
        .map(|t| agent_core::conf::assignments(&t, &home))
        .unwrap_or_default()
}

/// `k`'s value from the settings file, else from the environment, as sourcing the file after the
/// environment gave it; None when unset or empty, the bash `${k:-...}` test.
fn setting(file: &[(String, String)], k: &str) -> Option<String> {
    file.iter()
        .rev()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v.clone())
        .or_else(|| fleet_base::env_set(k))
        .filter(|v| !v.is_empty())
}

/// `$var`, else `$HOME/<rel>`.
fn home_path(set: &dyn Fn(&str) -> Option<String>, var: &str, home: &Path, rel: &str) -> PathBuf {
    set(var).map_or_else(|| home.join(rel), PathBuf::from)
}

/// `v` as a number when `ok(v)`, else `d`.
fn num_or<T: std::str::FromStr>(v: &str, ok: fn(&str) -> bool, d: T) -> T {
    if ok(v) {
        v.parse().unwrap_or(d)
    } else {
        d
    }
}

/// The watch manifests and their state dir: WATCH_DIR or SENTINEL_WATCHES, else the watches store;
/// WATCH_STATE_DIR or SENTINEL_STATE, else watch-companion's.
fn watch_dirs(
    set: &dyn Fn(&str) -> Option<String>,
    home: &Path,
) -> Result<(String, String), String> {
    let env2 = |a: &str, b: &str| set(a).or_else(|| set(b));
    let watches = match env2("WATCH_DIR", "SENTINEL_WATCHES") {
        Some(w) => w,
        None => agent_core::store::dir("watches")
            .map_err(|e| e.to_string())?
            .display()
            .to_string(),
    };
    let wstate = env2("WATCH_STATE_DIR", "SENTINEL_STATE").unwrap_or_else(|| {
        home.join(".local/state/watch-companion")
            .display()
            .to_string()
    });
    Ok((watches, wstate))
}

/// The value of `key=` in a runner's status file, empty when it has none.
fn status_kv(status: &str, key: &str) -> String {
    status
        .lines()
        .find_map(|l| l.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
        .unwrap_or_default()
        .to_string()
}

/// A last-outcome's class (bad, wait, ok; None for no verdict) and its code for Prometheus: 0 ok,
/// 1 wait or PENDING, 2 bad, null for none.
fn verdict_class(outcome: &str) -> (Option<&'static str>, Value) {
    use agent_core::verdicts::{is_bad, is_verdict, is_wait};
    let class = if is_bad(outcome) {
        Some("bad")
    } else if is_wait(outcome) {
        Some("wait")
    } else if is_verdict(outcome) {
        Some("ok")
    } else {
        None
    };
    let code = match (outcome, class) {
        ("PENDING", _) | (_, Some("wait")) => Value::Num(1.0),
        (_, Some("ok")) => Value::Num(0.0),
        (_, Some("bad")) => Value::Num(2.0),
        _ => Value::Null,
    };
    (class, code)
}

/// A level's rank, because mqtt2prom drops text: low 1, normal 2, high 3, urgent 4, else null.
fn severity_rank(level: &str) -> Value {
    match level {
        "low" => Value::Num(1.0),
        "normal" => Value::Num(2.0),
        "high" => Value::Num(3.0),
        "urgent" => Value::Num(4.0),
        _ => Value::Null,
    }
}

/// A watch's manifest labels on its payload: `system`, `bookkeeping` and, since mqtt2prom drops text,
/// each system id again as a `system_<id>` boolean. A watch the labels do not name is no system.
fn put_labels(payload: &mut Value, labels: &[(String, String, String)], name: &str) {
    let (b, s) = labels
        .iter()
        .find(|(n, _, _)| n == name)
        .map(|(_, b, s)| (b.as_str(), s.as_str()))
        .unwrap_or(("false", ""));
    payload.put("system", Value::Str(s.to_string()));
    payload.put("bookkeeping", json::parse(b).unwrap_or(Value::Bool(false)));
    for id in s.split(',').filter(|i| !i.is_empty()) {
        let key: String = id
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        payload.put(&format!("system_{key}"), Value::Bool(true));
    }
}

/// The slow readers one snapshot started, each None where this host does not run it.
struct Readers {
    dispatch: Option<Pending>,
    overview: Option<Pending>,
    bar: Option<Pending>,
    projects: Option<Pending>,
    cards: Option<Pending>,
}

/// `<tool> stats` as JSON when the tool is here, it answers, and `key` is a number in it.
fn tool_stats(tool: &str, key: &str) -> Option<Value> {
    fleet_base::which(tool)?;
    match read_cmd(Command::new(tool).arg("stats")) {
        (true, s) => json::parse(&s).filter(|d| is_num(d.at(key))),
        _ => None,
    }
}

impl Ctx {
    fn new(mode: Mode, quiet: bool, runner: String) -> Result<Ctx, String> {
        let file = conf_file();
        // Every setting reads the conf file first, as the bash sourced it before reading any.
        let set = |k: &str| setting(&file, k);
        let get = |k: &str| set(k).unwrap_or_default();
        let or = |k: &str, d: &str| set(k).unwrap_or_else(|| d.to_string());
        let home = agent_core::session::home();
        let (watches, wstate) = watch_dirs(&set, &home)?;
        let manifest_reader = match set("SENTINEL_MANIFEST") {
            Some(m) => PathBuf::from(m),
            None => fleet_base::checkout::local()?.join("bin/sentinel-manifest"),
        };
        let host_name = Some(get("AGENT_MQTT_HOST_ID"))
            .filter(|h| !h.is_empty())
            .unwrap_or_else(fleet_store::hosts::short_name);
        Ok(Ctx {
            mode,
            quiet,
            runner,
            conf_dir: home_path(&set, "AGENTCTL_CONF_DIR", &home, ".config/agentctl/agents"),
            state_dir: home_path(&set, "AGENTCTL_STATE_DIR", &home, ".local/state/agentctl"),
            watches,
            wstate,
            cache: home.join(".local/state/agent-mqtt"),
            manifest_reader,
            reader_timeout: num_or(&get("AGENT_MQTT_READER_TIMEOUT"), positive, READER_TIMEOUT),
            host: get("AGENT_MQTT_HOST"),
            port: or("AGENT_MQTT_PORT", "1883"),
            pub_timeout: or("AGENT_MQTT_TIMEOUT", "3"),
            retries: num_or(&or("AGENT_MQTT_RETRIES", "2"), digits, 2),
            backoff: num_or(&or("AGENT_MQTT_BACKOFF", "1"), digits, 1),
            host_id: slug(&host_name),
            host_name,
            web: or("AGENT_WEB_URL", "http://127.0.0.1:8790"),
            web_auth: web_auth(),
            held: OnceCell::new(),
        })
    }

    /// A status line on stderr, `agent-mqtt-publish: <text>`; --quiet drops it.
    fn say(&self, msg: &str) {
        if !self.quiet {
            eprintln!("agent-mqtt-publish: {msg}");
        }
    }

    /// `fleet-lease held`: this machine holds the fleet lease. Read once a run.
    fn lease_held(&self) -> bool {
        *self
            .held
            .get_or_init(|| ok(Command::new("fleet-lease").arg("held")))
    }

    /// This machine sends summary/dispatch: it describes the fleet's one queue, so only the lease
    /// holder sends it (ar-4306: a peer whose store clone stopped syncing sent 622 queued).
    fn dispatch_here(&self) -> bool {
        fleet_base::which("fleet-dispatch").is_some() && self.lease_held()
    }

    /// This machine reads the lease holder's views, summary/bar, summary/projects and summary/cards.
    fn bar_here(&self) -> bool {
        fleet_base::which("hub").is_some() && self.lease_held()
    }

    /// The sent file of `topic`: the last payload the broker accepted for it.
    fn tfile(&self, topic: &str) -> PathBuf {
        self.cache.join("sent").join(topic.replace('/', "%"))
    }

    /// The read cache of `topic`'s slow reader: the last output it landed (empty when it failed).
    /// Its mtime is the read's, so a repeat read whose payload did not change still counts, which
    /// the sent file (rewritten only on a change) did not (ar-7869).
    fn rfile(&self, topic: &str) -> PathBuf {
        self.cache.join("read").join(topic.replace('/', "%"))
    }

    fn summary(&self, id: &str) -> String {
        format!("agents/{}/summary/{id}", self.host_id)
    }

    /// The discovery message then the state message of one entity.
    fn emit(&self, kind: &str, name: &str, icon: &str, state: String, extra: Value) -> Vec<Line> {
        let id = slug(name);
        let (eid, label) = match kind {
            "runner" => (format!("agent_{id}"), name),
            "watch" => (format!("agent_watch_{id}"), name),
            _ => (
                format!("agent_{id}"),
                match id.as_str() {
                    "dispatch" => "Dispatch queue",
                    "shepherd" => "Shepherd due lines",
                    "pager" => "Pages undelivered (24h)",
                    "overview" => "Fleet overview",
                    "cards" => "Fleet cards",
                    _ => name,
                },
            ),
        };
        let uid = format!("agent_{}_{kind}_{id}", self.host_id);
        let base = format!("agents/{}/{kind}/{id}", self.host_id);
        let s = |v: &str| Value::Str(v.to_string());
        let mut config = Value::obj(vec![
            ("name", s(label)),
            ("unique_id", s(&uid)),
            ("default_entity_id", Value::Str(format!("sensor.{eid}"))),
            ("state_topic", s(&base)),
            ("value_template", s("{{ value_json.state }}")),
            ("json_attributes_topic", s(&base)),
            ("expire_after", Value::Num(EXPIRE_AFTER as f64)),
            ("icon", s(icon)),
            (
                "device",
                Value::obj(vec![
                    (
                        "identifiers",
                        Value::Arr(vec![Value::Str(format!("agent_fleet_{}", self.host_id))]),
                    ),
                    (
                        "name",
                        Value::Str(format!("Agent fleet ({})", self.host_name)),
                    ),
                    ("manufacturer", s("agentctl")),
                    ("model", s("agent-mqtt-publish")),
                ]),
            ),
        ]);
        for (k, v) in extra.entries() {
            config.put(k, v.clone());
        }
        vec![
            (
                format!("homeassistant/sensor/{uid}/config"),
                config.to_json(),
            ),
            (base, state),
        ]
    }

    fn unit_prop(&self, unit: &str, prop: &str) -> String {
        let args = ["--user", "show", unit, "-p", prop, "--value"];
        read_cmd(Command::new("systemctl").args(args)).1
    }

    /// A timestamp property as `@<epoch>` (`--timestamp=unix`), so no `date -d` parses systemd's own text.
    fn unit_stamp(&self, unit: &str, prop: &str) -> String {
        let args = [
            "--user",
            "show",
            unit,
            "-p",
            prop,
            "--value",
            "--timestamp=unix",
        ];
        read_cmd(Command::new("systemctl").args(args)).1
    }

    /// Seconds the unit's last run took, from systemd's monotonic start and exit stamps; null while
    /// it runs (the exit is an earlier run's) or when it never ran.
    fn last_run_secs(&self, unit: &str) -> Value {
        let start = self.unit_prop(unit, "ExecMainStartTimestampMonotonic");
        let end = self.unit_prop(unit, "ExecMainExitTimestampMonotonic");
        if !positive(&start) || !digits(&end) {
            return Value::Null;
        }
        match (start.parse::<u128>(), end.parse::<u128>()) {
            (Ok(s), Ok(e)) if e >= s => Value::Num(((e - s) / 1_000_000) as f64),
            _ => Value::Null,
        }
    }

    /// The runner's discovery and state lines, from its conf and status file.
    fn runner_lines(&self, conf: &Path) -> Vec<Line> {
        let name = conf
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let name = name.strip_suffix(".conf").unwrap_or(name);
        let dir = self.state_dir.join(name);
        let status = fs::read_to_string(dir.join("status")).unwrap_or_default();
        let kv = |k: &str| status_kv(&status, k);
        let state = kv("state");
        let updated = kv("updated");
        let unit = format!("agentctl@{name}.service");
        let active = self.unit_prop(&unit, "ActiveState");
        let next = self.unit_stamp(&format!("agentctl-{name}.timer"), "NextElapseUSecRealtime");
        let outcome = cat(dir.join("last-outcome"));
        let (class, outcome_code) = verdict_class(&outcome);
        let s = |v: &str| Value::Str(v.to_string());
        let payload = Value::obj(vec![
            (
                "state",
                s(if state.is_empty() { "unknown" } else { &state }),
            ),
            ("project", s(&kv("project"))),
            ("item", s(&kv("item"))),
            ("detail", s(&kv("detail"))),
            ("updated", iso(&updated)),
            ("last_outcome", s(&outcome)),
            ("unit", s(&active)),
            ("next_run", iso_ts(&next)),
            // Booleans, because mqtt2prom drops text: these are what Prometheus sees. A hand-fired
            // runner (no clock) keeps one old verdict: only its state can fail it.
            (
                "failed",
                Value::Bool(state == "error" || (!hand_fired(conf) && class == Some("bad"))),
            ),
            // Waiting on a human is not a failure, but it is the one state worth a glance.
            (
                "blocked",
                Value::Bool(state == "blocked" || class == Some("wait")),
            ),
            (
                "running",
                Value::Bool(active == "active" || active == "activating"),
            ),
            ("updated_epoch", epoch_num(&updated)),
            ("duration_s", self.last_run_secs(&unit)),
            ("outcome_code", outcome_code),
        ]);
        self.emit(
            "runner",
            name,
            "mdi:robot",
            payload.to_json(),
            Value::Obj(Vec::new()),
        )
    }

    /// The manifests' system ids and bookkeeping flag by watch name, read in one call: the Command
    /// Center groups watches by them (ar-6154). None when the read fails, so every watch publishes
    /// no labels and the gap shows, instead of each reading as a health watch with no system.
    fn watch_labels(&self) -> Option<Vec<(String, String, String)>> {
        let (good, out) = read_cmd_stderr(
            Command::new(&self.manifest_reader)
                .arg("labels")
                .arg(&self.watches),
        );
        if !good {
            eprintln!(
                "agent-mqtt-publish: sentinel-manifest labels failed; watch labels not published"
            );
            return None;
        }
        Some(
            out.lines()
                .filter_map(|l| {
                    let mut f = l.splitn(3, '\t');
                    let n = f.next().unwrap_or_default();
                    (!n.is_empty()).then(|| {
                        (
                            n.to_string(),
                            f.next().unwrap_or_default().to_string(),
                            f.next().unwrap_or_default().to_string(),
                        )
                    })
                })
                .collect(),
        )
    }

    /// The watch lines: every manifest where Sentinel runs (watch_rc 0), none elsewhere, where main
    /// retracts the ones sent before. A paused manifest shows as paused.
    fn watch_lines(&self, watch_rc: i32) -> Vec<Line> {
        if watch_rc != 0 {
            return Vec::new();
        }
        let now = clock::now();
        let labels = self.watch_labels();
        let quarantine = crate::bench::watch::quarantine_dir();
        let mut out = Vec::new();
        for f in manifests(&self.watches) {
            let base = f.rsplit('/').next().unwrap_or_default();
            let paused = base.ends_with(".paused");
            let name = base.strip_suffix(".paused").unwrap_or(base);
            let name = name.strip_suffix(".yaml").unwrap_or(name);
            let mut payload = self.watch_payload(&f, name, paused, quarantine.as_deref(), now);
            if let Some(labels) = &labels {
                put_labels(&mut payload, labels, name);
            }
            out.extend(self.emit(
                "watch",
                name,
                "mdi:eye",
                payload.to_json(),
                Value::Obj(Vec::new()),
            ));
        }
        out
    }

    /// One watch's state payload from its manifest `f` and watch-companion's files.
    fn watch_payload(
        &self,
        f: &str,
        name: &str,
        paused: bool,
        quarantine: Option<&str>,
        now: i64,
    ) -> Value {
        let state_of = |ext: &str| cat(format!("{}/{name}.{ext}", self.wstate));
        // First: a leftover TRIP of a paused watch reads no quarantine.
        let ws = if paused {
            "PAUSED".into()
        } else {
            state_of("state")
        };
        let tripped = ws == "TRIP" || ws == "ERROR";
        let quarantined = if !tripped {
            Value::Bool(false)
        } else {
            // A quarantine store that cannot be read is null, never "not quarantined" (ar-8863).
            quarantine.map_or(Value::Null, |q| {
                Value::Bool(crate::bench::watch::quarantined(q, &self.wstate, name, now))
            })
        };
        let since = state_of("since");
        let lr = state_of("lastrun");
        // A paused watch is not polled on purpose, so it is never stale.
        let stale = !paused && crate::bench::watch::is_stale(f, &lr, now);
        let severity = crate::bench::watch::trip_level(f, &self.wstate);
        Value::obj(vec![
            (
                "state",
                Value::Str(if ws.is_empty() { "NEW".into() } else { ws }),
            ),
            ("paused", Value::Bool(paused)),
            ("since", iso(&since)),
            ("last_run", iso(&lr)),
            ("tripped", Value::Bool(tripped)),
            ("stale", Value::Bool(stale)),
            ("since_epoch", epoch_num(&since)),
            // The level of the trip on (a probe page: line) else the manifest severity, ranked
            // because mqtt2prom drops text: the command-center catch-all warns on a low one.
            ("severity", json::str_or_null(&severity)),
            ("severity_rank", severity_rank(&severity)),
            // A red its owner took on with an expiry: the rollup counts it a warning, not down.
            ("quarantined", quarantined),
        ])
    }

    /// The summary/feed line: whether this host holds the fleet lease. Every host sends it, a peer
    /// false rather than nothing, so a former holder's retained true is overwritten (ar-3920).
    fn feed_line(&self) -> Line {
        (
            self.summary("feed"),
            format!("{{\"lease_holder\":{}}}", self.lease_held()),
        )
    }

    /// The command a slow reader runs, read at most once per `ttl`. Each run takes the first that
    /// applies:
    ///   - a read younger than `ttl`: that read.
    ///   - a reader in flight (another run started it): a diff run takes the last read now; a
    ///     --full run awaits it.
    ///   - a diff run inside `ttl` of a start that landed nothing: the last read. A --full run
    ///     starts one anyway, so a dead try never holds the timer's run off.
    ///   - else: start the reader detached and await it.
    ///
    /// A reader cut off yields the last read or send while younger than EXPIRE_AFTER, so a slow pass
    /// keeps the HA entity; one that keeps hanging past that drops the topic. A failed reader yields
    /// nothing. A dry run reads now and keeps nothing.
    fn slow_reader(&self, id: &str, ttl: i64, cmd: Vec<String>) -> Pending {
        if self.mode == Mode::Dry {
            let secs = self.reader_timeout;
            return Pending::Dry(std::thread::spawn(move || {
                let (good, out) = read_cmd(&mut timeout_cmd(secs, &cmd));
                if good {
                    out
                } else {
                    String::new()
                }
            }));
        }
        let topic = self.summary(id);
        let sent = self.tfile(&topic);
        let read = self.rfile(&topic);
        if young(&read, ttl) {
            return Pending::Ready(cat(&read));
        }
        let lock = PathBuf::from(format!("{}.lock", read.display()));
        // Read before the open below, which creates a first lock and would date a start that never ran.
        let started = young(&lock, ttl);
        let Ok(lf) = OpenOptions::new().append(true).create(true).open(&lock) else {
            return Pending::Last { read, sent };
        };
        if lf.try_lock().is_err() {
            return if self.mode == Mode::Diff {
                Pending::Last { read, sent }
            } else {
                Pending::Await { read, lock, sent }
            };
        }
        if self.mode == Mode::Diff && started {
            return Pending::Last { read, sent };
        }
        let _ = lf.set_modified(SystemTime::now());
        self.start_reader(lf, &read, &cmd);
        Pending::Await { read, lock, sent }
    }

    /// The reader, detached: this binary again in its own process group, holding `lock` (as its
    /// stdin) until it exits. Its own group, because agentctl cuts its publish with timeout, which
    /// kills the whole group: a reader killed mid-read was started again by the next hook.
    fn start_reader(&self, lock: File, read: &Path, cmd: &[String]) {
        use std::os::unix::process::CommandExt;
        let Ok(exe) = fleet_base::checkout::own_exe() else {
            return;
        };
        let mut c = Command::new(exe);
        c.arg(LAND_READ)
            .arg(self.reader_timeout.to_string())
            .arg(read)
            .args(cmd)
            .stdin(Stdio::from(lock))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        let _ = fleet_base::spawn(&mut c);
    }

    /// The read the reader in flight lands, once it lets go of `lock` (bounded by its own timeout
    /// and KILL grace), or the last read when it was cut off and landed nothing.
    fn await_read(&self, read: &Path, lock: &Path, sent: &Path) -> String {
        let wait = self.reader_timeout + READER_GRACE + 1;
        let held = OpenOptions::new()
            .append(true)
            .create(true)
            .open(lock)
            .ok()
            .and_then(|f| {
                agent_core::files::flock_within(f, agent_core::files::Mode::Exclusive, wait)
                    .ok()
                    .flatten()
            });
        match (held, fleet_base::mtime(read), fleet_base::mtime(lock)) {
            (Some(_), Some(r), Some(l)) if r > l => cat(read),
            _ => last_read(read, sent),
        }
    }

    fn resolve(&self, p: Pending) -> String {
        match p {
            Pending::Ready(s) => s,
            Pending::Last { read, sent } => last_read(&read, &sent),
            Pending::Await { read, lock, sent } => self.await_read(&read, &lock, &sent),
            Pending::Dry(h) => h.join().unwrap_or_default(),
        }
    }

    /// The whole snapshot. The slow readers start first and run while the runner and watch loops
    /// do, so a run costs the slowest, not the sum (ar-1753).
    /// Starts every slow reader this host runs, so they overlap the runner and watch reads.
    fn start_readers(&self) -> Readers {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let dispatch = self
            .dispatch_here()
            .then(|| self.slow_reader("dispatch", READER_TTL, v(&["fleet-dispatch", "stats"])));
        let overview = fleet_base::which("hub").map(|_| {
            self.slow_reader(
                "overview",
                READER_TTL,
                v(&["env", "PROM_TIMEOUT=3", "hub", "phone", "--json"]),
            )
        });
        let bar_here = self.bar_here();
        let (bar, projects) = if bar_here {
            let bar = self.slow_reader("bar", READER_TTL, v(&["hub", "bar", "--json"]));
            // Only a --full or --dry-run reads `hub projects --json`, about 9 CPU-s; a diff run is a
            // hook and repeats the last send while it is younger than EXPIRE_AFTER (2026-12-06).
            let projects = if self.mode != Mode::Diff {
                self.slow_reader("projects", 0, v(&["hub", "projects", "--json"]))
            } else {
                let sent = self.tfile(&self.summary("projects"));
                Pending::Ready(if young(&sent, EXPIRE_AFTER) {
                    cat(&sent)
                } else {
                    String::new()
                })
            };
            (Some(bar), Some(projects))
        } else {
            (None, None)
        };
        let cards = (bar_here && !self.web_auth.is_empty()).then(|| {
            let mut c = v(&["curl", "-sSf"]);
            c.extend(self.web_auth.iter().cloned());
            c.push(format!("{}/widget.json?figures=true", self.web));
            self.slow_reader("cards", READER_TTL, c)
        });
        Readers {
            dispatch,
            overview,
            bar,
            projects,
            cards,
        }
    }

    fn snapshot(&self, watch_rc: i32) -> Vec<Line> {
        let mut r = self.start_readers();
        // Runners: the roster is the conf dir, so a retired runner drops out of HA with its conf.
        let mut out = Vec::new();
        for conf in sorted_files(&self.conf_dir, |n| n.ends_with(".conf")) {
            out.extend(self.runner_lines(&conf));
        }
        out.extend(self.watch_lines(watch_rc));

        let measure = || Value::obj(vec![("state_class", Value::Str("measurement".into()))]);
        // Dispatch: as fleet-dispatch itself counts it; a queue it cannot read publishes nothing, so
        // the sensor goes unavailable at expire_after.
        if let Some(p) = r.dispatch.take() {
            if let Some(d) = json::parse(&self.resolve(p)).filter(|d| is_num(d.at("runnable"))) {
                out.extend(self.emit(
                    "summary",
                    "dispatch",
                    "mdi:tray-full",
                    d.to_json(),
                    measure(),
                ));
            }
        }
        // Shepherd: as `fleet-shepherd stats` reads its ledgers; the state is the open due lines.
        if let Some(d) = tool_stats("fleet-shepherd", "due") {
            out.extend(self.emit("summary", "shepherd", "mdi:sheep", d.to_json(), measure()));
        }
        // Pager: what agent-notify raised in 24h; the state is undelivered_24h, pages that reached
        // nobody. Output with no count publishes nothing rather than a zero.
        if let Some(d) = tool_stats("agent-notify", "undelivered_24h") {
            let mut p = Value::obj(vec![("state", d.at("undelivered_24h").clone())]);
            for (k, v) in d.entries() {
                p.put(k, v.clone());
            }
            out.extend(self.emit("summary", "pager", "mdi:bell-alert", p.to_json(), measure()));
        }
        out.extend(self.hub_lines(r));
        out
    }

    /// The hub's documents and agent-web's cards, from their slow readers.
    fn hub_lines(&self, r: Readers) -> Vec<Line> {
        let mut out = Vec::new();
        let no_attrs = || Value::Obj(Vec::new());
        // Overview: `hub phone --json`'s rows ride as attributes, since HA rejects a state over 255
        // chars; the state is the worst row.
        if let Some(p) = r.overview {
            if let Some(d) = json::parse(&self.resolve(p)).filter(|d| is_arr(d.at("rows"))) {
                out.extend(self.emit(
                    "summary",
                    "overview",
                    "mdi:view-dashboard",
                    d.to_json(),
                    no_attrs(),
                ));
            }
        }
        if let Some(p) = r.bar {
            out.extend(self.bar_line(self.resolve(p)));
        }
        if let Some(p) = r.projects {
            out.extend(self.projects_line(self.resolve(p)));
        }
        // Cards: agent-web's widget document plus `figures`; a stopped agent-web sends none, so the
        // last send stands until EXPIRE_AFTER and then the topic drops.
        if let Some(p) = r.cards {
            let text = self.resolve(p);
            if text.is_empty() {
                eprintln!("agent-mqtt-publish: agent-web cards gave nothing");
            }
            if let Some(d) = json::parse(&text).filter(|d| is_arr(d.at("sections"))) {
                out.extend(self.emit("summary", "cards", "mdi:view-grid", d.to_json(), no_attrs()));
            }
        }
        out
    }

    /// The summary/projects line: retained with no HA discovery, like summary/bar. hub stamps no
    /// time, so the line adds `as_of` when it read the document; a repeat of the last send keeps
    /// that send's. A hub that fails or prints no cards sends nothing.
    fn projects_line(&self, text: String) -> Option<Line> {
        let mut d = json::parse(&text).filter(|d| is_arr(d.at("cards")))?;
        if !d.at("as_of").truthy() {
            d.put("as_of", Value::Num(clock::now() as f64));
        }
        Some((self.summary("projects"), d.to_json()))
    }

    /// The summary/bar line, what the chip hovers lay out; a hub that fails or prints no sessions
    /// list sends nothing, so the chips see no topic rather than an old one.
    fn bar_line(&self, text: String) -> Option<Line> {
        json::parse(&text)
            .filter(|d| is_arr(d.at("sessions")))
            .map(|d| (self.summary("bar"), d.to_json()))
    }

    /// Whether dispatch wrote a row record newer than the published board count, so the minute
    /// --bar tick reads `hub projects` again. Compares the record's time with the count's, not the
    /// send time: dispatch may write while hub reads.
    fn projects_changed(&self) -> bool {
        let record = agent_core::paths::home_state_dir("FLEET_DISPATCH_STATE", "agentctl/dispatch")
            .join("row-state.json");
        let Some(written) = fleet_base::mtime(&record) else {
            return false;
        };
        let as_of = json::parse(&cat(self.tfile(&self.summary("projects"))))
            .and_then(|d| d.dig(&["board", "sorted", "as_of"]).as_f64())
            .unwrap_or(0.0)
            .floor() as i64;
        written
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
            > as_of
    }

    /// The run's lines: under --bar the lease holder's summary/bar, read fresh, plus summary/projects
    /// when dispatch wrote a newer row record; one runner's under --runner, else the whole snapshot;
    /// the feed line with either of those, since a lease skip is when a former holder's retained
    /// lease_holder:true must turn false.
    fn snapshot_lines(&self, watch_rc: i32) -> Vec<Line> {
        if self.mode == Mode::Bar {
            if !self.bar_here() {
                return Vec::new();
            }
            let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let bar = self.slow_reader("bar", 0, v(&["hub", "bar", "--json"]));
            let projects = self
                .projects_changed()
                .then(|| self.slow_reader("projects", 0, v(&["hub", "projects", "--json"])));
            let mut out: Vec<Line> = self.bar_line(self.resolve(bar)).into_iter().collect();
            if let Some(p) = projects {
                out.extend(self.projects_line(self.resolve(p)));
            }
            return out;
        }
        let mut out = if self.runner.is_empty() {
            self.snapshot(watch_rc)
        } else {
            let conf = self.conf_dir.join(format!("{}.conf", self.runner));
            if conf.is_file() {
                self.runner_lines(&conf)
            } else {
                Vec::new()
            }
        };
        out.push(self.feed_line());
        out
    }

    /// The backoff before try `i` of a broker call: none before the first, then BACKOFF whole
    /// seconds, doubling. The broker has no event to await, so this is a retry, not a wait.
    fn backoff(&self, i: u32) {
        if i > 0 {
            std::thread::sleep(Duration::from_secs(self.backoff << (i - 1)));
        }
    }

    /// The address every publish of this run connects to, looked up once, each try capped at the
    /// publish timeout and retried like one (ar-2310). A name with more than one address stays the
    /// name, so libmosquitto keeps trying each; with no getent (macOS) it stays the name too.
    fn broker_addr(&self) -> Option<String> {
        if fleet_base::which("getent").is_none() {
            return Some(self.host.clone());
        }
        for i in 0..=self.retries {
            self.backoff(i);
            let (good, out) = read_cmd(
                Command::new("timeout")
                    .arg(&self.pub_timeout)
                    .args(["getent", "ahosts", &self.host]),
            );
            if !good {
                continue;
            }
            let mut addrs: Vec<&str> = out
                .lines()
                .filter_map(|l| {
                    let mut f = l.split_whitespace();
                    let a = f.next()?;
                    (f.next() == Some("STREAM")).then_some(a)
                })
                .collect();
            addrs.sort_unstable();
            addrs.dedup();
            match addrs.as_slice() {
                [] => continue,
                [one] => return Some(one.to_string()),
                _ => return Some(self.host.clone()),
            }
        }
        None
    }

    /// One retained publish, retried RETRIES more times: a retained publish is idempotent, so a
    /// repeat cannot act twice, and a refused connection and a timeout look alike. The payload goes
    /// on stdin (`-s`), never as `-m <payload>`: Linux refuses one argument of 128 KiB or more, and
    /// `hub projects --json` passed 150 KB, so the exec failed before it connected (ar-13053).
    /// The last try's stderr reaches the journal, so a failed run names its cause.
    fn publish(&self, addr: &str, topic: &str, payload: &str) -> bool {
        (0..=self.retries).any(|i| {
            self.backoff(i);
            let last = i == self.retries && !self.quiet;
            let mut c = Command::new("timeout");
            c.args([
                &self.pub_timeout,
                "mosquitto_pub",
                "-h",
                addr,
                "-p",
                &self.port,
            ])
            .args(["-q", "1", "-r", "-t", topic])
            // An empty payload deletes a retained topic: -n is mosquitto_pub's null message.
            .arg(if payload.is_empty() { "-n" } else { "-s" })
            .stdin(Stdio::piped())
            .stderr(if last {
                Stdio::inherit()
            } else {
                Stdio::null()
            });
            let mut child = match fleet_base::spawn(&mut c) {
                Ok(child) => child,
                Err(e) => {
                    if last {
                        self.say(&format!("cannot run mosquitto_pub: {e}"));
                    }
                    return false;
                }
            };
            if let Some(mut stdin) = child.stdin.take() {
                // A publish that fails exits without reading; its exit status is the verdict.
                let _ = stdin.write_all(payload.as_bytes());
            }
            child.wait().is_ok_and(|s| s.success())
        })
    }

    /// Publish `lines`, in a diff run only the changed ones, caching each send. Marks each topic in
    /// `want` and counts into `sent`; Err at the first failed publish, since a dead broker would
    /// otherwise cost that whole window per topic.
    fn send_lines(
        &self,
        addr: &str,
        lines: Vec<Line>,
        want: &mut HashSet<String>,
        sent: &mut usize,
    ) -> Result<(), ()> {
        let mut reloaded = false;
        for (topic, payload) in lines {
            if topic.is_empty() {
                continue;
            }
            want.insert(topic.clone());
            let f = self.tfile(&topic);
            // A config (re)send makes HA reload the entity, and with expire_after set it ignores the
            // retained state, so the state is always resent after a config.
            if self.mode == Mode::Diff && !reloaded && f.is_file() && cat(&f) == payload {
                continue;
            }
            reloaded = topic.ends_with("/config");
            if !self.publish(addr, &topic, &payload) {
                self.say(&format!("publish failed ({}:{})", self.host, self.port));
                return Err(());
            }
            agent_core::files::report_write(&f, fs::write(&f, &payload));
            *sent += 1;
        }
        Ok(())
    }

    /// The watch states' sender: this machine holds Sentinel's lease, so its watch-companion state is
    /// live. Only 1 (another machine holds it) retracts the states sent here; any other rc keeps them
    /// as sent and sends no new ones (razer-laptop, 64 live reds, 2026-12-02).
    fn sentinel_rc(&self) -> i32 {
        if !self.runner.is_empty() || self.mode == Mode::Bar {
            return 0;
        }
        let mut c = Command::new("fleet-lease");
        c.args(["held", "--lane", "sentinel"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        fleet_base::status(&mut c).map_or(127, fleet_base::rc_of)
    }

    fn main(&self) -> i32 {
        let watch_rc = self.sentinel_rc();
        if self.mode == Mode::Dry {
            for (t, p) in self.snapshot_lines(watch_rc) {
                println!("{t}\t{p}");
            }
            return 0;
        }
        if fleet_base::which("mosquitto_pub").is_none() {
            self.say("mosquitto_pub not installed");
            return 1;
        }
        for d in ["sent", "read", "pending"] {
            let _ = fs::create_dir_all(self.cache.join(d));
        }
        // One run at a time, so two hooks firing together cannot interleave cache writes. A waiter
        // behind a slow --full run gives up and exits 0: the 5-minute --full run republishes
        // everything. A --runner run waits out another --runner run but not a whole snapshot, and
        // leaves its name in pending/ instead; the holder sends that runner before it lets go.
        let wait = if self.runner.is_empty() {
            LOCK_WAIT
        } else {
            RUNNER_LOCK_WAIT
        };
        let lock = File::create(self.cache.join("lock")).ok().and_then(|f| {
            agent_core::files::flock_within(f, agent_core::files::Mode::Exclusive, wait)
                .ok()
                .flatten()
        });
        let Some(_lock) = lock else {
            if !self.runner.is_empty() {
                let pending = self.cache.join("pending").join(&self.runner);
                agent_core::files::report_write(&pending, File::create(&pending).map(drop));
            }
            self.say("lock busy");
            return 0;
        };
        let Some(addr) = self.broker_addr() else {
            self.say(&format!("cannot resolve broker {}", self.host));
            return 1;
        };
        let mut want = HashSet::new();
        let mut sent = 0;
        let lines = self.snapshot_lines(watch_rc);
        let sends = self.send_lines(&addr, lines, &mut want, &mut sent);
        if sends
            .and_then(|_| self.delete_gone(&addr, &want, watch_rc, &mut sent))
            .and_then(|_| self.send_pending(&addr, &mut want, &mut sent))
            .is_err()
        {
            return 1;
        }
        self.say(&format!("{}: {sent} message(s) sent", self.mode.word()));
        0
    }

    /// Deletions: an empty retained payload removes both the HA entity (config topic) and the
    /// broker's retained state. A --runner or --bar run saw one part, so no other topic is gone.
    fn delete_gone(
        &self,
        addr: &str,
        want: &HashSet<String>,
        watch_rc: i32,
        sent: &mut usize,
    ) -> Result<(), ()> {
        if !self.runner.is_empty() || self.mode == Mode::Bar {
            return Ok(());
        }
        let watch = format!("agents/{}/watch/", self.host_id);
        let watch_config = format!("homeassistant/sensor/agent_{}_watch_", self.host_id);
        for f in sorted_files(&self.cache.join("sent"), |_| true) {
            let name = f.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let topic = name.replace('%', "/");
            let a_watch = topic.starts_with(&watch)
                || (topic.starts_with(&watch_config) && topic.ends_with("/config"));
            if want.contains(&topic) || (watch_rc != 1 && a_watch) {
                continue;
            }
            if !self.publish(addr, &topic, "") {
                self.say(&format!("publish failed ({}:{})", self.host, self.port));
                return Err(());
            }
            let _ = fs::remove_file(&f);
            *sent += 1;
        }
        Ok(())
    }

    /// The runners a --runner run left in pending/: sent after this run's snapshot, which may have
    /// read their status before the write. A name left after this loop waits for the next run that
    /// holds the lock (agent-mqtt-bar.timer, every minute).
    fn send_pending(
        &self,
        addr: &str,
        want: &mut HashSet<String>,
        sent: &mut usize,
    ) -> Result<(), ()> {
        for f in sorted_files(&self.cache.join("pending"), |_| true) {
            let _ = fs::remove_file(&f);
            let name = f.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let conf = self.conf_dir.join(format!("{name}.conf"));
            if conf.is_file() {
                self.send_lines(addr, self.runner_lines(&conf), want, sent)?;
            }
        }
        Ok(())
    }
}

/// A slow reader's output, read once the runner and watch loops are done.
enum Pending {
    Ready(String),
    Last {
        read: PathBuf,
        sent: PathBuf,
    },
    Await {
        read: PathBuf,
        lock: PathBuf,
        sent: PathBuf,
    },
    Dry(std::thread::JoinHandle<String>),
}

/// The last read while younger than EXPIRE_AFTER, else the last send while it is. An empty read (a
/// failed reader) is skipped, so a cut-off pass still keeps the last good document.
fn last_read(read: &Path, sent: &Path) -> String {
    let nonempty = fs::metadata(read).is_ok_and(|m| m.len() > 0);
    if nonempty && young(read, EXPIRE_AFTER) {
        cat(read)
    } else if young(sent, EXPIRE_AFTER) {
        cat(sent)
    } else {
        String::new()
    }
}

/// `timeout -k GRACE <secs> <cmd...>`: the bound reaches the command's whole process group, so a
/// child it leaves holding the pipe is cut too.
fn timeout_cmd(secs: u64, cmd: &[String]) -> Command {
    let mut c = Command::new("timeout");
    c.args(["-k", &READER_GRACE.to_string(), &secs.to_string()])
        .args(cmd);
    c
}

/// The detached reader (`--land-read <secs> <read> <cmd...>`): lands the output in `<read>` on
/// success and an empty `<read>` on a failure (a missing or crashed command included); cut off at
/// `<secs>` (timeout's 124, or 137 once KILLed) it leaves `<read>` as it was. Its stdin is the
/// read's lock, held until it exits; the command runs with stdin closed, so a child it leaves
/// behind cannot hold the reader off.
fn land_read(args: &[String]) -> i32 {
    let [secs, read, cmd @ ..] = args else {
        return fleet_base::EX_USAGE;
    };
    let secs = secs.parse().unwrap_or(READER_TIMEOUT);
    let mut c = timeout_cmd(secs, cmd);
    c.stdin(Stdio::null()).stderr(Stdio::null());
    let (rc, out) = match fleet_base::output(&mut c) {
        Ok(o) => (
            fleet_base::rc_of(o.status),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (127, String::new()),
    };
    if rc == 124 || rc == 137 {
        return 0;
    }
    let out = if rc == 0 {
        out.trim_end_matches('\n')
    } else {
        ""
    };
    if agent_core::files::replace(Path::new(read), out).is_err() {
        return 1;
    }
    0
}

/// A command's output and whether it exited 0, its stderr passed through.
fn read_cmd_stderr(cmd: &mut Command) -> (bool, String) {
    let (rc, out) = fleet_base::code_and_out(cmd.stdin(Stdio::null()));
    (rc == 0, out.trim_end_matches('\n').to_string())
}

/// No SCHEDULE and no AUTOSTART=yes: nothing starts the runner on a clock (fleet-bench's ledger
/// test). Its last verdict is one old run's, so it is not a fault the Overview row can clear.
fn hand_fired(conf: &Path) -> bool {
    let text = fs::read_to_string(conf).unwrap_or_default();
    let clocked = fleet_base::ere::Ere::new(r#"^(SCHEDULE=["']?[^"' ]|AUTOSTART=["']?yes)"#);
    !text.lines().any(|l| clocked.is_match(l))
}

/// epoch -> ISO 8601 (`date -Iseconds`), null for anything that is not a positive integer.
fn iso(s: &str) -> Value {
    match s.parse::<i64>() {
        Ok(t) if positive(s) => Value::Str(clock::local_is(t)),
        _ => Value::Null,
    }
}

/// systemd's `@<epoch>` timestamp -> ISO 8601, or null ("n/a", empty: no next run).
fn iso_ts(s: &str) -> Value {
    match s.strip_prefix('@') {
        Some(t) => iso(t),
        None => Value::Null,
    }
}

/// epoch -> itself as a JSON number, or null for anything that is not a positive integer.
fn epoch_num(s: &str) -> Value {
    if positive(s) {
        json::number(s).unwrap_or(Value::Null)
    } else {
        Value::Null
    }
}

fn is_num(v: &Value) -> bool {
    v.as_f64().is_some()
}

fn is_arr(v: &Value) -> bool {
    matches!(v, Value::Arr(_))
}

/// The plain files of `dir` whose names `keep` takes, by name, as a sorted glob lists them (no dot files).
fn sorted_files(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    v.retain(|p| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        !n.starts_with('.') && keep(n) && p.is_file()
    });
    v.sort();
    v
}

/// The manifests a run publishes: `*.yaml`, then `*.yaml.paused`, each by name.
fn manifests(watches: &str) -> Vec<String> {
    let dir = Path::new(watches);
    let mut v = sorted_files(dir, |n| n.ends_with(".yaml"));
    v.extend(sorted_files(dir, |n| n.ends_with(".yaml.paused")));
    v.into_iter().map(|p| p.display().to_string()).collect()
}

/// The command line as (mode, quiet, runner), or the exit: 0 for --help (printed), 2 for a bad arg.
fn parse_args(args: &[String]) -> Result<(Mode, bool, String), i32> {
    let (mut mode, mut quiet, mut runner) = (Mode::Diff, false, String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--full" => mode = Mode::Full,
            "--bar" => mode = Mode::Bar,
            "--dry-run" => mode = Mode::Dry,
            "--quiet" => quiet = true,
            "--runner" => {
                runner = it.next().cloned().unwrap_or_default();
                if runner.is_empty() || runner.contains('/') {
                    eprintln!("agent-mqtt-publish: --runner needs a runner name");
                    return Err(2);
                }
            }
            "-h" | "--help" => {
                println!("{HELP}");
                return Err(0);
            }
            a => {
                eprintln!("agent-mqtt-publish: unknown arg {a}");
                return Err(2);
            }
        }
    }
    // --full refreshes and prunes every topic, which a --runner run does not read.
    for (m, word) in [(Mode::Full, "--full"), (Mode::Bar, "--bar")] {
        if !runner.is_empty() && mode == m {
            eprintln!("agent-mqtt-publish: --runner and {word} do not combine");
            return Err(2);
        }
    }
    Ok((mode, quiet, runner))
}

/// Tilecast push: a poke to agent-web, which pushes "fetch now" to the phone widget when what it
/// draws changed. In the background with a short timeout, so a stopped agent-web never slows a hook.
fn poke_web(ctx: &Ctx) {
    let mut c = Command::new("curl");
    c.args(["-sS", "-o", "/dev/null", "-m", "2", "-X", "POST"])
        .args(&ctx.web_auth)
        .arg(format!("{}/widget/push-send", ctx.web))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::spawn(&mut c);
}

pub fn run(args: &[String]) -> i32 {
    if args.first().map(String::as_str) == Some(LAND_READ) {
        return land_read(&args[1..]);
    }
    let (mode, quiet, runner) = match parse_args(args) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    let ctx = match Ctx::new(mode, quiet, runner) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("agent-mqtt-publish: {e}");
            return 2;
        }
    };
    // The poke goes before the broker check, since it needs no broker. No key, no poke.
    if mode != Mode::Dry && !ctx.web_auth.is_empty() {
        poke_web(&ctx);
    }
    if mode != Mode::Dry && ctx.host.is_empty() {
        return 0;
    }
    ctx.main()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_reads_the_file_first_and_empty_is_unset() {
        let file = vec![
            ("MQTT_T_ONLY_FILE".to_string(), "/from/file".to_string()),
            ("MQTT_T_EMPTY".to_string(), String::new()),
        ];
        assert_eq!(
            setting(&file, "MQTT_T_ONLY_FILE").as_deref(),
            Some("/from/file")
        );
        assert_eq!(setting(&file, "MQTT_T_EMPTY"), None);
        assert_eq!(setting(&file, "MQTT_T_NOWHERE"), None);
    }

    #[test]
    fn slug_lowercases_and_replaces_the_rest() {
        assert_eq!(slug("Skill-Drift.x"), "skill_drift_x");
        assert_eq!(slug("a_b9"), "a_b9");
    }

    #[test]
    fn positive_is_a_number_with_no_leading_zero() {
        assert!(positive("17"));
        assert!(!positive("0"));
        assert!(!positive("017"));
        assert!(!positive(""));
        assert!(!positive("1a"));
    }

    #[test]
    fn epoch_num_and_iso_take_positive_integers_only() {
        assert_eq!(epoch_num("1700000000").to_json(), "1700000000");
        assert_eq!(epoch_num("x").to_json(), "null");
        assert_eq!(iso("0").to_json(), "null");
    }

    /// A Ctx whose watch state lives in `wstate`, the rest unused by watch_payload.
    fn ctx_at(wstate: &Path) -> Ctx {
        let e = String::new;
        Ctx {
            mode: Mode::Dry,
            quiet: true,
            runner: e(),
            conf_dir: wstate.into(),
            state_dir: wstate.into(),
            watches: e(),
            wstate: wstate.display().to_string(),
            cache: wstate.into(),
            manifest_reader: wstate.into(),
            reader_timeout: 1,
            host: e(),
            port: e(),
            pub_timeout: e(),
            retries: 0,
            backoff: 0,
            host_name: e(),
            host_id: e(),
            web: e(),
            web_auth: Vec::new(),
            held: OnceCell::new(),
        }
    }

    /// The bats cases ar-8863 had, which faked a failing store call in the bash lib: a tripped watch whose quarantine
    /// store cannot be read publishes quarantined null, never false; a paused one with a leftover TRIP reads false.
    #[test]
    fn an_unreadable_quarantine_store_is_null_for_a_trip_and_false_when_paused() {
        let d = std::env::temp_dir().join(format!("mqtt-quarantine-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("w.state"), "TRIP\n").unwrap();
        let c = ctx_at(&d);
        let f = d.join("w.yaml").display().to_string();
        let trip = c.watch_payload(&f, "w", false, None, 0).to_json();
        assert!(trip.contains("\"quarantined\":null"), "{trip}");
        let paused = c.watch_payload(&f, "w", true, None, 0).to_json();
        assert!(paused.contains("\"quarantined\":false"), "{paused}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
