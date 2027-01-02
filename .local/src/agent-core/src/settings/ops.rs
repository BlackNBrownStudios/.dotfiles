//! The rest of the settings layer's readers: the body of each `agent-core settings <verb>`.

use super::{conf_line, num, Conf, Paths, Settings};
use crate::caller::{self, Caller, Kind};
use std::path::{Path, PathBuf};

/// The env a session's harness sets in its shell, one place for every CLI: Claude Code, Codex,
/// Gemini, opencode, and a dispatched queue item. Any one of them set makes the run an agent
/// session's (`agent-core settings shell` prints it as SETTINGS_AGENT_ENV). The order is
/// `caller::who`'s: the ids that name a session or item first, then the markers that only say a CLI
/// runs (`1`).
pub const AGENT_ENV: &[&str] = &[
    "CLAUDE_CODE_SESSION_ID",
    "AGENT_QUEUE_ITEM",
    "CODEX_THREAD_ID",
    "CLAUDECODE",
    "GEMINI_CLI",
    "OPENCODE",
];

/// The agent session this run is part of: the first AGENT_ENV variable set as `NAME=value`, else the
/// agent CLI above it in the process tree, which a cleared environment does not hide. None for a hand
/// run, or a unit's.
pub fn agent_session() -> Option<String> {
    session_of(|v| std::env::var(v).ok(), &caller::current())
}

/// [`agent_session`] of the environment `var` reads and the caller `c` the process tree gives.
fn session_of(var: impl Fn(&str) -> Option<String>, c: &Caller) -> Option<String> {
    let named = |n: &str, v: &str| (!v.is_empty()).then(|| format!("{n}={v}"));
    AGENT_ENV
        .iter()
        .find_map(|n| named(n, &var(n)?))
        .or_else(|| {
            c.claude.then(|| {
                named("CLAUDE_CODE_SESSION_ID", &c.session)
                    .or_else(|| named("AGENT_QUEUE_ITEM", &c.item))
                    .unwrap_or_else(|| "an agent CLI started it".into())
            })
        })
}

/// What a caller does to a key: `end` only takes a value away, back to the default a PR gave it, while
/// `set` and `promote` choose one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Set,
    Promote,
    End,
}

/// Why the caller `c`, whose agent session is `session`, may not make `change` to a who: human key; None
/// when it may: the human any, and a run with no agent above it that is not the human's (a unit, a
/// dispatched deploy step) an end alone.
fn not_the_human(session: Option<String>, c: &Caller, change: Change) -> Option<String> {
    match session {
        Some(s) => Some(format!("this is an agent session ({s})")),
        None if c.kind == Kind::Unknown => {
            Some("the process tree does not show who runs this".into())
        }
        None if c.kind != Kind::Human && change != Change::End => Some(format!(
            "this is an unattended run ({}), which may only end it",
            if c.unit.is_empty() {
                c.kind.as_str()
            } else {
                &c.unit
            }
        )),
        None => None,
    }
}

impl Paths {
    /// The overrides file's dir as bash spells it: `${SETTINGS_OVERRIDES%/*}`, `.` with no slash.
    fn dir(&self) -> String {
        let o = self.overrides.display().to_string();
        o.rfind('/')
            .map_or_else(|| ".".into(), |i| o[..i].to_string())
    }

    /// `history.jsonl` beside the overrides: the record `settings history` reads.
    pub fn history(&self) -> PathBuf {
        PathBuf::from(format!("{}/history.jsonl", self.dir()))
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

    /// Why this process may not make `change` to KEY; None when it may. A locked key is refused to
    /// everyone, a who: human key to an agent session and to a caller the process tree does not show, and
    /// its set and promote to an unattended run too (settings.md, "Who may set a key"). agent-web passes
    /// as any human does: it is a human unit with no agent above it.
    pub fn refusal(&self, key: &str, change: Change) -> Option<String> {
        let r = self.row(key)?;
        // gate: settings-authority
        if self.locked(key) {
            return Some(self.locked_words(key));
        }
        if r.who != "human" {
            return None;
        }
        let why = not_the_human(agent_session(), &caller::current(), change)?;
        let rule = if r.rule.is_empty() {
            "settings-who-human"
        } else {
            &r.rule
        };
        Some(format!("{key} is who: human, and {why}: the human sets it on agent-web's Settings page; ask with agent-ask post (rule {rule})"))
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

    /// The default as the bash reader prints it: a plain conf line's value ends in a newline.
    pub fn default_text(&self, key: &str) -> String {
        let plain = self
            .rows
            .get(key)
            .filter(|r| r.default.is_none())
            .and_then(|_| {
                let file = self.conf_file(key)?;
                conf_line(Path::new(&file), &self.conf_name(key), &['"', '\''])
            });
        match plain {
            Some(v) => format!("{v}\n"),
            None => self.default(key),
        }
    }

    /// The comment block directly above KEY's line in its conf, each leading `# ` dropped; None when
    /// there is none (a registry row's own default, no comment).
    pub fn why(&self, key: &str) -> Option<String> {
        let file = self.conf_file(key).filter(|f| !f.is_empty())?;
        let text = std::fs::read_to_string(&file).ok()?;
        let name = self.conf_name(key);
        let lead = format!("{name}=");
        let mut b = String::new();
        for l in records(&text) {
            let t = l.trim_start_matches([' ', '\t']);
            if let Some(c) = t.strip_prefix('#') {
                b.push_str(c.strip_prefix(' ').unwrap_or(c));
                b.push('\n');
                continue;
            }
            if l.starts_with(&lead) {
                return (!b.is_empty()).then_some(b);
            }
            b.clear();
        }
        None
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

    /// One field of KEY's row as the registry holds it (`type`, `min`, `max`, `values`,
    /// `conf`, `who`, `rule`, `file`, `reason`); None for a key or field it lacks.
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
                _ => return None,
            }
            .clone(),
        )
    }

    /// One field of registry conf CONF (`dir`, `env`, `path`,
    /// `file`, `prefix`); empty for a conf it lacks.
    pub fn conf_meta(&self, conf: &str, field: &str) -> Option<String> {
        let empty = Conf::default();
        let c = self.confs.get(conf).unwrap_or(&empty);
        Some(match field {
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

/// A settings file's text, None when it is not there yet. Any other read error (unreadable, not UTF-8)
/// is an error: read as empty, the next write would rewrite the file without its rows.
pub fn text_if_there(file: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot read {}: {e}", file.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller(kind: &str, claude: bool, session: &str, item: &str) -> Caller {
        serde_json::from_value(serde_json::json!({
            "kind": kind, "claude": claude, "session": session, "item": item,
        }))
        .unwrap()
    }

    #[test]
    fn an_agent_above_a_cleared_environment_is_an_agent_session() {
        let none = |_: &str| None;
        for (c, want) in [
            (
                caller("session", true, "s-1", "ar-1"),
                "CLAUDE_CODE_SESSION_ID=s-1",
            ),
            (caller("session", true, "", "ar-1"), "AGENT_QUEUE_ITEM=ar-1"),
            (caller("machine", true, "", ""), "an agent CLI started it"),
            // The human's own interactive claude is an agent session here too.
            (
                caller("human", true, "s-2", ""),
                "CLAUDE_CODE_SESSION_ID=s-2",
            ),
        ] {
            let got = session_of(none, &c);
            assert_eq!(got.as_deref(), Some(want));
            for change in [Change::Set, Change::Promote, Change::End] {
                let why = not_the_human(got.clone(), &c, change).unwrap();
                assert!(why.contains(want), "{why}");
            }
        }
        // With no agent above, the environment still names one; an empty variable does not.
        let hand = caller("human", false, "", "");
        let env = |v: &str| (v == "CLAUDECODE").then(|| "1".into());
        assert_eq!(session_of(env, &hand).as_deref(), Some("CLAUDECODE=1"));
        assert_eq!(session_of(|_| Some(String::new()), &hand), None);
    }

    #[test]
    fn only_the_human_sets_a_human_key_and_an_unattended_run_ends_one() {
        let why = |kind, change| {
            let c = caller(kind, false, "", "");
            not_the_human(session_of(|_| None, &c), &c, change)
        };
        for change in [Change::Set, Change::Promote] {
            for kind in ["machine", "dispatch", "land", "session"] {
                let no = why(kind, change).unwrap();
                assert!(no.contains(&format!("unattended run ({kind})")), "{no}");
            }
            assert_eq!(why("human", change), None);
        }
        for change in [Change::Set, Change::Promote, Change::End] {
            let no = why("unknown", change).unwrap();
            assert!(no.contains("does not show who"), "{no}");
        }
        // NEGATIVE CONTROL: the human, and a deploy step's run, end one.
        for kind in ["human", "machine", "dispatch"] {
            assert_eq!(why(kind, Change::End), None, "{kind}");
        }
    }

    #[test]
    fn a_glob_takes_any_run_for_a_star() {
        assert!(glob("hook.*", "hook.settle-hook"));
        assert!(glob("runner.*.ARCHIVE_DIR", "runner.foo.ARCHIVE_DIR"));
        assert!(!glob("runner.*.ARCHIVE_DIR", "runner.foo.NOPE"));
        assert!(glob("a*b*c", "a-b-c"));
        assert!(!glob("a*b*c", "a-c"));
        assert!(glob("exact", "exact") && !glob("exact", "exactly"));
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
