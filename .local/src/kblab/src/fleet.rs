//! The fleet nouns' backend leaves: each maps a fleet tool's own word onto the grammar
//! (`fleet-sessions explain` is `kblab session show`). A noun's action rows sit beside these in
//! the tree (`hold set`, `item cancel`), so no word here repeats a row's. Each entry goes when
//! its verb becomes a row or the tool is ported in process; a `Json::Gap` is a read the port
//! gives a `--json` (`kblab gaps`).

use hub_core::action_table::Confirm;

use crate::tree::{backend as b, Backend, Json};

#[rustfmt::skip]
pub const FLEET: &[Backend] = &[
    // item: agent-queue. Its state changes (start, cancel, return, requeue, reopen) and bump are rows;
    // `item cancel` runs `agent-queue drop` with no evidence. `item add` takes the item-add row's place
    // here: that row is the human's Add in the hub and agent-web, always from the human, and a session's
    // add needs agent-queue's own flags and its own `from` (ar-11073).
    b("item", "list", "agent-queue", &["list"], "[--state s] [--project p] [--json]", "The queue items, by state.", Json::Pass),
    b("item", "show", "agent-queue", &["show"], "<slug> [--json]", "One item: its file, state, PR and board row.", Json::Pass),
    b("item", "add", "agent-queue", &["add"], "[--running] --project p [--slug s] [--priority urgent|high|normal|low] [--tags \"t1 t2\"] [--weight heavy|light] [--after slug|row-id|outbox/slug[,...]] [--from source] [--row id] \"<task>\"", "Queue a task, or with --running record the one this session works; every agent-queue add flag passes.", Json::No),
    b("item", "where", "agent-queue", &["where"], "[<plan.md>|<row id>|<slug>]...", "Where each task is (inbox, board, queue, running, review, done) and what is wrong with how it was filed; exit 1 on any.", Json::No),
    b("item", "plan", "agent-queue", &["add", "--plan"], "<plan.md> [--dry-run] [--project p]", "Queue every open phase of a plan, each its own item.", Json::No),
    b("item", "set", "agent-queue", &["set"], "<slug> <key=value>...", "Set keys on an item's file.", Json::No),
    b("item", "tag", "agent-queue", &["tag"], "<slug> +<tag>|-<tag>...", "Add or take off tags under the queue lock, keeping the rest (a concurrent add is never lost).", Json::No),
    b("item", "drop", "agent-queue", &["drop"], "<slug> [--why <text>] [--as done|duplicate|moot] [--ask <id> | --quote <words> | --dup-of <slug> | --done-by <owner/repo#N>]", "Close an item that needs no run: its reason, or another item or a merged PR that covers it.", Json::No),
    b("item", "restore", "agent-queue", &["restore"], "<slug> [--why <text>]", "Put a dropped item back in the queue.", Json::No),
    // ask: agent-ask, with agent-propose's proposals and agent-request's repo notes under the
    // same noun (one noun for the three stores until they merge).
    b("ask", "list", "agent-ask", &["list"], "[project|--all] [--pending|--parked|--open|--answered]", "The asks, one TSV row each.", Json::Gap),
    b("ask", "show", "agent-ask", &["card"], "<id>", "One ask as the human reads it: question, options, recommendation, context.", Json::Gap),
    b("ask", "add", "agent-ask", &["post"], "--options a=..|b=.. [--recommend a] [--why ..] [--context ..] \"<question?>\"", "Post an ask to the human; prints its id.", Json::No),
    b("ask", "drop", "agent-ask", &["drop"], "<id> [reason...]", "Drop an ask.", Json::No),
    b("ask", "file", "agent-ask", &["show"], "<id>", "One ask's file as key: value lines, for a panel to read.", Json::Gap),
    b("ask", "seen", "agent-ask", &["delivery-seen"], "<id>", "A failed delivery was read: take it off the boards.", Json::No),
    b("ask", "wait", "agent-ask", &["wait-delivered"], "<id>", "Wait for an answer to go out, then print done, failed or its state.", Json::Gap),
    b("ask", "target", "agent-ask", &["target"], "[--reopen] <id>", "Where the asking session runs now, as an agent-panel jump target; --reopen starts an ended one.", Json::Gap),
    b("ask", "live", "agent-ask", &["live-sessions"], "", "The Claude session ids running now, one per line.", Json::Gap),
    b("ask", "titles", "agent-ask", &["titles"], "", "Session ids on stdin to \"<id> TAB <title>\" for each one with a title.", Json::Gap),
    b("ask", "proposals", "agent-propose", &["list"], "[--status s] [--stream s] [--json]", "What the analysis streams propose to the human.", Json::Pass),
    b("ask", "requests", "agent-request", &["list"], "[--json] [--dir D]", "This repo's draft request notes, file:line each.", Json::Pass),
    b("ask", "send", "agent-request", &["send"], "(--queue [--title T] | --session [--pane P]) [--dir D]", "Send this repo's draft notes as one queue item or into its Claude pane.", Json::No),
    // hold: agent-hold. set, release and an item's repo hold are rows.
    b("hold", "list", "agent-hold", &["list"], "[--kind k | --expired]", "The holds in force, one line each.", Json::Gap),
    b("hold", "show", "agent-hold", &["show"], "<resource>", "One hold's file.", Json::Gap),
    b("hold", "grant", "agent-hold", &["grant"], "<resource> [--ask <id>] <name>...", "Let the named sessions, rows or plans go while the hold stays.", Json::No),
    b("hold", "claim", "agent-hold", &["claim"], "<resource> [--by name] [--class c] \"<what>\"", "Take one session's exclusive use of a resource.", Json::No),
    b("fleet", "show", "agent-hold", &["show", "fleet"], "", "What each machine reads of the fleet hold.", Json::Gap),
    // session: fleet-sessions and sessions. Its stop, park, nudge and the rest are rows.
    b("session", "list", "fleet-sessions", &[], "[--fresh] [--json]", "Every live session, grouped by bucket, from the fleet state document.", Json::Pass),
    b("session", "show", "fleet-sessions", &["explain"], "<who>", "One session: its task, plan, PRs, where its time went, what it is doing.", Json::Gap),
    b("session", "verdicts", "fleet-sessions", &["close"], "[--json]", "Each session's close verdict (now, after a step, keep), close-now first.", Json::Pass),
    b("session", "search", "sessions", &["search"], "[-a] <term>", "Find past sessions by title, prompt, files or branch.", Json::Gap),
    // dispatch: fleet-dispatch. reap and restore are rows.
    b("dispatch", "list", "fleet-dispatch", &["suggest"], "[--json]", "The candidate board rows, ranked, with why and verdict.", Json::Pass),
    b("dispatch", "verdicts", "fleet-dispatch", &["report"], "", "The latest verdict per row: picked or skipped, and why.", Json::Swap(&["verdicts"])),
    b("dispatch", "promote", "fleet-dispatch", &["promote"], "--project P (--row ID | --raw LINE)", "Queue one board row as it stands.", Json::No),
    b("dispatch", "run", "fleet-dispatch", &["run"], "", "One dispatch pass: start what the gates allow, else fill from the board.", Json::No),
    // shepherd: fleet-shepherd.
    b("shepherd", "list", "fleet-shepherd", &["due"], "", "What a shepherd pass would move, one line each.", Json::Gap),
    b("shepherd", "run", "fleet-shepherd", &["run"], "", "One scheduled shepherd pass.", Json::No),
    // triage: fleet-triage.
    b("triage", "list", "fleet-triage", &["improve", "list"], "[--json]", "The live KPI claims: which row or item owns each.", Json::Pass),
    b("triage", "run", "fleet-triage", &["triage"], "[--causes | --coverage | --route <key>...]", "File one board row per failed or stalled runner, unit or tripped watch.", Json::No),
    // bench: fleet-bench.
    b("bench", "show", "fleet-bench", &["report"], "", "The live table, ETA accuracy so far, when the sampler last ran.", Json::Gap),
    b("bench", "eta", "fleet-bench", &["eta"], "[--json]", "The latest ETA per live session.", Json::Pass),
    b("bench", "kpi", "fleet-bench", &["kpi"], "[--json] [--vitals | --trend DAYS | --check [ERE]]", "The KPIs against their bars.", Json::Pass),
    b("bench", "headline", "fleet-bench", &["headline"], "", "The last 24h in one line.", Json::Gap),
    // usage: agent-usage.
    b("usage", "list", "agent-usage", &["rollup"], "[--project P] [--since E] [--until E]", "Per-project token and dollar totals.", Json::Gap),
    b("usage", "show", "agent-usage", &["session"], "<id> [--json]", "One session's usage rollup.", Json::Pass),
    b("usage", "burn", "agent-usage", &["burn"], "[--days N] [--top N] [--json]", "Where the tokens went: the costliest sessions and turns.", Json::Pass),
    b("usage", "cost", "agent-usage", &["fleet-cost"], "[--days N] [--json]", "The whole fleet's dollars: API cash and subscriptions.", Json::Pass),
    // acct: claude-acct.
    b("acct", "list", "claude-acct", &["status"], "[--json]", "Every account: window used, run-out, live sessions, burn.", Json::Pass),
    b("acct", "room", "claude-acct", &["room"], "[--source <name>] [--json]", "The account with room for an automatic start, or each one's verdict.", Json::Pass),
    b("acct", "pick", "claude-acct", &["pick"], "[name]", "The CLAUDE_CONFIG_DIR a new session would use.", Json::No),
    // land: agent-land.
    b("land", "merge", "agent-land", &[], "<pr> [--repo <owner>/<repo>] [--item <slug>] [--plan <file> --phase \"<text>\"]", "Wait for a PR's checks, merge it and record it on its item.", Json::No),
    b("land", "unjam", "agent-land", &["unjam"], "[<pr>...] [--anyway <pr>]... [--close] [--repo <owner>/<repo>]", "What holds a stuck merge queue; from the human's own terminal, force-merge the PRs named.", Json::No),
    // lease: fleet-lease. renew is a row.
    b("lease", "show", "fleet-lease", &["status"], "[--lease L] [--json]", "Who holds the lease, until when, on which remote.", Json::Pass),
    b("lease", "log", "fleet-lease", &["log"], "[--lease L]", "Each change of holder and each pin, oldest first.", Json::Gap),
    // watch: Sentinel's watch-companion-loop. recheck and resolve are rows.
    b("watch", "list", "watch-companion-loop", &["list"], "[--long]", "Every watch: state, last probe, next.", Json::Gap),
    b("watch", "show", "watch-companion-loop", &["list"], "<name>", "One watch, every field.", Json::Gap),
    b("watch", "hold", "watch-companion-loop", &["pause"], "<name>", "Pause a watch: the loop skips it until released.", Json::No),
    b("watch", "release", "watch-companion-loop", &["resume"], "<name>", "Resume a paused watch.", Json::No),
    // notify: agent-notify.
    b("notify", "send", "agent-notify", &[], "[options] \"<message>\"", "Page the human now, for what cannot wait.", Json::No),
    b("notify", "open", "agent-notify", &["open"], "", "Open the newest page.", Json::No),
    b("notify", "pick", "agent-notify", &["pick"], "", "Pick a page from a list and open it.", Json::No),
    b("notify", "triage", "agent-notify", &["triage"], "", "Triage the newest page.", Json::No),
    // release: release-state.
    b("release", "list", "release-state", &["show"], "[--json]", "Every project's release snapshot, exceptions first.", Json::Pass),
    b("release", "show", "release-state", &["show"], "<project> [--json]", "One project's release snapshot.", Json::Pass),
    b("release", "refresh", "release-state", &["refresh"], "[project...]", "Probe the release targets and write the snapshot.", Json::No),
    b("release", "changelog", "release-state", &["changelog"], "[--json|--list] <project> [tag]", "A project's changelog since its last tag, or at one.", Json::Pass),
    // factory: agent-core factory. check and diff are no standard verb: check judges the whole definition,
    // and diff compares a project with the base, which show of either one cannot.
    b("factory", "show", "agent-core", &["factory", "show"], "[project] [--json]", "The stages, routes, workers and gates a project runs on, and the file that set each value.", Json::Pass),
    b("factory", "diff", "agent-core", &["factory", "diff"], "<project> [--json]", "What a project changes from the base definition.", Json::Pass),
    b("factory", "check", "agent-core", &["factory", "check"], "[--json]", "Whether the base definition and every project file are valid; exit 1 naming each fault.", Json::Pass),
    // setting: settings and machine-mode. set, end, promote and mode-set are rows.
    b("setting", "list", "settings", &[], "[--group G] [--json]", "Every setting: value in force, source, default, bounds.", Json::Pass),
    b("setting", "show", "settings", &["get"], "<key>", "The value in force for one key.", Json::Gap),
    b("setting", "history", "settings", &["history"], "[key] [--json]", "Every set and end of a key, oldest first.", Json::Pass),
    b("setting", "mode", "machine-mode", &[], "[<mode> | next | auto | hours | undo] [--json]", "This machine's mode: how much of it background work may use.", Json::Pass),
    // lessons: lessons.
    b("lessons", "list", "lessons", &["pick"], "[-n N] <file> [text...]", "The lessons in a file that fit the text.", Json::Gap),
    b("lessons", "archive", "lessons", &["archive"], "[--days N] [--dry-run] [dir]", "Move stale lessons no session used to the archive.", Json::No),
    // memory: mem0. It has no `list`: the server answers one with its 20 oldest rows only.
    b("memory", "search", "mem0", &["search"], "[-n N] <words>", "The mem0 memories closest to the words, across projects: id, score, text.", Json::Pass),
    b("memory", "show", "mem0", &["show"], "<id>", "One memory.", Json::Pass),
    b("memory", "add", "mem0", &["add"], "<fact>", "Store a fact that spans projects, as written, and print its id.", Json::No),
    b("memory", "set", "mem0", &["set"], "<id> <fact>", "Replace a memory's text.", Json::No),
    b("memory", "drop", "mem0", &["drop"], "<id>", "Delete a memory, printing it first.", Json::No).asks(Confirm::Once),
    // recall: claude-recall, and sessions plans.
    b("recall", "list", "claude-recall", &["list"], "[--project P] [--limit N]", "Past transcripts, newest first.", Json::Gap),
    b("recall", "show", "claude-recall", &["show"], "<session id or prefix>", "One transcript.", Json::Gap),
    b("recall", "search", "claude-recall", &["search"], "<term> [--project P] [--since YYYY-MM-DD]", "Search every transcript.", Json::Gap),
    b("recall", "plans", "sessions", &["plans"], "[--days N] <topic>", "The plans on a topic: phases, results, epic.", Json::Gap),
    // day: day-log.
    b("day", "show", "day-log", &["show"], "[--date D] [--json]", "What a day merged, what waits on you, and the fleet's telemetry.", Json::Swap(&["json"])),
    b("day", "week", "day-log", &["week"], "[--date D] [--json | --line]", "What moved: 7 finished days against the 7 before.", Json::Pass),
];
