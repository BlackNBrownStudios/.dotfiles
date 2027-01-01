//! The fleet roster: home-config's `ansible/inventory.yml` read as the fleet's hosts, its fetch, and
//! the worker panel file, the reads `.local/lib/fleet-hosts.sh` sends to `agent-core hosts`. The
//! panel walk stays in that lib: it runs ssh and tmux; the ssh path is `host_ssh.rs`.
//!
//! The defaults (FLEET_HOSTS_GROUP, FLEET_CI_HOSTS_GROUP, FLEET_FETCH_SECS and _FH_PANEL_SECS) are [`DEFAULTS`];
//! [`Cfg::from_env`] reads each from the environment and falls back to it, so a Rust caller
//! (fleet-bench's worktrees op) reads the roster with no bash. The lib keeps its own copies of the
//! two other bash tools read (FLEET_HOSTS_GROUP, FLEET_FETCH_SECS); `agent-core hosts default NAME`
//! is what tests/unit/fleet_hosts.bats holds them to.

use agent_core::files::{flock_within, Mode};
use agent_core::files::{touch, with_suffix};
use agent_core::forge::remote::{forge_remote, git, state_dir, Hosts};
use fleet_base::json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;
use yaml_rust2::{Yaml, YamlLoader};

extern "C" {
    fn gethostname(name: *mut std::ffi::c_char, len: usize) -> i32;
}

/// The kernel's name for this machine, as `uname -n` prints it. gethostname(2), not /proc, so the mac-mini
/// (no /proc) names itself too.
pub fn host_name() -> String {
    // mechanism: past the longest name the kernels give (64, 255 on macOS)
    let mut buf = [0u8; 256];
    // SAFETY: gethostname writes at most `buf.len()` bytes into the buffer we own.
    if unsafe { gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return String::new();
    }
    let end = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// [`host_name`] up to its first dot, as `hostname -s` prints it.
pub fn short_name() -> String {
    let name = host_name();
    name.split('.').next().unwrap_or_default().to_string()
}

/// This machine's fleet name: FLEET_HOST, else its short name (fleet-hosts.sh).
pub fn this_host() -> String {
    std::env::var("FLEET_HOST")
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(short_name)
}

/// The `host:` a start on this machine records: its fleet name ([`this_host`]) when the roster lists it,
/// whoever holds the lease, else nothing. A start with no host: reads as whichever machine reads it: the
/// holder's reap judged a live worker session gone (ar-5957), and a return from another machine killed
/// that machine's session of the same name (ar-13004). A host the reap cannot reach (not on the roster)
/// stays off the item, since reap reads an unlisted host as a gone session.
pub fn start_host() -> String {
    let me = this_host();
    let listed = roster()
        .iter()
        .any(|h| h.get("name").and_then(Value::as_str) == Some(me.as_str()));
    if listed {
        me
    } else {
        String::new()
    }
}

/// Another machine holds the fleet lease: `fleet-lease held` says 1 only then, 2 with no holder known.
pub fn lease_elsewhere() -> bool {
    const HELD_ELSEWHERE: i32 = 1; // mechanism: fleet-lease held's exit code
    let held = fleet_base::status(
        Command::new(lease_tool())
            .arg("held")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    held.is_ok_and(|s| s.code() == Some(HELD_ELSEWHERE))
}

/// The machine that holds `lease` (fleet or tools): empty
/// for this one, the other machine's name, none when no holder is known (a holder named for this machine
/// is its own lapsed record). Both reads are local, no network.
pub fn lease_holder(lease: &str) -> Option<String> {
    let ask = |verb: &str| {
        fleet_base::output(
            Command::new(lease_tool())
                .args([verb, "--lease", lease])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()
    };
    if ask("held").is_some_and(|o| o.status.success()) {
        return Some(String::new());
    }
    let o = ask("holder").filter(|o| o.status.success())?;
    let host = String::from_utf8_lossy(&o.stdout).trim_end().to_string();
    (!host.is_empty() && host != this_host()).then_some(host)
}

/// This machine holds the fleet lease, as it last read it (no network): `fleet-lease held` exits 0.
pub fn lease_held() -> bool {
    let mut held = Command::new(lease_tool());
    held.arg("held").stdin(Stdio::null()).stderr(Stdio::null());
    fleet_base::output(&mut held).is_ok_and(|o| o.status.success())
}

/// The fleet lease tool: FLEET_LEASE, else `fleet-lease`.
pub fn lease_tool() -> String {
    std::env::var("FLEET_LEASE")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "fleet-lease".into())
}

/// The roster's times: a fetch's deadline, how stale the roster may get, and how soon a failed fetch
/// is tried again.
#[derive(Clone, Copy)]
pub struct Timing {
    pub fetch_secs: u64,
    pub max_secs: u64,
    pub retry_secs: u64,
}

/// Each roster setting's environment name and default.
pub const DEFAULTS: [(&str, &str); 4] = [
    ("FLEET_HOSTS_GROUP", "fleet_workers"),
    // home-config's group of hosts that run CI
    ("FLEET_CI_HOSTS_GROUP", "ci_hosts"),
    // seconds a fetch may take before the roster stays as last fetched
    ("FLEET_FETCH_SECS", "20"),
    // seconds a worker's panel read may run, which a `ran past` note names (fleet-hosts.sh's own line)
    ("_FH_PANEL_SECS", "45"),
];

/// A roster last fetched longer ago is fetched before it is read: fleet-dispatch's pass cadence.
/// The prefix of what the roster reads say (`fleet_base::said`).
const TOOL: &str = "fleet-hosts";
const ROSTER_FRESH_SECS: u64 = 900; // mechanism: a roster younger than one pass cadence is read as it is
/// Seconds after a failed fetch before a read tries again.
const ROSTER_RETRY_SECS: u64 = 60; // mechanism: one retry a minute

/// The default of the setting named `name`.
pub fn default_of(name: &str) -> Option<&'static str> {
    fleet_base::table_default(&DEFAULTS, name)
}

/// The seconds a worker's panel read may run: `_FH_PANEL_SECS` from the environment when set, else its
/// default, so fleet-sessions' walk and a dispatch start bound it alike with no bash export.
pub fn panel_secs() -> String {
    fleet_base::env_set("_FH_PANEL_SECS")
        .unwrap_or_else(|| default_of("_FH_PANEL_SECS").unwrap_or_default().to_string())
}

/// What the roster verbs read from the environment.
pub struct Cfg {
    /// FLEET_INVENTORY: a roster file read as is, with no fetch (tests, a host with no home-config).
    pub inventory: Option<PathBuf>,
    pub group: String,
    pub ci_group: String,
    /// Err names the time variable that is not a whole number of seconds.
    pub timing: Result<Timing, String>,
}

/// The variable's value, else its default.
fn env_or(k: &str) -> String {
    match std::env::var(k) {
        Ok(v) if !v.is_empty() => v,
        _ => default_of(k).unwrap_or_default().to_string(),
    }
}

fn env_secs(k: &str) -> Result<u64, String> {
    let v = env_or(k);
    v.parse()
        .map_err(|_| format!("{k} is {v}, not a whole number of seconds"))
}

impl Cfg {
    pub fn from_env() -> Cfg {
        Cfg {
            inventory: std::env::var_os("FLEET_INVENTORY")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            group: env_or("FLEET_HOSTS_GROUP"),
            ci_group: env_or("FLEET_CI_HOSTS_GROUP"),
            timing: (|| {
                Ok(Timing {
                    fetch_secs: env_secs("FLEET_FETCH_SECS")?,
                    max_secs: ROSTER_FRESH_SECS,
                    retry_secs: ROSTER_RETRY_SECS,
                })
            })(),
        }
    }
}

/// The home-config checkout project-map names, the roster's home. None when no map names one; a
/// malformed map says so on stderr (project-map's own warning).
pub fn inventory_repo() -> Option<String> {
    let reg = project_map::Registry::from_path(&crate::map_path())?;
    reg.repo_path("home-config")
        .filter(|p| !p.is_empty())
        .map(str::to_string)
}

/// The ref the roster is read at: the default branch on the remote `hc` lands on (its Forgejo
/// remote for a Forgejo-canonical checkout, whose origin is a mirror that trails a merge), as
/// `remote/branch`.
pub fn roster_ref(hc: &str) -> Option<String> {
    let remote = match forge_remote(hc, &Hosts::from_env(), &state_dir()) {
        Ok((remote, _)) => remote,
        Err(_) => "origin".to_string(),
    };
    agent_core::merge_proof::merge_proof_ref(hc, &remote, "")
}

/// Where the roster is read from: FLEET_INVENTORY, else `<home-config> <ref>:ansible/inventory.yml`.
pub fn inventory(cfg: &Cfg) -> Option<String> {
    if let Some(p) = &cfg.inventory {
        return Some(p.to_string_lossy().into_owned());
    }
    let hc = inventory_repo()?;
    let rf = roster_ref(&hc)?;
    Some(format!("{hc} {rf}:ansible/inventory.yml"))
}

/// The stamp a good fetch touches, in `hc`'s git dir (`<stamp>.failed` for a failed one, `<stamp>.lock`
/// for the one fetch at a time).
pub fn stamp(hc: &str) -> Option<PathBuf> {
    git(
        hc,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "fleet-roster-fetched",
        ],
    )
    .filter(|s| !s.is_empty())
    .map(PathBuf::from)
}

/// `p` was touched `secs` or more ago at `now`, or never.
fn older(p: &Path, secs: u64, now: i64) -> bool {
    let last = std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    now - last >= secs as i64
}

/// A fetch is due: the last good one is `max_secs` old, and the last failed one `retry_secs`.
fn due(stamp: &Path, t: &Timing) -> bool {
    let now = fleet_base::clock::now() as i64;
    older(stamp, t.max_secs, now) && older(&with_suffix(stamp, ".failed"), t.retry_secs, now)
}

/// Fetch the roster ref into `hc`: true when it fetched (the stamp touched, the failed stamp gone),
/// else false with the line saying the roster is as last fetched (the failed stamp touched).
pub fn fetch_into(hc: &str, rf: &str, secs: u64) -> bool {
    let st = stamp(hc);
    let (remote, branch) = rf.split_once('/').unwrap_or((rf, rf));
    let ok = fleet_base::status(
        Command::new("timeout")
            .arg(secs.to_string())
            .args([
                "git",
                "-C",
                hc,
                "-c",
                "gc.auto=0",
                "fetch",
                "--quiet",
                remote,
                branch,
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success());
    if ok {
        if let Some(st) = &st {
            touch(st);
            let _ = std::fs::remove_file(with_suffix(st, ".failed"));
        }
        return true;
    }
    fleet_base::said::say(
        TOOL,
        &format!("fetching {rf} in {hc} failed, so the roster is as last fetched"),
    );
    if let Some(st) = &st {
        touch(&with_suffix(st, ".failed"));
    }
    false
}

/// The `fetch` verb: fetch the roster now. True with nothing to fetch (FLEET_INVENTORY, no home-config).
pub fn fetch(cfg: &Cfg, secs: u64) -> bool {
    if cfg.inventory.is_some() {
        return true;
    }
    match inventory_repo().and_then(|hc| roster_ref(&hc).map(|rf| (hc, rf))) {
        Some((hc, rf)) => fetch_into(&hc, &rf, secs),
        None => true,
    }
}

/// Fetch the roster ref into `hc` when it is due, one reader at a time: a reader that comes while
/// another fetches waits for it on the lock, then reads what it fetched. Never fails; a roster that
/// cannot fetch is read as last fetched.
pub fn fresh(hc: &str, rf: &str, t: &Timing) {
    let Some(st) = stamp(hc) else { return };
    if !due(&st, t) {
        return;
    }
    fresh_at(
        &st,
        t.fetch_secs + 5,
        || due(&st, t),
        || {
            fetch_into(hc, rf, t.fetch_secs);
        },
    );
}

/// Under `<stamp>.lock` (waited on `wait` secs at most), `fetch` when `due` still holds: the fetch
/// another reader finished while this one waited is not run again.
fn fresh_at(stamp: &Path, wait: u64, due: impl Fn() -> bool, fetch: impl FnOnce()) {
    let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(with_suffix(stamp, ".lock"))
    else {
        return;
    };
    let Ok(Some(_held)) = flock_within(f, Mode::Exclusive, wait) else {
        return;
    };
    if due() {
        fetch();
    }
}

/// The roster's text: the FLEET_INVENTORY file (None, silent, when it does not read), else home-config's
/// inventory at the roster ref, fetched first when due. None with the reason on stderr when it cannot
/// be read.
pub fn text(cfg: &Cfg) -> Option<String> {
    if let Some(p) = &cfg.inventory {
        return std::fs::read_to_string(p).ok();
    }
    let hc = inventory_repo()?;
    let Some(rf) = roster_ref(&hc) else {
        fleet_base::said::say(
            TOOL,
            &format!("{hc} has no default branch on a remote, so the fleet roster reads as empty"),
        );
        return None;
    };
    match &cfg.timing {
        Ok(t) => fresh(&hc, &rf, t),
        Err(e) => {
            fleet_base::said::say(TOOL, e);
            return None;
        }
    }
    let out = fleet_base::output(
        agent_core::forge::remote::git_cmd(&hc, &["show", &format!("{rf}:ansible/inventory.yml")])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()
    .filter(|o| o.status.success());
    match out {
        Some(o) => Some(String::from_utf8_lossy(&o.stdout).into_owned()),
        None => {
            fleet_base::said::say(
                TOOL,
                &format!(
                    "{rf} in {hc} has no ansible/inventory.yml, so the fleet roster reads as empty"
                ),
            );
            None
        }
    }
}

type Vars = HashMap<String, Yaml>;

/// Python's `str()` of a YAML scalar, the form the roster's fields took when a Python script read it.
pub fn py_str(y: &Yaml) -> String {
    match y {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => if *b { "True" } else { "False" }.to_string(),
        Yaml::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Yaml::Hash(h) => {
            let kv: Vec<String> = h
                .iter()
                .map(|(k, v)| format!("{}: {}", py_repr(k), py_repr(v)))
                .collect();
            format!("{{{}}}", kv.join(", "))
        }
        Yaml::Null | Yaml::Alias(_) | Yaml::BadValue => "None".to_string(),
    }
}

fn py_repr(y: &Yaml) -> String {
    match y {
        Yaml::String(s) => format!("'{s}'"),
        _ => py_str(y),
    }
}

/// The tree as PyYAML (YAML 1.1) read it, which yaml_rust2 (YAML 1.2) does not: its bool words
/// (yes, no, on, off in three cases) as bools and its `<<` merge keys applied, the explicit keys winning
/// and an earlier merge source over a later one. A quoted "no" turns too, since the loader keeps no
/// quote style; the inventory quotes none.
fn yaml11(y: Yaml) -> Yaml {
    match y {
        Yaml::String(s) => match s.as_str() {
            "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => {
                Yaml::Boolean(true)
            }
            "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => {
                Yaml::Boolean(false)
            }
            _ => Yaml::String(s),
        },
        Yaml::Array(a) => Yaml::Array(a.into_iter().map(yaml11).collect()),
        Yaml::Hash(h) => {
            let mut out = yaml_rust2::yaml::Hash::new();
            let mut own = Vec::new();
            let set = |out: &mut yaml_rust2::yaml::Hash, k: Yaml, v: Yaml| match out.get_mut(&k) {
                Some(slot) => *slot = v,
                None => {
                    out.insert(k, v);
                }
            };
            for (k, v) in h {
                let v = yaml11(v);
                if k.as_str() != Some("<<") {
                    own.push((yaml11(k), v));
                    continue;
                }
                let srcs = match v {
                    Yaml::Array(a) => a.into_iter().rev().collect(),
                    v => vec![v],
                };
                for src in srcs {
                    if let Yaml::Hash(m) = src {
                        m.into_iter().for_each(|(k, v)| set(&mut out, k, v));
                    }
                }
            }
            own.into_iter().for_each(|(k, v)| set(&mut out, k, v));
            Yaml::Hash(out)
        }
        y => y,
    }
}

/// Python truthiness: null, false, zero and empty are false.
fn truthy(y: &Yaml) -> bool {
    match y {
        Yaml::Null | Yaml::BadValue | Yaml::Alias(_) => false,
        Yaml::Boolean(b) => *b,
        Yaml::Integer(i) => *i != 0,
        Yaml::Real(s) => s.parse::<f64>().is_ok_and(|f| f != 0.0),
        Yaml::String(s) => !s.is_empty(),
        Yaml::Array(a) => !a.is_empty(),
        Yaml::Hash(h) => !h.is_empty(),
    }
}

/// A mapping's entries keyed by their `str()`; anything else (a null, a list) is no entries.
fn vars(y: Option<&Yaml>) -> Vars {
    match y {
        Some(Yaml::Hash(h)) => h.iter().map(|(k, v)| (py_str(k), v.clone())).collect(),
        _ => Vars::new(),
    }
}

fn key<'a>(y: &'a Yaml, k: &str) -> Option<&'a Yaml> {
    match y {
        Yaml::Hash(h) => h.iter().find(|(kk, _)| py_str(kk) == k).map(|(_, v)| v),
        _ => None,
    }
}

/// The hosts a walk of the inventory finds: each group's members in file order, and each host's group
/// vars (merged root to leaf, the last group listing it winning) and its own host vars.
#[derive(Default)]
struct Walk {
    members: Vec<(String, Vec<String>)>,
    gvars: HashMap<String, Vars>,
    hvars: HashMap<String, Vars>,
}

impl Walk {
    fn node(&mut self, name: &str, node: &Yaml, chain: &[(String, Vars)]) {
        let mut path = chain.to_vec();
        path.push((name.to_string(), vars(key(node, "vars"))));
        if let Some(Yaml::Hash(hosts)) = key(node, "hosts") {
            for (h, hv) in hosts {
                let h = py_str(h);
                let gm = self.gvars.entry(h.clone()).or_default();
                for (_, gv) in &path {
                    gm.extend(gv.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
                self.hvars
                    .entry(h.clone())
                    .or_default()
                    .extend(vars(Some(hv)));
                for (g, _) in &path {
                    let i = match self.members.iter().position(|(n, _)| n == g) {
                        Some(i) => i,
                        None => {
                            self.members.push((g.clone(), Vec::new()));
                            self.members.len() - 1
                        }
                    };
                    if !self.members[i].1.contains(&h) {
                        self.members[i].1.push(h.clone());
                    }
                }
            }
        }
        if let Some(Yaml::Hash(children)) = key(node, "children") {
            for (c, cn) in children {
                self.node(&py_str(c), cn, &path);
            }
        }
    }
}

/// A field that is a list of strings: each item of a list, one non-empty scalar, or none.
fn aslist(y: Option<&Yaml>) -> Vec<Value> {
    match y {
        Some(Yaml::Array(a)) => a.iter().map(|c| Value::Str(py_str(c))).collect(),
        Some(f) if truthy(f) => vec![Value::Str(py_str(f))],
        _ => Vec::new(),
    }
}

/// `~` and `~/...` under HOME, as `os.path.expanduser` reads them; `~user` is kept as written.
fn expand_home(p: &str) -> String {
    let home = agent_core::paths::home_or_empty_string();
    match p.strip_prefix('~') {
        Some("") => home,
        Some(r) if r.starts_with('/') => format!("{home}{r}"),
        _ => p.to_string(),
    }
}

/// An ssh port as Python's `int()` takes one: a whole number, a numeric string, a float truncated.
fn port(y: &Yaml) -> Option<i64> {
    match y {
        Yaml::Integer(i) => Some(*i),
        Yaml::Boolean(b) => Some(i64::from(*b)),
        Yaml::String(s) => s.trim().parse().ok(),
        Yaml::Real(s) => s
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| f.trunc() as i64),
        _ => None,
    }
}

/// The list in a repos field: a list, or nothing for a null or empty value.
fn list_field<'a>(v: &'a Vars, k: &str, host: &str) -> Result<&'a [Yaml], String> {
    match v.get(k) {
        Some(Yaml::Array(a)) => Ok(a),
        Some(y) if truthy(y) => Err(format!("{k} of {host} is not a list")),
        _ => Ok(&[]),
    }
}

/// Every host in `group`, in inventory order, one JSON object each:
/// `{name, dest, port, place, repos, harnesses, agent_cpus, local}`. `dest` is
/// `[fleet_ssh_user or ansible_user @] fleet_ssh_host or ansible_host or name`, `port` fleet_ssh_port or
/// ansible_port or 22, `place` fleet_place (default true: false keeps placement off it), `repos` the
/// `dest` of each fleet_repos then fleet_repos_extra entry (or the entry itself) with `~` expanded,
/// `harnesses` fleet_harnesses as a list, `agent_cpus` its cpuset or "", and
/// `local` ansible_connection == local. A host's vars merge like ansible's: all's vars, then each group's
/// on the way down, the last group to list it winning, then its host vars. Err when the text is not
/// YAML or a field cannot be read.
pub fn parse(text: &str, group: &str) -> Result<Vec<Value>, String> {
    let docs = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
    let doc = yaml11(docs.into_iter().next().unwrap_or(Yaml::Null));
    let root = key(&doc, "all")
        .filter(|r| truthy(r))
        .cloned()
        .unwrap_or(Yaml::Null);
    let base = vars(key(&root, "vars"));
    let mut w = Walk::default();
    w.node("all", &root, &[]);
    let Some((_, hosts)) = w.members.iter().find(|(g, _)| g == group) else {
        return Ok(Vec::new());
    };
    let none = Vars::new();
    hosts
        .iter()
        .map(|h| {
            let mut v = base.clone();
            v.extend(w.gvars.get(h).unwrap_or(&none).iter().map(|(k, x)| (k.clone(), x.clone())));
            v.extend(w.hvars.get(h).unwrap_or(&none).iter().map(|(k, x)| (k.clone(), x.clone())));
            let first_of = |a: &str, b: &str| v.get(a).filter(|y| truthy(y)).or_else(|| v.get(b));
            let user = first_of("fleet_ssh_user", "ansible_user").filter(|y| truthy(y)).map(py_str);
            let addr = match v.get("fleet_ssh_host").filter(|y| truthy(y)).or_else(|| v.get("ansible_host")) {
                Some(y) => py_str(y),
                None => h.clone(),
            };
            let p = match first_of("fleet_ssh_port", "ansible_port").filter(|y| truthy(y)) {
                Some(y) => port(y).ok_or_else(|| format!("the ssh port of {h} ({}) is not a number", py_str(y)))?,
                None => 22,
            };
            let mut repos = Vec::new();
            for r in list_field(&v, "fleet_repos", h)?.iter().chain(list_field(&v, "fleet_repos_extra", h)?) {
                let d = match r {
                    Yaml::Hash(_) => key(r, "dest").map_or_else(|| "None".to_string(), py_str),
                    _ => py_str(r),
                };
                repos.push(Value::Str(expand_home(&d)));
            }
            Ok(Value::obj(vec![
                ("name", Value::Str(h.clone())),
                ("dest", Value::Str(user.map_or_else(|| addr.clone(), |u| format!("{u}@{addr}")))),
                ("port", Value::Num(p as f64)),
                ("place", Value::Bool(v.get("fleet_place").is_none_or(truthy))),
                ("repos", Value::Arr(repos)),
                ("harnesses", Value::Arr(aslist(v.get("fleet_harnesses")))),
                ("agent_cpus", Value::Str(v.get("agent_cpus").filter(|y| truthy(y)).map_or_else(String::new, py_str))),
                ("local", Value::Bool(matches!(v.get("ansible_connection"), Some(Yaml::String(s)) if s == "local"))),
            ]))
        })
        .collect()
}

/// [`parse`] of the roster text, the reason on stderr and no hosts when it does not parse.
fn hosts_of(text: &str, group: &str) -> Vec<Value> {
    parse(text, group).unwrap_or_else(|e| {
        fleet_base::said::say(
            TOOL,
            &format!("the inventory does not read ({e}), so the fleet roster reads as empty"),
        );
        Vec::new()
    })
}

/// The hosts of `group` on the roster; none when it does not read.
pub fn list(cfg: &Cfg, group: &str) -> Vec<Value> {
    text(cfg).map_or_else(Vec::new, |t| hosts_of(&t, group))
}

/// The fleet roster, one JSON object a line: the caller's FLEET_HOSTS_JSON (fleet-hosts.sh's
/// once-per-shell copy, or a test's) when it holds one, else read now. A caller that starts others
/// that read it hands them this text as their FLEET_HOSTS_JSON.
pub fn roster_text() -> String {
    std::env::var("FLEET_HOSTS_JSON").unwrap_or_else(|_| {
        let cfg = Cfg::from_env();
        let rows: Vec<String> = list(&cfg, &cfg.group).iter().map(Value::to_json).collect();
        rows.join("\n")
    })
}

/// [`roster_text`], parsed.
pub fn roster() -> Vec<Value> {
    fleet_base::json::values(&roster_text())
}

/// ssh's own exit, which `fleet-host-run` passes on, for a host that did not answer.
pub const SSH_LOST: i32 = 255; // mechanism: ssh(1), EXIT STATUS

/// `fleet-host-run`, the one ssh path to a worker: the checkout's own, else the one on PATH.
pub fn host_run() -> String {
    fleet_base::checkout::local()
        .map(|l| l.join("bin/fleet-host-run").display().to_string())
        .unwrap_or_else(|_| "fleet-host-run".to_string())
}

/// Every host of the worker group, or why the roster does not read; none on a machine with no
/// home-config.
pub fn rows(cfg: &Cfg) -> Result<Vec<Value>, String> {
    let Some(t) = text(cfg) else {
        if cfg.inventory.is_none() && inventory_repo().is_none() {
            return Ok(Vec::new());
        }
        return Err("the fleet roster does not read".to_string());
    };
    parse(&t, &cfg.group)
}

/// The names of `rows` but `me`'s.
pub fn but(rows: &[Value], me: &str) -> Vec<String> {
    let names = rows.iter().map(|h| h.at("name").text());
    names.filter(|n| n != me).collect()
}

/// The names on the roster but this machine's (fleet-hosts.sh fleet_peers). A machine with no
/// home-config has no peers; a roster that does not read is an error, so it is not taken for that.
pub fn peers(cfg: &Cfg) -> Result<Vec<String>, String> {
    Ok(but(&rows(cfg)?, &this_host()))
}

/// Every inventory host, in any group, that sets agent_cpus: the cpuset its agent units run on.
pub fn cap(cfg: &Cfg) -> Vec<Value> {
    list(cfg, "all")
        .into_iter()
        .filter(|h| h.at("agent_cpus").text() != "")
        .collect()
}

/// The name of each host in `ci_group` that sets no agent_cpus and is not in `group`: a host that runs
/// CI and no agent work.
pub fn ci_only(cfg: &Cfg, group: &str, ci_group: &str) -> Vec<String> {
    let Some(t) = text(cfg) else {
        return Vec::new();
    };
    let workers: Vec<String> = hosts_of(&t, group)
        .iter()
        .map(|h| h.at("name").text())
        .collect();
    hosts_of(&t, ci_group)
        .iter()
        .filter(|h| h.at("agent_cpus").text().is_empty())
        .map(|h| h.at("name").text())
        .filter(|n| !workers.contains(n))
        .collect()
}

/// The refused-login line for `host`, given `ssh-add -l`'s status `agent`.
fn refused(host: &str, agent: i32) -> String {
    // A refused login with no usable key in this shell is said as that: authorizing the key
    // there would not help a shell that cannot sign with it.
    let why = match agent {
        2 => Some("this shell reaches no ssh-agent (SSH_AUTH_SOCK)"),
        1 => Some("this shell's ssh-agent holds no key (ssh-add)"),
        _ => None,
    };
    match why {
        Some(a) => format!("{host} refuses this machine's ssh login, and {a}, so a passphrase-protected key cannot sign; an unprotected key needs authorizing there: home-config authorized_keys_extra"),
        None => format!("{host} refuses this machine's ssh login (authorize this machine's key there: home-config authorized_keys_extra)"),
    }
}

/// Why a call to `host` failed, from its ssh stderr `err`, and whether the cause is lasting (true: a
/// login, host key or address problem a retry will not fix) or passing. `agent` is `ssh-add -l`'s
/// exit status (2: no agent, 1: an agent with no key), asked only for a refused login.
pub fn ssh_why(host: &str, err: &str, group: &str, agent: impl FnOnce() -> i32) -> (String, bool) {
    match ssh_cause(err, group) {
        SshCause::Refused => (refused(host, agent()), true),
        SshCause::HostKey => (format!("{host}'s ssh host key is not the one this machine knows (home-config docs/host-access.md)"), true),
        SshCause::Unresolved => (format!("{host}'s roster address does not resolve on this machine (give it one every lease home resolves, its tailnet name: home-config fleet_ssh_host)"), true),
        SshCause::Deadline => (format!("{host} did not finish within the ssh deadline (FLEET_SSH_DEADLINE)"), false),
        SshCause::OffRoster => (format!("{host} is not on the fleet roster ({group})"), false),
        SshCause::Unanswered => (format!("{host} did not answer ssh"), false),
        SshCause::Unknown => (format!("{host} failed over ssh, and no ssh line says why"), false),
    }
}

/// What ssh's stderr says went wrong, so a caller decides on the cause and not on the words of
/// [`ssh_why`]'s text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshCause {
    Refused,
    HostKey,
    Unresolved,
    Deadline,
    OffRoster,
    Unanswered,
    /// No ssh line says why: the failure may be the remote command's own exit.
    Unknown,
}

/// The cause `err`, a call's ssh stderr, names; `group` is the roster the host should be in.
pub fn ssh_cause(err: &str, group: &str) -> SshCause {
    let after = |a: &str, tails: &[&str]| {
        err.match_indices(a)
            .any(|(i, _)| tails.iter().any(|t| err[i + a.len()..].contains(t)))
    };
    if err.contains("Permission denied (") {
        return SshCause::Refused;
    }
    if err.contains("Host key verification failed") {
        return SshCause::HostKey;
    }
    // A name that does not resolve is the roster's address, lasting; a resolver that timed out is
    // passing, and falls to "did not answer" below.
    if after(
        "Could not resolve hostname",
        &[
            ": Name or service not known",
            ": No address associated with hostname",
            ": nodename nor servname",
        ],
    ) {
        return SshCause::Unresolved;
    }
    if after(
        "fleet-hosts: ",
        &[" did not finish in ", "a call to it ran past "],
    ) {
        return SshCause::Deadline;
    }
    if err.contains(&format!("is not in {group}")) {
        return SshCause::OffRoster;
    }
    let passing = [
        "Connection timed out",
        "Connection refused",
        "No route to host",
        "Could not resolve",
    ];
    if passing.iter().any(|p| err.contains(p)) {
        return SshCause::Unanswered;
    }
    SshCause::Unknown
}

/// `ssh-add -l`'s exit status; 2 (no agent) when it cannot run.
pub fn agent_state() -> i32 {
    fleet_base::status(
        Command::new("ssh-add")
            .arg("-l")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()
    .and_then(|s| s.code())
    .unwrap_or(2)
}

/// The worker panel file, beside the fleet state doc.
pub fn panel_file() -> PathBuf {
    let state = agent_core::paths::state_dir("FLEET_STATE_FILE", "fleet/state.json");
    state
        .parent()
        .unwrap_or(Path::new("."))
        .join("worker-panel.json")
}

/// The panel document: `{at, ttl, rows, silent}`, each row with its `wait` dropped. Err when `ttl` or
/// a row is not JSON.
pub fn panel_doc(ttl: &str, rows_text: &str, silent: &[String], at: i64) -> Result<String, String> {
    let ttl =
        fleet_base::json::parse(ttl).ok_or_else(|| format!("the panel ttl {ttl} is not JSON"))?;
    let mut rows = Vec::new();
    for r in fleet_base::json::stream(rows_text) {
        let (mut v, _) = r.map_err(|at| format!("panel row text is not JSON at byte {at}"))?;
        if let Value::Obj(kv) = &mut v {
            kv.retain(|(k, _)| k != "wait");
        }
        rows.push(v);
    }
    let doc = Value::obj(vec![
        ("at", Value::Num(at as f64)),
        ("ttl", ttl),
        ("rows", Value::Arr(rows)),
        (
            "silent",
            Value::Arr(silent.iter().cloned().map(Value::Str).collect()),
        ),
    ]);
    Ok(doc.to_json())
}

/// Write the panel file whole (a temp file renamed over it), so a reader never sees half of one.
pub fn panel_publish(ttl: &str, rows_text: &str, silent: &[String]) -> Result<(), String> {
    let f = panel_file();
    let doc = panel_doc(ttl, rows_text, silent, fleet_base::clock::now())?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    agent_core::files::replace(&f, format!("{doc}\n")).map_err(|e| format!("{}: {e}", f.display()))
}

/// Each panel document in `text` still within its ttl at `now`, compact.
pub fn panel_fresh(text: &str, now: f64) -> Vec<String> {
    fleet_base::json::values(text)
        .into_iter()
        .filter(|d| matches!((d.at("at").as_f64(), d.at("ttl").as_f64()), (Some(at), Some(ttl)) if now - at <= ttl))
        .map(|d| d.to_json())
        .collect()
}

/// The panel file's document while it is within its ttl.
pub fn panel_snapshot() -> Vec<String> {
    std::fs::read_to_string(panel_file()).map_or_else(
        |_| Vec::new(),
        |t| panel_fresh(&t, fleet_base::clock::now_f64()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_roster_that_does_not_read_says_so_to_an_in_process_caller_not_to_stderr() {
        let (hosts, said) = fleet_base::said::kept(|| hosts_of("all: [", "fleet_workers"));
        assert!(hosts.is_empty());
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with("fleet-hosts: the inventory does not read"),
            "{said:?}"
        );
    }

    #[test]
    fn host_name_is_what_uname_prints() {
        let out = fleet_base::output(Command::new("uname").arg("-n")).unwrap();
        let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(!name.is_empty());
        assert_eq!(host_name(), name);
        assert_eq!(short_name(), name.split('.').next().unwrap());
    }

    const INV: &str = r#"
all:
  vars:
    ansible_user: kb
    fleet_place: true
  children:
    fleet_workers:
      vars:
        fleet_repos: ["~/.dotfiles", {dest: /abs/game}]
      hosts:
        razer-laptop:
          ansible_host: 192.0.2.26
          fleet_place: false
          fleet_repos_extra: ["~/big"]
        mini:
          fleet_ssh_host: mini.tail
          fleet_ssh_user: agent
          fleet_ssh_port: "2222"
          fleet_harnesses: [claude, codex]
        here:
          ansible_connection: local
          agent_cpus: 2-15
    ci_hosts:
      hosts:
        builder:
          agent_cpus: ""
        here:
"#;

    fn names(v: &[Value]) -> Vec<String> {
        v.iter().map(|h| h.at("name").text()).collect()
    }

    #[test]
    fn a_worker_reads_its_merged_vars_in_inventory_order() {
        let home = agent_core::paths::home_or_empty_string();
        let hs = parse(INV, "fleet_workers").unwrap();
        assert_eq!(names(&hs), ["razer-laptop", "mini", "here"]);
        assert_eq!(
            hs[0].to_json(),
            format!(
                r#"{{"name":"razer-laptop","dest":"kb@192.0.2.26","port":22,"place":false,"repos":["{home}/.dotfiles","/abs/game","{home}/big"],"harnesses":[],"agent_cpus":"","local":false}}"#
            )
        );
        assert_eq!(hs[1].at("dest").text(), "agent@mini.tail");
        assert_eq!(hs[1].at("port").to_json(), "2222");
        assert_eq!(hs[1].at("harnesses").to_json(), r#"["claude","codex"]"#);
        assert_eq!(hs[1].at("place").to_json(), "true");
        assert_eq!(hs[2].at("dest").text(), "kb@here");
        assert_eq!(hs[2].at("local").to_json(), "true");
        assert_eq!(hs[2].at("agent_cpus").text(), "2-15");
    }

    #[test]
    fn the_last_group_to_list_a_host_wins_and_host_vars_win_over_both() {
        let inv = "all:\n  children:\n    a:\n      vars: {ansible_user: one, fleet_harnesses: x}\n      hosts: {h: }\n    b:\n      vars: {ansible_user: two}\n      hosts: {h: {fleet_harnesses: y}}\n";
        let hs = parse(inv, "all").unwrap();
        assert_eq!(names(&hs), ["h"]);
        assert_eq!(hs[0].at("dest").text(), "two@h");
        assert_eq!(hs[0].at("harnesses").to_json(), r#"["y"]"#);
    }

    #[test]
    fn a_group_not_on_the_inventory_and_an_empty_one_read_as_no_hosts() {
        assert!(parse(INV, "nope").unwrap().is_empty());
        assert!(parse("", "fleet_workers").unwrap().is_empty());
        assert!(parse("all:\n", "all").unwrap().is_empty());
    }

    #[test]
    fn text_that_is_not_yaml_or_a_bad_port_is_an_error() {
        assert!(parse("all: [\n", "all").is_err());
        let e = parse("all:\n  hosts:\n    h: {ansible_port: abc}\n", "all").unwrap_err();
        assert!(e.contains("ssh port of h (abc)"), "{e}");
        assert!(parse("all:\n  hosts:\n    h: {fleet_repos: one}\n", "all").is_err());
    }

    #[test]
    fn a_null_fleet_place_keeps_placement_off_and_a_missing_one_is_on() {
        let hs = parse("all:\n  hosts:\n    a: {fleet_place: }\n    b: {}\n", "all").unwrap();
        assert_eq!(hs[0].at("place").to_json(), "false");
        assert_eq!(hs[1].at("place").to_json(), "true");
    }

    #[test]
    fn scalars_read_as_python_wrote_them() {
        assert_eq!(py_str(&Yaml::Boolean(true)), "True");
        assert_eq!(py_str(&Yaml::Null), "None");
        assert_eq!(py_str(&Yaml::Integer(7)), "7");
        assert!(!truthy(&Yaml::Integer(0)));
        assert!(!truthy(&Yaml::String(String::new())));
        assert!(truthy(&Yaml::String("0".into())));
        assert_eq!(port(&Yaml::Real("22.9".into())), Some(22));
        assert_eq!(expand_home("~other/x"), "~other/x");
    }

    #[test]
    fn yaml_1_1_bool_words_and_merge_keys_read_as_python_read_them() {
        let inv = "all:\n  children:\n    w:\n      vars:\n        base: &b {ansible_user: one, fleet_place: no}\n      hosts:\n        h:\n          <<: *b\n          ansible_user: two\n        g:\n          <<: [{fleet_harnesses: x}, {fleet_harnesses: y, ansible_port: 2200}]\n          fleet_place: on\n";
        let hs = parse(inv, "w").unwrap();
        assert_eq!(names(&hs), ["h", "g"]);
        assert_eq!(hs[0].at("dest").text(), "two@h");
        assert_eq!(hs[0].at("place").to_json(), "false");
        assert_eq!(hs[1].at("harnesses").to_json(), r#"["x"]"#);
        assert_eq!(hs[1].at("port").to_json(), "2200");
        assert_eq!(hs[1].at("place").to_json(), "true");
        assert_eq!(yaml11(Yaml::String("NO".into())), Yaml::Boolean(false));
        assert_eq!(
            yaml11(Yaml::String("nope".into())),
            Yaml::String("nope".into())
        );
    }

    #[test]
    fn each_setting_has_one_default_and_an_unknown_name_has_none() {
        assert_eq!(default_of("FLEET_HOSTS_GROUP"), Some("fleet_workers"));
        assert_eq!(default_of("FLEET_FETCH_SECS"), Some("20"));
        assert!(DEFAULTS
            .iter()
            .all(|(k, v)| !k.ends_with("_SECS") || v.parse::<u64>().is_ok()));
        assert_eq!(default_of("FLEET_NOT_A_SETTING"), None);
    }

    #[test]
    fn cap_and_ci_only_select_on_agent_cpus() {
        let s = Scratch::new("hosts-cap");
        let inv = s.0.join("inv.yml");
        std::fs::write(&inv, INV).unwrap();
        let cfg = Cfg {
            inventory: Some(inv),
            group: "fleet_workers".into(),
            ci_group: "ci_hosts".into(),
            timing: Err(String::new()),
        };
        assert_eq!(names(&cap(&cfg)), ["here"]);
        assert_eq!(ci_only(&cfg, "fleet_workers", "ci_hosts"), ["builder"]);
    }

    #[test]
    fn ssh_cause_names_the_failure_without_its_text() {
        let c = |e: &str| ssh_cause(e, "fleet_workers");
        assert_eq!(c("Permission denied (publickey)."), SshCause::Refused);
        assert_eq!(c("Host key verification failed."), SshCause::HostKey);
        assert_eq!(c("ssh: connect: Connection refused"), SshCause::Unanswered);
        assert_eq!(
            c("ssh: Could not resolve hostname x: Name or service not known"),
            SshCause::Unresolved
        );
        assert_eq!(
            c("fleet-hosts: h did not finish in 30s"),
            SshCause::Deadline
        );
        assert_eq!(
            c("fleet-hosts: h is not in fleet_workers"),
            SshCause::OffRoster
        );
        assert_eq!(c(""), SshCause::Unknown);
        assert_eq!(c("the remote command said no"), SshCause::Unknown);
    }

    #[test]
    fn each_ssh_failure_reads_as_its_cause() {
        let why = |e: &str, a: i32| ssh_why("h", e, "fleet_workers", || a);
        assert_eq!(why("Permission denied (publickey).", 2).0, "h refuses this machine's ssh login, and this shell reaches no ssh-agent (SSH_AUTH_SOCK), so a passphrase-protected key cannot sign; an unprotected key needs authorizing there: home-config authorized_keys_extra");
        assert!(why("Permission denied (publickey).", 0).1);
        assert!(why("Permission denied (publickey).", 0)
            .0
            .ends_with("(authorize this machine's key there: home-config authorized_keys_extra)"));
        assert!(why("Host key verification failed.", 0).1);
        let resolve = "ssh: Could not resolve hostname x: Name or service not known";
        assert_eq!(why(resolve, 0), ("h's roster address does not resolve on this machine (give it one every lease home resolves, its tailnet name: home-config fleet_ssh_host)".into(), true));
        // A resolver that timed out is passing: it did not answer.
        assert_eq!(
            why(
                "ssh: Could not resolve hostname x: Temporary failure in name resolution",
                0
            ),
            ("h did not answer ssh".into(), false)
        );
        assert_eq!(
            why("fleet-hosts: h did not finish in 30s", 0).0,
            "h did not finish within the ssh deadline (FLEET_SSH_DEADLINE)"
        );
        assert_eq!(
            why("fleet-hosts: h is not in fleet_workers", 0).0,
            "h is not on the fleet roster (fleet_workers)"
        );
        assert_eq!(
            why("", 0),
            ("h failed over ssh, and no ssh line says why".into(), false)
        );
        let mut asked = false;
        ssh_why("h", "Connection refused", "g", || {
            asked = true;
            0
        });
        assert!(!asked, "only a refused login asks the agent");
    }

    #[test]
    fn a_stamp_is_due_by_age_and_a_failure_holds_the_retry() {
        let s = Scratch::new("hosts-due");
        let st = s.0.join("stamp");
        let t = Timing {
            fetch_secs: 1,
            max_secs: 900,
            retry_secs: 60,
        };
        assert!(due(&st, &t), "never fetched");
        touch(&st);
        assert!(!due(&st, &t), "just fetched");
        let now = fleet_base::clock::now() as i64;
        assert!(older(&st, 900, now + 900));
        assert!(!older(&st, 900, now + 899));
        std::fs::remove_file(&st).unwrap();
        touch(&with_suffix(&st, ".failed"));
        assert!(
            !due(&st, &t),
            "a fetch that just failed is not tried again yet"
        );
    }

    #[test]
    fn a_reader_that_waited_on_the_lock_does_not_fetch_again() {
        let s = Scratch::new("hosts-fresh");
        let st = s.0.join("stamp");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(with_suffix(&st, ".lock"))
            .unwrap();
        lock.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let st2 = st.clone();
        let reader = std::thread::spawn(move || {
            let fetched = std::cell::Cell::new(false);
            tx.send(()).unwrap();
            fresh_at(&st2, 30, || !st2.exists(), || fetched.set(true));
            fetched.get()
        });
        rx.recv().unwrap();
        // The holder fetches (the stamp appears), then lets the waiting reader in.
        touch(&st);
        lock.unlock().unwrap();
        assert!(!reader.join().unwrap());
        fresh_at(
            &s.0.join("other"),
            30,
            || true,
            || touch(&s.0.join("ran")).then_some(()).unwrap(),
        );
        assert!(
            s.0.join("ran").exists(),
            "a due roster with no holder fetches"
        );
    }

    #[test]
    fn the_panel_drops_waits_and_reads_only_within_its_ttl() {
        let doc = panel_doc("45", "{\"h\":1,\"wait\":2}\n\"line\"\n", &["x".into()], 100).unwrap();
        assert_eq!(
            doc,
            r#"{"at":100,"ttl":45,"rows":[{"h":1},"line"],"silent":["x"]}"#
        );
        assert!(panel_doc("45", "{bad", &[], 1).is_err());
        assert!(panel_doc("soon", "", &[], 1).is_err());
        assert_eq!(panel_fresh(&doc, 145.0), std::slice::from_ref(&doc));
        assert!(panel_fresh(&doc, 145.5).is_empty());
        assert!(panel_fresh("{\"at\":\"x\",\"ttl\":1}", 0.0).is_empty());
    }
}
