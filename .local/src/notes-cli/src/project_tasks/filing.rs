//! the inbox, intake refusals, filing a row and its ids

use super::*;
use crate::admission;

/// The tag a human's want carries on the agent board, put there by the writer.
pub(super) const WANT_TAG: &str = "#requested";

/// What `ptask add` prints and exits with when it sent the row to the outbox or the Inbox instead
/// of the sheet, and `ptask file` when the door left the line in the Inbox: no caller reads it as
/// a written row (0) or a twin (3).
pub const EXIT_INBOXED: i32 = 4;

/// What `ptask file` and the `inbox` verbs exit with when no Inbox line matches the query: the line left the Inbox
/// (filed, dropped or edited) after the caller read it, so a planner whose model call outlived
/// it skips the line instead of failing (ar-12303).
pub const EXIT_NO_LINE: i32 = 5; // mechanism: an exit code callers branch on, no operator choice

/// The `--origin` of a plan's phases: a row its plan already approved (`agent-queue add --plan`).
pub(crate) const ORIGIN_PLAN: &str = "plan";

/// The `--origin` of agent-land's record row: a PR it merged for an item with no board row, filed
/// and closed in the same landing ([`Writer::landed_row`]).
pub(crate) const ORIGIN_LANDED: &str = "agent-land";

/// The origins an outbox line carries as `#origin/<name>`: agent-queue's own rows, a plan's phase
/// and an item's story row, whose `filed` event the plan-phase gate reads once inbox-triage files
/// them (`gate::phase_of`), and which pass a paused board. Only [`inbox_followup`]
/// writes the tag, for a writer that vouched for the name; it is stripped from any text it is given.
pub(super) const CARRIED_ORIGINS: [&str; 2] = [ORIGIN_PLAN, crate::ingest::ORIGIN_STORY];

/// The carried origin an inbox line names (`#origin/plan`, `#origin/agent-queue`), if any.
pub(crate) fn carried_origin(text: &str) -> Option<&'static str> {
    let tags = md::find_hashtags(text);
    CARRIED_ORIGINS
        .into_iter()
        .find(|o| tags.iter().any(|t| t.strip_prefix("origin/") == Some(*o)))
}

/// Refuse a caller's `#origin/plan` or `#origin/agent-queue`: only [`inbox_followup`] writes the
/// tag, for a writer it vouched, so no line a caller types (`ptask add`, `outbox add`) can forge
/// the gate and pause skip a carried line gets when triage files it ([`followup_refusal`]).
pub(crate) fn refuse_carried_origin(text: &str) -> Result<()> {
    if carried_origin(text).is_some() {
        bail!("#origin/ is the tag notes writes for a vouched writer's row, never a caller's, so nothing was added");
    }
    Ok(())
}

/// `text` without any `#origin/...` tag: a row on the board never carries one.
pub(crate) fn without_origin(text: &str) -> String {
    without_tags(text, "origin/")
}

/// `text` without any tag whose name starts `prefix` (like `origin/`), in any case.
pub(crate) fn without_tags(text: &str, prefix: &str) -> String {
    md::find_hashtags_cased(text)
        .iter()
        .filter(|t| t.to_lowercase().starts_with(prefix))
        .fold(text.to_string(), |l, t| md::drop_tag(&l, &format!("#{t}")))
}

/// The runner whose pass queues a landed epic's verify (`AGENTCTL_NAME=fleet-dispatch`,
/// reconcile_epics): the one writer whose verify row the gate admits ([`Writer::verifies_epic`]).
const EPIC_VERIFIER: &str = "fleet-dispatch";

/// The runner that files the one row for a test red on several branches at once
/// (`AGENTCTL_NAME=shepherd`, its conf's NAME; fleet `shepherd/shared.rs`): the one writer whose
/// CI or test row the gate admits ([`Writer::files_shared_red`]).
pub(super) const SHARED_RED_FILER: &str = "shepherd";

/// The triage runner: its new epics, like a self-filing writer's, must name a listed system.
pub(super) const TRIAGE: &str = "inbox-triage";

/// The inbox-plan runner: its split rows come from the human's own plan.
const INBOX_PLAN: &str = "inbox-plan";

/// Who is writing a row, and so whether it goes on the sheet or to the outbox (`inbox-triage`
/// checks it against the board and files it, joins it to a twin or drops it). The human's rule
/// (2026-11-30): nothing automated goes straight onto a board. The class is the derived caller's
/// (agent-core `caller`: cgroup and claude ancestor), never a flag's or the environment's:
///
/// - a person (a human caller with no claude ancestor) writes the row now;
/// - the two intake runners, inbox-triage and inbox-plan, write the row now: they are the intake,
///   told by their systemd unit, which a process cannot rewrite;
/// - every other writer (any claude session, the human's own included, a queue item, any other
///   runner) leaves its row, on either lane, in the outbox, while inbox-triage reads it. With
///   inbox-triage off (`agentctl enabled inbox-triage` exits 1, [`crate::stages::triage_off`])
///   nothing would file that line, so the writer files its row itself ([`Writer::self_files`])
///   under the checks triage gives a follow-up: the twin refusal, the evidence gate and the daily
///   cap (the human's ask, 2026-12-02, ar-7321). That switch is the one branch: no writer skips
///   intake (ar-7422), bar the admission rows [`Writer::inboxes_row`] reads (a walk's story row,
///   the `epic: new` of a plan the human approved in their own session).
///
/// A name is the process's, never the caller's word: `--origin <name>` counts only when it is
/// the runner's own `AGENTCTL_NAME` (with no session in the environment) or the parent process
/// runs a script of that basename, and `--origin plan` only when that parent is `agent-queue`
/// filing a plan's phase row (`AQ_ITEM_PLAN` set, its `file_story`). A vouched name sends no
/// automated row past the outbox: it labels the `added` event, and passes a plan's phase and a
/// story row by the evidence gate and the pause ([`Writer::gated`], [`Writer::held_by_pause`]).
pub struct Writer {
    /// A queue item, a session or an agentctl runner is writing (the environment names one).
    pub(super) automated: bool,
    /// One of the intake runners in its own unit (inbox-triage, inbox-plan): it files directly.
    pub(super) ingest: bool,
    /// A runner's own shell: a runner name, and no session or queue item in the environment.
    pub(super) runner: bool,
    /// The title prefix a filer keys this row by and dedupes on itself (`--key`): a near twin
    /// under another key is no twin ([`refuse_twin`]), and an outbox line under it is not written
    /// twice ([`proposed_earlier`]).
    pub key: Option<String>,
    /// `--board-only`: a row the intake gate refuses writes nothing, not even an outbox line (ar-12242).
    pub(crate) board_only: bool,
    /// The row's cause and writer (`--cause`, [`Writer::caused`]), stamped in its marker.
    pub(crate) cause: Option<Cause>,
    /// The vouched `--origin`, else the runner's own name; a session or queue item has none, so
    /// a runner name a session inherited never names it.
    pub(super) name: Option<String>,
    /// An `--origin` this process could not vouch for, named when its row goes to the outbox.
    pub(super) refused: Option<String>,
    /// The queue item the row comes from, an outbox line's `#from/` when `notes outbox file` files
    /// it: the gate admits a plan phase's pass or a verify pass's gap by it (`gate::pass_admits`).
    pub(super) from: Option<String>,
    /// A person at a terminal: no session, queue item, runner or `--origin` names the writer; a
    /// test writer (`Writer::human`) is not one. It gates who
    /// may move or relock an open sprint's rows (`is_person`); a frozen window routes a new row by
    /// its tags alone (`window::route`), whoever writes it.
    pub(super) person: bool,
    /// A claude session writes (the derived caller has a claude ancestor): its own row, filed while
    /// triage is off, is held to triage's grammar ([`Writer::held_to_grammar`]).
    pub(super) session: bool,
    /// The session id of a claude session the human opened: a session with no queue item and no
    /// runner. Only its approved plan's epic skips the outbox ([`Writer::approved_plan_epic`]).
    pub(super) attended: Option<String>,
    /// The approved-plan ledger [`Writer::approved_plan_epic`] reads: the plans store's in
    /// [`Writer::from_env`], none elsewhere, so a test's writer reads only the ledger it is given.
    pub(super) approvals: Option<std::path::PathBuf>,
    /// Whether inbox-triage reads the outbox, so a row may wait there.
    pub(super) triage: Triage,
    /// The agent-queue asked which live item holds a row like this one ([`overlap`]), or owns its
    /// cause or PR ([`owned_elsewhere`]); none: no check.
    pub(crate) queue: Option<String>,
    /// The PR the row is about (`--pr <owner>/<repo>#<N>`): a live item that owns it refuses the
    /// row ([`owned_elsewhere`]).
    pub(crate) pr: Option<String>,
}

impl Writer {
    /// This process's writer, from its environment and its parent's argv.
    pub fn from_env(origin: Option<&str>) -> Writer {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        let plan = env("AQ_ITEM_PLAN").is_some();
        let caller = agent_core::caller::current();
        let (item, session, runner) = Self::parts(&caller, env("AGENTCTL_NAME"));
        // Only an automated writer's --origin needs vouching, so only then is the parent read.
        let automated = item.is_some() || session.is_some() || runner.is_some();
        let parent = if origin.is_some() && automated {
            parent_argv()
        } else {
            Vec::new()
        };
        let base = Writer::of(item, session, runner, origin, &parent, plan);
        Writer {
            ingest: Self::ingest_unit(&caller),
            triage: Triage::Probe,
            queue: Some(QUEUE_BIN.to_string()),
            // A headless claude (`claude -p`) has no human to approve its plan.
            attended: base.attended.clone().filter(|_| !caller.headless),
            approvals: Some(agent_core::store::path("plans").join(APPROVED_LEDGER)),
            ..base
        }
    }

    /// Whether a derived caller is an intake runner: a machine with no claude ancestor or queue
    /// item, in inbox-triage's or inbox-plan's own agentctl unit. The unit, not `AGENTCTL_NAME`,
    /// names it, so another runner that sets the name is still a runner.
    pub(crate) fn ingest_unit(c: &agent_core::caller::Caller) -> bool {
        c.kind == agent_core::caller::Kind::Machine
            && !c.claude
            && c.item.is_empty()
            && [TRIAGE, INBOX_PLAN]
                .iter()
                .any(|n| c.unit == format!("agentctl@{n}.service"))
    }

    /// The queue item, the session and the runner name of a derived caller (`agent-panel caller`):
    /// the claude ancestor's item and session, never this process's own. Fail-closed: any caller
    /// that is not human and has no item is a runner, named by its own `AGENTCTL_NAME` (honoured
    /// for a runner's own shell only, so neither a human's shell nor a claude it runs can claim
    /// one), else its systemd unit, else its kind,
    /// so a dispatched or headless claude with no item is never read as the human's session. A person
    /// has none of the three.
    pub(crate) fn parts(
        c: &agent_core::caller::Caller,
        runner_env: Option<String>,
    ) -> (Option<String>, Option<String>, Option<String>) {
        use agent_core::caller::Kind;
        let some = |v: &str| Some(v.to_string()).filter(|v| !v.is_empty());
        let item = some(&c.item).filter(|_| c.kind != Kind::Human);
        let session = some(&c.session).filter(|_| c.claude);
        let runner = (c.kind != Kind::Human && item.is_none()).then(|| {
            runner_env
                .filter(|_| !c.claude)
                .or_else(|| some(&c.unit))
                .unwrap_or_else(|| c.kind.as_str().to_string())
        });
        (item, session, runner)
    }

    /// [`Writer::from_env`] from its parts: the queue item, the session, the runner name, the
    /// `--origin`, the parent's argv and whether a plan's row is being filed. No intake runner:
    /// only the derived caller's unit makes one ([`Writer::ingest_unit`]). Triage reads on: only
    /// `from_env` asks its switch.
    pub(super) fn of(
        item: Option<String>,
        session: Option<String>,
        runner: Option<String>,
        origin: Option<&str>,
        parent: &[String],
        plan: bool,
    ) -> Writer {
        let origin = origin.map(str::trim).filter(|o| !o.is_empty());
        let unattended = item.is_some() || runner.is_some();
        let automated = unattended || session.is_some();
        let runner_name = runner
            .as_deref()
            .filter(|_| session.is_none() && item.is_none());
        let script = parent_script(parent);
        let vouched = |o: &str| match o {
            ORIGIN_PLAN => plan && script == Some(crate::ingest::ORIGIN_STORY),
            _ => runner_name == Some(o) || script == Some(o),
        };
        let (name, refused) = match origin {
            // A person's --origin is theirs to name: they file directly whatever it says.
            Some(o) if !automated || vouched(o) => (Some(o.to_string()), None),
            Some(o) => (runner_name.map(str::to_string), Some(o.to_string())),
            None => (runner_name.map(str::to_string), None),
        };
        Writer {
            automated,
            ingest: false,
            runner: runner_name.is_some(),
            key: None,
            board_only: false,
            cause: None,
            person: !automated && origin.is_none(),
            session: session.is_some(),
            attended: session.filter(|_| !unattended),
            approvals: None,
            triage: Triage::On,
            queue: None,
            pr: None,
            from: item.clone(),
            name,
            refused,
        }
    }

    /// This writer, keying its row by `key` (`ptask add --key`).
    pub fn keyed(self, key: Option<String>) -> Writer {
        Writer {
            key: key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()),
            ..self
        }
    }

    /// This writer, filing its row on the board or not at all (`ptask add --board-only`).
    pub fn board_only(self, board_only: bool) -> Writer {
        Writer { board_only, ..self }
    }

    /// This writer, filing a row about `pr` (`ptask add --pr`), held to `<owner>/<repo>#<N>`.
    pub fn for_pr(self, pr: Option<&str>) -> Result<Writer> {
        let Some(raw) = pr else {
            return Ok(self);
        };
        let pr = raw.trim();
        if !md::is_pr_ref(pr) {
            bail!("--pr '{raw}' is not <owner>/<repo>#<N>, so nothing was added");
        }
        Ok(Writer {
            pr: Some(pr.to_string()),
            ..self
        })
    }

    /// A writer that always files on the sheet and is no person: a test filing for itself,
    /// not an agent write.
    #[cfg(test)]
    pub fn human() -> Writer {
        Writer {
            automated: false,
            ingest: false,
            runner: false,
            key: None,
            board_only: false,
            cause: None,
            person: false,
            session: false,
            attended: None,
            approvals: None,
            triage: Triage::On,
            name: None,
            refused: None,
            from: None,
            queue: None,
            pr: None,
        }
    }

    /// A person at a terminal: the one writer that may move, reprioritize or relock an open
    /// sprint's rows, or move a queued one's (`window::refuse_held`, `window::refuse_queued`,
    /// `window::refuse_relock`).
    pub(crate) fn is_person(&self) -> bool {
        self.person
    }

    /// Whether `row` is fleet-dispatch's verify of a landed epic ([`crate::gate::verify_check`]),
    /// which the evidence gate admits: only from that runner's own shell ([`EPIC_VERIFIER`]), so
    /// neither a session, another runner nor the row's title can claim it.
    pub(super) fn verifies_epic(&self, row: &str) -> bool {
        self.runner
            && self.name.as_deref() == Some(EPIC_VERIFIER)
            && admission::exempt(admission::GATE_VERIFY_CHECK)
            && crate::gate::verify_check(row)
    }

    /// Whether `row` is shepherd's one row for a test red on several branches at once
    /// ([`crate::gate::shared_red`]), which the gate and its kind check admit: only from that
    /// runner's own shell ([`SHARED_RED_FILER`]), so no session can claim it by its title.
    pub(super) fn files_shared_red(&self, row: &str) -> bool {
        self.runner
            && self.name.as_deref() == Some(SHARED_RED_FILER)
            && admission::exempt(admission::GATE_SHARED_RED)
            && crate::gate::shared_red(row)
    }

    /// The `why` of this writer's `added` event: a row filed while triage was off.
    pub(super) fn added_why(&self) -> Option<String> {
        self.self_files().then(|| TRIAGE_OFF.into())
    }

    /// The writers the evidence gate holds: a writer filing its own row while triage is off, as
    /// triage gates every follow-up (`followup_refusal`), unless the row is a carried origin's (a
    /// plan's phase, a story row) and its `notes-gate-hand-tool` row is on: that pass is keyed on
    /// the origin alone, on either path. A person is never gated (`--want` is the gate's own row),
    /// nor agent-land's record row of a merged PR ([`Writer::landed_row`]).
    pub(super) fn gated(&self) -> bool {
        self.self_files()
            && !(self.carried() && admission::exempt(admission::GATE_HAND_TOOL))
            && !self.landed_row()
    }

    /// The writers held to triage's grammar before they write ([`session_grammar`], the board's
    /// [`projects::row_findings`]): a claude session filing its own row while triage is off. A
    /// carried origin's row was checked as its plan or item, and a runner's row is its template's.
    pub(super) fn held_to_grammar(&self) -> bool {
        self.session && self.self_files() && !self.carried()
    }

    /// Whether a paused board refuses this writer's agent-lane row: every writer of new work. Work
    /// already on the board passes, each by its row of admission.json: the person at a terminal
    /// (`notes-pause-person`) and a row that continues work under way (`notes-continue`,
    /// [`continues`]: a plan's phase, a story row, a live item's follow-up). agent-land's record row
    /// of a merged PR is no work at all ([`Writer::landed_row`]).
    pub(super) fn held_by_pause(&self) -> bool {
        let skipped = (self.person && admission::exempt(admission::PAUSE_PERSON))
            || continues(self.name.as_deref(), self.from.as_deref())
            || self.landed_row();
        !skipped
    }

    /// A writer filing its own row or inbox-triage: the writers whose new epic must name a listed
    /// system. A script that files an epic carries a reviewed one.
    pub(super) fn checks_epic_system(&self) -> bool {
        self.self_files() || (self.ingest && self.name.as_deref() == Some(TRIAGE))
    }
}

/// The parent process's argv: `/proc/<ppid>/cmdline` on Linux, `ps -o args=` elsewhere (macOS),
/// split on whitespace there. Empty when it cannot be read, which vouches for no `--origin`.
pub(super) fn parent_argv() -> Vec<String> {
    let ppid = std::os::unix::process::parent_id();
    if let Ok(raw) = fs::read(format!("/proc/{ppid}/cmdline")) {
        return raw
            .split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
    }
    fleet_base::output(std::process::Command::new("ps").args([
        "-o",
        "args=",
        "-p",
        &ppid.to_string(),
    ]))
    .ok()
    .filter(|o| o.status.success())
    .map(|o| {
        String::from_utf8_lossy(&o.stdout)
            .split_whitespace()
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// The basename of the script a parent argv runs: its first word for a script run by its own
/// path (or a binary), or the first non-flag word after an interpreter (`bash <script>`,
/// `bash -o pipefail <script>`, `python3 -I <script>`). An interpreter given `-c`, alone or in a
/// cluster like `-lc` (`-e` for perl, ruby and node), or no script, runs a string or a prompt, so
/// it names none.
pub(super) fn parent_script(argv: &[String]) -> Option<&str> {
    pub(super) fn base(s: &str) -> &str {
        s.rsplit('/').next().unwrap_or(s)
    }
    let first = base(argv.first()?);
    let shell = first.trim_start_matches('-');
    let python = shell.starts_with("python");
    let interp = python
        || matches!(
            shell,
            "sh" | "bash" | "zsh" | "dash" | "perl" | "ruby" | "node"
        );
    if !interp {
        return Some(first);
    }
    // The flag that runs its value as code: -e for perl, ruby and node, -c for the rest.
    let string_flag = if matches!(shell, "perl" | "ruby" | "node") {
        'e'
    } else {
        'c'
    };
    // Flags whose value is the next word: a shell's -o/-O option name, python's -W/-X.
    let takes_value = |a: &str| {
        let f = a.trim_start_matches(['-', '+']);
        if python {
            matches!(f, "W" | "X")
        } else {
            matches!(f, "o" | "O")
        }
    };
    let mut args = argv[1..].iter();
    while let Some(a) = args.next() {
        if !a.starts_with(['-', '+']) {
            return Some(base(a));
        }
        if !a.starts_with("--") && a[1..].contains(string_flag) {
            return None;
        }
        if takes_value(a) {
            args.next();
        }
    }
    None
}

/// Is `text` a session's follow-up: an outbox line its writer tagged `#from/<writer>`
/// ([`inbox_followup`]), as `notes inbox-triage`'s `is_session` reads it.
pub(super) fn session_line(text: &str) -> bool {
    md::find_hashtags(text)
        .iter()
        .any(|t| t.starts_with("from/"))
}

/// The intake gate's verdict on the one agent row [`intake::file`] is about to write: Some(exit
/// code) when it refuses (printing why), None when the row may be written. The evidence gate comes
/// first, for the writers that file their own row while triage is off ([`Writer::gated`]). A
/// paused board holds every writer that files new work on it, the intake runners too
/// ([`Writer::held_by_pause`]); a twin was refused earlier, so only a row that would be new meets it.
pub(super) fn intake_refusal(
    p: &Profile,
    canon: &str,
    row: &str,
    writer: &Writer,
    lane: Lane,
    want: Option<&str>,
) -> Result<Option<i32>> {
    if lane != Lane::Agent {
        return Ok(None);
    }
    // The kind check first (gate::kind_refusal), then the evidence gate; a plan phase's pass and a
    // verify gap lift both. Dispatch's verify row and shepherd's shared-red row are their runners'
    // alone and skip both.
    let gate = if writer.gated() && !writer.verifies_epic(row) && !writer.files_shared_red(row) {
        let why = match crate::gate::kind_refusal(canon, row, want) {
            Some(why) => Some(why),
            None => crate::gate::refusal(canon, row, want)?,
        };
        why.filter(|_| !crate::gate::pass_admits(p, writer.from.as_deref(), row))
    } else {
        None
    };
    let why = gate.or_else(|| {
        writer
            .held_by_pause()
            .then(|| crate::gate::pause_refusal(p, canon, row, want))
            .flatten()
    });
    Ok(why.map(|why| {
        eprintln!("{why}");
        crate::gate::EXIT_GATED
    }))
}

/// Why the intake gate refuses the rows `block` a filing of `line` would write on `dest`, or None.
/// Only a session's follow-up on an agent board is gated; the person's words never are.
pub(super) fn followup_refusal(
    p: &Profile,
    dest: &Path,
    lane: Lane,
    line: &sheet::InboxLine,
    block: &[String],
    how: &Filing,
) -> Result<Option<String>> {
    if lane != Lane::Agent || !session_line(&line.text) {
        return Ok(None);
    }
    // A plan's phase, a story row or a live item's follow-up waited in the outbox for triage: it
    // passes the gate and the pause by the same rows as when its writer files it while triage is
    // off (`Writer::gated`, `Writer::held_by_pause`).
    let carried = carried_origin(&line.text);
    let from = origin_item(&line.text);
    let ungated = carried.is_some() && admission::exempt(admission::GATE_HAND_TOOL);
    let unpaused = continues(carried, from.as_deref());
    let canon = dest.file_name().unwrap_or_default().to_string_lossy();
    let rows: Vec<&String> = block.iter().filter(|l| md::is_open_task(l)).collect();
    // The rows are judged as `notes improve` judges the line triage hands it (improve.rs
    // board_work): a health line's rows pass, split or not, so no row that lost the line's number
    // and no split of it is refused by both and left in the inbox.
    let health = admission::exempt(admission::GATE_HEALTH)
        && crate::improve::health_of(&line.text).is_some();
    // Every row meets the gate before any meets the pause: triage keeps a gate refusal as an
    // improvement and leaves a paused board's line in the inbox (route.sh `file_routed`), so a split
    // with one unevidenced row is refused by the gate even on a paused board.
    for row in &rows {
        if ungated || crate::gate::shared_red_line(&line.text, row, SHARED_RED_FILER) {
            continue;
        }
        // The blocker of a row its item was returned on passes the kind check too: refusing it
        // leaves that row gated on a follow-up that never files (ar-9162).
        let blocker = blocks_returned_row(dest, row, from.as_deref());
        // CI, test, build, deploy or marketing work, in the row or in the session's own line, is
        // refused whatever reason it gives: health work lifts it no more than a critical `#why/`.
        // A plan phase's pass and a verify pass's gap under its epic lift both checks
        // (gate::pass_admits); a paused board holds both.
        let kind = (!blocker)
            .then(|| {
                crate::gate::kind_refusal(&canon, row, how.want)
                    .or_else(|| crate::gate::kind_refusal(&canon, &line.text, how.want))
            })
            .flatten();
        let why = match kind {
            Some(why) => Some(why),
            None => crate::gate::refusal(&canon, row, how.want)?.filter(|_| !health),
        };
        if let Some(why) = why {
            if !crate::gate::pass_admits(p, from.as_deref(), row) {
                return Ok(Some(why));
            }
        }
    }
    if unpaused {
        return Ok(None);
    }
    Ok(rows
        .iter()
        .find_map(|row| crate::gate::pause_refusal(p, &canon, row, how.want)))
}

/// The row is triage's blocker row (`#why/blocks-work`, route.rs `blocker_row`) of an open row on
/// the board that waits on the line's item (`#outbox/<item>`).
fn blocks_returned_row(dest: &Path, row: &str, from: Option<&str>) -> bool {
    let Some(from) = from else {
        return false;
    };
    let gate = format!("outbox/{}", from.to_lowercase());
    md::find_hashtags(row)
        .iter()
        .any(|t| t == "why/blocks-work")
        && task_sheet(dest)
            .and_then(|s| fs::read_to_string(s).ok())
            .is_some_and(|c| {
                c.lines()
                    .any(|l| md::is_open_task(l) && md::find_hashtags(l).contains(&gate))
            })
}

/// The row texts a filing writes: a standing link's rows, the line itself when it is filed as
/// written, else the model's `--as` texts; `#agent` and any `<!-- -->` comment dropped (the row's
/// marker is the filing's to write: a model that echoed the line's `cause:` marker left a second
/// one mid-title, ar-9882) and, when the line carried it, `#owner/agent` on a text that names no
/// owner of its own, each one typed or nothing is filed.
pub(super) fn filing_texts(
    linked: Option<&[String]>,
    as_is: bool,
    line: &str,
    texts: &[String],
) -> Result<Vec<String>> {
    let own;
    let texts: &[String] = match linked {
        Some(l) => l,
        None if as_is => {
            if !projects::is_typed(line) {
                bail!("'{line}' is not typed yet, so file needs --as \"<type(area): title>\" or --dup <id>");
            }
            own = [line.to_string()];
            &own
        }
        None => texts,
    };
    let owner = md::agent_tag(line).then_some(Lane::Agent);
    // A text that names its own owner keeps it: the line's `#agent` only fills a row with none.
    let texts: Vec<String> = texts
        .iter()
        .map(|t| without_origin(&md::without_agent_tag(&md::without_comments(t))))
        .map(|t| match owner {
            Some(o) if agent_core::rows::owner_words(&t).is_empty() => {
                md::add_tag(&t, &o.owner_tag())
            }
            _ => t,
        })
        .collect();
    if let Some(bad) = texts.iter().find(|t| !projects::is_typed(t)) {
        bail!("'{bad}' is not `type(area): title` (notes-cli docs/board.md, \"The task row\"), so nothing was filed");
    }
    Ok(texts)
}

/// A session's row as an outbox line: `#agent #p:<project> #from/<writer> <text>` plus its
/// details, which `inbox-triage` files, joins to a twin or drops. A repeat of a line already
/// waiting there joins that line (`outbox::append`). A human-lane row and an epic
/// (which lives on the human sheet) carry no `#agent`, and a `--want` channel rides as
/// `#want/<channel>`.
#[allow(clippy::too_many_arguments)]
pub(super) fn inbox_followup(
    p: &Profile,
    log: &Logger,
    writer: &Writer,
    name: &str,
    lane: Lane,
    text: &str,
    want: Option<&str>,
    details: &[String],
) -> Result<i32> {
    overlap(p, name, text, writer);
    let text = &crate::reasons::priced(&without_origin(text))?;
    let board = lane == Lane::Agent && !crate::epics::is_epic(text);
    let agent = if board { "#agent " } else { "" };
    let want = want.map(|w| format!(" #want/{w}")).unwrap_or_default();
    let origin = writer
        .name
        .as_deref()
        .filter(|n| CARRIED_ORIGINS.contains(n))
        .map(|o| format!(" #origin/{o}"))
        .unwrap_or_default();
    let line = format!(
        "- [ ] {agent}#p:{name} #from/{}{want}{origin} {text}",
        crate::ingest::writer()
    );
    let mut block = vec![stamped(writer.cause.as_ref(), line)];
    block.extend(md::detail_lines("", details));
    match crate::outbox::append(p, log, &block)? {
        crate::outbox::Appended::Written => println!("inboxed: {}", block.join("\n")),
        crate::outbox::Appended::Waiting => println!("inboxed: already waiting: {}", block[0]),
        crate::outbox::Appended::Joined(line) => {
            println!("inboxed: joined its waiting twin: {line}")
        }
    }
    Ok(EXIT_INBOXED)
}

/// `new` plus each tag of `old` (`#requested`, `#tier/3`) whose name, the part before `/`, `new`
/// does not set: the row's own tags outlive a rewrite of its words. Issue and PR refs
/// (`#1469`) are words, not tags, so they stay in the `was:` line only. The priority levels
/// share one name, so a new `#low` replaces the old `#high` rather than joining it.
pub(super) fn carry_tags(old: &str, new: &str) -> String {
    let name = |t: &str| {
        if md::is_priority(t) {
            return "priority".to_string();
        }
        t.split('/').next().unwrap_or(t).to_string()
    };
    let set: Vec<String> = md::find_hashtags(new).iter().map(|t| name(t)).collect();
    md::find_hashtags(old)
        .into_iter()
        .filter(|t| t.starts_with(|c: char| c.is_ascii_lowercase()) && !set.contains(&name(t)))
        // A gate's id is cased (`#ask/dU3Ev0`), and this list is lowercased: carry_sizing carries it.
        .filter(|t| gate_kind(t).is_none())
        .fold(new.trim().to_string(), |out, t| {
            md::add_tag(&out, &format!("#{t}"))
        })
}

/// The board gate kinds: the tags `agent-queue gate` reads on a row (the fleet crate's `queue_tag` arms,
/// plus `after/` and `outbox/`, which the gate verb reads itself (src/queue/gate.rs)), and `desk/`, the class `requeue --hold` puts
/// beside a hold. Each is dispatch state, not words. A kind added there is added here.
pub(super) const GATE_KINDS: [&str; 9] = [
    "at/", "after/", "ask/", "hold/", "rbw/", "pr/", "nightly/", "outbox/", "desk/",
];

/// The [`GATE_KINDS`] prefix of a lowercased tag, if it is a gate.
pub(super) fn gate_kind(tag: &str) -> Option<&'static str> {
    GATE_KINDS.iter().copied().find(|k| tag.starts_with(k))
}

/// `new` plus the `#size/x` of `old` when `new` types none, and each gate tag of
/// `old` ([`GATE_KINDS`]) as it was cased, for each kind `new` types none of: the sizing is the
/// row's estimate and a gate is what the row waits on, neither is words, so a retext keeps both.
/// Every other tag is exactly what `--text` types, so leaving `#plan` out clears it. A `new` that
/// types a sizing tag sets the sizing, and one that types a gate of a kind sets that kind's gates;
/// a gate comes off with `ptask tag --remove`. Why: fleet-bench's reopen of a red retexts its row,
/// which dropped `#ask/<id>` and restarted a row still waiting on the human (ar-3624, 2026-11-25).
/// The row's `#why/<reason>` rides over too when `new` types no reason and no priority other than
/// `old`'s own: the edit keeps that priority ([`md::retext_task`]) and the reason is that
/// priority's, so dropping it made the row a prio_default again on every refresh of a red, or a
/// retext that typed the row's own `#high` (ar-6525). Another typed priority may need another
/// reason, so it takes none from `old`. The row's owner rides over too
/// ([`crate::agent_sheet::carry_owner`]).
pub(super) fn carry_sizing(old: &str, new: &str) -> String {
    let sizing = |t: &String| t.starts_with("size/");
    let typed = md::find_hashtags(new);
    let out = if typed.iter().any(sizing) {
        new.trim().to_string()
    } else {
        md::find_hashtags(old)
            .into_iter()
            .filter(sizing)
            .fold(new.trim().to_string(), |out, t| {
                md::add_tag(&out, &format!("#{t}"))
            })
    };
    let set: Vec<&str> = typed.iter().filter_map(|t| gate_kind(t)).collect();
    let out = md::find_hashtags_cased(old)
        .into_iter()
        .filter(|t| gate_kind(&t.to_lowercase()).is_some_and(|k| !set.contains(&k)))
        .fold(out, |out, t| md::add_tag(&out, &format!("#{t}")));
    let out = crate::agent_sheet::carry_owner(old, new, out);
    let repriced = md::task_priority(new).is_some_and(|p| Some(p) != md::task_priority(old));
    if repriced || typed.iter().any(|t| t.starts_with(crate::reasons::TAG)) {
        return out;
    }
    crate::reasons::tags_of(old)
        .into_iter()
        .fold(out, |out, t| md::add_tag(&out, &format!("#{t}")))
}

/// The stamped rows for `texts` on `name`'s board, each followed by `details`: created tag,
/// default priority, the `to` tag, `marker` tokens and an id per row when the registry gives
/// the project a `code`. The ids run consecutively from [`next_id`], so rows written in one
/// call never share one. A row naming a closed parent, in this project or another, goes under
/// the open row above it, or off it ([`crate::epics::Parents`]), saying so on stderr.
#[allow(clippy::too_many_arguments)]
pub(super) fn new_rows(
    p: &Profile,
    name: &str,
    proj_dir: &Path,
    texts: &[String],
    to: Option<V>,
    cur: Option<V>,
    marker: &[String],
    details: &[String],
) -> Result<Vec<String>> {
    let today = chrono::Local::now().date_naive();
    let code = project_map::Registry::load().and_then(|r| r.code(name));
    if code.is_none() {
        eprintln!(
            "(no id: '{name}' has no `code` in project-map.json trackers; the row is unaddressable by id)"
        );
    }
    if code.is_none() && texts.iter().any(|t| crate::epics::is_epic(t)) {
        bail!(
            "'{name}' has no `code` in project-map.json trackers, so an epic would get no id \
             for its stories' #of/<id> to name"
        );
    }
    let first = code.as_ref().map(|c| next_id_n(proj_dir, c));
    // One read of the tree for every parent the rows name, not one per row.
    let parents: Vec<String> = texts
        .iter()
        .filter_map(|t| crate::epics::parent_of(t))
        .collect();
    let ix = (!parents.is_empty()).then(|| crate::epics::Parents::of(p, proj_dir, &parents));
    let mut block = Vec::new();
    for (k, text) in texts.iter().enumerate() {
        let typed = md::one_priority(&format!("- [ ] {}", text.trim()));
        let typed = crate::reasons::priced(&typed)?;
        crate::reasons::refuse_bad("", &typed)?;
        crate::split_phase::refuse_row_text(&typed)?;
        projects::refuse_retired_tag("", &typed)?;
        let typed = relinked_row(&ix, typed);
        let mut line = md::stamp_line(&typed, today, today);
        if let Some(v) = to {
            line = project_sweep::retag(&line, v, Some(v) == cur).0;
        }
        if let (Some(code), Some(n)) = (&code, first) {
            line = md::add_marker(&line, &format!("id:{code}-{}", n + k as u64));
        }
        for m in marker {
            line = md::add_marker(&line, m);
        }
        block.push(line);
        block.extend(md::brief_lines("", details));
    }
    Ok(block)
}

/// `row` off a closed `#of/` parent by [`crate::epics::Parents::relink`], saying so on stderr.
fn relinked_row(ix: &Option<crate::epics::Parents>, row: String) -> String {
    let moved = ix
        .as_ref()
        .zip(crate::epics::parent_of(&row))
        .and_then(|(ix, q)| ix.relink(&q));
    let Some(moved) = moved else { return row };
    eprintln!("  {}", moved.why());
    moved.apply(&row)
}

/// The marker token on a row the triager filed today: `filed:YYYY-MM-DD`. The tiers line's
/// Filed today reads it back with [`filed_on`].
pub(crate) fn filed_token(day: chrono::NaiveDate) -> String {
    format!("filed:{}", day.format("%Y-%m-%d"))
}

/// The day a row was filed from an inbox, from its `filed:` marker token.
pub(crate) fn filed_on(line: &str) -> Option<String> {
    md::marker_token(line, "filed:")
        .filter(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok())
        .map(str::to_string)
}

/// Turn the lists waiting in this sheet's `## Inbox` into one line per ask
/// (`sheet::split_lists`), the first step of a triage sweep.
pub fn inbox_split(p: &Profile, name: &str) -> Result<i32> {
    let Some((path, content)) = sheet_and_content(p, name)? else {
        return Ok(0);
    };
    let (out, lists) = sheet::split_lists(&content, sheet::INBOX);
    if out != content {
        write_sheet(&path, &out)?;
    }
    crate::ingest::record_splits(p, name, &lists);
    Ok(0)
}

/// `notes ptask <name> inbox [--json]` - the lines waiting in `## Inbox`, oldest first:
/// TSV `path<TAB>line<TAB>text`, or one JSON array of `{line, raw, text, details, typed}`,
/// `typed` when the text already reads `type(area): title`.
pub fn inbox(p: &Profile, name: &str, json: bool) -> Result<i32> {
    let (path, lines) = match sheet_and_content(p, name)? {
        Some((path, content)) => (path, sheet::inbox_lines(&content)),
        None => (PathBuf::new(), Vec::new()),
    };
    if json {
        let rows: Vec<serde_json::Value> = lines
            .iter()
            .map(|l| {
                serde_json::json!({
                    "line": l.line, "raw": l.raw, "text": l.text, "details": l.details,
                    "typed": projects::is_typed(&l.text),
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(rows));
        return Ok(0);
    }
    for l in &lines {
        println!("{}\t{}\t{}", path.display(), l.line, l.text);
    }
    Ok(0)
}

/// What [`file`] does with an inbox line, and on which board: `project`'s (default the
/// line's own) in `lane`.
pub(crate) struct Filing {
    pub project: Option<String>,
    pub lane: Lane,
    /// The channel the line came in by: its agent-lane rows get `#requested`.
    pub want: Option<&'static str>,
    /// How the sweep decided it (`--why`), on the ingest event.
    pub why: Option<String>,
    pub how: How,
}

/// The two ways an inbox line becomes board rows. A line that asks for none leaves by
/// `ptask <name> inbox drop` ([`inbox_drop`]).
pub(crate) enum How {
    /// File it as these typed rows (more than one splits a pile; none files a typed line as
    /// written), aimed at `to`, each with `details` under it.
    Rows {
        texts: Vec<String>,
        to: Option<String>,
        details: Vec<String>,
    },
    /// It duplicates this open row: its words join that row as a detail line.
    Dup(String),
}

/// The 1-based sheet line of the line of `lines` that `pick` names: the first whose text holds
/// its words, or with `--exact` the one [`exact_line`] names.
pub(crate) fn picked_line(pick: &Pick, lines: &[sheet::InboxLine]) -> Result<Option<usize>> {
    match pick {
        Pick::Words(q) | Pick::Id(q) => Ok(lines
            .iter()
            .find(|l| l.text.to_lowercase().contains(q.as_str()))
            .map(|l| l.line)),
        Pick::Exact(whole) => exact_line(lines, whole),
    }
}

/// The inbox line `--exact` names: the first whose whole line (`raw`) is `whole`, else the one
/// open line whose whole words (`text`, as `ptask inbox` prints them) are. Words match no ticked or
/// started line, and words two open lines share are refused, so an edited line matches nothing.
fn exact_line(lines: &[sheet::InboxLine], whole: &str) -> Result<Option<usize>> {
    if let Some(l) = lines.iter().find(|l| l.raw == whole) {
        return Ok(Some(l.line));
    }
    let open = |l: &&sheet::InboxLine| {
        !["- [x]", "- [X]", "- [/]"]
            .iter()
            .any(|b| l.raw.starts_with(b))
    };
    let mut by_words = lines.iter().filter(open).filter(|l| l.text == whole);
    let Some(first) = by_words.next() else {
        return Ok(None);
    };
    if by_words.next().is_some() {
        bail!("more than one open inbox line reads '{whole}', so nothing was written: pass the whole line (`raw` of `ptask inbox --json`)");
    }
    Ok(Some(first.line))
}

/// `notes ptask <name> file <query> (--as "<type(area): title>"... | --dup <id>)` - take the
/// first inbox line matching `<query>` off `## Inbox` and onto a board, in one write per
/// sheet. `--as` files it as typed rows ([`new_rows`] stamps them, plus `filed:<today>`),
/// on `--project`'s sheet, owned by `--owner` when given (an `#agent` word in the line makes the
/// rows the agent's and stays off them); no `--as` files a line that is
/// typed already as written; `--dup` adds it to an open row. The human's words stay as a
/// `was: <words>` detail line (none when filed as written), with the line's own detail lines
/// after it. A row the grammar flags (a retired priority, two priorities, a retired tag) is
/// refused. This is the triager's one write path: it never edits a sheet.
///
/// Every refusal comes before the first write. When the line moves to another sheet, that
/// sheet is written first, so a failed second write leaves the line on both sheets (seen,
/// filed twice) and never on neither. The one write that may come before them is a standing
/// epic a row links to ([`link_standing`]), filed once every refusal has passed.
pub(crate) fn file(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    how: &Filing,
) -> Result<i32> {
    file_via(
        p,
        log,
        name,
        pick,
        how,
        FilePass::Fresh(crate::standing::SYSTEMS_BIN),
    )
}

/// Which pass of [`file_via`] this is. The second, after [`link_standing`] wrote an epic, files
/// the linked rows as they are and re-reads every sheet the epic may have changed.
pub(super) enum FilePass<'a> {
    /// Link each leaf to its system's standing epic through this systems command.
    Fresh(&'a str),
    /// File these rows, which a standing link already rewrote.
    Linked(Vec<String>),
}

impl FilePass<'_> {
    fn linked(&self) -> Option<&[String]> {
        match self {
            FilePass::Linked(rows) => Some(rows),
            FilePass::Fresh(_) => None,
        }
    }
}

/// [`file`] on the given [`FilePass`]: take the line off the inbox, choose its board, then file it as
/// rows or join it to the row it duplicates.
pub(super) fn file_via(
    p: &Profile,
    log: &Logger,
    name: &str,
    pick: &Pick,
    how: &Filing,
    pass: FilePass,
) -> Result<i32> {
    let Some((src, content)) = sheet_and_content(p, name)? else {
        bail!("'{name}' has no task sheet, so no inbox");
    };
    let at = picked_line(pick, &sheet::inbox_lines(&content))?;
    let Some((rest, line)) = at.and_then(|n| sheet::take_inbox(&content, |l| l.line == n)) else {
        eprintln!("no inbox line matches '{pick}' in {name}");
        return Ok(EXIT_NO_LINE);
    };
    let as_is = files_as_written(&how.how);
    let details = filing_details(&line, as_is);
    let dest = resolve_dest(p, name, how, &line.text, &src, &rest)?;
    let own = origin_item(&line.text).map_or_else(Vec::new, |i| crate::gate::rows_worked(p, &i));
    let dup_id = dup_target(&how.how, as_is, pass.linked(), &dest.base, &line, &own);
    let spec = RowSpec::of(&how.how, &details, as_is);
    let (new_dest, written) = match (dup_id.as_deref(), spec) {
        (Some(id), _) => join_row(&dest.base, &dest.path, id, &details)?,
        (None, Some(spec)) => match build_rows(p, log, &dest, &line, how, spec, &pass)? {
            Step::Ready { new_dest, written } => (new_dest, written),
            Step::Relink(rows) => return file_via(p, log, name, pick, how, FilePass::Linked(rows)),
            Step::Gated(why) => {
                eprintln!("{why}");
                return Ok(crate::gate::EXIT_GATED);
            }
            Step::Unready(why) => {
                eprintln!("{why}");
                return Ok(EXIT_INBOXED);
            }
        },
        (None, None) => unreachable!("a dup names its row"),
    };
    let filed = Filed {
        new_dest,
        written,
        dup_id,
    };
    commit_filing(log, name, &src, &rest, &dest, &filed)?;
    report_filing(p, name, how, &line, &dest, &filed);
    warn_filed(&filed);
    Ok(0)
}

/// Whether `how` files the line as written: rows with no `--as` texts.
pub(super) fn files_as_written(how: &How) -> bool {
    matches!(how, How::Rows { texts, .. } if texts.is_empty())
}

/// The detail lines every filing of `line` carries: the human's words as `was: <words>` (none
/// when filed as written), then the line's own detail lines.
pub(super) fn filing_details(line: &sheet::InboxLine, as_is: bool) -> Vec<String> {
    let was = (!as_is).then(|| format!("was: {}", without_origin(&line.text)));
    was.into_iter()
        .chain(line.details.iter().cloned())
        .collect()
}

/// The owner a filing of `line` gives its rows: an `#agent` word makes them the agent's (and
/// stays off them), else the owner the caller named.
pub(super) fn dest_lane(how: &Filing, line: &str) -> Lane {
    if matches!(how.how, How::Rows { .. }) && md::agent_tag(line) {
        Lane::Agent
    } else {
        how.lane
    }
}

/// Where a filing lands, and that sheet as it reads before the write.
struct Dest {
    lane: Lane,
    /// The board's project name: `--project`, else the inbox's own.
    name: String,
    proj: PathBuf,
    path: PathBuf,
    /// Whether it is the inbox's own sheet, so one write carries both.
    same: bool,
    /// Its content: the inbox sheet's `rest` when `same`, else read from disk.
    base: String,
}

/// The [`Dest`] for filing `line` off `name`'s inbox sheet `src` (whose content without the line
/// is `rest`), creating the lane's sheet when it has none.
fn resolve_dest(
    p: &Profile,
    name: &str,
    how: &Filing,
    line: &str,
    src: &Path,
    rest: &str,
) -> Result<Dest> {
    let lane = dest_lane(how, line);
    let name = how.project.as_deref().unwrap_or(name).to_string();
    let proj = projects::project_dir(p, &name)?;
    let path = ensure_task_sheet(&proj, &name)?;
    let same = same_sheet(src, &path);
    let base = if same {
        rest.to_string()
    } else {
        fs::read_to_string(&path)?
    };
    Ok(Dest {
        lane,
        name,
        proj,
        path,
        same,
        base,
    })
}

/// The rows a filing writes, as `--as` gave them: `texts` aimed at `to`, with `details` under each
/// (the filing's own, then `--as`'s), and whether the line is filed as written.
pub(super) struct RowSpec<'a> {
    pub texts: &'a [String],
    pub to: Option<&'a str>,
    pub details: Vec<String>,
    pub as_is: bool,
}

impl<'a> RowSpec<'a> {
    /// The spec of a Rows filing whose own detail lines are `details`; None for a dup.
    pub(super) fn of(how: &'a How, details: &[String], as_is: bool) -> Option<Self> {
        let How::Rows {
            texts,
            to,
            details: extra,
        } = how
        else {
            return None;
        };
        Some(RowSpec {
            texts,
            to: to.as_deref(),
            details: [details, extra.as_slice()].concat(),
            as_is,
        })
    }
}

/// What [`build_rows`] decided.
enum Step {
    /// The destination sheet with the rows in, and the rows as written.
    Ready {
        new_dest: String,
        written: Vec<String>,
    },
    /// A standing epic was filed: file again with these linked rows.
    Relink(Vec<String>),
    /// The intake gate refused the rows, for this reason.
    Gated(String),
    /// The door refused them (QUEUE.md "Board contract"): the line stays in the Inbox, for this reason.
    Unready(String),
}

/// The Rows filing on `dest`: the stamped block, then a standing link (which re-enters with the
/// linked rows), the follow-up gate, and a frozen window's interrupt lane, in that order.
fn build_rows(
    p: &Profile,
    log: &Logger,
    dest: &Dest,
    line: &sheet::InboxLine,
    how: &Filing,
    spec: RowSpec,
    pass: &FilePass,
) -> Result<Step> {
    let text = md::before_marker(&line.text);
    let texts = filing_texts(pass.linked(), spec.as_is, text, spec.texts)?;
    let to = spec.to.map(parse_to).transpose()?;
    let cur = version_in(&dest.proj, &dest.base);
    if let Some(v) = to {
        refuse_behind(v, cur)?;
    }
    let block = rows_block(p, dest, &texts, to, cur, &spec.details, how.want.is_some())?;
    let block = stamp_first_row(block, Cause::of(&line.raw).as_ref());
    // The door (QUEUE.md "Board contract"): the line stays in the Inbox until its rows are ready.
    if let Some((row, why)) = unready_block(dest.lane, &block) {
        let row = md::task_text(&row);
        return Ok(Step::Unready(format!(
            "not ready for the agent board: {row} ({why}), so it stays in the Inbox"
        )));
    }
    if let FilePass::Fresh(bin) = pass {
        if let Some(rows) = link_standing(p, log, &dest.name, &dest.proj, &texts, bin)? {
            return Ok(Step::Relink(rows));
        }
    }
    // On the rows a standing link leaves: the pass above re-enters here with them.
    if let Some(why) = followup_refusal(p, &dest.proj, dest.lane, line, &block, how)? {
        return Ok(Step::Gated(why));
    }
    // A frozen release window takes these rows only through its interrupt lane (window::route).
    let block = crate::window::admit(&dest.proj, cur, block);
    let new_dest = md::insert_under_heading(&dest.base, sheet::TASKS, &block);
    Ok(Step::Ready {
        new_dest,
        written: block,
    })
}

/// The stamped rows of `texts` for `dest` (open version `cur`), each with `details` under it,
/// tagged for a human's `want`; refused, before any write, when the grammar flags one.
fn rows_block(
    p: &Profile,
    dest: &Dest,
    texts: &[String],
    to: Option<V>,
    cur: Option<V>,
    details: &[String],
    want: bool,
) -> Result<Vec<String>> {
    refuse_epic_on_board(
        dest.lane,
        &texts.iter().map(String::as_str).collect::<Vec<_>>(),
    )?;
    let today = chrono::Local::now().date_naive();
    let block = new_rows(
        p,
        &dest.name,
        &dest.proj,
        texts,
        to,
        cur,
        &[filed_token(today)],
        details,
    )?;
    let block = stamp_wants(block, want, dest.lane);
    let block = crate::agent_sheet::stamp_owner(block, dest.lane);
    if let Some(why) = projects::row_findings(&block.join("\n"), false).first() {
        bail!("{why}, so nothing was filed");
    }
    Ok(block)
}

/// `block` with each open row tagged [`WANT_TAG`] when a human's want files it on the agent board.
pub(super) fn stamp_wants(block: Vec<String>, want: bool, lane: Lane) -> Vec<String> {
    let stamp = want && lane == Lane::Agent;
    block
        .into_iter()
        .map(|l| {
            if stamp && md::is_open_task(&l) {
                md::add_tag(&l, WANT_TAG)
            } else {
                l
            }
        })
        .collect()
}

/// A filing ready to write: the destination sheet, the lines it adds, and the row it joined.
struct Filed {
    new_dest: String,
    written: Vec<String>,
    dup_id: Option<String>,
}

/// The writes: the destination first, its ids, then the inbox sheet when it is another one, so a
/// failed second write leaves the line on both sheets and never on neither.
fn commit_filing(
    log: &Logger,
    name: &str,
    src: &Path,
    rest: &str,
    dest: &Dest,
    filed: &Filed,
) -> Result<()> {
    write_sheet(&dest.path, &filed.new_dest)?;
    note_ids(&dest.proj, &filed.written)?;
    if !dest.same {
        write_sheet(src, rest).map_err(|e| {
            anyhow::anyhow!(
                "{e}\n  the line was FILED on {} but is still in {}'s inbox - file it again with --dup",
                dest.path.display(),
                src.display()
            )
        })?;
    }
    log.info(
        "ptask",
        &format!(
            "filed from {name}'s inbox to {} ({})",
            dest.path.display(),
            dest.name
        ),
    );
    Ok(())
}

/// [`warn_long`] on what the filing leaves: the rows it wrote, or the row it joined, whose brief
/// took the line's details.
fn warn_filed(filed: &Filed) {
    match filed.dup_id.as_deref() {
        Some(id) => {
            let joined = |l: &str| md::row_id(l).as_deref() == Some(id);
            warn_long(edited_agent_row(&filed.new_dest, joined))
        }
        None => warn_long(open_rows(&filed.written)),
    }
}

/// The `filed` or `dup` ingest event, and what a caller reads on stdout: the line, the twin it
/// joined, the lines written.
fn report_filing(
    p: &Profile,
    name: &str,
    how: &Filing,
    line: &sheet::InboxLine,
    dest: &Dest,
    filed: &Filed,
) {
    let dup_id = filed.dup_id.as_deref();
    // A row joined without `--dup` was a model-written twin's.
    let twin = dup_id.filter(|_| !matches!(how.how, How::Dup(_)));
    let mut ev = crate::ingest::Event::new(
        if dup_id.is_some() { "dup" } else { "filed" },
        name,
        &dest.proj.file_name().unwrap_or_default().to_string_lossy(),
        &line.text,
    );
    ev.lane = dest.lane.name().into();
    ev.want = how.want.map(str::to_string);
    ev.why = crate::ingest::set(how.why.as_deref());
    ev.origin = carried_origin(&line.text).map(str::to_string);
    record_filed(&mut ev, dup_id, &filed.written);
    crate::ingest::record(p, &ev);
    println!("filed {}", line.text);
    if let Some(id) = twin {
        // The row the line joined, for a caller (the triager) whose later line repeats this one.
        println!("  twin of open row {id}");
    }
    for l in &filed.written {
        println!("  {l}");
    }
}

/// What the filing's event names: the row it joined (`dup_id`), else the first id and the words of
/// the rows it wrote.
pub(super) fn record_filed(
    ev: &mut crate::ingest::Event,
    dup_id: Option<&str>,
    written: &[String],
) {
    if let Some(id) = dup_id {
        ev.id = Some(id.to_string());
        return;
    }
    ev.id = written
        .iter()
        .find_map(|l| md::marker_token(l, "id:"))
        .map(str::to_string);
    ev.row = written
        .iter()
        .find(|l| md::row_id(l).is_some())
        .map(|l| crate::ingest::row_words(l));
}

/// `texts` with each leaf that has no `#of/`, and whose area is one of `name`'s systems
/// ([`crate::standing`]), tagged `#of/<id>` of that system's open standing epic. An epic the
/// human sheet lacks is filed there first, stamped and id'd like any row, and reported on stderr
/// (stdout is the row a caller reads its id from). None when no text changes: no leaf wants
/// a link, the project has no row code (an epic needs an id), or the system list is not to be
/// had, in which case the rows are written unlinked.
pub(super) fn link_standing(
    p: &Profile,
    log: &Logger,
    name: &str,
    proj_dir: &Path,
    texts: &[String],
    bin: &str,
) -> Result<Option<Vec<String>>> {
    let areas: Vec<Option<String>> = texts
        .iter()
        .map(|t| crate::standing::wants_link(t))
        .collect();
    if areas.iter().all(Option::is_none)
        || project_map::Registry::load()
            .and_then(|r| r.code(name))
            .is_none()
    {
        return Ok(None);
    }
    // The dir's name is the canonical project name, the one the systems list is keyed by.
    let canon = proj_dir
        .file_name()
        .map_or(name.into(), |n| n.to_string_lossy());
    let Some(systems) = crate::standing::systems(bin, &canon) else {
        return Ok(None);
    };
    let mut out = texts.to_vec();
    let mut changed = false;
    for (text, area) in out.iter_mut().zip(&areas) {
        let Some(system) = area
            .as_deref()
            .and_then(|a| crate::standing::system_of(&systems, a))
        else {
            continue;
        };
        let sheet = ensure_task_sheet(proj_dir, name)?;
        let content = fs::read_to_string(&sheet)?;
        let id = match crate::standing::find(&content, system) {
            Some(id) => id,
            None => {
                let cur = version_in(proj_dir, &content);
                let title = [crate::standing::title(system)];
                let block = new_rows(p, name, proj_dir, &title, None, cur, &[], &[])?;
                let id = md::row_id(&block[0]).context("a new standing epic got no id")?;
                write_sheet(
                    &sheet,
                    &md::insert_under_heading(&content, sheet::TASKS, &block),
                )?;
                note_ids(proj_dir, &block)?;
                log.info(
                    "ptask",
                    &format!("standing epic {id} filed on {} ({name})", sheet.display()),
                );
                crate::ingest::record(
                    p,
                    &crate::ingest::Event::row("added", name, "", Lane::Human.name(), &block[0]),
                );
                // No marker comment here: a caller merging stderr reads the first `id:` as its row's.
                eprintln!(
                    "standing epic {id} filed on {}: {}",
                    sheet.display(),
                    crate::standing::title(system)
                );
                id
            }
        };
        *text = md::add_tag(text, &format!("#of/{id}"));
        changed = true;
    }
    Ok(changed.then_some(out))
}

/// The next row id for a project: `<code>-<n>`, `n` one past the highest `id:<code>-N` on any
/// `.md` file under its dir (both lanes and `versions/`) and in its [`IDS`] file. A
/// dropped row keeps its id on the sheet and an archived one keeps it in `versions/`; a row
/// moved to another project, or deleted by hand, takes its id away, and [`IDS`] remembers it,
/// so an id is never reused.
pub(crate) fn next_id(proj_dir: &Path, code: &str) -> String {
    format!("{code}-{}", next_id_n(proj_dir, code))
}

/// The project's id high-water file, `<project>/.ids`: one `id:<code>-<n>` line per code,
/// the highest id it ever minted. Written by every verb that mints one ([`note_ids`]); synced
/// with the vault like the sheets.
pub(crate) const IDS: &str = ".ids";

/// Raise [`IDS`] to the highest id in `lines`, per code, when that is past what it holds.
/// Called after the sheet write, under [`lock`], so a failed write leaves a gap, never a reuse.
pub(super) fn note_ids(proj_dir: &Path, lines: &[String]) -> Result<()> {
    let split = |id: &str| {
        id.rsplit_once('-')
            .and_then(|(c, n)| Some((c.to_string(), n.parse::<u64>().ok()?)))
    };
    let path = proj_dir.join(IDS);
    // The sheet is already written, so an unreadable record is reported and left as it is:
    // stopping here would half-file the row, and a rewrite from nothing would lower the mark.
    let held = match md::read_or_empty(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("notes: id record not raised: {e:#}");
            return Ok(());
        }
    };
    let mut top: std::collections::BTreeMap<String, u64> = held
        .lines()
        .filter_map(|l| l.trim().strip_prefix("id:").and_then(split))
        .collect();
    let mut raised = false;
    for (code, n) in lines
        .iter()
        .filter_map(|l| md::row_id(l))
        .filter_map(|id| split(&id))
    {
        let held = top.entry(code).or_insert(0);
        if n > *held {
            *held = n;
            raised = true;
        }
    }
    if raised {
        let body: String = top.iter().map(|(c, n)| format!("id:{c}-{n}\n")).collect();
        md::write_atomic(&path, &body)?;
    }
    Ok(())
}

/// The write lock every `notes ptask` writer holds from its read to its write, and around id
/// minting: `<state_dir>/ptask.lock`, taken by [`Profile::lock`]. Without it two writers (a
/// dispatch pass and a session) read the same sheet, and the second write loses the first one's
/// row, or both mint one id.
/// A writer that also takes the outbox lock takes this one first (`outbox::move_line`).
pub(crate) const LOCK: &str = "ptask";

/// The number half of [`next_id`].
pub(super) fn next_id_n(proj_dir: &Path, code: &str) -> u64 {
    let needle = format!("id:{code}-");
    let mut max = 0u64;
    let mut stack = vec![proj_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(path);
            } else if path.extension().is_some_and(|x| x == "md")
                || path.file_name().is_some_and(|n| n == IDS)
            {
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                for (i, _) in text.match_indices(&needle) {
                    let digits: String = text[i + needle.len()..]
                        .chars()
                        .take_while(char::is_ascii_digit)
                        .collect();
                    max = max.max(digits.parse().unwrap_or(0));
                }
            }
        }
    }
    max + 1
}
