//! fleet-sessions' wait reads over the session's processes: whether one is a gate waiting its
//! landing turn (`queue_match` over FLEET_QUEUE_GATES), a gate, test or build the time-use conf
//! names (`live_wait`), a live Git checkout (`git_checkout`), a `pgrep` loop watching a gate
//! (`watched_gate`) or a `tail --pid` waiting on its own parent (`self_wait`). No event API names a
//! gate's process, so these read `ps` and /proc; a row's processes come in from
//! probes::session_procs (the pass's /proc snapshot, or a worker's wait).

use super::tasks::{bash_command, open_tasks};
use crate::text::records;
use agent_core::cmd::stdout_of;
use fleet_base::ere::re_quote;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::HashMap;
use std::fs;
use std::process::Command;

/// Commands that show or search a gate's text without running it: an editor, a pager, a grep, a
/// `pgrep` loop or git (whose `-c` would otherwise read as a script's text).
const SHOWN_NOT_RUN: [&str; 19] = [
    "vim",
    "vi",
    "nvim",
    "nano",
    "less",
    "cat",
    "bat",
    "head",
    "tail",
    "grep",
    "rg",
    "shellcheck",
    "ugrep",
    "ag",
    "watch",
    "pgrep",
    "pkill",
    "man",
    "git",
];

/// True when every word of `gate` is a whole argument of `cmd` (a path ending in it counts, and
/// `--recheck=1` for `--recheck`), so `agent-land 12 --item x` matches and `tail -f agent-land.log`
/// or an editor on the script do not. A word needs a space or `=` after it, so the line's last word
/// is not one: a gate with no arguments reads as the gate time-use.conf names, not as a queue wait
/// (ar-7461).
fn queue_match(cmd: &str, gate: &str) -> bool {
    let c = format!(" {cmd}");
    if SHOWN_NOT_RUN
        .iter()
        .any(|r| c.starts_with(&format!(" {r} ")))
    {
        return false;
    }
    gate.split_whitespace().all(|w| {
        [
            format!(" {w} "),
            format!("/{w} "),
            format!(" {w}="),
            format!("/{w}="),
        ]
        .iter()
        .any(|p| c.contains(p.as_str()))
    })
}

/// The mark a session puts on a long test run its PR's gate asks for (`fleet-sessions gate-run <cap>
/// <command>`, verbs.rs gate_run, which kills its command at the cap): read as its own wait, `marked`, so it
/// outlasts FLEET_SHELL_STALE_MIN like a queue gate without reading as a PR waiting its landing turn (ar-11860).
const MARKED_RUN: [&str; 2] = ["fleet-sessions", "gate-run"];

/// True when `cmd` is a marked run: its argv[0] is fleet-sessions by any path and its argv[1] gate-run, so a
/// shell, editor or grep that only names the verb is not one.
fn marked_run(cmd: &str) -> bool {
    let mut argv = cmd.split_whitespace();
    let tool = argv.next().map(|a| a.rsplit('/').next().unwrap_or(a));
    tool == Some(MARKED_RUN[0]) && argv.next() == Some(MARKED_RUN[1])
}

/// The texts of FLEET_QUEUE_GATES (`|`-separated); a blank one names no gate.
fn gate_texts(gates: &str) -> impl Iterator<Item = &str> {
    gates.split('|').filter(|g| !g.trim().is_empty())
}

/// True when `cmd` is one of `gates` (`queue_match`).
fn queue_gate(cmd: &str, gates: &str) -> bool {
    gate_texts(gates).any(|g| queue_match(cmd, g))
}

/// A git process past its `-C`/`-c` options, by path or not.
const GIT_CMD: &str = "^([^ ]*/)?git ((-C|-c) [^ ]+ )*";
const CHECKOUT_VERBS: &str = "((submodule|submodule--helper)[[:space:]]+update|checkout|clone|lfs[[:space:]]+(smudge|filter-process|pull|fetch|checkout))([[:space:]]|$)";
const GIT_LFS: &str =
    "^([^ ]*/)?git-lfs[[:space:]]+(smudge|filter-process|pull|fetch|checkout)([[:space:]]|$)";

/// True when `cmd` is a live Git checkout or LFS transfer (a clone, checkout, submodule update or
/// LFS smudge), the wait a fresh worktree spends before its first command.
fn git_checkout(cmd: &str) -> bool {
    Ere::new(&format!("{GIT_CMD}{CHECKOUT_VERBS}")).is_match(cmd) || Ere::new(GIT_LFS).is_match(cmd)
}

/// One `pid<TAB>command line` as bash's `IFS=$'\t' read -r pid cmd` splits it.
fn split_tab(line: &str) -> (&str, &str) {
    let t = line.trim_matches('\t');
    match t.split_once('\t') {
        Some((pid, cmd)) => (pid, cmd.trim_start_matches('\t')),
        None => (t, ""),
    }
}

/// The `(pid, command line)` of each process the wait reads: the lines of `procs` (wp_procs' pick,
/// running in the session's checkout or below its claude), or with `wait` the procs its worker
/// read for the row (wp_wait's `.procs`, each `[pid, cwd, args]`). Not read: a claude (its argv
/// carries a dispatch prompt naming agent-land), and a shell's `-c` line, which holds unevaluated
/// command text (git's `-c` sets configuration on a real git process, so a git_checkout stays).
pub fn wait_procs(procs: &str, wait: &str) -> Vec<(String, String)> {
    let worker: Vec<String> = match (!wait.is_empty()).then(|| json::parse(wait)).flatten() {
        Some(w) => w
            .at("procs")
            .items()
            .iter()
            .filter(|p| matches!(p, Value::Arr(_)))
            .map(|p| {
                let at = |i: usize| p.items().get(i).map_or("null".into(), Value::text);
                format!("{}\t{}", at(0), at(2))
            })
            .collect(),
        None if wait.is_empty() => records(procs).map(str::to_string).collect(),
        None => Vec::new(),
    };
    worker
        .iter()
        .map(|l| split_tab(l))
        .filter(|(_, cmd)| {
            !cmd.is_empty() && !is_claude(cmd) && (!cmd.contains(" -c ") || git_checkout(cmd))
        })
        .map(|(p, c)| (p.to_string(), c.to_string()))
        .collect()
}

/// True when `cmd` is a claude process, whose argv carries its prompt text.
fn is_claude(cmd: &str) -> bool {
    cmd.starts_with("claude ") || cmd.contains("/claude ")
}

/// What may stand before a command word in an argv: assignments, wrappers with their options,
/// `timeout N`, `flock FILE` and the shell keywords (agent-core time_use.rs's wrappers, in ERE).
const WRAP: &str = "(([[:alnum:]_]+=[^[:space:]]*|(env|nice|xargs|sudo|nohup|exec|command|time|stdbuf|setsid|ionice|sh|bash|zsh)([[:space:]]+-n[[:space:]]+[0-9]+|[[:space:]]+-[^[:space:]]+)*|timeout([[:space:]]+-[^[:space:]]+)*[[:space:]]+[0-9][^[:space:]]*|flock([[:space:]]+-[^[:space:]]+)*[[:space:]]+[^[:space:]]+|if|while|until|do|then|else|!)[[:space:]]+)*";
/// The start of one process's argv: the line start only, since an argv holds no shell operator,
/// then any interpreter a script runs under, by path or not (`/bin/bash run.sh`,
/// `python3 /usr/bin/pytest`), which a /proc cmdline always names, then `WRAP`.
const ARGV_START: &str = "^[[:space:]]*(([^[:space:]]*/)?(env|sh|bash|zsh|python3?|node|ruby|perl)([[:space:]]+-[^[:space:]]+)*[[:space:]]+)*";

/// The time-use conf's gate, test and build lines, each with the ERE that wants its text at the
/// start of an argv past the wrappers, then a boundary; so `vim x.bats` and `grep make test` are
/// not a test run.
fn argv_lines(conf: &str) -> Vec<(String, Ere)> {
    records(conf)
        .filter_map(|l| {
            let (kind, text) = l.trim().split_once(char::is_whitespace)?;
            let text = text.trim_start();
            (["gate", "test", "build"].contains(&kind) && !text.is_empty()).then(|| {
                let lit = re_quote(text);
                let re = format!("{ARGV_START}{WRAP}([^[:space:]]*/)?{lit}($|[^[:alnum:]_.])");
                (kind.to_string(), Ere::new(&re))
            })
        })
        .collect()
}

/// `queue` when one of `procs` is a FLEET_QUEUE_GATES process (a gate waiting its landing turn,
/// which ends itself), else `marked` for a `fleet-sessions gate-run` (marked_run), else `gate`, `test` or `build` when one runs such a line of the time-use
/// conf (`conf`, gate before test before build whatever the line order), else `checkout` for a
/// live Git checkout, else nothing. A background subagent's commands run in its own worktree and a
/// gate script may cd elsewhere (2026-11-03 agent-49 read STALLED mid-gate on #1669), but both stay
/// children of the claude that started them, so the pick reads both. A conf with no such line is
/// said on stderr and reads no gate, test or build.
pub fn live_wait(procs: &[(String, String)], gates: &str, conf: &str) -> Option<&'static str> {
    let cmds: Vec<&str> = procs
        .iter()
        .filter(|(p, _)| !p.is_empty())
        .map(|(_, c)| c.as_str())
        .collect();
    if cmds.is_empty() {
        return None;
    }
    if cmds.iter().any(|c| queue_gate(c, gates)) {
        return Some("queue");
    }
    if cmds.iter().any(|c| marked_run(c)) {
        return Some("marked");
    }
    let checkout = cmds.iter().any(|c| git_checkout(c));
    if let Ok(text) = fs::read(conf) {
        let want = argv_lines(&String::from_utf8_lossy(&text));
        if want.is_empty() {
            eprintln!("fleet-sessions: no gate, test or build line readable in {conf}; live_wait reads none");
        }
        for kind in ["gate", "test", "build"] {
            if want
                .iter()
                .any(|(k, re)| k == kind && cmds.iter().any(|c| re.is_match(c)))
            {
                return Some(kind);
            }
        }
    }
    checkout.then_some("checkout")
}

/// Each of `procs` that is a FLEET_QUEUE_GATES process, the gates probes::queue_gate_of ages.
pub fn queue_gates<'a>(procs: &'a [(String, String)], gates: &str) -> Vec<&'a (String, String)> {
    procs
        .iter()
        .filter(|(p, c)| !p.is_empty() && queue_gate(c, gates))
        .collect()
}

/// The pattern `pgrep [opts] <pattern>` matches against command lines (an option that takes a
/// value, -u -U -g -G -P -s -t -n -o, is skipped with it), so `pgrep -f 'agent-land 2200'`
/// names one session's gate and not every gate's. None when the word is not literal text (a $var,
/// $(...) or backtick the shell expanded) or no pattern parses: such a loop names no gate.
fn pgrep_pattern(cmd: &str) -> Option<String> {
    let re = Ere::new(concat!(
        "pgrep(([[:space:]]+-[uUgGPstno][[:space:]]+[^[:space:]]+)|([[:space:]]+-[^[:space:]]+))*",
        "[[:space:]]+('([^']*)'|\"([^\"]*)\"|([^[:space:];|&)]+))"
    ));
    let p = (5..=7).map(|i| re.group(cmd, i)).collect::<String>();
    (!p.is_empty() && !p.contains('$') && !p.contains('`')).then_some(p)
}

/// `ps -e -o pid=,args=` as `(pid, args)` pairs, read once a call and only when needed.
fn ps_args() -> Vec<(String, String)> {
    let out = stdout_of(Command::new("ps").args(["-e", "-o", "pid=,args="])).unwrap_or_default();
    let me = std::process::id().to_string(); // this store call's argv holds the gate texts
    records(&out)
        .map(|l| {
            let l = l.trim();
            let (pid, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
            (pid.to_string(), rest.trim().to_string())
        })
        .filter(|(pid, _)| *pid != me)
        .collect()
}

/// `queue` when an open background Bash task of transcript `tx` (`open_tasks`) is a `pgrep` loop
/// on one of `gates`' texts and a process of that text is alive (`queue_match`, so a pgrep and a
/// `-c` line holding the loop's text do not count), `ended` when such a loop is open and no process
/// of its text is alive, else nothing. The gate is the session's own, started apart from the loop
/// (an agent-land run in the background): time-use.conf reads the loop as `jobs`, and
/// live_wait finds the gate only inside this claude's tree (ar-2121). A loop on a gate that has
/// ended never exits, as pgrep -f matches the shell running it: ended (ar-5157). A pattern holds a
/// gate's text or matches it; one that matches the bare text matches every session's gate, so with
/// `cwd` it counts only a process whose cwd is in `cwd`'s checkout, while one with more in it
/// (`'agent-land 2200'`) counts a process of any session.
pub fn watched_gate(tx: &str, gates: &str, cwd: Option<&str>) -> Option<&'static str> {
    let text = fs::read(tx)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())?;
    if !text.contains("pgrep") {
        return None; // most transcripts have no such loop: skip the task reads
    }
    let (mut ps, mut top, mut ended) = (None, None, false);
    for (id, _) in open_tasks(&text) {
        let cmd = bash_command(&text, &id);
        let Some(pat) = cmd.contains("pgrep").then(|| pgrep_pattern(&cmd)).flatten() else {
            continue;
        };
        let re = Ere::new(&pat);
        let ps = ps.get_or_insert_with(ps_args);
        for g in gate_texts(gates) {
            if !pat.contains(g) && !re.is_match(g) {
                continue;
            }
            let own = cwd.filter(|_| re.is_match(g));
            let top = own.map(|c| top.get_or_insert_with(|| toplevel(c)).clone());
            if ps
                .iter()
                .any(|(pid, line)| watched(pid, line, g, &re, top.as_deref()))
            {
                return Some("queue");
            }
            ended = true;
        }
    }
    ended.then_some("ended")
}

/// `cwd`'s checkout root, or `cwd` itself outside one.
pub(super) fn toplevel(cwd: &str) -> String {
    top_of(cwd).unwrap_or_else(|| cwd.to_string())
}

/// The top of the git checkout `cwd` is in, None outside one.
pub(super) fn top_of(cwd: &str) -> Option<String> {
    agent_core::forge::remote::git(cwd, &["rev-parse", "--show-toplevel"])
}

/// True when process `pid` (`line` its args) runs gate text `g` and matches the loop's pattern,
/// and, with `top`, runs inside that checkout. Not counted: a `-c` line and a claude.
fn watched(pid: &str, line: &str, g: &str, re: &Ere, top: Option<&str>) -> bool {
    if line.contains(" -c ") || is_claude(line) {
        return false;
    }
    if !queue_match(line, g) || !re.is_match(line) {
        return false;
    }
    let Some(top) = top else { return true };
    let Ok(at) = fs::read_link(format!("/proc/{pid}/cwd")) else {
        return false;
    };
    format!("{}/", at.to_string_lossy())
        .starts_with(&format!("{}/", top.strip_suffix('/').unwrap_or(top)))
}

/// `hung` when a process under claude `root` is a `tail --pid=N` whose N is one of its own
/// ancestors below the claude (or itself, when bash exec-ed tail in its place), `wait` when one
/// waits on any other pid but the claude's or is an `event_wait`, else nothing. In the hung
/// case the parent waits for tail and tail for the parent, so nothing moves (2026-11-09 agent-51
/// sat 100m in one). A tail on another pid, or an `event_wait`, is the event wait the rules ask for
/// over a sleep loop (ar-5664). Not checked: that the parent is blocked on the
/// tail. No event names a deadlock, so this reads one `ps`.
pub fn self_wait(root: &str) -> Option<&'static str> {
    if root.is_empty()
        || !root.bytes().all(|b| b.is_ascii_digit())
        || root.parse::<u64>().ok()? <= 1
    {
        return None;
    }
    let out =
        stdout_of(Command::new("ps").args(["-e", "-o", "pid=,ppid=,args="])).unwrap_or_default();
    let mut up = HashMap::new();
    let mut args = HashMap::new();
    for l in records(&out) {
        let mut w = l.split_whitespace();
        let (Some(p), Some(pp)) = (w.next(), w.next()) else {
            continue;
        };
        up.insert(p.to_string(), pp.to_string());
        args.insert(p.to_string(), w.map(str::to_string).collect::<Vec<_>>());
    }
    let mut ev = false;
    for (p, a) in &args {
        if !under(&up, p, root) {
            continue;
        }
        match tail_wait(&up, p, a, root) {
            Some(true) => return Some("hung"),
            Some(false) => ev = true,
            None => {}
        }
    }
    ev.then_some("wait")
}

/// Numeric as awk compares a field to a number: a pid above 1.
fn above_one(x: &str) -> bool {
    x.parse::<i64>().is_ok_and(|n| n > 1)
}

/// True when `p`'s parents lead to `root` within 64 steps.
fn under(up: &HashMap<String, String>, p: &str, root: &str) -> bool {
    let mut x = up.get(p).map_or("", String::as_str);
    let mut n = 0;
    while above_one(x) && x != root && up.contains_key(x) && n < 64 {
        x = &up[x];
        n += 1;
    }
    x == root
}

/// True when argv `a` waits on an event outside the session: a `gh event listen`, a `journalctl`
/// that follows, a `systemctl` start, restart, wait or `--wait` (it lives until the unit's job or the unit
/// ends), or a `systemd-run`, which lives only while it waits on its unit (ar-13287).
fn event_wait(a: &[String]) -> bool {
    let Some((cmd, args)) = a.split_first() else {
        return false;
    };
    match cmd.rsplit('/').next().unwrap_or(cmd) {
        // past a global flag: gh -R o/r event listen
        "gh" => args.windows(2).any(|w| w[0] == "event" && w[1] == "listen"),
        "journalctl" => args.iter().any(|x| x == "--follow" || short_follow(x)),
        "systemctl" => args
            .iter()
            .any(|x| ["wait", "--wait", "start", "restart"].contains(&x.as_str())),
        "systemd-run" => true,
        _ => false,
    }
}

/// True when `arg` is a cluster of journalctl's short options with `f` in it (`-f`, `-fu`, `-xef`).
/// The cluster ends at an option that takes a value, whose rest is that value: `-uf` names unit f.
fn short_follow(arg: &str) -> bool {
    let Some(opts) = arg.strip_prefix('-').filter(|o| !o.starts_with('-')) else {
        return false;
    };
    opts.chars()
        .take_while(|c| !"bcDFgiMnopStTuU".contains(*c))
        .any(|c| c == 'f')
}

/// For process `p` with argv `a` under `root`: `Some(true)` for a tail on itself or an ancestor
/// below the claude, `Some(false)` for an event wait (a tail on another pid, an `event_wait`),
/// `None` for any other process.
fn tail_wait(up: &HashMap<String, String>, p: &str, a: &[String], root: &str) -> Option<bool> {
    if event_wait(a) {
        return Some(false);
    }
    if !Ere::new("(^|/)tail$").is_match(a.first()?) {
        return None;
    }
    let mut ev = None;
    for (i, arg) in a.iter().enumerate().skip(1) {
        let w = match arg.strip_prefix("--pid=") {
            Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => n,
            _ if arg == "--pid" && i + 1 < a.len() => &a[i + 1],
            _ => continue,
        };
        if w == root {
            continue;
        }
        let mut x = up.get(p).map_or("", String::as_str);
        if w == p {
            return Some(true);
        }
        while above_one(x) && x != root && up.contains_key(x) {
            if w == x {
                return Some(true);
            }
            x = &up[x];
        }
        ev = Some(false);
    }
    ev
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch, TIME_USE_CONF};

    const GATES: &str = "land-gate.sh|gate-run.sh|line-wait.py --recheck|agent-land";

    #[test]
    fn queue_match_wants_whole_arguments() {
        assert!(queue_match("bash /x/land-gate.sh 12", "land-gate.sh"));
        assert!(queue_match(
            "python3 line-wait.py --repo x --recheck 1",
            "line-wait.py --recheck"
        ));
        assert!(queue_match(
            "python3 line-wait.py --recheck=1 x",
            "line-wait.py --recheck"
        ));
        assert!(!queue_match("tail -f gate-run.sh.log", "gate-run.sh"));
        assert!(!queue_match("vim land-gate.sh x", "land-gate.sh"));
        assert!(!queue_match("bash gate-run.sh.bak", "gate-run.sh"));
        assert!(!queue_match(
            "python3 line-wait.py --repo x",
            "line-wait.py --recheck"
        ));
        assert!(queue_gate("/usr/bin/agent-land 7 --item x", GATES));
        assert!(!queue_gate("bash run.sh", GATES));
        assert!(
            !queue_gate("anything", "a||b"),
            "a blank gate text names no gate"
        );
        assert!(
            !queue_match("bash gate-run.sh", "gate-run.sh"),
            "the last word needs a space or = after it"
        );
        assert!(!queue_match("git log --grep agent-land", "agent-land"));
        assert!(!queue_match("watch -n5 pgrep -f agent-land", "agent-land"));
        assert!(!queue_match(
            "python3 line-wait.py --check",
            "line-wait.py --recheck"
        ));
        assert!(!queue_match(
            "tail -f scripts/test/gate-run.sh",
            "gate-run.sh"
        ));
        assert!(!queue_match("shellcheck land-gate.sh", "land-gate.sh"));
        assert!(!queue_match("ugrep agent-land logs", "agent-land"));
        assert!(queue_match(
            "bash /home/u/.local/bin/agent-land 2421 --item x",
            "agent-land"
        ));
    }

    #[test]
    fn git_checkout_reads_git_past_its_options() {
        assert!(git_checkout("git -c core.x=1 checkout main"));
        assert!(git_checkout("/usr/bin/git -C /w submodule update --init"));
        assert!(git_checkout("git-lfs smudge -- a.png"));
        assert!(!git_checkout("git status"));
        assert!(!git_checkout("git checkoutx"));
    }

    #[test]
    fn wait_procs_drops_claude_and_shell_texts() {
        let procs =
            "1\tclaude --x\n2\t/home/u/.local/bin/claude --resume hi\n3\tbash -c 'land-gate.sh 1'\n\
                     4\tgit -c a=b clone x\n5\tbats tests\n6\t\n";
        let got = wait_procs(procs, "");
        let pids: Vec<&str> = got.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(pids, ["4", "5"]);
        let w = r#"{"procs":[[9,"/w","make test"],"bad",[10,"/w","claude x"]]}"#;
        assert_eq!(
            wait_procs("1\tmake test\n", w),
            [("9".to_string(), "make test".to_string())]
        );
        assert!(
            wait_procs("1\tmake test\n", "{").is_empty(),
            "a bad wait reads no procs"
        );
    }

    #[test]
    fn live_wait_ranks_queue_then_the_conf_then_checkout() {
        let s = Scratch::new("waits-live");
        let conf = s.0.join("time-use.conf");
        write(
            &conf,
            "# kinds\nbuild  cargo build\ntest bats\ngate gh pr checks\n",
        );
        let c = conf.to_str().unwrap();
        let p = |cmds: &[&str]| {
            cmds.iter()
                .enumerate()
                .map(|(i, c)| (i.to_string(), c.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            live_wait(&p(&["bats x", "land-gate.sh 3"]), GATES, c),
            Some("queue")
        );
        assert_eq!(
            live_wait(&p(&["cargo build", "/bin/bash /usr/bin/bats t"]), GATES, c),
            Some("test")
        );
        assert_eq!(
            live_wait(&p(&["timeout 60 nice -n 5 gh pr checks 3"]), GATES, c),
            Some("gate")
        );
        assert_eq!(
            live_wait(&p(&["vim x.bats", "grep bats y"]), GATES, c),
            None
        );
        assert_eq!(
            live_wait(&p(&["batsx", "git clone u"]), GATES, c),
            Some("checkout")
        );
        assert_eq!(live_wait(&p(&["bats"]), GATES, "/nonexistent"), None);
        assert_eq!(live_wait(&[], GATES, c), None);
        let q = p(&["bats", "agent-land 5"]);
        assert_eq!(queue_gates(&q, GATES), vec![&q[1]]);
        // A fleet-sessions gate-run is marked, after a queue gate and before the conf; never a queue
        // gate itself, so the landing ages (qwait) and the pace count's queued() leave it out (ar-11860).
        let m = p(&[
            "/h/.local/bin/fleet-sessions gate-run 6h ssh asus drill",
            "bats t",
        ]);
        assert_eq!(live_wait(&m, GATES, c), Some("marked"));
        assert!(queue_gates(&m, GATES).is_empty());
        let both = p(&["fleet-sessions gate-run 6h x", "agent-land 5"]);
        assert_eq!(live_wait(&both, GATES, c), Some("queue"));
    }

    #[test]
    fn only_argv_fleet_sessions_gate_run_is_marked() {
        // Not a grep, a pager or another verb.
        for cmd in [
            "cat fleet-sessions gate-run",
            "rg gate-run fleet-sessions",
            "fleet-sessions explain gate-run",
            "fleet-sessions-x gate-run 6h x",
            "fleet-sessions gate-runner 6h x",
        ] {
            assert!(!marked_run(cmd), "{cmd}");
        }
        assert!(marked_run("/h/bin/fleet-sessions gate-run 6h x "));
    }

    /// `(pid, argv)` pairs from argv texts, each ending in the space a /proc cmdline read leaves.
    fn argvs(cmds: &[&str]) -> Vec<(String, String)> {
        cmds.iter()
            .enumerate()
            .map(|(i, c)| ((i + 2).to_string(), format!("{c} ")))
            .collect()
    }

    /// live_wait over `cmds` after wait_procs drops a claude and a shell's `-c` line.
    fn wait_of(cmds: &[&str], gates: &str, conf: &str) -> Option<&'static str> {
        let raw: String = argvs(cmds)
            .iter()
            .map(|(p, c)| format!("{p}\t{c}\n"))
            .collect();
        live_wait(&wait_procs(&raw, ""), gates, conf)
    }

    #[test]
    fn a_worker_rows_live_wait_reads_from_the_processes_its_worker_listed() {
        // ar-7461: a worker session read STALLED while its gate ran under a Monitor. A worker's own
        // /proc read: fleet_hosts.bats wp_wait.
        let s = Scratch::new("waits-worker");
        let conf = s.0.join("time-use.conf");
        write(&conf, "gate gate-run.sh\n");
        let c = conf.to_str().unwrap();
        // the cwd names a path on the worker: nothing here is read; `bash gate-run.sh` with no
        // argument after it is the conf's gate, not a queue wait
        let ci =
            r#"{"procs":[[14,60,"bash scripts/test/gate-run.sh"]],"alone":true,"log_min":null}"#;
        assert_eq!(live_wait(&wait_procs("", ci), GATES, c), Some("gate"));
        // negative control: only a claude and a -c line
        let none = r#"{"procs":[[12,5,"claude --x"],[13,9,"zsh -c land-gate.sh"]],"alone":true,"log_min":null}"#;
        assert_eq!(live_wait(&wait_procs("", none), GATES, c), None);
    }

    #[test]
    fn live_wait_reads_the_shipped_conf_lines_at_the_start_of_an_argv() {
        // Each argv as /proc shows it for the stand-ins the bats cases ran. Reads the shipped conf, so
        // dropping a line it names fails here.
        // ar-1846: the human's night run; ar-8686: an arc-pool apply as `python3 <script>`, the way a
        // shebang runs it; ar-5160: the platform's release gate.
        for (argv, want) in [
            ("bash agentctl-playground-night --sha a99a6eb5b", "test"),
            (
                "python3 ansible-playbook playbooks/arc-pool.yml --limit arc-1,arc-2",
                "build",
            ),
            ("bash scripts/preview-gate.sh --no-e2e", "gate"),
        ] {
            assert_eq!(wait_of(&[argv], GATES, TIME_USE_CONF), Some(want), "{argv}");
        }
        // ar-3521, 2026-11-18: the short lines (bats, make test, gh pr view) matched as a substring of
        // any command line, so `vim x.bats` and `grep make test` read as a test run
        for argv in [
            "vim x.bats",
            "grep make test",
            "grep gh pr view",
            "less pytest.log",
            "vim scripts/test/run.sh",
        ] {
            assert_eq!(wait_of(&[argv], GATES, TIME_USE_CONF), None, "{argv}");
        }
        for (argv, want) in [
            ("bats x.bats", "test"),
            ("make test", "test"),
            ("gh pr view 3", "gate"),
            ("/bin/bash scripts/test/run.sh", "test"),
            ("python3 pytest -q", "test"),
            ("node vitest run", "test"),
            ("env gh-run-wait 12 checks", "gate"),
        ] {
            assert_eq!(wait_of(&[argv], GATES, TIME_USE_CONF), Some(want), "{argv}");
        }
    }

    #[test]
    fn a_build_run_waiting_on_the_host_build_lock_reads_build() {
        // ar-12310, 2026-12-30 lab/dotfiles-agent-8: a background build run sat waiting for the host's
        // build turn, its cargo not yet started, and the row read "background shell is not a gate or test".
        let waiting = [
            "/home/u/.local/bin/agent-core build run -- cargo test -p fleet --lib",
            "sleep 60",
        ];
        assert_eq!(wait_of(&waiting[..1], GATES, TIME_USE_CONF), Some("build"));
        // once the turn is taken its cargo test runs below it and reads test, as any test run does
        let running = [waiting[0], "cargo test -p fleet --lib"];
        assert_eq!(wait_of(&running, GATES, TIME_USE_CONF), Some("test"));
        // negative controls: a sleep alone, another agent-core verb, and a read of the binary are no wait
        assert_eq!(wait_of(&waiting[1..], GATES, TIME_USE_CONF), None);
        for argv in [
            "agent-core build why 76",
            "less /home/u/.local/bin/agent-core",
        ] {
            assert_eq!(wait_of(&[argv], GATES, TIME_USE_CONF), None, "{argv}");
        }
    }

    #[test]
    fn live_wait_reads_a_job_below_its_wrappers_and_only_by_a_conf_line() {
        // ar-41, 2026-11-04 agent-29: scripts/test/run.sh under `timeout -k .. | tail | cut` read
        // "background shell is not a gate or test"; agent-36: derive.sh's unity-method.sh. Which
        // processes below the claude are read: probes.rs procs_of_picks_the_checkout_and_the_claude_tree_less_the_pass_and_the_argv_less.
        // ar-2061: unity-method.sh reads build, after a gate and a test.
        let s = Scratch::new("waits-wrapped");
        let conf = s.0.join("time-use.conf");
        let other = s.0.join("other.conf");
        write(
            &conf,
            "gate agent-land\ntest scripts/test/run.sh\nbuild unity-method.sh\n",
        );
        write(&other, "gate agent-land\ntest bats\n");
        let (c, o) = (conf.to_str().unwrap(), other.to_str().unwrap());
        let test = [
            "bash -c timeout -k 5 600 bash scripts/test/run.sh 2>&1 | tail -n 40 | cut -c1-300; :",
            "timeout -k 5 600 bash scripts/test/run.sh",
            "bash scripts/test/run.sh",
            "sleep 60",
            "tail -n 40",
            "cut -c1-300",
        ];
        let build = [
            "bash -c bash derive.sh; :",
            "bash derive.sh",
            "bash scripts/authoring/unity-method.sh RenderCli",
            "sleep 60",
        ];
        assert_eq!(wait_of(&test, GATES, c), Some("test"));
        assert_eq!(wait_of(&build, GATES, c), Some("build"));
        // negative controls: a conf with neither a test nor a build line
        assert_eq!(wait_of(&test, GATES, o), None);
        assert_eq!(wait_of(&build, GATES, o), None);
    }

    #[test]
    fn live_wait_reads_a_session_checkouts_gates() {
        // 2026-11-07 unity-core-playground-agent-30: a gate detached with & left only its until-loop
        // in the transcript, so a Tests run in progress read STALLED. Which processes are the
        // checkout's: probes.rs session_procs_reads_a_real_gate_in_its_checkout.
        let s = Scratch::new("waits-checkout");
        let conf = s.0.join("time-use.conf");
        write(&conf, "gate gate-run.sh\ntest bats\n");
        let c = conf.to_str().unwrap();
        assert_eq!(
            wait_of(&["x bash scripts/test/gate-run.sh"], GATES, c),
            Some("queue")
        );
        // negative controls: the session's own claude (its dispatch prompt names the gate), and a
        // shell that only holds the script text after -c
        assert_eq!(
            wait_of(&["claude bash scripts/test/gate-run.sh"], GATES, c),
            None
        );
        assert_eq!(
            wait_of(&["bash -c sleep 60; : scripts/test/gate-run.sh"], GATES, c),
            None
        );
        // ar-2244, 2026-11-13: a silent agent-land waiting on its checks
        write(&conf, "gate agent-land\n");
        assert_eq!(
            wait_of(&["x bash agent-land 2421 --item x"], GATES, c),
            Some("queue")
        );
        assert_eq!(wait_of(&["claude bash agent-land"], GATES, c), None);
        // ar-2346: a queue gate is queue; a gate the conf names that is not queue-shaped stays a
        // gate, and a queue gate's script without its word (--recheck) is neither
        write(&conf, "gate gh-run-wait\n");
        assert_eq!(
            wait_of(&["bash gh-run-wait 12 checks"], GATES, c),
            Some("gate")
        );
        assert_eq!(
            wait_of(&["x bash scripts/test/land-gate.sh"], GATES, c),
            Some("queue")
        );
        let recheck = ["x bash line-wait.py --recheck"];
        assert_eq!(wait_of(&recheck, GATES, c), Some("queue"));
        // the queue wait does not depend on the conf being readable, and FLEET_QUEUE_GATES replaces the default
        assert_eq!(wait_of(&recheck, GATES, "/nonexistent"), Some("queue"));
        assert_eq!(wait_of(&recheck, "nothing-like-it", c), None);
        assert_eq!(wait_of(&["x bash line-wait.py --check"], GATES, c), None);
    }

    #[test]
    fn pgrep_pattern_reads_the_literal_word() {
        let cases = [
            (
                "until ! pgrep -f 'land-gate.sh 12'; do sleep 2; done",
                Some("land-gate.sh 12"),
            ),
            (
                "while pgrep -fa \"agent-land 7\" >/dev/null; do :; done",
                Some("agent-land 7"),
            ),
            (
                "until ! pgrep -u kb -f land-gate.sh; do :; done",
                Some("land-gate.sh"),
            ),
            ("until ! pgrep -f \"land-gate.sh $PR\"; do :; done", None),
            ("until ! pgrep -f \"$(cat gate.pid)\"; do :; done", None),
            ("sleep 5", None),
        ];
        for (cmd, want) in cases {
            assert_eq!(pgrep_pattern(cmd).as_deref(), want, "{cmd}");
        }
    }

    #[test]
    fn event_wait_reads_a_journal_follow_and_a_systemd_wait() {
        let a = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        for cmd in [
            "journalctl -f",
            "/usr/bin/journalctl --user -u fleet-state.service -n 0 -f",
            "journalctl -fu x.service",
            "journalctl -xef",
            "journalctl --follow --unit=x",
            "systemctl --user start --wait x.service",
            "systemctl is-system-running --wait",
            "systemctl --user wait x.service",
            "/usr/bin/systemctl --user restart x.service",
            "systemd-run --user --wait make",
        ] {
            assert!(event_wait(&a(cmd)), "{cmd}");
        }
        // a read that ends by itself, a unit named f, a command that only names the wait
        for cmd in [
            "journalctl -u x.service -n 50",
            "journalctl -uf",
            "journalctl --file x",
            "systemctl status x.service",
            "systemctl list-units",
            "grep journalctl -f notes",
            "vim journalctl -f",
            "sleep 60",
            "",
        ] {
            assert!(!event_wait(&a(cmd)), "{cmd}");
        }
    }

    #[test]
    fn tail_wait_tells_a_deadlock_from_an_event_wait() {
        let up: HashMap<String, String> = [("10", "5"), ("11", "10"), ("12", "11")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let a = |s: &str| s.split_whitespace().map(str::to_string).collect::<Vec<_>>();
        assert!(under(&up, "12", "5") && !under(&up, "12", "6"));
        assert_eq!(
            tail_wait(&up, "12", &a("tail --pid=11 -f x"), "5"),
            Some(true)
        );
        assert_eq!(
            tail_wait(&up, "12", &a("tail --pid 12 -f x"), "5"),
            Some(true)
        );
        assert_eq!(
            tail_wait(&up, "12", &a("/usr/bin/tail --pid=99 -f x"), "5"),
            Some(false)
        );
        assert_eq!(tail_wait(&up, "12", &a("tail --pid=5 -f x"), "5"), None);
        assert_eq!(
            tail_wait(&up, "12", &a("gh -R o/r event listen"), "5"),
            Some(false)
        );
        assert_eq!(
            tail_wait(&up, "12", &a("gh event listen"), "5"),
            Some(false)
        );
        // ar-13287: a shell following a unit's journal is a wait, not an unclassed shell
        assert_eq!(
            tail_wait(&up, "12", &a("journalctl --user -u x -f"), "5"),
            Some(false)
        );
        assert_eq!(tail_wait(&up, "12", &a("gh pr view 3"), "5"), None);
        assert_eq!(tail_wait(&up, "12", &a("gh event list"), "5"), None);
        // a tail on a shell further up its own tree than its parent is hung, not a wait (ar-2426)
        assert_eq!(
            tail_wait(&up, "12", &a("tail --pid=10 -f x"), "5"),
            Some(true)
        );
        assert_eq!(self_wait("1"), None);
        assert_eq!(self_wait("x"), None);
    }
}
