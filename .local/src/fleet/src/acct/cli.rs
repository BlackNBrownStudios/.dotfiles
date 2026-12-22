//! claude-acct's verbs past the launch ones (launch.rs takes those first): the read-only reports
//! `status`, `textfile`, `gateway`, `room`, `check`, `models`, `usage-source`, `source-host`, `cost`
//! and `accounts-json`. The numbers and words of each are report.rs's and the usage rows fetch.rs's;
//! what is here is each verb's arguments, the environment and settings they read (`Env`), the
//! Prometheus query, the gateway's lists and config yaml, and the files the verbs write.

use super::fetch::Reader;
use super::lives::Weights;
use super::report::{self, Refused};
use super::route::{self, Probe};
use super::sources::{self, Source};
use super::textfile;
use super::usage;
use super::{accounts::env_set, launch};
use agent_core::settings::{say, Settings};
use fleet_base::call::emit;
use fleet_base::json::{self, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const VERBS_HELP: &str = include_str!("usage.txt");

/// Seconds a cached usage answer or route verdict is kept, when CLAUDE_ACCT_TTL is unset.
const TTL: i64 = 300; // mechanism: the cache lifetime a probe call is worth, no operator choice
/// Seconds a measured session rate is kept, when CLAUDE_ACCT_RATE_TTL is unset.
const RATE_TTL: i64 = 3600; // mechanism: Prometheus's 6 h rate moves slowly, no operator choice

/// The report verbs, so an unknown one is refused before any setting is read.
const VERBS: [&str; 10] = [
    "accounts-json",
    "status",
    "textfile",
    "gateway",
    "room",
    "check",
    "models",
    "usage-source",
    "source-host",
    "cost",
];

/// The pace settings, in the order Env reads them; the first eight must be set.
const PACE: [&str; 9] = [
    "pace.PACE_SLACK_PCT",
    "pace.RESERVE_PCT",
    "pace.SESSION_RATE",
    "pace.CLAUDE_SESSION_RATE",
    "pace.MODEL_WEIGHT_SONNET",
    "pace.MODEL_WEIGHT_HAIKU",
    "pace.ACTIVE_MIN",
    "pace.BURN_OVER_PCT",
    "source.ALERT",
];

/// The settings layer of the checkout whose `.local/lib` is `lib`, read in process; None having
/// said why.
fn settings_of(lib: &Path) -> Option<Settings> {
    let local = lib.parent().unwrap_or(lib);
    Settings::from_env(&agent_core::settings::checkout(local))
        .map_err(|e| say("claude-acct", &e))
        .ok()
}

/// Each key's value as `agent-core settings get` reads it: empty when unset or not of its type, said on stderr.
fn values(s: &Settings, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .map(|k| {
            s.get(k).unwrap_or_else(|e| {
                say("claude-acct", &e);
                String::new()
            })
        })
        .collect()
}

/// This host's short name, as bash's `${HOSTNAME%%.*}`: CLAUDE_ACCT_HOST wins. Err when the
/// kernel's hostname is unreadable or empty, since an empty name matches no source's host.
fn me() -> Result<String, String> {
    if let Some(h) = env_set("CLAUDE_ACCT_HOST") {
        return Ok(h);
    }
    let raw = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map_err(|e| format!("cannot read this host's name: {e}"))?;
    let short = raw.trim().split('.').next().unwrap_or_default();
    if short.is_empty() {
        return Err("this host's name is empty (set CLAUDE_ACCT_HOST)".into());
    }
    Ok(short.to_string())
}

/// One pace setting as a number; Err names the key and the value that is not one.
fn pace_number(pace: &[String], key: &str) -> Result<f64, String> {
    let v = PACE
        .iter()
        .position(|k| *k == key)
        .map_or("", |i| pace[i].as_str());
    v.trim()
        .parse()
        .map_err(|_| format!("{key} is not a number: {v}"))
}

/// The model weights and the active window from the pace settings, or the first that is not a number.
fn weights(pace: &[String]) -> Result<Weights, String> {
    Ok(Weights {
        sonnet: pace_number(pace, "pace.MODEL_WEIGHT_SONNET")?,
        haiku: pace_number(pace, "pace.MODEL_WEIGHT_HAIKU")?,
        active_min: pace_number(pace, "pace.ACTIVE_MIN")? as i64,
    })
}

/// A whole number of seconds from `name`, else `dflt`; Err names a value that is not one.
fn seconds(name: &str, dflt: i64) -> Result<i64, String> {
    match env_set(name) {
        None => Ok(dflt),
        Some(v) => v
            .trim()
            .parse()
            .map_err(|_| format!("{name} is not a whole number: {v}")),
    }
}

/// `$XDG_<kind>_HOME`, else `~/<dot>`.
fn xdg(kind: &str, dot: &str, home: &Path) -> PathBuf {
    env_set(&format!("XDG_{kind}_HOME")).map_or_else(|| home.join(dot), PathBuf::from)
}

/// The pace settings in PACE's order (each but the last readable, else exit 1), where
/// BURN_OVER_PCT comes from, and the live source.* overrides as key=value lines (sources.rs reads
/// them so).
fn pace_settings(lib: &Path) -> Result<(Vec<String>, String, String), i32> {
    let s = settings_of(lib).ok_or(1)?;
    let v = values(&s, &PACE);
    if v[..PACE.len() - 1].iter().any(String::is_empty) {
        return Err(1);
    }
    let overrides = s.overrides("source").map_err(|e| {
        say("claude-acct", &e);
        1
    })?;
    let overrides: Vec<String> = overrides.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let src = s.source("pace.BURN_OVER_PCT").unwrap_or_default();
    Ok((v, src, overrides.join("\n")))
}

/// Where the report verbs read and write and the settings they judge by, read once: the
/// environment (CLAUDE_ACCT_* overriding each path, the clock and this host's name) and the pace
/// settings in force.
pub struct Env {
    pub probe: Probe,
    /// The sources file.
    pub sources: String,
    pub accounts_file: PathBuf,
    pub me: String,
    pub proc: PathBuf,
    pub home: PathBuf,
    pub lib: PathBuf,
    /// The pace settings in PACE's order.
    pace: Vec<String>,
    /// The model weights and the active window, parsed once at load.
    weights: Weights,
    /// Where BURN_OVER_PCT comes from (the fleet line's allowance), and the live source.* overrides.
    burn_over_src: String,
    overrides: String,
    rate_ttl: i64,
}

impl Env {
    /// The environment and the settings, or exit 1 having said why. `local` is
    /// `<checkout>/.local`, whose `lib/` holds the bash bridges (the settings are read in process).
    pub fn load(local: &Path) -> Result<Env, i32> {
        let fail = |e: String| {
            eprintln!("claude-acct: {e}");
            1
        };
        let home = PathBuf::from(env_set("HOME").unwrap_or_default());
        let lib = local.join("lib");
        let accounts_file = agent_core::account::accounts_file();
        let sources = env_set("CLAUDE_ACCT_SOURCES").unwrap_or_else(|| {
            let dir = accounts_file.parent().unwrap_or(Path::new("."));
            dir.join("sources").display().to_string()
        });
        let now = match env_set("CLAUDE_ACCT_NOW") {
            Some(v) => v
                .trim()
                .parse()
                .map_err(|_| fail(format!("CLAUDE_ACCT_NOW is not a whole number: {v}")))?,
            None => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
        };
        let probe = Probe {
            cache: env_set("CLAUDE_ACCT_CACHE").map_or_else(
                || xdg("CACHE", ".cache", &home).join("claude-acct"),
                PathBuf::from,
            ),
            ttl: seconds("CLAUDE_ACCT_TTL", TTL).map_err(fail)?,
            harnesses: env_set("CLAUDE_ACCT_HARNESSES").map_or_else(
                || xdg("CONFIG", ".config", &home).join("agentctl/harnesses.json"),
                PathBuf::from,
            ),
            lib: lib.clone(),
            prom: Box::new(agent_core::prom::q_within),
            now,
        };
        let rate_ttl = seconds("CLAUDE_ACCT_RATE_TTL", RATE_TTL).map_err(fail)?;
        let (v, burn_over_src, overrides) = pace_settings(&lib)?;
        let weights = weights(&v).map_err(fail)?;
        Ok(Env {
            probe,
            sources,
            accounts_file,
            me: me().map_err(fail)?,
            proc: PathBuf::from(env_set("CLAUDE_ACCT_PROC").unwrap_or_else(|| "/proc".into())),
            home,
            lib,
            pace: v,
            weights,
            burn_over_src,
            overrides,
            rate_ttl,
        })
    }

    fn pace(&self, key: &str) -> &str {
        PACE.iter()
            .position(|k| *k == key)
            .map_or("", |i| &self.pace[i])
    }

    /// The usage reader these settings describe (fetch.rs).
    pub fn reader(&self) -> Reader<'_> {
        Reader {
            probe: &self.probe,
            sources: self.sources.clone(),
            me: self.me.clone(),
            proc: self.proc.clone(),
            home: self.home.clone(),
            slack: self.pace("pace.PACE_SLACK_PCT").into(),
            reserve: self.pace("pace.RESERVE_PCT").into(),
            session_rate: self.pace("pace.SESSION_RATE").into(),
            claude_rate: self.pace("pace.CLAUDE_SESSION_RATE").into(),
            weights: self.weights,
            overrides: self.overrides.clone(),
            alert: self.pace("source.ALERT").into(),
            rate_ttl: self.rate_ttl,
            burn_over: self.pace("pace.BURN_OVER_PCT").into(),
        }
    }

    fn over(&self) -> Result<f64, String> {
        usage::over_factor(self.pace("pace.BURN_OVER_PCT"))
    }

    /// The allowance in force and where it comes from, for the fleet line.
    fn allowance(&self) -> String {
        report::allowance_text(&self.burn_over_src, self.pace("pace.BURN_OVER_PCT"))
    }

    /// The usage rows, or Err having said why.
    fn rows(&self, nospend: bool, all: bool, only: &str) -> Result<Vec<Value>, ()> {
        let rows = self.reader().usage(nospend, all, only);
        rows.map_err(|e| eprintln!("claude-acct: {e}"))
    }

    /// The sources file's rows, its warnings said on stderr.
    fn source_rows(&self) -> Vec<Source> {
        let (rows, warn) = self.reader().source_rows();
        warn.iter().for_each(|w| eprintln!("{w}"));
        rows
    }

    fn source(&self, name: &str) -> Option<Source> {
        self.reader()
            .source_rows()
            .0
            .into_iter()
            .find(|s| s.name == name)
    }
}

fn line(s: &str) {
    emit(s.as_bytes());
}

/// `-h`, `--help` and no verb: the help on stdout. An unknown verb: it on stderr, exit 1.
pub fn run(args: &[String]) -> i32 {
    if let Some(code) = launch::main(args) {
        return code;
    }
    let (verb, rest) = match args.split_first() {
        None => ("", &[][..]),
        Some((v, r)) => (v.as_str(), r),
    };
    if matches!(verb, "" | "-h" | "--help") {
        print!("{VERBS_HELP}");
        return 0;
    }
    if !VERBS.contains(&verb) {
        eprintln!("claude-acct: unknown verb '{verb}'");
        eprint!("{VERBS_HELP}");
        return 1;
    }
    let local = match fleet_base::checkout::local() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("claude-acct: {e}");
            return 1;
        }
    };
    let mut env = match Env::load(&local) {
        Ok(e) => e,
        Err(code) => return code,
    };
    let word = rest.first().map_or("", String::as_str);
    match verb {
        "accounts-json" => match env.rows(true, false, "") {
            Ok(rows) => {
                rows.iter().for_each(|r| line(&r.to_json()));
                0
            }
            Err(()) => 1,
        },
        "status" => status(&env, word == "--json"),
        "textfile" => textfile(&env, word),
        "gateway" => gateway(&env, rest),
        "room" => room(&env, rest),
        "check" => check(&mut env, word, rest.get(1..).unwrap_or_default()),
        "models" => models(&env, rest),
        "usage-source" => usage_source(&env, word),
        "source-host" => match rest.first() {
            None => need("claude-acct source-host <name>"),
            Some(name) => {
                let conf = std::fs::read(&env.sources).unwrap_or_default();
                if let Some(h) = route::source_host(&String::from_utf8_lossy(&conf), &env.me, name)
                {
                    line(&h);
                }
                0
            }
        },
        _ => cost(&env),
    }
}

/// A verb missing its argument: exit 1, as bash's `${1:?usage: ...}` did.
fn need(usage: &str) -> i32 {
    eprintln!("usage: {usage}");
    1
}

fn rows_json(rows: Vec<Value>) -> String {
    Value::Arr(rows).to_pretty()
}

/// What `status --json` prints, for a reader in this crate; None having said why on stderr.
pub fn status_json() -> Option<String> {
    let local = fleet_base::checkout::local()
        .map_err(|e| eprintln!("claude-acct: {e}"))
        .ok()?;
    let env = Env::load(&local).ok()?;
    env.rows(false, true, "").ok().map(rows_json)
}

/// `status [--json]`: one row a source and the fleet line under them; --json the rows as an array.
fn status(env: &Env, json: bool) -> i32 {
    let Ok(rows) = env.rows(false, true, "") else {
        return 1;
    };
    if json {
        line(&rows_json(rows));
        return 0;
    }
    match env.over() {
        Ok(over) => {
            print!(
                "{}",
                report::status_table(&rows, env.probe.now, over, &env.allowance())
            );
            0
        }
        Err(e) => {
            eprintln!("claude-acct: {e}");
            1
        }
    }
}

/// An exit code as bash reports one: the code, else 128 plus the signal.
fn exit_of(s: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))
}

/// `body` written to a new temp file beside `dest` (`.<name>.<pid>.<ns>`) with `mode`, then renamed
/// over it, so a reader never sees half. The file is made with `mode`, so it is never wider while
/// it fills; the chmod after restores any bit the umask took.
pub(crate) fn replace(dest: &Path, body: &[u8], mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let dir = dest.parent().unwrap_or(Path::new("."));
    let name = dest.file_name().unwrap_or_default().to_string_lossy();
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let tmp = dir.join(format!(".{name}.{}.{ns}", std::process::id()));
    let wrote = std::fs::File::options()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)
        .and_then(|mut f| f.write_all(body))
        .and_then(|_| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)))
        .and_then(|_| std::fs::rename(&tmp, dest));
    if wrote.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    wrote
}

/// The collector's directory as prom-textfile.sh's `prom_textfile_target` finds it with no dir
/// given: PROM_TEXTFILE_DIR, else the first of PROM_TEXTFILE_DIRS (a PATH-style list) that exists,
/// else the list's first; None when that is no directory, a machine with no collector.
pub(crate) fn textfile_dir() -> Option<String> {
    const DIRS: &str = "/var/lib/node_exporter/textfile:/var/lib/node-exporter-textfile";
    let dir = env_set("PROM_TEXTFILE_DIR").unwrap_or_else(|| {
        let list = env_set("PROM_TEXTFILE_DIRS").unwrap_or_else(|| DIRS.into());
        let dirs: Vec<&str> = list.split(':').collect();
        let pick = dirs.iter().find(|d| Path::new(d).is_dir()).or(dirs.first());
        pick.map_or_else(String::new, |d| d.to_string())
    });
    Path::new(&dir).is_dir().then_some(dir)
}

/// `textfile [dir]`: `<dir>/claude_acct.prom` for node_exporter, written whole. With no dir it is
/// the machine's collector dir (`textfile_dir`), a machine with none is skipped, and it is a
/// fleet singleton: the file holds every source and the fleet sum, and the hub merges the series
/// by account, so only the fleet-lease holder publishes; on another machine `fleet-lease renew`
/// removes the copy, and one that cannot tell leaves it (a fleet worker, with setup tokens only,
/// read every source unread and blanked every Burn row, 2026-11-18).
fn textfile(env: &Env, given: &str) -> i32 {
    let dir = if given.is_empty() {
        match textfile_dir() {
            Some(d) => d,
            None => return 0,
        }
    } else {
        given.to_string()
    };
    if given.is_empty() {
        // the units' own path (ExecCondition=%h/.local/bin/fleet-lease): a fleet worker's systemd
        // PATH has no ~/.local/bin, and a PATH lookup's 127 kept its stale copy
        let mut lease = Command::new(env.home.join(".local/bin/fleet-lease"));
        lease
            .arg("claude-acct-usage")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match fleet_base::status(&mut lease).map(exit_of).unwrap_or(127) {
            0 => {}
            1 => return 0,
            rc => {
                eprintln!("claude-acct: textfile skipped, fleet-lease cannot tell who holds the lease (exit {rc})");
                return 0;
            }
        }
    }
    let Ok(rows) = env.rows(false, true, "") else {
        return 1;
    };
    let over = match env.over() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("claude-acct: {e}");
            return 1;
        }
    };
    let fleet = usage::fleet(&rows, env.probe.now, over);
    let body = textfile::textfile(&rows, &fleet);
    match replace(
        &Path::new(&dir).join("claude_acct.prom"),
        body.as_bytes(),
        0o644,
    ) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("claude-acct: textfile: cannot write {dir}/claude_acct.prom: {e}");
            1
        }
    }
}

/// litellm's router_settings as `{aliases, fallbacks}`: the yaml on stdin, its fallbacks list of
/// one-key maps merged into one map.
const ROUTING_PY: &str = r#"
import json, sys, yaml
r = (yaml.safe_load(sys.stdin) or {}).get("router_settings") or {}
fb = {}
for edge in r.get("fallbacks") or []:
    fb.update(edge)
print(json.dumps({"aliases": r.get("model_group_alias") or {}, "fallbacks": fb}))"#;

/// The config's aliases and fallbacks and where they were read, or null and `""` having said why:
/// CLAUDE_ACCT_GATEWAY_CONFIG names a file, else apps/litellm/config.yaml at the home-config
/// clone's upstream tip (${HOME_CONFIG:-~/dev/home/home-config}), not its working tree, which may
/// sit on a branch. The viewer key reads neither.
fn routing(home: &Path) -> (Value, String) {
    let (conf, yml) = match env_set("CLAUDE_ACCT_GATEWAY_CONFIG") {
        Some(f) => {
            let y = std::fs::read(&f).unwrap_or_default();
            (f, String::from_utf8_lossy(&y).into_owned())
        }
        None => {
            let hc = env_set("HOME_CONFIG")
                .map_or_else(|| home.join("dev/home/home-config"), PathBuf::from);
            let mut git = Command::new("git");
            git.arg("-C")
                .arg(&hc)
                .args(["show", "@{upstream}:apps/litellm/config.yaml"])
                .stderr(Stdio::null());
            let y = super::accounts::stdout_of(&mut git).unwrap_or_default();
            (
                format!("{} @{{upstream}}:apps/litellm/config.yaml", hc.display()),
                y,
            )
        }
    };
    let routing = (!yml.trim_end_matches('\n').is_empty())
        .then(|| {
            let mut py = Command::new("python3");
            py.args(["-I", "-c", ROUTING_PY]).stderr(Stdio::null());
            let (ok, out) = super::token::run_with_stdin(&mut py, yml.as_bytes(), Stdio::piped())?;
            ok.then(|| json::parse(&String::from_utf8_lossy(&out)))
                .flatten()
        })
        .flatten();
    match routing {
        Some(r) => (r, conf),
        None => {
            eprintln!(
                "claude-acct: gateway: {conf} could not be read; aliases and fallbacks are null"
            );
            (Value::Null, String::new())
        }
    }
}

/// The sources file's rows as the snapshot shows them: a litellm-key source names its key by
/// file, and its alias, which the key list carries, comes from /key/info on that key, so the
/// Consumers row of the key can show the source's room.
fn snapshot_sources(env: &Env) -> Value {
    let n = |s: &str| match s {
        "" => Value::Null,
        s => Value::Str(s.into()),
    };
    let rows = env.source_rows();
    let rows = rows.iter().map(|s| {
        let alias = if s.kind == "litellm-key" {
            env.probe
                .gateway_get(&s.reference, "/key/info")
                .and_then(|t| json::parse(&t))
                .map(|v| v.at("info").at("key_alias").clone())
                .filter(|a| a.truthy())
                .map_or_else(String::new, |a| a.text())
        } else {
            String::new()
        };
        Value::obj(vec![
            ("name", Value::Str(s.name.clone())),
            ("kind", Value::Str(s.kind.clone())),
            (
                "reserve",
                s.reserve.trim().parse().map_or(Value::Null, Value::Num),
            ),
            ("parent", n(&s.parent)),
            ("priority", n(&s.priority)),
            ("key", n(&alias)),
        ])
    });
    Value::Arr(rows.collect())
}

/// `gateway [--out FILE]`: one JSON snapshot of who spends on the gateway, read with the viewer
/// key (harnesses.json gateway.reader_key_file): teams and keys with their spend, budget and
/// metadata, the sources file's rows, and the config's aliases and fallbacks. Only named fields are
/// copied (report.rs), so a key's secret and token hash never reach the file. A team or key list
/// that cannot be read leaves the old snapshot and exits 1.
fn gateway(env: &Env, args: &[String]) -> i32 {
    const USAGE: &str = "claude-acct gateway [--out FILE]";
    let out = match args {
        [] => env.probe.cache.join("gateway.json"),
        [flag] if flag == "--out" => return need(USAGE),
        [flag, f, ..] if flag == "--out" => PathBuf::from(f),
        _ => {
            eprintln!("usage: {USAGE}");
            return 2;
        }
    };
    let h = env.probe.harnesses();
    let Some(reader) = reader_key(h.as_ref(), &env.home) else {
        eprintln!(
            "claude-acct: gateway: {} names no gateway.reader_key_file",
            env.probe.harnesses.display()
        );
        return 1;
    };
    let unchanged = |why: &str| {
        eprintln!(
            "claude-acct: gateway: {why}; {} is unchanged",
            out.display()
        );
        1
    };
    let lists = env.probe.gateway_get(&reader, "/team/list").zip(
        env.probe
            .gateway_get(&reader, "/key/list?return_full_object=true&size=100"),
    );
    let Some((teams, keys)) = lists else {
        return unchanged("the team or key list could not be read");
    };
    let (routing, conf) = routing(&env.home);
    let srcs = snapshot_sources(env);
    let (Some(teams), Some(keys)) = (json::parse(&teams), json::parse(&keys)) else {
        return unchanged("the answer was not the expected JSON");
    };
    let url = h
        .map_or(Value::Null, |h| h.at("gateway").at("url").clone())
        .text();
    let at = env.probe.now as f64;
    let snap = match report::gateway_snapshot(&teams, &keys, &srcs, &routing, &url, &conf, at) {
        Ok(s) => s,
        // One page of 100 keys covers the gateway many times over; a second page fails loudly
        // rather than show a Consumers table with keys missing.
        Err(Refused::MoreKeys) => return unchanged("more keys than one page (size=100)"),
        Err(Refused::NotJson) => return unchanged("the answer was not the expected JSON"),
    };
    let body = format!("{}\n", snap.to_pretty());
    let dir = out.parent().unwrap_or(Path::new("."));
    match std::fs::create_dir_all(dir).and_then(|_| replace(&out, body.as_bytes(), 0o600)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("claude-acct: gateway: cannot write {}: {e}", out.display());
            1
        }
    }
}

/// The viewer key's file harnesses.json names (gateway.reader_key_file), a leading `~` read as
/// home; None when it names none.
fn reader_key(h: Option<&Value>, home: &Path) -> Option<String> {
    let reader = h?.at("gateway").at("reader_key_file");
    let reader = reader.truthy().then(|| reader.text())?;
    Some(match reader.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", home.display()),
        None => reader,
    })
}

/// `room --source`'s usage line, shared by `room` and `room_source`.
const ROOM_SOURCE: &str = "claude-acct room --source <name> [--model <gateway model>] [--json]";

/// `room [--json | --source <name> ...]`: where an automatic start may go. Only automatic starts
/// ask this: `cl`, a running session and a hand start are never refused. The verdict is each usage
/// row's `room` object (fetch.rs); report.rs picks the best account whose room is ok and says why
/// when none is. --json prints the same answer for readers, with the sources (fleet-dispatch routes
/// over them) and the fleet sum. Exit 1 when none has room, 2 when none has room and one cannot be
/// read, 3 for a call it does not take.
fn room(env: &Env, args: &[String]) -> i32 {
    let json = match args.first().map(String::as_str) {
        None => false,
        Some("--json") => true,
        Some("--source") => {
            return match args.get(1) {
                None => need(ROOM_SOURCE),
                Some(name) => room_source(env, name, &args[2..]),
            }
        }
        Some(_) => {
            eprintln!("usage: claude-acct room [--json | --source <name> [--model <gateway model>] [--json]]");
            return 3;
        }
    };
    // Only --json has a reader for the sources (all); the sentence is about the accounts alone.
    let Ok(rows) = env.rows(true, json, "") else {
        return 2;
    };
    let now = env.probe.now;
    let pick = report::pick(&rows, now);
    if json {
        match env.over() {
            Ok(over) => line(&report::room_json(&rows, &pick, now, over).to_pretty()),
            Err(e) => {
                eprintln!("claude-acct: {e}");
                return 2;
            }
        }
    } else if pick.name.is_empty() {
        eprintln!("claude-acct: {}", pick.why);
    } else {
        eprintln!("claude-acct: room on {}", pick.line);
        line(&pick.dir);
    }
    match (pick.name.is_empty(), pick.unread) {
        (false, _) => 0,
        (true, true) => 2,
        (true, false) => 1,
    }
}

/// `room --source <name> [--model M] [--json]`: one source's verdict (a Claude account or a row of
/// the sources file) as a sentence, or its row; exit 0 room, 1 refused, 2 unread, 3 no such source.
/// A refused parent says which pool; with --model the model's own route can refuse it too: the
/// deployment window, the window's pace at the source's run_usd and the daily request cap.
fn room_source(env: &Env, name: &str, args: &[String]) -> i32 {
    let (mut json, mut model) = (false, String::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--model" => match it.next() {
                Some(m) => model = m.clone(),
                None => return need(ROOM_SOURCE),
            },
            _ => {
                eprintln!("usage: {ROOM_SOURCE}");
                return 3;
            }
        }
    }
    let src = env.source(name).unwrap_or_default();
    let Ok(rows) = env.rows(true, true, &format!("{name} {}", src.parent)) else {
        return 2;
    };
    let Some(mut row) = rows.into_iter().find(|r| r.at("name").text() == name) else {
        eprintln!(
            "claude-acct: no source '{name}' in {} or {}",
            env.accounts_file.display(),
            env.sources
        );
        return 3;
    };
    report::room_source(
        &mut row,
        &env.probe,
        name,
        &src.kind,
        &src.reference,
        &model,
    );
    if json {
        line(&row.to_json());
    } else {
        line(&report::room_sentence(&row));
    }
    report::room_exit(&row)
}

/// `check usage|pace|underuse [source...]`: one line, exit 1 when it trips, 2 when it cannot
/// judge. `check tokens` is launch.rs's.
fn check(env: &mut Env, what: &str, names: &[String]) -> i32 {
    let (msg, rc) = match what {
        "usage" => {
            // ttl 0: every account is read live, so a read that fails now trips even while an
            // earlier success is still cached (the cache is for starts, not for this judge)
            env.probe.ttl = 0;
            let Ok(rows) = env.rows(true, false, "") else {
                return 2;
            };
            report::check_usage(&rows)
        }
        "pace" => {
            // A source past its line is the room verdict's own words, never a second formula; the
            // Claude accounts are one pool (usage::fleet). report.rs says the rest.
            let rows = env.reader().source_rows().0;
            match sources::alert_ready(env.pace("source.ALERT"), &env.sources, &rows) {
                Ok(warn) => warn.iter().for_each(|w| eprintln!("{w}")),
                Err(why) => {
                    eprintln!("{why}");
                    return 2;
                }
            }
            let (Ok(rows), Ok(over)) = (env.rows(true, true, ""), env.over()) else {
                return 2;
            };
            report::check_pace(&rows, env.probe.now, over)
        }
        "underuse" => {
            const KEYS: [&str; 2] = ["pace.UNDERUSE_HOURS", "pace.UNDERUSE_GAP_PCT"];
            let v = settings_of(&env.lib)
                .map(|s| values(&s, &KEYS))
                .unwrap_or_default();
            let num = |i: usize| v.get(i).and_then(|s| s.trim().parse::<f64>().ok());
            let (Some(hours), Some(gap)) = (num(0), num(1)) else {
                return 2;
            };
            let Ok(rows) = env.rows(true, true, "") else {
                return 2;
            };
            report::check_underuse(&rows, env.probe.now, hours, gap, names)
        }
        _ => {
            eprintln!("usage: claude-acct check usage|pace|underuse|tokens [source...]");
            return 2;
        }
    };
    line(&msg);
    rc
}

/// `models <source>`: the ids a litellm-key source's key may call, one a line, from the
/// gateway's /v1/models (ladder-scout's catalog).
fn models(env: &Env, args: &[String]) -> i32 {
    let Some(name) = args.first() else {
        return need("claude-acct models <source>");
    };
    let Some(src) = env.source(name).filter(|s| s.kind == "litellm-key") else {
        eprintln!(
            "claude-acct: no litellm-key source '{name}' in {}",
            env.sources
        );
        return 3;
    };
    let ids = env
        .probe
        .gateway_get(&src.reference, "/v1/models")
        .and_then(|t| report::model_ids(&t));
    match ids {
        Some(ids) => {
            ids.iter().for_each(|id| line(id));
            0
        }
        None => {
            eprintln!("claude-acct: could not read {name}'s models from the gateway");
            1
        }
    }
}

/// `usage-source <name>`: the usage JSON of one row of the sources file, read here: another host's
/// claude-acct asks the host its row names (host=) this, with CLAUDE_ACCT_HOST set to that host so
/// it reads the row itself (route.rs read_remote). Exit 3 when no row has the name, 1 unread.
fn usage_source(env: &Env, name: &str) -> i32 {
    let r = env.reader();
    let Some(s) = r.source_rows().0.into_iter().find(|s| s.name == name) else {
        eprintln!("claude-acct: no source '{name}' in {}", env.sources);
        return 3;
    };
    match r.fetch_source(&s) {
        Some(t) => {
            line(&t);
            0
        }
        None => 1,
    }
}

/// `cost`: {"<session id>": dollars} for every session with spend over CLAUDE_ACCT_COST_WINDOW
/// (7d). increase(), not the counter's value, so a session resumed in a new process (its counter
/// restarted) still sums its whole spend. Exit 2 when Prometheus cannot be read: no answer is not
/// "spent nothing".
fn cost(env: &Env) -> i32 {
    let window = env_set("CLAUDE_ACCT_COST_WINDOW").unwrap_or_else(|| "7d".into());
    let q = format!("sum by (session_id) (increase(claude_code_cost_usage_USD_total[{window}]))");
    let answer = env.probe.prom_q(&q, None).unwrap_or_default();
    match report::cost(&answer) {
        Some(by_session) => {
            line(&by_session.to_json());
            0
        }
        None => {
            eprintln!("claude-acct: cost: cannot read Prometheus");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn help_and_an_unknown_verb_read_no_setting() {
        assert_eq!(run_args(&["--help"]), 0);
        assert_eq!(run_args(&[]), 0);
        assert_eq!(
            run_args(&["store", "config-dir", "1"]),
            1,
            "the store door is gone"
        );
        assert_eq!(run_args(&["nope"]), 1);
    }

    #[test]
    fn a_weight_that_is_no_number_is_refused_naming_its_key() {
        let mut pace: Vec<String> = ["1", "2", "3", "4", "0.5", "0.2", "30", "100", ""]
            .map(String::from)
            .to_vec();
        let w = weights(&pace).unwrap();
        assert_eq!((w.sonnet, w.haiku, w.active_min), (0.5, 0.2, 30));
        for (i, key) in [
            (4, "MODEL_WEIGHT_SONNET"),
            (5, "MODEL_WEIGHT_HAIKU"),
            (6, "ACTIVE_MIN"),
        ] {
            let keep = std::mem::replace(&mut pace[i], "0,5".into());
            let e = weights(&pace).err().unwrap();
            assert!(e.contains(key) && e.contains("0,5"), "{e}");
            pace[i] = keep;
        }
    }

    #[test]
    fn the_host_name_is_short_and_never_empty() {
        let h = me().unwrap();
        assert!(!h.is_empty() && !h.contains('.'), "{h}");
    }

    #[test]
    fn the_help_names_every_report_verb() {
        for v in VERBS {
            assert!(VERBS_HELP.contains(&format!("claude-acct {v}")), "{v}");
        }
        assert!(VERBS_HELP.is_ascii());
    }

    #[test]
    fn the_reader_key_reads_home_for_a_tilde_and_is_none_when_unnamed() {
        let home = Path::new("/h");
        let h = |v: &str| json::parse(v).unwrap();
        let named = h(r#"{"gateway":{"reader_key_file":"~/.config/k"}}"#);
        assert_eq!(
            reader_key(Some(&named), home).as_deref(),
            Some("/h/.config/k")
        );
        let abs = h(r#"{"gateway":{"reader_key_file":"/etc/k"}}"#);
        assert_eq!(reader_key(Some(&abs), home).as_deref(), Some("/etc/k"));
        assert_eq!(reader_key(Some(&h(r#"{"gateway":{}}"#)), home), None);
        assert_eq!(reader_key(None, home), None);
    }

    #[test]
    fn replace_writes_whole_with_its_mode_and_leaves_no_temp() {
        use std::os::unix::fs::PermissionsExt;
        let s = fleet_base::test_util::Scratch::new("replace");
        let f = s.0.join("claude_acct.prom");
        std::fs::write(&f, "old\n").unwrap();
        replace(&f, b"new\n", 0o644).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "new\n");
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
        let left: Vec<_> = std::fs::read_dir(&s.0).unwrap().collect();
        assert_eq!(left.len(), 1, "only the file itself");
        assert!(replace(&s.0.join("no/such/dir/f"), b"x", 0o644).is_err());
    }
}
