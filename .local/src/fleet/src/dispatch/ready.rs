//! The verbs a fleet worker answers for the dispatching machine about its sandboxed harnesses,
//! which the dispatcher also runs on itself: `harness-ready`, `harness-prep` and `lane-sandbox`.
//! They load no dispatch conf: a worker carries no private overlay. What the dispatcher tunes
//! reaches them as environment (launch.sh).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::{key_text, ladder, launch, sys};
use crate::call::{emit, say};
use crate::json::Value;
use crate::runtypes::RunTypes;
use crate::sandbox;

const TOOL: &str = "fleet-dispatch";

/// `$HOME` for a leading `~` of a harness map path.
fn tilde(path: &str) -> String {
    match path.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", std::env::var("HOME").unwrap_or_default()),
        None => path.to_string(),
    }
}

fn readable(path: &str) -> bool {
    !path.is_empty() && std::fs::File::open(path).is_ok()
}

/// What a harness's checks read, once for every harness asked about.
struct Ctx {
    harnesses: String,
    map: Value,
    run_types: String,
    types: Option<RunTypes>,
}

impl Ctx {
    fn load() -> Ctx {
        let harnesses = sys::harnesses();
        let run_types = sys::run_types();
        Ctx {
            map: ladder::harness_map(&harnesses),
            types: RunTypes::load(&run_types).ok(),
            harnesses,
            run_types,
        }
    }

    fn entry(&self, h: &str) -> &Value {
        self.map.at("harnesses").at(h)
    }

    /// The `ready_probe` of the run type that lists `h`, or else its launcher: a map entry like
    /// lazer-reserve behaves as the launcher's profile.
    fn probe(&self, h: &str, launcher: &str) -> Option<&Value> {
        let types = self.types.as_ref()?;
        let probe = types
            .harness_type(h)
            .or_else(|| types.harness_type(launcher))?
            .at("ready_probe");
        probe.truthy().then_some(probe)
    }
}

fn words(v: &Value) -> Vec<String> {
    v.items().iter().map(Value::text).collect()
}

/// `timeout <seconds> <argv>`.
fn bounded(seconds: &str, argv: &[String]) -> Command {
    let mut c = Command::new("timeout");
    c.arg(seconds).args(argv).stdin(Stdio::null());
    c
}

/// Why that profile probe fails here: each tool on PATH, then the probe command, bounded by its
/// timeout (it runs inside every pass's ssh probe, and a login check that hangs would stall it),
/// then the probe's `models` check. The messages are the profile's own; `{rc}` in `failed` is the
/// command's exit code.
fn probe_why(ctx: &Ctx, probe: &Value, h: &str) -> Option<String> {
    let text = |k: &str| probe.at(k).text();
    if !words(probe.at("tools")).iter().all(|t| sandbox::on_path(t)) {
        return Some(text("tools_missing"));
    }
    let mut c = bounded(&text("timeout"), &words(probe.at("cmd")));
    c.stdout(Stdio::null()).stderr(Stdio::null());
    let rc = crate::status(&mut c).map_or(127, |s| s.code().unwrap_or(1));
    match rc {
        124 => Some(text("no_answer")),
        0 => match probe.at("models") {
            m @ Value::Obj(_) => models_why(ctx, m, &text("timeout"), h),
            _ => None,
        },
        _ => Some(text("failed").replace("{rc}", &rc.to_string())),
    }
}

/// A model name or list line in one form: lowercased, each run of other characters a dash.
fn norm(s: &str) -> String {
    s.to_ascii_lowercase()
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// The ids of `ids` that no line of `listed` holds between dashes or ends.
fn unlisted<'a>(ids: &'a [String], listed: &str) -> Vec<&'a str> {
    let lines: Vec<String> = listed
        .split('\n')
        .map(norm)
        .filter(|l| !l.is_empty())
        .map(|l| format!("-{l}-"))
        .collect();
    ids.iter()
        .filter(|id| {
            let n = format!("-{}-", norm(id));
            !lines.iter().any(|l| l.contains(&n))
        })
        .map(String::as_str)
        .collect()
}

/// At most `n` bytes of `s`, cut on a character.
fn head(s: &str, n: usize) -> &str {
    let mut end = s.len().min(n);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The probe's `models.unknown` message when its `models.cmd` (bounded by the probe's timeout)
/// lists no line for a model id the harness maps (harnesses.json `models`). A list that matches
/// none of them says so with what the command printed, since that is more often a sign-in prompt or
/// a failed fetch than every model retired. Both sides are compared as [`norm`] reads them, since
/// agy lists "Gemini 4 Carbon (Medium)" for the id gemini-4-carbon-medium. A retired model then
/// reads as one refused start with its name, not a run per pass that agy refuses (ar-7425).
fn models_why(ctx: &Ctx, models: &Value, seconds: &str, h: &str) -> Option<String> {
    let argv = words(models.at("cmd"));
    let shown = argv.join(" ");
    let mut c = bounded(seconds, &argv);
    let (rc, out) = match crate::output(&mut c) {
        Ok(o) => (o.status.code().unwrap_or(1), [o.stdout, o.stderr].concat()),
        Err(_) => (127, Vec::new()),
    };
    let out = String::from_utf8_lossy(&out);
    let out = out.trim_end_matches('\n');
    match rc {
        124 => return Some(format!("{shown} did not answer in {seconds}s")),
        0 => {}
        _ => return Some(format!("{shown} failed here (rc {rc}): {}", head(out, 200))),
    }
    let mapped = ctx.entry(h).at("models");
    let mut ids: Vec<String> = match mapped {
        Value::Obj(kv) => kv.iter().map(|(_, v)| v.text()).collect(),
        Value::Arr(a) => a.iter().map(Value::text).collect(),
        v if !v.truthy() => Vec::new(),
        _ => {
            return Some(format!(
                "{}: the model table for {h} cannot be read: its models is no object",
                ctx.harnesses
            ))
        }
    };
    ids.sort();
    ids.dedup();
    let missing = unlisted(&ids, out);
    let joined = missing.join(", ");
    if missing.is_empty() {
        None
    } else if missing.len() == ids.len() {
        Some(format!(
            "{shown} lists none of the models {h} maps ({joined}): its list is empty or unreadable, or all of them are retired; it printed: {}",
            head(out, 200).replace('\n', " ")
        ))
    } else {
        Some(
            models
                .at("unknown")
                .text()
                .replace("{models}", &joined)
                .replace("{harness}", h),
        )
    }
}

/// Why this machine cannot run harness `h` as a fleet worker does. A worker runs a harness whose
/// run type has a ready_probe (codex on its own ChatGPT login; agy on its own Google login, inside
/// a lane sandbox), and a sandboxed opencode harness (headless, its own config_dir): those need the
/// map entry, the launcher, the lane sandbox's profile and an srt that starts under it; opencode
/// also its config and key file. The probe's tools, command and messages are the run type's
/// (run-types.json); a probe with `sandboxed: false` stands alone. The map, the configs and the
/// profiles come with the private overlay; the key files and srt with home-config's fleet-worker
/// role; the codex and agy logins are the human's (`codex login`, `agy` there).
fn why(ctx: &Ctx, h: &str) -> Option<String> {
    let path = &ctx.harnesses;
    if !readable(path) {
        return Some(format!("no harness map at {path}"));
    }
    if !ctx
        .map
        .at("harnesses")
        .entries()
        .iter()
        .any(|(k, _)| k == h)
    {
        return Some(format!("{path} has no {h}"));
    }
    let launcher = ladder::launcher_of(&ctx.map, h);
    let probe = ctx.probe(h, &launcher);
    if let Some(p) = probe.filter(|p| matches!(p.at("sandboxed"), Value::Bool(false))) {
        return probe_why(ctx, p, h);
    }
    if probe.is_none() && ctx.types.is_none() {
        return Some(format!(
            "{} fails its check, so no run type's ready probe can be read",
            ctx.run_types
        ));
    }
    let entry = ctx.entry(h);
    if probe.is_none() && (launcher != "opencode" || key_text(entry, "config_dir").is_empty()) {
        return Some(
            "it is neither codex, agy nor an opencode harness with a config_dir, and a worker runs only those"
                .into(),
        );
    }
    let sbx = key_text(entry, "sandbox");
    if sbx.is_empty() {
        return Some("it names no lane sandbox, and a worker runs only a sandboxed harness".into());
    }
    if !sandbox::on_path(&launcher) {
        return Some(format!("{launcher} is not on PATH"));
    }
    let file = sandbox::file(&sbx);
    let Some(profile) = sandbox::read(&file) else {
        return Some(format!(
            "its lane sandbox {file} is missing or not a valid profile"
        ));
    };
    if let Some(w) = sandbox::srt_start_refusal(&profile) {
        return Some(format!("lane sandbox '{sbx}' cannot hold {h}: {w}"));
    }
    if let Some(p) = probe {
        return probe_why(ctx, p, h);
    }
    let cfg = tilde(&key_text(entry, "config"));
    if !readable(&cfg) {
        let shown = if cfg.is_empty() {
            "(none in the map)"
        } else {
            &cfg
        };
        return Some(format!("its config {shown} is not readable"));
    }
    let key = key_file(ctx, h);
    (!readable(&key)).then(|| format!("its key file {key} is not readable"))
}

fn key_file(ctx: &Ctx, h: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    launch::key_file(&ctx.map, h, &home).unwrap_or_default()
}

/// `harness-ready <harness>...`: one line each, the name when this machine runs it, else
/// "<name>: <why>". A probe runs it on each worker that lists fleet_harnesses; an older
/// fleet-dispatch there prints nothing on stdout, so none of them reads ready. The harnesses are
/// checked at once and said in the order given: in turn, six took 10.9 s of a kick's first probe
/// (agy's ready probe about 4 s, ar-8066).
pub(super) fn harness_ready(args: &[String]) -> i32 {
    let ctx = Ctx::load();
    let lines: Vec<String> = std::thread::scope(|s| {
        let checks: Vec<_> = args
            .iter()
            .map(|h| {
                let ctx = &ctx;
                s.spawn(move || match why(ctx, h) {
                    Some(w) => format!("{h}: {w}"),
                    None => h.clone(),
                })
            })
            .collect();
        checks
            .into_iter()
            .zip(args)
            .map(|(c, h)| {
                c.join()
                    .unwrap_or_else(|_| format!("{h}: its check failed"))
            })
            .collect()
    });
    for l in lines {
        emit(l);
    }
    0
}

/// Write the srt settings `build` makes under the lane sandbox `sbx`, loaded from the item's repo,
/// to `out`; a refusal is said.
fn prep_srt(
    sbx: &str,
    cwd: &Path,
    h: &str,
    out: &str,
    build: impl FnOnce(&Value) -> Option<Value>,
) -> Result<(), i32> {
    let written = match cwd.is_dir().then(|| sandbox::load(sbx, cwd)) {
        Some(Ok((_, profile))) => build(&profile)
            .is_some_and(|s| std::fs::write(out, format!("{}\n", s.to_json())).is_ok()),
        Some(Err(why)) => {
            say(TOOL, &why);
            false
        }
        None => false,
    };
    if written {
        return Ok(());
    }
    say(
        TOOL,
        &format!("start: lane sandbox '{sbx}' cannot be applied to {h}; nothing started"),
    );
    Err(1)
}

fn make_dirs(dirs: &[PathBuf], failed: String) -> Result<(), i32> {
    if dirs.iter().all(|d| std::fs::create_dir_all(d).is_ok()) {
        return Ok(());
    }
    say(TOOL, &failed);
    Err(1)
}

fn real(path: &str) -> Option<String> {
    std::fs::canonicalize(path)
        .ok()
        .map(|p| p.display().to_string())
}

/// The line `harness-prep` prints: see [`harness_prep`].
fn prep(h: &str, sid: &str, cwd: &Path) -> Result<String, i32> {
    if sid.is_empty() || !sid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        say(TOOL, &format!("start: {sid} is no session id"));
        return Err(2);
    }
    let ctx = Ctx::load();
    if let Some(w) = why(&ctx, h) {
        say(TOOL, &format!("start: {w}"));
        return Err(1);
    }
    let entry = ctx.entry(h);
    let sbx = key_text(entry, "sandbox");
    if ladder::launcher_of(&ctx.map, h) == "agy" {
        let runs = sys::agy_runs();
        let tmp = format!("{runs}/tmp");
        make_dirs(
            &[PathBuf::from(&tmp)],
            format!("start: no run dir {runs} for {h}"),
        )?;
        prep_srt(&sbx, cwd, h, &format!("{runs}/srt-{sid}.json"), |p| {
            sandbox::agy_settings(p, cwd, &tmp)
        })?;
        return Ok(runs);
    }
    let cdir = tilde(&key_text(entry, "config_dir"));
    let cfg = tilde(&key_text(entry, "config"));
    let key = key_file(&ctx, h);
    make_dirs(
        &[PathBuf::from(&cdir)],
        format!("start: no config_dir {cdir} for {h}"),
    )?;
    let Some(run) = ladder::harness_run_dir(&ctx.map, h) else {
        say(
            TOOL,
            &format!("start: no run dir for {h}: it has no config_dir"),
        );
        return Err(1);
    };
    let Some(cfg) = real(&cfg) else {
        say(TOOL, &format!("start: no config {cfg} for {h}"));
        return Err(1);
    };
    let subs = ["data", "cache", "state", "tmp"].map(|d| Path::new(&run).join(d));
    make_dirs(&subs, format!("start: no run dir {run} for {h}"))?;
    let ro = [cfg.clone(), real(&key).unwrap_or_default()];
    let rw = [cdir.clone()];
    prep_srt(&sbx, cwd, h, &format!("{run}/srt-{sid}.json"), |p| {
        Some(sandbox::srt_settings(p, cwd, &ro, &rw))
    })?;
    Ok(format!("{cfg}\t{run}\t{cdir}"))
}

/// `harness-prep <harness> <session id> <cwd>`: "<config>\t<run dir>\t<config_dir>" for a sandboxed
/// opencode run: makes its config_dir and run dir and writes the srt settings (run
/// dir/srt-<id>.json) from the lane sandbox, with the item's repo as the cwd; rc 1, said, when it
/// cannot. Run where the run will run: here, or on a fleet worker (start --host), so every path and
/// srt's own package are that machine's. An agy run gets only its run dir (the agy runs dir: the
/// srt settings, its tmp, and the log agent-agy keeps, masked from the run).
pub(super) fn harness_prep(args: &[String]) -> i32 {
    let [h, sid, cwd] = args else {
        say(
            TOOL,
            "usage: fleet-dispatch harness-prep HARNESS SESSION_ID CWD",
        );
        return 2;
    };
    match prep(h, sid, Path::new(cwd)) {
        Ok(line) => {
            emit(line);
            0
        }
        Err(rc) => rc,
    }
}

/// One word for a shell that reads the launch line, bash or zsh.
fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The env prefix and the flags of a claude start held to `profile_name` from `cwd`. The profile
/// and the lane's GitHub token go through the code agentctl-run runs a lane under, so a session and
/// a runner cannot drift. The token reaches the pane as a file read by its shell, never on the
/// launch line. claude runs under `agent-core sandbox hold`, which keeps a plain clone's
/// .git/commondir (denied in the settings) in place only while the session runs.
fn lane(profile_name: &str, token: &str, cwd: &Path) -> Result<(String, String), String> {
    if !cwd.is_dir() {
        return Err(format!("{} is no directory", cwd.display()));
    }
    let (_, profile) = sandbox::load(profile_name, cwd)?;
    let mut env = String::from("env -u GH_TOKEN -u GITHUB_TOKEN ");
    if !token.is_empty() {
        if let Some(why) = sandbox::token_refusal(token) {
            return Err(why);
        }
        env = format!(
            "GH_TOKEN=\"$(tr -d '[:space:]' < {})\" env -u GITHUB_TOKEN ",
            quoted(token)
        );
    }
    let core = crate::front::own_exe()
        .map_err(|e| format!("cannot resolve its own path: {e}"))?
        .with_file_name("agent-core");
    env.push_str(&format!(
        "{} sandbox hold ",
        quoted(&core.to_string_lossy())
    ));
    let settings = sandbox::claude_settings(&profile, cwd).to_json();
    Ok((env, format!(" --settings {}", quoted(&settings))))
}

/// `lane-sandbox <cwd>`: a claude session's lane sandbox env, then its --settings flags, under
/// DISPATCH_SANDBOX_PROFILE, both empty when it is empty (the lane runs as before). rc 1 when the
/// profile is missing, malformed or unreadable.
pub(super) fn lane_sandbox(args: &[String]) -> i32 {
    let [cwd] = args else {
        say(TOOL, "usage: fleet-dispatch lane-sandbox CWD");
        return 2;
    };
    let name = sys::var("DISPATCH_SANDBOX_PROFILE").unwrap_or_default();
    let token = sys::var("DISPATCH_SANDBOX_GH_TOKEN_FILE").unwrap_or_default();
    let built = match name.as_str() {
        "" => Ok((String::new(), String::new())),
        _ => lane(&name, &token, Path::new(cwd)),
    };
    match built {
        Ok((env, flags)) => {
            emit(env);
            emit(flags);
            0
        }
        Err(why) => {
            say(TOOL, &why);
            say(
                TOOL,
                &format!("start: lane sandbox '{name}' cannot be applied; nothing started"),
            );
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_listed_model_matches_its_id_between_dashes_or_ends() {
        let mapped = ids(&["gemini-4-carbon-medium", "claude-opus"]);
        let list = "Gemini 4 Carbon (Medium)\nClaude Opus 4.6 (Thinking)\n";
        assert!(unlisted(&mapped, list).is_empty());
        // NEGATIVE CONTROL: a part of a word is no match
        assert_eq!(unlisted(&ids(&["gemini-4-carb"]), list), ["gemini-4-carb"]);
    }

    #[test]
    fn a_path_is_one_word_for_the_pane_shell() {
        assert_eq!(quoted("/a b/it's"), r"'/a b/it'\''s'");
    }
}
