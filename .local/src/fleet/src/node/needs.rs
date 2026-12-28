//! What this machine lacks, one line per need: the sign-in lines, the lease needs and the tools lease's.
//! Each check is local to this machine or asks one peer, store remote or the cluster, bounded.

use super::{digits, first_line, go, md_hm, ok, pq, uid, Ctx};
use crate::json::{self, Value};
use std::path::Path;

/// The home-k3s calls the singleton lanes make, one of each kind, as "<can-i args>|<who makes it>".
/// home-config grants them to the scoped account (apps/github-runner-exporter/fleet-read-rbac.yaml,
/// apps/binks-api/fleet-read-rbac.yaml, apps/agents/record-rbac.yaml); a call a lane adds gets its
/// grant there and its line here. Only home-k3s: rbw, the cluster login and the prod context stay on the
/// workstation, and the steps that need them (release-state's prod rows) run there.
pub const KUBE_NEEDS: [&str; 10] = [
    "patch endpoints/agents -n agents|agent-web-record points the agents Endpoints at the holder",
    "get services/victoria-metrics:8428 --subresource=proxy -n monitoring|fleet-bench and agent-web read VictoriaMetrics",
    "get services/loki:3100 --subresource=proxy -n monitoring|fleet-state's hub needs reads Loki",
    "get services/github-runner-exporter:9320 --subresource=proxy -n monitoring|schedules-sync reads the runner feed",
    "get cronjobs/cluster-janitor -n cluster-janitor|the Sentinel cluster-janitor-alive watch",
    "get services/binks-api:80 --subresource=proxy -n binks-api|the Sentinel binks metrics watches",
    "get deployments -n binks-api|release-state reads what is deployed",
    "list nodes|the Sentinel node watches",
    "list nodes.metrics.k8s.io|the Sentinel node-memory watch (kubectl top nodes)",
    "list vulnerabilityreports.aquasecurity.github.io -A|the Sentinel trivy-criticals watch",
];

/// The kernel OOM need's opening words: `peers` matches it to drop a kill the fix watermark already answered.
pub(crate) const OOM_NEED: &str = "the kernel OOM-killed in this user slice";

/// The first line of a no-lease marker `publish` writes for a board it cannot read, so it removes only its own.
pub(crate) const BOARD_MARK: &str = "fleet-node: no board read";

fn set(k: &str, default: &str) -> String {
    crate::var_or(k, default)
}

fn nonblank(path: &str) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.chars().any(|c| !c.is_whitespace()))
}

fn nonempty_file(path: &str) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

fn is_exec(path: &str) -> bool {
    agent_core::paths::executable(Path::new(path))
}

/// One line per Claude account with no setup token readable here. A token is an account's only sign-in
/// (claude-acct has no /login), so this asks claude-acct's one reader, which looks in rbw and then in the
/// copy `claude-acct token push` left on this machine.
pub(crate) fn unsigned_accounts(c: &Ctx) -> Vec<String> {
    let accounts = crate::var_or("CLAUDE_ACCT_CONFIG", &c.config("claude-acct/accounts"));
    let Ok(text) = std::fs::read_to_string(&accounts) else {
        return vec![format!(
            "no claude-acct accounts file at {accounts}: stow the dotfiles"
        )];
    };
    let acct = c.bin("claude-acct");
    text.lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|n| !n.starts_with('#'))
        .filter(|n| !ok(&[&acct, "token", n], 0))
        .map(|n| {
            format!(
                "sign in account {n}: from a machine with rbw unlocked, claude-acct token push {}",
                c.me
            )
        })
        .collect()
}

/// This node is not a fleet worker whose inventory leaves codex out: codex runs on the workstation only
/// (the human, 2026-11-19, ask LCLhHi).
fn codex_runs_here(c: &Ctx) -> bool {
    match crate::hosts::roster()
        .into_iter()
        .find(|h| h.at("name").text() == c.me)
    {
        None => true,
        Some(me) => me
            .at("harnesses")
            .items()
            .iter()
            .any(|h| h.text() == "codex"),
    }
}

/// `dir` is the top of its own git checkout.
fn is_repo_root(dir: &str) -> bool {
    if !Path::new(dir).is_dir() {
        return false;
    }
    let top = go(
        &["git", "-C", dir, "rev-parse", "--show-toplevel"],
        0,
        false,
        &[],
    );
    let top = top.out.trim();
    top.is_empty()
        .not_then(|| std::fs::canonicalize(top).ok() == std::fs::canonicalize(dir).ok())
}

trait NotThen {
    fn not_then(self, f: impl FnOnce() -> bool) -> bool;
}
impl NotThen for bool {
    fn not_then(self, f: impl FnOnce() -> bool) -> bool {
        !self && f()
    }
}

/// One line per thing the human still has to do on this node.
pub(crate) fn missing(c: &Ctx) -> Vec<String> {
    let mut v = unsigned_accounts(c);
    let gh = crate::var_or("GH_CONFIG_DIR", &c.under_home(".config/gh"));
    if !nonempty_file(&format!("{gh}/hosts.yml")) {
        v.push("sign in to GitHub: gh auth login".into());
    }
    if !is_repo_root(&c.private) {
        v.push("clone the private overlay: gh repo clone Kblack0610/.dotfiles-private ~/.dotfiles-private, then ~/.dotfiles-private/.local/bin/restore-private-state".into());
    }
    let codex = crate::var_or("CODEX_HOME", &c.under_home(".codex"));
    if codex_runs_here(c) && !nonempty_file(&format!("{codex}/auth.json")) {
        v.push("sign in to codex: codex login".into());
    }
    v
}

/// One line when the public dotfiles is a fleet-agent image's snapshot (no .git, and the image's
/// ~/.fleet-agent-rev, "<commit> <UTC build time>") older than FLEET_IMAGE_MAX_AGE_S. dotfiles-drift skips
/// a tree with no .git, so without this an image peer read current at any age. An image peer's dotfiles is
/// the image's snapshot, so it is as far behind as the image is old. Renovate bumps home-config's
/// fleet_agent_image pin weekly, to a build up to a day old, and the play applies it once that PR merges.
fn image_behind(c: &Ctx) -> Option<String> {
    let stamp = c.under_home(".fleet-agent-rev");
    if Path::new(&format!("{}/.git", c.public)).exists() {
        return None;
    }
    let text = std::fs::read_to_string(&stamp).ok()?;
    let mut w = text.lines().next().unwrap_or("").split_whitespace();
    let (rev, at) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
    let b = at.as_bytes();
    let shaped = b.len() == 16
        && b[8] == b'T'
        && b[15] == b'Z'
        && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit);
    let built = shaped
        .then(|| {
            crate::clock::iso_epoch(&format!(
                "{}-{}-{}T{}:{}:{}Z",
                &at[0..4],
                &at[4..6],
                &at[6..8],
                &at[9..11],
                &at[11..13],
                &at[13..15]
            ))
        })
        .flatten();
    let Some(built) = built else {
        return Some(format!(
            "cannot read the fleet-agent image's build time from {stamp} ('{at}')"
        ));
    };
    // mechanism: the pin's cadence, a week, plus the build's day and two for the merge and the play
    let max = digits(&set("FLEET_IMAGE_MAX_AGE_S", "864000")).unwrap_or(864_000) as i64;
    let age = crate::clock::now() - built;
    (age > max).then(|| {
        format!(
            "{} is the fleet-agent image's snapshot of {}, built {}d ago: bump home-config's fleet_agent_image pin, then re-run the fleet-worker play",
            c.public,
            if rev.is_empty() { "?" } else { rev },
            age / 86400
        )
    })
}

/// One line per stowed dotfiles checkout below origin/main, fetched first (a failed fetch reads the last
/// one). dotfiles-drift owns the comparison, including the grace a merge gets while its pull is in flight.
fn behind(c: &Ctx) -> Vec<String> {
    let mut v: Vec<String> = image_behind(c).into_iter().collect();
    for repo in [&c.public, &c.private] {
        if Path::new(&format!("{repo}/.git")).exists() {
            ok(&["git", "-C", repo, "fetch", "-q", "origin", "main"], 30);
        }
    }
    // --json exits 1 when it finds drift, so its output, not its status, says whether it ran.
    let drift = go(
        &[&c.bin("dotfiles-drift"), "--json"],
        0,
        false,
        &[("DOTFILES", &c.public), ("DOTFILES_PRIVATE", &c.private)],
    );
    let report = json::parse(&drift.out).filter(|d| d.at("findings").truthy());
    let Some(report) = report else {
        v.push("cannot check the dotfiles checkouts: dotfiles-drift --json gave no report".into());
        return v;
    };
    for f in report.at("findings").items() {
        if f.at("type").text() == "BEHIND" {
            let p = if f.at("repo").text() == "public" {
                &c.public
            } else {
                &c.private
            };
            v.push(format!(
                "{p} is behind origin/main ({}): dotfiles-autopull --now {p}",
                f.at("detail").text()
            ));
        }
    }
    v
}

/// One line per fault in each stowed dotfiles checkout's shape, with the command that fixes it. One that
/// fetches only some branches keeps no remote-tracking ref for a pushed agent branch, so `git branch -r
/// --contains` is empty and fleet-shepherd's takeover reads its commits as not pushed and never hands the
/// stalled session over (ar-5157: razer-laptop's `--depth 1` clone fetched only main, and three sessions
/// sat STALLED 9 to 16h on 2026-11-24). A shallow one stops history at its graft, so a merge base past it
/// reads as missing.
fn clone_shape(c: &Ctx) -> Vec<String> {
    let mut v = Vec::new();
    for repo in [&c.public, &c.private] {
        // Not a checkout of its own (missing, or a parent repo's), or no origin to fetch from: what it lacks
        // is another check's line.
        let top = go(
            &["git", "-C", repo, "rev-parse", "--show-toplevel"],
            0,
            false,
            &[],
        );
        let own = std::fs::canonicalize(repo).ok() == std::fs::canonicalize(top.out.trim()).ok()
            && !top.out.trim().is_empty();
        if !Path::new(&format!("{repo}/.git")).exists()
            || !own
            || !ok(&["git", "-C", repo, "remote", "get-url", "origin"], 0)
        {
            continue;
        }
        let q = pq(repo);
        let specs = go(
            &[
                "git",
                "-C",
                repo,
                "config",
                "--get-all",
                "remote.origin.fetch",
            ],
            0,
            false,
            &[],
        );
        let all = specs
            .out
            .lines()
            .any(|l| l.strip_prefix('+').unwrap_or(l) == "refs/heads/*:refs/remotes/origin/*");
        if !all {
            v.push(format!("{repo} fetches only some branches, so a pushed agent branch reads as unpushed: git -C {q} remote set-branches --add origin '*' && git -C {q} fetch origin"));
        }
        let shallow = go(
            &["git", "-C", repo, "rev-parse", "--is-shallow-repository"],
            0,
            false,
            &[],
        );
        if shallow.out.trim() == "true" {
            v.push(format!("{repo} is a shallow clone, so history stops at its graft: git -C {q} fetch --unshallow origin"));
        }
    }
    v
}

/// One line per agent store remote this peer cannot reach the way store-sync and fleet-lease do
/// (store-remote.sh): a holder renews the lease and syncs through both.
fn store_unreachable(c: &Ctx) -> Vec<String> {
    let conf = crate::var_or(
        "CONF",
        &crate::var_or(
            "STORE_SYNC_CONF",
            &c.under_home(".config/agentctl/store.env"),
        ),
    );
    let urls = store_urls(&conf);
    let (primary, backup) = (urls.0.as_str(), urls.1.as_str());
    if primary.is_empty() && backup.is_empty() {
        return vec![format!(
            "no store remotes in {conf}: stow the private overlay"
        )];
    }
    let key = crate::var_or(
        "SSH_KEY",
        &crate::var_or("STORE_SYNC_SSH_KEY", &c.under_home(".ssh/id_agent_sync")),
    );
    let mut v = Vec::new();
    for (name, url) in [("origin", primary), ("backup", backup)] {
        if url.is_empty() {
            v.push(format!("no {name} store remote in {conf}"));
            continue;
        }
        if !store_reach(name, url, &key) {
            v.push(format!(
                "cannot reach the {name} store remote ({url}) the way store-sync does"
            ));
        }
    }
    v
}

/// STORE_PRIMARY_URL and STORE_BACKUP_URL from the store's env file (store-remote's load_conf), empty when
/// it names none or cannot be read.
fn store_urls(conf: &str) -> (String, String) {
    let text = std::fs::read_to_string(conf).unwrap_or_default();
    let get = |k: &str| {
        text.lines()
            .filter_map(|l| l.trim().strip_prefix("export ").or(Some(l.trim())))
            .filter_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .next_back()
            .map(|v| unquote(v.trim()))
            .unwrap_or_default()
    };
    (get("STORE_PRIMARY_URL"), get("STORE_BACKUP_URL"))
}

/// A shell word as `printf %q` or a hand edit writes it: backslash escapes the next character, quotes group.
fn unquote(w: &str) -> String {
    let (mut out, mut q, mut esc) = (String::new(), None, false);
    for ch in w.chars() {
        match (esc, q, ch) {
            (true, _, _) => {
                out.push(ch);
                esc = false;
            }
            (false, None | Some('"'), '\\') => esc = true,
            (false, None, '"' | '\'') => q = Some(ch),
            (false, Some(c), _) if c == ch => q = None,
            _ => out.push(ch),
        }
    }
    out
}

/// `git ls-remote <url> HEAD` the way store-sync's `net` runs it: origin over ssh with the store's deploy
/// key when this machine has one, backup (https) through git's credential helper; bounded by ssh's connect
/// timeout and git's low-speed limit. The shared ssh connection (ControlMaster) is store-sync's speedup
/// and is left out: one call here.
fn store_reach(remote: &str, url: &str, key: &str) -> bool {
    let mut ssh = String::from(
        "ssh -T -o BatchMode=yes -o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new",
    );
    if remote == "origin" && Path::new(key).is_file() {
        ssh.push_str(&format!(" -i '{key}' -o IdentitiesOnly=yes"));
    }
    let sshcmd = format!("core.sshCommand={ssh}");
    let r = go(
        &[
            "git",
            "-c",
            "maintenance.reflog-expire.auto=0",
            "-c",
            "gc.reflogExpire=never",
            "-c",
            "gc.reflogExpireUnreachable=never",
            "-c",
            &sshcmd,
            "-c",
            "http.lowSpeedLimit=1",
            "-c",
            "http.lowSpeedTime=15",
            "ls-remote",
            url,
            "HEAD",
        ],
        0,
        false,
        &[("GIT_TERMINAL_PROMPT", "0")],
    );
    r.code == 0
}

/// The kubeconfig a worker's lanes read: the scoped one when it exists, else the default.
fn kubeconfig(c: &Ctx) -> String {
    let scoped = crate::var_or(
        "FLEET_KUBECONFIG_SCOPED",
        &c.under_home(".config/schedules-sync/kubeconfig"),
    );
    if std::fs::File::open(&scoped).is_ok() {
        scoped
    } else {
        crate::var_or("KUBECONFIG", &c.under_home(".kube/config"))
    }
}

/// One line per home-k3s call above that this peer's kubeconfig may not make, or one line when it cannot
/// ask at all.
fn kube_needs(c: &Ctx) -> Vec<String> {
    if crate::which("kubectl").is_none() {
        return vec!["kubectl is not installed: the singleton lanes read home-k3s with it".into()];
    }
    let kcfg = kubeconfig(c);
    let first = kcfg.split(':').next().unwrap_or("");
    if std::fs::File::open(first).is_err() {
        return vec![format!("no kubeconfig for home-k3s at {kcfg}: the home-config fleet-worker play writes the scoped one")];
    }
    let mut v = Vec::new();
    for need in KUBE_NEEDS {
        let (args, who) = need.split_once('|').unwrap_or((need, ""));
        let mut w = vec![
            "kubectl",
            "--context",
            "home-k3s",
            "--request-timeout=10s",
            "auth",
            "can-i",
        ];
        w.extend(args.split_whitespace());
        // can-i answers yes or no on stdout; a warning (a cluster-scoped kind under a namespaced context,
        // with a blank line after it) or the reason it could not ask goes to stderr, so the two stay apart.
        let r = go(&w, 0, true, &[("KUBECONFIG", &kcfg)]);
        let out = r.out.trim_end_matches('\n');
        if out == "yes" {
            continue;
        }
        if out.starts_with("no") {
            v.push(format!(
                "the kubeconfig at {kcfg} may not {args}: {who} (home-config fleet-read-rbac.yaml)"
            ));
            continue;
        }
        let reason = r
            .err
            .lines()
            .find(|l| !l.starts_with("Warning:") && !l.is_empty())
            .map_or_else(
                || format!("no answer (kubectl exit {})", r.code),
                String::from,
            );
        v.push(format!(
            "cannot ask home-k3s with the kubeconfig at {kcfg}: {reason}"
        ));
        break;
    }
    v
}

/// The board dispatch reads first: a peer whose notes cannot list it fails every dispatch run (hp-victus,
/// 2026-12-02: no ~/.config/notes/config.toml there, so notes saw no project).
fn board() -> String {
    set("FLEET_NODE_BOARD", "agent-runtime")
}

/// One line when notes cannot list the board here. A line that starts "notes took" is a slow read, not a
/// missing board, so `publish` does not step this machine out for it.
pub(crate) fn board_needs(c: &Ctx) -> String {
    // Over ssh, PATH has no ~/.local/bin, where notes installs.
    let notes = crate::which("notes")
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| c.under_home(".local/bin/notes"));
    if !is_exec(&notes) {
        return "notes is not installed: dispatch reads the board with it (install.sh)".into();
    }
    let b = board();
    let r = go(&[&notes, "ptask", &b, "list"], 30, true, &[]);
    match r.code {
        0 => String::new(),
        124 => format!("notes took over 30s to list the {b} board: dispatch reads it each pass"),
        _ => format!(
            "notes cannot read the {b} board here ({}): a missing ~/.config/notes/config.toml is the usual cause, copy it from the lease holder",
            r.err.lines().next().unwrap_or("")
        ),
    }
}

/// What agent-web lacks here: the holder serves it (home-config fleet-worker tasks/peer.yml; oauth.json
/// from tasks/agent-web-token.yml).
fn web_needs(c: &Ctx) -> Vec<String> {
    let mut v = Vec::new();
    // The path its unit runs, not PATH: over ssh, PATH has no ~/.local/bin.
    if !is_exec(&c.under_home(".local/bin/agent-web")) {
        v.push("agent-web is not installed: the home-config fleet-worker play builds it".into());
    }
    if !nonempty_file(&c.under_home(".config/agent-web/oauth.json")) {
        v.push("agent-web has no ~/.config/agent-web/oauth.json: the home-config fleet-worker play writes it from SOPS (--tags fleet-worker)".into());
    }
    if !Path::new(&c.under_home(".config/systemd/user/agent-web.service")).exists()
        || !Path::new(&c.under_home(".config/agent-web/env")).exists()
    {
        v.push("agent-web's unit and env file are not stowed: stow the private overlay".into());
    }
    v
}

/// One line per tool the installer links (`local_rust_tools`) that is not in ~/.local/bin here, and per
/// tracked link into a crate's build that is unbuilt or refuses --version. agent-web is web_needs' (it
/// names more).
fn tool_needs(c: &Ctx) -> Vec<String> {
    let f = c
        .dotfiles
        .join(".local/src/installation_scripts/local-rust-tools.list")
        .display()
        .to_string();
    let Ok(list) = std::fs::read_to_string(&f) else {
        return vec![format!("cannot read the installer's tool list at {f}")];
    };
    let names: Vec<&str> = list
        .split_whitespace()
        .map(|w| w.split(':').next().unwrap_or(""))
        .collect();
    if names.is_empty() {
        return vec![format!(
            "the installer's tool list at {f} names no local Rust tool"
        )];
    }
    let mut v = Vec::new();
    for name in names {
        // dotfiles-autopull's unlinked_tools skips agent-web too
        if name != "agent-web" && !is_exec(&c.under_home(&format!(".local/bin/{name}"))) {
            v.push(format!("{name} is not linked in ~/.local/bin: dotfiles-autopull's next pass builds and links it (link_unlinked), as the installer does (build_local_rust_tools)"));
        }
    }
    // Each crate link (agent-queue, the fleet crate's front): stow links it and autopull builds it.
    // Its --version exits 3 when the build predates the checkout's bash, 78 with no entry.
    for name in crate_links(&c.dotfiles) {
        let bin = c.under_home(&format!(".local/bin/{name}"));
        if !is_exec(&bin) {
            v.push(format!("{name} is not built here, so ~/.local/bin/{name} dangles: dotfiles-autopull builds it (cargo build --release)"));
            continue;
        }
        let r = go(&[&bin, "--version"], 0, true, &[]);
        if r.code != 0 {
            let both = format!("{}{}", r.out, r.err);
            v.push(format!(
                "{name} --version refused: {}",
                both.trim_end_matches('\n').replace('\n', "; ")
            ));
        }
    }
    v
}

/// The names of the links the checkout tracks in .local/bin into a crate's release build (crate-links.sh's
/// crate_links): a link whose text is ../<dir>/target/release/<bin>, built or not.
fn crate_links(dotfiles: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dotfiles.join(".local/bin")) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let t = std::fs::read_link(e.path()).ok()?.display().to_string();
            let inside = t.strip_prefix("../")?;
            let ok = !t.starts_with("../../")
                && inside
                    .split_once("/target/release/")
                    .is_some_and(|(d, b)| !d.is_empty() && !b.is_empty());
            ok.then(|| e.file_name().to_string_lossy().into_owned())
        })
        .collect();
    v.sort();
    v
}

/// One line when Sentinel's dead-man URL file is missing or blank here: with it, a dead Sentinel on the
/// holder pages; without it nothing watches Sentinel (watch-companion-loop status says OFF).
fn deadman_needs(c: &Ctx) -> Option<String> {
    let f = crate::var_or(
        "SENTINEL_DEADMAN_URL_FILE",
        &c.config("sentinel/deadman-url"),
    );
    (!nonblank(&f)).then(|| format!("no Sentinel dead-man URL in {f}: nothing would page if Sentinel died here (home-config fleet-worker play, from SOPS)"))
}

/// One line per tool a live Sentinel watch runs here (one without `lease: tools`) that this machine lacks,
/// or one when the watches are not here: a lease home runs the holder's watches, which reach it through
/// the agent store. sentinel-manifest owns the manifests; it prints "<tool> TAB <watch>,<watch>" and
/// exits 3 when the watches directory does not exist.
fn watch_needs(c: &Ctx) -> Vec<String> {
    // Bounded like forgejo-token in file_needs: a wedged parse must not hold publish.
    let r = go(&[&c.bin("sentinel-manifest"), "runs-here"], 30, true, &[]);
    let why = first_line(&r.err, 200);
    match r.code {
        0 => {}
        3 => return vec![format!("the Sentinel watches are not here ({why}): the agent store has not synced them, and the holder runs them all")],
        124 => return vec!["sentinel-manifest runs-here took over 30s here, so the watches it would run are unread".into()],
        _ => return vec![format!("cannot read the Sentinel watches here: {why}")],
    }
    r.out
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(t, _)| !t.is_empty())
        .map(|(tool, watches)| format!("{tool} is not in ~/.local/bin, and the Sentinel watches {} run it here: stow the dotfiles, or mark each watch lease: tools", watches.replace(',', ", ")))
        .collect()
}

/// One line when this machine's total memory is under the floor. Total, not MemAvailable: the holder
/// carries the sessions, so its available memory falls with the load the lease is meant to carry, and a
/// gate on it would hand the lease away from the busy holder and back again. A home with no roster row
/// readable keeps the session floor, so an unknown home fails safe.
/// Memory a lease home has in all, in MiB: agent-web's cap (its own phase), about 2 GiB for Sentinel,
/// dispatch and the lane runners, and the sessions its measured memory room leaves it (fleet-dispatch
/// holder_room). A starting value, re-derived with agent-web's cap.
/// mechanism: a size derived from what the holder runs, to be re-derived with agent-web's cap, not an operator choice
/// The floor for a home whose roster row says fleet_place: false (ctl-hel1): no sessions are placed
/// there, so it needs agent-web's cap (MemoryMax=5G in its unit) and about 2 GiB for Sentinel, dispatch
/// and the lane runners. holder_room still measures, so a holder this size starts no session of its own.
/// mechanism: agent-web's cap plus the lanes, re-derived with that cap, not an operator choice
fn memory_needs(c: &Ctx) -> Option<String> {
    let mut var = "FLEET_READY_MEM_FLOOR_MB";
    let mut floor = set(var, "16384");
    let mut need = "agent-web, the singleton lanes and the sessions";
    let me = crate::hosts::roster()
        .into_iter()
        .find(|h| h.at("name").text() == c.me);
    if me.is_some_and(|m| *m.at("place") == Value::Bool(false)) {
        var = "FLEET_READY_NOPLACE_MEM_FLOOR_MB";
        floor = set(var, "7168");
        need = "agent-web and the singleton lanes (fleet_place: false, no sessions)";
    }
    let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|r| r.split_whitespace().next())
        .and_then(digits)?;
    let Some(f) = digits(&floor) else {
        return Some(format!("{var} is '{floor}', not a number of MiB"));
    };
    (kb < f * 1024).then(|| {
        format!(
            "this machine has {} MiB of memory, under the {floor} MiB {need} need ({var})",
            kb / 1024
        )
    })
}

/// "<count> <newest epoch>" of the kernel OOM kills at this user's slice's own MemoryMax in the last
/// FLEET_READY_OOM_WINDOW_S: None when there are none or the kernel log cannot be read here; Err when the
/// window is not a number. A kill in a unit with its own cap (agent-web) is that unit's, not the slice's.
/// FLEET_NODE_KLOG names a file of kernel lines in journalctl's short-unix form, read in place of journalctl -k (tests).
pub(crate) fn oom_kills() -> Result<Option<(u64, i64)>, ()> {
    // measured: razer-laptop, 2026-12-12 to 12-16: 21 kills at its 20 GiB slice, 16 of them on 12-14 and 1 on 12-16; a day with none is a slice that fits its load again
    // mechanism: a window read off the kills, re-measured when a home's kills are, not an operator choice
    let window = digits(&set("FLEET_READY_OOM_WINDOW_S", "86400")).ok_or(())? as i64;
    let since = crate::clock::now() - window;
    let log = match crate::env_set("FLEET_NODE_KLOG") {
        Some(f) => match std::fs::read_to_string(f) {
            Ok(t) => t,
            Err(_) => return Ok(None),
        },
        None => {
            // A day of kernel log is megabytes of firewall lines on a home (1.7 MB on the workstation, 2026-12-17): keep the kills.
            let at = format!("@{since}");
            let r = go(
                &[
                    "journalctl",
                    "-k",
                    "-q",
                    "--no-pager",
                    "-o",
                    "short-unix",
                    "--since",
                    &at,
                ],
                30,
                false,
                &[],
            );
            if r.code != 0 {
                return Ok(None);
            }
            r.out
        }
    };
    let cg = format!("oom_memcg=/user.slice/user-{}.slice,", uid());
    let (mut n, mut t) = (0u64, 0i64);
    for l in log
        .lines()
        .filter(|l| l.contains("oom-kill:constraint") && l.contains(&cg))
    {
        let ts = l
            .split_whitespace()
            .next()
            .and_then(|w| w.parse::<f64>().ok())
            .unwrap_or(0.0);
        if ts >= since as f64 {
            n += 1;
            t = t.max(ts as i64);
        }
    }
    Ok((n > 0).then_some((n, t)))
}

/// One line per way this user's slice starves what runs in it: a kernel OOM kill at the slice's own
/// MemoryMax in the last FLEET_READY_OOM_WINDOW_S (oom_kills), and shared memory over FLEET_READY_SHMEM_MAX_PCT
/// of that MemoryMax. razer-laptop, 2026-12-11 to 12-17: 21 kills at its 20 GiB slice took tmux servers,
/// fleet-bench and schedules-sync while leaked /tmp files held 8 to 10.6 GiB of it, tmpfs cannot swap out,
/// and nothing said so (ar-10135). No slice, no MemoryMax, or a kernel log this user cannot read (a
/// fleet-agent container, a host without systemd-journal access) is unknown, never a need.
fn slice_needs() -> Vec<String> {
    let mut v = Vec::new();
    let window = set("FLEET_READY_OOM_WINDOW_S", "86400");
    match oom_kills() {
        Err(()) => v.push(format!("FLEET_READY_OOM_WINDOW_S is '{window}', not a number of seconds")),
        Ok(Some((n, t))) => v.push(format!("{OOM_NEED} {n} time(s) in the last {} h, the newest at {}: what runs here dies at its MemoryMax (journalctl -k -g oom_memcg names what died; memory.stat what held the slice)", digits(&window).unwrap_or(0) / 3600, md_hm(t))),
        Ok(None) => {}
    }
    let cgroup = set("FLEET_NODE_CGROUP", "/sys/fs/cgroup");
    let slice = format!("{cgroup}/user.slice/user-{}.slice", uid());
    let Some(max) = std::fs::read_to_string(format!("{slice}/memory.max"))
        .ok()
        .and_then(|t| digits(t.lines().next().unwrap_or("")))
        .filter(|m| *m > 0)
    else {
        return v;
    };
    let Some(shmem) = std::fs::read_to_string(format!("{slice}/memory.stat"))
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("shmem ").map(String::from))
        })
        .and_then(|s| digits(s.trim()))
    else {
        return v;
    };
    // measured: razer-laptop's 20 GiB slice held 1.1 GiB (5.5%) with /tmp clean on 2026-12-17; its OOM kills began at 8.1 GiB (40%) on 12-14
    // mechanism: a share between a clean slice and the one that was killed, re-measured with them, not an operator choice
    let pct_text = set("FLEET_READY_SHMEM_MAX_PCT", "10");
    let Some(pct) = digits(&pct_text) else {
        v.push(format!(
            "FLEET_READY_SHMEM_MAX_PCT is '{pct_text}', not a percent"
        ));
        return v;
    };
    if u128::from(shmem) * 100 > u128::from(max) * u128::from(pct) {
        let gib = f64::from(1u32 << 30);
        v.push(format!(
            "shared memory (tmpfs /tmp, /dev/shm) holds {:.1} GiB, {}% of this user slice's {:.1} GiB MemoryMax, over FLEET_READY_SHMEM_MAX_PCT ({pct}): tmpfs never swaps out, so it starves the sessions and lanes; du -xsh /tmp/* finds the leak",
            shmem as f64 / gib,
            (shmem as f64 * 100.0 / max as f64) as u64,
            max as f64 / gib
        ));
    }
    v
}

/// One line when project `p` has no git checkout at its project-map path (project_checkout_missing).
fn no_checkout(reg: Option<&project_map::Registry>, p: &str, why: &str) -> Option<String> {
    let d = reg
        .map(|r| crate::release_state::scope::repo_path(r, p))
        .unwrap_or_default();
    if !d.is_empty() && Path::new(&d).join(".git").exists() {
        return None;
    }
    if d.is_empty() {
        return Some(format!(
            "{p}: project-map names no checkout for it{why} (paths in project-map.json)"
        ));
    }
    let repo = reg.map_or_else(
        || p.to_string(),
        |r| crate::release_state::scope::repo_name(r, p),
    );
    Some(format!(
        "{p}: no git checkout at {d}{why}: clone {repo} there"
    ))
}

/// One line per project-map repo (every `paths` value) and per project the release-window lane cuts
/// (agentctl-release-cut's config) with no git checkout at the path project-map names for it
/// (project_checkout_missing, project-name.sh), a client's project apart unless release-window cuts it (its
/// checkout is on the client's machine). A repo added to the map later would otherwise go missing unseen;
/// for a cut project release-cut cannot find its forge and wave-wave-roll cannot read its tags. ctl-hel1 held
/// the lease with no playground clone, release-cut FAILED every pass, and v0.6.0 was never cut (2026-12-17,
/// ar-10536). project-name.sh owns the path; it runs in its own bash so its functions stay out of this one.
fn checkout_needs(c: &Ctx) -> Vec<String> {
    let conf = crate::var_or(
        "RELEASE_CUT_CONF",
        &c.under_home(".config/release-cut/projects.json"),
    );
    let mut v = Vec::new();
    let cut = std::fs::read_to_string(&conf)
        .ok()
        .and_then(|t| json::parse(&t));
    if std::fs::File::open(&conf).is_err() {
        v.push(format!("no release-cut config at {conf}, so release-window cuts nothing here: stow the dotfiles"));
    }
    let reg = project_map::Registry::load();
    let mut projects: Vec<String> = Vec::new();
    match &reg {
        Some(r) => projects.extend(
            r.path_projects()
                .into_iter()
                .filter(|p| r.tracker(p).is_none_or(|t| !t.contains_key("client"))),
        ),
        None => v.push(format!(
            "no readable project map at {}, so no project-map checkout was checked: stow the private overlay",
            project_map::map_path().display()
        )),
    }
    let cuts: Vec<&str> = cut.as_ref().map_or(Vec::new(), |j| {
        j.entries()
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| !k.starts_with('_'))
            .collect()
    });
    projects.extend(cuts.iter().map(|k| k.to_string()));
    projects.sort();
    projects.dedup();
    for p in projects.into_iter().filter(|p| !p.is_empty()) {
        let why = if cuts.contains(&p.as_str()) {
            ", so release-window cannot cut it or read its tags here"
        } else {
            ""
        };
        v.extend(no_checkout(reg.as_ref(), &p, why));
    }
    v
}

/// What the holder runs, read from its owners rather than listed here (ar-7433): razer-laptop passed a
/// hand-written list and held `fleet` without kblab and timebox linked, the Sentinel dead-man URL, and the
/// memory for agent-web beside 15 session units.
fn owner_needs(c: &Ctx) -> Vec<String> {
    let mut v = tool_needs(c);
    v.extend(deadman_needs(c));
    v.extend(watch_needs(c));
    v.extend(memory_needs(c));
    v.extend(slice_needs());
    v.extend(super::cpu::cpu_needs(c));
    v.extend(checkout_needs(c));
    v
}

/// "<path>" and "<who reads it>" per key file a fleet-lease lane reads, the path asked of that reader so no
/// second list of paths lives here; an empty path and the line when a reader cannot say. Over ssh, PATH has
/// no ~/.local/bin, where model-lane, agent-usage and the CLIs they call are stowed, so each runs with that
/// dir first.
pub(crate) fn lease_files(c: &Ctx) -> Vec<(String, String)> {
    let path = format!("{}:{}", c.under_home(".local/bin"), crate::var("PATH"));
    let env = [("PATH", path.as_str())];
    let ask = |tool: &str, args: &[&str]| -> (String, String) {
        let found = std::env::split_paths(&path)
            .map(|d| d.join(tool))
            .find(|p| agent_core::paths::executable(p))
            .map_or_else(
                || c.under_home(&format!(".local/bin/{tool}")),
                |p| p.display().to_string(),
            );
        let mut w = vec![found.as_str()];
        w.extend_from_slice(args);
        let r = go(&w, 0, false, &env);
        (
            found,
            if r.code == 0 {
                r.out.trim_end_matches('\n').to_string()
            } else {
                String::new()
            },
        )
    };
    let mut v = Vec::new();
    let (ml, p) = ask("model-lane", &["key-file"]);
    v.push(if p.is_empty() {
        (String::new(), format!("model-lane cannot say where its gateway key is ({ml} key-file): stow the private overlay at main"))
    } else {
        (p, "model-lane classify reads it, and without it classify exits 3 and every dispatch starts on Opus, unrated".into())
    });
    let harn = c.under_home(".config/agentctl/harnesses.json");
    let reader = std::fs::read_to_string(&harn)
        .ok()
        .and_then(|t| json::parse(&t))
        .and_then(|d| {
            d.dig(&["gateway", "reader_key_file"])
                .as_str()
                .map(String::from)
        });
    v.push(match reader {
        Some(p) => (
            match p.strip_prefix('~') {
                Some(rest) => format!("{}{rest}", c.home),
                None => p,
            },
            "session-outcomes and claude-acct read gateway spend with it, and without it no gateway cost is recorded".into(),
        ),
        None => (String::new(), format!("{harn} names no gateway.reader_key_file: stow the private overlay")),
    });
    let (au, p) = ask("agent-usage", &["langfuse", "--key-file"]);
    v.push(if p.is_empty() {
        (String::new(), format!("agent-usage cannot say where its Langfuse key is ({au} langfuse --key-file): stow the private overlay at main"))
    } else {
        (p, "agent-usage langfuse and session-outcomes read Langfuse with it, and without it the token-usage snapshot has no langfuse section (gateway-errors trips) and no session scores are pushed".into())
    });
    v
}

/// One line per key file above that is missing or empty, and one when forgejo-token finds no token (it
/// reads FORGEJO_TOKEN, a worker's file, then rbw, so a file check would read the workstation as lacking one).
fn file_needs(c: &Ctx) -> Vec<String> {
    let mut v: Vec<String> = lease_files(c)
        .into_iter()
        .filter_map(|(path, who)| {
            if path.is_empty() {
                Some(who)
            } else if nonblank(&path) {
                None
            } else {
                Some(format!("{path} is missing, unreadable or blank: {who}. Copy it from the workstation at the same path, mode 600 (fleet-node files lists each)"))
            }
        })
        .collect();
    if !ok(&[&c.bin("forgejo-token")], 30) {
        v.push("forgejo-token finds no Forgejo token: schedules-sync and the PR scans read Forgejo with it (a worker's is written by home-config role fleet-worker, the workstation's is in rbw)".into());
    }
    v
}

/// One line per other lease home (fleet-lease homes) or placed worker (roster fleet_place) this machine
/// cannot reach over ssh by a fault on its side: a refused login, an unknown host key, or a roster address
/// it does not resolve. Holding the lease, it reads every machine's sessions and places and reaps on every
/// placed worker over ssh, so one it cannot reach counts none of its sessions (hp-victus, 2026-12-02: 3 of
/// 34), takes no work, and its live items read as lost (ctl-hel1 and the workstation's house-only .lan
/// name, 2026-12-17). A machine that is down or slow is no need: every home sees it alike, so it must not
/// make every home unready at once. A worker placed nowhere is not dialed. Readiness never moves the lease:
/// it stays where the human pinned it (fleet-lease pin).
fn peer_reach(c: &Ctx) -> Vec<String> {
    let placed: Vec<String> = crate::hosts::roster()
        .iter()
        .filter(|h| h.at("place").truthy())
        .map(|h| h.at("name").text())
        .collect();
    let mut names = lease_homes(c);
    names.extend(placed.iter().cloned());
    let mut seen = Vec::new();
    let mut v = Vec::new();
    let group = crate::hosts::Cfg::from_env().group;
    for h in names {
        if seen.contains(&h) {
            continue;
        }
        seen.push(h.clone());
        if h == c.me {
            continue;
        }
        // fleet-host-run bounds the connect (FLEET_SSH_TIMEOUT); only a fault on this side is named.
        let r = go(&[&crate::hosts::host_run(), &h, "true"], 0, true, &[]);
        if r.code != crate::hosts::SSH_LOST {
            continue;
        }
        let both = format!("{}{}", r.out, r.err);
        let (why, ours) = crate::hosts::ssh_why(&h, &both, &group, crate::hosts::agent_state);
        if !ours {
            continue;
        }
        v.push(if placed.contains(&h) {
            format!("{why}, so holding the lease this machine places nothing there and counts none of its sessions")
        } else {
            format!("{why}, so its sessions go uncounted here")
        });
    }
    v
}

/// `fleet-lease homes`, one name a line.
pub(crate) fn lease_homes(c: &Ctx) -> Vec<String> {
    go(&[&c.lease, "homes"], 0, false, &[])
        .out
        .split_whitespace()
        .map(String::from)
        .collect()
}

/// Every line `fleet-node ready` prints. `publish` passes the board line it already read (`Some`, empty
/// for none), so its marker and its record come from one read.
pub(crate) fn lease_needs(c: &Ctx, board_line: Option<&str>) -> Vec<String> {
    let b = board_line.map_or_else(|| board_needs(c), String::from);
    let mut v: Vec<String> = Some(b).filter(|b| !b.is_empty()).into_iter().collect();
    v.extend(missing(c));
    v.extend(behind(c));
    v.extend(clone_shape(c));
    v.extend(store_unreachable(c));
    v.extend(kube_needs(c));
    v.extend(web_needs(c));
    v.extend(owner_needs(c));
    v.extend(peer_reach(c));
    v.extend(file_needs(c));
    v
}

/// One line per thing this machine lacks to take the tools lease. Local reads only: the renewer asks it each
/// minute (fleet-lease), so nothing here may touch the network. The admin cluster contexts the tools lanes
/// read (release-state's prod rows, the deploy checks) are one a line in a file the private overlay stows;
/// with none, home-k3s alone. A fleet worker holds only the scoped home-k3s account, in its own file
/// (fleet-kubeconfig.sh), so it never has these in the default kubeconfig. The mounts a `lease: tools`
/// Sentinel watch reads are one a line in a file the private overlay may stow, none without it: a watch
/// that reads a mount names it there, or a worker without it takes the lease and reads the watch as TRIP,
/// as razer-laptop did for 13 days on the private NAS share (ar-7448).
pub(crate) fn tools_needs(c: &Ctx) -> Vec<String> {
    let mut v = Vec::new();
    if crate::which("rbw").is_none() {
        v.push("rbw is not installed: the tools lanes (comms, release-state) read their secrets with it".into());
    } else if !ok(&["rbw", "unlocked"], 0) {
        v.push("rbw is locked: rbw unlock".into());
    }
    let codex = crate::var_or("CODEX_HOME", &c.under_home(".codex"));
    if !nonempty_file(&format!("{codex}/auth.json")) {
        v.push("sign in to codex: codex login (knowledge-engine runs it)".into());
    }
    let ansible = set("FLEET_TOOLS_ANSIBLE", "ansible-playbook");
    if crate::which(&ansible).is_none() {
        v.push("ansible-playbook is not installed: lfs-store runs home-config's play with it, from the workstation's LFS store".into());
    }
    let age = crate::var_or(
        "SOPS_AGE_KEY_FILE",
        &c.under_home(".config/sops/age/keys.txt"),
    );
    if std::fs::File::open(&age).is_err() {
        v.push(format!("the sops age key is missing at {age} (nightly-sync decrypts the mem0 key with it): home-config docs/host-access.md"));
    }
    v.extend(context_needs(c));
    v.extend(mount_needs(c));
    v
}

/// The non-blank, non-comment lines of the file a setting names (default under the agent config).
fn listed(c: &Ctx, var: &str, file: &str) -> Vec<String> {
    std::fs::read_to_string(crate::var_or(var, &c.config(file)))
        .map(|t| {
            t.lines()
                .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// One line per kubeconfig context the tools lanes call that this kubeconfig lacks.
fn context_needs(c: &Ctx) -> Vec<String> {
    let kube = crate::var_or("KUBECONFIG", &c.under_home(".kube/config"));
    let have = go(
        &["kubectl", "config", "get-contexts", "-o", "name"],
        0,
        false,
        &[("KUBECONFIG", &kube)],
    );
    let have: Vec<&str> = if have.code == 0 {
        have.out.lines().collect()
    } else {
        Vec::new()
    };
    let mut contexts = listed(c, "FLEET_TOOLS_CONTEXTS_FILE", "fleet/tools-contexts");
    if contexts.is_empty() {
        contexts.push("home-k3s".into());
    }
    contexts
        .iter()
        .filter(|x| !have.contains(&x.as_str()))
        .map(|ctx| format!("no admin kubeconfig context {ctx} in {kube}: home-config docs/host-access.md, Cluster admin from another machine"))
        .collect()
}

/// One line per mount a `lease: tools` watch reads that is not mounted here.
fn mount_needs(c: &Ctx) -> Vec<String> {
    let mounts = listed(c, "FLEET_TOOLS_MOUNTS_FILE", "fleet/tools-mounts");
    let mounts_file = crate::var_or("FLEET_TOOLS_MOUNTS_FILE", &c.config("fleet/tools-mounts"));
    if mounts.is_empty() {
        return Vec::new();
    }
    if crate::which("findmnt").is_none() {
        return vec![format!(
            "findmnt is not installed, so the tools mounts in {mounts_file} cannot be checked"
        )];
    }
    // findmnt reads the mount table only, so an autofs mount counts without being woken over the network.
    mounts
        .iter()
        .filter(|m| !ok(&["findmnt", "-rn", "--mountpoint", m], 0))
        .map(|m| {
            let esc = go(&["systemd-escape", "-p", "--suffix=automount", m], 0, false, &[]);
            let unit = if esc.code == 0 && !esc.out.trim().is_empty() { esc.out.trim().to_string() } else { m.clone() };
            format!("{m} is not mounted (a lease: tools watch reads it): on the workstation it is the {unit} unit")
        })
        .collect()
}
