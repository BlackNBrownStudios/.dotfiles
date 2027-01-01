//! sessions: list, search and resume Claude sessions from the agent-facing registry that
//! the Stop hook `sessions stop` writes (register.rs, called from stop_hook),
//! plus the running sessions every account's CLI reports.
//!
//! Registry: `{project}/sessions.jsonl` in the sessions store, one JSON line a session.
//! Live state: every account's `~/.claude*/sessions/<pid>.json`, read by `agent_core::live`.
//! Index: `index.tsv` in the sessions store, built by `claude-recall cards`, for `search`.
//! Plans: `$XDG_CACHE_HOME/sessions/plans.tsv`, the titles of the plans store, for `plans`.
//! Agent axis only: nothing here touches ~/.notes/captures.

mod anchor;
pub mod file;
mod index;
mod list;
pub(crate) mod manual_mode;
mod plans;
mod preflight;
mod prompts;
mod reg;
mod register;
mod resume;

use std::path::PathBuf;

const USAGE: &str = "sessions - list / resume important Claude sessions

  sessions search [-i] [-w] [-a] [term]    live fzf window over sessions you started (-a: all)
  sessions list [project] [--all] [-n N]   registered sessions, newest first
  sessions live                            only what is running right now
  sessions show <id|prefix>                where that session got to
  sessions plans [--days N] [-n N] <topic> the plans on a topic, by title: phases, results, epic
  sessions index [--rebuild]               refresh the search index
  sessions resume [-w] <id|prefix|--pick>  reopen a session, cd'ing to its repo
  sessions prompts <id|prefix>             every prompt you typed in it, oldest first
  sessions prompts --pane <pane>           the same, for the session running in that tmux pane
  sessions anchor [project] [--rotate]     refresh the project's anchor AUTO block (--all: every key)

Ids are matched by prefix, so the 8-char ID column is enough:
  sessions resume d950ba9f

`search` with no term opens the window; with a term it prints a table instead,
so it is scriptable. Typing searches each session's whole card - every AI title
it has carried, its first and last prompt, the files it touched, project and
branch - which is why \"email\" finds the session that now goes by \"aerc-nested-
folders-config\". In the window: the bottom pane is `sessions show` for the row
under the cursor, enter resumes, ctrl-t lists that session's prompts (typing
narrows them the same way, each word a substring; enter on one jumps to it in
the session's live pane, in copy mode; ctrl-r reads the session from there in
less, which is what enter does for a session not open),
ctrl-g escalates the query to a full-text sweep. To carry on from an old
prompt: resume, then Esc Esc to it.

-w/--window opens the chosen session in a NEW tmux window rather than in place.
Use it from a popup: exec'ing inside a display-popup would trap a live
Claude session in a transient popup, and closing it would kill the session.
Picking a session that is ALREADY running never opens a second copy - it jumps
to the window that has it.

--pick opens an fzf picker of the same rows; `sessions show <id>` reads one.

LIVE column: '* busy' = mid-turn, 'o wait'/'o idle' = open, blank = closed.
WHAT column: the session's own name or AI title, else its first prompt. Titles
are read from the transcript, so closed sessions have them too.

`show` is read straight from the transcript - no model call.

Registry:    {project}/sessions.jsonl in the sessions store (agent-store-check list)
Live state:  ~/.claude*/sessions/<pid>.json (every account, running pids only)
Index:       index.tsv in the sessions store  (built by `claude-recall cards`)
Plans:       $XDG_CACHE_HOME/sessions/plans.tsv, else ~/.cache  (titles of */*.md in the plans store, for `plans`)";

/// The store's root (written: the index), this binary to run again, and its checkout's `.local`.
pub(crate) struct Env {
    pub root: PathBuf,
    pub me: PathBuf,
    pub local: PathBuf,
}

impl Env {
    fn new() -> Result<Env, String> {
        let root =
            agent_core::store_write_dir!("sessions").map_err(|e| format!("sessions: {e}"))?;
        let me = fleet_base::checkout::own_exe()
            .map_err(|e| format!("sessions: cannot find itself: {e}"))?;
        let local = fleet_base::checkout::local().map_err(|e| format!("sessions: {e}"))?;
        Ok(Env { root, me, local })
    }

    /// `claude-recall`, as the index and the full-text sweep run it.
    pub fn recall() -> String {
        crate::var_or("CLAUDE_RECALL", "claude-recall")
    }
}

/// The directory session `id` started in: its live registry entry's cwd, else its transcript's.
/// Empty when neither is known. A shell's own cwd is not it: a session's Bash runs from a scratchpad.
pub(crate) fn start_dir(id: &str) -> String {
    Env::new().map_or_else(|_| String::new(), |env| reg::session_cwd(&env, id))
}

/// The Stop hook's regen-anchor step and `project-map add`: refresh `project`'s anchor in process.
pub(crate) fn regen_anchor(project: &str) -> Result<String, String> {
    anchor::regen(project_map::Registry::load().as_ref(), project, false)
}

/// The Stop hook's register step: this session's line in the registry, or why it was not written.
pub(crate) fn register(payload: &str) -> Result<(), String> {
    register::register(&Env::new()?, payload);
    Ok(())
}

pub fn main(args: &[String]) -> i32 {
    // The SessionStart hook needs no registry, so a store it cannot resolve does not end it.
    // The hooks (SessionStart, Stop, PostToolUse) need no registry, so a store they cannot resolve
    // does not end them.
    match args.first().map(String::as_str) {
        Some("preflight") => return preflight::main(&args[1..]),
        Some("manual-mode") => return manual_mode::main(),
        Some("anchor") => return anchor::main(&args[1..]),
        Some("stop") => return crate::stop_hook::main(&args[1..]),
        Some("sync-plans") => return crate::stop_hook::plans::main(),
        _ => {}
    }
    let env = match Env::new() {
        Ok(e) => e,
        Err(msg) => {
            eprintln!("{msg}");
            return 2;
        }
    };
    let sub = args.first().map_or("list", String::as_str);
    let rest = args.get(1..).unwrap_or_default();
    let arg1 = rest.first().map_or("", String::as_str);
    match sub {
        "list" => list::list(&env, rest),
        "live" => {
            let mut a = vec!["--all".to_string(), "--live".to_string()];
            a.extend(rest.iter().cloned());
            list::list(&env, &a)
        }
        "rows" => list::rows(&env, rest),
        "search" => index::search(&env, rest),
        "index" => index::index(
            &env,
            rest.iter().any(|a| a == "--rebuild" || a == "-r"),
            false,
        ),
        "plans" => plans::plans(&env, rest),
        "_filter" => index::filter_cmd(&env, rest),
        "_branch" => branch(&env, arg1),
        "_window" => window(&env, arg1),
        "show" => list::show(&env, arg1),
        "prompts" => prompts::prompts(&env, rest),
        "_layout-next" => {
            println!("{}", crate::panel::layout_next("sessions"));
            0
        }
        "_jump" => prompts::jump(&env, rest),
        "_read" => prompts::read(arg1, rest.get(1).map_or("", String::as_str)),
        "resume" => resume::resume(&env, rest),
        "-h" | "--help" | "help" => {
            eprintln!("{USAGE}");
            0
        }
        other => {
            eprintln!("sessions: unknown command '{other}'");
            eprintln!("{USAGE}");
            1
        }
    }
}

/// `_branch <id>`: the branch a conversation last ran on (fleet-dispatch restore).
fn branch(env: &Env, id: &str) -> i32 {
    if let Some(b) = last_branch(env, id) {
        println!("{b}");
    }
    0
}

fn last_branch(env: &Env, id: &str) -> Option<String> {
    reg::transcript_path(env, id).and_then(|t| reg::last_branch(&t, false))
}

/// The branch conversation `id` last ran on, as `_branch` prints it, for a caller in the crate (restore's
/// wt revive); None when its transcript or the registry does not read.
pub fn conversation_branch(id: &str) -> Option<String> {
    last_branch(&Env::new().ok()?, id)
}

/// `_window <id>`: the tmux window a live session runs in, nothing when none.
fn window(env: &Env, id: &str) -> i32 {
    if let Some(w) = reg::resolve_id_quiet(env, id)
        .ok()
        .and_then(|id| resume::session_window(&id))
    {
        println!("{w}");
    }
    0
}
