//! skill-drift: checks the skill corpus and the docs against the systems they describe (its
//! `--help`, `help.txt`, is the contract). The verbs live in the files beside this one: the static
//! checks CI runs (`statics`), the references a doc makes (`refs`), the usage and registration
//! checks (`usage`), the passes that drive them (`drive`), the one-job modes (`modes`) and the
//! restated-instruction pass (`dups`).

mod drive;
mod dups;
mod modes;
mod refs;
mod statics;
mod systems;
mod usage;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::ere::{self, Ere};
use crate::read_text as read;
use agent_core::names::basename;

const HELP: &str = include_str!("help.txt");

/// A line holding this is skipped by every check that reads lines.
const IGNORE: &str = "skill-drift: ignore";

/// Commands so ubiquitous that their absence means a broken box, not a stale skill. Flagging these
/// would bury the one finding that matters.
const COMMON: &str = " cd ls cat echo grep sed awk cut sort uniq head tail find xargs tr wc
diff comm test printf read for while if then else fi do done case esac exit
export local return set shift source eval exec mkdir rm cp mv ln touch chmod
git curl jq ssh scp rsync tar gzip open pwd env sleep date true false npx bash
sh zsh python python3 node npm pnpm yarn make docker kubectl helm gh stow ";

/// The bash builtins and keywords `command -v` finds with no file on PATH, so a doc naming one is
/// never NOCMD and a Words `code:` naming one exists.
const BUILTINS: &[&str] = &[
    "alias",
    "bg",
    "bind",
    "break",
    "builtin",
    "caller",
    "case",
    "cd",
    "command",
    "compgen",
    "complete",
    "compopt",
    "continue",
    "coproc",
    "declare",
    "dirs",
    "disown",
    "do",
    "done",
    "echo",
    "elif",
    "else",
    "enable",
    "esac",
    "eval",
    "exec",
    "exit",
    "export",
    "false",
    "fc",
    "fg",
    "fi",
    "for",
    "function",
    "getopts",
    "hash",
    "help",
    "history",
    "if",
    "in",
    "jobs",
    "kill",
    "let",
    "local",
    "logout",
    "mapfile",
    "popd",
    "printf",
    "pushd",
    "pwd",
    "read",
    "readarray",
    "readonly",
    "return",
    "select",
    "set",
    "shift",
    "shopt",
    "source",
    "suspend",
    "test",
    "then",
    "time",
    "times",
    "trap",
    "true",
    "type",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unset",
    "until",
    "wait",
    "while",
];

/// The known categories. A skill outside this set is a typo or a taxonomy that grew without anyone
/// deciding to grow it; either way it should be a review conversation, not a silent new directory.
const CATEGORIES: &str =
    " authoring memory messaging monitoring ops reference research tickets workstreams ";

/// The per-skill description budget, in bytes. Measured 2026-11-02: the listing shares about 30 KB
/// across 129 skills and commands, and with descriptions totalling 72 KB, 88 of them arrived as a
/// bare name. 300 B each keeps the whole corpus inside the listing.
const DESC_MAX: usize = 300; // limit(size): one skill's share of the listing
const SKILL_MAX: usize = 500; // limit(size): SKILL.md lines
/// How old metadata.reviewed may get before STALE, in days.
const STALE_DAYS: i64 = 180; // mechanism: a fixed span, set by nothing (ar-11897)
/// The transcript span UNUSED and the dups pass read, in days.
const USAGE_DAYS: i64 = 90; // mechanism: a fixed span, set by nothing (ar-11897)
/// The span the skill-usage toggle and PROMOTE count sessions over, in days.
const TOGGLE_DAYS: i64 = 30; // mechanism: a fixed span, set by nothing (ar-11897)

/// The one heading every skill carries (the majority form when the standard was written).
const HEADING: &str = "## Scope and triggers";

/// Every sign a skill was used: a Skill call, a typed command, its body loaded, its SKILL.md read, a
/// file under it run, its CLI run. Counting only the first two hid skills that sessions reach by a
/// route or a queue brief.
const USE_KINDS: &str = "skill,slash,body,read,script,mention";

/// A knob named with a number right after it: "`NAME` (N)", "NAME (default N)", "NAME is N". A unit
/// after the number (`TRIAGE_WATCH_AFTER` (30m) for 1800 seconds) is a conversion, not the value, so
/// it is skipped. "(N; the conf sets M)" claims both the default and the conf value, and each is
/// checked.
const KNOB_RE: &str = "[A-Z][A-Z0-9]*_[A-Z0-9_]*`?[[:space:]]*(\\((default[[:space:]]+)?|(is|defaults? to|default)[[:space:]]+)([0-9]+)(; the conf sets ([0-9]+))?";

/// A `path:N` or `path:N-M` reference whose file exists and is shorter than N lines: the code moved
/// and the pointer did not. A ~/ path resolves from $HOME, a relative one from the doc's own repo.
const LINEREF_RE: &str = "(~/|\\$HOME/|\\.?[A-Za-z0-9_-]+/)[A-Za-z0-9._~/@-]*:[0-9]+(-[0-9]+)?";

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    #[default]
    Report,
    Json,
    Lint,
    WriteBaseline,
    Ratchet,
    Docs,
    Words,
    Dups,
    Overrides,
    Systems,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum WordsState {
    #[default]
    Absent,
    Empty,
    Ok,
}

/// One run: the settings read from the environment and the arguments, the findings, and what the
/// checks load once on first use.
#[derive(Default)]
struct Ctx {
    mode: Mode,
    json: bool,
    home: String,
    checkout: String,
    agentctl: String,
    commands: String,
    claude_md: String,
    stale_days: i64,
    usage_days: i64,
    toggle_days: i64,
    toggle_max: i64,
    settings: String,
    recall: String,
    hand_methods: String,
    systems_doc: String,
    fleet_triage: String,
    listing_max: i64,
    fixes: String,
    retired_list: String,
    publ: String,
    priv_: String,
    skills: String,
    lint_dir: String,
    profile: String,
    ratchet_base: String,
    allow_empty: bool,
    dups_check: bool,
    dups_files: Vec<String>,
    lint_baseline: String,
    system_ids: Vec<String>,
    own_ids: Vec<String>,
    map_read: bool,
    map_bad: String,
    drift_docs: String,
    /// "TYPE|skill|item|detail"
    findings: Vec<String>,
    /// (KNOB_CONF, KNOB_DEF): the value the agentctl confs set, and the `: "${NAME:=N}"` default in
    /// the scripts of this checkout; "" for a knob set twice. Loaded on first use.
    knobs: Option<(HashMap<String, String>, HashMap<String, String>)>,
    words_loaded: bool,
    words_state: WordsState,
    /// (retired phrase, the word that replaces it), in the doc's order.
    word_not: Vec<(String, String)>,
    /// (word, its code: spans), in the doc's order.
    word_code: Vec<(String, Vec<String>)>,
    word_line: HashMap<String, usize>,
    word_bad: Vec<(String, String)>,
    names_loaded: bool,
    /// (retired name, what to say instead), in the list's order.
    name_say: Vec<(String, String)>,
    name_bad: Vec<(String, String)>,
    name_exempt: Vec<String>,
    line_count: HashMap<String, usize>,
    used: HashMap<String, i64>,
    bypass: HashMap<String, i64>,
    bypass_covered: HashMap<String, i64>,
    denied: HashMap<String, i64>,
    prerow: HashMap<String, i64>,
    replaces: HashMap<String, i64>,
    nameonly: HashSet<String>,
    since: String,
    covered: String,
    seen: HashMap<String, String>,
    /// (path, text) of each route doc, read once for every hide candidate `routed` checks.
    route_docs: Vec<(String, String)>,
}

pub fn run(args: &[String]) -> i32 {
    let mut c = match Ctx::new(args) {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    match c.mode {
        Mode::Overrides => c.overrides(),
        Mode::Words => c.words(),
        Mode::Docs => c.docs(),
        Mode::Systems => c.systems(),
        Mode::Dups => c.dups(),
        Mode::Ratchet => c.ratchet(),
        _ => c.corpus(),
    }
}

/// A whole number from the environment, its default when unset or not a number.
fn num_env(k: &str, d: i64) -> i64 {
    crate::env_set(k)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(d)
}

/// One line to stdout; a closed pipe is not an error worth a panic.
fn out(s: &str) {
    let _ = writeln!(std::io::stdout(), "{s}");
}

/// Text as it stands to stdout.
fn out_raw(s: &str) {
    let _ = std::io::stdout().write_all(s.as_bytes());
}

/// The lines as grep and awk read them: split on newline, a final newline ending the last line.
fn lines(text: &str) -> Vec<&str> {
    let mut v: Vec<&str> = text.split('\n').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// `sed -n '2,/^---$/p'`: line 2 through the first `---` line from line 3 on, inclusive; to the end
/// when there is none.
fn fm(text: &str) -> Vec<&str> {
    let mut v = Vec::new();
    for (i, l) in lines(text).into_iter().enumerate().skip(1) {
        v.push(l);
        if i >= 2 && l == "---" {
            break;
        }
    }
    v
}

/// Some frontmatter line matches the ERE.
fn fm_has(text: &str, re: &str) -> bool {
    let re = Ere::new(re);
    fm(text).iter().any(|l| re.is_match(l))
}

/// The first frontmatter line's value after `prefix` (an ERE anchored at the line start, ending
/// in the whitespace it eats), as `sed -n 's/^prefix//p' | awk 'NR==1'` prints it.
fn fm_value(text: &str, prefix: &str) -> Option<String> {
    let re = Ere::new(prefix);
    fm(text).iter().find_map(|l| {
        re.captures(l)
            .and_then(|g| g[0])
            .filter(|(a, _)| *a == 0)
            .map(|(_, b)| l[b..].to_string())
    })
}

/// A path's directory, as dirname prints it.
fn dirname(p: &str) -> String {
    let t = p.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => t[..i].trim_end_matches('/').to_string(),
        None => ".".into(),
    }
}

/// A shell glob expanded as bash does with nullglob: each component with `*`, `?` or `[` matched
/// against a directory's names (a dot-name only by a pattern that starts with a dot), in the
/// locale's order; a literal component must exist. A pattern that matches nothing gives nothing.
fn expand(pat: &str) -> Vec<String> {
    let parts: Vec<&str> = pat.split('/').collect();
    let mut cur = vec![parts[0].to_string()];
    let last = parts.len() - 1;
    for (i, comp) in parts.iter().enumerate().skip(1) {
        let mut next = Vec::new();
        for base in &cur {
            if comp.is_empty() {
                next.push(base.clone());
                continue;
            }
            if !comp.contains(['*', '?', '[']) {
                let p = format!("{base}/{comp}");
                let ok = if i == last {
                    fs::symlink_metadata(&p).is_ok()
                } else {
                    Path::new(&p).is_dir()
                };
                if ok {
                    next.push(p);
                }
                continue;
            }
            let dir = if base.is_empty() { "/" } else { base.as_str() };
            let Ok(rd) = fs::read_dir(dir) else { continue };
            let mut names: Vec<String> = rd
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| (comp.starts_with('.') || !n.starts_with('.')) && ere::glob(comp, n))
                .collect();
            names.sort_by(|a, b| ere::collate(a, b));
            for n in names {
                let p = format!("{base}/{n}");
                if i == last || Path::new(&p).is_dir() {
                    next.push(p);
                }
            }
        }
        cur = next;
    }
    if parts.len() == 1 {
        return cur
            .into_iter()
            .filter(|p| fs::symlink_metadata(p).is_ok())
            .collect();
    }
    cur
}

/// The subdirectories of `dir`, symlinks followed, as `"$dir"/*/` lists them.
fn subdirs(dir: &str) -> Vec<String> {
    expand(&format!("{dir}/*"))
        .into_iter()
        .filter(|p| Path::new(p).is_dir())
        .collect()
}

/// `readlink -e`: the canonical path of something that exists.
fn readlink_e(p: &str) -> Option<String> {
    if p.is_empty() {
        return None;
    }
    fs::canonicalize(p)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

/// `readlink -m`: canonical where it exists, the rest appended.
fn readlink_m(p: &str) -> String {
    crate::queue::planscan::realpath_m(p)
}

/// Sorted in the locale's order, duplicates dropped, as `sort -u` prints lines.
fn sort_u(v: &mut Vec<String>) {
    v.sort_by(|a, b| ere::collate(a, b));
    v.dedup();
}

/// `git -C dir <args>`: its stdout with the trailing newlines cut, or None when it fails.
fn git(dir: &str, args: &[&str]) -> Option<String> {
    let o = crate::output(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    o.status.success().then(|| {
        String::from_utf8_lossy(&o.stdout)
            .trim_end_matches('\n')
            .to_string()
    })
}

/// A file grep reads as binary: a NUL, or bytes that are not UTF-8.
fn is_binary(b: &[u8]) -> bool {
    b.contains(&0) || std::str::from_utf8(b).is_err()
}

/// `printf '%-Ns'`: padded with spaces to `n` bytes, never cut.
fn pad(s: &str, n: usize) -> String {
    let mut o = s.to_string();
    while o.len() < n {
        o.push(' ');
    }
    o
}

/// `command -v`: a builtin, a keyword or an executable on PATH.
fn on_path(c: &str) -> bool {
    BUILTINS.contains(&c) || crate::which(c).is_some()
}

/// The bash's `is_repo_root`: `dir` is the top of its own git checkout.
fn is_repo_root(dir: &str) -> bool {
    if !Path::new(dir).is_dir() {
        return false;
    }
    match git(dir, &["rev-parse", "--show-toplevel"]) {
        Some(top) if !top.is_empty() => {
            readlink_e(&top).is_some() && readlink_e(&top) == readlink_e(dir)
        }
        _ => false,
    }
}

/// The type, skill, item and detail of a finding.
fn split4(f: &str) -> (&str, &str, &str, &str) {
    let mut it = f.splitn(4, '|');
    (
        it.next().unwrap_or(""),
        it.next().unwrap_or(""),
        it.next().unwrap_or(""),
        it.next().unwrap_or(""),
    )
}

/// What the arguments say: the mode and each mode's own options.
struct Args {
    mode: Mode,
    json: bool,
    lint_dir: String,
    dups_check: bool,
    dups_files: Vec<String>,
    profile: String,
    ratchet_base: String,
    allow_empty: bool,
}

impl Args {
    fn parse(args: &[String]) -> Result<Args, i32> {
        let a1 = args.first().map(String::as_str).unwrap_or("");
        let a2 = args.get(1).map(String::as_str).unwrap_or("");
        let mut a = Args {
            mode: Mode::Report,
            json: false,
            lint_dir: String::new(),
            dups_check: false,
            dups_files: Vec::new(),
            profile: "full".into(),
            ratchet_base: "origin/main".into(),
            allow_empty: false,
        };
        a.mode = match a1 {
            "--json" => Mode::Json,
            "--lint" => Mode::Lint,
            "--write-lint-baseline" => Mode::WriteBaseline,
            "--ratchet" => Mode::Ratchet,
            "--docs" => Mode::Docs,
            "--words" => {
                a.lint_dir = if a2.is_empty() { ".".into() } else { a2.into() };
                Mode::Words
            }
            "--dups" => Mode::Dups,
            "--overrides" => Mode::Overrides,
            "--systems" => Mode::Systems,
            "-h" | "--help" => {
                out_raw(HELP);
                return Err(0);
            }
            _ => Mode::Report,
        };
        if matches!(a.mode, Mode::Docs | Mode::Overrides | Mode::Systems) {
            a.json = a2 == "--json";
        }
        if a.mode == Mode::Dups {
            a.parse_dups(&args[1..])?;
        }
        if matches!(a.mode, Mode::Lint | Mode::WriteBaseline | Mode::Ratchet) {
            a.parse_lint(&args[1..])?;
        }
        Ok(a)
    }

    /// `--dups [--json] [--check | --file PATH...]`
    fn parse_dups(&mut self, args: &[String]) -> Result<(), i32> {
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--json" => self.json = true,
                "--check" => self.dups_check = true,
                "--file" => {
                    let p = args.get(i + 1).map(String::as_str).unwrap_or("");
                    if p.is_empty() || p.starts_with("--") {
                        eprintln!("skill-drift --dups --file needs a path");
                        return Err(2);
                    }
                    self.dups_files.push(p.to_string());
                    i += 1;
                }
                other => {
                    eprintln!("skill-drift --dups: unknown argument {other}");
                    return Err(2);
                }
            }
            i += 1;
        }
        if self.dups_check && !self.dups_files.is_empty() {
            eprintln!("skill-drift --dups: --check and --file do not combine");
            return Err(2);
        }
        Ok(())
    }

    /// `--lint|--write-lint-baseline|--ratchet [DIR [BASE]] [--profile P] [--allow-empty]`
    fn parse_lint(&mut self, args: &[String]) -> Result<(), i32> {
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--profile" => {
                    self.profile = args.get(i + 1).cloned().unwrap_or_default();
                    i += 1;
                }
                "--allow-empty" => self.allow_empty = true,
                other if self.lint_dir.is_empty() => self.lint_dir = other.to_string(),
                other => self.ratchet_base = other.to_string(),
            }
            i += 1;
        }
        if self.lint_dir.is_empty() {
            self.lint_dir = std::env::current_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| crate::var("PWD"));
        }
        // A typo here would run the wrong contract and report it clean.
        if self.profile != "full" && self.profile != "project" {
            eprintln!(
                "skill-drift: unknown profile '{}' (full|project)",
                self.profile
            );
            return Err(2);
        }
        if self.allow_empty && self.mode != Mode::Lint {
            eprintln!("skill-drift: --allow-empty goes with --lint only");
            return Err(2);
        }
        Ok(())
    }
}

impl Ctx {
    fn new(args: &[String]) -> Result<Ctx, i32> {
        let a = Args::parse(args)?;
        let home = crate::var("HOME");
        let checkout = crate::front::own_path()
            .ok()
            .and_then(|p| {
                p.ancestors()
                    .nth(5)
                    .map(|c| c.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "/nonexistent".into());
        let bin = format!("{checkout}/.local/bin");
        let retired = crate::var_or(
            "SKILL_RETIRED",
            &format!("{checkout}/.config/skill-drift/retired"),
        );
        let mut c = Ctx {
            agentctl: crate::var_or("AGENTCTL_CONF", &format!("{home}/.config/agentctl")),
            commands: crate::var_or("CLAUDE_COMMANDS", &format!("{home}/.claude/commands")),
            claude_md: crate::var_or("CLAUDE_MD", &format!("{home}/.claude/CLAUDE.md")),
            settings: crate::var_or("SKILL_SETTINGS", &format!("{home}/.claude/settings.json")),
            // The one usage counter, beside this checkout: a worktree run uses the worktree's copy.
            recall: crate::var_or("CLAUDE_RECALL", &format!("{bin}/claude-recall")),
            // The owner of metadata.replaces (the hand-typed forms a skill retires).
            hand_methods: format!("{checkout}/.claude/hooks/hand_methods.py"),
            systems_doc: crate::var_or(
                "SKILL_SYSTEMS_DOC",
                &format!("{bin}/../src/docs/systems.md"),
            ),
            fleet_triage: crate::var_or("SKILL_FLEET_TRIAGE", &format!("{bin}/fleet-triage")),
            fixes: format!("{checkout}/.config/skill-drift/fixes.txt"),
            retired_list: readlink_m(&retired),
            skills: crate::var_or("CLAUDE_SKILLS", &format!("{home}/.claude/skills")),
            publ: crate::var_or("DOTFILES", &format!("{home}/.dotfiles")),
            priv_: crate::var_or("DOTFILES_PRIVATE", &format!("{home}/.dotfiles-private")),
            lint_baseline: crate::var_or(
                "SKILL_LINT_BASELINE",
                &format!("{}/tests/skill-lint.baseline", a.lint_dir),
            ),
            drift_docs: crate::var("DRIFT_DOCS"),
            home,
            checkout,
            mode: a.mode,
            json: a.json,
            lint_dir: a.lint_dir,
            profile: a.profile,
            ratchet_base: a.ratchet_base,
            allow_empty: a.allow_empty,
            dups_check: a.dups_check,
            dups_files: a.dups_files,
            ..Ctx::default()
        };
        c.read_numbers();
        c.load_systems();
        Ok(c)
    }

    /// The day spans, fixed (nothing sets them, ar-11897), and the limits, each from its
    /// environment variable.
    fn read_numbers(&mut self) {
        self.stale_days = STALE_DAYS;
        self.usage_days = USAGE_DAYS;
        self.toggle_days = TOGGLE_DAYS;
        // A listed skill used in this many sessions or fewer in TOGGLE_DAYS goes name-only, and a
        // name-only one is listed again past twice it. One audit session reading a SKILL.md is a
        // use, so a bar of 0 brought 19 of 35 name-only skills back on 2026-11-08 (about 4.5K
        // chars on every request) for one to four sessions each.
        self.toggle_max = num_env("SKILL_TOGGLE_MAX_SESSIONS", 5);
        // What this tree may spend of the shared listing. The listing is about 30 KB, and the
        // harness adds built-in and plugin entries no deployed tree can show (about 3.3 KB,
        // measured 2026-12-07), so 24 KB was the most before entries went bare. 18 KB is the
        // context budget: the listing is paid on every session's first turn (23.2 KB median,
        // 2026-12-04..06, ar-8004), so adding a listed skill means cutting another.
        self.listing_max = num_env("SKILL_LISTING_MAX", 18432);
    }

    /// The system vocabulary: the Systems table of systems.md, plus the own ids of the first project
    /// map found: SKILL_PROJECT_MAP when set (alone, so a test can say "no map"), else the linted
    /// checkout's own (the private repo carries it), else the private overlay's.
    fn load_systems(&mut self) {
        let row = Ere::new("^\\| *[a-z][a-z-]* *\\|");
        let mut on = false;
        for l in lines(&read(&self.systems_doc).unwrap_or_default()) {
            if l.starts_with("## ") {
                on = l == "## Systems";
                continue;
            }
            if on && row.is_match(l) {
                self.system_ids
                    .push(l.split('|').nth(1).unwrap_or("").replace(' ', ""));
            }
        }
        let maps: Vec<String> = match std::env::var_os("SKILL_PROJECT_MAP") {
            Some(m) => vec![m.to_string_lossy().into_owned()],
            None => vec![
                if self.lint_dir.is_empty() {
                    String::new()
                } else {
                    format!("{}/.config/shared-hooks/project-map.json", self.lint_dir)
                },
                format!("{}/.config/shared-hooks/project-map.json", self.priv_),
            ],
        };
        for m in maps {
            if m.is_empty() || !Path::new(&m).is_file() {
                continue;
            }
            match own_ids(&m) {
                Some(ids) => {
                    self.own_ids = ids;
                    self.map_read = true;
                }
                None => self.map_bad = m,
            }
            break;
        }
    }

    /// No Systems table was read.
    fn systems_blank(&self) -> bool {
        self.system_ids.iter().all(|s| s.is_empty())
    }

    /// `id` is a registered system id (an empty one passes, as the bash's string match let it).
    fn known_id(&self, id: &str) -> bool {
        id.is_empty() || self.system_ids.iter().chain(&self.own_ids).any(|x| x == id)
    }

    fn add(&mut self, t: &str, s: &str, p: &str, d: &str) {
        self.findings.push(format!("{t}|{s}|{p}|{d}"));
    }

    /// A path with the home directory written as `~`.
    fn tilde(&self, p: &str) -> String {
        agent_core::paths::tilde_in(Path::new(&self.home), Path::new(p))
    }

    /// `~/` and `$HOME/` at the start made the home directory.
    fn expand_home(&self, p: &str) -> String {
        if let Some(r) = p.strip_prefix("~/") {
            return format!("{}/{r}", self.home);
        }
        if let Some(r) = p.strip_prefix("$HOME/") {
            return format!("{}/{r}", self.home);
        }
        p.to_string()
    }
}

/// The ids a project map declares under its trackers' `systems`, sorted and unique; None when it
/// does not parse.
fn own_ids(path: &str) -> Option<Vec<String>> {
    let text = read(path)?;
    if text.trim().is_empty() {
        return Some(Vec::new());
    }
    let v = crate::json::parse(&text)?;
    let trackers = match &v {
        crate::json::Value::Null => return Some(Vec::new()),
        crate::json::Value::Obj(_) => v.get("trackers").cloned().unwrap_or_default(),
        _ => return None,
    };
    let list: Vec<crate::json::Value> = match trackers {
        crate::json::Value::Arr(a) => a,
        crate::json::Value::Obj(o) => o.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    };
    let mut ids: Vec<String> = list
        .iter()
        .filter(|t| matches!(t, crate::json::Value::Obj(_)))
        .filter_map(|t| t.get("systems"))
        .filter(|s| matches!(s, crate::json::Value::Obj(_)))
        .flat_map(|s| s.entries().iter().map(|(k, _)| k.clone()))
        .collect();
    ids.sort();
    ids.dedup();
    Some(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fm_stops_at_the_closing_fence_from_line_three() {
        assert_eq!(fm("---\nname: a\n---\nbody\n"), vec!["name: a", "---"]);
        assert_eq!(fm("---\n---\nx\n---\n"), vec!["---", "x", "---"]);
        assert_eq!(fm("---\nname: a\n"), vec!["name: a"]);
    }

    #[test]
    fn fm_value_takes_the_first_line_after_its_prefix() {
        let t = "---\nmetadata:\n  category:  ops \n  category: x\n---\n";
        assert_eq!(
            fm_value(t, "^  category:[[:space:]]*").as_deref(),
            Some("ops ")
        );
        assert_eq!(fm_value(t, "^  tags:[[:space:]]*"), None);
    }

    #[test]
    fn dirname_and_basename_read_as_the_tools_do() {
        assert_eq!(dirname("/a/b/c"), "/a/b");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("a"), ".");
        assert_eq!(basename("/a/b/"), "b");
    }

    #[test]
    fn the_day_spans_are_fixed_and_no_environment_moves_them() {
        // The bash read SKILL_STALE_DAYS, SKILL_USAGE_DAYS and SKILL_TOGGLE_DAYS, which nothing set
        // (ar-11897): the spans are constants, so a stray variable changes no verdict.
        let mut c = Ctx::default();
        c.read_numbers();
        assert_eq!((c.stale_days, c.usage_days, c.toggle_days), (180, 90, 30));
    }
}
