//! The rest of the settings layer's readers, and its writer of a record (the history): the body of
//! each `agent-core settings <verb>`, whose every answer
//! tests/fixtures/settings-answers.jsonl holds.

use super::ordered::Doc;
use super::{conf_line, num, path_of, Conf, Form, Paths, Settings};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Set by `kblab` to `agent_session`'s answer. Its rows run on the hub's runner, which marks them
/// audited and drops the session's ids; without this, `settings` takes an agent's run for the human
/// on agent-web (ar-11144).
pub const KBLAB_SESSION_ENV: &str = "KBLAB_AGENT_SESSION";

/// The env a session's harness sets in its shell, one place for every CLI: Claude Code, Codex,
/// Gemini, opencode, and a dispatched queue item; and what `kblab` carries of them. Any one of them
/// set makes the run an agent session's (`agent-core settings shell` prints it as SETTINGS_AGENT_ENV).
pub const AGENT_ENV: &[&str] = &[
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDECODE",
    "CODEX_THREAD_ID",
    "GEMINI_CLI",
    "OPENCODE",
    "AGENT_QUEUE_ITEM",
    KBLAB_SESSION_ENV,
];

/// `NAME=value` of the first AGENT_ENV variable set in this run; None for a hand run, or a unit's.
pub fn agent_session() -> Option<String> {
    AGENT_ENV.iter().find_map(|v| {
        std::env::var(v)
            .ok()
            .filter(|x| !x.is_empty())
            .map(|x| format!("{v}={x}"))
    })
}

/// What `kblab` puts in KBLAB_SESSION_ENV: this session by its own id, else the one a kblab above
/// carried here, else `agent_session`'s flag. The id comes first, since a session can inherit the
/// variable from the session that started it, and its acts are its own (ar-11178).
pub fn session_to_carry() -> Option<String> {
    carry_from(|v| std::env::var(v).ok())
}

fn carry_from(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    let set = |v: &str| env(v).filter(|x| !x.is_empty());
    let named = |v: &&str| set(v).map(|x| format!("{v}={x}"));
    AGENT_ENV
        .iter()
        .filter(|v| names_an_id(v))
        .find_map(named)
        .or_else(|| set(KBLAB_SESSION_ENV))
        .or_else(|| AGENT_ENV.iter().find_map(named))
}

/// Whether an AGENT_ENV variable holds a session's id, not a flag (`CLAUDECODE=1`).
fn names_an_id(v: &str) -> bool {
    v.ends_with("_ID") || v.ends_with("_ITEM")
}

/// Who `kblab` ran this for, when an agent session ran it (KBLAB_SESSION_ENV): what records the
/// session as an author.
pub fn carried_session() -> Option<String> {
    std::env::var(KBLAB_SESSION_ENV)
        .ok()
        .filter(|v| !v.is_empty())
        .map(|v| session_name(&v).to_string())
}

/// The id in an `agent_session` answer, or the variable's name when it holds only a flag
/// (`CLAUDECODE=1`). Never empty for a value that is not, since an empty one reads as the human.
fn session_name(v: &str) -> &str {
    match v.split_once('=') {
        Some((k, id)) if !id.is_empty() && names_an_id(k) => id,
        Some((k, _)) if !k.is_empty() => k,
        _ => v,
    }
}

impl Paths {
    /// The overrides file's dir as bash spells it: `${SETTINGS_OVERRIDES%/*}`, `.` with no slash.
    fn dir(&self) -> String {
        let o = self.overrides.display().to_string();
        o.rfind('/')
            .map_or_else(|| ".".into(), |i| o[..i].to_string())
    }

    /// SETTINGS_HISTORY, else `history.jsonl` beside the overrides: the record `settings history` reads.
    pub fn history(&self) -> PathBuf {
        crate::paths::env_path("SETTINGS_HISTORY")
            .unwrap_or_else(|| PathBuf::from(format!("{}/history.jsonl", self.dir())))
    }
}

/// awk's records of a text: its lines, a carriage return kept, the last one without its newline too.
fn records(text: &str) -> std::str::Split<'_, char> {
    text.strip_suffix('\n').unwrap_or(text).split('\n')
}

/// awk's view of a `|` row: its fields, none for a blank line.
fn fields(line: &str) -> Vec<&str> {
    if line.is_empty() {
        Vec::new()
    } else {
        line.split('|').collect()
    }
}

/// The input's lines less blank ones and windows ended by `now`: what `settings` lists and what
/// the `settings` CLI keeps when it writes. A malformed row is kept, so it still stops its readers.
pub fn live_rows(text: &str, now: f64) -> String {
    let mut out = String::new();
    for l in records(text) {
        let f = fields(l);
        let ended = f.get(3).is_some_and(|u| crate::digits(u) && num(u) <= now);
        if !f.is_empty() && !ended {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

/// One `key|value|since|days` line for each standing override older than `max` days.
pub fn stale(text: &str, now: f64, max: f64) -> String {
    let mut out = String::new();
    for l in records(text) {
        let f = fields(l);
        let at = |i: usize| f.get(i).copied().unwrap_or("");
        if !f.is_empty()
            && at(3).is_empty()
            && crate::digits(at(2))
            && now - num(at(2)) > max * 86400.0
        {
            let days = ((now - num(at(2))) / 86400.0).trunc();
            out.push_str(&format!("{}|{}|{}|{days}\n", at(0), at(1), at(2)));
        }
    }
    out
}

/// A string as a JSON string, for a record written in its own key order.
fn js(s: &str) -> String {
    Value::from(s).to_string()
}

/// `tonumber` of a non-empty field, else null.
fn jn(s: &str) -> Result<String, String> {
    if s.is_empty() {
        return Ok("null".into());
    }
    s.parse::<serde_json::Number>()
        .map(|n| n.to_string())
        .map_err(|_| format!("'{s}' is not a number for the settings history"))
}

fn append(file: &Path, line: &str) -> Result<(), String> {
    use std::io::Write;
    if let Some(d) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| format!("cannot make {}: {e}", d.display()))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()))
        .map_err(|e| format!("cannot append to {}: {e}", file.display()))
}

/// One line appended to the history, the record `settings history` reads: OP is set, end or refused;
/// an empty VALUE, FROM or UNTIL is null.
pub fn log(
    paths: &Paths,
    op: &str,
    key: &str,
    value: &str,
    from: &str,
    until: &str,
    by: &str,
) -> Result<(), String> {
    let value = if value.is_empty() {
        "null".into()
    } else {
        js(value)
    };
    let line = format!(
        "{{\"at\":{},\"op\":{},\"key\":{},\"value\":{value},\"from\":{},\"until\":{},\"by\":{}}}",
        paths.now,
        js(op),
        js(key),
        jn(from)?,
        jn(until)?,
        js(by)
    );
    append(&paths.history(), &line)
}

/// The path array of dot path `p` in the JSON file, compact (`null` when a step before the last is
/// not in it): what `settings promote` edits. Err when the file is not JSON.
pub fn path_of_file(file: &Path, p: &str) -> Result<String, String> {
    let (_, doc) = read_json(file)?;
    Ok(path_of(&doc, p).map_or_else(|| "null".into(), |q| Value::from(q).to_string()))
}

/// The file's text, read once (a FILE may be a pipe), and its JSON.
fn read_json(file: &Path) -> Result<(String, Value), String> {
    let t = std::fs::read_to_string(file)
        .map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let doc =
        serde_json::from_str(&t).map_err(|e| format!("{} is not JSON: {e}", file.display()))?;
    Ok((t, doc))
}

/// Set `v` at path `q` of `doc`, as jq's setpath does for a path `path_of` found.
fn set_path(doc: &mut Value, q: &[Value], v: Value) {
    let Some((last, head)) = q.split_last() else {
        *doc = v;
        return;
    };
    let mut cur = doc;
    for k in head {
        let next = match k {
            Value::String(n) => cur.get_mut(n.as_str()),
            Value::Number(n) => n.as_u64().and_then(|i| cur.get_mut(i as usize)),
            _ => None,
        };
        let Some(n) = next else { return };
        cur = n;
    }
    match (cur, last) {
        (Value::Object(o), Value::String(n)) => {
            o.insert(n.clone(), v);
        }
        (Value::Array(a), Value::Number(n)) => {
            if let Some(slot) = n.as_u64().and_then(|i| a.get_mut(i as usize)) {
                *slot = v;
            }
        }
        _ => {}
    }
}

/// Days since 1970-01-01 of a civil date (the civil-from-days inverse), truncating toward zero as
/// awk's int() does.
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    (y / 400) * 146097 + (y % 400) * 365 + (y % 400) / 4 - (y % 400) / 100
        + (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5
        + d
        - 1
        - 719468
}

/// A burn-down bar, `<base> -<n>/week from <YYYY-MM-DD>`, stepped to `today` (days since 1970):
/// <base> less <n> for each whole week since the date, never below 0; any other value as it is.
fn bar(v: &str, today: i64) -> String {
    let w: Vec<&str> = v.split(' ').collect();
    let date: Vec<&str> = w.get(3).map_or_else(Vec::new, |d| d.split('-').collect());
    let step = w
        .get(1)
        .and_then(|s| s.strip_prefix('-'))
        .and_then(|s| s.strip_suffix("/week"));
    let shaped = w.len() == 4
        && crate::digits(w[0])
        && step.is_some_and(crate::digits)
        && w[2] == "from"
        && date.len() == 3
        && [4, 2, 2]
            .iter()
            .zip(&date)
            .all(|(n, p)| p.len() == *n && crate::digits(p));
    if !shaped {
        return v.to_string();
    }
    let n = |s: &str| s.parse::<i64>().unwrap_or(0);
    let weeks = (today - days(n(date[0]), n(date[1]), n(date[2]))) / 7;
    (n(w[0]) - weeks.max(0) * n(step.unwrap_or("0")))
        .max(0)
        .to_string()
}

impl Settings {
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// `key` is a setting: the registry has a row for it, or it is the switch of a runner whose conf
    /// is there.
    pub fn has(&self, key: &str) -> bool {
        self.rows.contains_key(key)
            || self.implicit(key) && Path::new(&self.conf_path(super::RUNNER, key)).is_file()
    }

    /// Every registry key (of `group`, the part before the first dot, when it is set), in its order.
    pub fn keys(&self, group: &str) -> Vec<&str> {
        self.keys
            .iter()
            .map(String::as_str)
            .filter(|k| group.is_empty() || k.split('.').next() == Some(group))
            .collect()
    }

    /// The conf env names the registry gives, which a caller's shell must export for a read to see.
    pub fn conf_envs(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .confs
            .values()
            .map(|c| c.env.as_str())
            .filter(|e| !e.is_empty())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// The longest window `settings set` takes, as the registry writes it.
    pub fn window_max_days(&self) -> &str {
        &self.window_max_days
    }

    /// Why ACTOR (agent-web or hand) may not set or end KEY; None when it may. A locked key is
    /// refused to everyone, a who: human key to an agent session (settings.md, "Who may set a key").
    pub fn refusal(&self, key: &str, actor: &str) -> Option<String> {
        let r = self.row(key)?;
        // gate: settings-authority
        if self.locked(key) {
            return Some(self.locked_words(key));
        }
        if r.who != "human" || actor == "agent-web" {
            return None;
        }
        let session = agent_session()?;
        let rule = if r.rule.is_empty() {
            "settings-who-human"
        } else {
            &r.rule
        };
        Some(format!("{key} is who: human, and this is an agent session ({session}): the human sets it on agent-web's Settings page; ask with agent-ask post (rule {rule})"))
    }

    /// A registry row is NAME or under NAME.
    pub fn has_row(&self, name: &str) -> bool {
        !name.is_empty()
            && self
                .keys
                .iter()
                .any(|k| k == name || k.strip_prefix(name).is_some_and(|t| t.starts_with('.')))
    }

    /// The registry speaks for NAME: a row of it or under it, or a `pending` glob (`*` any run).
    pub fn covers(&self, name: &str) -> bool {
        self.has_row(name) || self.pending.iter().any(|g| glob(g, name))
    }

    /// KEY's name in registry conf CONF: the key after its group (after its id, for a conf with a
    /// dir), behind the conf's prefix.
    pub fn conf_key(&self, conf: &str, key: &str) -> String {
        let c = self.confs.get(conf);
        let name = if c.is_some_and(|c| !c.dir.is_empty()) {
            key.rsplit_once('.').map_or(key, |(_, n)| n)
        } else {
            key.split_once('.').map_or(key, |(_, n)| n)
        };
        format!("{}{name}", c.map_or("", |c| c.prefix.as_str()))
    }

    /// The default as the old bash reader printed it: a plain conf line's value ends in a newline.
    pub fn default_text(&self, key: &str) -> String {
        let plain = self
            .rows
            .get(key)
            .filter(|r| r.default.is_none())
            .and_then(|r| {
                let form = self.confs.get(&r.conf).and_then(|c| c.form);
                let file = self.conf_file(key)?;
                form.is_none()
                    .then(|| conf_line(Path::new(&file), &self.conf_name(key), &['"', '\'']))?
            });
        match plain {
            Some(v) => format!("{v}\n"),
            None => self.default(key),
        }
    }

    /// The comment block directly above KEY's line in its conf, each leading `# ` dropped; None when
    /// there is none (a registry row's own default, a json or yaml conf, no comment).
    pub fn why(&self, key: &str) -> Option<String> {
        let r = self.row(key)?;
        let file = self.conf_file(key).filter(|f| !f.is_empty())?;
        let text = std::fs::read_to_string(&file).ok()?;
        let mut name = self.conf_name(key);
        let opts = match self.confs.get(&r.conf).and_then(|c| c.form) {
            Some(Form::Json | Form::Yaml) => return None,
            Some(Form::Opts) => {
                name = name
                    .rsplit_once('.')
                    .map_or(name.clone(), |(s, _)| s.to_string());
                true
            }
            None => false,
        };
        let lead = format!("{name}=");
        let mut b = String::new();
        for l in records(&text) {
            let t = l.trim_start_matches([' ', '\t']);
            if let Some(c) = t.strip_prefix('#') {
                b.push_str(c.strip_prefix(' ').unwrap_or(c));
                b.push('\n');
                continue;
            }
            let hit = if opts {
                l.split_whitespace().next() == Some(name.as_str())
            } else {
                l.starts_with(&lead)
            };
            if hit {
                return (!b.is_empty()).then_some(b);
            }
            b.clear();
        }
        None
    }

    /// FILE, a json conf, with the live overrides of its GROUP.* keys laid on, compact on one line
    /// in FILE's key order: each value as its type (a bool or a number as JSON, the rest a string), a
    /// later row's path found in the document the earlier ones made. Err on a malformed row of one or
    /// when FILE is not JSON.
    pub fn json_overlay(&self, group: &str, file: &Path) -> Result<String, String> {
        let rows = self.overrides(group)?;
        let (text, mut doc) = read_json(file)?;
        let mut out: Doc = serde_json::from_str(&text)
            .map_err(|e| format!("{} is not JSON: {e}", file.display()))?;
        for (k, v) in rows {
            let Some(q) = path_of(&doc, &self.conf_name(&k)) else {
                continue;
            };
            let typed = matches!(
                self.row(&k).map(|r| r.ty.as_str()),
                Some("bool" | "int" | "float")
            );
            let val = if typed {
                serde_json::from_str(&v).map_err(|e| format!("{k} {v} is not JSON: {e}"))?
            } else {
                Value::from(v)
            };
            out.set(&q, &val);
            set_path(&mut doc, &q, val);
        }
        serde_json::to_string(&out)
            .map(|t| t + "\n")
            .map_err(|e| e.to_string())
    }

    /// FILE's bare `name=value` lines (the KPI bars), each value replaced by the live override of
    /// its kpi.<name> row, a burn-down bar stepped to today; nothing for an unreadable FILE.
    pub fn kpi_lines(&self, file: &Path) -> Result<String, String> {
        let ov = self.overrides("kpi")?;
        let today = self.paths.now / 86400;
        let Ok(text) = std::fs::read_to_string(file) else {
            return Ok(String::new());
        };
        let mut out = String::new();
        for l in records(&text) {
            let Some((k, v)) = l.split_once('=') else {
                continue;
            };
            if k.is_empty()
                || !k
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                continue;
            }
            let o = ov
                .iter()
                .find(|(key, _)| key.strip_prefix("kpi.") == Some(k));
            let v = o.map_or_else(|| bar(v, today), |(_, val)| val.clone());
            out.push_str(&format!("{k}={v}\n"));
        }
        Ok(out)
    }

    /// One `key|value|from|until` line for each live override row whose key is no setting (`has`).
    pub fn orphans(&self, text: &str, now: f64) -> String {
        let mut out = String::new();
        for l in live_rows(text, now).lines() {
            let mut f = l.splitn(5, '|');
            let mut at = || f.next().unwrap_or("");
            let (k, v, from, until) = (at(), at(), at(), at());
            if !k.is_empty() && !self.has(k) {
                out.push_str(&format!("{k}|{v}|{from}|{until}\n"));
            }
        }
        out
    }

    /// deny or off, for hook.NAME.MODE: a hook with no row, a locked row or an unreadable
    /// value runs as deny, so a hook never relaxes by accident.
    pub fn hook_mode(&self, name: &str) -> &'static str {
        let key = format!("hook.{name}.MODE");
        match self.get(&key).as_deref() {
            Ok("off") => "off",
            _ => "deny",
        }
    }

    /// One field of KEY's row as the registry holds it (`type`, `min`, `max`, `values`,
    /// `conf`, `who`, `rule`, `file`, `reason`, `path`); None for a key or field it lacks.
    pub fn meta(&self, key: &str, field: &str) -> Option<String> {
        let r = self.row(key)?;
        Some(
            match field {
                "type" => &r.ty,
                "min" => &r.min,
                "max" => &r.max,
                "values" => &r.values,
                "conf" => &r.conf,
                "who" => &r.who,
                "rule" => &r.rule,
                "file" => &r.file,
                "reason" => &r.reason,
                "path" => &r.path,
                _ => return None,
            }
            .clone(),
        )
    }

    /// One field of registry conf CONF (`form`: json, yaml, opts or empty; `dir`, `env`, `path`,
    /// `file`, `prefix`); empty for a conf it lacks.
    pub fn conf_meta(&self, conf: &str, field: &str) -> Option<String> {
        let empty = Conf::default();
        let c = self.confs.get(conf).unwrap_or(&empty);
        Some(match field {
            "form" => match c.form {
                Some(Form::Json) => "json".into(),
                Some(Form::Yaml) => "yaml".into(),
                Some(Form::Opts) => "opts".into(),
                None => String::new(),
            },
            "dir" => c.dir.clone(),
            "env" => c.env.clone(),
            "path" => c.path.clone(),
            "file" => c.file.clone(),
            "prefix" => c.prefix.clone(),
            _ => return None,
        })
    }

    /// KEY's bounds or values, for the `settings` list.
    pub fn range_words(&self, key: &str) -> String {
        let Some(r) = self.row(key) else {
            return String::new();
        };
        let any = |v: &str| {
            if v.is_empty() {
                "any".to_string()
            } else {
                v.to_string()
            }
        };
        match r.ty.as_str() {
            "int" | "float" if !(r.min.is_empty() && r.max.is_empty()) => {
                format!("{} to {}", any(&r.min), any(&r.max))
            }
            "locked" => format!("PR to {}", r.file),
            "bool" => "true, false".into(),
            "enum" | "list" => r.values.replace(',', ", "),
            _ => String::new(),
        }
    }

    /// One `settings` list line, its fields US-separated: key, value, source, default, why (with
    /// `why`; each newline an RS) and range; false when the value is unreadable. A locked row has no
    /// value: it is shown, with its reason and file, never read. Each unreadable value says why on
    /// stderr behind `tool`.
    pub fn list_line(&self, key: &str, why: bool, tool: &str) -> (String, bool) {
        const US: char = '\x1f';
        let range = self.range_words(key);
        if self.locked(key) {
            return (format!("{key}{US}{US}locked{US}{US}{US}{range}"), true);
        }
        let v = self.get(key).unwrap_or_else(|e| {
            super::say(tool, &e);
            String::new()
        });
        let src = self.source(key).unwrap_or_else(|| "malformed".into());
        let d = self.default(key);
        let w = if why {
            self.why(key).unwrap_or_default()
        } else {
            String::new()
        };
        let w = w.trim_end_matches('\n').replace('\n', "\x1e");
        let ok = !v.is_empty();
        (
            format!("{key}{US}{v}{US}{src}{US}{d}{US}{w}{US}{range}"),
            ok,
        )
    }
}

/// A `pending` glob: `*` matches any run of characters, the rest itself.
fn glob(g: &str, s: &str) -> bool {
    let parts: Vec<&str> = g.split('*').collect();
    if parts.len() == 1 {
        return g == s;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if s.len() < first.len() + last.len() || !s.starts_with(first) || !s.ends_with(last) {
        return false;
    }
    let mut rest = &s[first.len()..s.len() - last.len()];
    for p in &parts[1..parts.len() - 1] {
        match rest.find(p) {
            Some(i) => rest = &rest[i + p.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_carried_session_is_named_by_its_id_or_its_flag_and_never_empty() {
        for (v, name) in [
            ("CLAUDE_CODE_SESSION_ID=sid-1", "sid-1"),
            ("CODEX_THREAD_ID=t-1", "t-1"),
            ("AGENT_QUEUE_ITEM=ar-1", "ar-1"),
            ("CLAUDECODE=1", "CLAUDECODE"),
            ("AGENT_QUEUE_ITEM=", "AGENT_QUEUE_ITEM"),
            ("=x", "=x"),
            ("sid-1", "sid-1"),
        ] {
            assert_eq!(session_name(v), name, "{v}");
        }
    }

    #[test]
    fn a_session_carries_its_own_id_before_one_it_inherited() {
        let carry = |set: &[(&str, &str)]| {
            carry_from(|v| {
                set.iter()
                    .find(|(k, _)| *k == v)
                    .map(|(_, x)| x.to_string())
            })
        };
        let up = (KBLAB_SESSION_ENV, "CLAUDE_CODE_SESSION_ID=parent");
        let own = ("CLAUDE_CODE_SESSION_ID", "child");
        let flag = ("CLAUDECODE", "1");
        let is = |v: &str| Some(v.to_string());
        assert_eq!(carry(&[up, own, flag]), is("CLAUDE_CODE_SESSION_ID=child"));
        assert_eq!(
            carry(&[up, ("AGENT_QUEUE_ITEM", "ar-1")]),
            is("AGENT_QUEUE_ITEM=ar-1")
        );
        // The runner drops the ids and leaves the flag: the carried id says more than it.
        assert_eq!(carry(&[up, flag]), is(up.1));
        assert_eq!(carry(&[flag]), is("CLAUDECODE=1"));
        assert_eq!(carry(&[("CLAUDE_CODE_SESSION_ID", "")]), None);
    }

    #[test]
    fn a_glob_takes_any_run_for_a_star() {
        assert!(glob("hook.*", "hook.ask-settle"));
        assert!(glob("runner.*.ARCHIVE_DIR", "runner.foo.ARCHIVE_DIR"));
        assert!(!glob("runner.*.ARCHIVE_DIR", "runner.foo.NOPE"));
        assert!(glob("a*b*c", "a-b-c"));
        assert!(!glob("a*b*c", "a-c"));
        assert!(glob("exact", "exact") && !glob("exact", "exactly"));
    }

    #[test]
    fn a_burn_down_bar_steps_by_whole_weeks_and_stops_at_zero() {
        let today = days(2026, 12, 15);
        assert_eq!(bar("10 -2/week from 2026-12-01", today), "6");
        assert_eq!(bar("10 -2/week from 2027-01-01", today), "10");
        assert_eq!(bar("40 -50/week from 2020-01-01", today), "0");
        assert_eq!(
            bar("10 -2/week from 2026-12", today),
            "10 -2/week from 2026-12"
        );
        assert_eq!(days(1970, 1, 1), 0);
        assert_eq!(days(2000, 3, 1), 11017);
    }

    #[test]
    fn live_rows_drop_blanks_and_ended_windows_and_keep_a_bad_row() {
        let t = "a.b|1|0||t\n\nc.d|2|0|99|t\nc.e|3|0|101|t\nbad";
        assert_eq!(live_rows(t, 100.0), "a.b|1|0||t\nc.e|3|0|101|t\nbad\n");
        assert_eq!(
            stale("a.b|1|0||t\nc.d|2|0|9|t\n", 86400.0 * 3.5, 2.0),
            "a.b|1|0|3\n"
        );
    }
}
