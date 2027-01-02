//! A lane's SANDBOX_PROFILE turned into the isolation its harness enforces. agentctl-run calls it
//! through `agent-core sandbox <verb>`, fleet-dispatch links it. The profile
//! (~/.config/agentctl/sandbox/<name>.json) is content: the paths to hide and to keep writable, the
//! hosts to allow. This is the mechanism and the switches no profile may turn off.
//! agent-run/docs/contract.md "Lane sandbox" has the table.

use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agent_core::paths::state_dir;

use crate::env_set;
use fleet_base::json::{self, Value};
use fleet_base::var;

/// The environment an srt-held run keeps from its pane; every other variable (the gateway master
/// key, tokens, the tmux and D-Bus sockets) is dropped. srt adds its own proxy variables. Each
/// reads as empty when the pane has none, which these treat as unset (TZ would not, so it is out).
pub const ENV_KEEP: &str = "HOME USER LOGNAME SHELL PATH LANG LC_ALL TERM COLORTERM";

/// The codex permission profile a sandboxed lane runs under, defined on the command line only.
const CODEX_PERMS: &str = "agentctl-lane";

/// The exit status of a refused run (EX_CONFIG).
pub use crate::dispatch_conf::EX_CONFIG;

/// The profile file of the sandbox `name`, whether or not it is there.
pub fn file(name: &str) -> String {
    let dir = env_set("AGENTCTL_SANDBOX_DIR")
        .unwrap_or_else(|| format!("{}/.config/agentctl/sandbox", var("HOME")));
    format!("{dir}/{name}.json")
}

/// A list that is not an array of strings would break the flags built from it, and a path that is
/// neither absolute nor ~/ means different things to the sandbox and to a permission rule.
fn shape_ok(p: &Value) -> bool {
    let strs = |v: &Value| match v {
        Value::Null => true,
        Value::Arr(a) => a.iter().all(|x| x.as_str().is_some()),
        _ => false,
    };
    let paths = |v: &Value| {
        strs(v)
            && v.items().iter().all(|x| {
                x.as_str()
                    .is_some_and(|s| s.starts_with('/') || s.starts_with("~/"))
            })
    };
    let object = |v: &Value| matches!(v, Value::Obj(_));
    let object_or_none = |v: &Value| matches!(v, Value::Null | Value::Obj(_));
    let sandbox = p.at("sandbox");
    let fs = sandbox.at("filesystem");
    object(p)
        && object(sandbox)
        && object_or_none(p.at("permissions"))
        && strs(p.at("permissions").at("deny"))
        && object_or_none(fs)
        && object_or_none(sandbox.at("network"))
        && ["denyRead", "allowRead", "allowWrite", "denyWrite"]
            .iter()
            .all(|k| paths(fs.at(k)))
        && strs(sandbox.at("network").at("allowedDomains"))
}

/// The JSON in the profile file `path`, None when it is not JSON.
fn parse(path: &str) -> std::io::Result<Option<Value>> {
    let text = std::fs::read(path)?;
    Ok(json::parse(String::from_utf8_lossy(&text).trim()))
}

/// The profile in `path`, None for a file that cannot be read or is not a valid profile.
pub fn read(path: &str) -> Option<Value> {
    parse(path).ok()?.filter(shape_ok)
}

/// The profile file for a lane that asked for the sandbox `name` and starts in `cwd`, or why the
/// run is refused. It fails closed: running a lane that asked for a sandbox without one is the
/// failure this prevents.
pub fn load(name: &str, cwd: &Path) -> Result<(String, Value), String> {
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if !name.bytes().next().is_some_and(plain) || !name.bytes().all(|b| plain(b) || b == b'-') {
        return Err(format!("SANDBOX_PROFILE '{name}' is not a profile name"));
    }
    let path = file(name);
    let Ok(found) = parse(&path) else {
        return Err(format!(
            "lane sandbox '{name}' wants {path}, which is not readable. Refusing to run unsandboxed."
        ));
    };
    let Some(map) = found.filter(shape_ok) else {
        return Err(format!(
            "lane sandbox {path} is not a valid profile: it needs a sandbox object, every list an array of strings, and every path absolute or ~/. Refusing to run unsandboxed."
        ));
    };
    // The cwd is writable in the sandbox, so a lane started from $HOME or above it (a user unit
    // with no WorkingDirectory starts in $HOME) would have no write bound at all. Physical paths,
    // so a symlinked $HOME cannot slip past.
    let here = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let home = PathBuf::from(var("HOME"));
    let home = home.canonicalize().unwrap_or(home);
    if home.starts_with(&here) {
        return Err(format!(
            "lane sandbox '{name}' would run from {}, which holds all of $HOME, and the cwd is writable. Start the lane from its own directory (its inbox or a worktree).",
            here.display()
        ));
    }
    Ok((path, map))
}

/// Why the lane's own GitHub token file cannot be used from `cwd`, where the lane reads it.
fn token_refusal(path: &str, cwd: &Path) -> Option<String> {
    // Its readers strip all whitespace, and gh reads an empty GH_TOKEN as none: its own login.
    let usable = std::fs::read(cwd.join(path)).is_ok_and(|b| !b.trim_ascii().is_empty());
    (!usable).then(|| format!("GH_TOKEN_FILE={path} is not a readable, non-empty file"))
}

/// A lane's [`load`] of the profile `name` (empty: none) and the check of its GitHub token file
/// (empty: none), the same for a runner and a dispatched session.
pub fn load_lane(name: &str, token: &str, cwd: &Path) -> Result<Option<(String, Value)>, String> {
    let profile = (!name.is_empty()).then(|| load(name, cwd)).transpose()?;
    let refusal = (!token.is_empty())
        .then(|| token_refusal(token, cwd))
        .flatten();
    refusal.map_or(Ok(profile), Err)
}

/// A refused named call, appended to AGENTCTL_SANDBOX_REFUSALS as {agent, role, harness, sandbox,
/// at, why}. It is not calls.jsonl, because every reader of that file counts a line as a call made.
pub fn record_refusal(agent: &str, role: &str, harness: &str, why: &str) {
    if agent.is_empty() {
        return;
    }
    let path = state_dir(
        "AGENTCTL_SANDBOX_REFUSALS",
        "agentctl/sandbox-refusals.jsonl",
    );
    let sandbox = env_set("SANDBOX_PROFILE").unwrap_or_default();
    let at = fleet_base::clock::local_is(fleet_base::clock::now_f64() as i64);
    let fields = [
        ("agent", agent),
        ("role", role),
        ("harness", harness),
        ("sandbox", &sandbox),
        ("at", &at),
        ("why", why),
    ];
    let line = Value::obj(
        fields
            .into_iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k, Value::Str(v.to_string())))
            .collect(),
    )
    .to_json();
    agent_core::files::report_write(&path, crate::calls::append_locked(&path, &line));
}

/// The git dirs of a checkout: a sandbox must write some of them and never others.
struct Git {
    common: String,
    /// A linked worktree's own git dir, None in a plain clone.
    linked: Option<String>,
    /// The checkout's root, empty in a bare dir.
    top: String,
}

impl Git {
    /// None outside a repo. One `rev-parse`: in a bare dir `--show-toplevel` fails after the two
    /// dirs are printed, so the exit status is not read.
    fn at(cwd: &Path) -> Option<Git> {
        let mut cmd = agent_core::forge::remote::git_cmd(
            "",
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-common-dir",
                "--git-dir",
                "--show-toplevel",
            ],
        );
        cmd.current_dir(cwd);
        let out = fleet_base::code_and_out(&mut cmd).1;
        let mut lines = out.lines();
        let common = lines.next().filter(|l| !l.is_empty())?.to_string();
        let own = lines.next().unwrap_or("").to_string();
        let id = |p: &str| std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()));
        let same = id(&own).is_some() && id(&own) == id(&common);
        Some(Git {
            linked: (!own.is_empty() && !same).then_some(own),
            top: lines.next().unwrap_or("").to_string(),
            common,
        })
    }

    /// The checkout's `.git`: a linked worktree's file, a plain clone's dir.
    fn dotgit(&self) -> Option<String> {
        (!self.top.is_empty()).then(|| format!("{}/.git", self.top))
    }

    /// The git paths a lane may write. From a linked worktree, its own git dir (index, HEAD, its
    /// reflog) and the common dir's objects, refs, logs and lfs, which commit, fetch, push and
    /// git-lfs write; the rest of the common dir stays read-only, worktrees/ with it, so a
    /// worktree another lane adds after this one starts is never writable (a deny list could not
    /// name it: srt takes concrete paths only). From a plain clone, the git dir is the common dir,
    /// whole. srt skips a write path that does not exist yet.
    fn writes(&self) -> Vec<String> {
        let Some(own) = &self.linked else {
            return vec![self.common.clone()];
        };
        let c = &self.common;
        let mut v = vec![own.clone()];
        v.extend(["objects", "refs", "logs", "lfs"].map(|d| format!("{c}/{d}")));
        v
    }

    /// What would run code or point git elsewhere on a later git run, sandboxed or not. The common
    /// dir's hooks, config, config.worktree (read once extensions.worktreeConfig is on) and info
    /// (info/attributes picks filter, diff and merge drivers): outside `writes` from a worktree,
    /// but denied anyway, in case the profile's allowWrite reaches them. From a linked worktree,
    /// its own git dir's config.worktree, hooks and commondir, and the checkout's .git file. From a
    /// plain clone, worktrees/ whole and commondir. srt denies a missing path with an empty
    /// placeholder: one at worktrees/ would break a `git worktree add` run outside while the lane
    /// runs, so worktrees/ is made empty first (and left off when the mkdir cannot make it). One at
    /// commondir would break every git run there (git dies on an empty commondir), yet a commondir
    /// file that stays makes git ignore core.bare and core.worktree (ar-8496), so this does not
    /// make it: [`hold`] puts it in place for exactly as long as a claude lane runs there; codex
    /// denies a missing path with no placeholder. Any other missing path is denied too, so the
    /// lane cannot create it.
    fn denies(&self) -> Vec<String> {
        let c = &self.common;
        let mut v: Vec<String> = ["hooks", "config", "config.worktree", "info"]
            .map(|d| format!("{c}/{d}"))
            .into();
        if let Some(own) = &self.linked {
            v.extend(["config.worktree", "hooks", "commondir"].map(|d| format!("{own}/{d}")));
            v.extend(self.dotgit().filter(|p| Path::new(p).is_file()));
        } else {
            let worktrees = format!("{c}/worktrees");
            if std::fs::create_dir_all(&worktrees).is_ok() {
                v.push(worktrees);
            }
            v.push(format!("{c}/commondir"));
        }
        v
    }
}

fn str_list(v: &Value) -> Vec<String> {
    v.items()
        .iter()
        .filter_map(|x| x.as_str())
        .map(str::to_string)
        .collect()
}

fn arr(v: Vec<String>) -> Value {
    Value::Arr(v.into_iter().map(Value::Str).collect())
}

/// The object at `key`, made empty where the profile has none.
fn child<'a>(v: &'a mut Value, key: &str) -> &'a mut Value {
    if !matches!(v.at(key), Value::Obj(_)) {
        v.put(key, Value::Obj(vec![]));
    }
    match v {
        Value::Obj(kv) => {
            let slot = kv.iter_mut().rev().find(|(k, _)| k == key);
            &mut slot.expect("put above").1
        }
        _ => unreachable!("a valid profile and every object under it are objects"),
    }
}

/// `~/` for `home`/, as jq's `sub("^~/"; $home + "/")`.
fn expand(path: &str, home: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("{home}/{rest}"),
        None => path.to_string(),
    }
}

/// The git paths of `cwd` a lane may write and those it may not, both empty outside a repo.
fn git_paths(cwd: &Path) -> (Vec<String>, Vec<String>) {
    Git::at(cwd).map_or_else(Default::default, |g| (g.writes(), g.denies()))
}

/// `$HOME` without its trailing `/`.
fn home_dir() -> String {
    let home = var("HOME");
    home.strip_suffix('/').unwrap_or(&home).to_string()
}

/// Why claude cannot hold a sandboxed lane here. An older claude ignores
/// permissions.blockWritesOutsideWorkingDirectories, which would leave Edit and Write unbounded
/// under the bypass a lane runs with. bwrap jails the shell, socat bridges it to the proxy that
/// enforces allowedDomains, and [`hold`] is ours: a missing one is a recorded refusal, not a failed
/// call whose reason only claude's stderr carries.
pub fn claude_refusal() -> Option<String> {
    let min = "2.1.314";
    if !version_at_least(min, "claude") {
        return Some(format!(
            "claude is older than {min} (or has no readable version), which ignores the key that bounds Edit and Write"
        ));
    }
    let needs = env_set("SANDBOX_CLAUDE_NEEDS").unwrap_or_else(|| "bwrap socat".into());
    let missing = needs.split_whitespace().find(|b| !on_path(b));
    missing.map(|b| format!("{b} is not installed, and claude's sandbox needs it"))
}

/// The settings files a sandboxed claude lane loads beside its --settings: not the user's. claude
/// adds each Edit() allow rule it loads to what the sandboxed shell may write, and the user's file
/// allows Edit everywhere.
pub const CLAUDE_SOURCES: &str = "project,local";

/// What a lane keeps of the user settings [`CLAUDE_SOURCES`] leaves out: the hooks, the env, the
/// consent a bypass start needs, and, apart, the deny rules. Nothing that grants.
fn user_settings() -> (Value, Vec<String>) {
    let dir = env_set("CLAUDE_CONFIG_DIR").unwrap_or_else(|| format!("{}/.claude", home_dir()));
    let user = parse(&format!("{dir}/settings.json"))
        .ok()
        .flatten()
        .unwrap_or(Value::Null);
    let mut kept = Value::Obj(vec![]);
    for key in ["hooks", "env", "skipDangerousModePermissionPrompt"] {
        if !matches!(user.at(key), Value::Null) {
            kept.put(key, user.at(key).clone());
        }
    }
    (kept, str_list(user.at("permissions").at("deny")))
}

/// Whether `dir` (a denyRead path) is `path` or holds it, as written or by what the two resolve to.
fn covers(dir: &str, path: &str) -> bool {
    let (dir, path) = (Path::new(dir), Path::new(path));
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    path.starts_with(dir) || real(path).starts_with(real(dir))
}

/// The --settings JSON for claude: the profile, with the switches that make it a hard gate forced
/// on, and the git paths of `cwd` writable except those that would run code. The sandbox confines
/// Bash only, so the in-process tools get the same bounds as permission settings: writes outside
/// allowWrite are refused (blockWritesOutsideWorkingDirectories plus additionalDirectories), each
/// denyWrite path is an Edit() deny, each denyRead path a Read() and Edit() deny. Rule paths: ~/
/// passes through; an absolute path takes the // prefix rules need.
///
/// A denyRead path that holds a path the lane keeps (its cwd, allowWrite, allowRead) cannot be a
/// rule, since no rule carves an exception out of a deny. The lane then reads by allow-list: the
/// shell gets those paths back through allowRead, and blockReadsOutsideWorkingDirectories holds
/// every tool to the working directories. It also refuses a command that names a path outside them,
/// so a directory in the profile's allowRead is made one, and denied for writing, since a working
/// directory is writable; a file there is for what a command runs or opens itself. Err from a linked
/// worktree: under that key claude makes the shared git dir writable whole, which [`Git::writes`]
/// never allows.
///
/// A hidden /tmp would take the proxy's sockets and claude's own files with it, so the lane's temp
/// dir is then `.tmp` in the cwd, made here.
pub fn claude_settings(profile: &Value, cwd: &Path) -> Result<Value, String> {
    let git = Git::at(cwd);
    let (writes, denies) = git
        .as_ref()
        .map_or_else(Default::default, |g| (g.writes(), g.denies()));
    let home = home_dir();
    let (mut s, user_deny) = user_settings();
    for (key, v) in profile.entries() {
        s.put(key, v.clone());
    }
    let sandbox = child(&mut s, "sandbox");
    sandbox.put("enabled", Value::Bool(true));
    sandbox.put("failIfUnavailable", Value::Bool(true));
    sandbox.put("allowUnsandboxedCommands", Value::Bool(false));
    child(sandbox, "network").put("strictAllowlist", Value::Bool(true));
    let fs = child(sandbox, "filesystem");
    let allow_write = [str_list(fs.at("allowWrite")), writes].concat();
    let mut deny_write = [str_list(fs.at("denyWrite")), denies].concat();
    let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
    let allow_read = [
        vec![cwd.display().to_string()],
        allow_write.clone(),
        str_list(fs.at("allowRead")),
    ]
    .concat();
    let kept: Vec<String> = allow_read.iter().map(|p| expand(p, &home)).collect();
    let hidden = str_list(fs.at("denyRead"));
    let no_tmp = hidden.iter().any(|d| covers(&expand(d, &home), "/tmp"));
    let (masks, deny_read): (Vec<String>, Vec<String>) = hidden
        .into_iter()
        .partition(|d| kept.iter().any(|p| covers(&expand(d, &home), p)));
    let masked = !masks.is_empty();
    if masked && git.is_some_and(|g| g.linked.is_some()) {
        return Err(format!(
            "it hides {}, which holds paths the lane keeps, and from a linked worktree claude would then open the shared git dir for writing. Start the lane from a directory of its own",
            masks.join(" ")
        ));
    }
    let mut dirs: Vec<String> = allow_write.iter().map(|p| expand(p, &home)).collect();
    if masked {
        let read_dirs = str_list(fs.at("allowRead"))
            .iter()
            .map(|p| expand(p, &home).trim_end_matches('/').to_string())
            .filter(|p| Path::new(p).is_dir())
            .collect::<Vec<_>>();
        dirs.extend(read_dirs.clone());
        deny_write.extend(read_dirs);
        fs.put("allowRead", arr(allow_read));
    }
    fs.put("allowWrite", arr(allow_write.clone()));
    fs.put("denyWrite", arr(deny_write.clone()));

    let rule = |p: &str| {
        let p = p.trim_end_matches('/');
        match p.starts_with('~') {
            true => p.to_string(),
            false => format!("/{p}"),
        }
    };
    let permissions = child(&mut s, "permissions");
    permissions.put("blockWritesOutsideWorkingDirectories", Value::Bool(true));
    if masked {
        permissions.put("blockReadsOutsideWorkingDirectories", Value::Bool(true));
    }
    permissions.put("additionalDirectories", arr(dirs));
    let mut deny = [user_deny, str_list(permissions.at("deny"))].concat();
    for p in deny_read.iter().map(|p| rule(p)) {
        for tool in ["Read", "Edit"] {
            deny.extend([format!("{tool}({p})"), format!("{tool}({p}/**)")]);
        }
    }
    for p in deny_write.iter().map(|p| rule(p)) {
        deny.extend([format!("Edit({p})"), format!("Edit({p}/**)")]);
    }
    permissions.put("deny", arr(deny));
    if no_tmp {
        let tmp = cwd.join(".tmp");
        std::fs::create_dir_all(&tmp)
            .map_err(|e| format!("it hides /tmp, and {} cannot be made: {e}", tmp.display()))?;
        let env = child(&mut s, "env");
        for key in ["TMPDIR", "CLAUDE_CODE_TMPDIR"] {
            env.put(key, Value::Str(tmp.display().to_string()));
        }
    }
    Ok(s)
}

/// Why codex cannot hold `profile`: codex confines writes only, so a profile that also hides paths
/// or lists hosts is refused rather than run with less isolation than it names.
pub fn codex_refusal(profile: &Value) -> Option<String> {
    let sandbox = profile.at("sandbox");
    if !sandbox.at("filesystem").at("denyRead").items().is_empty() {
        return Some("it hides paths (denyRead), and codex has no read denial".into());
    }
    let hosts = sandbox.at("network").at("allowedDomains");
    (!hosts.items().is_empty())
        .then(|| "it lists hosts (allowedDomains), and codex network is all or nothing".into())
}

/// Why this codex cannot be given [`codex_flags`]: codex with no sandbox flag would run a writing
/// role on whatever its config.toml sets.
pub fn codex_version_refusal(codex: &str) -> Option<String> {
    let min = "0.168.0";
    (!version_at_least(min, codex)).then(|| {
        format!("codex is older than {min} (or has no readable version), which has no permission profiles")
    })
}

/// One -c override per line: a codex permission profile (default_permissions and its
/// [permissions] table, in place of --sandbox, which codex refuses beside them) that extends
/// :workspace (cwd and the tmp dirs writable, the rest readable) with the profile's allowWrite and
/// the git paths writable, and the git denies and the profile's denyWrite read-only, network off.
/// A narrower entry wins; on the same path codex lets write beat read, so paths lose a trailing /
/// and a repeated key keeps the last, putting the deny last. Keys and values are JSON strings,
/// whose escapes TOML basic strings share.
pub fn codex_flags(profile: &Value, cwd: &Path) -> [String; 2] {
    let (writes, denies) = git_paths(cwd);
    let home = home_dir();
    let abs = |p: &String| {
        let p = expand(p, &home);
        match p.trim_end_matches('/') {
            "" => "/".to_string(),
            cut => cut.to_string(),
        }
    };
    let fs = profile.at("sandbox").at("filesystem");
    let allow = [str_list(fs.at("allowWrite")), writes].concat();
    let deny = [denies, str_list(fs.at("denyWrite"))].concat();
    let mut table = Value::Obj(vec![]);
    for (paths, mode) in [(allow, "write"), (deny, "read")] {
        for p in paths.iter().map(abs) {
            table.put(&p, Value::Str(mode.into()));
        }
    }
    let entries: Vec<String> = table
        .entries()
        .iter()
        .map(|(k, v)| format!("{}={}", json::quote(k), v.to_json()))
        .collect();
    let name = json::quote(CODEX_PERMS);
    [
        format!("default_permissions={name}"),
        format!(
            "permissions={{{name}={{extends=\":workspace\", network={{enabled=false}}, filesystem={{{}}}}}}}",
            entries.join(", ")
        ),
    ]
}

// --- srt: a lane whose harness has no sandbox of its own (opencode) runs inside srt, the runtime
// claude's sandbox is built on (@anthropic-ai/sandbox-runtime: bwrap, its own network namespace,
// and a proxy that holds the run to allowedDomains), so one profile means the same on both.

/// Why srt cannot hold a run here: one of SANDBOX_SRT_NEEDS is missing (srt, and on Linux the
/// bwrap and socat it drives; macOS srt uses sandbox-exec).
pub fn srt_refusal() -> Option<String> {
    let needs = env_set("SANDBOX_SRT_NEEDS").unwrap_or_else(|| {
        match cfg!(target_os = "linux") {
            true => "srt bwrap socat",
            false => "srt",
        }
        .into()
    });
    let missing = needs.split_whitespace().find(|t| !on_path(t));
    missing.map(|t| format!("{t} is not on PATH"))
}

/// A private empty dir under the temp dir.
fn temp_dir() -> std::io::Result<PathBuf> {
    agent_core::files::private_temp_dir("srt-start")
}

/// [`srt_refusal`], or srt failing to start `true` under the profile, its first line named. A tool
/// on PATH is not a working one: on 2026-11-19 a partial upgrade dropped node's
/// libsimdjson.so.36, srt died at exec, and harness-ready read three harnesses ready while every
/// trainee run failed in seconds (ar-3897). It runs in an empty temp dir, which the settings' "."
/// makes writable.
pub fn srt_start_refusal(profile: &Value) -> Option<String> {
    if let Some(why) = srt_refusal() {
        return Some(why);
    }
    let Ok(dir) = temp_dir() else {
        return Some("no temp dir to start srt in".into());
    };
    let settings = srt_settings(profile, &dir, &[], &[]).to_json();
    let ran = std::fs::write(dir.join("settings.json"), settings).and_then(|()| {
        let mut cmd = Command::new("timeout");
        cmd.args(["20", "srt", "--settings", "settings.json", "--", "true"])
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        fleet_base::output(&mut cmd)
    });
    let _ = std::fs::remove_dir_all(&dir);
    let (rc, err) = match ran {
        Ok(o) if o.status.success() => return None,
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (127, e.to_string()),
    };
    let first = match rc {
        124 => "it did not start in 20s",
        _ => err.trim_end_matches('\n').split('\n').next().unwrap_or(""),
    };
    let sep = if first.is_empty() { "" } else { ": " };
    Some(format!("srt cannot start here (rc {rc}){sep}{first}"))
}

/// The srt --settings JSON: the profile's filesystem and network, with the run's cwd (".", srt
/// resolves it where it starts) and each `rw` path writable, and each `ro` path, the profile's
/// allowRead, the git common dir and srt's own package (its seccomp helper runs inside) readable
/// through denyRead, and strictAllowlist on. The common dir is read-only: the run's commits are not
/// needed (fleet-dispatch moves and scores its tree outside), and a writable one would let it move
/// the shared repo's refs. The checkout's .git (a linked worktree's file pointing at its git dir,
/// or a plain clone's git dir) sits in the writable cwd, so it is denied: fleet-dispatch runs git
/// in that tree outside the sandbox. Paths are passed as given; srt expands ~/ and follows links,
/// so name a stowed file by its target.
pub fn srt_settings(profile: &Value, cwd: &Path, ro: &[String], rw: &[String]) -> Value {
    let pkg = which("srt", cwd)
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string())
        .and_then(|p| p.rfind("/dist/").map(|i| p[..i].to_string()));
    let git = Git::at(cwd);
    let common: Vec<String> = git.iter().map(|g| g.common.clone()).collect();
    let dotgit = git
        .as_ref()
        .and_then(Git::dotgit)
        .filter(|p| Path::new(p).exists());
    let named =
        |v: &[String]| -> Vec<String> { v.iter().filter(|p| !p.is_empty()).cloned().collect() };
    let (ro, rw) = (named(ro), named(rw));
    let fs = profile.at("sandbox").at("filesystem");
    let dot = || vec![".".to_string()];
    let allow_read = [
        dot(),
        ro,
        rw.clone(),
        common,
        str_list(fs.at("allowRead")),
        str_list(fs.at("allowWrite")),
        pkg.into_iter().collect(),
    ]
    .concat();
    let allow_write = [dot(), rw, str_list(fs.at("allowWrite"))].concat();
    let deny_write = [str_list(fs.at("denyWrite")), dotgit.into_iter().collect()].concat();
    let mut network = profile.at("sandbox").at("network").clone();
    if !matches!(network, Value::Obj(_)) {
        network = Value::Obj(vec![]);
    }
    for key in ["allowedDomains", "deniedDomains"] {
        if !network.at(key).truthy() {
            network.put(key, Value::Arr(vec![]));
        }
    }
    network.put("strictAllowlist", Value::Bool(true));
    Value::obj(vec![
        ("network", network),
        (
            "filesystem",
            Value::obj(vec![
                ("denyRead", arr(str_list(fs.at("denyRead")))),
                ("allowRead", arr(allow_read)),
                ("allowWrite", arr(allow_write)),
                ("denyWrite", arr(deny_write)),
            ]),
        ),
    ])
}

/// The agy binary's name: run/harness/agy.rs runs it and it is jailed here.
pub fn agy_bin() -> String {
    env_set("AGY_BIN").unwrap_or_else(|| "agy".into())
}

/// The srt --settings JSON for an agy run from `cwd`, None when the agy binary is not found. agy
/// (the Antigravity CLI) runs only inside srt: it has no headless write boundary of its own. Its
/// jail adds, to the profile's, agy's binary and its own state dir, which holds the login it needs
/// and where it writes its conversations, and `tmp` for srt's sockets (TMPDIR must be writable
/// inside).
pub fn agy_settings(profile: &Value, cwd: &Path, tmp: &str) -> Option<Value> {
    let bin = which(&agy_bin(), cwd)?.canonicalize().ok()?;
    let state = env_set("SANDBOX_AGY_STATE")
        .unwrap_or_else(|| format!("{}/.gemini/antigravity-cli", var("HOME")));
    Some(srt_settings(
        profile,
        cwd,
        &[bin.display().to_string()],
        &[state, tmp.to_string()],
    ))
}

/// Whether the profile `name` hides all of ~/ (denyRead "~/"), so no private rule or repo under it
/// reaches the run; what its allowRead and allowWrite reopen is the profile's own choice.
pub fn masks_home(name: &str) -> bool {
    !name.is_empty()
        && parse(&file(name)).ok().flatten().is_some_and(|p| {
            p.at("sandbox")
                .at("filesystem")
                .at("denyRead")
                .items()
                .iter()
                .any(|d| matches!(d.as_str(), Some("~/" | "~")))
        })
}

/// `env -i` with each [`ENV_KEEP`] variable, left unexpanded (NAME="${NAME-}") for the shell that
/// runs the line (bash or zsh, set -u or not) to fill in from its own environment.
pub fn env_clear() -> String {
    ENV_KEEP.split(' ').fold("env -i".into(), |out: String, v| {
        format!("{out} {v}=\"${{{v}-}}\"")
    })
}

/// `name` as `command -v` finds it from `cwd`.
fn which(name: &str, cwd: &Path) -> Option<PathBuf> {
    if name.contains('/') {
        let p = cwd.join(name);
        return agent_core::paths::executable(&p).then_some(p);
    }
    crate::which(name)
}

pub fn on_path(name: &str) -> bool {
    which(name, Path::new(".")).is_some()
}

/// Whether the first version number `<cmd> --version` prints is at least `min`.
fn version_at_least(min: &str, cmd: &str) -> bool {
    let mut c = Command::new(cmd);
    c.arg("--version").stdin(Stdio::null());
    let out = fleet_base::code_and_out(&mut c).1;
    match (first_version(&out), first_version(min)) {
        (Some(have), Some(min)) => have >= min,
        _ => false,
    }
}

/// The numbers of the first `N.N[.N...]` in `text`.
fn first_version(text: &str) -> Option<Vec<u64>> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .find_map(|run| {
            let parts: Vec<&str> = run
                .split('.')
                .skip_while(|p| p.is_empty())
                .take_while(|p| !p.is_empty())
                .collect();
            (parts.len() > 1).then(|| parts.iter().filter_map(|p| p.parse().ok()).collect())
        })
}

/// POSIX `cksum`'s CRC: the lock names a lane holding one already uses.
pub(crate) fn cksum(data: &[u8]) -> u32 {
    let feed = |crc: u32, byte: u8| {
        (0..8).fold(crc ^ (u32::from(byte) << 24), |c, _| {
            let shifted = c << 1;
            match c & 0x8000_0000 {
                0 => shifted,
                _ => shifted ^ 0x04c1_1db7,
            }
        })
    };
    let mut crc = data.iter().copied().fold(0, feed);
    let mut len = data.len();
    while len != 0 {
        crc = feed(crc, (len & 0xff) as u8);
        len >>= 8;
    }
    !crc
}

/// The lock file every lane in the plain clone at `common` holds shared for as long as it runs,
/// outside every path a lane may write.
fn commondir_lock(common: &str) -> PathBuf {
    agent_core::paths::state_home()
        .join("agentctl/commondir-holds")
        .join(format!("{}.lock", cksum(common.as_bytes())))
}

fn lock_file(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
}

/// Make `<common>/commondir` holding `.` when it is missing; git resolves `.` to the git dir itself
/// (relative, so a moved clone still points at itself). O_EXCL keeps one already there and never
/// follows a symlink an earlier lane planted: this runs outside the sandbox, in a git dir a lane
/// could write, so it writes no other name in it.
fn self_commondir(common: &str) {
    let path = Path::new(common).join("commondir");
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path);
    if let Ok(mut f) = made {
        agent_core::files::report_write(&path, f.write_all(b".\n"));
    }
}

/// Wait for `lock` exclusively, which comes once no lane in the clone holds it shared, then remove
/// `<common>/commondir` when it is still the plain file holding `.` that [`self_commondir`] makes,
/// so git honours core.bare and core.worktree there again. Any other commondir is kept. A lane that
/// starts meanwhile takes its shared lock only after this, and makes the file again.
pub fn commondir_release(common: &str, lock: &str) {
    // A pane closing or a unit stopping ends the lane, and the watcher must outlive it.
    use fleet_base::signals::{catch, SIGHUP, SIGINT, SIGTERM};
    catch(&[SIGHUP, SIGINT, SIGTERM]);
    let Ok(held) = lock_file(Path::new(lock)) else {
        return;
    };
    if held.lock().is_err() {
        return;
    }
    let c = Path::new(common).join("commondir");
    let plain = std::fs::symlink_metadata(&c).is_ok_and(|m| m.is_file());
    if plain && std::fs::read(&c).is_ok_and(|b| b == b".\n" || b == b".") {
        let _ = std::fs::remove_file(&c);
    }
}

unsafe extern "C" {
    fn dup(fd: i32) -> i32;
}

/// Take the clone's lock shared, make its commondir and leave a watcher to remove it; the lock is
/// on a descriptor the next exec inherits.
fn take_hold(common: &str) -> std::io::Result<()> {
    let lock = commondir_lock(common);
    std::fs::create_dir_all(lock.parent().unwrap_or(Path::new(".")))?;
    let held = lock_file(&lock)?;
    held.lock_shared()?;
    self_commondir(common);
    // Spawned before the descriptor is made inheritable, detached from the lane's stdio and group.
    let mut watch = Command::new(fleet_base::checkout::own_exe()?);
    watch
        .args(["sandbox", "commondir-release", common])
        .arg(&lock)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    // No watcher leaves the file until the next lane there ends; the lane still runs.
    let _ = fleet_base::spawn(&mut watch);
    // SAFETY: dup(2) takes one integer; the copy has no close-on-exec and shares the lock.
    if unsafe { dup(held.as_raw_fd()) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Exec a sandboxed claude lane with its plain clone's .git/commondir in place for exactly as long
/// as a lane runs there, and gone after the last one. Claude's sandbox denies writes to commondir
/// in a plain clone, since one the lane wrote would point every later git run there at another
/// dir's config and hooks. srt denies a missing path with an empty placeholder, and git dies on an
/// empty commondir, so the file must hold `.` while the lane runs. But while any commondir exists
/// git ignores core.bare and core.worktree, which hid a wrong core.bare=true on ~/.dotfiles for
/// weeks (ar-8496), so it goes when the last lane ends (ar-8869). The lane holds the clone's lock
/// shared through a descriptor it inherits across the exec, so it keeps its own pid, signals and
/// place in the pane, and the lock's release is the watcher's event: nothing polls. A process the
/// lane leaves running keeps the descriptor, and with it the file, until it exits. A watcher killed
/// outright leaves the file until the next lane there ends. From a linked worktree or outside a
/// repo this is a plain exec. Returns only when it could not run the lane, with the exit status.
pub fn hold(cmd: &[String]) -> i32 {
    let Some((program, args)) = cmd.split_first() else {
        eprintln!("usage: agent-core sandbox hold <cmd...>");
        return 2;
    };
    if let Some(g) = Git::at(Path::new(".")).filter(|g| g.linked.is_none()) {
        if take_hold(&g.common).is_err() {
            eprintln!(
                "sandbox-hold: cannot hold {} for {}/commondir; refusing to run the lane",
                commondir_lock(&g.common).display(),
                g.common
            );
            return EX_CONFIG;
        }
    }
    let e = Command::new(program).args(args).exec();
    eprintln!("sandbox-hold: {program}: {e}");
    crate::exec_rc(&e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cksum_is_the_posix_one() {
        // `printf %s <text> | cksum`
        assert_eq!(cksum(b"abc"), 1_219_131_554);
        assert_eq!(cksum(b"/home/x/.git"), 726_931_546);
    }

    #[test]
    fn a_version_is_the_first_dotted_number() {
        assert_eq!(first_version("codex-cli 0.170.2\n"), Some(vec![0, 170, 2]));
        assert_eq!(
            first_version("v2 build, 2.1.314 (x)"),
            Some(vec![2, 1, 314])
        );
        assert_eq!(first_version("no version 7"), None);
    }

    #[test]
    fn a_profile_needs_a_sandbox_string_lists_and_anchored_paths() {
        let ok = |t: &str| shape_ok(&json::parse(t).unwrap());
        assert!(ok(r#"{"sandbox":{}}"#));
        assert!(ok(
            r#"{"sandbox":{"filesystem":{"denyRead":["~/.ssh","/x"]},"network":{"allowedDomains":["a.b"]}}}"#
        ));
        assert!(!ok(r#"{}"#));
        assert!(!ok(r#"{"sandbox":{"filesystem":{"denyRead":["rel"]}}}"#));
        assert!(!ok(r#"{"sandbox":{"network":{"allowedDomains":"a.b"}}}"#));
        assert!(!ok(r#"{"sandbox":{},"permissions":{"deny":[1]}}"#));
    }

    #[test]
    fn a_planted_commondir_symlink_is_never_followed_or_removed() {
        // Called directly: a dangling commondir already stops git, so a lane start never gets
        // this far, and the writer must still be safe on its own.
        let dir = temp_dir().unwrap();
        let common = dir.to_string_lossy().into_owned();
        let (target, link) = (dir.join("clobbered"), dir.join("commondir"));
        std::os::unix::fs::symlink(&target, &link).unwrap();
        self_commondir(&common);
        assert!(!target.exists(), "written through the planted symlink");
        commondir_release(&common, &dir.join("lock").to_string_lossy());
        assert!(std::fs::symlink_metadata(&link).is_ok_and(|m| m.is_symlink()));
        // CONTROL: its own plain file is made, then removed
        std::fs::remove_file(&link).unwrap();
        self_commondir(&common);
        assert_eq!(std::fs::read(&link).unwrap(), b".\n");
        commondir_release(&common, &dir.join("lock").to_string_lossy());
        assert!(!link.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_relative_token_file_is_read_from_the_lane_cwd() {
        let dir = temp_dir().unwrap();
        std::fs::write(dir.join("lane.token"), "t\n").unwrap();
        assert_eq!(token_refusal("lane.token", &dir), None);
        std::fs::write(dir.join("blank.token"), " \n").unwrap();
        assert!(token_refusal("blank.token", &dir).is_some());
        // CONTROL: the caller's own dir (the crate root here) is not where a lane reads it
        assert!(Path::new("Cargo.toml").is_file());
        assert!(token_refusal("Cargo.toml", &dir).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tool_named_by_path_needs_its_exec_bit() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir().unwrap();
        let bin = dir.join("agy");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        let mode = |m| std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o644);
        assert_eq!(which("./agy", &dir), None);
        mode(0o755);
        assert!(which("./agy", &dir).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn env_clear_leaves_each_kept_variable_for_the_pane_shell() {
        let line = env_clear();
        assert!(
            line.starts_with("env -i HOME=\"${HOME-}\" USER=\"${USER-}\" "),
            "{line}"
        );
        assert!(line.ends_with(" COLORTERM=\"${COLORTERM-}\""), "{line}");
    }
}
