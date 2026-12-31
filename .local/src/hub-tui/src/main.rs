//! `hub`: the hub boards as terminal tabs, in one tmux window (hub:board, hub.conf). tmux
//! Prefix i lands on Home through `hub tab`. Usage, keys and
//! troubleshooting: README.md.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses,
// and on a pub item only tests call (a bin exports nothing, so pub hides no caller).
#![warn(unused_crate_dependencies, dead_code_pub_in_binary)]

mod actmenu;
mod alertstab;
mod app;
mod board;
mod builds;
mod controls;
mod coststab;
mod coveragetab;
mod datatable;
mod fit;
mod fleet;
mod fleettab;
mod flowgates;
mod flowline;
mod fmt;
mod focustab;
mod hometab;
mod infrapage;
mod infratables;
mod innertabs;
mod jobs;
mod laddertab;
mod lanestab;
mod logtab;
mod machinetab;
mod outboxtab;
mod overviewtab;
mod pagedraw;
mod pipetab;
mod pooltab;
mod printonce;
mod projtab;
mod proptab;
mod queuetab;
mod releases;
mod reportstab;
mod schedules;
mod settingstab;
mod tabreq;
mod tasktab;
mod tokens;

use std::io::Write;
use std::sync::mpsc;

use app::{App, Msg, Tab, PROM_REFRESH};
use fit::plain;
use notify::{RecursiveMode, Watcher};

const USAGE: &str = "usage: hub [--once] [--popup] [--tab TAB]
       hub tab TAB
       hub tab projects [NAME]
       hub tab sessions [runners/RUNNER | sessions/ID | INNER]
       hub actions --since WHEN [--json | --records]
       hub phone --json
       hub cards --json
       hub vitals [--json]
       hub scorecard --md | --json
       hub needs --json | --page
       hub ui-text --json
       hub conversation ID [--before N | --after N] --limit N
       hub bar --json
       hub alerts --reasons --json
       hub providers --json
       hub booked --json
       hub ci [--pods | --json | --pool-match SECS]
       hub ci pass [--since WHEN] [--until WHEN] [--branch B]
       hub ci hosts [--since WHEN] [--until WHEN] [--last N]
       hub briefing --json | --md [--agents-md FILE] [--since WHEN]
       hub projects --json
       hub projects --page NAME | --status NAME
       hub board --json
       hub transcript PATH --uses
       hub releases --json | check
       hub quarantine soon
       hub tabs
  TAB     a tab id (`hub tabs` lists them), or a retired name (hub_core::layout::RETIRED)
          that lands on its new tab, on the section it became when it became one
  --once  print the page(s) as plain text at $COLUMNS and exit (1 when Prometheus failed)
  --popup a floating window: Esc with nothing left to close quits
  --tab   start on this page; with --once, print only it ('projects NAME' prints that card
          over its rows, 'sessions runners/RUNNER' that runner's page)
  tab     ask the running hub to show TAB (the next hub to start takes it when none runs);
          projects takes a project: `hub tab projects agent-runtime` opens its rows (a name
          no card has opens every project's rows searched for it, as `/` would); sessions takes
          `runners/RUNNER` (`hub tab sessions runners/inbox-triage` opens its page, as the
          retired `fleet RUNNER` does), `sessions/ID` a session or an inner tab, flow an
          item's slug, and board a row's `id:=ar-1`: what each link in hub_core::links opens
  tabs    the landed tabs as id<TAB>title<TAB>question, in layout order (control-menu)
  ci      the CI runners board: one line per slot and queued job (hub_core::ci); --json gives it
          whole; --pool-match SECS gives fleet-bench the runners that fit the jobs waiting SECS
          or longer, as metric<TAB>label<TAB>value rows. Exits 1 when Prometheus failed
  ci pass the one CI pass rate (agent_core::ci::verdict) of the run ledger's runs created in
          [WHEN, WHEN) (epoch seconds or RFC 3339; default the last 24h), on one branch with
          --branch, as JSON keyed <forge>:<repo>: runs, green, pass (0..1), and the same per
          workflow. day-log reads it. Exits 1 when the ledger cannot be read
  ci hosts the same verdict over jobs: each runner group's (its name less the slot number, so
          aws-burst-1-unity-pool; an ARC pod its scale set) last N (default 50) jobs that
          completed before WHEN (default now) in the job archive, GitHub-hosted left out, as
          JSON keyed by the group: runs, green, pass (0..1). With --since, a group with no job
          completed since WHEN (a retired host) is left out. day-log reads it. Exits 1 when the
          archive cannot be read
  cards   the status cards as the Tilecast widget document agent-web serves at /widget.json:
          every card, one section each, with `updated_at`, read cold; the cards' whole numbers come
          from agent-web's `/widget.json?figures=true`, over the reads it keeps
  phone   the phone widget's rows as {state, rows}: what agent-mqtt-publish sends Home Assistant
  needs   Home's NEEDS YOU as {needs, decisions, parked, errors, figures}, ranked, each row with the score it
          counted; `decisions` and `parked` are the asks behind the Decide and Parked parts; figures are the
          Needs you card's whole numbers (needs_headline, needs_only_you, needs_decide, needs_parked, ...)
          --page sends one grouped page for the new critical asks that hold work, over the
          bar in channels.toml [pager.needs], and once more for an ask still open in its
          repage window (hub-needs-page.service runs it after every fleet-state pass); a decision (an ask
          below critical, a plan approval) waits for the briefing's daily Decisions batch
  ui-text every text Home, the board, the projects cards and the briefing send, one JSON line each
          ({ts, path, role, text}), what comms-lint grades under its `ui` channel
  conversation
          up to N events of what ended session ID said, as the page /api/transcript serves, from the
          log its harness kept on this machine (hub_core::conversation); null when it kept none.
          agent-web asks it of the other machines for a session it keeps nothing of. Exits 1 when a
          log could not be read
  bar     what the queue and sessions chip hovers lay out as {as_of, sessions, ready,
          candidates, drain, hosts, chain, errors} (hub_core::bar); chain is one node per stage
          (In, Board, Q, sessions, CI, Done) with its count, tone and dropdown rows. Also: live
          sessions worst first, the items ready
          to start in start order, the top cleared board candidates; agent-mqtt-publish sends it
          retained as summary/bar. A source it could not read is in errors and the exit is still 0
  providers the third-party services we depend on as {at, error, level, says, rows}
          (hub_core::providers): provider-status --json, kept 5 minutes on this machine. The
          waybar providers chip reads it
  booked  what every k3s node owes its pods as {node: {cpu, cpu_alloc, mem, mem_alloc}}: every
          pod's CPU (cores) and memory (bytes) requests against the node's allocatable, CI node
          or not (hub_core::jobpods::nodes_booked). fleet-dispatch's worker room reads it. Exits
          1 when Prometheus or kube-state-metrics did not answer
  briefing the human overview (what needs you, what landed, a line per project, builds and
          releases, overnight, money) for the window from WHEN (epoch seconds or RFC 3339, default 12h ago); --md is
          the file agentctl-briefing writes as briefing.md, and --agents-md FILE writes the agent
          briefing (what needs you, one line per area: Infra, Sessions, Workers overnight,
          Nightly, Delivery, Costs, and the detail) from the same read. Exits 1 when a source
          could not be read (the output says which)
  projects every project's card as {cards, unlinked, errors}, each card with its summary line
          and in_flight
  projects --page NAME
          one project's page, what its card shows when opened: the flow line, what needs you,
          the epics by system with each system's criteria, the next stage and shipped versions
  projects --status NAME
          the project's numbers as one line of prose: its state, each system's current wave and
          its percent, the version's release window and the next stage's gate. Exits non-zero
          when a source it says could not be read
  board   the task feed as {today, heads, hints, rows, done, errors}: each open row with its
          forecast day and queue state, one head line per project and the words beside each
          sheet row (what nvim draws as virtual text over a project sheet)
  transcript PATH
          one page of the Claude transcript at PATH on this machine as {events, start, end}
          (hub_core::transcript): the last LIMIT events, those before byte offset N, or those
          after it. agent-web runs it on the host an ended session ran on, where its transcript
          is. Exits 3 when the file is gone, 1 when it cannot be read
  transcript PATH --uses
          the skills it called and the models that answered, counted, as {skills, models}: what
          the session page runs on that host for its Model and Skills parts
  releases --json
          the Releases tab's read as JSON: every app with its channels and its release history
          (each tag's PRs, board rows and the deploys it reached, hub_core::release_graph);
          fleet-bench reads it. Exits 1 when a source could not be read
  releases check
          one line per place the stores disagree: a PR an item or a tag names that the PR store
          lacks, a bare pr:N on a project with no one repo, a deploy naming a run the runs ledger
          lacks. Exits 1 when it prints a line or a store could not be read
  quarantine soon
          each owner row whose quarantine entries end within hub_core::quarantine::SOON_DAYS
          of today and have not ended, soonest first, as repo<TAB>row<TAB>entries<TAB>ends<TAB>
          days_left (quarantine.json, which schedules-sync writes; the quarantine-expiry watch
          reads it). No file prints nothing. Exits 2 when the file cannot be read, or when a
          lane's last read failed (an `unreadable: <repo>:` stderr line; its old rows are not
          listed, the other lanes' are), 1 when an end is not a date (the other rows still print)
  actions what the fleet's machinery did since WHEN (epoch seconds or RFC 3339): counts per
          actor and the escalations, trips and failed runs, or {actions, counts, errors} with
          --json. Exits 1 when a ledger could not be read.";

/// A verb's command: its arguments after the verb in, its exit code out.
type Verb = fn(Vec<String>) -> i32;

/// The verbs that take their own arguments and exit with their own code.
const VERBS: [(&str, Verb); 15] = [
    ("actions", actions),
    ("booked", booked),
    ("cards", cards),
    ("conversation", conversation),
    ("phone", phone),
    ("vitals", vitals),
    ("scorecard", scorecard),
    ("briefing", briefing),
    ("ci", ci),
    ("needs", needs),
    ("ui-text", ui_text),
    ("providers", providers),
    ("releases", releases_cmd),
    ("quarantine", quarantine_cmd),
    ("transcript", transcript_cmd),
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (first, rest) = match args.split_first() {
        Some((f, r)) => (f.as_str(), r),
        None => ("", &[][..]),
    };
    if first == "tab" {
        return tab_cmd(rest);
    }
    if let Some((_, run)) = VERBS.iter().find(|(v, _)| *v == first) {
        std::process::exit(run(rest.to_vec()));
    }
    match first {
        "tabs" => return tabs_cmd(),
        "projects" => return projects_cmd(rest),
        "board" => {
            return json_cmd(rest, &["--json"], || {
                hub_core::sheet_view::gather().to_string()
            })
        }
        "alerts" => return json_cmd(rest, &["--reasons", "--json"], alert_reasons),
        "bar" => return json_cmd(rest, &["--json"], bar_json),
        _ => {}
    }
    let Some(launch) = launch_flags(&args) else {
        return;
    };
    if launch.once {
        std::process::exit(print_once(launch.tab));
    }
    // A request left while no hub ran (the binding that started this window) wins over --tab.
    let start = tabreq::take(&tabreq::dir())
        .or(launch.tab)
        .unwrap_or((Tab::Home, None));
    if let Err(e) = tui(start, launch.popup) {
        die(&format!("hub: {e}"));
    }
}

/// `hub tab <name> [word]`: leave a request for the running hub.
fn tab_cmd(words: &[String]) {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (t, q) = tabreq::parse(&words.join(" ")).unwrap_or_else(|| die(USAGE));
    // Every tab but these takes a word: what a link's `tab_args` names (hub_core::links).
    if q.is_some() && matches!(t, Tab::Home | Tab::Schedules) && words.len() > 1 {
        die(USAGE)
    }
    if let Err(e) = tabreq::request(&tabreq::dir(), t, q.as_deref()) {
        die(&format!("hub tab: {e}"));
    }
}

fn tabs_cmd() {
    for t in &hub_core::layout::TABS {
        println!("{}\t{}\t{}", t.id, t.title, t.question);
    }
}

/// `hub projects --json`, or `--page <name>` / `--status <name>`.
fn projects_cmd(rest: &[String]) {
    if let [flag, name] = rest {
        let sys = hub_core::session_actions::System;
        let now = hub_core::jobs::now();
        let out = match flag.as_str() {
            "--page" => hub_core::page::named(&sys, name, now)
                .map(|p| hub_core::page::to_json(&p).to_string()),
            "--status" => hub_core::page::status(&sys, name, now),
            _ => die(USAGE),
        };
        match out {
            Ok(s) => println!("{s}"),
            Err(e) => die(&format!("hub projects {flag}: {e}")),
        }
        return;
    }
    json_cmd(rest, &["--json"], || {
        hub_core::projects::to_json(&hub_core::projects::gather()).to_string()
    });
}

/// A verb whose only form is a fixed flag list: any other arguments are a usage error.
fn json_cmd(rest: &[String], flags: &[&str], out: impl FnOnce() -> String) {
    if rest != flags {
        die(USAGE);
    }
    println!("{}", out());
}

/// No watch directory (the laptop) is an answer with no watches and its cause, not a failure:
/// a failed run is a hub that could not answer at all.
fn alert_reasons() -> String {
    match hub_core::alerts::watch_reasons() {
        Ok(r) => serde_json::json!({ "reasons": r }).to_string(),
        Err(e) => serde_json::json!({ "reasons": {}, "error": e }).to_string(),
    }
}

fn bar_json() -> String {
    serde_json::to_string(&hub_core::bar::document()).unwrap_or_default()
}

/// What the flags of a plain `hub` start ask for.
struct Launch {
    once: bool,
    popup: bool,
    tab: Option<tabreq::Req>,
}

/// None when `--help` was printed.
fn launch_flags(args: &[String]) -> Option<Launch> {
    let mut launch = Launch {
        once: false,
        popup: false,
        tab: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--once" => launch.once = true,
            "--popup" => launch.popup = true,
            "--tab" => {
                launch.tab = Some(
                    it.next()
                        .and_then(|t| tabreq::parse(t))
                        .unwrap_or_else(|| die(USAGE)),
                )
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return None;
            }
            _ => die(USAGE),
        }
    }
    Some(launch)
}

/// `hub actions`: hub-core's actions reader, so the briefing's digest is Log's Actions section's.
/// `--records` streams the whole window as JSONL, one action or reject per line, with none
/// capped: comms-lint's `fleet-log` channel reads it.
fn actions(args: Vec<String>) -> i32 {
    let (mut since, mut json, mut records) = (None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--since" => since = it.next().and_then(|s| parse_since(s)),
            "--json" => json = true,
            "--records" => records = true,
            _ => die(USAGE),
        }
    }
    let since = since.unwrap_or_else(|| die(USAGE));
    let (items, err) = hub_core::actions::queue_items();
    let paths = hub_core::actions::Paths::from_env();
    let mut g = if records {
        hub_core::actions::window(&paths, since, &items)
    } else {
        hub_core::actions::gather(&paths, since, &items)
    };
    g.errors
        .extend(err.map(|e| hub_core::display::Shown::note(&e)));
    if records {
        // Each action as its ledger wrote it (`Action::record`): comms-lint's fleet-log channel
        // grades the writer's own words, not the page's cleaned line.
        let lines = g
            .actions
            .iter()
            .map(|a| a.record().and_then(|v| serde_json::to_string(&v)));
        for line in lines.chain(g.rejects.iter().map(serde_json::to_string)) {
            println!("{}", line.unwrap_or_default());
        }
        g.errors
            .iter()
            .for_each(|e| eprintln!("hub actions: {}", e.full()));
    } else if json {
        println!("{}", serde_json::to_string(&g).unwrap_or_default());
    } else {
        print!("{}", hub_core::actions::digest(&g));
    }
    i32::from(!g.errors.is_empty())
}

/// `hub booked --json`: what every k3s node owes its pods, `{node: {cpu, cpu_alloc, mem, mem_alloc}}`
/// (`hub_core::jobpods::nodes_booked`: CPU in cores, memory in bytes, every pod's request against
/// allocatable). fleet-dispatch's worker room reads it. Exits 1, saying why, when it is unread.
fn booked(args: Vec<String>) -> i32 {
    if args != ["--json"] {
        die(USAGE);
    }
    match hub_core::jobpods::read_nodes() {
        Ok(by) => {
            let doc: serde_json::Map<String, serde_json::Value> = by
                .into_iter()
                .map(|(n, b)| {
                    let v = serde_json::json!({"cpu": b.cpu, "cpu_alloc": b.cpu_alloc, "mem": b.mem, "mem_alloc": b.mem_alloc});
                    (n, v)
                })
                .collect();
            println!("{}", serde_json::Value::Object(doc));
            0
        }
        Err(e) => {
            eprintln!("hub booked: {e}");
            1
        }
    }
}

/// `hub providers --json`: `hub_core::providers`' answer, which the waybar providers chip reads.
fn providers(args: Vec<String>) -> i32 {
    if args != ["--json"] {
        die(USAGE);
    }
    println!(
        "{}",
        hub_core::kept::read::<hub_core::providers::Providers>().doc()
    );
    0
}

/// `hub conversation ID [--before N | --after N] --limit N`: a page of what an ended session said, from
/// this machine's own stores, or null.
fn conversation(args: Vec<String>) -> i32 {
    let Some((id, want)) = hub_core::conversation::asked(&args) else {
        die(USAGE);
    };
    let page = hub_core::conversation::of(id, want);
    match page.and_then(|p| serde_json::to_string(&p).map_err(|e| e.to_string())) {
        Ok(json) => {
            println!("{json}");
            0
        }
        Err(e) => {
            eprintln!("hub conversation: {e}");
            1
        }
    }
}

/// `hub ui-text --json`: every text the pages agent-web and the TUI draw send, one JSON object per
/// line ({ts, path, role, text}), what comms-lint grades under its `ui` channel
/// (`hub_core::display::walk`). Home, the board, the projects cards and the briefing are read as
/// their own commands read them; a source that could not be read adds no text.
fn ui_text(args: Vec<String>) -> i32 {
    if args != ["--json"] {
        die(USAGE);
    }
    let (state, queue, board, infra) = hub_core::home::gather(false);
    let now = chrono::Utc::now().timestamp();
    let home = hub_core::home::build(
        Some(&state),
        Some(&queue),
        Some(&board),
        infra.as_ref(),
        hub_core::jobs::now(),
    );
    let since = now - hub_core::briefing::DEFAULT_WINDOW_SECS;
    let briefing = hub_core::briefing::build(&hub_core::briefing::gather(since, now));
    let pages = [
        ("home", serde_json::to_value(&home).unwrap_or_default()),
        ("board", hub_core::sheet_view::gather()),
        (
            "projects",
            hub_core::projects::to_json(&hub_core::projects::gather()),
        ),
        (
            "briefing",
            serde_json::to_value(&briefing).unwrap_or_default(),
        ),
    ];
    let ts = chrono::Local::now().to_rfc3339();
    for r in hub_core::display::records(&pages, &ts) {
        println!("{r}");
    }
    // A page that could not be read has no texts, so say so: a grade over fewer pages is not clean.
    let mut failed = briefing.errors.clone();
    if let Err(e) = &board {
        failed.push(hub_core::display::Shown::note(&format!("board: {e}")));
    }
    for f in &failed {
        eprintln!("hub ui-text: could not read {}", f.full());
    }
    i32::from(!failed.is_empty())
}

/// `hub needs --json`: NEEDS YOU as Home ranks it. `--page`: the pager over it, with no
/// Prometheus read (red-now rows never page). Exits 1 when the page could not be decided or sent.
fn needs(args: Vec<String>) -> i32 {
    let page = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--json"] => false,
        ["--page"] => true,
        _ => die(USAGE),
    };
    let (state, queue, board, infra) = hub_core::home::gather(!page);
    let home = hub_core::home::build(
        Some(&state),
        Some(&queue),
        Some(&board),
        infra.as_ref(),
        hub_core::jobs::now(),
    );
    if !page {
        // `figures` are the Needs you card's whole numbers (`widget_doc::figures` names them the
        // same). They are counted over what was read, so a failed read leaves them in
        // and lists itself in `errors`: a reader that must not show a clean 0 checks that.
        let mut card = hub_core::cards::needs(&home);
        card.error = None;
        let figures = hub_core::widget_doc::figures(&[card]);
        // `decisions` and `parked` are the rows behind the Decide and Parked figures: with `needs`,
        // every open ask is listed once.
        let out = serde_json::json!({
            "needs": home.needs,
            "decisions": home.decisions,
            "parked": home.parked,
            "errors": home.errors,
            "figures": figures,
        });
        println!("{out}");
        return 0;
    }
    let paths = match hub_core::pager::Paths::from_env() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("hub needs --page: {e}");
            return 1;
        }
    };
    let now = chrono::Utc::now().timestamp();
    match hub_core::pager::run(
        &home.needs,
        home.errors.is_empty(),
        now,
        &paths,
        &hub_core::session_actions::System,
    ) {
        Ok(Some(p)) => {
            println!("paged ({}): {}", p.priority, p.text.full());
            0
        }
        Ok(None) => 0,
        Err(e) => {
            eprintln!("hub needs --page: {e}");
            1
        }
    }
}

/// `hub ci pass`: the pass rate of the ledger's runs over a window, by repo and workflow.
fn ci_pass(args: &[String]) -> i32 {
    let now = chrono::Utc::now().timestamp();
    let (mut since, mut until, mut branch) = (now - 86400, now, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next().unwrap_or_else(|| die(USAGE));
        match a.as_str() {
            "--since" => since = parse_since(v).unwrap_or_else(|| die(USAGE)),
            "--until" => until = parse_since(v).unwrap_or_else(|| die(USAGE)),
            "--branch" => branch = Some(v.as_str()),
            _ => die(USAGE),
        }
    }
    let paths = hub_core::builds::Paths::from_env();
    let text = match std::fs::read_to_string(&paths.ledger) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("hub ci pass: {}: {e}", paths.ledger.display());
            return 1;
        }
    };
    let (rows, _) = hub_core::builds::parse(&text, now);
    let report = hub_core::builds::pass_by_repo(&rows, since, until, branch);
    println!("{}", serde_json::to_string(&report).unwrap_or_default());
    0
}

/// `hub ci hosts`: the pass rate of each runner group's last jobs, from the job archive.
fn ci_hosts(args: &[String]) -> i32 {
    let (mut since, mut until, mut last) = (None, chrono::Utc::now().timestamp(), 50);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next().unwrap_or_else(|| die(USAGE));
        match a.as_str() {
            "--since" => since = Some(parse_since(v).unwrap_or_else(|| die(USAGE))),
            "--until" => until = parse_since(v).unwrap_or_else(|| die(USAGE)),
            "--last" => {
                last = v
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .unwrap_or_else(|| die(USAGE))
            }
            _ => die(USAGE),
        }
    }
    if since.is_some_and(|s| s >= until) {
        die(USAGE);
    }
    let paths = hub_core::builds::Paths::from_env();
    let text = match hub_core::builds::read_text(&paths.jobs) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("hub ci hosts: {e}");
            return 1;
        }
    };
    let report = match hub_core::builds::pass_by_runner(&text, since, until, last) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("hub ci hosts: {}: {e}", paths.jobs.display());
            return 1;
        }
    };
    println!("{}", serde_json::to_string(&report).unwrap_or_default());
    0
}

/// `hub ci`: the CI runners board as text, JSON, or fleet-bench's pool-match rows.
fn ci(args: Vec<String>) -> i32 {
    match args.first().map(String::as_str) {
        Some("pass") => return ci_pass(&args[1..]),
        Some("hosts") => return ci_hosts(&args[1..]),
        _ => {}
    }
    enum Mode {
        Text(bool),
        Json,
        PoolMatch(i64),
    }
    let mode = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => Mode::Text(false),
        ["--pods"] => Mode::Text(true),
        ["--json"] => Mode::Json,
        ["--pool-match", secs] => match secs.parse() {
            Ok(secs) => Mode::PoolMatch(secs),
            Err(_) => die(USAGE),
        },
        _ => die(USAGE),
    };
    let infra = hub_core::infra::gather();
    if !infra.ok {
        eprintln!(
            "hub ci: {}",
            infra
                .error
                .as_ref()
                .map(|e| e.full())
                .unwrap_or("Prometheus did not answer")
        );
        return 1;
    }
    match mode {
        Mode::Text(pods) => {
            let p = fmt::Palette { no_color: true };
            for l in board::ci_runners(&infra, p, 120, pods) {
                println!("{}", plain(&l));
            }
        }
        Mode::Json => println!("{}", serde_json::to_string(&infra.ci).unwrap_or_default()),
        Mode::PoolMatch(secs) => print!("{}", hub_core::ci::pool_match_rows(&infra, secs)),
    }
    0
}

/// `hub briefing`: hub-core's briefing over the window from `--since`.
fn briefing(args: Vec<String>) -> i32 {
    let (mut since, mut md, mut agents) = (None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--since" => {
                since = Some(
                    it.next()
                        .and_then(|s| parse_since(s))
                        .unwrap_or_else(|| die(USAGE)),
                )
            }
            "--json" => md = Some(false),
            "--md" => md = Some(true),
            "--agents-md" => agents = Some(it.next().unwrap_or_else(|| die(USAGE)).clone()),
            _ => die(USAGE),
        }
    }
    let md = md.unwrap_or_else(|| die(USAGE));
    let now = chrono::Utc::now().timestamp();
    let since = since.unwrap_or(now - hub_core::briefing::DEFAULT_WINDOW_SECS);
    let b = hub_core::briefing::build(&hub_core::briefing::gather(since, now));
    if let Some(path) = agents {
        if let Err(e) = std::fs::write(&path, b.agents_markdown()) {
            eprintln!("hub: {path}: {e}");
            return 2;
        }
    }
    if md {
        print!("{}", b.markdown());
    } else {
        println!("{}", serde_json::to_string(&b).unwrap_or_default());
    }
    i32::from(!b.errors.is_empty())
}

/// `hub cards --json`: the document agent-web serves at `/widget.json` (`hub_core::widget_doc`),
/// over the reads `--once` makes for the Overview, so a card is the same on every surface. Taps carry
/// `AGENT_WEB_BASE_URL` as they do there; a card whose read failed says NO DATA in the document.
/// Every read here runs cold, 28s to 58s at load 45, so a reader of the cards' whole numbers takes
/// agent-web's `/widget.json?figures=true`, the same document over its kept reads, with `figures`
/// (agent-mqtt-publish's summary/cards, ar-6913; hub-figure, ar-7576).
fn cards(args: Vec<String>) -> i32 {
    if args != ["--json"] {
        die(USAGE);
    }
    let (tx, _rx) = mpsc::channel();
    let mut a = App::new(Tab::Home, tx);
    let sys = &hub_core::session_actions::System;
    // Side by side, as `read_cards_now` reads the rest: in turn they were 11s at load 17.
    std::thread::scope(|s| {
        let files = &a.files;
        let proposals = s.spawn(|| hub_core::proposals::read(sys));
        let pipeline = s.spawn(hub_core::pipeline::read);
        let boards = s.spawn(|| app::Boards::read(files, None));
        let queue = s.spawn(|| hub_core::queue::Queue::read(sys));
        let infra = s.spawn(hub_core::infra::gather);
        let tasks = s.spawn(|| hub_core::tasks::feed(sys));
        // A read that panicked fails the run, as it did when they ran in turn.
        fn got<T>(h: std::thread::ScopedJoinHandle<'_, T>) -> Option<T> {
            Some(h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
        }
        let (proposals, pipeline, boards, queue, infra, tasks) = (
            got(proposals),
            got(pipeline),
            got(boards),
            got(queue),
            got(infra),
            got(tasks),
        );
        (a.proposals, a.line.pipeline, a.boards) = (proposals, pipeline, boards);
        (a.queue, a.infra, a.tasks) = (queue, infra, tasks);
    });
    a.read_cards_now();
    let base = std::env::var("AGENT_WEB_BASE_URL").ok();
    let cards = a.widget_cards();
    let doc = hub_core::widget_doc::document(&cards, &[], hub_core::jobs::now(), base.as_deref());
    println!("{}", serde_json::to_string(&doc).unwrap_or_default());
    0
}

/// `hub phone --json`: the same join Home draws, reduced to the phone's rows.
fn phone(args: Vec<String>) -> i32 {
    if args != ["--json"] {
        die(USAGE);
    }
    let (state, queue, board, infra) = hub_core::home::gather(true);
    let infra = infra.unwrap_or_default();
    let home = hub_core::home::build(
        Some(&state),
        Some(&queue),
        Some(&board),
        Some(&infra),
        hub_core::jobs::now(),
    );
    let projects = hub_core::projects::gather();
    let now = chrono::Utc::now().timestamp();
    let chain = hub_core::chain::Chain::live(&queue, board.as_ref().ok(), now);
    let phone = hub_core::phone::build(
        &home,
        &hub_core::phone::Inputs {
            state: &state,
            queue: Some(&queue),
            infra: Some(&infra),
            projects: Some(&projects),
            merged: hub_core::phone::merged_today(),
            chain: Some(&chain),
            now,
        },
    );
    println!("{}", serde_json::to_string(&phone).unwrap_or_default());
    0
}

/// `hub releases --json`: the Releases tab's read, joined to the queue. `hub releases check`:
/// one line per place the stores disagree. Either exits 1 when a source could not be read; check
/// also exits 1 when a line is printed.
fn releases_cmd(args: Vec<String>) -> i32 {
    let sys = hub_core::session_actions::System;
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--json"] => {
            let (items, queue_error) = hub_core::actions::queue_items();
            // One release-state read for the releases and the runs' join.
            let snapshot = hub_core::releases::snapshot(&sys);
            let mut r = hub_core::releases::from(&snapshot, &items);
            let groups = r.check_groups();
            r.with_checks(&hub_core::app_status::badges(
                &sys,
                &groups,
                hub_core::jobs::now(),
            ));
            let join = hub_core::builds::Join {
                snapshot,
                items: &items,
            };
            let paths = hub_core::builds::Paths::from_env();
            let b = hub_core::builds::read(&paths, Some(join), hub_core::jobs::now());
            r.with_builds(&b.rows);
            r.errors.extend(
                b.errors
                    .iter()
                    .map(|e| hub_core::display::Shown::note(&format!("build runs: {}", e.full()))),
            );
            r.errors
                .extend(queue_error.map(|e| hub_core::display::Shown::note(&e)));
            match serde_json::to_string(&r) {
                Ok(s) => println!("{s}"),
                Err(e) => die(&format!("hub releases --json: {e}")),
            }
            i32::from(!r.errors.is_empty())
        }
        ["check"] => {
            let (problems, errors) = hub_core::release_graph::audit(&sys, hub_core::jobs::now());
            for p in &problems {
                println!("{p}");
            }
            for e in &errors {
                eprintln!("hub releases check: {e}");
            }
            i32::from(!problems.is_empty() || !errors.is_empty())
        }
        _ => die(USAGE),
    }
}

/// `hub quarantine soon`: each owner row whose entries end within `SOON_DAYS`, one TSV line each.
/// No file is no quarantine, as on Infra's Tests; a file that does not parse or a lane whose last
/// read failed exits 2, an end that is not a date 1, so the watch still notes the rows that parsed.
fn quarantine_cmd(args: Vec<String>) -> i32 {
    if args != ["soon"] {
        die(USAGE);
    }
    let path = hub_core::builds::Paths::from_env().quarantine;
    let lanes = match std::fs::read_to_string(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => {
            eprintln!("hub quarantine soon: {}: {e}", path.display());
            return 2;
        }
        Ok(text) => match hub_core::quarantine::parse(&text) {
            Ok(lanes) => lanes,
            Err(e) => {
                eprintln!("hub quarantine soon: {e}");
                return 2;
            }
        },
    };
    let soon = hub_core::quarantine::ending(&lanes, chrono::Local::now().date_naive());
    for r in &soon.rows {
        println!(
            "{}\t{}\t{}\t{}\t{}",
            r.repo, r.row_id, r.entries, r.ends, r.days_left
        );
    }
    for e in soon.stderr() {
        eprintln!("hub quarantine soon: {e}");
    }
    soon.exit()
}

/// `hub transcript PATH --uses`: the skill and model counts of a transcript on this machine.
/// `GONE_EXIT` is a file that is gone, apart from the usage error's 2, which is also what a hub
/// without this verb or flag answers. A page of an ended session is `hub conversation`.
fn transcript_cmd(args: Vec<String>) -> i32 {
    let [path, flag] = &args[..] else { die(USAGE) };
    if flag != "--uses" {
        die(USAGE);
    }
    let counts = agent_core::transcript::uses(std::path::Path::new(path));
    printed(path, counts.map(|c| serde_json::to_string(&c)))
}

/// What `hub transcript` read of `path`, as JSON on stdout, or why not on stderr.
fn printed(path: &str, read: std::io::Result<serde_json::Result<String>>) -> i32 {
    match read {
        Ok(json) => {
            println!("{}", json.unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("hub transcript: {path}: {e}");
            if e.kind() == std::io::ErrorKind::NotFound {
                hub_core::transcript::GONE_EXIT
            } else {
                1
            }
        }
    }
}

/// `hub vitals`: the one-line summary, then a row per question, for tmux, waybar and the briefing;
/// `--json` is the same read whole. Exit 1 when Prometheus did not answer.
fn vitals(args: Vec<String>) -> i32 {
    let json = match args.as_slice() {
        [] => false,
        [a] if a == "--json" => true,
        _ => die(USAGE),
    };
    let v = match hub_core::vitals::fetch() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("hub vitals: Prometheus: {e}");
            return 1;
        }
    };
    if json {
        println!("{}", serde_json::to_string(&v).unwrap_or_default());
        return 0;
    }
    println!("{}", v.line.full());
    for r in &v.rows {
        println!("{:<8}{}  {}", r.question.text(), r.mark(), r.text());
    }
    0
}

/// `hub scorecard`: the Scorecard tab's page (`hub_core::scorecard`) as markdown for the briefing,
/// or as the page JSON agent-web draws; exit 1 when a source could not be read, its section
/// saying why.
fn scorecard(args: Vec<String>) -> i32 {
    let md = match args.as_slice() {
        [a] if a == "--md" => true,
        [a] if a == "--json" => false,
        _ => die(USAGE),
    };
    let c = hub_core::scorecard::read();
    let page = hub_core::scorecard::page(&c);
    if md {
        let day = chrono::Local::now().format("%Y-%m-%d");
        print!(
            "# Scorecard, {day}\n\n{}",
            hub_core::view::markdown::markdown(&page)
        );
    } else {
        println!("{}", serde_json::to_string(&page).unwrap_or_default());
    }
    for e in c.errors() {
        eprintln!("hub scorecard: {e}");
    }
    i32::from(!c.errors().is_empty())
}

/// The CI runs ledger, joined to the PR store, these queue items and the releases `snapshot`, as
/// the live app's `read_builds` reads it.
fn read_runs(
    a: &App,
    items: &[hub_core::queue::Item],
    snapshot: Result<hub_core::releases::Snapshot, String>,
    now: i64,
) -> hub_core::builds::Builds {
    let join = hub_core::builds::Join { snapshot, items };
    hub_core::builds::read(&a.files.builds, Some(join), now)
}

/// Epoch seconds, or an RFC 3339 time.
fn parse_since(s: &str) -> Option<i64> {
    s.parse().ok().or_else(|| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.timestamp())
    })
}

fn die(msg: &str) -> ! {
    eprintln!("{msg}");
    std::process::exit(2)
}

/// `--once --tab releases [inner tab or query]`: the strip with its counts, then the inner tab
/// the request names (Apps by default); the exit code is the shown tab's read.
fn print_releases(a: &mut App, section: Option<String>, w: usize, out: &mut impl Write) -> i32 {
    let sys = hub_core::session_actions::System;
    let (items, queue_error) = hub_core::actions::queue_items();
    let snapshot = hub_core::releases::snapshot(&sys);
    let mut s = hub_core::releases::from(&snapshot, &items);
    let now = hub_core::jobs::now();
    s.with_checks(&hub_core::app_status::badges(&sys, &s.check_groups(), now));
    a.tab = Tab::Releases;
    a.open_query(section);
    let mut b = read_runs(a, &items, snapshot, now);
    s.with_builds(&b.rows);
    s.errors.extend(
        queue_error
            .clone()
            .map(|e| hub_core::display::Shown::note(&e)),
    );
    b.errors
        .extend(queue_error.map(|e| hub_core::display::Shown::note(&e)));
    let on = a.rv.on();
    let mut lines = vec![innertabs::strip(
        innertabs::of("releases"),
        on,
        &releases::flagged(&s),
        a.p,
        w,
    )];
    // Each inner tab's exit code is its own reads' errors: Flow reads both, the Apps page
    // Apps the snapshot.
    let errors = match on {
        "flags" => {
            lines.extend(releases::flags_page(a.p, w));
            vec![]
        }
        "flow" => {
            let flow = a.rv.flow(&b, &s, now);
            let errors = flow.errors.clone();
            lines.extend(releases::flow_page(flow, a.p, now, w));
            errors
        }
        _ => {
            lines.extend(a.rv.apps(&s, Some(&b), a.p, (w, now, false)).concat());
            s.errors.clone()
        }
    };
    for l in &lines {
        let _ = writeln!(out, "{}", plain(l));
    }
    i32::from(!errors.is_empty())
}

/// `--tab 'projects <name>'`: that project's opened card, its page read here, over its rows,
/// what Enter shows: the Prefix+p preview. The cards are the stats' rows one for one, so the
/// card is known before the queue, the feed and the boards are read, and its page (fleet-bench
/// epics, the longest read) runs beside them; the open itself waits for them (ar-1140).
/// `--tab 'tasks <word>'` is every project's rows, on that chip or search.
fn read_projects_once(a: &mut App, tab: Tab, section: Option<String>) {
    let sys = hub_core::session_actions::System;
    a.projects = Some(projtab::load(&sys, &a.files.daylog));
    a.tab = Tab::Projects;
    let card = section
        .as_deref()
        .filter(|_| tab == Tab::Projects)
        .and_then(|q| a.card_for(q));
    let files = &a.files;
    let (page, boards, queue, tasks) = std::thread::scope(|s| {
        let page = card.map(|(name, stage)| {
            s.spawn(move || App::proj_page_now(&hub_core::session_actions::System, &name, &stage))
        });
        let boards = s.spawn(|| app::Boards::read(files, None));
        let queue = hub_core::queue::Queue::read(&sys);
        // The feed over the queue just read: `feed` would read it a second time, about 4s.
        let tasks = hub_core::sheet_view::feed_with(&sys, &queue);
        fn join<T>(h: std::thread::ScopedJoinHandle<'_, T>) -> T {
            h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
        }
        (page.map(join), join(boards), queue, tasks)
    });
    a.boards = Some(boards);
    a.queue = Some(queue);
    a.tasks = Some(tasks);
    if tab == Tab::Tasks {
        a.tab = Tab::Tasks;
        a.pv.every(&mut a.tv);
        a.pv.open_rows(&mut a.tv, section.as_deref().unwrap_or(""));
        return;
    }
    a.open_named(section);
    a.proj_page = page;
    // `--tab 'projects NAME/changelog'` reads the changelog here, the worker's read inline.
    if let (projtab::CHANGELOG, Some((_, name))) = (a.pv.inner, &a.tv.project) {
        a.pv.cl.read = Some(hub_core::releases::changelog(&sys, name, None));
    }
    // `--tab 'projects ladder'` reads the Ladder here, the worker's read inline.
    if a.ladder_shown() {
        a.ladder = Some(hub_core::stages::read(
            &sys,
            &hub_core::stages::Paths::from_env(),
            chrono::Local::now(),
        ));
    }
    // `--tab 'projects coverage'` and a product's department tab read Coverage here too.
    if a.coverage_shown() {
        a.coverage = Some(hub_core::departments::read(
            &sys,
            &hub_core::departments::Paths::from_env(),
        ));
    }
}

/// The pages as plain text, for tests, capture-pane and a quick look over ssh.
fn print_once(req: Option<tabreq::Req>) -> i32 {
    // The Queue tab draws a `size` column; none of the verbs in main shows it (ar-7707).
    hub_core::queue::join_sizes();
    let section = req.as_ref().and_then(|r| r.1.clone());
    let section = section.as_deref();
    let tab = req.map(|r| r.0);
    let o = printonce::Once {
        tab,
        section,
        w: printonce::terminal_width(),
    };
    let (tx, _rx) = mpsc::channel();
    let mut a = App::new(tab.unwrap_or(Tab::Home), tx);
    a.p.no_color = true;
    // Never `.lock()`: the reads run on threads this one joins, and one that prints would deadlock.
    let mut out = std::io::stdout();
    if let Some(code) = printonce::print_front_tab(&mut a, o, &mut out) {
        return code;
    }
    printonce::read_home_once(&mut a, tab);
    if let Some(code) = printonce::print_own_tab(&mut a, o, &mut out) {
        return code;
    }
    printonce::print_default_tabs(&mut a, o, &mut out)
}

/// The interactive hub: its Queue tab draws a `size` column, so its lists join sizes (ar-7707),
/// and every queue write wakes it, so its memo holds a list for its TTL (ar-9437).
fn tui(start: tabreq::Req, popup: bool) -> std::io::Result<()> {
    // Before any thread: every read runs on a thread of its own (app/read.rs).
    agent_core::heap::cap_arenas_or_say("hub");
    hub_core::queue::join_sizes();
    hub_core::queue::Memo::system().hold();
    run(start, popup)
}

fn run((tab, query): tabreq::Req, popup: bool) -> std::io::Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut app = App::new(tab, tx.clone());
    app.popup = popup;
    // The same reader as `hub tab`: an Infra section on Infra, else a project.
    app.open_query(query);

    spawn_feeders(&tx);
    let listener = listen_for_tabs(&mut app, &tx);
    let mut watcher = watch_files(&mut app, tx);

    app.read_infra();
    app.read_jobs();
    app.read_boards();
    app.read_queue();
    app.read_first_tab();
    let mut term = ratatui::init();
    let res = (|| {
        loop {
            term.draw(|f| app.draw(f))?;
            let Ok(m) = rx.recv() else { break };
            take(m, &mut app, &mut watcher);
            // Drain what is already queued so a burst draws once.
            while let Ok(m) = rx.try_recv() {
                take(m, &mut app, &mut watcher);
            }
            if app.quit {
                break;
            }
        }
        Ok(())
    })();
    ratatui::restore();
    if listener.is_some() {
        let _ = std::fs::remove_file(tabreq::dir().join("tab.sock"));
    }
    res
}

/// The two threads that wake the loop on their own: terminal input and the Prometheus cadence.
fn spawn_feeders(tx: &mpsc::Sender<Msg>) {
    let input = tx.clone();
    std::thread::spawn(move || {
        while let Ok(e) = ratatui::crossterm::event::read() {
            if input.send(Msg::Input(e)).is_err() {
                break;
            }
        }
    });
    // Prometheus has no push, so its pages are read on a cadence (PROM_REFRESH explains why).
    let tick = tx.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(PROM_REFRESH);
        if tick.send(Msg::Tick).is_err() {
            break;
        }
    });
}

/// `hub tab` asks over a socket. Only the first hub listens; a second one keeps its keys.
fn listen_for_tabs(
    app: &mut App,
    tx: &mpsc::Sender<Msg>,
) -> Option<std::os::unix::net::UnixListener> {
    let listener = match tabreq::listen(&tabreq::dir()) {
        Ok(l) => l,
        Err(e) => {
            app.tab_failed = Some(e.to_string());
            None
        }
    };
    if let Some(l) = listener.as_ref().and_then(|l| l.try_clone().ok()) {
        let tabs = tx.clone();
        std::thread::spawn(move || tabreq::serve(l, tabs));
    }
    listener
}

/// The paths a file event is told apart by.
struct Routes {
    probe: hub_core::jobs::Paths,
    boards: app::BoardFiles,
    queue: std::path::PathBuf,
    stages: std::path::PathBuf,
}

impl Routes {
    /// One message per part the event touched, so each re-reads only its own.
    fn send(&self, e: &notify::Event, files: &mpsc::Sender<Msg>) {
        let touches = |is: &dyn Fn(&std::path::Path) -> bool| e.paths.iter().any(|p| is(p));
        if let Some(m) = app::job_msg(&self.probe, e) {
            let _ = files.send(m);
        }
        let b = &self.boards;
        let parts: [(bool, Msg); 9] = [
            (touches(&|p| b.is_token_file(p)), Msg::TokenFiles),
            (touches(&|p| b.is_release_file(p)), Msg::ReleaseFile),
            (touches(&|p| b.is_build_file(p)), Msg::BuildFile),
            (touches(&|p| b.is_board_file(p)), Msg::BoardFiles),
            (touches(&|p| b.is_due_file(p)), Msg::ShepherdFiles),
            (
                touches(&|p| app::is_queue_file(&self.queue, p)),
                Msg::QueueFiles,
            ),
            (touches(&|p| b.is_proposal_file(p)), Msg::ProposalFiles),
            (touches(&|p| b.is_session_file(p)), Msg::SessionFiles),
            (touches(&|p| b.is_watch_file(p)), Msg::WatchFiles),
        ];
        for (hit, m) in parts {
            if hit {
                let _ = files.send(m);
            }
        }
        if e.paths.contains(&self.stages) {
            let _ = files.send(Msg::StagesFile);
        }
    }
}

/// A job starting or ending writes one of the job files, the nightly run a token snapshot,
/// fleet-sessions and day-log the board files, and agent-queue its item files: each re-reads
/// only its own part. Kept alive until hub exits; dropping it ends the watch.
fn watch_files(app: &mut App, files: mpsc::Sender<Msg>) -> Option<impl Watcher> {
    // agent-propose makes its store on the first write, and a watch needs it to exist now.
    std::fs::create_dir_all(hub_core::boards::proposals_dir()).ok();
    std::fs::create_dir_all(&app.files.tokens).ok();
    std::fs::create_dir_all(&app.files.releases).ok();
    std::fs::create_dir_all(&app.files.watches).ok();
    let paths = app.watched();
    let routes = Routes {
        probe: app.paths.clone(),
        boards: app.files.clone(),
        queue: app.queue_dir.clone(),
        stages: hub_core::stages::Paths::from_env().stages,
    };
    let watcher = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        let Ok(e) = r else { return };
        if app::is_write(&e.kind) {
            routes.send(&e, &files);
        }
    });
    match watcher {
        Ok(mut w) => {
            watch_all(&mut w, paths, app);
            Some(w)
        }
        Err(e) => {
            app.watch_failed = Some(watch_reason(&e));
            None
        }
    }
}

/// Handle one message, first watching a job dir agentctl just made: the watcher lives here, not
/// in the app.
fn take(m: Msg, app: &mut App, watcher: &mut Option<impl Watcher>) {
    if let (Msg::JobDir(d), Some(w)) = (&m, watcher.as_mut()) {
        watch_all(w, vec![(d.clone(), false)], app);
    }
    app.handle(m);
}

/// Watch each directory. A source that is not installed here has no directory, and its rows
/// just never come. Any other failure (inotify full) is shown, and the 60s tick reads instead.
fn watch_all(w: &mut impl Watcher, paths: Vec<(std::path::PathBuf, bool)>, app: &mut App) {
    for (p, recursive) in paths {
        let mode = if recursive {
            RecursiveMode::Recursive
        } else {
            RecursiveMode::NonRecursive
        };
        if let Err(e) = w.watch(&p, mode) {
            if !not_found(&e) {
                app.watch_failed = Some(watch_reason(&e));
            }
        }
    }
}

fn not_found(e: &notify::Error) -> bool {
    match &e.kind {
        notify::ErrorKind::PathNotFound => true,
        notify::ErrorKind::Io(io) => io.kind() == std::io::ErrorKind::NotFound,
        _ => false,
    }
}

fn watch_reason(e: &notify::Error) -> String {
    match &e.kind {
        notify::ErrorKind::MaxFilesWatch => "inotify full".into(),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::{Error, ErrorKind};
    use std::io;

    fn io_err(kind: io::ErrorKind) -> Error {
        Error::io(io::Error::from(kind))
    }

    #[test]
    fn not_found_is_true_for_a_missing_path_in_either_form() {
        assert!(not_found(&Error::path_not_found()));
        assert!(not_found(&io_err(io::ErrorKind::NotFound)));
    }

    #[test]
    fn not_found_is_false_for_every_other_error_kind() {
        let others = [
            io_err(io::ErrorKind::PermissionDenied),
            Error::generic("boom"),
            Error::watch_not_found(),
            Error::invalid_config(&notify::Config::default()),
            Error::new(ErrorKind::MaxFilesWatch),
        ];
        for e in &others {
            assert!(!not_found(e), "{:?} must not read as not found", e.kind);
        }
    }

    #[test]
    fn watch_reason_names_a_full_inotify_table() {
        assert_eq!(
            watch_reason(&Error::new(ErrorKind::MaxFilesWatch)),
            "inotify full"
        );
    }

    #[test]
    fn watch_reason_is_the_error_text_for_every_other_kind() {
        let others = [
            Error::generic("boom"),
            Error::path_not_found(),
            Error::watch_not_found(),
            io_err(io::ErrorKind::PermissionDenied),
        ];
        for e in &others {
            assert_eq!(watch_reason(e), e.to_string());
            assert_ne!(watch_reason(e), "inotify full");
        }
    }

    #[test]
    fn parse_since() {
        for (input, expected) in [
            ("0", Some(0)),
            ("1704067200", Some(1_704_067_200)),
            ("-1", Some(-1)),
            ("2024-01-01T00:00:00Z", Some(1_704_067_200)),
            ("2024-01-01T01:00:00+01:00", Some(1_704_067_200)),
            ("junk", None),
            ("", None),
            ("2024-01-01", None),
        ] {
            assert_eq!(super::parse_since(input), expected, "{input:?}");
        }
    }
}
