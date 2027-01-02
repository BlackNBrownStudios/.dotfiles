//! What a claude lane's settings take from elsewhere than its profile's own lists: the user settings,
//! and the paths a hidden directory gives back.

use std::path::Path;

use fleet_base::json::Value;

use super::{arr, child, expand, home_dir, parse, str_list};

/// The settings files a sandboxed claude lane loads beside its --settings: not the user's. claude
/// adds each Edit() allow rule it loads to what the sandboxed shell may write, and the user's file
/// allows Edit everywhere.
pub const CLAUDE_SOURCES: &str = "project,local";

/// What a lane keeps of the user settings [`CLAUDE_SOURCES`] leaves out: the hooks, the env's
/// on/off switches, the consent a bypass start needs, and, apart, the deny rules. Nothing that
/// grants, and no other env value: --settings is on the argv, which every process can read, and it
/// would set again what the launcher unset. The file is the main account's, the one every account's
/// config dir links to, since the builder may run under another account than the lane.
pub fn user_settings() -> (Value, Vec<String>) {
    let user = parse(&format!("{}/.claude/settings.json", home_dir()))
        .ok()
        .flatten()
        .unwrap_or(Value::Null);
    let mut kept = Value::Obj(vec![]);
    for key in ["hooks", "skipDangerousModePermissionPrompt"] {
        if !matches!(user.at(key), Value::Null) {
            kept.put(key, user.at(key).clone());
        }
    }
    for (key, v) in user.at("env").entries() {
        if matches!(v, Value::Str(v) if ["0", "1", "true", "false"].contains(&v.as_str())) {
            child(&mut kept, "env").put(key, v.clone());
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

/// What a profile's denyRead and allowRead become for claude.
///
/// A denyRead path that holds a path the lane keeps (its cwd, allowWrite, allowRead) cannot be a
/// rule, since no rule carves an exception out of a deny. The lane then reads by allow-list: the
/// shell gets those paths back through allowRead, and blockReadsOutsideWorkingDirectories holds
/// every tool to the working directories. It also refuses a command that names a path outside them,
/// so a directory in the profile's allowRead is made one, and denied for writing, since a working
/// directory is writable; a file there is for what a command runs or opens itself.
pub struct Reads {
    /// The allow-list, None when no denyRead path holds a kept one.
    pub allow: Option<Vec<String>>,
    /// The working directories the lane may only read.
    pub dirs: Vec<String>,
    /// The denyRead paths that stay deny rules.
    pub rules: Vec<String>,
    /// A denyRead path covers /tmp.
    pub no_tmp: bool,
}

impl Reads {
    /// Err from a linked worktree under an allow-list: claude then makes the shared git dir writable
    /// whole, which [`super::Git::writes`] never allows.
    pub fn of(fs: &Value, cwd: &Path, writes: &[String], linked: bool) -> Result<Reads, String> {
        let home = home_dir();
        let given_back = str_list(fs.at("allowRead"));
        let here = vec![cwd.display().to_string()];
        let keep = [here, writes.to_vec(), given_back.clone()].concat();
        let holds = |d: &String| {
            let d = expand(d, &home);
            keep.iter().any(|p| covers(&d, &expand(p, &home)))
        };
        let hidden = str_list(fs.at("denyRead"));
        let no_tmp = hidden.iter().any(|d| covers(&expand(d, &home), "/tmp"));
        let (masks, rules): (Vec<String>, Vec<String>) = hidden.into_iter().partition(holds);
        let masked = !masks.is_empty();
        if masked && linked {
            return Err(format!(
                "it hides {}, which holds paths the lane keeps, and from a linked worktree claude would then open the shared git dir for writing. Start the lane from a directory of its own",
                masks.join(" ")
            ));
        }
        let dirs = given_back
            .iter()
            .map(|p| expand(p, &home).trim_end_matches('/').to_string())
            .filter(|p| masked && Path::new(p).is_dir())
            .collect();
        Ok(Reads {
            allow: masked.then_some(keep),
            dirs,
            rules,
            no_tmp,
        })
    }
}

/// The in-process tools' bounds: `dirs` are the working directories, and no path outside them is
/// written, nor read under an allow-list.
pub fn bound_tools(
    settings: &mut Value,
    reads: &Reads,
    dirs: Vec<String>,
    deny_write: &[String],
    user_deny: Vec<String>,
) {
    let permissions = child(settings, "permissions");
    permissions.put("blockWritesOutsideWorkingDirectories", Value::Bool(true));
    if reads.allow.is_some() {
        permissions.put("blockReadsOutsideWorkingDirectories", Value::Bool(true));
    }
    permissions.put("additionalDirectories", arr(dirs));
    let mut deny = [user_deny, str_list(permissions.at("deny"))].concat();
    deny.extend(deny_rules(&["Read", "Edit"], &reads.rules));
    deny.extend(deny_rules(&["Edit"], deny_write));
    permissions.put("deny", arr(deny));
}

/// A deny rule of each tool for each path and all under it. `~/` passes through; an absolute path
/// takes the // prefix rules need.
fn deny_rules(tools: &[&str], paths: &[String]) -> Vec<String> {
    let mut rules = vec![];
    for p in paths {
        let p = p.trim_end_matches('/');
        let root = if p.starts_with('~') { "" } else { "/" };
        for tool in tools {
            rules.extend([
                format!("{tool}({root}{p})"),
                format!("{tool}({root}{p}/**)"),
            ]);
        }
    }
    rules
}

/// A hidden /tmp would take the proxy's sockets and claude's own files with it, so the lane's temp
/// dir is `.tmp` in its cwd, made here with a .gitignore of its own, so a checkout stays clean.
pub fn own_tmp(settings: &mut Value, cwd: &Path) -> Result<(), String> {
    let tmp = cwd.join(".tmp");
    std::fs::create_dir_all(&tmp)
        .and_then(|()| std::fs::write(tmp.join(".gitignore"), "*\n"))
        .map_err(|e| format!("it hides /tmp, and {} cannot be made: {e}", tmp.display()))?;
    let env = child(settings, "env");
    for key in ["TMPDIR", "CLAUDE_CODE_TMPDIR"] {
        env.put(key, Value::Str(tmp.display().to_string()));
    }
    Ok(())
}
