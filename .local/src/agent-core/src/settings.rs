//! The settings layer in Rust, for every caller: bash runs it as `agent-core settings <verb>`, the
//! fleet crate's shepherd, agent-ask, claude-acct and the wake budget call it in process. A
//! setting's metadata is a row of the registry (`SETTINGS_REGISTRY`), its default the conf line,
//! json or yaml path, opts token or row `default` the registry names, and an override from
//! `SETTINGS_OVERRIDES` (`key|value|from|until|by`, a set `until` a window) lays over it: a window in
//! force now, else the standing override, else the default. The writer of the overrides file is the
//! `settings` CLI (its filter is jq); the format is in `.local/src/docs/settings.md`, and
//! tests/unit/settings.bats holds the answers.
//!
//! An error comes back as its words; the caller adds its own name ([`say`]). The rest of the
//! readers, and the writer of the history, are in `ops`.

mod ops;
mod ordered;
pub use ops::{agent_session, live_rows, log, path_of_file, stale, AGENT_ENV};

use crate::{digits, truthy};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where the layer lives and the clock it reads by.
#[derive(Clone, Debug)]
pub struct Paths {
    pub registry: PathBuf,
    pub overrides: PathBuf,
    /// The checkout a registry conf `path` is relative to.
    pub repo: PathBuf,
    pub now: i64,
}

impl Paths {
    /// The layer's resolution: `SETTINGS_REGISTRY` (else `~/.config/agentctl/settings.json`),
    /// `SETTINGS_OVERRIDES` (else the settings store's `overrides`), `SETTINGS_REPO` (else `repo`,
    /// the checkout the caller runs from) and `SETTINGS_NOW`, a test's clock.
    pub fn from_env(repo: &Path) -> Paths {
        let env = crate::paths::env_path;
        Paths {
            registry: env("SETTINGS_REGISTRY")
                .unwrap_or_else(|| crate::session::home().join(".config/agentctl/settings.json")),
            overrides: env("SETTINGS_OVERRIDES")
                .unwrap_or_else(|| crate::store::path("settings").join("overrides")),
            repo: env("SETTINGS_REPO").unwrap_or_else(|| repo.to_path_buf()),
            now: std::env::var("SETTINGS_NOW")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(crate::now),
        }
    }
}

/// The checkout `local` (`<checkout>/.local`, as `fleet::front::local` finds it) belongs to: the
/// `SETTINGS_REPO` default a registry conf `path` is relative to. The real path of its `lib` less two
/// parts, so a `local` whose `lib` links into a checkout (a test sandbox's copy of the binary) still
/// names that checkout; else `local`'s parent.
pub fn checkout(local: &Path) -> PathBuf {
    local
        .join("lib")
        .canonicalize()
        .ok()
        .and_then(|l| l.ancestors().nth(2).map(Path::to_path_buf))
        .unwrap_or_else(|| local.parent().unwrap_or(local).to_path_buf())
}

/// Print each line of a settings error behind the caller's name.
pub fn say(tool: &str, e: &str) {
    for l in e.lines() {
        eprintln!("{tool}: {l}");
    }
}

/// A conf's form past the plain `NAME=value` lines.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Form {
    Json,
    Yaml,
    Opts,
}

#[derive(Default, Debug)]
struct Conf {
    path: String,
    env: String,
    dir: String,
    file: String,
    form: Option<Form>,
    prefix: String,
}

#[derive(Debug)]
struct Row {
    ty: String,
    min: String,
    max: String,
    values: String,
    conf: String,
    default: Option<String>,
    path: String,
    who: String,
    rule: String,
    file: String,
    reason: String,
    /// `raise_needs_end`: a set above the default is a window, never standing ([`Settings::needs_end`]).
    raise_needs_end: bool,
}

/// One live override row of a key: its value and where it came from (`override`, `window <until>`).
type Live = (String, String);

/// The registry, read once.
pub struct Settings {
    paths: Paths,
    keys: Vec<String>,
    rows: HashMap<String, Row>,
    confs: HashMap<String, Conf>,
    /// The registry's `pending` globs: surfaces with no row yet, a list that only shrinks.
    pending: Vec<String>,
    /// The longest window `settings set` takes, as the registry writes it.
    window_max_days: String,
    /// The row every `runner.<id>.ENABLED` with none of its own reads by ([`switch_row`]); None in a
    /// registry with no runner conf.
    switch: Option<Row>,
}

/// The conf group whose every file has an on and off switch with no registry row.
const RUNNER: &str = "runner";

/// What a runner's switch takes.
pub const SWITCH_VALUES: [&str; 2] = ["yes", "no"];

/// The implicit row of a runner's switch: yes or no, anyone's to set, its default the conf's
/// ENABLED line, else yes. A new runner is switchable with nothing added to the registry.
fn switch_row() -> Row {
    Row {
        ty: "enum".into(),
        min: String::new(),
        max: String::new(),
        values: SWITCH_VALUES.join(","),
        conf: RUNNER.into(),
        default: None,
        path: String::new(),
        who: "any".into(),
        rule: "settings-who-any".into(),
        file: String::new(),
        reason: String::new(),
        raise_needs_end: false,
    }
}

/// `runner.<id>.ENABLED` with an id a conf file can be named by.
pub fn is_switch(key: &str) -> bool {
    key.strip_prefix("runner.")
        .and_then(|k| k.strip_suffix(".ENABLED"))
        .is_some_and(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}

/// The registry's `s` def: null empty, an array joined by commas, a string as it is, the rest as JSON.
fn s(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(a)) => a.iter().map(|x| s(Some(x))).collect::<Vec<_>>().join(","),
        Some(x) => x.to_string(),
    }
}

/// awk's `v + 0`: the number its leading numeric prefix reads as, 0 when none.
fn num(v: &str) -> f64 {
    let t = v.trim_start();
    (1..=t.len())
        .rev()
        .filter(|&i| t.is_char_boundary(i))
        .find_map(|i| t[..i].parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// `^-?(0|[1-9][0-9]*)$`: no leading zero, as bash arithmetic reads 08 as a bad octal.
fn int_ok(v: &str) -> bool {
    let d = v.strip_prefix('-').unwrap_or(v);
    digits(d) && (d == "0" || !d.starts_with('0'))
}

/// A Claude model id in full, any one of them, with its context suffix when it has one
/// (`claude-opus-5-5`, `claude-opus-5-5[1m]`). No list of ids: a new model needs no change here.
pub fn model_ok(v: &str) -> bool {
    let id = v.strip_suffix("[1m]").unwrap_or(v);
    id.strip_prefix("claude-").is_some_and(|n| {
        !n.is_empty()
            && n.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
    })
}

/// What a `model` row takes, in words.
pub const MODEL_WORDS: &str = "a full Claude model id, such as claude-opus-5-5";

/// `,values,` holds `,v,`: the membership test the registry's `values` lists were written for.
fn among(values: &str, v: &str) -> bool {
    format!(",{values},").contains(&format!(",{v},"))
}

/// The path of the dot path `p` in `doc`, an array's element taken by its `name`
/// (SETTINGS_JQ_PATH's `path_of`); None when a step before the last is not in `doc`.
fn path_of(doc: &Value, p: &str) -> Option<Vec<Value>> {
    let steps: Vec<&str> = p.split('.').collect();
    let mut q: Vec<Value> = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        match get_path(doc, &q) {
            Some(Value::Array(a)) => {
                let n = a
                    .iter()
                    .position(|e| e.get("name").and_then(Value::as_str) == Some(step))?;
                q.push(Value::from(n));
            }
            Some(Value::Object(o)) if i == steps.len() - 1 || o.contains_key(*step) => {
                q.push(Value::from(*step));
            }
            _ => return None,
        }
    }
    Some(q)
}

fn get_path<'a>(doc: &'a Value, q: &[Value]) -> Option<&'a Value> {
    q.iter().try_fold(doc, |cur, k| match k {
        Value::String(name) => cur.get(name.as_str()),
        Value::Number(n) => cur.get(n.as_u64()? as usize),
        _ => None,
    })
}

/// The value at dot path `name` of `doc` as jq's `tostring` prints it; empty when none.
fn json_default(doc: &Value, name: &str) -> String {
    path_of(doc, name)
        .and_then(|q| get_path(doc, &q))
        .filter(|v| !v.is_null())
        .map(|v| match v {
            Value::String(t) => t.clone(),
            v => v.to_string(),
        })
        .unwrap_or_default()
}

/// A yaml conf as JSON, through python3 and its yaml module (no yaml crate
/// is a dependency of this layer); None, with the one line naming the file and why on stderr.
fn yaml_json(file: &Path) -> Option<Value> {
    const PY: &str = "import json, sys\ntry:\n    import yaml\n    with open(sys.argv[1]) as f:\n        json.dump(yaml.safe_load(f), sys.stdout)\nexcept Exception as e:\n    sys.exit(f\"settings: cannot read the yaml conf {sys.argv[1]}: {e}\")";
    let o = std::process::Command::new("python3")
        .args(["-I", "-c", PY])
        .arg(file)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| serde_json::from_slice(&o.stdout).ok())
        .flatten()
}

/// The value of FILE's first `NAME=` line, the characters of `drop` taken out; None when it has no such line or cannot be read.
fn conf_line(file: &Path, name: &str, drop: &[char]) -> Option<String> {
    let lead = format!("{name}=");
    std::fs::read_to_string(file).ok().and_then(|t| {
        t.lines()
            .find_map(|l| l.strip_prefix(&lead))
            .map(|v| v.replace(drop, ""))
    })
}

/// CONF's ENABLED line's value, quotes and spaces dropped; None when it has no such line.
pub fn conf_enabled_line(conf: &Path) -> Option<String> {
    conf_line(conf, "ENABLED", &['"', '\'', ' '])
}

/// CONF's ENABLED value; empty when it has no such line or cannot be read.
pub fn conf_enabled(conf: &Path) -> String {
    conf_enabled_line(conf).unwrap_or_default()
}

/// Whether CONF leaves its runner on: its ENABLED value, yes when it gives none.
fn conf_switch(conf: &Path) -> String {
    Some(conf_enabled(conf))
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "yes".into())
}

/// A well-formed override row: a namespaced key, a non-empty value, an epoch from, an empty or epoch until.
fn row_shape(k: &str, v: &str, f: &str, u: &str) -> bool {
    let key = k.split_once('.').is_some_and(|(g, rest)| {
        let mut g = g.bytes();
        g.next().is_some_and(|b| b.is_ascii_lowercase())
            && g.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
            && !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    });
    key && !v.is_empty() && digits(f) && (u.is_empty() || digits(u))
}

impl Conf {
    /// One `confs` entry of the registry.
    fn of(c: &Value) -> Conf {
        let form = [
            ("json", Form::Json),
            ("yaml", Form::Yaml),
            ("opts", Form::Opts),
        ]
        .into_iter()
        .find(|(k, _)| truthy(c.get(*k)))
        .map(|(_, f)| f);
        Conf {
            path: s(c.get("path")),
            env: s(c.get("env")),
            dir: s(c.get("dir")),
            file: s(c.get("file")),
            form,
            prefix: s(c.get("prefix")),
        }
    }
}

impl Row {
    /// One `settings` row of the registry.
    fn of(r: &Value) -> Row {
        Row {
            ty: s(r.get("type")),
            min: s(r.get("min")),
            max: s(r.get("max")),
            values: s(r.get("values")),
            conf: s(r.get("conf")),
            default: r
                .as_object()
                .filter(|o| o.contains_key("default"))
                .map(|o| s(o.get("default"))),
            path: s(r.get("path")),
            who: s(r.get("who")),
            rule: s(r.get("rule")),
            file: s(r.get("file")),
            reason: s(r.get("reason")),
            raise_needs_end: r.get("raise_needs_end").and_then(Value::as_bool) == Some(true),
        }
    }
}

impl Settings {
    /// The registry at `paths.registry`, or the line naming it when it cannot be read.
    pub fn load(paths: Paths) -> Result<Settings, String> {
        let bad = || {
            format!(
                "cannot read the settings registry {}",
                paths.registry.display()
            )
        };
        let text = std::fs::read_to_string(&paths.registry).map_err(|_| bad())?;
        let doc: Value = serde_json::from_str(&text).map_err(|_| bad())?;
        let confs: HashMap<String, Conf> = doc
            .get("confs")
            .and_then(Value::as_object)
            .map(|o| o.iter().map(|(n, c)| (n.clone(), Conf::of(c))).collect())
            .unwrap_or_default();
        let mut keys = Vec::new();
        let mut rows = HashMap::new();
        for r in doc
            .get("settings")
            .and_then(Value::as_array)
            .ok_or_else(bad)?
        {
            let key = s(r.get("key"));
            let row = Row::of(r);
            keys.push(key.clone());
            rows.insert(key, row);
        }
        Ok(Settings {
            switch: confs.contains_key(RUNNER).then(switch_row),
            paths,
            keys,
            rows,
            confs,
            pending: doc
                .get("pending")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(|p| s(Some(p))).collect())
                .unwrap_or_default(),
            window_max_days: s(doc.get("window_max_days")),
        })
    }

    /// No registry: every key unknown, for a reader that answers quietly when it cannot be read
    /// (`has` after a failed load).
    pub fn empty(paths: Paths) -> Settings {
        Settings {
            paths,
            keys: Vec::new(),
            rows: HashMap::new(),
            confs: HashMap::new(),
            pending: Vec::new(),
            window_max_days: String::new(),
            switch: None,
        }
    }

    /// `load` at the paths the environment names, `repo` the caller's checkout.
    pub fn from_env(repo: &Path) -> Result<Settings, String> {
        Settings::load(Paths::from_env(repo))
    }

    /// The key's registry row, else the implicit one of a runner's switch. The switch is told by its
    /// shape alone, so an override of it counts where the runner's private conf is not at hand;
    /// [`Settings::has`] is the test that asks for the conf.
    fn row(&self, key: &str) -> Option<&Row> {
        self.rows
            .get(key)
            .or_else(|| self.switch.as_ref().filter(|_| is_switch(key)))
    }

    /// The key reads by the implicit row: a runner's switch the registry does not list.
    fn implicit(&self, key: &str) -> bool {
        !self.rows.contains_key(key) && self.row(key).is_some()
    }

    fn registry(&self) -> String {
        self.paths.registry.display().to_string()
    }

    /// The key's row is a locked one: a safety switch that changes only by a PR to its file.
    pub fn locked(&self, key: &str) -> bool {
        self.row(key).is_some_and(|r| r.ty == "locked")
    }

    /// The key's row is `who: human`.
    pub fn who_human(&self, key: &str) -> bool {
        self.row(key).is_some_and(|r| r.who == "human")
    }

    /// Why a locked key cannot be set, for a message.
    pub fn locked_words(&self, key: &str) -> String {
        let r = self.row(key);
        let or = |v: Option<&String>, d: &str| {
            v.filter(|v| !v.is_empty())
                .cloned()
                .unwrap_or_else(|| d.into())
        };
        format!(
            "{key} is locked: {} It changes only by a PR to {} (rule {})",
            or(r.map(|r| &r.reason), "its row gives no reason"),
            or(r.map(|r| &r.file), "its file"),
            or(r.map(|r| &r.rule), "none"),
        )
    }

    pub fn type_ok(&self, key: &str, v: &str) -> bool {
        let Some(r) = self.row(key) else {
            return false;
        };
        match r.ty.as_str() {
            "int" => int_ok(v),
            "float" => {
                let (i, f) = v.split_once('.').unwrap_or((v, "1"));
                int_ok(i) && digits(f)
            }
            "bool" => v == "true" || v == "false",
            "enum" => !v.is_empty() && among(&r.values, v),
            "model" => model_ok(v),
            "list" => {
                if v.is_empty() || v.contains(['|', '\n']) {
                    return false;
                }
                if r.values.is_empty() {
                    return true;
                }
                // bash's `IFS=, read -ra` drops one trailing empty item and keeps the rest
                let mut items: Vec<&str> = v.split(',').collect();
                if items.last() == Some(&"") {
                    items.pop();
                }
                items.iter().all(|i| among(&r.values, i))
            }
            _ => false,
        }
    }

    pub fn type_words(&self, key: &str) -> String {
        let (ty, values) = self
            .row(key)
            .map_or(("", ""), |r| (r.ty.as_str(), r.values.as_str()));
        let spaced = values.replace(',', ", ");
        match ty {
            "int" => "a whole number".into(),
            "float" => "a number".into(),
            "bool" => "true or false".into(),
            "enum" => format!("one of {spaced}"),
            "model" => MODEL_WORDS.into(),
            "list" if values.is_empty() => "a comma-separated list".into(),
            "list" => format!("a comma-separated list of {spaced}"),
            _ => "a value its registry row cannot type".into(),
        }
    }

    /// Ok when `v` is typed and inside the key's bounds, else why (for a set: a read checks the
    /// type only, so a bound tightened later never stops a reader).
    pub fn check(&self, key: &str, v: &str) -> Result<(), String> {
        let reg = self.registry();
        let Some(r) = self.row(key).filter(|_| self.has(key)) else {
            return Err(format!(
                "'{key}' is not a setting in {reg} (settings lists them)"
            ));
        };
        if !self.type_ok(key, v) {
            return Err(format!("{key} takes {}, not '{v}'", self.type_words(key)));
        }
        if !r.min.is_empty() && num(v) < num(&r.min) {
            return Err(format!(
                "{v} is under {key}'s min of {} (its row in {reg})",
                r.min
            ));
        }
        if !r.max.is_empty() && num(v) > num(&r.max) {
            return Err(format!(
                "{v} is over {key}'s max of {} (its row in {reg})",
                r.max
            ));
        }
        Ok(())
    }

    /// Why a standing set of KEY to V is refused, on a row with `raise_needs_end`: V is above the
    /// default and nothing would end it; None when it may stand.
    pub fn needs_end(&self, key: &str, v: &str) -> Option<String> {
        self.row(key).filter(|r| r.raise_needs_end)?;
        let default = self.default(key);
        // a default that does not read bounds nothing, so any value above 0 needs an end
        (num(v) > num(&default)).then(|| {
            format!("{key} above its default of {default} needs an end, so a forgotten raise stops by itself: add --for 4h or --until <time>")
        })
    }

    pub fn row_ok(&self, k: &str, v: &str, f: &str, u: &str) -> bool {
        row_shape(k, v, f, u) && (self.row(k).is_none() || self.type_ok(k, v))
    }

    /// The live override of each key `filter` names (a group when it ends in a dot), in registry
    /// order and then the runner switches it does not list, by name: a window in force now, else the
    /// standing override. Err is the key of a malformed row.
    fn scan(&self, filter: &str) -> Result<Vec<(String, Live)>, String> {
        let Ok(text) = std::fs::read_to_string(&self.paths.overrides) else {
            return Ok(Vec::new());
        };
        let now = self.paths.now;
        let mut win: HashMap<String, Live> = HashMap::new();
        let mut std: HashMap<String, Live> = HashMap::new();
        for line in text.lines() {
            let mut f = line.splitn(5, '|');
            let (k, v, from, until) = (
                f.next().unwrap_or(""),
                f.next().unwrap_or(""),
                f.next().unwrap_or(""),
                f.next().unwrap_or(""),
            );
            let hit = match filter.strip_suffix('.') {
                Some(_) => k.starts_with(filter),
                None => k == filter,
            };
            // a row of a locked key is no override: a hand-written one must not stop its group
            if !hit || self.locked(k) {
                continue;
            }
            if !self.row_ok(k, v, from, until) {
                return Err(k.to_string());
            }
            if until.is_empty() {
                std.insert(k.into(), (v.into(), "override".into()));
            } else {
                let (a, b) = (from.parse().unwrap_or(i64::MAX), until.parse().unwrap_or(0));
                if a <= now && now < b {
                    win.insert(k.into(), (v.into(), format!("window {until}")));
                }
            }
        }
        let pick = |k: &str| win.get(k).or_else(|| std.get(k)).cloned();
        Ok(if filter.ends_with('.') {
            let mut switches: Vec<&String> = win
                .keys()
                .chain(std.keys())
                .filter(|k| self.implicit(k))
                .collect();
            switches.sort_unstable();
            switches.dedup();
            self.keys
                .iter()
                .chain(switches)
                .filter_map(|k| pick(k).map(|l| (k.clone(), l)))
                .collect()
        } else {
            pick(filter)
                .map(|l| (filter.to_string(), l))
                .into_iter()
                .collect()
        })
    }

    fn bad_row(&self, key: &str) -> String {
        format!(
            "a {key} row in {} is not key|value|from|until|by of its type (settings end {key} drops it, or delete the line)",
            self.paths.overrides.display()
        )
    }

    fn in_force(&self, key: &str) -> Result<Option<Live>, String> {
        self.scan(key)
            .map(|v| v.into_iter().next().map(|(_, l)| l))
            .map_err(|_| self.bad_row(key))
    }

    /// Each `group.*` key with a live override or window in force and its value, in registry
    /// order, a runner switch it does not list last; Err names the file and the key of a malformed
    /// row.
    pub fn overrides(&self, group: &str) -> Result<Vec<(String, String)>, String> {
        self.scan(&format!("{group}."))
            .map(|v| v.into_iter().map(|(k, (val, _))| (k, val)).collect())
            .map_err(|k| self.bad_row(&k))
    }

    /// The value of the override or window in force for a key, None on its default (or for a key
    /// the registry lacks); Err on a malformed row of it.
    pub fn override_of(&self, key: &str) -> Result<Option<String>, String> {
        if self.row(key).is_none() {
            return Ok(None);
        }
        self.in_force(key).map(|l| l.map(|(v, _)| v))
    }

    /// Where the value in force comes from: `default`, `override` or `window <until>`; None for a
    /// key the registry lacks or a malformed row of it.
    pub fn source(&self, key: &str) -> Option<String> {
        self.has(key).then_some(())?;
        match self.in_force(key).ok()? {
            None => Some("default".into()),
            Some((_, src)) => Some(src),
        }
    }

    /// The conf file that holds a key's default (its conf's env names a test's copy); None for a
    /// key whose default is its registry row.
    pub fn conf_file(&self, key: &str) -> Option<String> {
        let r = self.row(key).filter(|r| !r.conf.is_empty())?;
        Some(self.conf_path(&r.conf, key))
    }

    pub fn conf_path(&self, conf: &str, key: &str) -> String {
        let empty = Conf::default();
        let c = self.confs.get(conf).unwrap_or(&empty);
        let env = (!c.env.is_empty())
            .then(|| std::env::var(&c.env).ok().filter(|v| !v.is_empty()))
            .flatten();
        let home = crate::session::home().display().to_string();
        if !c.dir.is_empty() {
            let rest = key.split_once('.').map_or(key, |(_, r)| r);
            let id = rest.rsplit_once('.').map_or(rest, |(id, _)| id);
            let dir = env.unwrap_or_else(|| c.dir.clone());
            let dir = match dir.strip_prefix('~') {
                Some(t) => format!("{home}{t}"),
                None => dir,
            };
            format!("{dir}/{}", c.file.replace("{id}", id))
        } else if let Some(e) = env {
            e
        } else if let Some(t) = c.path.strip_prefix("~/") {
            format!("{home}/{t}")
        } else {
            format!("{}/{}", self.paths.repo.display(), c.path)
        }
    }

    pub fn conf_name(&self, key: &str) -> String {
        let Some(r) = self.row(key).filter(|r| !r.conf.is_empty()) else {
            return String::new();
        };
        if !r.path.is_empty() {
            return r.path.clone();
        }
        self.conf_key(&r.conf, key)
    }

    /// The default as written, unchecked; empty when there is none.
    pub fn default(&self, key: &str) -> String {
        let Some(r) = self.row(key) else {
            return String::new();
        };
        if let Some(d) = &r.default {
            return d.clone();
        }
        let Some(file) = self.conf_file(key) else {
            return String::new();
        };
        let name = self.conf_name(key);
        let form = self.confs.get(&r.conf).and_then(|c| c.form);
        let file = Path::new(&file);
        if self.implicit(key) {
            return conf_switch(file);
        }
        match form {
            Some(Form::Json) => std::fs::read_to_string(file)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .map(|d| json_default(&d, &name))
                .unwrap_or_default(),
            Some(Form::Yaml) => yaml_json(file)
                .map(|d| json_default(&d, &name))
                .unwrap_or_default(),
            Some(Form::Opts) => {
                let (src, opt) = name
                    .rsplit_once('.')
                    .unwrap_or((name.as_str(), name.as_str()));
                let opt = format!("{opt}=");
                std::fs::read_to_string(file)
                    .ok()
                    .and_then(|t| {
                        t.lines().find_map(|l| {
                            let w: Vec<&str> = l.split_whitespace().collect();
                            (w.first() == Some(&src))
                                .then(|| w.iter().skip(3).find_map(|t| t.strip_prefix(&opt)))
                                .flatten()
                                .map(str::to_string)
                        })
                    })
                    .unwrap_or_default()
            }
            None => conf_line(file, &name, &['"', '\'']).unwrap_or_default(),
        }
    }

    /// The value in force, typed; Err names the key and the file when it is not a setting, is
    /// locked, has a malformed override row, or reads as no value of its type. A missing value
    /// never quietly becomes a default.
    pub fn get(&self, key: &str) -> Result<String, String> {
        let Some(r) = self.row(key).filter(|_| self.has(key)) else {
            return Err(format!("{key} is not a setting in {}", self.registry()));
        };
        if self.locked(key) {
            return Err(self.locked_words(key));
        }
        let (v, src) = match self.in_force(key)? {
            Some((v, _)) => (v, self.paths.overrides.display().to_string()),
            None if r.default.is_some() => (self.default(key), self.registry()),
            None => (self.default(key), self.conf_file(key).unwrap_or_default()),
        };
        if !self.type_ok(key, &v) {
            return Err(format!(
                "{key} is not set to {} in {src}",
                self.type_words(key)
            ));
        }
        Ok(v)
    }

    /// `get`, with the `require` verb's second line when it could not read one.
    pub fn require(&self, key: &str) -> Result<String, String> {
        self.get(key)
            .map_err(|e| format!("{e}\nno readable value for {key}"))
    }

    /// `yes`, `no` or `invalid`: CONF's ENABLED line (yes when it has none) under a live override of
    /// runner.ID.ENABLED. The one reading of whether a runner is on.
    pub fn runner_enabled(&self, id: &str, conf: &Path) -> String {
        match self.override_of(&format!("runner.{id}.ENABLED")) {
            Err(_) => "invalid".into(),
            Ok(Some(o)) if !o.is_empty() => o,
            Ok(_) => conf_switch(conf),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx {
        dir: PathBuf,
    }

    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const REGISTRY: &str = r#"{
      "window_max_days": 7,
      "confs": {
        "pace": {"path": "pace.conf"},
        "runner": {"dir": "RUNNERS", "file": "{id}.conf"},
        "classes": {"path": "classes.json", "json": true},
        "source": {"path": "sources", "opts": true},
        "dispatch": {"path": "dispatch.conf", "prefix": "DISPATCH_"}
      },
      "settings": [
        {"key": "pace.WAKE_SETTLE_MIN", "type": "int", "min": 0, "max": 6, "conf": "pace", "who": "human"},
        {"key": "pace.SLACK", "type": "float", "conf": "pace"},
        {"key": "pace.CAP", "type": "int", "default": 10, "raise_needs_end": true},
        {"key": "runner.shepherd.FLEET_SHEPHERD_DEBOUNCE_MIN", "type": "int", "conf": "runner"},
        {"key": "runner.shepherd.ENABLED", "type": "enum", "values": ["yes", "no"], "conf": "runner"},
        {"key": "classes.window_days", "type": "int", "min": 1, "max": 90, "conf": "classes"},
        {"key": "classes.bug.share", "type": "float", "conf": "classes", "path": "classes.bug.share"},
        {"key": "source.codex.reserve", "type": "int", "conf": "source"},
        {"key": "dispatch.MAX_LOAD", "type": "int", "conf": "dispatch"},
        {"key": "source.ALERT", "type": "list", "values": ["a", "b", "c"], "default": "a,b"},
        {"key": "session.IDLE", "type": "int", "default": 60},
        {"key": "safety.SWITCH", "type": "locked", "reason": "It guards the gate.", "file": "x.conf", "rule": "r1"}
      ]
    }"#;

    fn fx(tag: &str, overrides: &str) -> (Fx, Settings) {
        let dir = std::env::temp_dir().join(format!("settings-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("runners")).unwrap();
        let w = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        w(
            "settings.json",
            &REGISTRY.replace("RUNNERS", &dir.join("runners").display().to_string()),
        );
        w("pace.conf", "# why\nWAKE_SETTLE_MIN=3\nSLACK=\"0.5\"\n");
        w(
            "runners/shepherd.conf",
            "FLEET_SHEPHERD_DEBOUNCE_MIN=30\nENABLED='no '\n",
        );
        w(
            "classes.json",
            r#"{"window_days": 14, "classes": [{"name": "bug", "share": 0.25}]}"#,
        );
        w("sources", "codex host x reserve=7 cap=3\nclaude host y\n");
        w("dispatch.conf", "DISPATCH_MAX_LOAD=24\n");
        w("overrides", overrides);
        let paths = Paths {
            registry: dir.join("settings.json"),
            overrides: dir.join("overrides"),
            repo: dir.clone(),
            now: 1000,
        };
        let s = Settings::load(paths).unwrap();
        (Fx { dir }, s)
    }

    #[test]
    fn checkout_follows_a_lib_that_links_into_a_checkout() {
        let root = std::env::temp_dir().join(format!("settings-lib-{}", std::process::id()));
        let _f = Fx { dir: root.clone() };
        let repo = root.join("dotfiles");
        std::fs::create_dir_all(repo.join(".local/lib")).unwrap();
        let sandbox = root.join("sandbox");
        std::fs::create_dir_all(&sandbox).unwrap();
        std::os::unix::fs::symlink(repo.join(".local/lib"), sandbox.join("lib")).unwrap();
        let want = repo.canonicalize().unwrap();
        assert_eq!(checkout(&sandbox), want);
        assert_eq!(checkout(&repo.join(".local")), want);
        assert_eq!(checkout(&root.join("none/.local")), root.join("none"));
    }

    #[test]
    fn each_conf_form_reads_its_default() {
        let (_f, s) = fx("forms", "");
        assert_eq!(s.get("pace.WAKE_SETTLE_MIN").unwrap(), "3");
        assert_eq!(s.get("pace.SLACK").unwrap(), "0.5");
        assert_eq!(
            s.get("runner.shepherd.FLEET_SHEPHERD_DEBOUNCE_MIN")
                .unwrap(),
            "30"
        );
        assert_eq!(s.get("classes.window_days").unwrap(), "14");
        assert_eq!(s.get("classes.bug.share").unwrap(), "0.25");
        assert_eq!(s.get("source.codex.reserve").unwrap(), "7");
        assert_eq!(s.get("dispatch.MAX_LOAD").unwrap(), "24");
        assert_eq!(s.get("source.ALERT").unwrap(), "a,b");
        assert_eq!(s.get("session.IDLE").unwrap(), "60");
        assert_eq!(s.source("pace.WAKE_SETTLE_MIN").as_deref(), Some("default"));
    }

    #[test]
    fn a_window_beats_the_standing_override_and_an_ended_one_falls_back() {
        let (_f, s) = fx(
            "layers",
            "pace.WAKE_SETTLE_MIN|5|1||me\npace.WAKE_SETTLE_MIN|1|900|1100|me\nsource.ALERT|c|1|999|me\n",
        );
        assert_eq!(s.get("pace.WAKE_SETTLE_MIN").unwrap(), "1");
        assert_eq!(
            s.source("pace.WAKE_SETTLE_MIN").as_deref(),
            Some("window 1100")
        );
        assert_eq!(s.get("source.ALERT").unwrap(), "a,b");
        assert_eq!(
            s.overrides("pace").unwrap(),
            vec![("pace.WAKE_SETTLE_MIN".into(), "1".into())]
        );
        assert_eq!(s.override_of("source.ALERT").unwrap(), None);
    }

    #[test]
    fn a_bad_value_or_row_is_refused_naming_its_file() {
        let (f, s) = fx("bad", "pace.WAKE_SETTLE_MIN|08|1||me\n");
        let e = s.get("pace.WAKE_SETTLE_MIN").unwrap_err();
        assert!(
            e.starts_with("a pace.WAKE_SETTLE_MIN row in ") && e.contains("settings end"),
            "{e}"
        );
        assert!(s.overrides("pace").is_err());
        assert_eq!(s.source("pace.WAKE_SETTLE_MIN"), None);
        let e = s.require("pace.WAKE_SETTLE_MIN").unwrap_err();
        assert!(
            e.ends_with("\nno readable value for pace.WAKE_SETTLE_MIN"),
            "{e}"
        );
        std::fs::write(f.dir.join("overrides"), "").unwrap();
        std::fs::write(f.dir.join("pace.conf"), "WAKE_SETTLE_MIN=1.5\n").unwrap();
        let e = s.get("pace.WAKE_SETTLE_MIN").unwrap_err();
        assert_eq!(
            e,
            format!(
                "pace.WAKE_SETTLE_MIN is not set to a whole number in {}/pace.conf",
                f.dir.display()
            )
        );
        assert!(s
            .get("nope.KEY")
            .unwrap_err()
            .contains("is not a setting in"));
        assert_eq!(
            s.get("safety.SWITCH").unwrap_err(),
            "safety.SWITCH is locked: It guards the gate. It changes only by a PR to x.conf (rule r1)"
        );
    }

    #[test]
    fn a_row_of_a_locked_key_stops_nothing() {
        let (_f, s) = fx(
            "locked",
            "safety.SWITCH|garbage|x||me\npace.WAKE_SETTLE_MIN|2|1||me\n",
        );
        assert_eq!(s.overrides("pace").unwrap().len(), 1);
        assert_eq!(s.get("pace.WAKE_SETTLE_MIN").unwrap(), "2");
    }

    #[test]
    fn check_holds_types_bounds_and_the_class_pair() {
        let (_f, s) = fx("check", "");
        assert!(s.check("pace.WAKE_SETTLE_MIN", "6").is_ok());
        assert_eq!(
            s.check("pace.WAKE_SETTLE_MIN", "7").unwrap_err(),
            format!(
                "7 is over pace.WAKE_SETTLE_MIN's max of 6 (its row in {})",
                s.registry()
            )
        );
        assert_eq!(
            s.check("pace.WAKE_SETTLE_MIN", "x").unwrap_err(),
            "pace.WAKE_SETTLE_MIN takes a whole number, not 'x'"
        );
        assert!(s.check("pace.SLACK", "-0.5").is_ok());
        assert!(s.check("pace.SLACK", "1.").is_err());
        assert!(s.check("source.ALERT", "a,c,").is_ok());
        assert!(s.check("source.ALERT", "a,,c").is_err());
        assert_eq!(
            s.check("source.ALERT", "d").unwrap_err(),
            "source.ALERT takes a comma-separated list of a, b, c, not 'd'"
        );
        assert_eq!(
            s.check("runner.shepherd.ENABLED", "maybe").unwrap_err(),
            "runner.shepherd.ENABLED takes one of yes, no, not 'maybe'"
        );
        assert!(s
            .check("nope.KEY", "1")
            .unwrap_err()
            .starts_with("'nope.KEY' is not a setting in "));
        assert!(s.who_human("pace.WAKE_SETTLE_MIN") && !s.who_human("pace.SLACK"));
        assert!(s.locked("safety.SWITCH") && !s.locked("pace.SLACK"));
    }

    #[test]
    fn a_model_id_is_any_full_claude_id() {
        for v in [
            "claude-opus-5-5",
            "claude-sonnet-5-6",
            "claude-next-7.1",
            "claude-haiku-4-5-20251001",
            "claude-opus-5-5[1m]",
        ] {
            assert!(model_ok(v), "{v}");
        }
        for v in [
            "",
            "opus",
            "claude-",
            "claude-opus 5",
            "claude-x;id",
            "Claude-opus",
            "claude-a[2m]",
        ] {
            assert!(!model_ok(v), "{v}");
        }
    }

    #[test]
    fn a_runner_is_on_by_its_override_then_its_conf_then_yes() {
        let (f, s) = fx("runner", "");
        let conf = f.dir.join("runners/shepherd.conf");
        assert_eq!(s.runner_enabled("shepherd", &conf), "no");
        assert_eq!(
            s.runner_enabled("shepherd", &f.dir.join("none.conf")),
            "yes"
        );
        std::fs::write(
            f.dir.join("overrides"),
            "runner.shepherd.ENABLED|yes|1||me\n",
        )
        .unwrap();
        assert_eq!(s.runner_enabled("shepherd", &conf), "yes");
        std::fs::write(
            f.dir.join("overrides"),
            "runner.shepherd.ENABLED|maybe|1||me\n",
        )
        .unwrap();
        assert_eq!(s.runner_enabled("shepherd", &conf), "invalid");
    }

    #[test]
    fn a_confs_enabled_line_is_read_bare_and_a_missing_one_is_none() {
        let (f, _s) = fx("enabled", "");
        let off = f.dir.join("runners/shepherd.conf");
        assert_eq!(conf_enabled_line(&off).as_deref(), Some("no"));
        assert_eq!(conf_enabled_line(&f.dir.join("pace.conf")), None);
        assert_eq!(conf_enabled(&f.dir.join("none")), "");
    }

    #[test]
    fn a_runner_with_a_conf_and_no_row_has_a_switch() {
        const KEY: &str = "runner.kick.ENABLED";
        let (f, s) = fx("switch", "");
        let conf = f.dir.join("runners/kick.conf");
        let put = |n: &str, t: &str| std::fs::write(f.dir.join(n), t).unwrap();
        // no conf: a typo, refused by a read and a set
        assert!(!s.has(KEY));
        assert!(s.get(KEY).unwrap_err().contains("is not a setting in"));
        assert!(s.check(KEY, "no").unwrap_err().contains("is not a setting"));
        put("runners/kick.conf", "KIND=oneshot\n");
        assert!(s.has(KEY) && !s.has("runner.kick.OTHER") && !s.has_row(KEY));
        assert_eq!(s.get(KEY).unwrap(), "yes");
        assert_eq!(s.source(KEY).as_deref(), Some("default"));
        assert!(s.check(KEY, "no").is_ok());
        assert_eq!(
            s.check(KEY, "maybe").unwrap_err(),
            "runner.kick.ENABLED takes one of yes, no, not 'maybe'"
        );
        assert_eq!(s.refusal(KEY, "hand"), None);
        assert!(!s.keys("runner").contains(&KEY));
        put("runners/kick.conf", "ENABLED='no '\n");
        assert_eq!(s.get(KEY).unwrap(), "no");
        assert_eq!(s.default_text(KEY), "no");

        // its override counts, listed after the registry's own keys
        put(
            "overrides",
            "runner.kick.ENABLED|yes|1||me\nrunner.shepherd.ENABLED|yes|1||me\n",
        );
        assert_eq!(s.get(KEY).unwrap(), "yes");
        assert_eq!(s.source(KEY).as_deref(), Some("override"));
        assert_eq!(s.runner_enabled("kick", &conf), "yes");
        assert_eq!(
            s.overrides("runner").unwrap(),
            vec![
                ("runner.shepherd.ENABLED".into(), "yes".into()),
                (KEY.into(), "yes".into())
            ]
        );
        put("overrides", "runner.kick.ENABLED|maybe|1||me\n");
        assert_eq!(s.runner_enabled("kick", &conf), "invalid");

        // the runner retired: its override is an orphan, and one with no conf at hand still counts
        let row = "runner.kick.ENABLED|no|1||me\n";
        put("overrides", row);
        assert_eq!(s.orphans(row, 1000.0), "");
        std::fs::remove_file(&conf).unwrap();
        assert_eq!(s.orphans(row, 1000.0), "runner.kick.ENABLED|no|1|\n");
        assert_eq!(s.runner_enabled("kick", &conf), "no");
    }

    #[test]
    fn a_raise_above_the_default_needs_an_end_only_where_the_row_says_so() {
        let (_f, s) = fx("raise", "");
        let why = s.needs_end("pace.CAP", "11").unwrap();
        assert!(
            why.contains("default of 10") && why.contains("--for"),
            "{why}"
        );
        for (key, v) in [
            ("pace.CAP", "10"),
            ("pace.CAP", "0"),
            ("pace.SLACK", "99"),
            ("no.KEY", "9"),
        ] {
            assert_eq!(s.needs_end(key, v), None, "{key} {v}");
        }
    }

    #[test]
    fn a_missing_registry_is_named() {
        let p = Paths {
            registry: PathBuf::from("/nonexistent/settings.json"),
            overrides: PathBuf::from("/nonexistent/o"),
            repo: PathBuf::from("/"),
            now: 0,
        };
        assert_eq!(
            Settings::load(p).err().unwrap(),
            "cannot read the settings registry /nonexistent/settings.json"
        );
    }
}
