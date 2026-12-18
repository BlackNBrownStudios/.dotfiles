//! Parked sessions: the ledgers `claude-acct park` writes, one file per tmux session under
//! `$CLAUDE_ACCT_PARKED_DIR` (default `~/.agent/parked`), `key=value` lines. claude-acct is
//! the only writer, through [`stage`], [`set_ci_cancelled`] and [`remove`]; the panels read them
//! so a parked session, whose claude has exited, still shows as a row. A file starting with `.`
//! is a ledger still being written: skipped.

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// One park ledger.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parked {
    /// The ledger's key, its file name: the tmux session, or `session:%pane` for a window or pane.
    pub session: String,
    /// The tmux session itself: the `session=` line, else the key up to its `:`.
    pub tmux_session: String,
    pub server: String,
    /// `<server>/<session>:<window>`, as park recorded it.
    pub target: String,
    /// The pane's `%N` on `server`.
    pub pane: String,
    /// claude was the pane's own process (a respawn resumes it), not a child of its shell.
    pub direct: bool,
    /// The parked claude's pid.
    pub pid: String,
    pub session_id: String,
    pub cwd: String,
    /// The account dir it was parked from (empty: the default account).
    pub from: String,
    /// The registry status it had when it exited.
    pub status: String,
    /// The park's owner: `park`, `move` (a move whose resume did not finish), `human`,
    /// `preempt`, `budget` or `pr`.
    pub why: String,
    /// The queue item the park made room for.
    pub for_item: String,
    /// The PR a `pr` park waits on, `<owner>/<repo>#<N>`.
    pub pr: String,
    /// Epoch seconds it was parked.
    pub parked: u64,
    /// The command that resumes it, less the account and the prompt.
    pub resume: String,
    /// The queue item its pane claude's launch line carried.
    pub item: String,
    /// The CI run ids `cancel-ci` cancelled, comma-separated.
    pub ci_cancelled: String,
}

/// `$CLAUDE_ACCT_PARKED_DIR`, else `~/.agent/parked`, as claude-acct resolves it.
pub fn root() -> PathBuf {
    crate::store::env_dir("CLAUDE_ACCT_PARKED_DIR", "parked")
}

/// The first `key=` line's value in a ledger's text, empty when it has none.
pub fn get<'a>(text: &'a str, key: &str) -> &'a str {
    text.lines()
        .find_map(|l| l.strip_prefix(key).and_then(|r| r.strip_prefix('=')))
        .unwrap_or("")
}

/// Whether a pane whose tmux session was created at `created` (epoch seconds, as tmux prints
/// `#{session_created}`) came after a park at `parked`, so it cannot be the parked pane: the server
/// restarted, and pane ids restart with it (ar-2679). A park with no time decides nothing.
pub fn made_after(created: &str, parked: u64) -> bool {
    created
        .parse::<u64>()
        .is_ok_and(|m| parked != 0 && m > parked)
}

/// Parse one ledger; None when it names no server (not a ledger claude-acct would resume).
pub fn parse(session: &str, text: &str) -> Option<Parked> {
    let server = get(text, "server");
    if server.is_empty() {
        return None;
    }
    let target = match get(text, "target") {
        "" => format!("{server}/{session}"),
        t => t.to_string(),
    };
    let tmux_session = match get(text, "session") {
        "" => session.split(':').next().unwrap_or(session),
        s => s,
    };
    Some(Parked {
        session: session.to_string(),
        tmux_session: tmux_session.to_string(),
        server: server.to_string(),
        target,
        pane: get(text, "pane").to_string(),
        direct: get(text, "direct") == "1",
        pid: get(text, "pid").to_string(),
        session_id: get(text, "session_id").to_string(),
        cwd: get(text, "cwd").to_string(),
        from: get(text, "from").to_string(),
        status: get(text, "status").to_string(),
        why: get(text, "why").to_string(),
        for_item: get(text, "for").to_string(),
        pr: get(text, "pr").to_string(),
        parked: get(text, "parked").parse().unwrap_or(0),
        resume: get(text, "resume").to_string(),
        item: get(text, "item").to_string(),
        ci_cancelled: get(text, "ci_cancelled").to_string(),
    })
}

/// The ledger text `claude-acct park` files, one `key=value` line a field. `ci_cancelled` is left
/// off until cancel-ci sets it.
fn render(p: &Parked) -> String {
    let mut lines = vec![
        ("session", p.tmux_session.as_str()),
        ("server", &p.server),
        ("target", &p.target),
        ("pane", &p.pane),
        ("direct", if p.direct { "1" } else { "0" }),
        ("pid", &p.pid),
        ("session_id", &p.session_id),
        ("cwd", &p.cwd),
        ("from", &p.from),
        ("status", &p.status),
        ("why", &p.why),
        ("for", &p.for_item),
        ("pr", &p.pr),
    ]
    .into_iter()
    .map(|(k, v)| format!("{k}={v}\n"))
    .collect::<String>();
    lines.push_str(&format!(
        "parked={}\nresume={}\nitem={}\n",
        p.parked, p.resume, p.item
    ));
    lines
}

/// The ledger beside its final name, `.<key>.<pid>-<n>` under `root` (a dot file, so readers skip
/// it), mode 0600: the caller renames it into place once the claude is gone, so a reader never
/// sees half of one and a claude that would not exit leaves none.
pub fn stage(root: &Path, key: &str, p: &Parked) -> std::io::Result<PathBuf> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    fs::create_dir_all(root)?;
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = root.join(format!(".{key}.{}-{n}", std::process::id()));
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?
        .write_all(render(p).as_bytes())?;
    Ok(tmp)
}

/// The ledger at `file` with its `ci_cancelled` line set to `ids`; a ledger already gone (an
/// unpark resumed it) is left gone.
pub fn set_ci_cancelled(file: &Path, ids: &str) -> std::io::Result<()> {
    let text = fs::read_to_string(file)?;
    let mut out: String = text
        .lines()
        .filter(|l| !l.starts_with("ci_cancelled="))
        .map(|l| format!("{l}\n"))
        .collect();
    out.push_str(&format!("ci_cancelled={ids}\n"));
    // Beside the ledger and renamed over it, so a reader never sees it half written.
    let tmp = file.with_file_name(format!(
        ".{}.ci-{}",
        file.file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned()),
        std::process::id()
    ));
    crate::files::replace_private(&tmp, file, out.as_bytes())
}

/// Delete a ledger; one already gone is fine.
pub fn remove(file: &Path) {
    let _ = fs::remove_file(file);
}

/// Every ledger under `root`, sorted by session name.
pub fn load(root: &Path) -> Vec<Parked> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<Parked> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            parse(&name, &fs::read_to_string(e.path()).ok()?)
        })
        .collect();
    out.sort_by(|a, b| a.session.cmp(&b.session));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_pane_made_after_its_park_is_not_the_parked_one() {
        assert!(made_after("1700000100", 1700000000));
        assert!(!made_after("1700000000", 1700000000));
        assert!(
            !made_after("1700000100", 0),
            "a park with no time decides nothing"
        );
        assert!(!made_after("", 1700000000));
    }

    #[test]
    fn reads_the_ledgers_and_skips_one_being_written() {
        let root = std::env::temp_dir().join(format!("agent-panel-parked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("agent-1"),
            "session=agent-1\nserver=lab\ntarget=lab/agent-1:1\npane=%5\ndirect=0\npid=101\n\
             session_id=sid-1\ncwd=/home/u/wt\nfrom=/home/u/.claude-bnb\nstatus=idle\nwhy=park\n\
             parked=1700000000\nresume=claude --resume sid-1\n",
        )
        .unwrap();
        // An older ledger with no window in its target.
        fs::write(root.join("agent-2"), "server=hub\npane=%9\nwhy=move\n").unwrap();
        fs::write(root.join(".agent-3.Xy12ab"), "server=lab\n").unwrap();
        fs::write(root.join("junk"), "not a ledger\n").unwrap();

        let got = load(&root);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0].target, "lab/agent-1:1");
        assert_eq!(got[0].pane, "%5");
        assert_eq!(got[0].from, "/home/u/.claude-bnb");
        assert_eq!(got[0].parked, 1_700_000_000);
        assert_eq!(got[1].target, "hub/agent-2");
        assert_eq!(got[1].why, "move");
    }

    fn sample() -> Parked {
        Parked {
            session: "agent-1:%5".into(),
            tmux_session: "agent-1".into(),
            server: "lab".into(),
            target: "lab/agent-1:2".into(),
            pane: "%5".into(),
            direct: true,
            pid: "101".into(),
            session_id: "sid-1".into(),
            cwd: "/wt".into(),
            from: "/h/.claude-b".into(),
            status: "idle".into(),
            why: "pr".into(),
            for_item: "fix-x".into(),
            pr: "o/r#7".into(),
            parked: 1_700_000_000,
            resume: "claude --resume sid-1".into(),
            item: "q-1".into(),
            ci_cancelled: String::new(),
        }
    }

    #[test]
    fn a_ledger_renders_as_claude_acct_filed_it_and_reads_back() {
        let p = sample();
        let text = render(&p);
        assert_eq!(
            text,
            "session=agent-1\nserver=lab\ntarget=lab/agent-1:2\npane=%5\ndirect=1\npid=101\n\
             session_id=sid-1\ncwd=/wt\nfrom=/h/.claude-b\nstatus=idle\nwhy=pr\nfor=fix-x\n\
             pr=o/r#7\nparked=1700000000\nresume=claude --resume sid-1\nitem=q-1\n"
        );
        assert_eq!(parse("agent-1:%5", &text), Some(p));
    }

    #[test]
    fn a_staged_ledger_is_private_and_hidden_until_renamed() {
        let root = std::env::temp_dir().join(format!("agent-core-stage-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let tmp = stage(&root, "agent-1", &sample()).unwrap();
        assert!(tmp
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".agent-1."));
        assert_eq!(
            fs::metadata(&tmp).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(
            load(&root).is_empty(),
            "a dot file is a ledger being written"
        );
        fs::rename(&tmp, root.join("agent-1")).unwrap();
        assert_eq!(load(&root).len(), 1);
        set_ci_cancelled(&root.join("agent-1"), "4,5").unwrap();
        set_ci_cancelled(&root.join("agent-1"), "6").unwrap();
        let got = &load(&root)[0];
        assert_eq!(got.ci_cancelled, "6", "one line, the last set");
        remove(&root.join("agent-1"));
        remove(&root.join("agent-1"));
        assert!(load(&root).is_empty());
        assert!(set_ci_cancelled(&root.join("agent-1"), "1").is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_window_ledger_names_its_tmux_session() {
        let got = parse("agent-1:%5", "server=lab\n").unwrap();
        assert_eq!(got.tmux_session, "agent-1");
        let got = parse("x:%5", "server=lab\nsession=real\n").unwrap();
        assert_eq!(got.tmux_session, "real");
    }

    #[test]
    fn a_missing_dir_is_nothing_parked() {
        assert!(load(Path::new("/nonexistent/agent-panel-parked")).is_empty());
    }
}
