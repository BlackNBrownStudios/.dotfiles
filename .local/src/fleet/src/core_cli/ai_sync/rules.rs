//! The rules and MCP half: rulesync's output for Codex, Gemini, agy and opencode.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_core::paths::executable;
use fleet_base::json::{self, Value};

use super::super::autopull::capped;
use super::{tree, write_through, Paths, Said};

/// The script that splices the global CLAUDE.md's shared sections into the staged overview; the
/// private pre-commit runs it too, with `--check`.
pub(super) const SPLICE: &str = "splice-shared-rules.py"; // mechanism: the one splice both callers run

const START: &str = "# >>> dotfiles codex managed start >>>"; // mechanism: the markers earlier syncs wrote
const END: &str = "# <<< dotfiles codex managed end <<<"; // mechanism: as above
                                                          // Top-level keys must precede every table, so the owned keys get their own region at the head.
const HEAD_START: &str = "# >>> dotfiles codex owned keys start >>>"; // mechanism: as above
const HEAD_END: &str = "# <<< dotfiles codex owned keys end <<<"; // mechanism: as above

/// Characters that make a Claude deny no plain prefix: a glob, a pipe, a redirect, an expansion.
pub(super) const NOT_PREFIX: &[char] = &[
    '*', '|', '<', '>', '$', '~', ';', '&', '`', '"', '\'', '(', ')',
];

/// rulesync: `$RULESYNC_BIN`, else on PATH, else its installer's `~/.rulesync/bin`.
pub(super) fn rulesync(p: &Paths) -> Option<PathBuf> {
    p.rulesync_bin
        .clone()
        .filter(|b| executable(b))
        .or_else(|| fleet_base::which("rulesync"))
        .or_else(|| Some(p.home.join(".rulesync/bin/rulesync")).filter(|b| executable(b)))
}

pub(super) fn sync(p: &Paths, auto: bool, s: &mut Said) {
    let Some(bin) = rulesync(p) else {
        if auto {
            s.out("  rules: no rulesync on this host; the shared rules and MCP config left as they are");
        } else {
            s.fail("rulesync is required. Install it first:");
            s.err("  curl -fsSL https://github.com/dyoshikawa/rulesync/releases/latest/download/install.sh | bash");
        }
        return;
    };
    if !p.rulesync_root.is_dir() {
        // A public-only machine (no private overlay): nothing to sync.
        s.err(format!(
            "rulesync source ({}) absent - skipping the shared rules and MCP config.",
            p.rulesync_root.display()
        ));
        return;
    }
    let stage = match agent_core::files::private_temp_dir("ai-sync") {
        Ok(d) => d,
        Err(e) => return s.fail(format!("rules: no stage dir ({e})")),
    };
    staged(p, &bin, &stage, Here::of(p, auto), s);
    let _ = std::fs::remove_dir_all(&stage);
}

/// `src` copied into `dst` with every link resolved: on a --no-folding stow layout each file under
/// the rulesync root is a relative link into the private checkout, which dangles once copied as a
/// link, and rulesync then reads an empty tree and still exits 0.
fn stage_copy(src: &Path, dst: &Path) -> Result<(), String> {
    let t = tree(src);
    if let Some(b) = t.broken.first() {
        return Err(format!("{} is a link to nothing", b.display()));
    }
    for f in t.files {
        let rel = f.strip_prefix(src).unwrap_or(&f);
        let to = dst.join(rel);
        if let Some(dir) = to.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::copy(&f, &to).map_err(|e| format!("{}: {e}", f.display()))?;
    }
    Ok(())
}

/// Run `cmd`, its output lines into `s` as stderr lines; its exit as bash reads it
/// (127 when it could not start, 124 when [`capped`] ended it).
fn ran(cmd: &mut Command, s: &mut Said) -> i32 {
    cmd.stdin(Stdio::null());
    match fleet_base::output(cmd) {
        Ok(o) => {
            for l in String::from_utf8_lossy(&o.stdout)
                .lines()
                .chain(String::from_utf8_lossy(&o.stderr).lines())
            {
                s.err(l.to_string());
            }
            fleet_base::rc_of(o.status)
        }
        Err(e) => {
            s.err(format!("{:?}: {e}", cmd.get_program()));
            127
        }
    }
}

fn staged(p: &Paths, bin: &Path, stage: &Path, here: Here, s: &mut Said) {
    if let Err(e) = stage_copy(&p.rulesync_root, stage) {
        return s.fail(format!(
            "rules: could not stage {}: {e}",
            p.rulesync_root.display()
        ));
    }
    // rulesync exits 0 even when it cannot read its own inputs, so the staged tree is the only
    // place a broken source is still detectable.
    let overview = stage.join(".rulesync/rules/overview.md");
    if !agent_core::files::nonempty(&overview) {
        s.fail("Staged rulesync tree is missing or empty: .rulesync/rules/overview.md");
        return s.err(format!(
            "  (source: {} - check for dangling symlinks)",
            p.rulesync_root.display()
        ));
    }
    // The shared sections live only in the global CLAUDE.md: overview.md names them with markers.
    let args = [&p.codex_dir.join(SPLICE), &overview, &p.rules_claude_md];
    let args = args.map(|a| a.to_string_lossy());
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    let rc = ran(&mut capped(p.child_secs, "python3", &args), s);
    if rc != 0 {
        return s.fail(format!(
            "rules: {SPLICE} failed (exit {rc}); nothing written"
        ));
    }
    let mut gen = capped(
        p.child_secs,
        &bin.to_string_lossy(),
        &[
            "generate",
            "--targets",
            "codexcli,geminicli,opencode",
            "--features",
            "rules,mcp",
        ],
    );
    gen.current_dir(stage).stdout(Stdio::null());
    let rc = ran(&mut gen, s);
    if rc != 0 {
        return s.fail(format!(
            "rules: {} generate failed (exit {rc}); nothing written",
            bin.display()
        ));
    }
    for f in ["AGENTS.md", ".codex/config.toml", "opencode.jsonc"] {
        if !stage.join(f).is_file() {
            return s.fail(format!(
                "Missing expected Rulesync output: {}",
                stage.join(f).display()
            ));
        }
    }
    write(p, stage, here, s);
}

/// One write, its error a failed line.
fn put(path: &Path, body: impl AsRef<[u8]>, s: &mut Said) -> bool {
    match write_through(path, body) {
        Ok(()) => true,
        Err(e) => {
            s.fail(format!("could not write {}: {e}", path.display()));
            false
        }
    }
}

/// The tools whose files a run writes: all of them on a hand run; on the autopull run, only one
/// whose home is here, so a host with Codex alone grows no `~/.gemini` or opencode dir. opencode's
/// two files are links into the private checkout on a stowed host: the pull itself brings those, and an
/// unattended write there would leave it dirty and block the next pull.
#[derive(Clone, Copy)]
struct Here {
    codex: bool,
    gemini: bool,
    opencode: bool,
    /// opencode's home is here and its files came with the pull.
    pulled: bool,
}

impl Here {
    fn of(p: &Paths, auto: bool) -> Here {
        let at = |h: &Path| !auto || h.is_dir();
        let home = &p.opencode_home;
        let pulled = auto
            && home.is_dir()
            && [
                home.clone(),
                home.join("AGENTS.md"),
                home.join("opencode.json"),
            ]
            .iter()
            .any(|f| f.is_symlink());
        Here {
            codex: at(&p.codex_home),
            gemini: at(&p.gemini_home),
            opencode: at(home) && !pulled,
            pulled,
        }
    }
}

fn write(p: &Paths, stage: &Path, here: Here, s: &mut Said) {
    // Gemini is optional: rulesync 11.x emits nothing for geminicli, and a merge against an absent
    // stage would write an empty mcpServers over the live one.
    let gemini_rules = stage.join("GEMINI.md");
    let gemini_mcp = stage.join(".gemini/settings.json");
    let gemini = (gemini_rules.is_file(), gemini_mcp.is_file());
    if here.gemini && gemini != (true, true) {
        s.err(format!(
            "note: rulesync emitted no Gemini output; leaving {} untouched",
            p.gemini_home.display()
        ));
    }
    let agents = std::fs::read(stage.join("AGENTS.md")).unwrap_or_default();
    // Claude's CLAUDE.md is a stow link and its MCP servers live in each repo's .mcp.json: never here.
    if here.codex {
        put(&p.codex_home.join("AGENTS.md"), &agents, s);
        codex_config(p, stage, s);
    }
    let denies = if here.gemini {
        gemini_and_agy(p, stage, &agents, gemini, s)
    } else {
        String::new()
    };
    if here.opencode {
        put(&p.opencode_home.join("AGENTS.md"), &agents, s);
        let json = p.opencode_home.join("opencode.json");
        if let Err(e) = opencode_mcp(&json, &stage.join("opencode.jsonc")) {
            s.fail(e);
        }
    }
    summary(p, here, gemini.0 || gemini.1, &denies, s);
    if here.opencode {
        opencode_dirty(p, s);
    }
}

/// Gemini's rules and settings (each only when rulesync emitted it), then agy's files; agy's deny
/// count, or "not written".
fn gemini_and_agy(
    p: &Paths,
    stage: &Path,
    agents: &[u8],
    gemini: (bool, bool),
    s: &mut Said,
) -> String {
    if gemini.0 {
        let rules = std::fs::read(stage.join("GEMINI.md")).unwrap_or_default();
        put(&p.gemini_home.join("GEMINI.md"), rules, s);
    }
    if gemini.1 {
        let mcp = stage.join(".gemini/settings.json");
        if let Err(e) = gemini_settings(&p.gemini_home.join("settings.json"), &mcp) {
            s.fail(e);
        }
    }
    let denies = agy(p, agents, s);
    if let Err(e) = agy_mcp(&p.agy_mcp, &stage.join(".rulesync/mcp.json"), s) {
        s.fail(e);
    }
    denies
}

/// agy's always-on rule, its skills path and its denies; the deny count, or "not written".
fn agy(p: &Paths, agents: &[u8], s: &mut Said) -> String {
    // agy reads neither GEMINI.md nor ~/.claude: its root is ~/.gemini/config (rules/*.md,
    // skills.json). Its skills are one declared path to the Claude corpus, so no skill needs a sync.
    let agy = p.gemini_home.join("config");
    let mut fleet = b"---\ntrigger: always_on\n---\n\n".to_vec();
    fleet.extend_from_slice(agents);
    put(&agy.join("rules/fleet.md"), fleet, s);
    let corpus = p.claude_home.join("skills");
    if let Err(e) = agy_skills(&agy.join("skills.json"), &corpus.to_string_lossy()) {
        s.fail(e);
    }
    match agy_deny(p) {
        Ok(n) => n.to_string(),
        Err(e) => {
            // agy's deny list is one more guard, not the run's point: the rest still syncs.
            s.err(e);
            "not written".into()
        }
    }
}

/// The closing lines: every file the run wrote, a tool with no home here named as skipped.
fn summary(p: &Paths, here: Here, gemini: bool, denies: &str, s: &mut Said) {
    let (c, g, o) = (
        p.codex_home.display(),
        p.gemini_home.display(),
        p.opencode_home.display(),
    );
    let skipped = |s: &mut Said, tool: &str, home: &dyn std::fmt::Display| {
        s.out(format!("  {tool}: skipped (no {home} on this host)"));
    };
    s.out("Synced shared AI rules and MCP config (Claude owned by stow, not this sync)");
    if here.codex {
        s.out(format!("  Codex:  {c}/AGENTS.md and {c}/config.toml"));
    } else {
        skipped(s, "Codex", &c);
    }
    if !here.gemini {
        skipped(s, "Gemini and agy", &g);
    } else if gemini {
        s.out(format!("  Gemini: {g}/GEMINI.md and {g}/settings.json"));
    } else {
        s.out("  Gemini: skipped (rulesync target 'geminicli' emitted nothing)");
    }
    if here.gemini {
        s.out(format!(
            "  agy:    {a}/rules/fleet.md, {a}/skills.json, {} and {} ({denies} deny rules)",
            p.agy_mcp.display(),
            p.agy_settings.display(),
            a = p.gemini_home.join("config").display()
        ));
    }
    if here.opencode {
        s.out(format!("  OpenCode: {o}/AGENTS.md and {o}/opencode.json"));
    } else if here.pulled {
        s.out("  OpenCode: AGENTS.md and opencode.json came with the private checkout's pull");
    } else {
        skipped(s, "OpenCode", &o);
    }
}

/// OpenCode's AGENTS.md is a tracked file in the private checkout too, so a stale rulesync source
/// leaves that checkout dirty, and agent-land then cannot fast-forward its main (ar-1397). Named
/// here; committing it is a deliberate landing (dotfiles-land), never one this sync makes.
fn opencode_dirty(p: &Paths, s: &mut Said) {
    use agent_core::forge::remote::git;
    // -C the home itself, not the resolved root, so the pathspec stays inside what git sees.
    let dir = p.opencode_home.to_string_lossy();
    let Some(repo) =
        git(&p.opencode_home, &["rev-parse", "--show-toplevel"]).filter(|r| !r.is_empty())
    else {
        return;
    };
    let dirty = git(
        &p.opencode_home,
        &["status", "--porcelain", "--", "AGENTS.md"],
    )
    .unwrap_or_default();
    if !dirty.trim().is_empty() {
        s.err(format!(
            "note: {dir}/AGENTS.md changed and left {repo} dirty."
        ));
        s.err("  Land it there (dotfiles-land) before anything tries to fast-forward its main -");
        s.err("  agent-land cannot otherwise.");
    }
}

/// A file's JSON object: `{}` when it is missing or blank.
fn read_obj(path: &Path) -> Result<Value, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Obj(vec![])),
        Err(e) => return Err(format!("{}: unreadable ({e})", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Value::Obj(vec![]));
    }
    match json::parse(&text) {
        Some(v @ Value::Obj(_)) => Ok(v),
        Some(_) => Err(format!(
            "{} is not a JSON object; left as it is",
            path.display()
        )),
        None => Err(format!("{} is not JSON; left as it is", path.display())),
    }
}

/// `v` as `json.dumps(indent=2)` and a newline, through any link at `path`.
fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    write_through(path, format!("{}\n", v.to_pretty()))
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// `v` as `write_json` writes it, but replacing the path itself, link or not, as the old sync's `mv`
/// did: agy's own files are never stow links.
fn replace_json(path: &Path, v: &Value) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    agent_core::files::replace(path, format!("{}\n", v.to_pretty()))
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

/// Python's truth, as the old sync read these fields: also false for 0, "", [] and {}.
fn py_truthy(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::Str(s) => !s.is_empty(),
        Value::Arr(a) => !a.is_empty(),
        Value::Obj(kv) => !kv.is_empty(),
        n => n.as_f64() != Some(0.0),
    }
}

/// skills.json declares the Claude corpus once; the human's own entries stay.
fn agy_skills(path: &Path, corpus: &str) -> Result<(), String> {
    let mut cur = read_obj(path).map_err(|e| format!("agy: {e}, fix it by hand"))?;
    let entries = match cur.get("entries") {
        None => vec![],
        Some(Value::Arr(a)) => a.clone(),
        Some(_) => {
            return Err(format!(
                "agy: {} has no entries list; left as it is, fix it by hand",
                path.display()
            ))
        }
    };
    let mut keep: Vec<Value> = entries
        .into_iter()
        .filter(|e| {
            !(matches!(e, Value::Obj(_)) && e.get("path").and_then(Value::as_str) == Some(corpus))
        })
        .collect();
    keep.push(Value::obj(vec![("path", Value::Str(corpus.into()))]));
    cur.put("entries", Value::Arr(keep));
    replace_json(path, &cur)
}

/// The rule agy reads for one Claude `Bash(...)` deny: `command(<words>)`, none for an entry that
/// is no whole-word prefix.
fn agy_rule(entry: &str) -> Option<String> {
    let e = entry.strip_prefix("Bash(")?.strip_suffix(')')?;
    let e = e
        .strip_suffix('*')
        .map_or(e, |t| t.strip_suffix(' ').unwrap_or(t));
    let pat = e.trim();
    if pat.is_empty() || pat.contains(NOT_PREFIX) {
        return None;
    }
    Some(format!(
        "command({})",
        pat.split_whitespace().collect::<Vec<_>>().join(" ")
    ))
}

/// agy hand sessions have no guard hook, so Claude's destructive Bash denies go into agy's own
/// `permissions.deny` (ar-4967), with the credential files no agent reads or writes. A rule the
/// human added stays. The number of deny rules written.
fn agy_deny(p: &Paths) -> Result<usize, String> {
    let claude = p.claude_home.join("settings.json");
    let settings = std::fs::read_to_string(&claude)
        .ok()
        .and_then(|t| json::parse(&t))
        .unwrap_or_default();
    let mut rules: Vec<String> = settings
        .dig(&["permissions", "deny"])
        .items()
        .iter()
        .filter_map(Value::as_str)
        .filter_map(agy_rule)
        .collect();
    let creds = [
        p.home.join(".ssh"),
        p.home.join(".config/gh"),
        p.claude_home.join(".credentials.json"),
        p.home.join(".claude/.credentials.json"),
        p.home.join(".codex/auth.json"),
    ];
    for c in &creds {
        for kind in ["read_file", "write_file"] {
            rules.push(format!("{kind}({})", c.display()));
        }
    }
    let path = &p.agy_settings;
    let mut cur = read_obj(path).map_err(|e| format!("agy: {e}, fix it by hand"))?;
    let mut perms = match cur.get("permissions") {
        Some(v @ Value::Obj(_)) => v.clone(),
        Some(v) if py_truthy(v) => {
            return Err(format!(
                "agy: {} has no permissions object; left as it is, fix it by hand",
                path.display()
            ))
        }
        _ => Value::Obj(vec![]),
    };
    rules.extend(
        perms
            .at("deny")
            .items()
            .iter()
            .filter_map(Value::as_str)
            .map(String::from),
    );
    rules.sort();
    rules.dedup();
    let n = rules.len();
    perms.put(
        "deny",
        Value::Arr(rules.into_iter().map(Value::Str).collect()),
    );
    cur.put("permissions", perms);
    replace_json(path, &cur)?;
    Ok(n)
}

/// The key a TOML line sets at its start (`key =`), if any.
fn key_of(line: &str) -> Option<&str> {
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(line.len());
    let rest = line[end..].trim_start_matches([' ', '\t']);
    (end > 0 && rest.starts_with('=')).then(|| &line[..end])
}

/// Whether a line opens one MCP server's own table, `[mcp_servers.<name>]`, not a subtable of it.
fn server_table(line: &str) -> bool {
    line.strip_prefix("[mcp_servers.")
        .and_then(|r| r.strip_suffix(']'))
        .is_some_and(|name| !name.is_empty() && !name.contains('.'))
}

/// The managed block: rulesync's config.toml minus each server's `type` and `description`, which
/// Codex does not know (it lists them as unrecognized at the start of every run), then analytics
/// off (unset, Codex sends its usage metrics to OpenAI's Statsig).
fn managed(rulesync_toml: &str) -> Vec<String> {
    let mut out = vec![START.to_string()];
    let mut in_server = false;
    for line in rulesync_toml.lines() {
        if line.starts_with('[') {
            in_server = server_table(line);
        }
        if in_server && matches!(key_of(line), Some("type" | "description")) {
            continue;
        }
        out.push(line.to_string());
    }
    out.extend(["", "[analytics]", "enabled = false", END].map(String::from));
    out
}

/// The human's lines of `current`: no managed block, no MCP server or analytics table, and no
/// top-level copy of an owned key (with the rest of an array value it spreads over lines).
fn human_part<'a>(current: &'a str, owned_keys: &[&str]) -> Vec<&'a str> {
    let mut kept: Vec<&str> = Vec::new();
    let (mut skip_managed, mut in_array, mut in_table, mut skip_table) =
        (false, false, false, false);
    for line in current.lines() {
        if line == START || line == HEAD_START {
            skip_managed = true;
            continue;
        }
        if line == END || line == HEAD_END {
            skip_managed = false;
            continue;
        }
        if in_array {
            in_array = !line.contains(']');
            continue;
        }
        if line.starts_with('[') {
            in_table = true;
            skip_table = line.starts_with("[mcp_servers.")
                || line.starts_with("[mcp_servers]")
                || line.starts_with("[analytics]");
        }
        if !in_table && !skip_managed && key_of(line).is_some_and(|k| owned_keys.contains(&k)) {
            let v = line.split_once('=').map_or("", |(_, v)| v.trim_start());
            in_array = v.starts_with('[') && !v.contains(']');
            continue;
        }
        if !skip_managed && !skip_table {
            kept.push(line);
        }
    }
    kept
}

/// The new config.toml: the owned keys at the head, the human's part as it was minus any copy of
/// an owned key (an array value spread over lines goes whole), the old managed tables and two keys
/// Codex no longer knows, then the managed block.
pub(super) fn merge_config(current: &str, owned: &str, rulesync_toml: &str) -> String {
    let owned_lines: Vec<&str> = owned.lines().filter(|l| key_of(l).is_some()).collect();
    let owned_keys: Vec<&str> = owned_lines.iter().filter_map(|l| key_of(l)).collect();
    let mut kept = human_part(current, &owned_keys);
    // rmcp_client (now built in) and codex_hooks (now the stable `hooks` feature), which earlier
    // syncs wrote; the rest of [features] is the human's.
    let mut in_features = false;
    kept.retain(|l| {
        if l.starts_with('[') {
            in_features = *l == "[features]";
        }
        !(in_features && matches!(key_of(l), Some("rmcp_client" | "codex_hooks")))
    });
    while kept.last().is_some_and(|l| l.trim().is_empty()) {
        kept.pop();
    }
    let mut body: Vec<String> = kept.iter().map(|l| l.to_string()).collect();
    if !body.is_empty() {
        body.push(String::new());
    }
    body.extend(managed(rulesync_toml));
    let first = body
        .iter()
        .position(|l| !l.is_empty())
        .unwrap_or(body.len());
    let mut out = vec![HEAD_START];
    out.extend(owned_lines);
    out.extend([HEAD_END, ""]);
    out.extend(body[first..].iter().map(String::as_str));
    out.join("\n") + "\n"
}

fn codex_config(p: &Paths, stage: &Path, s: &mut Said) {
    let path = p.codex_home.join("config.toml");
    let staged = stage.join(".codex/config.toml");
    // Only a file that is not there is empty: any other failed read would write the human's part away.
    let read = |f: &Path| match std::fs::read_to_string(f) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!(
            "{}: unreadable ({e}); {} left as it is",
            f.display(),
            path.display()
        )),
        r => Ok(r.unwrap_or_default()),
    };
    let merged = read(&path).and_then(|current| {
        Ok(merge_config(
            &current,
            &read(&p.codex_owned_toml)?,
            &read(&staged)?,
        ))
    });
    let merged = match merged {
        Ok(m) => m,
        Err(e) => return s.fail(e),
    };
    let _ = std::fs::create_dir_all(&p.codex_home);
    // Private: an MCP server's env can hold a token.
    if let Err(e) = agent_core::files::replace_private(&path, merged.as_bytes()) {
        s.fail(format!("could not write {}: {e}", path.display()));
    }
}

/// Gemini's mcpServers replaced whole from the stage, so a removed server goes.
fn gemini_settings(path: &Path, stage: &Path) -> Result<(), String> {
    let mut cur = read_obj(path)?;
    let staged = read_obj(stage)?;
    cur.put(
        "mcpServers",
        staged
            .get("mcpServers")
            .cloned()
            .unwrap_or(Value::Obj(vec![])),
    );
    write_json(path, &cur)
}

/// A server in agy's own shape, as `agy mcp add` writes it: an http one serverUrl and headers, a
/// stdio one command, args and env, each with `disabled`. None for one agy cannot run.
fn agy_server(server: &Value) -> Option<Value> {
    let mut out = Value::obj(vec![(
        "disabled",
        Value::Bool(py_truthy(server.at("disabled"))),
    )]);
    let url = [server.at("url"), server.at("httpUrl")]
        .into_iter()
        .find(|v| py_truthy(v));
    if let Some(url) = url {
        out.put("serverUrl", url.clone());
        if py_truthy(server.at("headers")) {
            out.put("headers", server.at("headers").clone());
        }
        return Some(out);
    }
    if !py_truthy(server.at("command")) {
        return None;
    }
    out.put("command", server.at("command").clone());
    for key in ["args", "env"] {
        if py_truthy(server.at(key)) {
            out.put(key, server.at(key).clone());
        }
    }
    Some(out)
}

/// agy has no rulesync target, so its servers come from the rulesync source itself. A server the
/// human added (`agy mcp add`) stays: the names this sync wrote last sit in `<file>.managed`, so
/// only a server dropped from the shared set goes. No source file leaves agy's as it is.
fn agy_mcp(path: &Path, stage: &Path, s: &mut Said) -> Result<(), String> {
    if !stage.exists() {
        return Ok(());
    }
    let managed = path.with_extension("managed");
    let shared = read_obj(stage)?.at("mcpServers").clone();
    let names: Vec<&str> = shared.entries().iter().map(|(n, _)| n.as_str()).collect();
    let was = std::fs::read_to_string(&managed).unwrap_or_default();
    let was: Vec<&str> = was.split_whitespace().collect();
    let mut cur = read_obj(path)?;
    let mut servers: Vec<(String, Value)> = cur
        .at("mcpServers")
        .entries()
        .iter()
        .filter(|(n, _)| !was.contains(&n.as_str()) && !names.contains(&n.as_str()))
        .cloned()
        .collect();
    for (name, server) in shared.entries() {
        match agy_server(server) {
            Some(v) => json::put_key(&mut servers, name, v),
            None => s.err(format!(
                "note: MCP server {name} has no url or command; left out of {}",
                path.display()
            )),
        }
    }
    cur.put("mcpServers", Value::Obj(servers));
    write_json(path, &cur)?;
    let mut sorted = names.clone();
    sorted.sort_unstable();
    let list: String = sorted.iter().map(|n| format!("{n}\n")).collect();
    write_through(&managed, list).map_err(|e| format!("could not write {}: {e}", managed.display()))
}

/// rulesync's opencode V1 map (`{name: {..., enabled, timeout: ms}}`) as opencode 2.x reads it:
/// `servers`, each with `disabled` and a per-phase timeout. A stage already in that shape passes.
fn opencode_v2(v1: &Value) -> Value {
    if v1.get("servers").is_some() {
        return v1.clone();
    }
    let servers = v1
        .entries()
        .iter()
        .map(|(name, server)| {
            let mut server = server.clone();
            if let Some(on) = server.get("enabled").cloned() {
                server.remove("enabled");
                server.put("disabled", Value::Bool(!py_truthy(&on)));
            }
            if server.at("timeout").as_f64().is_some() {
                let t = server.at("timeout").clone();
                server.put("timeout", Value::obj(vec![("execution", t)]));
            }
            (name.clone(), server)
        })
        .collect();
    Value::obj(vec![("servers", Value::Obj(servers))])
}

/// opencode.json's `mcp` replaced whole from the stage, so a removed server goes; its other keys
/// stay.
fn opencode_mcp(path: &Path, stage: &Path) -> Result<(), String> {
    let mut cur = read_obj(path)?;
    let staged = read_obj(stage)?;
    cur.put(
        "mcp",
        opencode_v2(&staged.get("mcp").cloned().unwrap_or(Value::Obj(vec![]))),
    );
    write_json(path, &cur)
}
