//! What a doc points at: paths, commands, knob values, `path:N` line references, the work-flow
//! words of ARCHITECTURE.md Words and the retired names of `.config/skill-drift/retired`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use super::{
    basename, dirname, expand, is_binary, lines, on_path, read, readlink_m, sort_u, Ctx, Mode,
    WordsState, COMMON, IGNORE, KNOB_RE, LINEREF_RE,
};
use fleet_base::ere::{self, word_char, Ere};

/// The regular files under each root, as `grep -r` reads them: a root that is a file is itself, a
/// directory is walked without following a symlink inside it (`follow`: following them, as `find
/// -L` does, each directory once), and a directory named in `skip` is left out, a root included.
pub(super) fn walk(roots: &[String], follow: bool, skip: &[&str], files: &mut Vec<String>) {
    let mut seen = HashSet::new();
    for r in roots {
        walk_one(r, true, follow, skip, &mut seen, files);
    }
}

fn walk_one(
    p: &str,
    root: bool,
    follow: bool,
    skip: &[&str],
    seen: &mut HashSet<std::path::PathBuf>,
    files: &mut Vec<String>,
) {
    let md = if root || follow {
        fs::metadata(p)
    } else {
        fs::symlink_metadata(p)
    };
    let Ok(md) = md else { return };
    if md.is_file() {
        files.push(p.to_string());
        return;
    }
    if !md.is_dir() || skip.contains(&basename(p)) {
        return;
    }
    if follow && !seen.insert(fs::canonicalize(p).unwrap_or_default()) {
        return;
    }
    let Ok(rd) = fs::read_dir(p) else { return };
    let mut kids: Vec<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| format!("{p}/{}", e.file_name().to_string_lossy()))
        .collect();
    kids.sort();
    for k in kids {
        walk_one(&k, false, follow, skip, seen, files);
    }
}

/// The lines of `text` without the ones that say `skill-drift: ignore`.
fn kept(text: &str) -> impl Iterator<Item = &str> {
    lines(text).into_iter().filter(|l| !l.contains(IGNORE))
}

/// Each `phrase` in `line`, matched ignoring ASCII case, with no word character, `-` or (when
/// `before` says so) `/` or `.` beside it, and no `.word` after it: the byte offsets of the hits.
fn bounded(line: &str, phrase: &str, icase: bool, path_before: bool) -> Vec<(usize, usize)> {
    let (hay, needle) = if icase {
        (line.to_ascii_lowercase(), phrase.to_ascii_lowercase())
    } else {
        (line.to_string(), phrase.to_string())
    };
    let mut v = Vec::new();
    if needle.is_empty() {
        return v;
    }
    let mut from = 0;
    while let Some(i) = hay[from..].find(&needle) {
        let a = from + i;
        let b = a + needle.len();
        from = a + hay[a..].chars().next().map_or(1, char::len_utf8);
        let pre = hay[..a].chars().next_back();
        if pre.is_some_and(|c| word_char(c) || c == '-' || (path_before && (c == '/' || c == '.')))
        {
            continue;
        }
        let mut post = hay[b..].chars();
        let next = post.next();
        if next.is_some_and(|c| word_char(c) || c == '-') {
            continue;
        }
        if path_before && next == Some('.') && post.next().is_some_and(word_char) {
            continue;
        }
        v.push((a, b));
    }
    v
}

impl Ctx {
    /// In `--docs` a finding carries the doc's first line naming it; a skill finding does not, since
    /// the detail is part of its baseline key.
    fn at_line(&self, text: &str, s: &str) -> String {
        if self.mode != Mode::Docs {
            return String::new();
        }
        lines(text)
            .iter()
            .position(|l| l.contains(s))
            .map(|n| format!(" (line {})", n + 1))
            .unwrap_or_default()
    }

    /// A path with a space is one path only inside a backtick span; the token stops at the space,
    /// so a cut token is tried as the span that starts with it, whole, then a word shorter at a time
    /// (`~/Library/Application Support/x --flag`).
    fn spaced_path_exists(&self, text: &str, orig: &str) -> bool {
        let re = Ere::new("`(~|\\$HOME)/[^`]* [^`]*`");
        for l in kept(text) {
            for span in re.each(l) {
                let span = span.trim_start_matches('`').trim_end_matches('`');
                if !span.starts_with(&format!("{orig} ")) {
                    continue;
                }
                let mut cand = span.to_string();
                loop {
                    let c = self.expand_home(&cand);
                    let c = c.strip_suffix('/').unwrap_or(&c);
                    if Path::new(c).exists() {
                        return true;
                    }
                    match cand.rfind(' ') {
                        Some(i) => cand.truncate(i),
                        None => break,
                    }
                }
            }
        }
        false
    }

    /// Every concrete `~/...` or `$HOME/...` path in the prose exists. A placeholder (`<repo>`,
    /// `{a,b}`, `*.md`) checks only the directory before it; a trailing `-` or `.` is a template
    /// cut short; sanitising stand-ins (AcmeCorp, YYYY) and another host's `host:~/x` are not ours.
    pub(super) fn check_paths(&mut self, label: &str, text: &str) {
        let scp = Ere::new("(^|[[:space:]`(])[a-z0-9][a-z0-9.@-]*:~/[A-Za-z0-9._~/<>{}*?@-]*");
        let tok = Ere::new("(~|\\$HOME)/[A-Za-z0-9._~/<>{}*?@-]*[A-Za-z0-9._>}*?@-]");
        let mut toks: Vec<String> = kept(text)
            .flat_map(|l| tok.each(&scp.substitute(l, "\\1", true)))
            .collect();
        sort_u(&mut toks);
        for orig in toks {
            let mut p = orig.clone();
            let lib = p == "~/Library"
                || p == "$HOME/Library"
                || p.starts_with("~/Library/")
                || p.starts_with("$HOME/Library/");
            if p.contains("...") {
                continue;
            } else if lib {
                // ~/Library is the macOS home tree: anywhere else it names the agent machine's files.
                if !cfg!(target_os = "macos") {
                    continue;
                }
            } else if let Some(i) = p.find(['<', '>', '{', '}', '*', '?']) {
                p.truncate(i);
                if let Some(j) = p.rfind('/') {
                    p.truncate(j);
                }
                if p == "~" || p == "$HOME" || p.is_empty() {
                    continue;
                }
            } else if ["example.internal", "AcmeCorp", "YYYY", "vX.Y.Z"]
                .iter()
                .any(|s| p.contains(s))
                || p.ends_with(['-', '.'])
                || (p.contains('$') && !p.starts_with("$HOME/"))
            {
                continue;
            }
            let p = self.expand_home(&p);
            let p = p.strip_suffix('/').unwrap_or(&p).to_string();
            if !Path::new(&p).exists() && !self.spaced_path_exists(text, &orig) {
                let d = format!("path does not exist{}", self.at_line(text, &orig));
                let item = self.tilde(&p);
                self.add("DEADPATH", label, &item, &d);
            }
        }
    }

    /// The first word of each command line in a shell fence is on PATH. A continuation line has no
    /// command first, and a line with no flag, path, pipe or bare word is prose (`bump the version`);
    /// a heredoc body or a multi-line '...' string is data; a function the doc defines is not looked up.
    pub(super) fn check_cmds(&mut self, label: &str, text: &str) {
        let fences = shell_fences(text);
        let defined = defined_fns(&fences);
        let mut cmds: Vec<String> = fences.iter().flat_map(|f| fence_cmds(f)).collect();
        sort_u(&mut cmds);
        for c in cmds {
            if COMMON.contains(&format!(" {c} ")) || defined.contains(&c) || on_path(&c) {
                continue;
            }
            let d = format!("command not found on PATH{}", self.at_line(text, &c));
            self.add("NOCMD", label, &c, &d);
        }
    }

    /// (KNOB_CONF, KNOB_DEF), read once: the value each agentctl conf sets (every setting counts, so
    /// two confs at one number are two values), and the default in this checkout's code
    /// (`script_defaults`) (one value however many copies); "" for a knob with two.
    fn knobs(&mut self) -> &(HashMap<String, String>, HashMap<String, String>) {
        if self.knobs.is_none() {
            let src = format!("{}/.local/src", self.checkout);
            let mut roots = vec![format!("{}/.local/bin", self.checkout)];
            for pat in ["*/*.sh", "*/lib", "*/[a-z]*"] {
                roots.extend(expand(&format!("{src}/{pat}")));
            }
            self.knobs = Some((conf_values(&self.agentctl), script_defaults(&roots)));
        }
        self.knobs.get_or_insert_with(Default::default)
    }

    /// A knob a doc states with a number ("`NAME` (N)", "NAME is N") that is not its effective
    /// value: the conf's when one sets it, else the script's default.
    pub(super) fn check_knob(&mut self, label: &str, text: &str) {
        let knob = Ere::new(KNOB_RE);
        if !knob.is_match(text) {
            return;
        }
        let scan = Ere::new(&format!(
            "(^|[^A-Za-z0-9_]){KNOB_RE}(\\.([^0-9A-Za-z]|$)|[^0-9A-Za-z.:/-]|$)"
        ));
        let at = Ere::new(&format!("^{KNOB_RE}"));
        let docs = self.mode == Mode::Docs;
        let (conf, def) = self.knobs();
        let mut found = Vec::new();
        for (n, l) in lines(text).into_iter().enumerate() {
            if l.contains(IGNORE) {
                continue;
            }
            for hit in scan.each(l) {
                let frag = match hit.chars().next() {
                    Some(c) if !c.is_ascii_uppercase() => &hit[c.len_utf8()..],
                    _ => hit.as_str(),
                };
                if let Some((k, msg)) = knob_finding(frag, &at, conf, def) {
                    let at_n = if docs {
                        format!(" (line {})", n + 1)
                    } else {
                        String::new()
                    };
                    found.push((k, format!("{msg}{at_n}")));
                }
            }
        }
        for (k, d) in found {
            self.add("KNOB", label, &k, &d);
        }
    }

    /// A `path:N` or `path:N-M` whose file exists with fewer lines: the code moved, the pointer did
    /// not. A ~/ path is read from $HOME, a relative one from the doc's own checkout.
    pub(super) fn check_lineref(&mut self, label: &str, f: &str, text: &str) {
        if !Ere::new(LINEREF_RE).is_match(text) {
            return;
        }
        let scan = Ere::new(&format!("(^|[[:space:]`(]){LINEREF_RE}"));
        let mut toks: Vec<String> = kept(text)
            .flat_map(|l| scan.each(l))
            .map(|t| match t.chars().next() {
                Some(c) if c.is_whitespace() || c == '`' || c == '(' => {
                    t[c.len_utf8()..].to_string()
                }
                _ => t,
            })
            .collect();
        sort_u(&mut toks);
        let mut top: Option<String> = None;
        for tok in toks {
            let Some((p, n)) = tok.rsplit_once(':') else {
                continue;
            };
            let hi = n.split_once('-').map_or(n, |(_, h)| h);
            let file = if p.starts_with("~/") || p.starts_with("$HOME/") {
                self.expand_home(p)
            } else {
                let t = top.get_or_insert_with(|| {
                    super::git(&dirname(&readlink_m(f)), &["rev-parse", "--show-toplevel"])
                        .unwrap_or_else(|| "/nonexistent".into())
                });
                format!("{t}/{p}")
            };
            if !Path::new(&file).is_file() {
                continue;
            }
            let ln = *self.line_count.entry(file.clone()).or_insert_with(|| {
                fs::read(&file).map_or(0, |b| {
                    if is_binary(&b) {
                        0
                    } else {
                        b.iter().filter(|c| **c == b'\n').count()
                            + usize::from(!b.is_empty() && !b.ends_with(b"\n"))
                    }
                })
            });
            if ln == 0 {
                continue;
            }
            if hi.parse::<usize>().unwrap_or(usize::MAX) > ln {
                let d = format!(
                    "line {hi} is past the end of {} ({ln} lines){}",
                    basename(p),
                    self.at_line(text, &tok)
                );
                self.add("LINEREF", label, &tok, &d);
            }
        }
    }

    /// The Words section of ARCHITECTURE.md, read once: an entry ending in `code: <spans>; not:
    /// <spans>.` names its entry points (which must exist) and the words it retires (which no prose
    /// uses). The checker keeps no list of its own, so a new word is one doc edit.
    fn load_words(&mut self) {
        if self.words_loaded {
            return;
        }
        self.words_loaded = true;
        self.words_state = WordsState::Absent;
        let Some(doc) = read(format!("{}/ARCHITECTURE.md", self.agentctl)) else {
            return;
        };
        let re_word = Ere::new("^- `([^`]+)`:");
        let re_cn = Ere::new(" code: ([^;]*); not: (.*)\\.$");
        let re_half = Ere::new(" (code|not): ");
        let span = Ere::new("`[^`]*`");
        let mut on = false;
        for (i, line) in lines(&doc).into_iter().enumerate() {
            let n = i + 1;
            if line.starts_with("## ") {
                on = line == "## Words";
            }
            if !on || !line.starts_with("- `") {
                continue;
            }
            if self.words_state == WordsState::Absent {
                self.words_state = WordsState::Empty;
            }
            let w = re_word.group(line, 1);
            if w.is_empty() {
                continue;
            }
            let Some(g) = re_cn.captures(line) else {
                if re_half.is_match(line) {
                    self.word_bad.push((w, format!("line {n} names code: or not: but does not end in `code: <spans>; not: <spans>.`, so it is not enforced")));
                }
                continue;
            };
            let part = |i: usize| g[i].map(|(a, b)| &line[a..b]).unwrap_or("");
            self.words_state = WordsState::Ok;
            self.word_line.insert(w.clone(), n);
            self.add_word(&w, n, part(1), part(2), &span);
        }
    }

    /// One enforced Words entry `w` at line `n`: its code spans, and the words its not: spans retire.
    fn add_word(&mut self, w: &str, n: usize, code: &str, nots: &str, span: &Ere) {
        let spans: Vec<String> = span
            .each(code)
            .into_iter()
            .map(|s| s.replace('`', ""))
            .filter(|s| !s.is_empty())
            .collect();
        match self.word_code.iter_mut().find(|(k, _)| k == w) {
            Some(e) => e.1 = spans,
            None => self.word_code.push((w.to_string(), spans)),
        }
        for s in span.each(nots) {
            let s = s.replace('`', "");
            if s.is_empty() {
                continue;
            }
            if let Some(e) = self.word_not.iter_mut().find(|(k, _)| *k == s) {
                if !e.1.is_empty() {
                    self.word_bad.push((w.to_string(), format!("line {n} retires `{s}`, which `{}` already retires, so one replacement is lost", e.1)));
                }
                e.1 = w.to_string();
            } else {
                self.word_not.push((s, w.to_string()));
            }
        }
    }

    /// Why a Words entry point does not exist, None when it does. A path is read from the agentctl
    /// dir unless it starts with ~/ or /; a command must be on PATH, and its lowercase subcommand a
    /// case label or a `cmd_` function in the script, or the tree beside it.
    fn words_code_missing(&self, entry: &str) -> Option<String> {
        let mut it = entry.split_whitespace();
        let first = it.next().unwrap_or("");
        let sub = it.next().unwrap_or("");
        if first.contains('/') {
            let mut path = self.expand_home(first);
            if !path.starts_with('/') {
                path = format!("{}/{path}", self.agentctl);
                if !Path::new(&path).exists() {
                    path = format!("{}/{first}", self.publ);
                }
            }
            return (!Path::new(&path).exists()).then(|| format!("no file {first}"));
        }
        if super::BUILTINS.contains(&first) {
            return None;
        }
        let Some(found) = fleet_base::which(first) else {
            return Some(format!("no command {first}"));
        };
        if !Ere::new("^[a-z][a-z-]*$").is_match(sub) {
            return None;
        }
        let path = readlink_m(&found.to_string_lossy());
        let b = fs::read(&path).unwrap_or_default();
        if is_binary(&b)
            || !lines(&String::from_utf8_lossy(&b))
                .iter()
                .any(|l| !l.is_empty())
        {
            return None;
        }
        let mut dir = dirname(&path);
        // A script under bin/ is read alone.
        if basename(&dir) == "bin" {
            dir = path.clone();
        }
        let q = ere::re_quote(sub);
        let fnq = ere::re_quote(&sub.replace('-', "_"));
        let re = Ere::new(&format!(
            "(^|[[:space:]|(;\"]){q}[[:space:]]*[|)]|cmd_{fnq}\\(\\)|^{q}\\(\\)"
        ));
        let mut files = Vec::new();
        walk(&[dir], false, &[], &mut files);
        let hit = files.iter().any(|f| {
            fs::read(f).is_ok_and(|b| {
                !is_binary(&b)
                    && lines(&String::from_utf8_lossy(&b))
                        .iter()
                        .any(|l| re.is_match(l))
            })
        });
        (!hit).then(|| format!("no subcommand {first} {sub}"))
    }

    /// Once per run: the Words section parsed, and every entry point it names exists.
    pub(super) fn check_words_defs(&mut self) {
        let label = format!("{}/ARCHITECTURE.md", self.tilde(&self.agentctl));
        self.load_words();
        if self.words_state != WordsState::Ok {
            // A fixture run (DRIFT_DOCS) has no Words section by design; a real run reading none is a fault.
            if self.drift_docs.is_empty() {
                self.add("WORDS", &label, "Words", "no Words entry with code: and not: was read, so no word is checked (see ARCHITECTURE.md Words)");
            }
            return;
        }
        for (w, d) in self.word_bad.clone() {
            self.add("WORDS", &label, &w, &d);
        }
        for (w, spans) in self.word_code.clone() {
            for s in spans {
                if let Some(why) = self.words_code_missing(&s) {
                    let n = self.word_line.get(&w).copied().unwrap_or(0);
                    self.add(
                        "WORDS",
                        &label,
                        &w,
                        &format!("code: `{s}` of `{w}` does not exist ({why}), line {n}"),
                    );
                }
            }
        }
    }

    /// A retired word in a doc's prose. Code spans, fences, file names, setting keys and hyphenated
    /// or path words are exempt, and so are lessons, anchors and memory, which quote history.
    pub(super) fn check_words(&mut self, label: &str, f: &str, text: &str) {
        self.load_words();
        if self.word_not.is_empty()
            || ["/.agent/lessons/", "/.agent/anchors/", "/memory/"]
                .iter()
                .any(|s| f.contains(s))
        {
            return;
        }
        let fence = Ere::new("^[[:space:]]*```");
        let span = Ere::new("`[^`]*`");
        let mut prose = Vec::new();
        let mut inside = false;
        for (i, l) in lines(text).into_iter().enumerate() {
            if fence.is_match(l) {
                inside = !inside;
                continue;
            }
            if !inside && !l.contains(IGNORE) {
                prose.push((i + 1, span.replace(l, "", true)));
            }
        }
        for (phrase, w) in self.word_not.clone() {
            let hits: Vec<usize> = prose
                .iter()
                .filter(|(_, l)| !bounded(l, &phrase, true, true).is_empty())
                .map(|(n, _)| *n)
                .collect();
            if let Some(first) = hits.first() {
                self.add(
                    "WORDS",
                    label,
                    &phrase,
                    &format!(
                        "retired: say `{w}` (ARCHITECTURE.md Words), {} line(s), first at line {first}",
                        hits.len()
                    ),
                );
            }
        }
    }

    /// The retired names of the list (its header is the format), read once: `name | say instead |
    /// when and why`, with `exempt: <glob>` lines naming files the scan skips.
    pub(super) fn load_names(&mut self) {
        if self.names_loaded {
            return;
        }
        self.names_loaded = true;
        let Some(text) = read(&self.retired_list) else {
            return;
        };
        let form = Ere::new("^[A-Za-z0-9_.-]+( [A-Za-z0-9_.-]+)*$");
        // Only whole lines: a last line with no newline is not read.
        let full = text.rsplit_once('\n').map_or("", |(a, _)| a);
        if text.contains('\n') {
            for (i, line) in full.split('\n').enumerate() {
                let n = i + 1;
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some(g) = line.strip_prefix("exempt: ") {
                    self.name_exempt.push(format!(":(top,exclude,glob){g}"));
                    continue;
                }
                let mut parts = line.split('|');
                let name = parts.next().unwrap_or("").trim_matches(' ').to_string();
                let say = parts.next().unwrap_or("").trim_matches(' ').to_string();
                if line.matches('|').count() < 2 || !form.is_match(&name) || say.is_empty() {
                    self.name_bad.push((
                        format!("line {n}"),
                        "is not `name | say instead | when and why`, so it is not enforced".into(),
                    ));
                } else if self.name_say.iter().any(|(k, _)| *k == name) {
                    self.name_bad
                        .push((name, format!("line {n} lists it a second time")));
                } else {
                    self.name_say.push((name, say));
                }
            }
        }
    }

    /// A retired name in any file git tracks in `dir`: code, tests and confs alike. A scan that
    /// cannot run (no checkout, no PCRE) is a finding, never a clean tree.
    pub(super) fn check_names(&mut self, dir: &str) {
        let label = self.tilde(dir);
        let list = self.tilde(&self.retired_list);
        self.load_names();
        // The list's own faults once per run, not once per checkout.
        for (i, d) in std::mem::take(&mut self.name_bad) {
            self.add("WORDS", &list, &i, &d);
        }
        if self.name_say.is_empty() {
            return;
        }
        let alts: Vec<String> = self
            .name_say
            .iter()
            .map(|(n, _)| format!("\\Q{n}\\E"))
            .collect();
        let re = format!("(?<![\\w-])(?:{})(?![\\w-])", alts.join("|"));
        let stdout = match names_grep(dir, &re, &self.name_exempt) {
            Ok(o) => o,
            Err(why) => {
                self.add("WORDS", &label, "git grep", &why);
                return;
            }
        };
        let names: Vec<&str> = self.name_say.iter().map(|(n, _)| n.as_str()).collect();
        let by = name_hits(&stdout, &names);
        let mut rows: Vec<String> = by
            .into_iter()
            .map(|((f, n), (c, first, _))| format!("{f}\t{n}\t{c}\t{first}"))
            .collect();
        rows.sort_by(|a, b| ere::collate(a, b));
        for r in rows {
            let mut it = r.split('\t');
            let (f, n, c, first) = (
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
            );
            let say = self
                .name_say
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, s)| s.as_str())
                .unwrap_or("");
            let say = if say == "-" {
                "remove it, nothing replaces it".to_string()
            } else {
                format!("say `{say}`")
            };
            self.add(
                "WORDS",
                &format!("{label}/{f}"),
                n,
                &format!("retired: {say} ({list}), {c} line(s), first at line {first}"),
            );
        }
    }
}

/// The finding for one knob statement `frag` (it starts at the knob's name): (name, message),
/// None when the knob has no effective value or the doc states it.
fn knob_finding(
    frag: &str,
    at: &Ere,
    conf: &HashMap<String, String>,
    def: &HashMap<String, String>,
) -> Option<(String, String)> {
    let end = frag
        .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
        .unwrap_or(frag.len());
    let k = &frag[..end];
    let e = conf
        .get(k)
        .or_else(|| def.get(k))
        .cloned()
        .unwrap_or_default();
    let g = at.captures(frag)?;
    if e.is_empty() {
        return None;
    }
    let grp = |i: usize| {
        g[i].map(|(a, b)| frag[a..b].to_string())
            .unwrap_or_default()
    };
    let (v, m) = (grp(4), grp(6));
    let d = def.get(k).cloned().unwrap_or_default();
    if (m.is_empty() && v == e) || (!m.is_empty() && v == d && m == e) {
        return None;
    }
    let msg = if m.is_empty() {
        format!("states {v}")
    } else {
        format!("states {v} with the conf at {m}")
    };
    let dflt = if d.is_empty() { "none" } else { d.as_str() };
    Some((
        k.to_string(),
        format!("{msg}, the effective value is {e} (default {dflt})"),
    ))
}

/// `git grep -nIP` of the retired-name pattern over `dir`'s tracked files, minus the exempt
/// pathspecs; Err with the finding's detail when the scan did not run.
fn names_grep(dir: &str, re: &str, exempt: &[String]) -> Result<String, String> {
    let o = fleet_base::output(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["grep", "-nIP", "-e", re, "--", "."])
            .args(exempt)
            .stdin(Stdio::null()),
    );
    let (rc, stdout, stderr) = match o {
        Ok(o) => (
            o.status.code().unwrap_or(128),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (127, String::new(), e.to_string()),
    };
    if rc > 1 {
        let err = stderr.lines().next().unwrap_or("");
        return Err(format!(
            "the retired-name scan did not run (status {rc}): {err}"
        ));
    }
    Ok(stdout)
}

/// (file, name) -> (lines, first line, last line seen), from git grep's `file:line:text` hits.
fn name_hits(stdout: &str, names: &[&str]) -> HashMap<(String, String), (usize, String, String)> {
    let mut by: HashMap<(String, String), (usize, String, String)> = HashMap::new();
    for hit in lines(stdout) {
        if hit.contains(IGNORE) {
            continue;
        }
        let Some((file, rest)) = hit.split_once(':') else {
            continue;
        };
        let Some((ln, body)) = rest.split_once(':') else {
            continue;
        };
        let mut at = 0;
        // Leftmost first, the longest name at that place.
        while let Some(best) = names
            .iter()
            .filter_map(|n| {
                bounded(body, n, false, false)
                    .into_iter()
                    .find(|(a, _)| *a >= at)
                    .map(|(a, b)| (a, b, *n))
            })
            .min_by_key(|(a, b, _)| (*a, std::cmp::Reverse(*b)))
        {
            let e = by
                .entry((file.to_string(), best.2.to_string()))
                .or_insert_with(|| (0, ln.to_string(), String::new()));
            if e.2 != ln {
                e.0 += 1;
            }
            e.2 = ln.to_string();
            at = best.1;
        }
    }
    by
}

/// The lines inside each ```bash, sh, shell or console fence of a doc, one list per fence.
fn shell_fences(text: &str) -> Vec<Vec<&str>> {
    let open = Ere::new("^[[:space:]]*```(bash|sh|shell|console)[[:space:]]*$");
    let close = Ere::new("^[[:space:]]*```");
    let mut fences: Vec<Vec<&str>> = Vec::new();
    let mut inblock = false;
    for l in lines(text) {
        if open.is_match(l) {
            inblock = true;
            fences.push(Vec::new());
        } else if close.is_match(l) {
            inblock = false;
        } else if inblock {
            if let Some(f) = fences.last_mut() {
                f.push(l);
            }
        }
    }
    fences
}

/// The shell functions the fences define (`name()` or `function name`).
fn defined_fns(fences: &[Vec<&str>]) -> HashSet<String> {
    let def = Ere::new(
        "^[[:space:]]*(function[[:space:]]+[a-z][a-z0-9_-]*|[a-z][a-z0-9_-]*[[:space:]]*\\(\\))",
    );
    let def_lead = Ere::new("^[[:space:]]*(function[[:space:]]+)?");
    let def_tail = Ere::new("[[:space:]]*\\(\\)$");
    let mut defined = HashSet::new();
    for l in fences.iter().flatten() {
        if let Some((a, b)) = def.captures(l).and_then(|g| g[0]) {
            let d = def_lead.replace(&l[a..b], "", false);
            defined.insert(def_tail.replace(&d, "", false));
        }
    }
    defined
}

/// The command word of each command line in one fence, skipping continuations, comments,
/// heredoc bodies, multi-line '...' strings and prose.
fn fence_cmds(fence: &[&str]) -> Vec<String> {
    let dq = Ere::new("\"[^\"]*\"");
    let hash = Ere::new("(^|[[:space:]])#.*$");
    let hd_re = Ere::new("<<-?[[:space:]]*[\"']?[A-Za-z_][A-Za-z0-9_]*");
    let hd_lead = Ere::new("^<<-?[[:space:]]*[\"']?");
    let prompt = Ere::new("^[$][[:space:]]+");
    let cont_re = Ere::new("(\\\\|\\||&&|\\|\\|)[[:space:]]*$");
    let shell = Ere::new("(^| )--?[A-Za-z]|(^| )[~/]|[a-z]/|\\||>|\\$\\(|^[a-z][a-z0-9_-]*$");
    let word = Ere::new("^[a-z][a-z0-9_-]*$");
    let (mut cmds, mut cont, mut inq, mut hd) = (Vec::new(), false, false, String::new());
    for l in fence.iter().filter(|l| !l.contains(IGNORE)) {
        let line = l.trim_start_matches([' ', '\t', '\r', '\x0b', '\x0c']);
        if !hd.is_empty() {
            if line == hd {
                hd.clear();
            }
            continue;
        }
        let tmp = hash.replace(&dq.replace(line, "", true), "", false);
        let nq = tmp.matches('\'').count();
        if inq {
            inq = nq.is_multiple_of(2);
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        inq = nq % 2 == 1;
        if let Some((a, b)) = hd_re.captures(&tmp).and_then(|g| g[0]) {
            hd = hd_lead.replace(&tmp[a..b], "", false);
        }
        let line = prompt.replace(line, "", false);
        let was = cont;
        cont = cont_re.is_match(&line);
        if was || !shell.is_match(&line) {
            continue;
        }
        if let Some(c) = line.split_whitespace().next().filter(|c| word.is_match(c)) {
            cmds.push(c.to_string());
        }
    }
    cmds
}

/// Each numeric default in the text files under `roots`, a script's `: "${NAME:=N}"` or a Rust table's
/// `("NAME", "N")` row: the value, or "" for a knob with two.
fn script_defaults(roots: &[String]) -> HashMap<String, String> {
    let mut files = Vec::new();
    walk(
        roots,
        false,
        &["target", "node_modules", ".git"],
        &mut files,
    );
    let def_res = [
        Ere::new("^[[:space:]]*: \"\\$\\{([A-Z][A-Z0-9_]*):=([0-9]+)\\}\""),
        Ere::new("^[[:space:]]*\\(\"([A-Z][A-Z0-9_]*)\", \"([0-9]+)\"\\),"),
    ];
    let mut vals: HashMap<String, HashSet<String>> = HashMap::new();
    let mut done = HashSet::new();
    for f in files {
        if !done.insert(f.clone()) {
            continue;
        }
        let Ok(b) = fs::read(&f) else { continue };
        if is_binary(&b) {
            continue;
        }
        for l in lines(&String::from_utf8_lossy(&b)) {
            if let Some(g) = def_res.iter().find_map(|re| re.captures(l)) {
                if let (Some((a, b)), Some((c, d))) = (g[1], g[2]) {
                    vals.entry(l[a..b].to_string())
                        .or_default()
                        .insert(l[c..d].to_string());
                }
            }
        }
    }
    vals.into_iter()
        .map(|(k, v)| {
            let one = if v.len() == 1 {
                v.into_iter().next().unwrap_or_default()
            } else {
                String::new()
            };
            (k, one)
        })
        .collect()
}

/// Each `NAME=N` an agentctl conf sets: the value, or "" for a knob set twice.
fn conf_values(agentctl: &str) -> HashMap<String, String> {
    let mut confs = Vec::new();
    walk(&[agentctl.to_string()], true, &[], &mut confs);
    let conf_re =
        Ere::new("^[[:space:]]*(export[[:space:]]+)?([A-Z][A-Z0-9_]*)=([0-9]+)([[:space:]#]|$)");
    let mut sets: HashMap<String, (usize, String)> = HashMap::new();
    for f in confs.iter().filter(|f| f.ends_with(".conf")) {
        for l in lines(&read(f).unwrap_or_default()) {
            if let Some(g) = conf_re.captures(l) {
                if let (Some((a, b)), Some((c, d))) = (g[2], g[3]) {
                    let e = sets.entry(l[a..b].to_string()).or_default();
                    e.0 += 1;
                    e.1 = l[c..d].to_string();
                }
            }
        }
    }
    sets.into_iter()
        .map(|(k, (n, v))| (k, if n == 1 { v } else { String::new() }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_keeps_words_whole() {
        assert_eq!(bounded("the Board row", "board", true, true), vec![(4, 9)]);
        assert!(bounded("the board-row", "board", true, true).is_empty());
        assert!(bounded("a/board", "board", true, true).is_empty());
        assert!(bounded("board.md", "board", true, true).is_empty());
        assert_eq!(bounded("the board.", "board", true, true).len(), 1);
        assert_eq!(bounded("x.board", "board", false, false).len(), 1);
    }

    #[test]
    fn walk_reads_a_file_root_and_skips_named_dirs() {
        let d = std::env::temp_dir().join(format!("sd-walk-{}", std::process::id()));
        let _ = fs::create_dir_all(d.join("target"));
        let _ = fs::create_dir_all(d.join("a"));
        let _ = fs::write(d.join("target/x"), "x");
        let _ = fs::write(d.join("a/y"), "y");
        let mut files = Vec::new();
        walk(
            &[d.to_string_lossy().into_owned()],
            false,
            &["target"],
            &mut files,
        );
        let _ = fs::remove_dir_all(&d);
        assert_eq!(files.len(), 1);
        assert!(files[0].ends_with("/a/y"));
    }
}
