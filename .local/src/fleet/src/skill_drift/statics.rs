//! The static checks: what a SKILL.md, command or agent file says about itself, readable from a
//! checkout alone, so CI (`--lint`) runs them where nothing else can.

use std::io::Read;
use std::process::{Command, Stdio};

use yaml_rust2::{Yaml, YamlLoader};

use super::{
    basename, fm, fm_has, fm_value, lines, Ctx, CATEGORIES, DESC_MAX, HEADING, IGNORE, SKILL_MAX,
};
use fleet_base::ere::{word_char, Ere};

/// The frontmatter as PyYAML read it: blank lines and one closing `---` cut from the end. Err with
/// the parser's message, Ok(None) for a document that is not a mapping.
fn fm_yaml(text: &str) -> Result<Option<Yaml>, String> {
    let joined = format!("{}\n", fm(text).join("\n"));
    let norm = joined.replace("\r\n", "\n").replace('\r', "\n");
    let mut ls: Vec<&str> = norm.split('\n').collect();
    while ls.last().is_some_and(|l| l.trim().is_empty()) {
        ls.pop();
    }
    if ls.last().is_some_and(|l| l.trim() == "---") {
        ls.pop();
    }
    let docs = YamlLoader::load_from_str(&ls.join("\n")).map_err(|e| e.to_string())?;
    if docs.len() > 1 {
        return Err("expected a single document in the stream, but found another document".into());
    }
    Ok(docs
        .into_iter()
        .next()
        .filter(|d| matches!(d, Yaml::Hash(_))))
}

/// Python's truth of a YAML value: null, false, zero and empty read false.
fn falsy(y: &Yaml) -> bool {
    match y {
        Yaml::Null | Yaml::BadValue => true,
        Yaml::Boolean(b) => !b,
        Yaml::Integer(i) => *i == 0,
        Yaml::Real(r) => r.parse::<f64>().is_ok_and(|f| f == 0.0),
        Yaml::String(s) => s.is_empty(),
        Yaml::Array(a) => a.is_empty(),
        Yaml::Hash(h) => h.is_empty(),
        Yaml::Alias(_) => false,
    }
}

/// The bytes the listing spends on a file's description and when_to_use; None when its frontmatter
/// does not parse into a mapping.
pub(super) fn desc_bytes(text: &str) -> Option<usize> {
    let Ok(Some(Yaml::Hash(h))) = fm_yaml(text) else {
        return None;
    };
    let v: String = ["description", "when_to_use"]
        .iter()
        .map(|k| match h.get(&Yaml::String((*k).into())) {
            Some(y) if !falsy(y) => crate::hosts::py_str(y),
            _ => String::new(),
        })
        .collect();
    Some(v.len())
}

/// Line 1 is the frontmatter fence.
pub(super) fn has_front(text: &str) -> bool {
    text.split('\n').next() == Some("---")
}

/// `'1,2,5'`: the line numbers of `"N: text"` lines, as `cut -d: -f1 | paste -sd,` joins them.
fn nums(hits: &[&String]) -> String {
    hits.iter()
        .map(|l| l.split(':').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(",")
}

/// The body's lines as `"N: text"`: the frontmatter (from a `---` line 1 to the next `---`) left out.
fn body_lines(text: &str) -> Vec<String> {
    let mut on = false;
    let mut v = Vec::new();
    for (i, l) in lines(text).into_iter().enumerate() {
        if i == 0 && l == "---" {
            on = true;
            continue;
        }
        if on && l == "---" {
            on = false;
            continue;
        }
        if !on {
            v.push(format!("{}: {l}", i + 1));
        }
    }
    v
}

/// `\$\d+(?!\w)`: a `$` and its whole digit run with no word character after it.
fn argsub(line: &str) -> bool {
    let b: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '$' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 && !b.get(j).is_some_and(|c| word_char(*c)) {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// The body lines that start `~/.local/bin/claude -p`; a line that says never to run it is not a
/// lesson in running it.
fn bare_claude_lines(text: &str) -> Vec<String> {
    let never = Ere::new("[Nn]ever `[^`]*`");
    let bare = Ere::new("\\.local/bin/claude\"?( [^`|;]*)? (-p|--print)([^a-z-]|$)");
    body_lines(text)
        .iter()
        .map(|l| never.replace(l, "", true))
        .filter(|l| bare.is_match(l))
        .collect()
}

/// ADMIT: an `agent-queue add --from <who>` with no `--running` (or `--plan`) is board-only: it
/// exits 5 and queues nothing. Each hit is (the line it starts on, what it says); a line under an
/// "Admission" or "exits 5" lead, or saying so itself, is the doc explaining that, and `--from human`
/// or a placeholder is not a claim. Read by `tests/unit/agent_queue/agent_queue_admission.bats`,
/// which holds this function to deciding by every condition agent-queue admits by.
pub(super) fn check_admit(text: &str) -> Vec<(usize, String)> {
    let mut hits = Vec::new();
    if !text.contains("agent-queue add") {
        return hits;
    }
    let cont = Ere::new("\\\\[[:space:]]*$");
    let quiet = Ere::new("Admission|exits? 5|board-only");
    let colon = Ere::new(":[[:space:]]*$");
    let from = Ere::new("--from[[:space:]]+[\"']?([^[:space:]\"'`<]|<[^>]*>)+");
    let from_lead = Ere::new("^--from[[:space:]]+[\"']?");
    let (mut buf, mut prev, mut start) = (String::new(), String::new(), 0);
    for (n, l) in lines(text).into_iter().enumerate() {
        if buf.is_empty() {
            start = n + 1;
        }
        buf.push_str(l);
        if cont.is_match(l) {
            buf = cont.replace(&buf, "", false) + " ";
            continue;
        }
        let line = std::mem::take(&mut buf);
        let lead = std::mem::replace(&mut prev, line.clone());
        if line.contains(IGNORE) || quiet.is_match(&line) {
            continue;
        }
        if quiet.is_match(&lead) && colon.is_match(&lead) {
            continue;
        }
        let mut rest = line.as_str();
        while let Some(i) = rest.find("agent-queue add") {
            rest = &rest[i + "agent-queue add".len()..];
            let seg = rest.split('`').next().unwrap_or("");
            if seg.contains("--running") || seg.contains("--plan") {
                continue;
            }
            let Some((a, b)) = from.captures(seg).and_then(|g| g[0]) else {
                continue;
            };
            let v = from_lead.replace(&seg[a..b], "", false);
            if v == "human" || v.starts_with(['<', '$', '[', '{']) {
                continue;
            }
            hits.push((
                start,
                format!("`--from {v}` with no --running is board-only"),
            ));
        }
    }
    hits
}

/// The ids a `metadata.system: [a, b]` list holds, split as `IFS=', ' read -a` splits them.
fn system_ids(list: &str) -> Vec<String> {
    let s = list.trim_matches(' ');
    if s.is_empty() {
        return Vec::new();
    }
    let mut parts: Vec<&str> = s.split(',').collect();
    if parts.len() > 1 && parts.last().is_some_and(|p| p.trim_matches(' ').is_empty()) {
        parts.pop();
    }
    let mut ids = Vec::new();
    for p in parts {
        let words: Vec<&str> = p.split(' ').filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            ids.push(String::new());
        } else {
            ids.extend(words.into_iter().map(String::from));
        }
    }
    ids
}

/// The first `metadata.system:` value, cut at the whitespace before a `#` comment.
pub(super) fn system_raw(text: &str) -> String {
    let v = fm_value(text, "^  system:[[:space:]]*").unwrap_or_default();
    Ere::new("[[:space:]]*#.*$").replace(&v, "", false)
}

impl Ctx {
    pub(super) fn check_frontmatter(&mut self, label: &str, f: &str, text: &str, keys: &[&str]) {
        let item = basename(f);
        if !has_front(text) {
            self.add("NOFRONTMATTER", label, item, "no YAML frontmatter");
            return;
        }
        for k in keys {
            if !fm_has(text, &format!("^{k}:")) {
                self.add(
                    "NOFRONTMATTER",
                    label,
                    item,
                    &format!("frontmatter missing {k}:"),
                );
            }
        }
    }

    pub(super) fn check_yaml(&mut self, label: &str, f: &str, text: &str) {
        let msg = match fm_yaml(text) {
            Ok(Some(_)) => return,
            Ok(None) => "frontmatter is not a mapping".to_string(),
            Err(e) => e
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(90)
                .collect(),
        };
        self.add("BADYAML", label, basename(f), &msg);
    }

    pub(super) fn check_name(&mut self, skill: &str, text: &str) {
        let Some(name) = fm_value(text, "^name:[[:space:]]*") else {
            return;
        };
        let name = name.trim_end();
        if name.is_empty() {
            return;
        }
        if !Ere::new("^[a-z][a-z0-9]*(-[a-z0-9]+)*$").is_match(name) {
            self.add("BADNAME", skill, name, "name is not kebab-case");
        }
        if name != skill {
            self.add(
                "BADNAME",
                skill,
                name,
                "frontmatter name does not match the directory",
            );
        }
    }

    pub(super) fn check_meta(&mut self, skill: &str, text: &str, parent: &str) {
        let cat = fm_value(text, "^  category:[[:space:]]*")
            .unwrap_or_default()
            .replace(' ', "");
        let tags = fm_value(text, "^  tags:[[:space:]]*").unwrap_or_default();
        let rev = fm_value(text, "^  reviewed:[[:space:]]*")
            .unwrap_or_default()
            .replace([' ', '"'], "");
        if cat.is_empty() {
            self.add("BADMETA", skill, "category", "missing metadata.category");
        } else {
            if !CATEGORIES.contains(&format!(" {cat} ")) {
                self.add(
                    "BADMETA",
                    skill,
                    &cat,
                    &format!("category is not one of:{CATEGORIES}"),
                );
            }
            if parent.is_empty() {
                self.add(
                    "BADMETA",
                    skill,
                    &cat,
                    &format!(
                        "a skill sits in its category directory, .claude/skills/{cat}/{skill}/"
                    ),
                );
            } else if cat != parent {
                self.add(
                    "BADMETA",
                    skill,
                    &cat,
                    &format!("category disagrees with the parent directory ({parent})"),
                );
            }
        }
        if tags.is_empty() {
            self.add("BADMETA", skill, "tags", "missing metadata.tags");
        } else if !(tags.len() >= 2 && tags.starts_with('[') && tags.ends_with(']')) {
            self.add(
                "BADMETA",
                skill,
                "tags",
                "tags must be an inline list, e.g. [a, b]",
            );
        }
        if rev.is_empty() {
            self.add("BADMETA", skill, "reviewed", "missing metadata.reviewed");
        } else if !Ere::new("^[0-9]{4}-[0-9]{2}-[0-9]{2}$").is_match(&rev) {
            self.add(
                "BADMETA",
                skill,
                &rev,
                "reviewed must be a quoted YYYY-MM-DD date",
            );
        }
    }

    /// metadata.system names what a skill works on, where category names the kind of work. The ids
    /// are the one systems registry (`load_systems`); `any` alone marks a skill every system uses.
    pub(super) fn check_system(&mut self, skill: &str, text: &str) {
        let raw = system_raw(text);
        const INLINE: &str = "system must be an inline list, e.g. [ci, tests]";
        if raw.is_empty() {
            if fm_has(text, "^  system:") {
                self.add("SYSTEM", skill, "system", INLINE);
            } else {
                self.add(
                    "SYSTEM",
                    skill,
                    "system",
                    "missing metadata.system: the systems it works on, or [any]",
                );
            }
            return;
        }
        let Some(inner) = raw.strip_prefix('[').and_then(|r| r.strip_suffix(']')) else {
            self.add("SYSTEM", skill, "system", INLINE);
            return;
        };
        let ids = system_ids(inner);
        if ids.is_empty() {
            self.add(
                "SYSTEM",
                skill,
                "system",
                "metadata.system is empty: name a system, or [any]",
            );
            return;
        }
        let mut any = false;
        let form = Ere::new("^[a-z][a-z-]*$");
        for id in &ids {
            if id == "any" {
                any = true;
                continue;
            }
            // No registry read: reported once, by run_static.
            if self.systems_blank() || self.known_id(id) {
                continue;
            }
            if !self.map_read && form.is_match(id) {
                continue;
            }
            self.add(
                "SYSTEM",
                skill,
                id,
                "not a system id (systems.md Systems, a project's own systems in project-map.json, or any)",
            );
        }
        if any && ids.len() != 1 {
            self.add(
                "SYSTEM",
                skill,
                "any",
                "any stands alone: a skill every system uses names no other",
            );
        }
    }

    pub(super) fn check_desc_len(&mut self, skill: &str, text: &str) {
        if let Some(n) = desc_bytes(text).filter(|n| *n > DESC_MAX) {
            self.add(
                "LONGDESC",
                skill,
                &format!("{n}B"),
                &format!("description over {DESC_MAX} bytes - it spends the listing budget other skills need"),
            );
        }
    }

    pub(super) fn check_skill_len(&mut self, skill: &str, text: &str) {
        let n = text.matches('\n').count();
        if n > SKILL_MAX {
            self.add(
                "LONGSKILL",
                skill,
                &format!("{n} lines"),
                &format!(
                    "SKILL.md over {SKILL_MAX} lines - move what is read on demand to references/"
                ),
            );
        }
    }

    pub(super) fn check_ascii(&mut self, label: &str, f: &str, text: &str) {
        const PUNCT: [char; 9] = [
            '\u{2014}', '\u{2013}', '\u{2192}', '\u{2190}', '\u{2265}', '\u{2264}', '\u{2026}',
            '\u{00A7}', '\u{00B7}',
        ];
        let n = lines(text).iter().filter(|l| l.contains(PUNCT)).count();
        if n > 0 {
            self.add(
                "NONASCII",
                label,
                basename(f),
                &format!("{n} line(s) with non-ASCII punctuation (em dash, arrow, ellipsis...)"),
            );
        }
    }

    /// `$1` in a skill body is replaced by the first argument when the skill is called with one.
    pub(super) fn check_argsub(&mut self, skill: &str, text: &str) {
        let body = body_lines(text);
        let hits: Vec<&String> = body.iter().filter(|l| argsub(l)).collect();
        if !hits.is_empty() {
            self.add(
                "ARGSUB",
                skill,
                &format!("SKILL.md:{}", nums(&hits)),
                "$N in the body becomes argument N when the skill is called with arguments",
            );
        }
    }

    /// A `gh run watch` or `gh pr checks --watch` a skill teaches is one the hook denies; a line
    /// that says never to run it is not a lesson in running it.
    pub(super) fn check_gh_watch(&mut self, skill: &str, text: &str) {
        let never = Ere::new("[Nn]ever `gh [^`]*`");
        let watch =
            Ere::new("gh( (-R|--repo)[ =][^ ]+)* (run watch +[\"$<0-9]|pr checks[^`|;]* --watch)");
        let body: Vec<String> = body_lines(text)
            .iter()
            .map(|l| never.replace(l, "", true))
            .filter(|l| !l.contains(IGNORE) && watch.is_match(l))
            .collect();
        if !body.is_empty() {
            let hits: Vec<&String> = body.iter().collect();
            self.add(
                "GHWATCH",
                skill,
                &format!("SKILL.md:{}", nums(&hits)),
                "teaches a gh watch the hook denies (gh-workflows metadata.replaces)",
            );
        }
    }

    /// Claude Code keeps its account token out of the shells it opens, so a child started as the
    /// bare binary finds only an old login and fails "Run `claude auth login`"; `claude-acct run`
    /// hands it one.
    pub(super) fn check_bare_claude(&mut self, skill: &str, text: &str) {
        let hits = bare_claude_lines(text);
        if !hits.is_empty() {
            self.add(
                "BARECLAUDE",
                skill,
                &format!("SKILL.md:{}", nums(&hits.iter().collect::<Vec<_>>())),
                "starts the claude binary with no account token - start it through claude-acct run",
            );
        }
    }

    pub(super) fn check_heading(&mut self, skill: &str, text: &str) {
        let re = Ere::new(&format!("^{HEADING}[[:space:]]*$"));
        if !lines(text).iter().any(|l| re.is_match(l)) {
            self.add(
                "NOHEADING",
                skill,
                "SKILL.md",
                &format!("no '{HEADING}' heading"),
            );
        }
    }

    pub(super) fn admit(&mut self, label: &str, f: &str, text: &str) {
        for (start, hit) in check_admit(text) {
            self.add(
                "ADMIT",
                label,
                &format!("{}:{start}", basename(f)),
                &format!("{hit}: it exits 5 and queues nothing (agent-queue/docs/admission.md \"Admission\")"),
            );
        }
    }

    /// metadata.replaces rows, checked by their one owner, hand_methods.py.
    pub(super) fn check_replaces(&mut self, skill: &str, f: &str, text: &str) {
        if !lines(text).iter().any(|l| l.starts_with("  replaces:")) {
            return;
        }
        for line in lines(&self.hand_check(f)) {
            if !line.is_empty() {
                self.add("BADMETA", skill, "replaces", &line.replace('|', "/"));
            }
        }
    }

    /// `python3 hand_methods.py --check <f> 2>&1`: its stdout and stderr as one stream.
    fn hand_check(&self, f: &str) -> String {
        let Ok((mut r, w)) = std::io::pipe() else {
            return String::new();
        };
        let Ok(w2) = w.try_clone() else {
            return String::new();
        };
        let mut cmd = Command::new("python3");
        cmd.arg(&self.hand_methods)
            .arg("--check")
            .arg(f)
            .stdin(Stdio::null())
            .stdout(w)
            .stderr(w2);
        let child = fleet_base::spawn(&mut cmd);
        // The writers live in `cmd` until it goes: drop it, or the read below never sees the end.
        drop(cmd);
        let mut b = Vec::new();
        if let Ok(mut child) = child {
            let _ = r.read_to_end(&mut b);
            let _ = child.wait();
        }
        String::from_utf8_lossy(&b).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unquoted_list_pair_is_not_yaml() {
        let t = "---\nname: a\nargument-hint: [--a?] [--b?]\n---\n";
        assert!(fm_yaml(t).is_err());
        assert!(desc_bytes(t).is_none());
    }

    #[test]
    fn a_mapping_parses_and_a_scalar_is_not_one() {
        assert!(matches!(fm_yaml("---\nname: a\n---\n"), Ok(Some(_))));
        assert!(matches!(fm_yaml("---\njust text\n---\n"), Ok(None)));
        assert!(matches!(fm_yaml("---\n---\n"), Ok(None)));
    }

    #[test]
    fn desc_bytes_counts_description_and_when_to_use() {
        let t = "---\ndescription: abc\nwhen_to_use: de\n---\n";
        assert_eq!(desc_bytes(t), Some(5));
        assert_eq!(desc_bytes("---\ndescription: ~\n---\n"), Some(0));
    }

    #[test]
    fn argsub_wants_a_whole_digit_run_with_no_word_after() {
        assert!(argsub("3: run $1 now"));
        assert!(argsub("3: cost $12."));
        assert!(!argsub("3: $1a"));
        assert!(!argsub("3: $HOME"));
    }

    #[test]
    fn admit_flags_from_without_running() {
        let t = "run `agent-queue add --from fleet-lead x` here\n";
        assert_eq!(check_admit(t).len(), 1);
        assert!(check_admit("`agent-queue add --running --from x`\n").is_empty());
        assert!(check_admit("`agent-queue add --from human x`\n").is_empty());
        assert!(check_admit("Admission:\n`agent-queue add --from x`\n").is_empty());
        let joined = "agent-queue add \\\n  --from bot y\n";
        assert_eq!(check_admit(joined)[0].0, 1);
    }

    #[test]
    fn system_ids_split_as_ifs_comma_space() {
        assert_eq!(system_ids("ci, tests"), vec!["ci", "tests"]);
        assert_eq!(system_ids("a,,b"), vec!["a", "", "b"]);
        assert_eq!(system_ids("a,"), vec!["a"]);
        assert!(system_ids("  ").is_empty());
    }

    #[test]
    fn bare_claude_is_the_binary_with_print_only() {
        // The binary is a variable so the launch scan (`ledger --launches`) reads no call site here.
        let bin = "~/.local/bin/claude";
        let t = [
            "x".to_string(),
            format!("`{bin} -p \"hi\"`"),
            "`claude-acct run -- claude -p`".to_string(),
            format!("never `{bin} -p x`"),
            format!("\"{bin}\" --model m --print"),
            format!("`{bin} --print-config`"),
        ]
        .join("\n");
        let got: Vec<String> = bare_claude_lines(&t)
            .iter()
            .map(|l| l.split(':').next().unwrap().to_string())
            .collect();
        assert_eq!(got, vec!["2", "5"]);
    }

    #[test]
    fn body_lines_skip_the_frontmatter() {
        assert_eq!(body_lines("---\na: 1\n---\nx\n"), vec!["4: x"]);
        assert_eq!(body_lines("x\n---\ny\n"), vec!["1: x", "2: ---", "3: y"]);
    }
}
