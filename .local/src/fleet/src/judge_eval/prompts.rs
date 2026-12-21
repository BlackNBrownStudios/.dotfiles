//! `judge-eval prompts [lane|--all]`: what each lane is told and held to, in full. For every runner
//! conf with a SCORE= or PROMPT= (the default is all of them): the conf's header comment, model,
//! scoring truth, each PROMPT file with its includes in place and its sha (the prompt boundary a
//! score is cut at), the SCHEMA, the conf gates the call obeys (its own DELAY_RULES,
//! PROMOTE_BAR_SELF, PROMOTE_BAR_REPO, PRECEDENTS and the judge's hard stops, the calling runner's
//! conf settings, and the data files a caller's decisions read) and the lines that call the lane,
//! where its input is built. A PROMPT file that cannot be read, or a lane with no PROMPT, is an
//! error (exit 1), never a skipped lane.

use super::{blob_sha, colon_list, expand, Confs, TOOL};
use crate::call::say;
use crate::ere::Ere;
use crate::text::{cat, or_none};
use agent_core::settings::Settings;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The settings of a conf that are not gates: what makes it a runner (what it is, when it runs, what
/// it costs). Every other setting of a calling runner's conf is a gate its calls obey.
const RUNNER_KEYS: &[&str] = &[
    "NAME",
    "KIND",
    "SCOPE",
    "AUTOSTART",
    "ENABLED",
    "DESCRIPTION",
    "SKILL",
    "EFFECT",
    "LANE",
    "DETAIL",
    "COMMAND",
    "SCHEDULE",
    "INBOX",
    "ROLE",
    "PRIORITY",
    "TIER",
    "OVERSEES",
    "HARNESS",
    "MODEL",
    "ROUTE",
    "DATA_CLASS",
    "CALL_CONTEXT",
    "SCORE",
    "PROMPT",
    "SCHEMA",
    "CALLER",
    "BUDGET_CALL_USD",
    "BUDGET_DAY_USD",
    "MAX_CALLS_HOUR",
];
/// The settings of a judge's own conf that gate what its verdict does.
const LANE_GATE_VARS: &[&str] = &[
    "DELAY_RULES",
    "PROMOTE_BAR_SELF",
    "PROMOTE_BAR_REPO",
    "PRECEDENTS",
];
/// How many call sites a lane lists before the rest are counted.
const SITES_SHOWN: usize = 8; // mechanism: a screenful per lane
/// How many lines that run a lane's command variable are listed per site.
const VAR_LINES: usize = 4; // mechanism: the assignment's few uses, not the file
/// The width a called-from line is cut to.
const SITE_WIDTH: usize = 200; // mechanism: one terminal line or two, never a whole heredoc

const USAGE: &str = "usage: judge-eval prompts [lane|--all]";

/// The verb: its exit code.
pub fn run(args: &[String]) -> i32 {
    let confs = Confs::from_env();
    let lanes: Vec<String> = confs
        .lanes()
        .into_iter()
        // a value that does not read still names the lane, whose page then says so
        .filter(|a| {
            ["SCORE", "PROMPT"]
                .iter()
                .any(|k| confs.var(a, k) != Ok(String::new()))
        })
        .collect();
    if lanes.is_empty() {
        say(
            TOOL,
            &format!(
                "no runner conf in {} names a SCORE or a PROMPT",
                confs.dir().display()
            ),
        );
        return 1;
    }
    let mut want = Vec::new();
    for a in args {
        if a == "--all" {
            continue;
        }
        if a.starts_with('-') {
            say(TOOL, USAGE);
            return 2;
        }
        if !lanes.contains(a) {
            say(TOOL, &format!("no lane '{a}' (lanes: {})", lanes.join(" ")));
            return 2;
        }
        want.push(a.clone());
    }
    if want.is_empty() {
        want = lanes;
    }
    let ctx = Ctx::from_env();
    let mut rc = 0;
    for a in &want {
        let (text, ok) = lane(&confs, &ctx, a);
        let _ = std::io::stdout().lock().write_all(text.as_bytes());
        if !ok {
            rc = 1;
        }
    }
    rc
}

/// What every lane's page reads besides its confs: the settings layer (None when it cannot be
/// read, so no key has a row, as `agent-core settings has` answers then), the judge's hard stops and
/// the directories a lane is called from.
struct Ctx {
    settings: Option<Settings>,
    hard_stops: String,
    call_dirs: Vec<PathBuf>,
}

impl Ctx {
    fn from_env() -> Ctx {
        let set = crate::var("JUDGE_EVAL_CALL_DIRS");
        // The directories a lane is called from, colon-separated: the checkout's .local/bin and lib.
        let call_dirs = if set.is_empty() {
            match crate::front::local() {
                Ok(l) => vec![l.join("bin"), l.join("lib")],
                Err(e) => {
                    say(TOOL, &format!("no call sites are read: {e}"));
                    Vec::new()
                }
            }
        } else {
            colon_list(&set).into_iter().map(PathBuf::from).collect()
        };
        Ctx {
            settings: crate::front::settings().ok(),
            hard_stops: agent_core::shlib::judge_words("HARD_STOPS"),
            call_dirs,
        }
    }

    /// The setting runner.<id>.<NAME> when it has a registry row (an override or window over its
    /// conf line; Err naming it when it cannot be read), else the conf line as the conf sets it.
    fn lane_var(&self, confs: &Confs, id: &str, name: &str) -> Result<String, String> {
        let key = format!("runner.{id}.{name}");
        match &self.settings {
            Some(s) if s.has(&key) => s.require(&key),
            _ => confs.var(id, name),
        }
    }
}

/// The data files a calling runner's decisions read, colon-separated, by caller
/// (JUDGE_EVAL_GATE_FILES_<CALLER>, hyphens to underscores): fleet-dispatch reads its kind, class
/// and worker registries.
fn gate_files(caller: &str) -> Vec<String> {
    let name: String = caller
        .chars()
        .map(|c| match c {
            '-' => '_',
            c => c.to_ascii_uppercase(),
        })
        .collect();
    let mut v = crate::var(&format!("JUDGE_EVAL_GATE_FILES_{name}"));
    if v.is_empty() && name == "FLEET_DISPATCH" {
        let home = agent_core::session::home();
        let or = |k: &str, f: &str| {
            Some(crate::var(k))
                .filter(|x| !x.is_empty())
                .unwrap_or_else(|| {
                    home.join(".config/fleet-dispatch")
                        .join(f)
                        .display()
                        .to_string()
                })
        };
        v = [
            or("DISPATCH_KINDS", "kinds.json"),
            or("DISPATCH_CLASSES", "classes.json"),
            or("DISPATCH_WORKERS", "workers.json"),
        ]
        .join(":");
    }
    colon_list(&v)
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect()
}

/// One lane's page, and whether it read without a problem; each problem is said on stderr.
fn lane(confs: &Confs, ctx: &Ctx, a: &str) -> (String, bool) {
    let mut errs = Vec::new();
    let mut o = head(confs, a, &mut errs);
    o += &bodies(confs, a, &mut errs);
    o += &gates(confs, ctx, a, &mut errs);
    let caller = or_say(confs.var(a, "CALLER"), &mut errs);
    if !caller.is_empty() {
        o += &caller_gates(confs, &caller, &mut errs);
    }
    o += "\n--- called from ---\n";
    for l in called_from(&ctx.call_dirs, a) {
        o += &l;
        o += "\n";
    }
    o += "\n";
    for e in &errs {
        say(TOOL, &format!("{a}: {e}"));
    }
    (o, errs.is_empty())
}

/// A conf value, or empty with why it does not read added to `errs`, once per value.
fn or_say(v: Result<String, String>, errs: &mut Vec<String>) -> String {
    v.unwrap_or_else(|e| {
        if !errs.contains(&e) {
            errs.push(e);
        }
        String::new()
    })
}

/// The page's top: the conf's own header (its leading comment block), then its model, score and role.
fn head(confs: &Confs, a: &str, errs: &mut Vec<String>) -> String {
    let mut var = |k: &str| or_say(confs.var(a, k), errs);
    let mut o = format!("=== {a} ===\n");
    for l in cat(confs.path(a)).unwrap_or_default().lines() {
        let Some(c) = l.strip_prefix('#') else { break };
        o += c.strip_prefix(' ').unwrap_or(c);
        o += "\n";
    }
    let score = var("SCORE");
    o += &format!(
        "model: {}\nscored by: {}\nrole: {}\n",
        var("MODEL"),
        if score.is_empty() {
            "(not scored)"
        } else {
            &score
        },
        var("ROLE")
    );
    o
}

/// Each PROMPT file with its includes in place and its sha, then the SCHEMA when the conf names one.
fn bodies(confs: &Confs, a: &str, errs: &mut Vec<String>) -> String {
    let mut o = String::new();
    let set = confs.var(a, "PROMPT");
    if set == Ok(String::new()) {
        errs.push("its conf names no PROMPT".into());
    }
    let prompt = or_say(set, errs);
    for p in colon_list(&prompt) {
        match expand(Path::new(&p), 0) {
            Ok(body) => {
                o += &format!("\n--- PROMPT {p} (sha {}) ---\n", blob_sha(&body));
                o += &String::from_utf8_lossy(&body);
                o += "\n";
            }
            Err(_) => errs.push(format!("PROMPT={p} is not a readable file")),
        }
    }
    let schema = or_say(confs.var(a, "SCHEMA"), errs);
    if !schema.is_empty() {
        match cat(&schema) {
            Some(t) => o += &format!("\n--- SCHEMA {schema} ---\n{t}\n"),
            None => errs.push(format!("SCHEMA={schema} is not a readable file")),
        }
    }
    o
}

/// The lane's gate values in force, a wrapped value whole, not its first physical line.
fn gates(confs: &Confs, ctx: &Ctx, a: &str, errs: &mut Vec<String>) -> String {
    let mut gates = Vec::new();
    for k in LANE_GATE_VARS {
        match ctx.lane_var(confs, a, k) {
            Ok(v) if !v.is_empty() => gates.push(format!("{k}=\"{v}\"")),
            Ok(_) => {}
            Err(e) => {
                or_say(Err(e), errs);
            }
        }
    }
    if !or_say(confs.var(a, "DELAY_RULES"), errs).is_empty() {
        gates.push(format!("JUDGE_HARD_STOPS=\"{}\"", ctx.hard_stops));
    }
    format!(
        "\n--- gates in {a}.conf ---\n{}\n",
        or_none(&gates.join("\n"))
    )
}

/// The gates of the lane's caller: its conf's gate lines, or that it is a script, then its gate files.
fn caller_gates(confs: &Confs, caller: &str, errs: &mut Vec<String>) -> String {
    let mut o = format!("\n--- gates in {caller}.conf (its caller) ---\n");
    if confs.has(caller) {
        let text = cat(confs.path(caller)).unwrap_or_default();
        let cc: Vec<&str> = text.lines().filter(|l| caller_gate(l)).collect();
        o += &format!("{}\n", or_none(&cc.join("\n")));
    } else {
        o += &format!("no conf named {caller} (it is a script)\n");
    }
    for f in gate_files(caller) {
        match cat(&f) {
            Some(t) => o += &format!("\n--- {f} ---\n{t}\n"),
            None => errs.push(format!("gate file {f} is not readable")),
        }
    }
    o
}

/// A caller conf's line that sets a gate: `KEY=` of a key that is no runner key.
fn caller_gate(l: &str) -> bool {
    let Some((k, _)) = l.split_once('=') else {
        return false;
    };
    let mut c = k.chars();
    c.next().is_some_and(|f| f.is_ascii_uppercase())
        && c.all(|x| x.is_ascii_uppercase() || x.is_ascii_digit() || x == '_')
        && !RUNNER_KEYS.contains(&k)
}

/// Where the call's input is built: the lines in `dirs` that name the lane (`--agent <lane>`), the
/// first SITES_SHOWN of them, and for each that sets a command variable
/// (`: "${AGENT_ASK_JUDGE_CMD:=agentctl-run --agent ask-judge}"`) the lines of its file that run it.
/// A path is shown from its `.local/`, each line cut to SITE_WIDTH.
fn called_from(dirs: &[PathBuf], lane: &str) -> Vec<String> {
    let names = Ere::new(&format!("--agent[ =]\"?{lane}([^a-z0-9-]|$)"));
    // (file as named, line number, line) of each site, a line of agentctl-run or judge-eval dropped
    let mut sites: Vec<(String, usize, String)> = Vec::new();
    for f in dirs.iter().flat_map(|d| files_under(d)) {
        let shown = f.display().to_string();
        for (n, l) in lines_of(&f) {
            let site = format!("{shown}:{n}:{l}");
            if names.is_match(&l)
                && !site.contains("/agentctl-run:")
                && !site.contains("/judge-eval:")
            {
                sites.push((shown.clone(), n, l));
            }
        }
    }
    let mut out: Vec<String> = sites
        .iter()
        .take(SITES_SHOWN)
        .map(|(f, n, l)| format!("{f}:{n}:{l}"))
        .collect();
    if sites.is_empty() {
        out.push("(none found)".into());
    } else if sites.len() > SITES_SHOWN {
        out.push(format!("({} more not shown)", sites.len() - SITES_SHOWN));
    }
    let sets = Ere::new(":= *agentctl-run");
    for (f, _, l) in &sites {
        let Some(v) = cmd_var(l) else { continue };
        let runs = Ere::new(&format!("[$][{{(]?{v}([^A-Z_:=]|$)"));
        out.extend(
            lines_of(Path::new(f))
                .into_iter()
                .filter(|(_, x)| runs.is_match(x) && !sets.is_match(x))
                .take(VAR_LINES)
                .map(|(n, x)| format!("{f}:{n}:{x}")),
        );
    }
    out.into_iter().map(|l| shown_line(&l)).collect()
}

/// The command variable a call site sets, `: "${<VAR>:=agentctl-run --agent ...`.
fn cmd_var(l: &str) -> Option<&str> {
    let rest = l.strip_prefix(": \"${")?;
    let end = rest
        .find(|c: char| !(c.is_ascii_uppercase() || c == '_'))
        .unwrap_or(rest.len());
    let (v, tail) = rest.split_at(end);
    (!v.is_empty() && tail.starts_with(":=agentctl-run --agent ")).then_some(v)
}

/// A called-from line as shown: from the last `/.local/` on (a checkout's path dropped), cut to SITE_WIDTH bytes.
fn shown_line(l: &str) -> String {
    let l = l.rfind("/.local/").map_or(l, |i| &l[i + 1..]);
    let mut end = l.len().min(SITE_WIDTH);
    while !l.is_char_boundary(end) {
        end -= 1;
    }
    l[..end].to_string()
}

/// The regular files under `dir`, as `grep -r` walks it: a symlink inside is not followed, and the
/// names are taken in byte order.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    if dir.is_file() {
        return vec![dir.to_path_buf()];
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    let mut out = Vec::new();
    for e in entries {
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            out.extend(files_under(&e.path()));
        } else if t.is_file() {
            out.push(e.path());
        }
    }
    out
}

/// A text file's lines, numbered from 1; none for a file that holds a NUL (grep's binary file).
fn lines_of(f: &Path) -> Vec<(usize, String)> {
    let Ok(b) = std::fs::read(f) else {
        return Vec::new();
    };
    if b.contains(&0) {
        return Vec::new();
    }
    String::from_utf8_lossy(&b)
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, l.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_variable_is_read_from_its_assignment_only() {
        assert_eq!(
            cmd_var(": \"${X_CMD:=agentctl-run --agent the-judge}\""),
            Some("X_CMD")
        );
        assert_eq!(cmd_var("out=$($X_CMD -p x)"), None);
        assert_eq!(cmd_var(": \"${x_cmd:=agentctl-run --agent j}\""), None);
        assert_eq!(cmd_var(": \"${X:=other --agent j}\""), None);
    }

    #[test]
    fn a_caller_gate_is_a_setting_that_is_no_runner_key() {
        assert!(caller_gate("PRO_GATE_MAX=7"));
        assert!(!caller_gate("BUDGET_DAY_USD=5"));
        assert!(!caller_gate("lower=1"));
        assert!(!caller_gate("# NOTE=1"));
    }

    #[test]
    fn a_shown_line_drops_the_checkout_and_is_cut() {
        assert_eq!(
            shown_line("/h/.dotfiles/.local/bin/agent-ask:3:x"),
            ".local/bin/agent-ask:3:x"
        );
        assert_eq!(shown_line("/h/callers/c:1:y"), "/h/callers/c:1:y");
        assert_eq!(shown_line(&"a".repeat(300)).len(), SITE_WIDTH);
    }
}
