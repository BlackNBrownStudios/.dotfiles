//! agent-hold: a fleet-wide pause on a shared resource, held as state instead of sent as a message.
//! One flat `key: value` file per hold in `~/.agent/holds/` (AGENT_HOLD_DIR overrides). A hold is
//! state, not a message, because shell loops have no inbox and new sessions miss a broadcast: the
//! gate, the preflight and the coordinator all read this one file. The verbs and the history behind
//! each rule: `usage.txt`; how to use it: the fleet-comms and fleet-pace skills.

mod group;
mod human;
mod lower;
mod read;
mod release;
pub(crate) mod text;
mod write;

use fleet_store::store::caller::Caller;
use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A verb's end: `Err` is an exit the bash took from deep inside (its `exit`), `Ok` a return.
type Run = Result<i32, i32>;

/// The longest a hold may be set for by --until, and how far back the human's quoted words may be.
const HOLD_UNTIL_MAX_SECS: i64 = 86_400; // limit(fact): a hold past a day is a decision, the bash's own cap
const HUMAN_QUOTE_SECS: i64 = 3600; // mechanism: the window agent-ask said reads the human's words in, the bash's own

/// Where the holds live and what this run has asked once.
struct Ctx {
    root: PathBuf,
    proc_root: PathBuf,
    caller: OnceCell<Caller>,
    /// The group (`set|release|show <group>`) this run acts for, empty for one resource.
    group: String,
}

impl Ctx {
    fn new(root: PathBuf, group: String) -> Ctx {
        Ctx {
            root,
            proc_root: PathBuf::from(fleet_base::var_or("AGENT_HOLD_PROC", "/proc")),
            caller: OnceCell::new(),
            group,
        }
    }

    fn file(&self, resource: &str) -> PathBuf {
        self.root.join(resource)
    }

    fn caller(&self) -> &Caller {
        self.caller.get_or_init(Caller::load)
    }

    /// The caller runs in some Claude session or works a queue item (caller.sh caller_in_session).
    fn in_session(&self) -> bool {
        self.caller().in_session()
    }

    /// Every hold file, by name: the directory's regular files that are not dotfiles.
    fn holds(&self) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut fs: Vec<PathBuf> = rd
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        fs.sort();
        fs
    }
}

/// Print `msg` on stderr and give `code`, for `return Err(die(..))`.
// gate: none
fn die(code: i32, msg: impl std::fmt::Display) -> i32 {
    eprintln!("{msg}");
    code
}

/// `key`'s value in the hold file `f`, empty when the file or the line is missing.
fn field(f: &Path, key: &str) -> String {
    std::fs::read(f).map_or_else(
        |_| String::new(),
        |b| text::field_of(&String::from_utf8_lossy(&b), key),
    )
}

/// The file's name, which is its resource.
fn name_of(f: &Path) -> String {
    f.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// load, resource or claim; a hold set before kinds existed gets its default.
fn hold_kind(f: &Path) -> String {
    let k = field(f, "kind");
    if k.is_empty() {
        text::default_kind(&name_of(f)).to_string()
    } else {
        k
    }
}

/// The hold has an until and that time has passed (an until no date reads has passed).
fn expired(f: &Path) -> bool {
    let u = field(f, "until");
    text::expired_at(
        &u,
        fleet_base::clock::epoch_of(&u),
        fleet_base::clock::now(),
    )
}

fn bad_resource(r: &str) -> Option<String> {
    (!text::valid_resource(r))
        .then(|| format!("agent-hold: bad resource name '{r}' (letters, digits, . _ -)"))
}

fn need_resource(r: &str) -> Result<(), i32> {
    // gate: none
    bad_resource(r).map_or(Ok(()), |m| Err(die(2, m)))
}

fn oneline(s: &str) -> String {
    fleet_store::store::text::oneline(s)
}

/// Write `pairs` into the hold file under the holds' lock, as fm_set does; exit 1 when it cannot.
fn fm_set(f: &Path, pairs: &[(&str, &str)]) -> Result<(), i32> {
    let pairs: Vec<_> = pairs
        .iter()
        .map(|(k, v)| fleet_store::store::set::pair(k, v))
        .collect();
    // gate: none
    fleet_store::store::set::set_fields(f, &pairs, false)
        .map_err(|e| die(1, format!("fm_set: cannot rewrite {}: {e}", f.display())))
}

/// The basename of the working directory, as `${PWD##*/}`.
fn pwd_base() -> String {
    let pwd = std::env::var("PWD")
        .ok()
        .filter(|p| !p.is_empty())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|d| d.to_string_lossy().into_owned())
        });
    pwd.unwrap_or_default()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

/// The caller's tmux window as fleet-sessions names it: the target `<server>/<session>:<window>`,
/// then `<session>:<window>`, then the bare session only when it has one window. A world session
/// (hub:dotfiles) has many, so its bare name is none of them: a grant to `dotfiles` let every
/// window through (ar-2836). Asked of $TMUX_PANE: with no -t, tmux answers for the window the
/// client is looking at, not the caller's. Nothing outside a pane.
fn tmux_names() -> Vec<String> {
    let (tmux, pane) = (fleet_base::var("TMUX"), fleet_base::var("TMUX_PANE"));
    if tmux.is_empty() || pane.is_empty() {
        return Vec::new();
    }
    let out = fleet_base::output(
        Command::new("tmux")
            .args([
                "display-message",
                "-p",
                "-t",
                &pane,
                "#{session_name}\t#{window_index}\t#{session_windows}",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    let said = out.map_or_else(
        |_| String::new(),
        |o| String::from_utf8_lossy(&o.stdout).into_owned(),
    );
    let line = said.split('\n').next().unwrap_or("");
    let mut f = line.split('\t').filter(|s| !s.is_empty());
    let (Some(s), Some(w)) = (f.next(), f.next()) else {
        return Vec::new();
    };
    let n: Vec<&str> = f.collect();
    let server = tmux.split(',').next().unwrap_or("");
    let server = server
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("");
    let mut names = vec![format!("{server}/{s}:{w}"), format!("{s}:{w}")];
    if n.join("\t") == "1" {
        names.push(s.to_string());
    }
    names
}

/// Every name the caller answers to, for `check` and a claim's owner: its Claude session id (what
/// fleet-sessions rows and NIGHTLY owners carry), its tmux names, else the working directory's
/// basename.
fn callers() -> Vec<String> {
    let mut names = Vec::new();
    let sid = fleet_base::var("CLAUDE_CODE_SESSION_ID");
    if !sid.is_empty() {
        names.push(sid);
    }
    let t = tmux_names();
    if !t.is_empty() {
        names.extend(t);
    } else {
        let b = pwd_base();
        if !b.is_empty() {
            names.push(b);
        }
    }
    names
}

/// Who is holding, as set and claim record it and every reader shows it: the fleet-sessions
/// target in a tmux pane, else the working directory's basename.
fn default_by() -> String {
    tmux_names().into_iter().next().unwrap_or_else(pwd_base)
}

/// `name` is one of `names`.
fn in_names(name: &str, names: &[String]) -> bool {
    !name.is_empty() && names.iter().any(|n| n == name)
}

/// The caller holds this claim, by any of its names or by the Claude session id it recorded.
fn owns_claim(f: &Path, names: &[String]) -> bool {
    in_names(&field(f, "by"), names) || in_names(&field(f, "sid"), names)
}

/// A page through agent-notify, whose failure stops nothing.
fn notify(args: &[&str]) {
    let _ = fleet_base::status(
        Command::new("agent-notify")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
}

/// One line on the operator audit log, unless the process that started this one records it.
fn audit(actor: &str, action: &str, target: &str, to: &str) {
    if agent_core::audit::caller_records() {
        return;
    }
    agent_core::audit::record(
        &agent_core::audit::Entry::new(actor, action, target, "cli").to_text(to),
    );
}

/// The holds directory: AGENT_HOLD_DIR, else the store this file writes.
fn hold_root() -> Result<PathBuf, String> {
    match std::env::var("AGENT_HOLD_DIR") {
        Ok(d) if !d.is_empty() => Ok(PathBuf::from(d)),
        _ => agent_core::store_write_dir!("holds").map_err(|e| format!("agent-hold: {e}")),
    }
}

/// release, and on a release of a stop hold the answers it kept back.
fn release_verb(ctx: &Ctx, rest: &[String]) -> Run {
    let run = release::release(ctx, rest, false);
    // A release of a stop hold starts what it kept back, the answers given while held,
    // whatever surface released it, so no answer waits on somebody typing --all.
    let r = rest.first().map_or("", String::as_str);
    if run == Ok(0)
        && (r == "dispatch" || r == "runners" || r.starts_with("runners."))
        && fleet_store::store::shared(&ctx.root)
    {
        group::store_fresh();
        group::resume_answers();
    }
    run
}

pub fn main(args: &[String]) -> i32 {
    let (verb, rest) = args
        .split_first()
        .map_or(("", &[][..]), |(v, r)| (v.as_str(), r));
    if matches!(verb, "-h" | "--help" | "help") {
        print!("{}", text::HOLD_USAGE);
        return 0;
    }
    let root = match hold_root() {
        Ok(r) => r,
        // gate: none
        Err(e) => return die(2, e),
    };
    if let Some(g) = group::of(verb, rest) {
        return group::run(verb, &g, &rest[1..]);
    }
    let ctx = Ctx::new(root, String::new());
    let run = match verb {
        "set" => write::set(&ctx, rest),
        "claim" => write::claim(&ctx, rest),
        "grant" => write::grant(&ctx, rest),
        "lower" => lower::lower(&ctx, rest),
        "release" => release_verb(&ctx, rest),
        "check" => Ok(read::check_verb(&ctx, rest)),
        "grants" => read::grants(&ctx, rest),
        "list" => read::list(&ctx, rest),
        "aged" => read::aged(&ctx, rest),
        "classes" => {
            print!("{}", text::DESK_CLASSES);
            Ok(0)
        }
        "desks" => {
            print!("{}", text::DESK_RESOURCES);
            Ok(0)
        }
        "show" => read::show(&ctx, rest),
        "scopes" => read::scopes(&ctx, rest),
        "covers" => read::covers(&ctx, rest),
        _ => {
            eprint!("{}", text::HOLD_USAGE);
            return 2;
        }
    };
    // A write here reaches the other machines at once: store-sync pushes the holds as agent-hold
    // exits. Before this a release sat uncommitted until the bulk pass, which --now traffic starved
    // for an hour on 2026-12-08, so hold-age stayed red on the lease holder (ar-8390).
    if matches!(verb, "set" | "claim" | "grant" | "lower" | "release") {
        fleet_store::store::sync_after(&ctx.root);
    }
    match run {
        Ok(c) | Err(c) => c,
    }
}
