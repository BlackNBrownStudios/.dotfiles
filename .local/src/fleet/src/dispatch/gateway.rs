//! The launch line of a start on any harness but claude: claude-lazer, opencode, agy, codex and a
//! cloud session, each refused before anything starts when the item, its room or its sandbox does not
//! hold. No default model: on this lane the pairing is the experiment, and the map is what stops
//! `--model opus` on claude-lazer, which pins every slot to Sonnet, from mislabelling the run. A pane
//! inherits its tmux server's environment, so each line drops the master key.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table), under the settings
//! trainee.sh exports (trainee_store):
//! gateway-launch --cwd D --harness H --model M [--host W] [--account A] [--direct PAIR] [--brief T]   the launch (claude_start.rs Launch::print) of the item on stdin on H; exit 2 refuses, 1 for the room or the sandbox, said (start.sh)

use super::claude_start::{self, refuse, Launch};
use super::op::{item, Ops};
use super::routing::Router;
use super::{key_text, ladder, launch, ready, sys};
use crate::acct::park::text::account_env;
use crate::ask::sys::{run, Opt};
use crate::sandbox;
use agent_core::conf::shell_quote as q;
use agent_core::forge::remote;
use fleet_base::call::{need, Call};
use fleet_base::clock;
use fleet_base::json::Value;
use fleet_store::queue::planscan::{expand_home, realpath_m};
use std::path::Path;

// Keep a failed resume readable after its pane process exits. Set this outside the jail.
const AGY_PANE: &str = r#"tmux set-option -p -t "$TMUX_PANE" remain-on-exit failed"#;

// A replay must refuse a missing login before the TUI opens its sign-in prompt.
const AGY_VIEWER: &str = r#"timeout "$1" agy login --status >/dev/null
rc=$?
if [ "$rc" -eq 124 ]; then
  printf 'agy viewer: login status timed out after %ss\n' "$1" >&2
  exit "$rc"
fi
if [ "$rc" -ne 0 ]; then
  printf 'agy viewer: login status failed (rc %s); sign in with agy login\n' "$rc" >&2
  exit "$rc"
fi
if [ -n "$2" ]; then
  set -- --conversation "$2"
else
  set --
fi
exec agy --settings "$(jq -nc --arg d "$PWD" '{trustedWorkspaces: [$d]}')" "$@"
"#;

/// Whether the harness's runs go through the LiteLLM gateway; codex, claude-cloud and claude do not.
pub(super) fn spends_gateway(map: &Value, h: &str) -> bool {
    matches!(
        ladder::launcher_of(map, h).as_str(),
        "opencode" | "claude-lazer"
    )
}

/// Whether `cwd` is that checkout or the root of one of its git worktrees, so a start (cwd is the
/// repo, wt new cuts the worktree) and a resume (cwd is the worktree the run left) pass the same
/// check. A subdirectory, another repo and an unreadable path do not; nor does an empty path (an
/// unmapped project). The probes drop an inherited GIT_DIR so -C is what they answer for.
fn in_repo_dir(cwd: &str, repo: &str) -> bool {
    if cwd.is_empty() || repo.is_empty() {
        return false;
    }
    let (c, r) = (realpath_m(cwd), realpath_m(repo));
    if c == r {
        return true;
    }
    let ask = |dir: &str, words: &[&str]| {
        let env = [
            "env",
            "-u",
            "GIT_DIR",
            "-u",
            "GIT_WORK_TREE",
            "-u",
            "GIT_COMMON_DIR",
        ];
        let argv = [&env[..], &["git", "-C", dir, "rev-parse"], words].concat();
        let a = sys::read(&argv, None);
        a.ok().then(|| realpath_m(&a.out))
    };
    let common = ["--path-format=absolute", "--git-common-dir"];
    ask(cwd, &["--show-toplevel"]) == Some(c)
        && ask(cwd, &common).is_some_and(|d| ask(repo, &common) == Some(d))
}

/// A sandboxed run's shell pieces. The jail is the cleared env plus the run's tmp for srt's sockets
/// (TMPDIR) and for the child, which srt hands CLAUDE_CODE_TMPDIR as its TMPDIR (else /tmp/claude,
/// masked here); srt runs on this run's settings. The run and its replay go inside them.
struct Jail {
    env: String,
    srt: String,
    settings: String,
}

impl Jail {
    fn new(run: &str, sid: &str) -> Jail {
        let tmp = q(&format!("{run}/tmp"));
        let settings = format!("{run}/srt-{sid}.json");
        Jail {
            env: format!(
                "{} TMPDIR={tmp} CLAUDE_CODE_TMPDIR={tmp}",
                sandbox::env_clear()
            ),
            srt: format!("srt --settings {} --", q(&settings)),
            settings,
        }
    }
}

/// One start on harness `h`.
struct Start<'a> {
    router: &'a Router,
    it: &'a Value,
    h: &'a str,
    model: &'a str,
    slug: String,
    /// The id the map gives the model.
    id: String,
    cwd: &'a str,
    host: &'a str,
    /// The pair model-lane promoted for the item's class, whose run lands its own diff; else empty.
    direct: &'a str,
    brief: &'a str,
    account: Option<&'a str>,
}

impl Start<'_> {
    fn text(&self, key: &str) -> String {
        self.router.sources.text(self.h, key)
    }

    /// The head of every headless run's program (codex, opencode, agy): the run is in an
    /// agent-<project>-<item>-<pid>.scope, as a claude run is (claude-acct run), so an OOM kill is
    /// logged under the item, which reap reads (hostlive.rs). It goes after the line's env assignments
    /// and `env -u` drops, so AGENT_QUEUE_ITEM names the scope (ar-11293). claude-lazer's scope is the
    /// one its telemetry_env prefix opens.
    fn run_head(&self) -> String {
        format!("claude-acct scope timeout {}m", self.text("timeout_min"))
    }

    fn pair(&self) -> String {
        q(&format!("{}:{}", self.h, self.model))
    }

    fn plan_item(&self) -> bool {
        self.it.at("mode").as_str() == Some("plan")
    }

    /// A harness with a project allowlist is public-only: an opencode run under its own config_dir, or
    /// an agy run in a lane sandbox that masks all of ~/ (agy has no switch for its global rules), each
    /// in its own lane sandbox, in the item's own repo or a worktree of it, so a hand --cwd cannot take
    /// it elsewhere. Without the sandbox its shell could read every private path and the pane env.
    fn project_refusal(&self, launcher: &str) -> Option<String> {
        let (h, project) = (self.h, key_text(self.it, "project"));
        // The backstop to the route: a hand --harness start reaches here without it.
        if let Some(why) = self.router.sources.project_why(h, &project) {
            return Some(format!("{h} refuses {}: {why}", self.slug));
        }
        self.router.sources.entry(h).get("projects")?;
        let own = match launcher {
            "opencode" => !self.text("config_dir").is_empty(),
            "agy" => sandbox::masks_home(&self.text("sandbox")),
            _ => false,
        };
        if !own {
            return Some(format!("{h} has a projects allowlist, so it must be an opencode harness with a config_dir, or an agy one whose lane sandbox masks ~/, or its run would load the private rules"));
        }
        if !in_repo_dir(self.cwd, &self.router.gate.repo_path(&project)) {
            return Some(format!(
                "{h} runs only in {project}'s own repo, not {}",
                self.cwd
            ));
        }
        self.text("sandbox").is_empty().then(|| format!("{h} has a projects allowlist, so it must name a lane sandbox (sandbox:), or its shell could read the private paths and the pane env"))
    }

    /// claude-acct's verdict on the source the harness spends, asked of the model's own route; a cloud
    /// session spends a Claude account, picked at launch, so it asks for any account with room.
    fn no_room(&self, launcher: &str) -> Option<(i32, String)> {
        let h = self.h;
        if launcher == "claude-cloud" {
            let rows = claude_start::rooms();
            return (*rows.at("pick") == Value::Null)
                .then(|| (1, format!("{h} has no room: {}", key_text(&rows, "why"))));
        }
        let src = self.text("source");
        if src.is_empty() {
            let f = &self.router.sources.file;
            return Some((2, format!("harness {h} has no source in {f}")));
        }
        let route = launch::route(&self.router.sources.map, h, self.model);
        let r = sys::acct(&["room", "--source", &src, "--model", &route]);
        (!r.ok()).then(|| {
            let left = format!("{}{}", r.out, r.err);
            let left = left.trim_end_matches('\n');
            (1, format!("{h} has no room: {left}"))
        })
    }

    /// The first of the checks ahead of the launcher's own that refuses the start: its exit and why.
    fn refusal(&self, launcher: &str) -> Option<(i32, String)> {
        let (h, slug) = (self.h, &self.slug);
        if let Some(why) = self.project_refusal(launcher) {
            return Some((2, why));
        }
        if let Some(no) = self.no_room(launcher) {
            return Some(no);
        }
        if !self.router.takes_plan(h) && self.plan_item() {
            let why =
                format!("{h} runs to its end and cannot wait on a plan; {slug} is a plan item");
            return Some((2, why));
        }
        let sbx = self.text("sandbox");
        if sbx.is_empty() {
            return None;
        }
        if !matches!(launcher, "opencode" | "agy") {
            return Some((2, format!("{h} names lane sandbox '{sbx}', which only an opencode or agy harness holds; nothing started")));
        }
        if !self.direct.is_empty() {
            return None;
        }
        let why = self.router.sandbox_why(self.it, h, "", &Value::Null)?;
        Some((2, format!("{h} {why} ({slug})")))
    }

    /// `harness-prep` where the run runs, so every path and srt's own package are that machine's: on
    /// the worker, or in this process.
    fn prep(&self, sid: &str) -> Result<String, i32> {
        let (h, host) = (self.h, self.host);
        let line = if host.is_empty() {
            ready::prep(h, sid, Path::new(self.cwd)).ok()
        } else {
            let bin = fleet_store::hosts::host_run();
            let r = run(
                &[
                    &bin,
                    host,
                    "fleet-dispatch",
                    "harness-prep",
                    h,
                    sid,
                    self.cwd,
                ],
                &Opt::default(),
            );
            r.ok().then(|| r.out.trim_end_matches('\n').to_string())
        };
        line.filter(|l| !l.is_empty()).ok_or_else(|| {
            let on = if host.is_empty() {
                String::new()
            } else {
                format!(" on {host}")
            };
            let sbx = self.text("sandbox");
            refuse(
                1,
                &format!("lane sandbox '{sbx}' cannot be applied to {h}{on}; nothing started"),
            )
        })
    }

    /// `cmd` inside the harness's timeout and what follows the run: the opening of the launch line,
    /// whose `{` replay closes, and its tail.
    ///
    /// Every run, a trainee's (a pair model-lane has not promoted, whose PR waits on a review) and a
    /// direct one's, is followed by its landing, given the run's exit status (`rc`, which replay
    /// keeps), so a run that did not end clean lands nothing (direct.rs).
    ///
    /// The run's agent scope (run_head) holds the run alone, so an OOM kill ends the run, not the
    /// pane's tail.
    fn wrap(&self, cmd: &str) -> (String, String) {
        let slug = q(&self.slug);
        let timeout = format!("AGENT_QUEUE_ITEM={slug} {}", self.run_head());
        let tail = format!("fleet-dispatch direct-land {slug} --rc $rc");
        (format!("{{ {timeout} {cmd}"), tail)
    }

    /// The sandboxed launch line: after its tail the pane stays a session. @headless marks it, and the
    /// viewer opens the run's transcript in the same jail and srt settings, unattended no more.
    /// AGENT_RUN_RESULT is what the run left (run-result), for agent-core's row. reap closes the session
    /// once its item leaves review, so the srt settings go on the shell's exit, a close or kill too.
    ///
    /// A close (tmux kill-session) hangs up only the pane's shell, and a shell defers a trapped signal
    /// until its foreground child exits, which `timeout` (its own process group) and the viewer never
    /// do, so the settings stayed (ar-9572). So the steps run as one job the shell waits on: a hangup or
    /// TERM ends the wait at once, the trap hangs up the pane's session (tmux made the shell its leader)
    /// and exits. The job keeps the pane's tty (fd 3), its Ctrl-C (a non-interactive shell's job ignores
    /// INT and QUIT) and zsh's niceness (bg_nice). The shell ignores Ctrl-C only once the job is forked
    /// (bash's job could not undo an ignore it was started with), so a Ctrl-C ends the job and the shell
    /// outlives it to run its EXIT trap.
    ///
    /// The tail is outside the run's agent scope, so it outlives an OOM kill: after a run that did not end
    /// clean, it runs only when run-oomed (hostlive.rs) finds none since this line was composed. A run that
    /// ended clean survived any kill in its scope (a claude its tests started), so its tail always runs. A
    /// killed run stays running for reap, which requeues it with oom: (ar-11292).
    fn replay(&self, cmd: &str, tail: &str, env: &str, viewer: &str, jail: &Jail) -> String {
        let (slug, srt) = (q(&self.slug), &jail.srt);
        let rm = q(&format!("rm -f {}", q(&jail.settings)));
        let replay = format!("tmux set-option -t \"$TMUX_PANE\" @headless {slug} 2>/dev/null; {env} AGENT_RUN_RESULT=\"$(fleet-dispatch run-result {slug} 2>/dev/null)\" {srt} {viewer}");
        format!("trap {rm} EXIT; trap 'trap \"\" HUP TERM; pkill -HUP -s $$; exit 129' HUP TERM; [ -z \"${{ZSH_VERSION:-}}\" ] || setopt no_bg_nice; exec 3<&0; {{ trap - INT QUIT; {cmd}; rc=$?; {{ [ $rc != 0 ] && fleet-dispatch run-oomed {slug} @{}; }} || {{ {tail}; }}; {replay}; }}; }} <&3 3<&- & trap '' INT QUIT; wait $!", clock::now())
    }

    fn lazer(&self) -> Result<Launch, i32> {
        let mode = claude_start::open_mode(&key_text(self.it, "mode"));
        let home = fleet_base::var("HOME");
        let key = launch::key_file(&self.router.sources.map, self.h, &home).unwrap_or_default();
        let sid = claude_start::new_sid(&self.slug)?;
        let cmd = format!(
            "AGENT_QUEUE_ITEM={} {}env -u CLAUDE_CONFIG_DIR -u LITELLM_MASTER_KEY CLAUDE_LAZER_KEY={} AGENT_HARNESS={} ANTHROPIC_CUSTOM_HEADERS={} claude-lazer --model {} --session-id {sid} {} {}",
            q(&self.slug),
            claude_start::telemetry_env(self.cwd, &self.slug),
            q(&key),
            q(self.h),
            q(&format!("x-litellm-tags: queue:{}", self.slug)),
            q(&self.id),
            claude_start::mode_flags(&mode),
            q(self.brief)
        );
        Ok(Launch {
            cmd,
            sid,
            ready: claude_start::ready_text(self.h, &mode),
            ..Launch::default()
        })
    }

    /// Standalone: the background service would not see this run's env or config. Nothing else can name
    /// the run for the outcome join, so the id is chosen here; fleet-shepherd reads its ses_eval prefix
    /// (ar-9347).
    ///
    /// config_dir stands in for ~/.config/opencode, whose global rules, agents, commands and plugins are
    /// private: a public-only harness loads none of them, nor Claude Code's (~/.claude), nor an
    /// AGENTS.md found above the worktree (~/AGENTS.md is the private overlay's).
    ///
    /// Under the lane sandbox (srt) the shell opencode gives the model sees the worktree, the harness's
    /// config and key, and its config_dir (the run dir inside it); its network is the profile's hosts
    /// alone (no host loopback, where the unsandboxed opencode service listens) and its env the sandbox's
    /// env-keep list. Data, cache, state and srt's sockets live in the run dir, so the shared opencode.db
    /// (other harnesses' sessions) and auth.json stay masked. No srt refuses the start.
    fn opencode(&self) -> Result<Launch, i32> {
        const PUBLIC: &str = "OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_PROJECT_CONFIG=1";
        let (h, sid) = (self.h, format!("ses_eval{}", fleet_base::clock::nanos()));
        let (slug, sbx) = (q(&self.slug), self.text("sandbox"));
        let cdir = expand_home(&self.text("config_dir"));
        let run_of = |cmd: &str| {
            format!("{cmd} opencode run --standalone --auto --session {sid} --title {slug} --model {} --agent build {} </dev/null", q(&self.id), q(self.brief))
        };
        if sbx.is_empty() {
            let cfg = expand_home(&self.text("config"));
            let mut cmd = format!(
                "AGENT_QUEUE_ITEM={slug} OPENCODE_CONFIG={} env -u LITELLM_MASTER_KEY",
                q(&cfg)
            );
            if !cdir.is_empty() {
                if std::fs::create_dir_all(&cdir).is_err() {
                    return Err(refuse(1, &format!("no config_dir {cdir} for {h}")));
                }
                cmd += &format!(" OPENCODE_CONFIG_DIR={} {PUBLIC}", q(&cdir));
            }
            let cmd = run_of(&format!("{cmd} {}", self.run_head()));
            return Ok(Launch {
                cmd,
                sid,
                ..Launch::default()
            });
        }
        if cdir.is_empty() {
            return Err(refuse(2, &format!("{h} names lane sandbox '{sbx}' but no config_dir to keep its runs in; nothing started")));
        }
        let prep = self.prep(&sid)?;
        let mut of = prep.split('\t');
        let mut next = || of.next().unwrap_or_default();
        let (cfg, run, cdir) = (next(), next(), next());
        let jail = Jail::new(run, &sid);
        let sub = |d: &str| q(&format!("{run}/{d}"));
        // AGENT_RUN_PAIR names the run for agent-core.
        let env = format!(
            "{} AGENT_QUEUE_ITEM={slug} OPENCODE_CONFIG={} OPENCODE_CONFIG_DIR={} {PUBLIC} XDG_DATA_HOME={} XDG_CACHE_HOME={} XDG_STATE_HOME={} AGENT_RUN_PAIR={}",
            jail.env, q(cfg), q(cdir), sub("data"), sub("cache"), sub("state"), self.pair()
        );
        let (cmd, tail) = self.wrap(&format!("{env} {}", jail.srt));
        let viewer = format!("opencode --standalone --session {sid}");
        let cmd = self.replay(&run_of(&cmd), &tail, &env, &viewer, &jail);
        Ok(Launch {
            cmd,
            sid,
            srt: jail.settings,
            ..Launch::default()
        })
    }

    /// The Antigravity CLI, on the human's Google login (AI Pro), only inside its lane sandbox. agy has
    /// no switch for its global rules or its subagent tools, so the jail is what holds it: the shell it
    /// gives the model sees the worktree, agy's binary and state and the run's tmp. agent-agy, outside
    /// the jail, keeps the run's log in the masked run dir. Print mode takes the brief as -p's value, so
    /// every flag goes ahead of it. The viewer is agy's TUI on the run's conversation. The TUI asks whether to
    /// trust a folder its settings do not list, and print mode does not, so a fresh worktree's replay sat on that
    /// prompt (ar-12005): the viewer trusts the run's own worktree, for its session alone (--settings is never
    /// saved, and the saved permissions.deny still holds). agy names the conversation itself, once it runs, so
    /// AGENT_RUN_SID carries the id the item claims to agent-core's row.
    fn agy(&self) -> Result<Launch, i32> {
        let h = self.h;
        if self.text("sandbox").is_empty() {
            let f = &self.router.sources.file;
            return Err(refuse(2, &format!("{h} runs agy, which runs only in a lane sandbox (sandbox: in {f}); nothing started")));
        }
        let types =
            crate::runtypes::RunTypes::load(&sys::run_types()).map_err(|why| refuse(2, &why))?;
        let seconds = types
            .harness_type("agy")
            .map(|t| t.at("ready_probe").at("timeout").text())
            .filter(|s| s.parse::<u64>().is_ok_and(|n| n > 0))
            .ok_or_else(|| refuse(2, "agy viewer: ready_probe has no positive timeout"))?;
        let sid = format!("agy_{}", fleet_base::clock::nanos());
        let run = self.prep(&sid)?;
        let jail = Jail::new(&run, &sid);
        let log = q(&format!("{run}/{sid}.jsonl"));
        let env = format!(
            "{} AGENT_QUEUE_ITEM={} AGENT_RUN_PAIR={} AGENT_RUN_SID={sid}",
            jail.env,
            q(&self.slug),
            self.pair()
        );
        let (cmd, tail) = self.wrap(&format!("agent-agy run --log {log} -- {env} {}", jail.srt));
        let cmd = format!(
            "{cmd} agy --output-format stream-json --dangerously-skip-permissions --model {} -p {}",
            q(&self.id),
            q(self.brief)
        );
        let script = q(AGY_VIEWER);
        // The pane shell expands this argument before srt masks the run log.
        let viewer = format!("sh -c {script} -- {seconds} \"$(jq -rR 'fromjson? | select(.event == \"init\") | .conversation_id' {log} 2>/dev/null | head -n 1)\"");
        let cmd = self.replay(&cmd, &tail, &env, &viewer, &jail);
        let cmd = format!("{AGY_PANE}; {cmd}");
        Ok(Launch {
            cmd,
            sid,
            srt: jail.settings,
            ..Launch::default()
        })
    }

    /// The ChatGPT login bills the plan; an API key in the pane's env would bill per token instead.
    /// agent-codex claims the thread id on the item when codex names it. Codex runs only the hooks it
    /// has trusted, and a hooks.json the sync rewrote is trusted no more: the bypass makes a fleet run
    /// fire ~/.codex/hooks.json as written (the guards, and the Stop check that it closed its item). An
    /// item whose last run's thread can be taken up resumes it, on the salvage branch that run pushed
    /// when it left work (agent-codex checks it out, or refuses).
    fn codex(&self) -> Launch {
        let thread = Router::resume_thread(&self.router.sources, self.it, self.h);
        let verb = match &thread {
            Some((id, _)) => {
                let s = key_text(self.it, "salvage");
                let s = if s.is_empty() {
                    s
                } else {
                    format!("--salvage {} ", q(&s))
                };
                format!("resume {s}{id}")
            }
            None => "run".into(),
        };
        let mut cmd = format!(
            "AGENT_QUEUE_ITEM={} env -u LITELLM_MASTER_KEY -u OPENAI_API_KEY -u CODEX_API_KEY {} agent-codex {verb} -m {} --dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust --skip-git-repo-check",
            q(&self.slug), self.run_head(), q(&self.id)
        );
        // An item's effort overrides config.toml's.
        let effort = key_text(self.it, "effort");
        if !effort.is_empty() {
            cmd += &format!(" -c model_reasoning_effort={}", q(&effort));
        }
        if thread.is_none() {
            cmd += " --color never"; // a resume takes no --color
        }
        cmd += &format!(" {}", q(self.brief));
        Launch {
            cmd,
            ..Launch::default()
        }
    }

    /// Why a cloud session cannot take the item, whose checkout's origin is `url`.
    fn cloud_refusal(&self, url: &str) -> Option<String> {
        let slug = &self.slug;
        if self.plan_item() {
            return Some(format!(
                "a cloud session cannot wait on a plan; {slug} is a plan item"
            ));
        }
        if self.router.tier(self.it) == 3 {
            return Some(format!(
                "{slug} is tier 3, which merges behind a local gate a cloud session lacks"
            ));
        }
        (remote::url_host(url) != "github.com" || remote::url_repo(url).is_empty()).then(|| {
            format!(
                "{slug} has no GitHub repo for a cloud session to clone: {}",
                self.cwd
            )
        })
    }

    /// A Claude cloud session: a fresh GitHub clone on Anthropic's VM, billed to the plan, with none of
    /// this machine's skills, hooks or queue. So only an oneshot item below tier 3 may go, and only from
    /// a GitHub repo; claude-cloud-run keeps the pane until the session's PR is found.
    fn cloud(&self) -> Result<Launch, i32> {
        let slug = &self.slug;
        let url = remote::git(self.cwd, &["remote", "get-url", "origin"]).unwrap_or_default();
        if let Some(why) = self.cloud_refusal(&url) {
            return Err(refuse(2, &why));
        }
        let repo = remote::url_repo(&url);
        let dir = claude_start::account(self.account);
        let cmd = format!(
            "AGENT_QUEUE_ITEM={} {}CLOUD_TIMEOUT_MIN={} claude-cloud-run {} {} {}",
            q(slug),
            account_env(&dir),
            self.text("timeout_min"),
            q(slug),
            q(&repo),
            q(self.brief)
        );
        let acct = agent_core::account::name_of(&dir, &agent_core::account::load());
        Ok(Launch {
            cmd,
            acct,
            ..Launch::default()
        })
    }

    fn launch(&self) -> Result<Launch, i32> {
        let launcher = ladder::launcher_of(&self.router.sources.map, self.h);
        if let Some((rc, why)) = self.refusal(&launcher) {
            return Err(refuse(rc, &why));
        }
        let mut l = match launcher.as_str() {
            "claude-lazer" => return self.lazer(),
            "opencode" => self.opencode()?,
            "agy" => self.agy()?,
            "codex" => self.codex(),
            "claude-cloud" => self.cloud()?,
            _ => return Err(refuse(2, &format!("no launcher for harness {}", self.h))),
        };
        l.ready = claude_start::ready_text(self.h, "");
        Ok(l)
    }
}

/// The id the map gives the pair's model, or why it names none.
fn model_id(router: &Router, h: &str, m: &str) -> Result<String, String> {
    let s = &router.sources;
    if s.map == Value::Null {
        return Err(format!("no harness map at {}", s.file));
    }
    if s.map.at("harnesses").get(h).is_none() {
        return Err(format!("unknown harness: {h}"));
    }
    if m.is_empty() {
        return Err(format!(
            "harness {h} needs --model, or a model: on the item"
        ));
    }
    let id = key_text(s.entry(h).at("models"), m);
    if id.is_empty() {
        return Err(format!("harness {h} has no model {m}"));
    }
    Ok(id)
}

fn gateway_launch(c: &Call) -> Result<i32, String> {
    Ok(match launch_of(c, &item(c)?)? {
        Ok(l) => l.print(),
        Err(rc) => rc,
    })
}

/// The launch of `it` on the harness and model the call's flags name (`LAUNCH_FLAGS`), or the
/// refusal's exit, said; Err when the harness map cannot be read.
pub(super) fn launch_of(c: &Call, it: &Value) -> Result<Result<Launch, i32>, String> {
    let router = Router::load()?;
    let (h, model) = (need(c, "--harness")?, need(c, "--model")?);
    let of = |k: &str| c.flag(k).unwrap_or_default();
    let id = match model_id(&router, h, model) {
        Ok(id) => id,
        Err(why) => return Ok(Err(refuse(2, &why))),
    };
    let start = Start {
        router: &router,
        it,
        h,
        model,
        slug: key_text(it, "slug"),
        id,
        cwd: need(c, "--cwd")?,
        host: of("--host"),
        direct: of("--direct"),
        brief: of("--brief"),
        account: c.flag("--account"),
    };
    Ok(start.launch())
}

const LAUNCH_FLAGS: &[&str] = &[
    "--cwd",
    "--harness",
    "--model",
    "--host",
    "--account",
    "--direct",
    "--brief",
];

pub(crate) const OPS: &Ops = &[("gateway-launch", LAUNCH_FLAGS, 0, gateway_launch)];

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    const MAP: &str = r#"{"harnesses":{
        "go":{"launcher":"opencode","sandbox":"lane","timeout_min":120,"models":{"glm":"go/glm-5"}},
        "reserve":{"launcher":"claude-lazer","models":{"s":"sonnet"}},
        "codex":{"timeout_min":60,"models":{"sol":"gpt-sol"}},
        "wide":{"launcher":"opencode","projects":["game"]}}}"#;

    fn start<'a>(router: &'a Router, it: &'a Value, h: &'a str, model: &'a str) -> Start<'a> {
        Start {
            router,
            it,
            h,
            model,
            slug: key_text(it, "slug"),
            id: model_id(router, h, model).unwrap(),
            cwd: "/repo",
            host: "",
            direct: "",
            brief: "do it",
            account: None,
        }
    }

    #[test]
    fn the_gateway_serves_the_opencode_and_lazer_launchers_alone() {
        let map = parse(MAP).unwrap();
        assert!(spends_gateway(&map, "go") && spends_gateway(&map, "reserve"));
        assert!(!spends_gateway(&map, "codex") && !spends_gateway(&map, "claude"));
    }

    #[test]
    fn a_model_the_map_does_not_name_is_refused_with_why() {
        let r = Router::of(MAP, "{}");
        assert_eq!(model_id(&r, "go", "glm").unwrap(), "go/glm-5");
        let why = |h: &str, m: &str| model_id(&r, h, m).unwrap_err();
        assert_eq!(why("zed", "glm"), "unknown harness: zed");
        assert_eq!(
            why("go", ""),
            "harness go needs --model, or a model: on the item"
        );
        assert_eq!(why("go", "opus"), "harness go has no model opus");
        let none = Router::of("null", "{}");
        assert_eq!(
            model_id(&none, "go", "glm").unwrap_err(),
            "no harness map at M"
        );
    }

    #[test]
    fn a_jail_clears_the_pane_s_env_ahead_of_the_run_s_own() {
        let j = Jail::new("/run/a b", "s1");
        assert!(j.env.starts_with("env -i "), "{}", j.env);
        assert!(
            j.env
                .contains(" TMPDIR=/run/a\\ b/tmp CLAUDE_CODE_TMPDIR=/run/a\\ b/tmp"),
            "{}",
            j.env
        );
        assert_eq!(j.srt, "srt --settings /run/a\\ b/srt-s1.json --");
    }

    #[test]
    fn every_run_is_followed_by_its_landing() {
        let r = Router::of(MAP, "{}");
        let row = parse(r#"{"slug":"x"}"#).unwrap();
        let mut s = start(&r, &row, "go", "glm");
        let trainee = (
            "{ AGENT_QUEUE_ITEM=x claude-acct scope timeout 120m CMD".to_string(),
            "fleet-dispatch direct-land x --rc $rc".to_string(),
        );
        assert_eq!(s.wrap("CMD"), trainee);
        s.direct = "go:glm";
        assert_eq!(s.wrap("CMD"), trainee);
    }

    #[test]
    fn a_tail_runs_only_when_no_oom_kill_ended_the_run() {
        let r = Router::of(MAP, "{}");
        let row = parse(r#"{"slug":"x"}"#).unwrap();
        let line = start(&r, &row, "go", "glm").replay(
            "{ CMD",
            "TAIL",
            "ENV",
            "VIEW",
            &Jail::new("/run", "s1"),
        );
        let (_, run) = line.split_once("; { CMD; ").expect(&line);
        let (since, then) = run
            .strip_prefix("rc=$?; { [ $rc != 0 ] && fleet-dispatch run-oomed x @")
            .and_then(|l| l.split_once("; } "))
            .expect(&line);
        assert!(since.parse::<i64>().is_ok(), "{line}");
        // The replay opens whether or not the tail ran.
        assert!(then.starts_with("|| { TAIL; }; tmux set-option "), "{line}");
    }

    #[test]
    fn a_codex_launch_drops_the_billed_keys_and_takes_the_item_s_effort() {
        let r = Router::of(MAP, "{}");
        let it = parse(r#"{"slug":"x","effort":"high"}"#).unwrap();
        let cmd = start(&r, &it, "codex", "sol").codex().cmd;
        assert!(cmd.starts_with("AGENT_QUEUE_ITEM=x env -u LITELLM_MASTER_KEY -u OPENAI_API_KEY -u CODEX_API_KEY claude-acct scope timeout 60m agent-codex run -m gpt-sol "), "{cmd}");
        assert!(
            cmd.ends_with(" -c model_reasoning_effort=high --color never do\\ it"),
            "{cmd}"
        );
    }

    #[test]
    fn every_headless_launcher_runs_its_program_in_one_agent_scope() {
        let map = r#"{"harnesses":{
            "codex":{"timeout_min":60,"models":{"sol":"gpt-sol"}},
            "oc":{"launcher":"opencode","timeout_min":90,"config":"/c.json","models":{"q":"q/q"}}}}"#;
        let r = Router::of(map, "{}");
        let it = parse(r#"{"slug":"x"}"#).unwrap();
        let once = |cmd: &str, after: &str| {
            assert_eq!(cmd.matches("claude-acct scope").count(), 1, "{cmd}");
            assert!(cmd.contains(after), "{cmd}");
        };
        once(
            &start(&r, &it, "codex", "sol").codex().cmd,
            "-u CODEX_API_KEY claude-acct scope timeout 60m agent-codex run ",
        );
        let oc = start(&r, &it, "oc", "q").opencode().unwrap().cmd;
        once(
            &oc,
            "-u LITELLM_MASTER_KEY claude-acct scope timeout 90m opencode run ",
        );
        assert!(oc.starts_with("AGENT_QUEUE_ITEM=x "), "{oc}");
        // Sandboxed opencode and agy put their run through wrap, whose scope holds the run, not the tail.
        let (run, tail) = start(&r, &it, "oc", "q").wrap("CMD");
        once(&run, "AGENT_QUEUE_ITEM=x claude-acct scope timeout 90m CMD");
        assert!(!tail.contains("claude-acct scope"), "{tail}");
    }

    #[test]
    fn a_public_only_harness_must_hold_its_own_config() {
        let r = Router::of(MAP, "{}");
        let s = |it: &str| {
            let it = parse(it).unwrap();
            let mut s = start(&r, &it, "go", "glm");
            s.h = "wide";
            s.project_refusal("opencode").unwrap()
        };
        assert!(s(r#"{"slug":"x","project":"web"}"#)
            .starts_with("wide refuses x: it takes only game work"));
        assert!(s(r#"{"slug":"x","project":"game"}"#)
            .starts_with("wide has a projects allowlist, so it must be"));
    }

    #[test]
    fn a_checkout_is_itself_and_an_empty_or_other_path_is_not() {
        assert!(in_repo_dir("/a/b/../b", "/a/b"));
        assert!(!in_repo_dir("", "/a/b") && !in_repo_dir("/a/b", ""));
        assert!(!in_repo_dir("/nowhere/x", "/nowhere"));
    }

    #[test]
    fn a_start_is_refused_by_the_first_check_it_fails() {
        let map = r#"{"harnesses":{
            "go":{"launcher":"opencode","source":"go","headless":true,"models":{"glm":"go/glm-5"}},
            "codex":{"source":"codex","headless":true,"resume":true,"sandbox":"pub","models":{"sol":"gpt-sol"}},
            "bare":{"launcher":"opencode","models":{"glm":"go/glm-5"}},
            "wide":{"launcher":"opencode","source":"go","projects":["web"],"models":{"glm":"go/glm-5"}}}}"#;
        let r = Router::of(map, "{}");
        let plan = parse(r#"{"slug":"x","mode":"plan","project":"game"}"#).unwrap();
        let fix = parse(r#"{"slug":"x","project":"game"}"#).unwrap();
        let s = fleet_base::test_util::calls::Script::new();
        s.on("--source go", 1, "go: its key is spent\n", "")
            .ok("--source go", "");
        s.ok("--source codex", "");
        let no = |why: &str| Some((1, why.to_string()));
        let bad = |why: &str| Some((2, why.to_string()));
        // no source, and another project's item, ask no room
        assert_eq!(
            start(&r, &fix, "bare", "glm").refusal("opencode"),
            bad("harness bare has no source in M")
        );
        let wide = start(&r, &fix, "wide", "glm").refusal("opencode");
        assert!(wide.is_some_and(|(rc, why)| rc == 2 && why.starts_with("wide refuses x")));
        assert_eq!(s.count("claude-acct room --source"), 0);
        // no room comes ahead of the plan
        assert_eq!(
            start(&r, &plan, "go", "glm").refusal("opencode"),
            no("go has no room: go: its key is spent")
        );
        assert_eq!(
            start(&r, &plan, "go", "glm").refusal("opencode"),
            bad("go runs to its end and cannot wait on a plan; x is a plan item")
        );
        // NEGATIVE CONTROL: the same start of an item with no plan goes ahead
        assert_eq!(start(&r, &fix, "go", "glm").refusal("opencode"), None);
        // a harness that resumes takes the plan, and codex holds no lane sandbox
        assert_eq!(
            start(&r, &plan, "codex", "sol").refusal("codex"),
            bad("codex names lane sandbox 'pub', which only an opencode or agy harness holds; nothing started")
        );
    }

    #[test]
    fn a_cloud_session_takes_a_github_item_while_an_account_has_room() {
        let map =
            r#"{"harnesses":{"claude-cloud":{"launcher":"claude-cloud","models":{"s":"s"}}}}"#;
        let r = Router::of(map, "{}");
        let s = fleet_base::test_util::calls::Script::new();
        s.ok(
            "claude-acct room --json",
            r#"{"pick":null,"why":"no account has room"}"#,
        )
        .ok("claude-acct room --json", r#"{"pick":"beta"}"#);
        let at = |it: &str, url: &str| {
            let it = parse(it).unwrap();
            start(&r, &it, "claude-cloud", "s").cloud_refusal(url)
        };
        let fix = parse(r#"{"slug":"x"}"#).unwrap();
        let room = || start(&r, &fix, "claude-cloud", "s").no_room("claude-cloud");
        assert_eq!(
            room(),
            Some((1, "claude-cloud has no room: no account has room".into()))
        );
        assert_eq!(room(), None);
        let hub = "git@github.com:acme/game.git";
        let said = |it: &str, url: &str| at(it, url).unwrap_or_default();
        assert!(said(r#"{"slug":"x","mode":"plan"}"#, hub).contains("cannot wait on a plan"));
        assert!(said(r#"{"slug":"x","tags":"cloud-ok tier3"}"#, hub).contains("x is tier 3"));
        let forge = said(
            r#"{"slug":"x","tags":"cloud-ok tier1"}"#,
            "git@forge.example:acme/game.git",
        );
        assert!(forge.contains("no GitHub repo for a cloud session to clone: /repo"));
        // NEGATIVE CONTROL
        assert_eq!(at(r#"{"slug":"x","tags":"cloud-ok tier1"}"#, hub), None);
    }
}
