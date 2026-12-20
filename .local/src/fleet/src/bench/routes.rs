//! The red routes, read only: where each red row goes (`triage_route`), the row each failure kind
//! files (`triage_shape`), the watch readers its title, key, row and fault come from, and the
//! `triage --route` and `--coverage` readers fleet-triage answers with. The route table
//! (`TRIAGE_ROUTES`) and a watch's `fault:` are POSIX EREs, matched by libc's regcomp as bash's `=~`
//! matched them (crate::ere). Each fn keeps the name of the bash function it replaced in
//! `lib/routes.sh`, which now calls it through `fleet-bench store` (cli).

use super::watch::{fail_subject, is_stage_red, red_lines, Sed};
use crate::board_keys::{key_watch, WATCH_KEY_ERE, WATCH_ROW_RESERVED_ERE};
use crate::ere::{collate, Ere};
use crate::json::Value;
use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};

/// The `date` triage_shape's watch row carries as a stand-in: 2026-01-01.
const SHAPE_SINCE: i64 = 1_767_268_800; // mechanism: the same day the alert shape names

/// awk's `[[:space:]]`.
pub(crate) fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

/// bash's default IFS, which an unquoted expansion splits on.
pub(crate) fn is_ifs(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

/// `say`: one line to stderr under fleet-bench's prefix, nothing under SAY_QUIET=1.
pub(super) fn say(msg: &str) {
    crate::call::say("fleet-bench", msg);
}

/// `IFS=$'\t' read -r` into `n` fields: tab is IFS whitespace, so a run of tabs is one separator and
/// leading and trailing tabs go; the last field takes the rest of the line.
pub fn tab_read(line: &str, n: usize) -> Vec<String> {
    let mut rest = line.trim_start_matches('\t');
    let mut out = Vec::with_capacity(n);
    while out.len() + 1 < n {
        match rest.find('\t') {
            Some(i) => {
                out.push(rest[..i].to_string());
                rest = rest[i..].trim_start_matches('\t');
            }
            None => {
                out.push(rest.to_string());
                rest = "";
            }
        }
    }
    out.push(rest.trim_end_matches('\t').to_string());
    out
}

/// A file's lines as awk and grep read them (a last line with no newline included); a missing or
/// unreadable file has none.
pub(crate) fn lines_of(path: &str) -> Vec<String> {
    match std::fs::read(path) {
        Ok(b) if !b.is_empty() => {
            let s = String::from_utf8_lossy(&b);
            let s = s.strip_suffix('\n').unwrap_or(&s);
            s.split('\n').map(str::to_string).collect()
        }
        _ => Vec::new(),
    }
}

/// The rest of a manifest's first line opening `<key>:`, the leading space dropped (each awk reader's
/// `/^key:/ { sub(/^key:[[:space:]]*/, "") ... exit }`).
pub(crate) fn manifest_value(path: &str, key: &str) -> Option<String> {
    let head = format!("{key}:");
    lines_of(path)
        .into_iter()
        .find(|l| l.starts_with(&head))
        .map(|l| l[head.len()..].trim_start_matches(is_space).to_string())
}

/// awk's `sub(/[[:space:]]+#.*/, "")`: from the space run before the first `#` that follows a space.
pub(crate) fn cut_comment(s: &str) -> &str {
    let b = s.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'#' && i > 0 && is_space(b[i - 1] as char) {
            let mut j = i - 1;
            while j > 0 && is_space(b[j - 1] as char) {
                j -= 1;
            }
            return &s[..j];
        }
    }
    s
}

/// One route table line: `ERE TAB route TAB skill TAB fix TAB tags`.
pub struct Line {
    pub re: String,
    ere: Ere,
    pub route: String,
    pub skill: String,
    pub fix: String,
    pub tags: String,
}

/// The route table's lines as triage_line reads them: only newline-ended lines (`while read`),
/// none with an empty or `#` ERE or an empty fix. An unreadable table has none.
pub fn table_of(path: &str) -> Vec<Line> {
    read_table(path).unwrap_or_default()
}

/// table_of of the table `routes` names, else TRIAGE_ROUTES (this process's environment, else its
/// default).
pub fn table_at(routes: Option<&str>) -> Result<Vec<Line>, String> {
    match routes {
        Some(p) => Ok(table_of(p)),
        None => Ok(table_of(&setting("TRIAGE_ROUTES", &process_env)?)),
    }
}

/// table_of, or why the table cannot be read (fleet-triage's `[ -r "$TRIAGE_ROUTES" ]`).
pub fn read_table(path: &str) -> Result<Vec<Line>, String> {
    let b = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let text = String::from_utf8_lossy(&b);
    let lines: Vec<&str> = match text.rfind('\n') {
        Some(i) => text[..i].split('\n').collect(),
        None => Vec::new(),
    };
    Ok(lines
        .iter()
        .filter_map(|l| {
            let f = tab_read(l, 5);
            if f[0].is_empty() || f[0].starts_with('#') || f[3].is_empty() {
                return None;
            }
            Some(Line {
                ere: Ere::new(&f[0]),
                re: f[0].clone(),
                route: f[1].clone(),
                skill: f[2].clone(),
                fix: f[3].clone(),
                tags: f[4].clone(),
            })
        })
        .collect())
}

/// triage_line over many texts: `<route> TAB <text>` for each non-empty line of `texts` the
/// table's first matching line routes, else `<unrouted> TAB <text>` when one is given (routed_titles
/// leaves an unrouted title out, triage_queued_rows reads it as route `-`).
pub fn routed(table: &[Line], texts: &str, unrouted: Option<&str>) -> String {
    let mut out = String::new();
    for t in texts.split('\n').filter(|t| !t.is_empty()) {
        let route = table
            .iter()
            .find(|l| l.ere.is_match(t))
            .map(|l| l.route.as_str());
        if let Some(r) = route.or(unrouted) {
            out.push_str(&format!("{r}\t{t}\n"));
        }
    }
    out
}

/// The triage settings and their defaults, the one home of both: fleet-bench evals them from
/// `store triage-settings` and hub-core reads them through Ctx::from_env. A default holds no shell
/// character but a leading `$HOME/`.
pub const SETTINGS: [(&str, &str); 6] = [
    ("TRIAGE_ROUTES", "$HOME/.config/agentctl/triage-routes"), // where each red goes; the format is in the file
    ("TRIAGE_WATCH_STATE", "$HOME/.local/state/watch-companion"), // Sentinel's <watch>.state, .since and .out
    ("BENCH_SKILLS_DIR", "$HOME/.claude/skills"), // a slash command is a skill when <dir>/<name>/SKILL.md exists
    ("TRIAGE_SYSTEM_SKILLS", "6"), // skills of a watch's system named in its red item, at most
    ("TRIAGE_ALERT_WATCH", "alertmanager-fleet"), // the aggregate watch whose evidence is one firing alert a line
    ("BENCH_NOTES_CMD", "notes"),                 // the notes CLI watch_row_ok asks
];

/// fleet-bench's `: "${NAME:=default}"` lines for SETTINGS, to eval.
pub fn settings_sh() -> String {
    SETTINGS
        .iter()
        .map(|(k, v)| format!(": \"${{{k}:={v}}}\"\n"))
        .collect()
}

/// This process's environment, as the `var` that setting and Ctx::from_env read.
pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// `var(name)` when set and not empty, as bash's `${NAME:-...}` reads it.
fn nonempty(var: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    var(name).filter(|v| !v.is_empty())
}

/// A setting as bash's `${NAME:-default}` reads it: `var(NAME)` when set and not empty, else its
/// SETTINGS default with `$HOME` from `var`.
pub fn setting(name: &str, var: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
    if let Some(v) = nonempty(var, name) {
        return Ok(v);
    }
    let d = SETTINGS
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, d)| *d)
        .ok_or_else(|| format!("{name} is no triage setting"))?;
    match d.strip_prefix("$HOME/") {
        None => Ok(d.into()),
        Some(rest) => match nonempty(var, "HOME") {
            Some(h) => Ok(format!("{h}/{rest}")),
            None => Err(format!("{name} is unset and HOME is not set")),
        },
    }
}

/// What every routes op reads: the paths and settings the bash took from fleet-bench's globals.
pub struct Ctx {
    pub routes: String,
    pub watches: String,
    pub state: String,
    pub skills: String,
    pub system_skills: usize,
    pub alert_watch: String,
    pub notes: String,
    pub key_ere: Ere,
    pub reserved_ere: Ere,
    table: Option<Vec<Line>>,
    notes_cache: HashMap<String, String>,
}

impl Ctx {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        routes: &str,
        watches: &str,
        state: &str,
        skills: &str,
        system_skills: usize,
        alert_watch: &str,
        notes: &str,
        key_ere: &str,
        reserved_ere: &str,
    ) -> Ctx {
        Ctx {
            routes: routes.into(),
            watches: watches.into(),
            state: state.into(),
            skills: skills.into(),
            system_skills,
            alert_watch: alert_watch.into(),
            notes: notes.into(),
            key_ere: Ere::new(key_ere),
            reserved_ere: Ere::new(reserved_ere),
            table: None,
            notes_cache: HashMap::new(),
        }
    }

    /// The Ctx fleet-bench would build: each setting from `var` else its default, TRIAGE_WATCHES
    /// else `watches` (the store registry's, which the caller resolves), the built-in EREs.
    pub fn from_env(var: &dyn Fn(&str) -> Option<String>, watches: &str) -> Result<Ctx, String> {
        let s = |n| setting(n, var);
        let skills = s("TRIAGE_SYSTEM_SKILLS")?;
        let system_skills = skills
            .parse()
            .map_err(|_| format!("TRIAGE_SYSTEM_SKILLS is not a whole number: {skills}"))?;
        let watches = nonempty(var, "TRIAGE_WATCHES").unwrap_or_else(|| watches.into());
        Ok(Ctx::new(
            &s("TRIAGE_ROUTES")?,
            &watches,
            &s("TRIAGE_WATCH_STATE")?,
            &s("BENCH_SKILLS_DIR")?,
            system_skills,
            &s("TRIAGE_ALERT_WATCH")?,
            &s("BENCH_NOTES_CMD")?,
            WATCH_KEY_ERE,
            WATCH_ROW_RESERVED_ERE,
        ))
    }

    /// Reads the route table now, failing on an unreadable one (as `triage --route` does) rather
    /// than finding no line for any key.
    pub fn load_table(&mut self) -> Result<(), String> {
        self.table = Some(read_table(&self.routes)?);
        Ok(())
    }

    fn table(&mut self) -> &[Line] {
        if self.table.is_none() {
            self.table = Some(table_of(&self.routes));
        }
        self.table.as_deref().unwrap_or_default()
    }

    /// triage_line: the index of the first table line whose ERE matches `text`.
    pub fn triage_line(&mut self, text: &str) -> Option<usize> {
        self.table().iter().position(|l| l.ere.is_match(text))
    }

    fn line(&self, i: usize) -> &Line {
        &self.table.as_ref().expect("triage_line read the table")[i]
    }

    /// key_watch: the watch a row key or title names (WATCH_KEY_ERE group 2, else 3).
    pub fn key_watch(&self, key: &str) -> Option<String> {
        key_watch(&self.key_ere, key)
    }

    fn manifest(&self, watch: &str) -> String {
        format!("{}/{watch}.yaml", self.watches)
    }

    /// watch_row: a manifest's `row: <type>(<area>)`, quotes and a comment dropped; nothing when it
    /// has none or watch_row_ok refuses it (a reserved prefix, or not read back as that type and
    /// area by `notes row parse`). A notes that cannot answer says so and gives nothing.
    pub fn watch_row(&self, watch: &str) -> String {
        let Some(v) = manifest_value(&self.manifest(watch), "row") else {
            return String::new();
        };
        let r: String = cut_comment(&v)
            .chars()
            .filter(|c| *c != '"' && *c != '\'')
            .collect();
        let r = r.trim_end_matches(is_space).to_string();
        if r.is_empty() || self.reserved_ere.is_match(&r) {
            return String::new();
        }
        match self.row_parse(&r) {
            Some(true) => r,
            Some(false) => String::new(),
            None => {
                say(&format!(
                    "triage: notes row parse could not read {watch}'s row: {r}, so it files the check(watch) row"
                ));
                String::new()
            }
        }
    }

    /// watch_row_ok's `notes row parse` of `<row>: x`: whether it reads back as that row; `None` when
    /// notes could not answer.
    fn row_parse(&self, row: &str) -> Option<bool> {
        let mut child = crate::spawn(
            Command::new(&self.notes)
                .args(["row", "parse"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped()),
        )
        .ok()?;
        if let Some(mut i) = child.stdin.take() {
            let _ = writeln!(i, "{row}: x");
        }
        let out = child.wait_with_output().ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        let f = tab_read(s.trim_end_matches('\n').split('\n').next().unwrap_or(""), 4);
        Some(f[3] == "1" && f[2] == "x" && format!("{}({})", f[0], f[1]) == row)
    }

    /// watch_fault: group 1 of a manifest's `fault: '<ERE>'` on the first red line of its evidence,
    /// each character outside `[A-Za-z0-9._/~-]` an underscore, cut to 60; empty when it declares
    /// none or the line does not match.
    pub fn watch_fault(&self, watch: &str) -> String {
        let Some(v) = manifest_value(&self.manifest(watch), "fault") else {
            return String::new();
        };
        let mut re = v.trim_end_matches(is_space).to_string();
        if re.len() >= 2 && re.starts_with('\'') && re.ends_with('\'') {
            re = re[1..re.len() - 1].replace("''", "'");
        }
        if re.is_empty() {
            return String::new();
        }
        let line = red_lines(&format!("{}/{watch}.out", self.state))
            .into_iter()
            .next()
            .unwrap_or_default();
        Ere::new(&re)
            .group(&line, 1)
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._/~-".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .take(60)
            .collect()
    }

    /// watch_red_sig: the failing signature of a watch that declares no `fault:`: the first `RED`
    /// line of its evidence (the line watch_fault and the row's why read) as a quarantine compares
    /// it (Sed::red_key: a hex id an H, every number an N, so a run id, sha, date, count or age is
    /// not part of it); empty when it declares a `fault:` (matched or not, its cause is that ERE's)
    /// or it has neither a `RED` line nor a `FAIL` line (below), so such a probe keys its red on its
    /// name as before.
    /// Read off the live evidence, as watch_fault is, so a red that turns into another mid-trip is
    /// a new cause; the open row its item holds keeps that from queueing a second item at once.
    /// Why: playground-nightly's stale run, a quarantine and two budget failures were one cause,
    /// and the loop owner of the first answered the last (ar-9099).
    /// With no `RED` line, a probe that prints llm-probe's `FAIL <route>[ (<label>)]: <stages>` line
    /// is keyed on the first such line's route as written (watch::fail_subject), `FAIL <route>`, so
    /// another route failing after a fix is a new cause, not that fix come back; the first line, as
    /// with `RED`, so a second route failing beside it does not hide its loop. Why: free-routes keyed
    /// every route on its name, so four different NIM routes in a week read as one fix that kept
    /// coming back (ar-9891).
    pub fn watch_red_sig(&self, watch: &str) -> String {
        if manifest_value(&self.manifest(watch), "fault").is_some() {
            return String::new();
        }
        let lines = lines_of(&format!("{}/{watch}.out", self.state));
        if let Some(l) = lines.iter().find(|l| is_stage_red(l)) {
            return Sed::red_key().run(l);
        }
        fail_subject(&lines)
            .map(|s| format!("FAIL {s}"))
            .unwrap_or_default()
    }

    /// watch_title: its red row's title up to the expected state: with a `row:`,
    /// `<row>: <watch> flipped red <day>` (also its key), else `check(watch): <watch> tripped since
    /// <day>`, the day `since` falls on in the local zone.
    pub fn watch_title(&self, watch: &str, since: &str) -> String {
        let day = since
            .parse::<i64>()
            .map(crate::clock::local_day)
            .unwrap_or_default();
        match self.watch_row(watch) {
            r if r.is_empty() => format!("check(watch): {watch} tripped since {day}"),
            r => format!("{r}: {watch} flipped red {day}"),
        }
    }

    /// triage_shape: the row a failure of that kind files, its date and cause stand-ins: the shape
    /// the route table matches on. Empty for a kind it does not know.
    fn triage_shape(&self, kind: &str, name: &str) -> String {
        match kind {
            "watch" => format!(
                "{}, expected: -",
                self.watch_title(name, &SHAPE_SINCE.to_string())
            ),
            "alert" => format!(
                "check(alert): {name} firing since 2026-01-01, {} tripped since 2026-01-01, expected: -",
                self.alert_watch
            ),
            "runner" => format!("fix(runner): {name} is FAILED: -"),
            "unit" => format!("fix(unit): {name} failed: failed"),
            "hold" => format!("fix(hold): {name} went red after cleanup merge -: -"),
            _ => String::new(),
        }
    }

    /// watch_system_ids: the ids a manifest's `system:` names (`ci` or `[ci, tests]`), quotes and a
    /// comment dropped, space-separated.
    fn watch_system_ids(&self, watch: &str) -> String {
        let Some(v) = manifest_value(&self.manifest(watch), "system") else {
            return String::new();
        };
        // awk's `sub(/[[:space:]]#.*/, "")`: from the one space before the first `#` after a space
        let b = v.as_bytes();
        let cut = (1..b.len())
            .find(|&i| b[i] == b'#' && is_space(b[i - 1] as char))
            .map_or(v.as_str(), |i| &v[..i - 1]);
        let spaced: String = cut
            .chars()
            .map(|c| if "\"'[],".contains(c) { ' ' } else { c })
            .collect();
        spaced
            .split(is_ifs)
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// alert_system_ids: the ids an alert's rule names in its `system` label, off the alert watch's
    /// `systems: <alertname>=<id>[,<id>] ...` lines: lowercase ids only, sorted and unique.
    fn alert_system_ids(&self, alert: &str) -> String {
        let id = Ere::new("^[a-z][a-z0-9_-]*$");
        let mut ids: Vec<String> = lines_of(&format!("{}/{}.out", self.state, self.alert_watch))
            .iter()
            .filter_map(|l| l.strip_prefix("systems: "))
            .flat_map(|l| l.split(' '))
            .filter_map(|tok| {
                let mut f = tok.split('=');
                (f.next() == Some(alert)).then(|| f.next().unwrap_or(""))
            })
            .flat_map(|v| v.split(','))
            .filter(|v| id.is_match(v))
            .map(str::to_string)
            .collect();
        ids.sort_by(|a, b| collate(a, b));
        ids.dedup();
        ids.join(" ")
    }

    /// system_note: `; system <ids>: load fix-red[ and <skills>]`, the skills those whose SKILL.md
    /// frontmatter `system:` names one of the ids, in path order, less fix-red and the route's own
    /// skill, at most `system_skills` of them; kept per ids and skill.
    fn system_note(&mut self, ids: &str, skill: &str) -> String {
        let k = format!("{ids}|{skill}");
        if let Some(n) = self.notes_cache.get(&k) {
            return n.clone();
        }
        let want = format!(" {ids} ");
        let mut files: Vec<(String, String)> = std::fs::read_dir(&self.skills)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter_map(|e| {
                        let dir = e.file_name().to_string_lossy().into_owned();
                        let f = format!("{}/{dir}/SKILL.md", self.skills);
                        std::fs::metadata(&f).ok()?.is_file().then_some((f, dir))
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| collate(&a.0, &b.0));
        let skip = if skill.is_empty() { "-" } else { skill };
        let fm_rule = Ere::new("^---[[:space:]]*$");
        let sys_line = Ere::new("^[[:space:]]+system:");
        let named: Vec<String> = files
            .into_iter()
            .filter(|(f, _)| {
                let mut fm = 0;
                for l in lines_of(f) {
                    if fm_rule.is_match(&l) {
                        fm += 1;
                        if fm == 2 {
                            break;
                        }
                        continue;
                    }
                    if fm == 1 && sys_line.is_match(&l) {
                        let v = l.trim_start_matches(is_space)["system:".len()..]
                            .trim_start_matches(is_space)
                            .replace(['[', ']', ','], " ");
                        if v.split([' ', '\t'])
                            .filter(|w| !w.is_empty())
                            .any(|w| want.contains(&format!(" {w} ")))
                        {
                            return true;
                        }
                    }
                }
                false
            })
            .map(|(_, d)| d)
            .filter(|d| d != "fix-red" && d != skip)
            .take(self.system_skills)
            .collect();
        let note = match named.join(", ") {
            s if s.is_empty() => format!("; system {ids}: load fix-red"),
            s => format!("; system {ids}: load fix-red and {s}"),
        };
        self.notes_cache.insert(k, note.clone());
        note
    }

    /// triage_route: each `key TAB text TAB priority [TAB fault]` row (`rows` as a here-string
    /// reads it) with its route, cause and item tags. The first table line whose ERE matches the text
    /// decides; no match, or a route it does not know, is route `-` and cause `-`, or for a watch
    /// `check(watch):<name>` hashed. The cause is that line's ERE hashed, or with a capture group the
    /// row's kind plus the value, so one line names one cause per runner or watch; a watch's
    /// `fault:`, else its failing signature (watch_red_sig), joins it. A row whose producer names
    /// the fault it is a symptom of (the key of that fault's row: a runner's unit names the runner)
    /// takes that fault's cause, so fleet-triage files one row for both; its route stays its own.
    /// The fault's cause is that of the row in `rows` it names (the same key, or a row of the same
    /// watch in either key form), else the one the fault's key routes to alone.
    pub fn triage_route(&mut self, rows: &str) -> String {
        let rows: Vec<Vec<String>> = rows
            .strip_suffix('\n')
            .unwrap_or(rows)
            .split('\n')
            .map(|row| tab_read(row, 4))
            .collect();
        let own: Vec<(Option<String>, String)> = rows
            .iter()
            .map(|f| (self.key_watch(&f[0]), self.cause_of(&f[0], &f[1])))
            .collect();
        let mut out = String::new();
        for (f, (_, mine)) in rows.iter().zip(&own) {
            let cause = match f[3].as_str() {
                "" => mine.clone(),
                fault => {
                    let watch = self.key_watch(fault);
                    let peer = rows
                        .iter()
                        .zip(&own)
                        .find(|(g, (w, _))| g[0] == fault || (watch.is_some() && *w == watch));
                    Some(match peer {
                        Some((_, (_, c))) => c.clone(),
                        None => self.cause_of(fault, fault),
                    })
                    .filter(|c| c != "-")
                    .unwrap_or_else(|| mine.clone())
                }
            };
            out += &self.route_row(f, cause);
        }
        out
    }

    /// The cause a row with this key and text routes to, `-` when it routes nowhere (route_row's
    /// rule, and the cause a symptom's named fault gives it).
    fn cause_of(&mut self, key: &str, text: &str) -> String {
        let watch = self.key_watch(key);
        // A declared `fault:` names the signature; else its `RED` or `FAIL` lines do (watch_red_sig).
        let sig = match watch.as_deref() {
            Some(n) => match (self.watch_fault(n), self.watch_red_sig(n)) {
                (f, _) if !f.is_empty() => format!(" fault:{f}"),
                (_, r) if !r.is_empty() => format!(" red:{r}"),
                _ => String::new(),
            },
            None => String::new(),
        };
        let hit = self
            .triage_line(text)
            .filter(|&i| route_known(&self.line(i).route));
        let Some(i) = hit else {
            return match watch {
                Some(n) => short_sha(&format!("check(watch):{n}{sig}")),
                None => "-".into(),
            };
        };
        let l = self.line(i);
        let g1 = l.ere.group(text, 1);
        let re = match (g1.is_empty(), text.find(':')) {
            (true, _) => l.re.clone(),
            (false, Some(c)) => format!("{}:{g1}", &text[..c]),
            (false, None) => l.re.clone() + &g1,
        };
        short_sha(&(re + &sig))
    }

    /// One row's routed line under `cause` (triage_route's loop body).
    fn route_row(&mut self, f: &[String], cause: String) -> String {
        let (key, mut text, pri) = (f[0].clone(), f[1].clone(), f[2].clone());
        let watch = self.key_watch(&key);
        let hit = self.triage_line(&text).and_then(|i| {
            let fix = self.line(i).fix.replace('#', "no.");
            self.route_note(i, &fix).map(|note| (i, fix, note))
        });
        let Some((i, fix, mut note)) = hit else {
            return format!("{key}\t{text}\t{pri}\t-\t{cause}\t\n");
        };
        let l = self.line(i);
        let (route, skill, tags) = (l.route.clone(), l.skill.clone(), l.tags.clone());
        let owned = after(&route, "owned:").is_some();
        if watch.is_some() {
            note = watch_note(&route, &fix).unwrap_or(note);
        }
        if !note.is_empty() {
            text += &format!("; {note}");
        }
        if route == "agent" || route == "alert" || owned {
            let ids = self.red_system_ids(watch.as_deref(), &key);
            if !ids.is_empty() {
                text += &self.system_note(&ids, &skill);
            }
        }
        let (hashtags, extra) = split_tags(&tags);
        format!("{key}\t{text}{hashtags}\t{pri}\t{route}\t{cause}\t{extra}\n")
    }

    /// The note route line `i` adds to a row, `None` for a route the table does not know (said;
    /// route_known is the same set).
    fn route_note(&self, i: usize, fix: &str) -> Option<String> {
        let l = self.line(i);
        Some(match l.route.as_str() {
            "agent" if l.skill == "-" || l.skill.is_empty() => format!("fix: {fix}"),
            "agent" => format!("fix with {}: {fix}", l.skill),
            "script" => format!("script: {fix}"),
            r if after(r, "human:").is_some() => format!("for the human: {fix}"),
            "alert" => String::new(),
            r if after(r, "owned:").is_some() => String::new(),
            r => {
                say(&format!("triage: {}: no such route: {r}", self.routes));
                return None;
            }
        })
    }

    /// The system ids a red loads: a watch's red its manifest's system; an alert's its rule's
    /// `system` label, else the alert watch's.
    fn red_system_ids(&self, watch: Option<&str>, key: &str) -> String {
        if let Some(n) = watch {
            return self.watch_system_ids(n);
        }
        let Some(rest) = key.strip_prefix("check(alert): ") else {
            return String::new();
        };
        match self.alert_system_ids(rest.split(' ').next().unwrap_or("")) {
            s if s.is_empty() => self.watch_system_ids(&self.alert_watch),
            s => s,
        }
    }

    /// fleet-triage `triage --route <key>...`: each key (`<kind> <name>`) with the route, skill and
    /// tags of the first line its row matches, or dashes.
    pub fn triage_lookup(&mut self, keys: &[String]) -> String {
        let mut out = String::new();
        for key in keys {
            let (kind, name) = key.split_once(' ').unwrap_or((key, key));
            let text = self.triage_shape(kind, name);
            let (route, skill, tags) = match self.triage_line(&text).map(|i| self.line(i)) {
                Some(l) => (l.route.as_str(), l.skill.as_str(), l.tags.as_str()),
                None => ("-", "-", ""),
            };
            out += &format!("{key}\t{route}\t{skill}\t{tags}\n");
        }
        out
    }

    /// triage_coverage: each runner whose SKILL names nothing (`skill_cmd`, words split, under
    /// AGENTCTL_CONF_DIR=`agents`, stdout and stderr as one, `skill ` before each line), then each
    /// key the route half names, then each owned route whose row is not open (owned_closed, off one
    /// `notes board --json --id` read, none with no owned route). A skill check that exits past 1
    /// did not run, so it is a line too: a missing agentctl cannot read as clean.
    pub fn coverage(&mut self, agents: &str, skill_cmd: &str) -> String {
        let mut out = String::new();
        let mut words = skill_cmd.split_whitespace();
        if let Some(prog) = words.next() {
            let mut c = Command::new(prog);
            c.args(words).env("AGENTCTL_CONF_DIR", agents);
            let r = crate::shepherd::sys::run_both(c);
            let text = match r.rc {
                0 | 1 => r.out,
                _ => format!("the SKILL check failed: {}", r.out),
            };
            if !text.is_empty() {
                out.extend(text.split('\n').map(|l| format!("skill {l}\n")));
            }
        }
        let (mut owned, mut ids) = (String::new(), vec!["board", "--json"]);
        let routes = self.triage_coverage(agents);
        for l in routes.lines() {
            match l.split_once('\t') {
                Some((_, id)) => {
                    owned += &format!("{l}\n");
                    ids.extend(["--id", id]);
                }
                None => out += &format!("{l}\n"),
            }
        }
        if owned.is_empty() {
            return out;
        }
        let feed = crate::output(
            Command::new(&self.notes)
                .args(&ids)
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(String::new, |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        });
        out + &owned_closed(owned.trim_end_matches('\n'), &feed)
    }

    /// coverage's route half: each standing watch (no expiry) and runner (`<agents>/*.conf`)
    /// whose row no line resolves, and each watch no line names, one key a line; then each
    /// `owned:<row>` route as `key TAB row`. Nothing with no watch or runner.
    fn triage_coverage(&mut self, agents: &str) -> String {
        let expiry = Ere::new("^expiry: *[^n[:space:]]");
        let mut rows = String::new();
        for (path, n) in listed(&self.watches, ".yaml") {
            if lines_of(&path).iter().any(|l| expiry.is_match(l)) {
                continue;
            }
            rows += &format!("watch {n}\t{}\t-\n", self.triage_shape("watch", &n));
            if n == self.alert_watch {
                rows += &format!(
                    "alert {n}\t{}\t-\n",
                    self.triage_shape("alert", "Alertname host")
                );
            }
        }
        for (_, n) in listed(agents, ".conf") {
            rows += &format!("runner {n}\t{}\t-\n", self.triage_shape("runner", &n));
        }
        if rows.is_empty() {
            return rows;
        }
        rows += &format!("hold\t{}\t-", self.triage_shape("hold", "ci-0"));
        let routed = self.triage_route(&rows);
        let (mut out, mut owned) = (String::new(), String::new());
        for r in routed.lines() {
            let f = tab_read(r, 5);
            let (key, route) = (&f[0], &f[3]);
            if route == "-" {
                out += &format!("{key}\n");
                continue;
            }
            if let Some(row) = after(route, "owned:") {
                owned += &format!("{key}\t{row}\n");
            }
            let Some(n) = key.strip_prefix("watch ") else {
                continue;
            };
            let text = self.triage_shape("watch", n);
            let named = self.triage_line(&text).is_some_and(|i| {
                Ere::new(&format!("(^|[^a-z0-9_-]){n}([^a-z0-9_-]|$)")).is_match(&self.line(i).re)
            });
            if !named {
                out += &format!("{key}\n");
            }
        }
        out + &owned
    }
}

/// A feed value's `.rows` array, if it is one (the last `rows` key, as jq reads it).
fn rows_of(v: &Value) -> Option<&Vec<Value>> {
    match v.at("rows") {
        Value::Arr(r) => Some(r),
        _ => None,
    }
}

/// `route` less `prefix` (`owned:`, `human:`) when it has one and something after it.
fn after<'a>(route: &'a str, prefix: &str) -> Option<&'a str> {
    route.strip_prefix(prefix).filter(|r| !r.is_empty())
}

/// The note a watch's red carries for an alert or owned route, in place of the route's own.
fn watch_note(route: &str, fix: &str) -> Option<String> {
    match route {
        "alert" => Some(format!("agent work, one ask for the human's part: {fix}; own it: file that part as one agent-ask with a recommendation, and fix the rest, if any")),
        r => after(r, "owned:")
            .map(|row| format!("owned by {row}: {fix}; get that work running, or fix it here")),
    }
}

/// A route line's tags split as triage_route reads them: each `#tag` appended to the text (` #a #b`),
/// the rest as the extra column, space-joined; `-` is no tag.
fn split_tags(tags: &str) -> (String, String) {
    let mut hashtags = String::new();
    let mut extra: Vec<&str> = Vec::new();
    for t in tags.split(is_ifs).filter(|t| !t.is_empty() && *t != "-") {
        if t.starts_with('#') {
            hashtags += &format!(" {t}");
        } else {
            extra.push(t);
        }
    }
    (hashtags, extra.join(" "))
}

/// `<dir>/*<ext>` as bash globs it: no dot-names, in the locale's order, each with its name less
/// `ext`; an entry that does not exist (a dangling link) is skipped, as `[ -e ]` skips it.
pub(crate) fn listed(dir: &str, ext: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let n = name.strip_suffix(ext)?.to_string();
                    let path = format!("{dir}/{name}");
                    (!name.starts_with('.') && std::fs::metadata(&path).is_ok())
                        .then_some((path, n))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| collate(&a.0, &b.0));
    out
}

/// A cause: `sha256sum`'s first 8 hex digits of `s`.
/// A route the table may name: route_note writes a note for each of these and says the rest.
fn route_known(r: &str) -> bool {
    matches!(r, "agent" | "script" | "alert")
        || after(r, "human:").is_some()
        || after(r, "owned:").is_some()
}

fn short_sha(s: &str) -> String {
    crate::sha256::hex(s.as_bytes())[..8].to_string()
}

/// watch_key: a title's key, `check(watch): <watch> tripped since` without the day; a row title is
/// its own key.
pub fn watch_key(title: &str) -> String {
    match title.strip_prefix("check(watch): ") {
        Some(_) => title.rsplit_once(' ').map_or(title, |(k, _)| k).to_string(),
        None => title.to_string(),
    }
}

/// coverage's owned half: for each `key TAB row` pair, why its owned route's row is not open (closed,
/// folded into another row, or on no board here), from a `notes board --json --id` feed; nothing
/// for an open row. A feed that cannot be read names every pair unchecked.
pub fn owned_closed(pairs: &str, feed: &str) -> String {
    let pairs: Vec<(&str, &str)> = pairs
        .split('\n')
        .map(|l| {
            let mut f = l.split('\t');
            (f.next().unwrap_or(""), f.next().unwrap_or(""))
        })
        .collect();
    let values: Result<Vec<Value>, _> = crate::json::stream(feed)
        .map(|r| r.map(|(v, _)| v))
        .collect();
    // `jq -e '.rows | type == "array"'`: every value indexable, the last one's rows an array
    let readable = match &values {
        Ok(vs) => {
            vs.iter().all(|v| matches!(v, Value::Obj(_) | Value::Null))
                && vs.last().and_then(rows_of).is_some()
        }
        Err(_) => false,
    };
    if !readable {
        return pairs
            .iter()
            .map(|(k, id)| {
                format!("{k} owned:{id} unchecked: notes board --json --id cannot be read\n")
            })
            .collect();
    }
    let mut out = String::new();
    for v in values.iter().flatten() {
        let Some(rows) = rows_of(v) else { break };
        for (key, id) in &pairs {
            let r: Vec<&Value> = rows
                .iter()
                .filter(|x| x.at("id").as_str() == Some(id))
                .collect();
            let open = r.iter().any(|x| x.at("state").as_str() != Some("done"));
            let dup = r.iter().map(|x| x.at("dup")).find(|d| d.truthy());
            out += &match (r.is_empty(), open, dup) {
                (true, _, _) => format!("{key} owned:{id} is on no board here\n"),
                (_, true, _) => String::new(),
                (_, _, Some(d)) => {
                    format!("{key} owned:{id} is closed, folded into {}\n", d.text())
                }
                (_, _, None) => format!("{key} owned:{id} is closed\n"),
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    /// A Ctx from_env reads off a scratch dir: its notes command does not exist, the rest defaults.
    fn ctx(s: &Scratch) -> Ctx {
        let d = s.0.display().to_string();
        let var = |k: &str| match k {
            "TRIAGE_ROUTES" => Some(format!("{d}/routes")),
            "TRIAGE_WATCH_STATE" => Some(format!("{d}/state")),
            "BENCH_SKILLS_DIR" => Some(format!("{d}/skills")),
            "BENCH_NOTES_CMD" => Some("no-such-notes-command".into()),
            _ => None,
        };
        Ctx::from_env(&var, &format!("{d}/watches")).unwrap()
    }

    #[test]
    fn settings_default_as_bash_reads_them() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let home = env(&[("HOME", "/h"), ("TRIAGE_ALERT_WATCH", "")]);
        assert_eq!(
            setting("TRIAGE_ROUTES", &home).unwrap(),
            "/h/.config/agentctl/triage-routes"
        );
        assert_eq!(
            setting("TRIAGE_ALERT_WATCH", &home).unwrap(),
            "alertmanager-fleet",
            "an empty value takes the default, as bash's := does"
        );
        let set = env(&[("TRIAGE_ROUTES", "/r"), ("TRIAGE_WATCHES", "/w")]);
        assert_eq!(setting("TRIAGE_ROUTES", &set).unwrap(), "/r");
        assert!(setting("TRIAGE_WATCH_STATE", &set).is_err(), "no HOME");
        assert!(setting("NOT_ONE", &home).is_err());
        let c = Ctx::from_env(&home, "/store/watches").unwrap();
        assert_eq!((c.watches.as_str(), c.system_skills), ("/store/watches", 6));
        let c = Ctx::from_env(&env(&[("HOME", "/h"), ("TRIAGE_WATCHES", "/w")]), "/s").unwrap();
        assert_eq!(c.watches, "/w");
        let bad = env(&[("HOME", "/h"), ("TRIAGE_SYSTEM_SKILLS", "six")]);
        assert!(Ctx::from_env(&bad, "/s").is_err());
    }

    #[test]
    fn settings_sh_is_safe_to_eval() {
        let sh = settings_sh();
        assert_eq!(sh.lines().count(), SETTINGS.len());
        assert!(sh.starts_with(": \"${TRIAGE_ROUTES:=$HOME/.config/agentctl/triage-routes}\"\n"));
        for (k, v) in SETTINGS {
            assert!(
                k.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'),
                "{k}"
            );
            let rest = v.strip_prefix("$HOME/").unwrap_or(v);
            assert!(
                !rest.contains(['$', '"', '`', '\\', '}', '\n']),
                "{k}'s default holds a shell character: {v}"
            );
        }
    }

    #[test]
    fn the_built_in_eres_read_board_keys() {
        let c = Ctx::from_env(&|k: &str| (k == "HOME").then(|| "/h".to_string()), "/s").unwrap();
        assert_eq!(
            c.key_watch("check(watch): spend tripped").as_deref(),
            Some("spend")
        );
        assert_eq!(
            c.key_watch("fix(x): deploy flipped red 2026-01-01")
                .as_deref(),
            Some("deploy")
        );
        assert_eq!(c.key_watch("fix(x): deploy failed"), None);
        assert!(c.reserved_ere.is_match("check(watch)"));
        assert!(c.reserved_ere.is_match("fix(hold)"));
        assert!(!c.reserved_ere.is_match("fix(spend)"));
    }

    fn routes(s: &Scratch, lines: &[&str]) {
        write(&s.0.join("routes"), &(lines.join("\n") + "\n"));
    }

    #[test]
    fn tab_read_collapses_tab_runs_as_bash_read_does() {
        assert_eq!(tab_read("\ta\t\tb\tc\td\t\t", 3), ["a", "b", "c\td"]);
        assert_eq!(tab_read("a", 3), ["a", "", ""]);
        assert_eq!(tab_read("", 2), ["", ""]);
    }

    #[test]
    fn comments_cut_as_the_awk_did() {
        assert_eq!(cut_comment("fix(x)  # note"), "fix(x)");
        assert_eq!(cut_comment("a#b # c"), "a#b");
        assert_eq!(cut_comment("plain"), "plain");
    }

    #[test]
    fn routed_texts_take_the_first_matching_line() {
        let s = Scratch::new("routes-routed");
        routes(
            &s,
            &[
                "# comment\tx\ty\tz",
                "^fix\\(a\tagent\t-\tfix-a",
                "a\thuman:k\t-\tfix-b",
                "nofix\tagent\t-\t",
            ],
        );
        let t = table_of(&s.0.join("routes").display().to_string());
        assert_eq!(t.len(), 2, "a comment and an empty fix are no lines");
        assert_eq!(
            routed(&t, "fix(a): x\nbare a\n\nnone\n", None),
            "agent\tfix(a): x\nhuman:k\tbare a\n"
        );
        assert_eq!(routed(&t, "none", Some("-")), "-\tnone\n");
        assert!(table_of("/no/such").is_empty());
    }

    #[test]
    fn a_route_hit_names_its_cause_note_and_tags() {
        let s = Scratch::new("routes-hit");
        routes(
            &s,
            &[
                "# a comment",
                "^fix.runner.: ([a-z-]+) is\tagent\tfleet-runners\tread #3\t#size/s extra -",
                "^check.watch.: spend\talert\t-\tpages",
                "lock\tagnet\t-\ttypo",
            ],
        );
        let mut c = ctx(&s);
        let out = c.triage_route(
            "fix(runner): alpha is FAILED: -\tx\t-\ncheck(watch): spend tripped since d\tt\t2\nlock held\tlock held\t3\n",
        );
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines[0], "fix(runner): alpha is FAILED: -\tx\t-\t-\t-\t",
            "a row whose text no line matches is unrouted"
        );
        assert_eq!(
            lines[1],
            format!(
                "check(watch): spend tripped since d\tt\t2\t-\t{}\t",
                short_sha("check(watch):spend")
            ),
            "an unrouted watch is a cause of its own"
        );
        assert_eq!(
            lines[2], "lock held\tlock held\t3\t-\t-\t",
            "an unknown route is unrouted"
        );
        let out = c.triage_route("k\tfix(runner): alpha is FAILED: -\t-");
        assert_eq!(
            out,
            format!(
                "k\tfix(runner): alpha is FAILED: -; fix with fleet-runners: read no.3 #size/s\t-\tagent\t{}\textra\n",
                short_sha("fix(runner):alpha")
            )
        );
        let out =
            c.triage_route("check(watch): spend tripped since d\tcheck(watch): spend tripped\t1");
        assert!(
            out.contains("; agent work, one ask for the human's part: pages; own it"),
            "{out}"
        );
        assert!(out.ends_with(&format!(
            "\talert\t{}\t\n",
            short_sha("^check.watch.: spend")
        )));
    }

    #[test]
    fn a_watch_fault_splits_its_cause() {
        let s = Scratch::new("routes-fault");
        write(
            &s.0.join("watches/runners.yaml"),
            "name: runners\nfault: '^([^:]+):'\n",
        );
        write(
            &s.0.join("state/runners.out"),
            "TRIP exit 1\nalpha: FAILED\n",
        );
        routes(&s, &[]);
        let mut c = ctx(&s);
        assert_eq!(c.watch_fault("runners"), "alpha");
        let out = c.triage_route("check(watch): runners tripped since d\tt\t-");
        assert!(
            out.contains(&short_sha("check(watch):runners fault:alpha")),
            "{out}"
        );
        write(&s.0.join("watches/q.yaml"), "fault: 'it''s (a b)'\n");
        write(&s.0.join("state/q.out"), "RED it's a b\n");
        assert_eq!(
            c.watch_fault("q"),
            "a_b",
            "'' is a quote; a space is an underscore"
        );
        assert_eq!(c.watch_fault("none"), "");
        let out = c.triage_route("check(watch): q tripped since d\tt\t-");
        assert!(
            out.contains(&short_sha("check(watch):q fault:a_b")),
            "a declared fault: wins over the RED line: {out}"
        );
    }

    // Negative control (ar-10498): a watch whose RED lines list what one ask decides (an alert
    // route's chain-epic_idle_h) declares a fault with a fixed group, so a first line that moves
    // keeps its cause and the standing ask owns the trip. Without it the human's answer to an ask
    // moved the first line and triage queued a new item for the new cause.
    #[test]
    fn a_fixed_fault_group_keeps_one_cause_as_red_lines_move() {
        let s = Scratch::new("routes-fixed-fault");
        routes(&s, &["^check.watch.: idle tripped\talert\t-\tpages"]);
        let mut c = ctx(&s);
        let cause = |c: &mut Ctx| {
            c.triage_route("check(watch): idle tripped since d\tcheck(watch): idle tripped\t-")
                .split('\t')
                .nth(4)
                .unwrap_or("")
                .to_string()
        };
        let red = |line: &str| {
            write(
                &s.0.join("state/idle.out"),
                &format!("TRIP exit 1\n{line}\n"),
            )
        };
        red("RED epic a/a-1: head a-2, blocked by ask Ab12Cd");
        let undeclared = cause(&mut c);
        red("RED epic a/a-1: head a-2, blocked by no owner");
        assert_ne!(
            cause(&mut c),
            undeclared,
            "undeclared, the first RED line keys the cause"
        );
        write(
            &s.0.join("watches/idle.yaml"),
            "name: idle\nfault: '^RED (epic) '\n",
        );
        let fixed = cause(&mut c);
        assert_eq!(fixed, short_sha("^check.watch.: idle tripped fault:epic"));
        red("RED epic b/b-9: head b-3, blocked by queued b-3");
        assert_eq!(
            cause(&mut c),
            fixed,
            "a moved RED line is the same decision"
        );
    }

    // Negative control (P3): a gc unit failure and a gc runner failure are one fault. The unit's
    // row names the runner's key as its fault, so both route to one cause; at HEAD they were two.
    #[test]
    fn a_symptom_takes_the_cause_of_the_fault_it_names() {
        let s = Scratch::new("routes-symptom");
        routes(
            &s,
            &[
                "^fix.runner.: ([a-z-]+) is\tagent\tfleet-runners\tread",
                "^fix.unit.: ([^ ]+) failed\tagent\t-\tunit",
            ],
        );
        let mut c = ctx(&s);
        let cause =
            |c: &mut Ctx, row: &str| tab_read(c.triage_route(row).trim_end_matches('\n'), 6);
        let runner = cause(
            &mut c,
            "fix(runner): gc is\tfix(runner): gc is FAILED: x\t#high",
        );
        assert_eq!(runner[4], short_sha("fix(runner):gc"));
        let unit = "fix(unit): agentctl@gc.service failed\tfix(unit): agentctl@gc.service failed: exit\t#high";
        let alone = cause(&mut c, unit);
        assert_eq!(
            alone[4],
            short_sha("fix(unit):agentctl@gc.service"),
            "no fault named: its own"
        );
        let joined = cause(&mut c, &format!("{unit}\tfix(runner): gc is"));
        assert_eq!(
            joined[4], runner[4],
            "one cause for the unit and its runner"
        );
        assert_eq!(joined[3], "agent", "the route stays the unit's own");
        assert!(
            joined[1].contains("fix: unit"),
            "and so does its note: {}",
            joined[1]
        );
        let nowhere = cause(&mut c, &format!("{unit}\tlock held"));
        assert_eq!(
            nowhere[4], alone[4],
            "a fault that routes nowhere leaves the row's own cause"
        );
    }

    #[test]
    fn a_symptom_takes_the_cause_its_fault_row_has_in_the_same_pass() {
        let s = Scratch::new("routes-symptom-peer");
        write(&s.0.join("watches/nightly.yaml"), "name: nightly\n");
        routes(
            &s,
            &["^check.watch.: nightly tripped since d: boom\tagent\t-\tread"],
        );
        let mut c = ctx(&s);
        let watch = "check(watch): nightly tripped since\tcheck(watch): nightly tripped since d: boom\t#high";
        let hold = "fix(hold): liveness-1 went red\tfix(hold): liveness-1 went red after x\t#high\tcheck(watch): nightly tripped since";
        let alone = tab_read(c.triage_route(hold).trim_end_matches('\n'), 6)[4].clone();
        assert_eq!(
            alone,
            short_sha("check(watch):nightly"),
            "no fault row: the fault's key alone"
        );
        let both = c.triage_route(&format!("{watch}\n{hold}\n"));
        let causes: Vec<String> = both.lines().map(|l| tab_read(l, 6)[4].clone()).collect();
        assert_eq!(
            causes[0],
            short_sha("^check.watch.: nightly tripped since d: boom")
        );
        assert_eq!(
            causes[1], causes[0],
            "the watch row's own cause, as routed from its text"
        );
    }

    #[test]
    fn a_watch_red_is_keyed_on_its_red_lines_less_their_numbers() {
        let s = Scratch::new("routes-red-sig");
        write(&s.0.join("watches/nightly.yaml"), "name: nightly\n");
        routes(&s, &[]);
        let mut c = ctx(&s);
        let row = "check(watch): nightly tripped since d\tt\t-";
        let cause = |c: &mut Ctx, out: &str| {
            write(&s.0.join("state/nightly.out"), out);
            tab_read(c.triage_route(row).trim_end_matches('\n'), 6)[4].clone()
        };
        let url = "https://github.com/o/r/actions/runs";
        let failed = cause(&mut c, &format!("TRIP exit 1 (want 0)\nRED Tests (all) on main: failure (last green 2026-12-10, 1 red since) {url}/48724962381\nOK  Soak (all) on main: green 9 h ago {url}/1\n"));
        assert_eq!(
            failed,
            short_sha(&format!("check(watch):nightly red:RED Tests (all) on main: failure (last green N-N-N, N red since) {url}/H"))
        );
        let again = cause(&mut c, &format!("TRIP exit 1 (want 0)\nRED Tests (all) on main: failure (last green 2026-12-10, 2 red since) {url}/48799999999\nOK  Soak (all) on main: green 1 h ago {url}/2\n"));
        assert_eq!(failed, again, "a new run id, count or age is the same red");
        let stale = cause(
            &mut c,
            &format!(
                "TRIP exit 1 (want 0)\nRED Tests (all) on main: green 31 h ago {url}/46231564823\n"
            ),
        );
        assert_ne!(failed, stale, "another RED line is another red");
        let both = cause(&mut c, &format!("RED Tests (all) on main: green 31 h ago {url}/46239999999\nRED Soak (all) on main: cancelled (3 red, no green in view) {url}/5\n"));
        assert_eq!(
            both, stale,
            "the first RED line keys it, as it does the row's why"
        );
        let sha = |c: &mut Ctx, id: &str| cause(c, &format!("RED soak failed on {id}\n"));
        assert_eq!(
            sha(&mut c, "a1b2c3d"),
            sha(&mut c, "e4f5a6b"),
            "a hex id is not part of it"
        );
        write(
            &s.0.join("watches/nightly.yaml"),
            "name: nightly\nfault: '^NOPE ([a-z]+)'\n",
        );
        assert_eq!(
            sha(&mut c, "a1b2c3d"),
            short_sha("check(watch):nightly"),
            "a declared fault: that does not match keys on the name, as before"
        );
        write(&s.0.join("watches/nightly.yaml"), "name: nightly\n");
        let none = cause(&mut c, "TRIP exit 1 (want 0)\nprobe timed out\n");
        assert_eq!(
            none,
            short_sha("check(watch):nightly"),
            "evidence with no RED line keys on the name, as before"
        );
    }

    #[test]
    fn a_watch_with_no_red_line_is_keyed_on_its_failing_route() {
        let s = Scratch::new("routes-fail-sig");
        write(&s.0.join("watches/free-routes.yaml"), "name: free-routes\n");
        routes(&s, &[]);
        let mut c = ctx(&s);
        let row = "check(watch): free-routes tripped since d\tt\t-";
        let cause = |c: &mut Ctx, out: &str| {
            write(&s.0.join("state/free-routes.out"), out);
            tab_read(c.triage_route(row).trim_end_matches('\n'), 6)[4].clone()
        };
        // llm-probe admit's evidence: an indented stage line, then one FAIL line a route
        let admit = |route: &str, secs: &str| {
            format!("TRIP exit 1 (want 0)\nPASS free-llama (llama-3.3-70b)\nadmit {route} (m-5)\n  chat    FAIL: 000 in {secs}s: curl: (28) timed out\nFAIL {route} (m-5): chat\nadmit: 4 of 5 routes passed, negative control ok\n")
        };
        let mistral = cause(&mut c, &admit("free-mistral-large", "120.001302"));
        assert_eq!(
            mistral,
            short_sha("check(watch):free-routes red:FAIL free-mistral-large")
        );
        assert_eq!(
            mistral,
            cause(&mut c, &admit("free-mistral-large", "119.4")),
            "the same route failing again is the same cause"
        );
        let other = cause(&mut c, &admit("free-other", "120.001302"));
        assert_ne!(mistral, other, "another route failing is another cause");
        assert_ne!(
            cause(&mut c, &admit("free-llama-3", "1")),
            cause(&mut c, &admit("free-llama-4", "1")),
            "a number in the route is part of its name"
        );
        let both = "FAIL free-glm: chat, cost\nFAIL free-other (m): tools\n";
        assert_eq!(
            cause(&mut c, both),
            short_sha("check(watch):free-routes red:FAIL free-glm"),
            "the first FAIL line's route, in either llm-probe form"
        );
        assert_eq!(
            cause(&mut c, "RED stage b\nFAIL free-other (m): chat\n"),
            short_sha("check(watch):free-routes red:RED stage b"),
            "a RED line keys it as before"
        );
        assert_eq!(
            cause(
                &mut c,
                "TRIP exit 1 (want 0)\n  chat    FAIL: 000\nFAILED free-x: y\nFAIL  jq is not installed\nFAIL 3 maps drifted\n"
            ),
            short_sha("check(watch):free-routes"),
            "no llm-probe FAIL line keys on the name, as before"
        );
        write(
            &s.0.join("watches/free-routes.yaml"),
            "name: free-routes\nfault: '^NOPE (x)'\n",
        );
        assert_eq!(
            cause(&mut c, &admit("free-other", "1")),
            short_sha("check(watch):free-routes"),
            "a declared fault: owns the cause, matched or not"
        );
    }

    #[test]
    fn a_routed_row_loads_its_systems_skills() {
        let s = Scratch::new("routes-system");
        write(
            &s.0.join("watches/w.yaml"),
            "name: w\nsystem: [ci, \"tests\"] # why\n",
        );
        write(
            &s.0.join("skills/b-ci/SKILL.md"),
            "---\nname: b\nmetadata:\n  system: [ci]\n---\n",
        );
        write(
            &s.0.join("skills/a-tests/SKILL.md"),
            "---\nmetadata:\n  system: tests\n---\n",
        );
        write(
            &s.0.join("skills/fix-red/SKILL.md"),
            "---\nmetadata:\n  system: ci\n---\n",
        );
        write(
            &s.0.join("skills/own/SKILL.md"),
            "---\nmetadata:\n  system: ci\n---\n",
        );
        write(
            &s.0.join("skills/after/SKILL.md"),
            "---\n---\n  system: ci\n",
        );
        routes(&s, &["^check.watch.: w \tagent\town\tfix it"]);
        let mut c = ctx(&s);
        assert_eq!(c.watch_system_ids("w"), "ci tests");
        let out = c.triage_route("check(watch): w tripped since d\tcheck(watch): w tripped\t-");
        assert!(
            out.contains(
                "; fix with own: fix it; system ci tests: load fix-red and a-tests, b-ci\t"
            ),
            "{out}"
        );
    }

    #[test]
    fn an_alert_reads_its_rules_systems_else_the_watchs() {
        let s = Scratch::new("routes-alert");
        write(
            &s.0.join("state/alertmanager-fleet.out"),
            "systems: Disk=storage,Bad_Id,storage Other=x\n",
        );
        write(
            &s.0.join("watches/alertmanager-fleet.yaml"),
            "system: obs\n",
        );
        let c = ctx(&s);
        assert_eq!(c.alert_system_ids("Disk"), "storage");
        assert_eq!(c.alert_system_ids("None"), "");
        routes(&s, &["^check.alert.: \talert\t-\tpage"]);
        let mut c = ctx(&s);
        let out = c.triage_route("check(alert): None h firing\tcheck(alert): None h firing\t-");
        assert!(out.contains("; system obs: load fix-red\t"), "{out}");
    }

    #[test]
    fn titles_keys_and_shapes() {
        let s = Scratch::new("routes-title");
        let c = ctx(&s);
        let t = c.watch_title("spend", "1767268800");
        assert!(t.starts_with("check(watch): spend tripped since 20"), "{t}");
        assert_eq!(watch_key(&t), "check(watch): spend tripped since");
        assert_eq!(
            watch_key("fix(x): w flipped red 2026-01-01"),
            "fix(x): w flipped red 2026-01-01"
        );
        assert_eq!(
            c.triage_shape("runner", "alpha"),
            "fix(runner): alpha is FAILED: -"
        );
        assert_eq!(c.triage_shape("nope", "x"), "");
        assert_eq!(
            c.key_watch("check(watch): spend tripped").as_deref(),
            Some("spend")
        );
        assert_eq!(
            c.key_watch("fix(x): w flipped red 2026-01-01").as_deref(),
            Some("w")
        );
        assert_eq!(c.key_watch("fix(runner): a is"), None);
        // a row: the notes command cannot answer is the plain row; a reserved prefix is never asked
        write(&s.0.join("watches/r.yaml"), "row: 'fix(hold)'\n");
        assert_eq!(c.watch_row("r"), "");
        write(&s.0.join("watches/r.yaml"), "row: fix(area) # c\n");
        assert_eq!(c.watch_row("r"), "", "no notes: the plain row");
    }

    #[test]
    fn coverage_names_each_unresolved_watch_and_runner_then_owned_pairs() {
        let s = Scratch::new("routes-cov");
        write(
            &s.0.join("watches/standing.yaml"),
            "name: standing\nexpiry: null\n",
        );
        write(
            &s.0.join("watches/bake.yaml"),
            "expiry: 2026-11-07T00:00:00Z\n",
        );
        write(&s.0.join("watches/other.yaml"), "name: other\n");
        write(&s.0.join("agents/alpha.conf"), "");
        routes(
            &s,
            &[
                "^check.watch.: standing tripped\towned:ar-1\t-\tpages\t-",
                "^check.watch.: ([a-z0-9-]+) tripped\tagent\t-\tany\t-",
                "^fix.hold.: ([a-z0-9-]+) went red\tagent\t-\tfix it\t-",
            ],
        );
        let mut c = ctx(&s);
        let agents = s.0.join("agents").display().to_string();
        assert_eq!(
            c.triage_coverage(&agents),
            "watch other\nrunner alpha\nwatch standing\tar-1\n"
        );
        assert_eq!(
            c.triage_lookup(&["watch other".into(), "x".into()]),
            "watch other\tagent\t-\t-\nx\t-\t-\t\n"
        );
        assert_eq!(
            ctx(&s).coverage(&agents, "echo alpha SKILL=x"),
            "skill alpha SKILL=x\nwatch other\nrunner alpha\nwatch standing owned:ar-1 unchecked: notes board --json --id cannot be read\n",
            "the SKILL lines, the unrouted keys, then the owned rows off a feed its notes cannot read"
        );
        let e = Scratch::new("routes-cov-empty");
        assert_eq!(ctx(&e).triage_coverage("/no/such/dir"), "");
        assert_eq!(
            ctx(&e).coverage("/no/such/dir", "false"),
            "",
            "exit 1 with nothing said is clean"
        );
        assert_eq!(ctx(&e).coverage("/no/such/dir", ""), "");
        assert_eq!(
            ctx(&e).coverage("/no/such/dir", "/no/such/cmd"),
            "skill the SKILL check failed: \n",
            "a check that cannot run is not a clean one"
        );
    }

    #[test]
    fn owned_rows_read_closed_folded_missing_or_unchecked() {
        let pairs = "watch a\tar-1\nwatch b\tar-2\nwatch c\tar-3\nwatch d\tar-4";
        let feed = r#"{"rows": [{"id": "ar-1", "state": "done", "dup": null},
            {"id": "ar-2", "state": "done", "dup": "ar-9"},
            {"id": "ar-4", "state": "done"}, {"id": "ar-4", "state": "doing"}]}"#;
        assert_eq!(
            owned_closed(pairs, feed),
            "watch a owned:ar-1 is closed\nwatch b owned:ar-2 is closed, folded into ar-9\nwatch c owned:ar-3 is on no board here\n"
        );
        let twice = r#"{"rows": [{"id": "ar-1", "state": "doing", "state": "done"}]}"#;
        assert_eq!(
            owned_closed("watch a\tar-1", twice),
            "watch a owned:ar-1 is closed\n",
            "a repeated key reads its last value, as jq does"
        );
        for bad in ["", "{", r#"{"rows": 1}"#] {
            assert_eq!(
                owned_closed("watch a\tar-1", bad),
                "watch a owned:ar-1 unchecked: notes board --json --id cannot be read\n"
            );
        }
    }
}
