//! The modes: `--overrides`, `--words`, `--docs`, `--systems`, `--ratchet`, and the corpus run
//! behind the report, `--json`, `--lint` and `--write-lint-baseline`.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};

use super::drive::{find_agents, find_commands, freezable};
use super::statics::system_raw;
use super::usage::{find_skills, pinned};
use super::{
    basename, dirname, expand, git, is_repo_root, lines, out, out_raw, pad, read, sort_u, split4,
    Ctx, Mode,
};
use crate::ere::{self, Ere};
use crate::json::{self, Value};

/// A JSON array of the strings given.
fn strs<S: AsRef<str>>(v: &[S]) -> Value {
    Value::Arr(v.iter().map(|s| Value::Str(s.as_ref().to_string())).collect())
}

/// Every object's keys sorted, as `jq -S` prints them.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Obj(kv) => {
            let mut kv: Vec<(String, Value)> = kv.iter().map(|(k, v)| (k.clone(), sorted(v))).collect();
            kv.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Obj(kv)
        }
        Value::Arr(a) => Value::Arr(a.iter().map(sorted).collect()),
        o => o.clone(),
    }
}

/// The names in a list, "none" when there are none.
fn list(v: &[String]) -> String {
    if v.is_empty() {
        "none".into()
    } else {
        v.join(" ")
    }
}

/// `LC_ALL=C sort -u` of a text's lines.
fn c_sort_u(text: &str) -> Vec<String> {
    let mut v: Vec<String> = lines(text).iter().map(|l| l.to_string()).collect();
    v.sort();
    v.dedup();
    v
}

/// One row the systems report reads: a skill or a watch, the ids it names, and whether it is a pass.
struct Row {
    kind: &'static str,
    name: String,
    ids: Vec<String>,
    pass: bool,
}

impl Ctx {
    /// `--overrides`: which listed skills go name-only and which come back, from the use counts.
    pub(super) fn overrides(&mut self) -> i32 {
        if !Path::new(&self.settings).is_file() {
            eprintln!("skill-drift --overrides: no settings file {}", self.settings);
            return 2;
        }
        let Some(cur) = self.overrides_of() else {
            eprintln!("skill-drift --overrides: {} does not parse", self.settings);
            return 2;
        };
        let days = self.toggle_days;
        self.load_usage(days, false);
        if self.used.is_empty() {
            eprintln!("skill-drift --overrides: no use counted in {days}d of transcripts, which is not the same as nothing used");
            return 2;
        }
        if !self.usage_covered() {
            eprintln!(
                "skill-drift --overrides: {}",
                self.usage_note(days, "a skill used before then would read as unused")
            );
            return 3;
        }
        // Where a reader or a runner is sent to a skill. Not lessons, anchors or memory: they are
        // history, and a skill named in prose there is not routed.
        let (h, ac, sk) = (&self.home, &self.agentctl, &self.skills);
        let mut route = vec![
            self.claude_md.clone(),
            format!("{}/CLAUDE.md", self.publ),
            format!("{}/AGENTS.md", self.priv_),
        ];
        for pat in [
            format!("{sk}/*/SKILL.md"),
            format!("{h}/.local/src/docs/*.md"),
            format!("{ac}/*.md"),
            format!("{ac}/triage-routes"),
            format!("{ac}/agents/*.conf"),
            format!("{ac}/roles/*"),
            format!("{ac}/prompts/*"),
            format!("{}/.config/rulesync-global/.rulesync/rules/*.md", self.priv_),
        ] {
            route.extend(expand(&pat));
        }
        route.retain(|f| Path::new(f).is_file());
        self.route_docs = route;
        let state: HashMap<String, String> =
            cur.entries().iter().map(|(k, v)| (k.clone(), v.text())).collect();
        let mut names: Vec<String> = expand(&format!("{sk}/*/SKILL.md"))
            .iter()
            .filter(|f| Path::new(f).exists())
            .map(|f| basename(&dirname(f)).to_string())
            .collect();
        names.extend(state.iter().filter(|(_, v)| *v == "name-only").map(|(k, _)| k.clone()));
        sort_u(&mut names);
        // A paths-scoped or model-disabled skill (pinned) has its own listing rule; the toggle
        // leaves it alone.
        let max = self.toggle_max;
        let (mut hide, mut restore) = (Vec::new(), Vec::new());
        for s in names {
            let f = format!("{}/{s}/SKILL.md", self.skills);
            let st = state.get(&s).map_or("listed", String::as_str);
            let n = self.used.get(&s).copied().unwrap_or(0);
            if n > max * 2 {
                if st == "name-only" && !pinned(&f) {
                    restore.push(s);
                }
            } else if n <= max && st == "listed" && Path::new(&f).is_file() && !pinned(&f) && !self.routed(&s) {
                hide.push(s);
            }
        }
        if self.json {
            let mut so = Value::Obj(
                cur.entries()
                    .iter()
                    .filter(|(k, _)| !restore.contains(k))
                    .cloned()
                    .collect(),
            );
            for s in &hide {
                so.put(s, Value::Str("name-only".into()));
            }
            let doc = Value::obj(vec![
                ("days", Value::Num(days as f64)),
                ("max", Value::Num(max as f64)),
                ("hide", strs(&hide)),
                ("restore", strs(&restore)),
                ("skillOverrides", so),
            ]);
            out(&sorted(&doc).to_json());
        } else {
            out(&format!(
                "skill overrides over {days}d, name-only at {max} sessions or fewer, listed past {}: hide {} [{}], restore {} [{}]",
                max * 2,
                hide.len(),
                hide.join(" "),
                restore.len(),
                restore.join(" ")
            ));
        }
        0
    }

    /// `--words DIR`: the retired names in one checkout's tracked files.
    pub(super) fn words(&mut self) -> i32 {
        self.load_names();
        if self.name_say.is_empty() {
            eprintln!(
                "skill-drift --words: no retired name read from {} - refusing to report success",
                self.retired_list
            );
            return 2;
        }
        let dir = self.lint_dir.clone();
        self.check_names(&dir);
        for f in &self.findings {
            let (t, s, p, d) = split4(f);
            out(&format!("  {} {} {} {d}", pad(t, 6), pad(s, 60), pad(p, 30)));
        }
        out(&format!(
            "skill-drift --words: {} finding(s), {} retired name(s), in {dir}",
            self.findings.len(),
            self.name_say.len()
        ));
        i32::from(!self.findings.is_empty())
    }

    /// `--docs [--json]`: the instruction and doc homes against the tree they describe.
    pub(super) fn docs(&mut self) -> i32 {
        let mut ndocs = 0;
        self.check_words_defs();
        for f in self.doc_set() {
            ndocs += 1;
            let label = self.tilde(&f);
            let text = read(&f).unwrap_or_default();
            self.check_paths(&label, &text);
            self.check_cmds(&label, &text);
            self.admit(&label, &f, &text);
            self.check_knob(&label, &text);
            self.check_lineref(&label, &f, &text);
            self.check_words(&label, &f, &text);
        }
        // The retired names in both repos' tracked files; a fixture run (DRIFT_DOCS) reads only
        // its docs.
        if self.drift_docs.is_empty() {
            self.load_names();
            if self.name_say.is_empty() {
                let l = self.tilde(&self.retired_list);
                self.add("WORDS", &l, "list", "no retired name was read, so no name is checked in code");
            }
            for r in [self.publ.clone(), self.priv_.clone()] {
                if is_repo_root(&r) {
                    self.check_names(&r);
                }
            }
        }
        // A run that scanned nothing is a failure, never a clean report.
        if ndocs == 0 {
            eprintln!("skill-drift --docs: no docs found - refusing to report success");
            return 2;
        }
        let n = self.findings.len();
        if self.json {
            let rows: Vec<Value> = self
                .findings
                .iter()
                .filter(|f| !f.is_empty())
                .map(|f| {
                    let (t, s, p, d) = split4(f);
                    Value::obj(vec![
                        ("type", Value::Str(t.into())),
                        ("doc", Value::Str(s.into())),
                        ("item", Value::Str(p.into())),
                        ("detail", Value::Str(d.into())),
                    ])
                })
                .collect();
            let doc = Value::obj(vec![
                ("docs", Value::Num(ndocs as f64)),
                ("drift", Value::Num(rows.len() as f64)),
                ("findings", Value::Arr(rows)),
            ]);
            out(&doc.to_json());
        } else {
            for f in &self.findings {
                let (t, s, p, d) = split4(f);
                out(&format!("  {} {} {} {d}", pad(t, 9), pad(s, 60), pad(p, 50)));
            }
            out(&format!("skill-drift --docs: {n} finding(s) across {ndocs} doc(s)"));
        }
        i32::from(n > 0)
    }

    /// `--systems [--json]`: each system with the skills, passes, watches and red owner that serve
    /// it, derived from what each skill and watch declares, never a table of its own.
    pub(super) fn systems(&mut self) -> i32 {
        // Only here: --lint runs from a checkout of the tool alone, with no registry beside it.
        let watches = agent_core::store::env_dir("SKILL_WATCHES", "watches")
            .to_string_lossy()
            .into_owned();
        if self.systems_blank() {
            eprintln!("skill-drift --systems: no Systems table read from {}", self.systems_doc);
            return 2;
        }
        let ids_of = |raw: &str, cut: &[char]| -> Vec<String> {
            raw.chars()
                .filter(|c| !cut.contains(c))
                .collect::<String>()
                .split(' ')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        };
        let mut rows: Vec<Row> = Vec::new();
        for f in expand(&format!("{}/*/SKILL.md", self.skills)) {
            if !Path::new(&f).is_file() {
                continue;
            }
            let text = read(&f).unwrap_or_default();
            rows.push(Row {
                kind: "skill",
                name: basename(&dirname(&f)).to_string(),
                ids: ids_of(&system_raw(&text), &['[', ']', ',']),
                pass: text.contains("analysis-streams.md"),
            });
        }
        if rows.is_empty() {
            eprintln!("skill-drift --systems: no skill under {}", self.skills);
            return 2;
        }
        let comment = Ere::new("[[:space:]]*#.*$");
        let mut keys: Vec<String> = Vec::new();
        for f in expand(&format!("{watches}/*.yaml")) {
            if !Path::new(&f).is_file() {
                continue;
            }
            let w = basename(&f).strip_suffix(".yaml").unwrap_or(basename(&f)).to_string();
            let text = read(&f).unwrap_or_default();
            let raw = lines(&text)
                .iter()
                .find_map(|l| l.strip_prefix("system:"))
                .map(|v| comment.replace(v.trim_start(), "", false))
                .unwrap_or_default();
            let ids = ids_of(&raw, &['[', ']', ',', '"', '\'']);
            if !ids.is_empty() {
                keys.push(format!("watch {w}"));
            }
            rows.push(Row { kind: "watch", name: w, ids, pass: false });
        }
        // The route table has one reader, fleet-triage's; one call answers every watch with a system.
        let mut skill_of: HashMap<String, String> = HashMap::new();
        if !keys.is_empty() {
            let o = crate::output(
                Command::new(&self.fleet_triage)
                    .arg("triage")
                    .arg("--route")
                    .args(&keys)
                    .stdin(Stdio::null())
                    .stderr(Stdio::inherit()),
            );
            let Some(o) = o.ok().filter(|o| o.status.success()) else {
                eprintln!(
                    "skill-drift --systems: {} triage --route failed, so no red owner was read",
                    self.fleet_triage
                );
                return 2;
            };
            for l in String::from_utf8_lossy(&o.stdout).split('\n') {
                let p: Vec<&str> = l.split('\t').collect();
                if p.len() >= 3 {
                    let k = p[0].strip_prefix("watch ").unwrap_or(p[0]);
                    skill_of.insert(k.to_string(), p[2].to_string());
                }
            }
        }
        let mut sys: Vec<String> = self
            .system_ids
            .iter()
            .chain(&self.own_ids)
            .filter(|s| !s.is_empty())
            .cloned()
            .collect();
        sys.sort();
        sys.dedup();
        let has = |r: &Row, id: &str| r.ids.iter().any(|x| x == id);
        let skills: Vec<&Row> = rows.iter().filter(|r| r.kind == "skill").collect();
        let watch_rows: Vec<&Row> = rows.iter().filter(|r| r.kind == "watch").collect();
        let names = |rs: &[&Row], f: &dyn Fn(&Row) -> bool| -> Vec<String> {
            rs.iter().filter(|r| f(r)).map(|r| r.name.clone()).collect()
        };
        let mut systems: Vec<(String, [Vec<String>; 4])> = Vec::new();
        for id in sys.iter().map(String::as_str) {
            let w = names(&watch_rows, &|r: &Row| has(r, id));
            let mut owner: Vec<String> = w
                .iter()
                .map(|n| match skill_of.get(n).map(String::as_str) {
                    None | Some("-") => "fix-red".to_string(),
                    Some(s) => s.to_string(),
                })
                .collect();
            owner.sort();
            owner.dedup();
            if owner.is_empty() {
                owner.push("fix-red".into());
            }
            let sk = names(&skills, &|r: &Row| has(r, id));
            let pass = names(&skills, &|r: &Row| r.pass && has(r, id));
            systems.push((id.to_string(), [sk, pass, w, owner]));
        }
        let any = names(&skills, &|r: &Row| r.ids.len() == 1 && r.ids[0] == "any");
        let none_sk = names(&skills, &|r: &Row| r.ids.is_empty());
        let none_wa = names(&watch_rows, &|r: &Row| r.ids.is_empty());
        let unknown: Vec<(&str, &str, &str)> = rows
            .iter()
            .flat_map(|r| {
                r.ids
                    .iter()
                    .filter(|i| *i != "any" && !sys.contains(*i))
                    .map(move |i| (r.kind, r.name.as_str(), i.as_str()))
            })
            .collect();
        let no_skill: Vec<String> = systems
            .iter()
            .filter(|s| s.1[0].is_empty())
            .map(|s| s.0.clone())
            .collect();
        if self.json {
            let doc = Value::obj(vec![
                (
                    "systems",
                    Value::Arr(
                        systems
                            .iter()
                            .map(|(id, [sk, pass, w, owner])| {
                                Value::obj(vec![
                                    ("id", Value::Str(id.clone())),
                                    ("skills", strs(sk)),
                                    ("pass", strs(pass)),
                                    ("watches", strs(w)),
                                    ("red_owner", strs(owner)),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("any", strs(&any)),
                ("no_system", Value::obj(vec![("skills", strs(&none_sk)), ("watches", strs(&none_wa))])),
                (
                    "unknown",
                    Value::Arr(
                        unknown
                            .iter()
                            .map(|(k, n, s)| {
                                Value::obj(vec![
                                    ("kind", Value::Str(k.to_string())),
                                    ("name", Value::Str(n.to_string())),
                                    ("system", Value::Str(s.to_string())),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("no_skill", strs(&no_skill)),
            ]);
            out(&doc.to_json());
            return 0;
        }
        for (id, [sk, pass, w, owner]) in &systems {
            out(id);
            out(&format!("  skills     {}", list(sk)));
            out(&format!("  pass       {}", list(pass)));
            out(&format!("  watches    {}", list(w)));
            out(&format!("  red owner  {}", list(owner)));
        }
        out("");
        out(&format!("every system ([any]): {} skill(s): {}", any.len(), list(&any)));
        if !none_sk.is_empty() {
            out(&format!("skills naming no system: {}", list(&none_sk)));
        }
        let tail = if none_wa.is_empty() { String::new() } else { format!(": {}", list(&none_wa)) };
        out(&format!("watches naming no system: {}{tail}", none_wa.len()));
        for (k, n, s) in &unknown {
            out(&format!("unknown system id: {k} {n} names {s}"));
        }
        out(&format!(
            "systems with no skill: {} of {}: {}",
            no_skill.len(),
            systems.len(),
            list(&no_skill)
        ));
        0
    }

    /// `--ratchet [DIR] [BASE]`: the lint baseline is shrink-only. A baseline missing at the merge
    /// base counts as empty, so every line is an added line: this fails closed.
    pub(super) fn ratchet(&mut self) -> i32 {
        let dir = self.lint_dir.as_str();
        let Some(mb) = git(dir, &["merge-base", &self.ratchet_base, "HEAD"]) else {
            eprintln!(
                "skill-ratchet: no merge base with {} (shallow clone?) - refusing to report success",
                self.ratchet_base
            );
            return 2;
        };
        let short: String = mb.chars().take(8).collect();
        let old: HashSet<String> = c_sort_u(
            &git(dir, &["show", &format!("{mb}:tests/skill-lint.baseline")]).unwrap_or_default(),
        )
        .into_iter()
        .collect();
        let added: Vec<String> = c_sort_u(&read(&self.lint_baseline).unwrap_or_default())
            .into_iter()
            .filter(|l| !l.is_empty() && !old.contains(l))
            .collect();
        if added.is_empty() {
            out(&format!("skill-ratchet: no baseline line added since {short}"));
            return 0;
        }
        let raise = git(
            dir,
            &[
                "log",
                &format!("{mb}..HEAD"),
                "--format=%(trailers:key=Skill-Baseline-Raise,valueonly)",
            ],
        )
        .unwrap_or_default();
        let raise = lines(&raise).into_iter().find(|l| !l.is_empty()).unwrap_or("").to_string();
        for l in &added {
            out(&format!("  ADDED  {l}"));
        }
        if !raise.is_empty() {
            out(&format!(
                "skill-ratchet: {} line(s) added under Skill-Baseline-Raise: {raise}",
                added.len()
            ));
            return 0;
        }
        out(&format!(
            "\nskill-ratchet: {} line(s) added since {short}. Fix the finding instead. A new check freezing old debt says so with a commit trailer, Skill-Baseline-Raise: <why>.",
            added.len()
        ));
        1
    }

    /// The report, `--json`, `--lint` and `--write-lint-baseline`: one corpus run, then its form.
    pub(super) fn corpus(&mut self) -> i32 {
        if matches!(self.mode, Mode::Lint | Mode::WriteBaseline) {
            let profile = self.profile.clone();
            let dir = self.lint_dir.clone();
            self.run_static(&profile, &[format!("{dir}/.claude/skills")]);
            self.run_entries(&[dir]);
        } else {
            self.report_checks();
        }
        // Sorted, so two runs list their findings in the same order.
        self.findings.sort_by(|a, b| ere::collate(a, b));
        match self.mode {
            Mode::WriteBaseline => self.write_baseline(),
            Mode::Lint => self.lint(),
            Mode::Json => self.json_out(),
            _ => self.report(),
        }
    }

    fn report_checks(&mut self) {
        // One namespace: the dotfiles pair feed one flat ~/.claude/skills.
        let roots = [format!("{}/.claude/skills", self.publ), format!("{}/.claude/skills", self.priv_)];
        self.run_static("full", &roots);
        self.run_entries(&[self.publ.clone(), self.priv_.clone()]);
        let days = self.usage_days;
        self.load_usage(days, true);
        if !self.usage_covered() {
            eprintln!("skill-drift: {}", self.usage_note(days, "UNUSED and RETIRE are not judged"));
        }
        self.load_replaces();
        self.load_nameonly();
        for d in self.deployed_skill_dirs() {
            let s = basename(&d).to_string();
            let f = format!("{d}/SKILL.md");
            let text = read(&f).unwrap_or_default();
            self.check_paths(&s, &text);
            self.check_cmds(&s, &text);
            self.check_knob(&s, &text);
            self.check_lineref(&s, &f, &text);
            self.check_stale(&s, &text);
            self.check_unused(&s);
            self.check_bypass(&s);
        }
        self.check_promote();
        let (p, q) = (self.publ.clone(), self.priv_.clone());
        self.check_undeployed(&p, "public");
        self.check_undeployed(&q, "private");
        self.check_registration();
        self.check_listing();
    }

    fn write_baseline(&self) -> i32 {
        let path = &self.lint_baseline;
        let _ = std::fs::create_dir_all(dirname(path));
        let mut rows: Vec<String> = self
            .findings
            .iter()
            .map(|f| split4(f.as_str()))
            .filter(|(t, s, _, _)| freezable(t, s))
            .map(|(t, s, _, _)| format!("{t}|{s}"))
            .collect();
        rows.sort();
        rows.dedup();
        let body: String = rows.iter().map(|r| format!("{r}\n")).collect();
        if let Err(e) = std::fs::write(path, body) {
            eprintln!("skill-lint: cannot write {path}: {e}");
            return 1;
        }
        out(&format!("skill-lint: baselined {} finding(s) -> {path}", rows.len()));
        0
    }

    fn lint(&self) -> i32 {
        let base_text = read(&self.lint_baseline);
        let base: HashSet<&str> = base_text.as_deref().map(lines).unwrap_or_default().into_iter().collect();
        let mut errs = 0;
        let mut current: HashSet<String> = HashSet::new();
        for f in &self.findings {
            let (t, s, p, d) = split4(f);
            let key = format!("{t}|{s}");
            let known = freezable(t, s) && base.contains(key.as_str());
            current.insert(key);
            if known {
                continue; // known debt, tracked in the baseline
            }
            out(&format!("  FAIL  {} {} {} {d}", pad(t, 13), pad(s, 24), pad(p, 24)));
            errs += 1;
        }
        // A line whose debt is gone would let that debt back in unnoticed. A warning, not a
        // failure: the fix is one deleted line, and it should not hold up unrelated work.
        let gha = crate::env_set("GITHUB_ACTIONS").is_some();
        let warn = if gha { "::warning::" } else { "" };
        for l in base_text.as_deref().map(lines).unwrap_or_default() {
            if !l.is_empty() && !current.contains(l) {
                out(&format!("{warn}skill-lint: stale baseline line, delete it: {l}"));
            }
        }
        // Said on every run, so a pass in the public repo's CI is not read as the whole SYSTEM check.
        if self.profile == "full" && !self.map_read && self.map_bad.is_empty() {
            let notice = if gha { "::notice::" } else { "" };
            out(&format!("{notice}skill-lint: no project map readable, so a metadata.system id outside the systems.md table was checked for form only"));
        }
        let dir = &self.lint_dir;
        let scanned = find_skills(&format!("{dir}/.claude/skills")).len();
        let entries = find_commands(dir).len() + find_agents(dir).len();
        // An empty input list is a FAILURE, not a clean run: a lint that scans nothing and says
        // "all good" is a silent success. --allow-empty is the caller saying so in advance: a game
        // repo whose only skills are generated and untracked.
        if scanned + entries == 0 {
            if self.allow_empty && errs == 0 {
                out(&format!("skill-lint: no skills, commands or agents under {dir}/.claude, as --allow-empty expects"));
                return 0;
            }
            out(&format!("skill-lint: found NO skills, commands or agents under {dir}/.claude - refusing to report success"));
            return 2;
        }
        if errs > 0 {
            out(&format!("\nskill-lint: {errs} error(s) across {scanned} skill(s) and {entries} command or agent file(s). The standard: ~/.local/src/docs/skills.md"));
            return 1;
        }
        out(&format!("skill-lint: {scanned} skill(s) valid, and {entries} command or agent file(s)"));
        0
    }

    fn json_out(&self) -> i32 {
        let rows: Vec<String> = self
            .findings
            .iter()
            .map(|f| {
                let (t, s, p, d) = split4(f);
                format!(
                    "{{\"type\":\"{t}\",\"skill\":\"{s}\",\"item\":{},\"detail\":{}}}",
                    json::quote(p),
                    json::quote(d)
                )
            })
            .collect();
        out(&format!("{{\"drift\":{},\"findings\":[{}]}}", rows.len(), rows.join(",")));
        i32::from(!rows.is_empty())
    }

    fn report(&self) -> i32 {
        let n = self.findings.len();
        if n == 0 {
            out("skill-drift: clean - every skill still describes a system that exists");
            return 0;
        }
        out(&format!("skill-drift: {n} finding(s)\n"));
        for f in &self.findings {
            let (t, s, p, d) = split4(f);
            out(&format!("  {} {} {} {d}", pad(t, 13), pad(s, 24), pad(p, 46)));
        }
        if let Some(fixes) = read(&self.fixes) {
            let keep: String = lines(&fixes)
                .iter()
                .filter(|l| !l.starts_with('#'))
                .map(|l| format!("{l}\n"))
                .collect();
            out_raw(&keep);
        }
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_orders_keys_at_every_depth() {
        let v = json::parse(r#"{"b":{"y":1,"x":2},"a":[{"d":1,"c":2}]}"#).unwrap();
        assert_eq!(sorted(&v).to_json(), r#"{"a":[{"c":2,"d":1}],"b":{"x":2,"y":1}}"#);
    }

    #[test]
    fn c_sort_u_is_bytewise_and_unique() {
        assert_eq!(c_sort_u("b\nA\na\nb\n"), vec!["A", "a", "b"]);
    }
}
