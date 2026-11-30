//! The hub's tabs, in order, for both surfaces: the `hub` TUI's tab bar and agent-web's. Each
//! surface lists its tabs from here and a test on each side fails when they drift, so the two
//! cannot name or order a tab differently. The layout and its rules: `docs/dashboards.md`.

/// One inner tab: a strip entry inside one tab that shows a named group of that tab's sections.
/// Its id is the `#tab/id` URL word; a section id names it too, for the inner tab holding it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inner {
    pub id: &'static str,
    pub title: &'static str,
    pub sections: &'static [&'static str],
}

/// One tab: its id (the `#name` URL and `hub --tab name`), title, the question it answers, and
/// its section ids in order. A tab with inner tabs lists each inner tab's sections in turn, so
/// `sections` is those, concatenated: the section ids never change when a tab gains a strip, and
/// every old link still lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: &'static str,
    /// The sidebar heading agent-web files it under. Each group is one run of `TABS`, so a heading
    /// never splits the order or moves a digit.
    pub group: &'static str,
    pub title: &'static str,
    pub question: &'static str,
    pub sections: &'static [&'static str],
    pub inner: &'static [Inner],
}

pub const TABS: [Tab; 13] = [
    // The landing page: every action that waits on the human, then the summary lines.
    Tab {
        id: "home",
        group: "Today",
        title: "Home",
        question: "What needs me, and is everything OK?",
        sections: &["needs", "proposals", "vitals"],
        inner: &[],
    },
    // The daily note behind its nav (the places, Daily first, then the note's parts); the outbox
    // (the doc and Handled today) opens from that nav, so it is a section here, not a tab of its own.
    // The day's briefing is drawn as one of the note's sections.
    Tab {
        id: "daily",
        group: "Today",
        title: "Daily",
        question: "What is my day?",
        sections: &["nav", "lanes", "briefing", "rollup", "sections", "outbox"],
        inner: &[],
    },
    // Every report an agent filed for the human (`hub_core::reports`, from `notes report list`):
    // Today is what needs the human, then today's and the week's unread, then the day's digests and
    // the human's own captures; Archive is every other report by day.
    Tab {
        id: "reports",
        group: "Today",
        title: "Reports",
        question: "What did agents report to me?",
        sections: &["needs", "stream", "digests", "captures", "archive"],
        inner: &[
            Inner {
                id: "today",
                title: "Today",
                sections: &["needs", "stream", "digests", "captures"],
            },
            Inner {
                id: "archive",
                title: "Archive",
                sections: &["archive"],
            },
        ],
    },
    Tab {
        id: "log",
        group: "Today",
        title: "Log",
        question: "What happened?",
        sections: &[
            "work", "day", "history", "actions", "changes", "rundowns", "verdicts", "ranked",
            "forecast",
        ],
        // One inner tab per record. The day's history is its day picker, so it rides with Day.
        // The forecast sits with Ranked: both say how the week's sessions ran, and both are
        // heavy reads (every transcript, fleet-bench) that run only when that tab is opened.
        inner: &[
            Inner {
                id: "work",
                title: "Work",
                sections: &["work"],
            },
            Inner {
                id: "day",
                title: "Day",
                sections: &["day", "history"],
            },
            Inner {
                id: "actions",
                title: "Actions",
                sections: &["actions"],
            },
            Inner {
                id: "changes",
                title: "Changes",
                sections: &["changes"],
            },
            Inner {
                id: "rundowns",
                title: "Rundowns",
                sections: &["rundowns"],
            },
            Inner {
                id: "judges",
                title: "Judges",
                sections: &["verdicts"],
            },
            Inner {
                id: "ranked",
                title: "Ranked",
                sections: &["ranked", "forecast"],
            },
        ],
    },
    Tab {
        id: "queue",
        group: "Agents",
        title: "Queue",
        question: "What will agents do next?",
        sections: &[
            "flow",
            "needs",
            "stuck",
            "running",
            "pr",
            "next",
            "candidates",
        ],
        inner: &[],
    },
    // Every agent at work: the sessions (one row each, an opened one's page), the runners that
    // work on their own (agentctl's lanes and budgets, each with its page), and the shepherd's
    // pass. Runners keeps the `fleet` section id (Fleet was its own tab until 2026-11-12), so
    // `#fleet` and `hub --tab fleet` land on it, as `ci` does on Infra's Runners.
    Tab {
        id: "sessions",
        group: "Agents",
        title: "Sessions",
        question: "What is each agent doing, and who is working?",
        sections: &["sessions", "detail", "fleet", "shepherd"],
        inner: &[
            Inner {
                id: "sessions",
                title: "Sessions",
                sections: &["sessions", "detail"],
            },
            Inner {
                id: "runners",
                title: "Runners",
                sections: &["fleet"],
            },
            Inner {
                id: "shepherd",
                title: "Shepherd",
                sections: &["shepherd"],
            },
        ],
    },
    Tab {
        id: "projects",
        group: "Projects",
        title: "Projects",
        question: "Where is each project, and its tasks?",
        sections: &[
            "cards",
            "board",
            "sprints",
            "deliverables",
            "coverage",
            "stages",
            "requirements",
        ],
        // The project list, every project's rows on one board (the Board tab until 2026-11-12),
        // every project's open and queued sprints with its last score (once Board's table,
        // `hub_core::tasks::SprintRow`), the deliverables, every product's departments (`hub_core::departments`), and the stage
        // ladder (`hub_core::stages`). A bare inner id or section after `#projects/` is the inner tab;
        // anything else is a project, and a project with such a name opens as `<profile>/<name>`.
        inner: &[
            Inner {
                id: "list",
                title: "Projects",
                sections: &["cards"],
            },
            Inner {
                id: "all",
                title: "Board",
                sections: &["board"],
            },
            Inner {
                id: "sprints",
                title: "Sprints",
                sections: &["sprints"],
            },
            Inner {
                id: "deliverables",
                title: "Deliverables",
                sections: &["deliverables"],
            },
            Inner {
                id: "coverage",
                title: "Coverage",
                sections: &["coverage"],
            },
            Inner {
                id: "ladder",
                title: "Ladder",
                sections: &["stages", "requirements"],
            },
        ],
    },
    // The channels (`hub_core::releases`) and each opened row, then Flow: one project's CI and
    // release runs as swimlanes over a window (`hub_core::lanes`). Every CI run, the ones tied to a
    // release included, is Infra's Runs (`release:*`); the Apps page ends in a linked count of them.
    Tab {
        id: "releases",
        group: "Projects",
        title: "Releases",
        question: "What is deployed where, and which builds made it?",
        sections: &["table", "detail", "swimlanes"],
        // Two questions: what is deployed where (the apps and an opened one), and how a project's
        // CI and releases moved over a window.
        inner: &[
            Inner {
                id: "apps",
                title: "Apps",
                sections: &["table", "detail"],
            },
            Inner {
                id: "flow",
                title: "Flow",
                sections: &["swimlanes"],
            },
        ],
    },
    Tab {
        id: "alerts",
        group: "System",
        title: "Alerts",
        question: "What is firing, who owns it, and what fired lately?",
        // hub_core::alerts: one inner tab a question: the health chips and what fires with its
        // fix's owner, the fixes, every watch, the week's pages.
        sections: &["health", "firing", "fixes", "watches", "history"],
        inner: &[
            Inner {
                id: "firing",
                title: "Firing",
                sections: &["health", "firing"],
            },
            Inner {
                id: "fixes",
                title: "Fixes",
                sections: &["fixes"],
            },
            Inner {
                id: "watches",
                title: "Watches",
                sections: &["watches"],
            },
            Inner {
                id: "history",
                title: "History",
                sections: &["history"],
            },
        ],
    },
    Tab {
        id: "infra",
        group: "System",
        title: "Infra",
        question: "Is the machinery healthy?",
        sections: &[
            "machines",
            "pools",
            "ci",
            "waiting",
            "local",
            "runs",
            "pipelines",
            "tests",
            "quarantine",
            "jobs",
        ],
        // What is red and its fixes moved to Alerts (MOVED). Runners keeps the `ci` section id
        // (the CI head), so `#ci`, `#infra/ci` and `hub --tab ci` still land on it; then the
        // jobs waiting for a runner and the local Unity gate's failures. Runs is every run of 30
        // days (`hub_core::builds`), Pipelines each repo's workflows (`hub_core::pipelines`),
        // Tests the declared test workflows' suites (`hub_core::junit`) and the quarantine.
        inner: &[
            Inner {
                id: "machines",
                title: "Machines",
                sections: &["machines", "pools"],
            },
            Inner {
                id: "runners",
                title: "Runners",
                sections: &["ci", "waiting", "local"],
            },
            Inner {
                id: "runs",
                title: "Runs",
                sections: &["runs"],
            },
            Inner {
                id: "pipelines",
                title: "Pipelines",
                sections: &["pipelines"],
            },
            Inner {
                id: "tests",
                title: "Tests",
                sections: &["tests", "quarantine"],
            },
            Inner {
                id: "jobs",
                title: "Jobs",
                sections: &["jobs"],
            },
        ],
    },
    Tab {
        id: "schedules",
        group: "System",
        title: "Schedules",
        question: "What runs on its own, and why?",
        sections: &["table", "detail"],
        inner: &[],
    },
    // Every dollar figure the other tabs showed is here, cut eight ways; they keep a one-line
    // badge that links in.
    Tab {
        id: "costs",
        group: "System",
        title: "Costs",
        question:
            "How fast are the limits burning, what does the fleet cost, and is each model worth it?",
        sections: &[
            "totals",
            "sessions",
            "spend",
            "table",
            "sections",
            "burn",
            "allowance",
            "pace",
            "consumers",
            "tokens",
            "langfuse",
            "budget",
        ],
        // The strip splits the four questions; Spend opens first: its tiles (the 24h fleet figure
        // among them), then the one spend table (who, project, harness, account or session, with a
        // total row), the chart and period rows ($/session among them), and the outcomes cut table
        // (human, 2026-11-12). Budget is cash (the bills we pay); the rest of the tab is list price.
        inner: &[
            Inner {
                id: "spend",
                title: "Spend",
                sections: &["totals", "sessions", "spend", "table", "sections"],
            },
            Inner {
                id: "limits",
                title: "Limits",
                sections: &["burn", "allowance", "pace", "consumers"],
            },
            Inner {
                id: "models",
                title: "Models",
                sections: &["tokens", "langfuse"],
            },
            Inner {
                id: "budget",
                title: "Budget",
                sections: &["budget"],
            },
        ],
    },
    // What the agent system is made of: its flows (ARCHITECTURE.md's Flows table, each the one doc
    // section that defines it), skills, subagents, hooks and rules, each read from the file or CLI
    // that owns it (`hub_core::stack`). Runners stay on Sessions' Runners and skill spend on
    // Costs' Spend; this tab counts them and links there (rule 2). It is the eleventh bar tab, so
    // it has no digit and Tab reaches it (human, 2026-11-18).
    Tab {
        id: "stack",
        group: "System",
        title: "Stack",
        question: "What is the agent system made of, and is each part wired?",
        sections: &["flows", "skills", "agents", "hooks", "rules"],
        inner: &[
            Inner {
                id: "flows",
                title: "Flows",
                sections: &["flows"],
            },
            Inner {
                id: "skills",
                title: "Skills",
                sections: &["skills"],
            },
            Inner {
                id: "agents",
                title: "Agents",
                sections: &["agents"],
            },
            Inner {
                id: "hooks",
                title: "Hooks",
                sections: &["hooks"],
            },
            Inner {
                id: "rules",
                title: "Rules",
                sections: &["rules"],
            },
        ],
    },
];

/// The rows a page of agent-web lists when its section has no `PAGE_ROWS` entry, and the TUI's
/// folded Log sections before "+N older". agent-web's `LOG_ROWS` (static/ui.js) is this number;
/// its assets test checks.
pub const FOLD_ROWS: usize = 50;

/// A web page-height setting, not a TUI one: each section here pages at its own size, read with
/// `page_rows`, so its inner tab stays under three screens at 1400x900 on live data (render.mjs).
/// The server pages each with its section's data (`table::page`, and `table::page_of` for Log's
/// rundown cards and the dispatch judge's list), so the page holds no copy. The TUI scrolls
/// one-line rows with no `+N` key, so it keeps `FOLD_ROWS`. Why each size:
/// - Work's rows clamp at two lines (54 px at most, so 40 rows and the head stay near 2,550 px);
///   Work was 9,365 px at 200 rows (2026-11-12).
/// - A rundown is a card: Rundowns was 6,362 px unpaged (2026-11-12).
/// - Judges holds two tables of two-line rows, the answer judge's and the dispatch judge's, each
///   paged here: at 20 each the fixture drew 2,707 px (2026-11-18), so 18.
/// - Stack's rule text wraps to two lines on a phone: 120 rules drew 6,944 px (2026-11-18).
/// - Board's 30 rows drew 1,824 px (2026-11-12); Sessions' 342 live rows measured 2,180 px at 20.
/// - Queue's two-line items measured 2,683 px at 30 of 637 (2026-11-12). The tab is now five
///   sections: Needs you and Stuck page at 8 and Running, On a PR and Up next at 6, so the fixture's
///   36 rows (6, 5, 9, 8, 8) draw under the 2,700 px budget (10 and 8 drew 2,781 px, 2026-11-24) and
///   a live queue's first screen holds Needs you and Stuck. Candidates page at the TUI fold, `queue::CANDIDATES_SHOWN` (30).
/// - Jobs' rows are one line and Unity gates alone finish about a thousand runs a day: 200.
/// - Infra's CI runs, a run's suites and the quarantine are one line a row: 100; an opened
///   suite's tests page as its suites.
pub const PAGE_ROWS: &[(&str, usize)] = &[
    ("work", 40),
    ("rundowns", 30),
    ("verdicts", 18),
    ("flows", 30),
    ("skills", 30),
    ("agents", 30),
    ("hooks", 30),
    ("rules", 30),
    ("board", 30),
    ("sessions/sessions", 20),
    ("queue/needs", 8),
    ("queue/stuck", 8),
    ("queue/running", 6),
    ("queue/pr", 6),
    ("queue/next", 6),
    ("candidates", 30),
    ("jobs", 200),
    ("runs", 100),
    ("tests", 100),
    ("quarantine", 100),
];

/// How many rows a section of agent-web lists a page: its `PAGE_ROWS` entry, else `FOLD_ROWS`. A
/// section id another tab uses for other rows (`table`, `sessions`) is keyed `<tab>/<section>`.
pub fn page_rows(section: &str) -> usize {
    PAGE_ROWS
        .iter()
        .find(|(s, _)| *s == section)
        .map_or(FOLD_ROWS, |(_, n)| *n)
}

/// Retired tab names and the tab that took their place, so a bookmark, a waybar `on-click` or
/// `hub --tab <old>` still lands somewhere. Keep a name here for good once it has shipped.
pub const RETIRED: &[(&str, &str)] = &[
    // agent-web's Waiting tab (its section id was `asks`) and the TUI's Overview: both became Home.
    ("waiting", "home"),
    ("asks", "home"),
    ("overview", "home"),
    // Home's Numbers heading: the session counts head Running and the spend is its own SPEND line.
    ("numbers", "home"),
    // agent-web's Watch and Shepherd: one row per session on Sessions, the shepherd its inner tab.
    ("watch", "sessions"),
    ("shepherd", "sessions"),
    // Fleet: its runners are Sessions' Runners (the `fleet` section) and its session rows were
    // the Sessions table again (2026-11-12); `#fleet/<runner>` is links::RETIRED_TAB_PAGES.
    ("fleet", "sessions"),
    // The TUI's Jobs, CI and Machines tabs and agent-web's Jobs tab: sections of Infra now,
    // one MACHINES table in place of POOLS, CI by machine and the Machines tab.
    ("jobs", "infra"),
    ("ci", "infra"),
    ("machines", "infra"),
    // The TUI's Today and History and agent-web's Actions: Log's day view, its day list and its
    // folded Actions section. The TUI's Forecast (its timeline is the Sessions ETA column and
    // detail pane) left its burn-up and baseline as Log's Forecast section.
    ("today", "log"),
    ("history", "log"),
    ("actions", "log"),
    ("forecast", "log"),
    // The Outbox tab (the landing page until 2026-11-05) is a section of Daily, opened from its
    // nav; Focus is Daily, the daily note's own name.
    ("outbox", "daily"),
    ("focus", "daily"),
    // agent-web's Board tab: Projects' Board inner tab, its board section (2026-11-12).
    ("board", "projects"),
];

/// Sections that moved to another tab: (old tab, old section, new tab, new section), so
/// `hub tab fleet tokens`, `hub --tab 'fleet tokens'` and agent-web's `#fleet/tokens` still land
/// where the content went. Keep a row here for good once it has shipped.
pub const MOVED: &[(&str, &str, &str, &str)] = &[
    // Fleet's Claude accounts table, Where the tokens go and What Langfuse sees: what the fleet
    // costs, not who is working (2026-11-07). The accounts' columns joined Costs' Burn table.
    ("fleet", "accounts", "costs", "burn"),
    ("fleet", "tokens", "costs", "tokens"),
    ("fleet", "langfuse", "costs", "langfuse"),
    // Fleet's one table, its runners now Sessions' Runners (2026-11-12).
    ("fleet", "workers", "sessions", "fleet"),
    // Infra's health chips, Red now and Red fixes (with its Reds inner tab): what is firing and
    // who owns it is Alerts' question, not the machinery's (2026-11-11).
    ("infra", "health", "alerts", "health"),
    ("infra", "red", "alerts", "firing"),
    ("infra", "fixes", "alerts", "fixes"),
    ("infra", "reds", "alerts", "fixes"),
    // Infra's Governor panel and Cloud tab, gone with the governor (hc-955): an old link opens
    // Machines, the cloud one under its chip.
    ("infra", "governor", "infra", "machines"),
    ("infra", "cloud", "infra", "machines"),
    // Releases' Builds and Tests inner tabs: CI that ships no release is the machinery's
    // question; Releases keeps the runs tied to a release (2026-11-12, P5 of
    // better-release-data-need-polished-dragonfly.md).
    ("releases", "builds", "infra", "runs"),
    ("releases", "tests", "infra", "tests"),
    // Releases' Release runs inner tab: the runs have one full home, Infra's Runs, here under the
    // `release:*` search (`MOVED_QUERIES`); Releases keeps a linked count (2026-11-29, P6 of
    // quiet-hopping-hammock.md).
    ("releases", "runs", "infra", "runs"),
    // Costs' Sections table moved from Models to Spend, beside the spend it cuts; the old two-part
    // address (`#costs/models/sections`) still opens it there.
    ("costs", "models/sections", "costs", "sections"),
    // Home's Running list: the Queue tab's Running section holds every running item, with its
    // session (2026-11-23, p1 of waht-noise-would-you-jolly-cosmos.md; the section is q2 of
    // abundant-diffie, 2026-11-24).
    ("home", "running", "queue", "running"),
    // The Queue's one table became a section per state (2026-11-24, q2 of abundant-diffie):
    // `table` opens the first, an old state id its own, and Done left for Log.
    ("queue", "table", "queue", "needs"),
    ("queue", "waiting", "queue", "needs"),
    ("queue", "review", "queue", "pr"),
    ("queue", "queued", "queue", "next"),
    ("queue", "done", "log", "work"),
];

/// A moved name that opens its new table under a state chip, on both surfaces: (tab, old
/// section, table, chip). agent-web's app.js MOVED carries the same chips as a query.
pub const MOVED_CHIPS: &[(&str, &str, &str, &str)] = &[("infra", "cloud", "machines", "cloud")];

/// A moved name that opens its new table filtered by a search, on both surfaces: (tab, old
/// section, table, query). The query is the table's own search words, the ones `Link` carries
/// (`Kind::ReleaseRuns`), so the old address and the new link open the same rows.
pub const MOVED_QUERIES: &[(&str, &str, &str, &str)] = &[(
    "releases",
    "runs",
    "runs",
    // `table::ANY` spelled out: a const cannot concatenate it, and a test holds them equal.
    "release:*",
)];

/// The search a moved name opens its new table under (`MOVED_QUERIES`), any case.
pub fn moved_query(tab: &str, sec: &str) -> Option<&'static str> {
    let id = resolve(&tab.trim().to_ascii_lowercase())?.id;
    let sec = sec.trim().to_ascii_lowercase();
    MOVED_QUERIES
        .iter()
        .find(|m| m.0 == id && m.1 == sec)
        .map(|m| m.3)
}

/// Every old address that still opens a new home, as `(old, new)` in agent-web's hash: the
/// contract `every_old_hash_opens_its_new_home` holds. Keep a row here for good.
pub const ALIASES: &[(&str, &str)] = &[
    ("#releases/runs", "#infra/runs?bq=release:*"),
    ("#releases/builds", "#infra/runs"),
    ("#costs/models/sections", "#costs/sections"),
];

/// The table and chip a moved name opens under (`MOVED_CHIPS`), any case.
pub fn moved_chip(tab: &str, sec: &str) -> Option<(&'static str, &'static str)> {
    let id = resolve(&tab.trim().to_ascii_lowercase())?.id;
    let sec = sec.trim().to_ascii_lowercase();
    MOVED_CHIPS
        .iter()
        .find(|m| m.0 == id && m.1 == sec)
        .map(|m| (m.2, m.3))
}

/// An opened project's page, as inner tabs (`#projects/<profile>/<name>/<id>`): what needs the
/// human (the work's and every department's) and the systems at a glance first, then the work:
/// its sprints, its rows, its epics, the next stage's checklist and what happened, then one
/// Departments tab holding the project's departments as chips ([`PROJECT_DEPTS`]). Overview is
/// the default; a section id opens the inner tab holding it.
pub const PROJECT_PAGE: [Inner; 9] = [
    Inner {
        id: "overview",
        title: "Overview",
        sections: &["p-needs", "p-flight", "p-systems"],
    },
    // The project's sprints: the open window with its committed rows, the ones queued behind it,
    // and the scored past (`hub_core::project_sprints`); the open and queued rows were Board's table.
    Inner {
        id: "sprint",
        title: "Sprint",
        sections: &["p-sprint", "p-sprint-queued", "p-sprint-past"],
    },
    Inner {
        id: "rows",
        title: "Rows",
        sections: &["p-rows"],
    },
    // Build until 2026-11-15: the same table as Projects > Deliverables, so the same name.
    Inner {
        id: "deliverables",
        title: "Deliverables",
        sections: &["p-build"],
    },
    // The project's versions on its release line, its apps' words, then the Legacy fold
    // (`hub_core::project_releases`).
    Inner {
        id: "releases",
        title: "Releases",
        sections: &["p-versions", "p-apps", "p-legacy"],
    },
    Inner {
        id: "stage",
        title: "Stage",
        sections: &["p-stage"],
    },
    Inner {
        id: "activity",
        title: "Activity",
        sections: &["p-shipped", "p-timeline", "p-note"],
    },
    // The project's knowledge space (`hub_core::space`): its lab docs, repo docs, plans, lessons,
    // sessions, knowledge notes, open asks and queue items in one place, with its cadence.
    Inner {
        id: "knowledge",
        title: "Knowledge",
        sections: &[
            "p-space-head",
            "p-space-docs",
            "p-space-repo",
            "p-space-adrs",
            "p-space-changelog",
            "p-space-plans",
            "p-space-lessons",
            "p-space-sessions",
            "p-space-outcomes",
            "p-space-notes",
            "p-space-work",
        ],
    },
    // The project's departments (`hub_core::departments`) under one tab, a chip each; a project
    // with no type has none, so no tab. `#projects/<p>/departments/<dept>` opens a chip.
    Inner {
        id: DEPT_TAB,
        title: "Departments",
        sections: &["p-departments"],
    },
];

/// The project page's one department tab.
pub const DEPT_TAB: &str = "departments";

/// The chips of the Departments tab, in stages.md's order: each a department with its sections.
/// A chip is no inner tab of the page (`PROJECT_PAGE`); a word that names one lands on
/// Departments under it ([`project_target`]).
pub const PROJECT_DEPTS: [Inner; 9] = [
    Inner {
        id: "product",
        title: "Product",
        sections: &["p-product-needs", "p-product-numbers", "p-product-pipes"],
    },
    Inner {
        id: "engineering",
        title: "Engineering",
        sections: &[
            "p-engineering-needs",
            "p-engineering-numbers",
            "p-engineering-pipes",
        ],
    },
    Inner {
        id: "ops",
        title: "Ops",
        sections: &["p-ops-needs", "p-ops-numbers", "p-ops-pipes"],
    },
    Inner {
        id: "design",
        title: "Design",
        sections: &["p-design-needs", "p-design-numbers", "p-design-pipes"],
    },
    Inner {
        id: "analytics",
        title: "Analytics",
        sections: &[
            "p-analytics-needs",
            "p-analytics-numbers",
            "p-analytics-pipes",
        ],
    },
    Inner {
        id: "marketing",
        title: "Marketing",
        sections: &[
            "p-marketing-needs",
            "p-marketing-outbound",
            "p-marketing-numbers",
            "p-marketing-pipes",
        ],
    },
    Inner {
        id: "legal",
        title: "Legal",
        sections: &[
            "p-legal-needs",
            "p-legal-checks",
            "p-legal-numbers",
            "p-legal-pipes",
        ],
    },
    Inner {
        id: "support",
        title: "Support",
        sections: &["p-support-needs", "p-support-numbers", "p-support-pipes"],
    },
    Inner {
        id: "money",
        title: "Money",
        sections: &["p-money-needs", "p-money-numbers", "p-money-pipes"],
    },
];

/// Retired project-page inner ids and where they went (an inner id, or `departments/<dept>` for a
/// chip), so an old `#projects/<p>/build`, `#projects/<p>/legal` or `#projects/<p>/past` (the
/// Sprint tab's folds, now a sprint's own page) still lands. Keep a name here
/// for good once it has shipped.
pub const PROJECT_RETIRED: &[(&str, &str)] = &[
    ("build", "deliverables"),
    ("sprints", "sprint"),
    ("past", "sprint"),
    ("product", "departments/product"),
    ("engineering", "departments/engineering"),
    ("ops", "departments/ops"),
    ("design", "departments/design"),
    ("analytics", "departments/analytics"),
    ("marketing", "departments/marketing"),
    ("legal", "departments/legal"),
    ("support", "departments/support"),
    ("money", "departments/money"),
];

/// The department chips' ids ([`PROJECT_DEPTS`]).
pub fn dept_tab_ids() -> impl Iterator<Item = &'static str> {
    PROJECT_DEPTS.iter().map(|i| i.id)
}

/// The department chips a project of project-map type `kind` has (`departments::applies`): all
/// nine for a game or app, engineering and ops for infra, none for a project with no type.
pub fn dept_tabs(kind: Option<&str>) -> Vec<&'static str> {
    kind.map_or(vec![], |k| {
        dept_tab_ids()
            .filter(|id| crate::departments::applies(k, id))
            .collect()
    })
}

/// The inner tabs a project's page shows: the work tabs, then Departments when the project has
/// a chip (`tabs`, from [`dept_tabs`]).
pub fn project_page<S: AsRef<str>>(tabs: &[S]) -> Vec<Inner> {
    PROJECT_PAGE
        .into_iter()
        .filter(|i| i.id != DEPT_TAB || !tabs.is_empty())
        .collect()
}

/// The chips a project's Departments tab shows: the ones in `tabs` ([`dept_tabs`]), in order.
pub fn project_depts<S: AsRef<str>>(tabs: &[S]) -> Vec<Inner> {
    PROJECT_DEPTS
        .into_iter()
        .filter(|i| tabs.iter().any(|t| t.as_ref() == i.id))
        .collect()
}

/// The project-page inner tab `word` names, and the chip it opens under on Departments: an inner
/// id, a retired id (`legal` is `departments/legal`), `departments/<dept>`, a department's id, or
/// a section one holds.
pub fn project_target(word: &str) -> Option<(&'static Inner, Option<&'static str>)> {
    let w = word.trim().to_ascii_lowercase();
    let w = PROJECT_RETIRED
        .iter()
        .find(|(old, _)| *old == w)
        .map_or(w.as_str(), |(_, new)| new);
    let (tab, chip) = w.split_once('/').map_or((w, None), |(t, c)| (t, Some(c)));
    let page = |id: &str| PROJECT_PAGE.iter().find(|i| i.id == id);
    let dept = page(DEPT_TAB).expect("the page has Departments");
    let chip = chip.and_then(|c| PROJECT_DEPTS.iter().find(|d| d.id == c));
    if tab == DEPT_TAB {
        return Some((dept, chip.map(|d| d.id)));
    }
    page(tab)
        .or_else(|| PROJECT_PAGE.iter().find(|i| i.sections.contains(&tab)))
        .map(|i| (i, None))
        .or_else(|| {
            PROJECT_DEPTS
                .iter()
                .find(|d| d.id == tab || d.sections.contains(&tab))
                .map(|d| (dept, Some(d.id)))
        })
}

/// The layout's tabs the TUI's number row leaves off: Daily, which only agent-web lists.
pub const OFF_BAR: [&str; 1] = ["daily"];

/// A tab's key on the TUI's number row: 1 for the first, 0 for the tenth; a tab past the tenth
/// has none (Tab and Shift-Tab still reach it).
pub fn bar_digit(id: &str) -> Option<usize> {
    TABS.iter()
        .filter(|t| !OFF_BAR.contains(&t.id))
        .position(|t| t.id == id)
        .filter(|i| *i < 10)
        .map(|i| (i + 1) % 10)
}

/// A tab as the TUI's text names it: its bar digit and title (`7 Alerts`), or the title alone for
/// a tab with no digit, so a badge or hint never names a stale key after a reorder.
pub fn bar_label(id: &str) -> String {
    let title = resolve(id).map_or(id, |t| t.title);
    bar_digit(id).map_or(title.to_string(), |d| format!("{d} {title}"))
}

/// Where a section that moved off `tab` lives now: its new tab and section. A row's tab and the
/// one asked each resolve to the tab they mean (`RETIRED`), so a retired tab's rows (`fleet
/// tokens`) still match after the tab itself retired.
pub fn moved(tab: &str, sec: &str) -> Option<(&'static Tab, &'static str)> {
    let id = resolve(tab)?.id;
    let s = sec.trim().to_ascii_lowercase();
    MOVED
        .iter()
        .find(|m| m.1 == s && resolve(m.0).is_some_and(|t| t.id == id))
        .and_then(|m| Some((resolve(m.2)?, m.3)))
}

/// A tab id, a title, or a retired name (any case) as the tab it means.
pub fn resolve(name: &str) -> Option<&'static Tab> {
    let n = name.trim().to_ascii_lowercase();
    let id = RETIRED
        .iter()
        .find(|(old, _)| *old == n)
        .map_or(n.as_str(), |(_, new)| new);
    TABS.iter()
        .find(|t| t.id == id || t.title.eq_ignore_ascii_case(id))
}

/// The section a retired name opens on its new tab, when that name is one of the tab's
/// sections (`ci` -> Infra's Runners head), so an old link lands where its content went.
pub fn section(name: &str) -> Option<&'static str> {
    let n = name.trim().to_ascii_lowercase();
    let tab = resolve(&n)?;
    tab.sections
        .iter()
        .copied()
        .find(|s| *s == n && tab.id != n)
}

/// The inner tab a request word opens on `tab`: a section id (an old link) opens the inner tab
/// holding it, an inner tab's id opens it, and a missing or unknown word opens the
/// first. None when the tab has no inner tabs.
pub fn inner_tab(tab: &Tab, name: Option<&str>) -> Option<&'static Inner> {
    let n = name.unwrap_or_default().trim().to_ascii_lowercase();
    tab.inner
        .iter()
        .find(|i| i.sections.contains(&n.as_str()))
        .or_else(|| tab.inner.iter().find(|i| i.id == n))
        .or_else(|| tab.inner.first())
}

/// How many of an inner tab's sections are in `flagged` (the ones needing a look), the count its
/// label carries when above zero, so a red behind an unselected inner tab still shows.
pub fn inner_count(inner: &Inner, flagged: &[&str]) -> usize {
    inner
        .sections
        .iter()
        .filter(|s| flagged.contains(s))
        .count()
}

/// Why a tab's groups are not sound: `sections` must be each inner tab's, in that order, which
/// puts every section in exactly one place.
pub fn groups_check(tab: &Tab) -> Result<(), String> {
    if tab.inner.is_empty() {
        return Ok(());
    }
    let grouped: Vec<&str> = tab
        .inner
        .iter()
        .flat_map(|i| i.sections.iter().copied())
        .collect();
    if grouped != tab.sections {
        return Err(format!(
            "{}: inner sections {grouped:?} are not its sections {:?}",
            tab.id, tab.sections
        ));
    }
    for i in tab.inner {
        if i.sections.is_empty() {
            return Err(format!("{}: inner tab {} is empty", tab.id, i.id));
        }
        // An id that is also a section must name the inner tab holding that section.
        if tab.sections.contains(&i.id) && !i.sections.contains(&i.id) {
            return Err(format!(
                "{}: {} names a section of another inner tab",
                tab.id, i.id
            ));
        }
    }
    let mut ids: Vec<&str> = tab.inner.iter().map(|i| i.id).collect();
    ids.sort();
    ids.dedup();
    if ids.len() != tab.inner.len() {
        return Err(format!("{}: inner tab ids repeat", tab.id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_group_is_one_run_of_the_tabs() {
        let mut seen: Vec<&str> = Vec::new();
        for t in &TABS {
            if seen.last() != Some(&t.group) {
                assert!(!seen.contains(&t.group), "{} splits {}", t.id, t.group);
                seen.push(t.group);
            }
        }
    }

    #[test]
    fn ids_are_unique_and_a_retired_name_is_never_a_live_id() {
        let mut ids: Vec<&str> = TABS.iter().map(|t| t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), TABS.len());
        for (old, new) in RETIRED {
            assert!(!ids.contains(old), "{old} is retired and live");
            assert!(resolve(new).is_some(), "{old} points at {new}, not a tab");
        }
    }

    #[test]
    fn a_retired_name_or_a_title_resolves_to_its_tab() {
        assert_eq!(resolve("waiting").map(|t| t.id), Some("home"));
        assert_eq!(resolve("Overview").map(|t| t.id), Some("home"));
        assert_eq!(resolve("numbers").map(|t| t.id), Some("home"));
        assert_eq!(resolve("QUEUE").map(|t| t.id), Some("queue"));
        assert_eq!(resolve("focus").map(|t| t.id), Some("daily"));
        assert_eq!(resolve("Outbox").map(|t| t.id), Some("daily"));
        assert_eq!(resolve("Daily").map(|t| t.id), Some("daily"));
        assert_eq!(TABS[0].id, "home", "the landing page leads");
        assert_eq!(resolve("board").map(|t| t.id), Some("projects"));
        assert_eq!(resolve("forecast").map(|t| t.id), Some("log"));
        assert_eq!(resolve("Watch").map(|t| t.id), Some("sessions"));
        assert_eq!(resolve("shepherd").map(|t| t.id), Some("sessions"));
        assert_eq!(resolve("jobs").map(|t| t.id), Some("infra"));
        assert_eq!(resolve("CI").map(|t| t.id), Some("infra"));
        assert_eq!(resolve("machines").map(|t| t.id), Some("infra"));
        assert_eq!(resolve("Today").map(|t| t.id), Some("log"));
        assert_eq!(resolve("history").map(|t| t.id), Some("log"));
        assert_eq!(resolve("actions").map(|t| t.id), Some("log"));
        assert_eq!(resolve("fleet").map(|t| t.id), Some("sessions"));
        assert_eq!(resolve("Costs").map(|t| t.id), Some("costs"));
        assert_eq!(resolve("nope"), None);
    }

    #[test]
    fn a_moved_section_lands_on_its_new_tab_and_is_gone_from_the_old() {
        for (old_tab, old, new_tab, new) in MOVED {
            let from = resolve(old_tab).unwrap();
            assert!(!from.sections.contains(old), "{old} is still on {old_tab}");
            let to = resolve(new_tab).unwrap();
            assert!(
                to.sections.contains(new),
                "{new} is not a section of {new_tab}"
            );
        }
        assert_eq!(
            moved("Fleet", " Tokens ").map(|(t, s)| (t.id, s)),
            Some(("costs", "tokens"))
        );
        assert_eq!(
            moved("fleet", "accounts").map(|(t, s)| (t.id, s)),
            Some(("costs", "burn"))
        );
        assert_eq!(
            moved("fleet", "langfuse").map(|(t, s)| (t.id, s)),
            Some(("costs", "langfuse"))
        );
        assert_eq!(
            moved("fleet", "workers").map(|(t, s)| (t.id, s)),
            Some(("sessions", "fleet")),
            "Fleet's table is Sessions' Runners"
        );
        assert_eq!(
            moved("fleet", "inbox-triage"),
            None,
            "a runner is no section"
        );
        assert_eq!(moved("costs", "tokens"), None);
        // Each row's old tab is a tab or a retired name, matched as the tab it means: a row whose
        // tab resolves to nothing would never match.
        for m in MOVED {
            assert!(resolve(m.0).is_some(), "{} names no tab", m.0);
        }
        assert_eq!(
            moved(" Fleet ", "Tokens").map(|(t, s)| (t.id, s)),
            Some(("costs", "tokens")),
            "a retired tab's row, any case"
        );
        // Infra's old links (`#infra/red`, `hub tab infra fixes`) land on Alerts.
        for (old, new) in [
            ("red", "firing"),
            ("reds", "fixes"),
            ("fixes", "fixes"),
            ("health", "health"),
        ] {
            assert_eq!(
                moved("infra", old).map(|(t, s)| (t.id, s)),
                Some(("alerts", new)),
                "{old}"
            );
        }
        assert_eq!(moved("infra", "machines"), None, "machines stayed");
        assert_eq!(
            moved("home", "running").map(|(t, s)| (t.id, s)),
            Some(("queue", "running")),
            "Home's Running list is the Queue's Running section"
        );
        for old in ["governor", "cloud"] {
            assert_eq!(
                moved("infra", old).map(|(t, s)| (t.id, s)),
                Some(("infra", "machines")),
                "{old}"
            );
        }
        // The cloud one opens Machines under its chip, a chip the table has; the governor one
        // plain.
        assert_eq!(moved_chip("Infra", " Governor "), None);
        assert_eq!(moved_chip("infra", " Cloud "), Some(("machines", "cloud")));
        assert_eq!(moved_chip("infra", "machines"), None);
        for (_, old, table, chip) in MOVED_CHIPS {
            assert!(MOVED.iter().any(|m| m.1 == *old && m.3 == *table), "{old}");
            assert!(<crate::machines::Machine as crate::table::Row>::STATES.contains(chip));
        }
        // Fleet is Sessions now: `#fleet` and `hub --tab fleet` open Runners, its `fleet` section.
        let sessions = resolve("fleet").unwrap();
        assert_eq!(sessions.id, "sessions");
        assert_eq!(section("fleet"), Some("fleet"));
        assert_eq!(
            inner_tab(sessions, section("fleet")).map(|i| i.id),
            Some("runners")
        );
        assert_eq!(
            inner_tab(sessions, section("shepherd")).map(|i| i.id),
            Some("shepherd")
        );
        assert_eq!(inner_tab(sessions, None).map(|i| i.id), Some("sessions"));
        // Releases' Builds and Tests links land on Infra's Runs and Tests inner tabs.
        let infra = resolve("infra").unwrap();
        for (old, new) in [("builds", "runs"), ("Tests", "tests")] {
            let (t, s) = moved("releases", old).unwrap();
            assert_eq!((t.id, s), ("infra", new), "{old}");
            assert_eq!(inner_tab(infra, Some(s)).map(|i| i.id), Some(new));
        }
        assert_eq!(
            moved("releases", "runs").map(|(t, s)| (t.id, s)),
            Some(("infra", "runs")),
            "Release runs is Infra's Runs under release:*"
        );
        assert_eq!(moved_query("Releases", " Runs "), Some("release:*"));
        assert_eq!(moved_query("releases", "builds"), None);
        // The search is the one the Releases footer links to, not a second spelling of it.
        for (tab, old, _, q) in MOVED_QUERIES {
            assert!(MOVED.iter().any(|m| m.0 == *tab && m.1 == *old), "{old}");
            assert!(q.ends_with(crate::table::ANY), "{q}");
        }
        assert_eq!(
            crate::links::Link::to(crate::links::Kind::ReleaseRuns, "").href(),
            "#infra/runs?bq=release:*"
        );
    }

    #[test]
    fn every_old_hash_opens_its_new_home() {
        for (old, new) in ALIASES {
            let (tab, sec) = old.trim_start_matches('#').split_once('/').unwrap();
            let (to, section) = moved(tab, sec).unwrap_or_else(|| panic!("{old} is no alias"));
            let (path, query) = new
                .split_once('?')
                .map_or((*new, None), |(p, q)| (p, Some(q)));
            assert_eq!(path, format!("#{}/{section}", to.id), "{old}");
            assert_eq!(
                query.map(|q| q.split_once('=').unwrap().1),
                moved_query(tab, sec),
                "{old}'s search"
            );
            // The new home is a real section, on an inner tab that opens it.
            assert!(to.sections.contains(&section), "{old}");
        }
    }

    #[test]
    fn alerts_sits_just_before_infra_and_leads_with_what_is_firing() {
        let at = |id: &str| TABS.iter().position(|t| t.id == id).unwrap();
        assert_eq!(at("alerts") + 1, at("infra"));
        let alerts = resolve("alerts").unwrap();
        assert_eq!(
            alerts.sections,
            ["health", "firing", "fixes", "watches", "history"]
        );
        // Health opens with Firing; every old `#alerts/<section>` opens its inner tab.
        let at = |w: Option<&str>| inner_tab(alerts, w).map(|i| i.id);
        assert_eq!(at(None), Some("firing"));
        assert_eq!(at(Some("health")), Some("firing"));
        assert_eq!(at(Some("watches")), Some("watches"));
        assert_eq!(at(Some("history")), Some("history"));
        assert_eq!(section("fixes"), None, "a new section is no retired name");
        // The tenth tab on the number row is 0.
        assert_eq!(bar_digit("infra"), Some(9));
        assert_eq!(bar_digit("schedules"), Some(0));
        assert_eq!(bar_digit("alerts"), Some(8));
        assert_eq!(
            bar_digit("costs"),
            None,
            "the eleventh bar tab has no digit"
        );
    }

    #[test]
    fn the_groups_are_today_agents_projects_system_one_subject_each() {
        // One subject per group (P3 of can-we-fix-trader-logical-goblet.md): the day's tabs, the
        // agent tabs, the project tabs, and the system's, Alerts leading it.
        let groups: Vec<(&str, Vec<&str>)> = TABS.iter().fold(vec![], |mut g, t| {
            match g.last_mut() {
                Some((name, ids)) if *name == t.group => ids.push(t.id),
                _ => g.push((t.group, vec![t.id])),
            }
            g
        });
        assert_eq!(
            groups,
            [
                ("Today", vec!["home", "daily", "reports", "log"]),
                ("Agents", vec!["queue", "sessions"]),
                ("Projects", vec!["projects", "releases"]),
                (
                    "System",
                    vec!["alerts", "infra", "schedules", "costs", "stack"]
                ),
            ]
        );
        // The number row: Home 1, Reports 2, Log 3, Queue 4, Sessions 5, Projects 6, Releases 7,
        // Alerts 8, Infra 9, Schedules 0 (Fleet, 5 until 2026-11-12, is Sessions' Runners); Costs
        // and Stack are past the tenth, so Tab reaches them.
        let ids = [
            "home",
            "reports",
            "log",
            "queue",
            "sessions",
            "projects",
            "releases",
            "alerts",
            "infra",
            "schedules",
            "costs",
            "stack",
        ];
        let digits: Vec<Option<usize>> = ids.iter().map(|id| bar_digit(id)).collect();
        assert_eq!(
            digits,
            [
                Some(1),
                Some(2),
                Some(3),
                Some(4),
                Some(5),
                Some(6),
                Some(7),
                Some(8),
                Some(9),
                Some(0),
                None,
                None
            ]
        );
    }

    #[test]
    fn a_bar_label_is_the_digit_and_title_or_the_title_alone() {
        assert_eq!(bar_label("sessions"), "5 Sessions");
        assert_eq!(bar_label("alerts"), "8 Alerts");
        assert_eq!(bar_label("schedules"), "0 Schedules", "the tenth is 0");
        assert_eq!(bar_label("costs"), "Costs", "past the tenth");
        assert_eq!(bar_label("daily"), "Daily", "off the bar");
    }

    #[test]
    fn a_retired_name_that_became_a_section_opens_that_section() {
        assert_eq!(section("ci"), Some("ci"));
        assert_eq!(section("Machines"), Some("machines"));
        assert_eq!(section("jobs"), Some("jobs"));
        assert_eq!(section("shepherd"), Some("shepherd"));
        assert_eq!(section("history"), Some("history"));
        assert_eq!(section("actions"), Some("actions"));
        assert_eq!(section("forecast"), Some("forecast"));
        assert_eq!(section("today"), None, "the day view is Log's top");
        assert_eq!(section("outbox"), Some("outbox"));
        assert_eq!(
            section("board"),
            Some("board"),
            "the old Board tab is Projects' Board"
        );
        assert_eq!(section("focus"), None, "Daily has no focus section");
        assert_eq!(section("infra"), None, "a live tab is not a section");
        assert_eq!(section("waiting"), None, "Home has no waiting section");
        assert_eq!(section("nope"), None);
    }

    #[test]
    fn every_section_is_in_exactly_one_inner_tab() {
        for t in &TABS {
            assert_eq!(groups_check(t), Ok(()), "{}", t.id);
        }
        assert_eq!(resolve("costs").unwrap().inner.len(), 4);
        assert_eq!(resolve("infra").unwrap().inner.len(), 6);
    }

    #[test]
    fn a_section_with_its_own_page_size_names_it_and_every_other_pages_at_fold_rows() {
        for (s, n) in PAGE_ROWS {
            let (tab, sec) = s.split_once('/').map_or((None, *s), |(t, x)| (Some(t), x));
            assert!(
                TABS.iter()
                    .any(|t| tab.is_none_or(|id| t.id == id) && t.sections.contains(&sec)),
                "{s} is no tab's section"
            );
            assert_ne!(*n, FOLD_ROWS, "{s} restates the default page size");
            assert_eq!(page_rows(s), *n);
        }
        assert_eq!(page_rows("actions"), FOLD_ROWS);
        // Costs has a `table` and a `sessions` section too; Queue's and Sessions' sizes are theirs.
        assert_eq!(page_rows("table"), FOLD_ROWS);
        assert_eq!(page_rows("sessions"), FOLD_ROWS);
        assert_eq!(
            page_rows("candidates"),
            crate::queue::CANDIDATES_SHOWN,
            "the TUI fold"
        );
    }

    #[test]
    fn log_is_one_inner_tab_per_record_and_old_links_open_theirs() {
        let log = resolve("log").unwrap();
        let titles: Vec<&str> = log.inner.iter().map(|i| i.title).collect();
        assert_eq!(
            titles,
            ["Work", "Day", "Actions", "Changes", "Rundowns", "Judges", "Ranked"]
        );
        let at = |w: Option<&str>| inner_tab(log, w).map(|i| i.id);
        assert_eq!(at(None), Some("work"));
        assert_eq!(at(Some("history")), Some("day"));
        assert_eq!(at(Some("verdicts")), Some("judges"));
        assert_eq!(at(Some("judges")), Some("judges"));
        assert_eq!(at(Some("forecast")), Some("ranked"));
        assert_eq!(at(Some("actions")), Some("actions"));
        // a retired name that is a Log section (`#actions`) lands on the inner tab holding it
        assert_eq!(at(section("actions")), Some("actions"));
    }

    #[test]
    fn a_project_page_has_one_departments_tab_with_the_chips_its_type_gets_and_old_ids_land_there()
    {
        let ids = |p: Vec<Inner>| p.iter().map(|i| i.id).collect::<Vec<_>>();
        let nine: Vec<&str> = [
            "product",
            "engineering",
            "ops",
            "design",
            "analytics",
            "marketing",
            "legal",
            "support",
            "money",
        ]
        .to_vec();
        assert_eq!(dept_tab_ids().collect::<Vec<_>>(), nine);
        assert_eq!(dept_tabs(Some("app")), nine);
        assert_eq!(dept_tabs(Some("game")), nine);
        assert_eq!(dept_tabs(Some("infra")), ["engineering", "ops"]);
        assert!(dept_tabs(None).is_empty());
        let work = [
            "overview",
            "sprint",
            "rows",
            "deliverables",
            "releases",
            "stage",
            "activity",
            "knowledge",
        ];
        let mut page = work.to_vec();
        page.push("departments");
        assert_eq!(ids(project_page(&dept_tabs(Some("app")))), page);
        assert_eq!(ids(project_page(&dept_tabs(Some("infra")))), page);
        assert_eq!(ids(project_page::<&str>(&[])), work);
        assert_eq!(
            ids(project_depts(&dept_tabs(Some("infra")))),
            ["engineering", "ops"]
        );
        // every chip is a stages.md department, titled as it titles it
        let doc = crate::stages::stages_md_departments();
        assert_eq!(doc.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), nine);
        for d in &doc {
            let i = PROJECT_DEPTS.iter().find(|i| i.id == d.id).unwrap();
            assert_eq!(i.title, d.title, "{}", d.id);
            for part in ["needs", "numbers", "pipes"] {
                assert!(i.sections.contains(&format!("p-{}-{part}", d.id).as_str()));
            }
        }
        assert!(
            PROJECT_PAGE.iter().all(|i| !nine.contains(&i.id)),
            "a department is a chip, never an inner tab"
        );
        let at = |w: &str| project_target(w).map(|(i, c)| (i.id, c));
        assert_eq!(at("build"), Some(("deliverables", None)));
        assert_eq!(at("p-build"), Some(("deliverables", None)));
        for old in ["sprints", "past", "p-sprint-past"] {
            assert_eq!(at(old), Some(("sprint", None)), "{old}");
        }
        assert_eq!(at("departments"), Some(("departments", None)));
        assert_eq!(
            at("departments/legal"),
            Some(("departments", Some("legal")))
        );
        assert_eq!(at("Departments/nope"), Some(("departments", None)));
        for d in &nine {
            assert_eq!(at(d), Some(("departments", Some(*d))), "old id {d}");
        }
        assert_eq!(at("p-legal-checks"), Some(("departments", Some("legal"))));
        assert_eq!(
            at("p-marketing-outbound"),
            Some(("departments", Some("marketing")))
        );
        assert_eq!(project_target("legal").map(|t| t.0.id), Some("departments"));
        assert_eq!(at("nope"), None);
        let mut all: Vec<&str> = PROJECT_PAGE
            .iter()
            .chain(PROJECT_DEPTS.iter())
            .flat_map(|i| i.sections.to_vec())
            .collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n, "a section id names one inner tab or chip");
    }

    #[test]
    fn the_board_is_projects_all_rows_and_its_old_name_lands_there() {
        let projects = resolve("projects").unwrap();
        let at = |w: Option<&str>| inner_tab(projects, w).map(|i| i.id);
        assert_eq!(at(None), Some("list"));
        assert_eq!(at(section("board")), Some("all"));
        assert_eq!(at(Some("all")), Some("all"));
        assert_eq!(at(Some("deliverables")), Some("deliverables"));
        assert_eq!(at(Some("sprints")), Some("sprints"));
        assert_eq!(at(Some("requirements")), Some("ladder"));
        assert_eq!(at(Some("ladder")), Some("ladder"));
        let titles: Vec<&str> = projects.inner.iter().map(|i| i.title).collect();
        assert_eq!(
            titles,
            [
                "Projects",
                "Board",
                "Sprints",
                "Deliverables",
                "Coverage",
                "Ladder"
            ]
        );
        assert_eq!(at(Some("coverage")), Some("coverage"));
        assert!(!OFF_BAR.contains(&"board"), "no Board tab to leave off");
    }

    #[test]
    fn infra_old_links_open_their_inner_tab() {
        let infra = resolve("infra").unwrap();
        let at = |w: Option<&str>| inner_tab(infra, w).map(|i| i.id);
        assert_eq!(at(None), Some("machines"));
        assert_eq!(at(Some("pools")), Some("machines"));
        // `ci` is the Runners head's section, so the old CI inner tab's links open Runners.
        assert_eq!(at(Some("ci")), Some("runners"));
        assert_eq!(at(Some("runners")), Some("runners"));
        assert_eq!(at(Some("waiting")), Some("runners"));
        assert_eq!(at(Some("runs")), Some("runs"));
        assert_eq!(at(Some("pipelines")), Some("pipelines"));
        assert_eq!(at(Some("tests")), Some("tests"));
        assert_eq!(at(Some("quarantine")), Some("tests"));
        assert_eq!(at(Some("jobs")), Some("jobs"));
        let titles: Vec<&str> = infra.inner.iter().map(|i| i.title).collect();
        assert_eq!(
            titles,
            ["Machines", "Runners", "Runs", "Pipelines", "Tests", "Jobs"]
        );
        // a retired tab name that became a section lands on the inner tab holding it
        assert_eq!(at(section("ci")), Some("runners"));
        assert_eq!(at(section("machines")), Some("machines"));
    }

    #[test]
    fn an_unknown_section_in_a_group_fails_the_check() {
        // The negative control: the check is not vacuous.
        let costs = *resolve("costs").unwrap();
        const BAD: &[Inner] = &[Inner {
            id: "limits",
            title: "Limits",
            sections: &["burn", "nope"],
        }];
        assert!(groups_check(&Tab {
            inner: BAD,
            ..costs
        })
        .is_err());
        const DUP: &[Inner] = &[
            Inner {
                id: "a",
                title: "A",
                sections: &["totals", "sessions", "spend", "table"],
            },
            Inner {
                id: "a",
                title: "A",
                sections: &[
                    "burn",
                    "consumers",
                    "tokens",
                    "langfuse",
                    "sections",
                    "budget",
                ],
            },
        ];
        assert!(groups_check(&Tab {
            inner: DUP,
            ..costs
        })
        .is_err());
        // Out of order is not sound either: Limits before Spend, which `sections` lists first.
        const ORDER: &[Inner] = &[
            Inner {
                id: "limits",
                title: "Limits",
                sections: &["burn", "consumers"],
            },
            Inner {
                id: "spend",
                title: "Spend",
                sections: &["totals", "sessions", "spend", "table", "sections"],
            },
            Inner {
                id: "models",
                title: "Models",
                sections: &["tokens", "langfuse"],
            },
            Inner {
                id: "budget",
                title: "Budget",
                sections: &["budget"],
            },
        ];
        assert!(groups_check(&Tab {
            inner: ORDER,
            ..costs
        })
        .is_err());
    }

    #[test]
    fn the_inner_tab_a_word_opens() {
        let costs = resolve("costs").unwrap();
        let at = |w: Option<&str>| inner_tab(costs, w).map(|i| i.id);
        // the URL's inner tab opens
        assert_eq!(at(Some("models")), Some("models"));
        assert_eq!(at(Some(" Spend ")), Some("spend"));
        // a missing or unknown word falls to the first, Spend
        assert_eq!(at(None), Some("spend"));
        assert_eq!(at(Some("nope")), Some("spend"));
        // the spend table is Spend's, and the retired #costs/fleet link falls to Spend too
        assert_eq!(at(Some("fleet")), Some("spend"));
        assert_eq!(at(Some("sessions")), Some("spend"));
        // an old section link opens the inner tab now holding it
        assert_eq!(at(Some("burn")), Some("limits"));
        assert_eq!(at(Some("langfuse")), Some("models"));
        assert_eq!(at(Some("table")), Some("spend"));
        // a moved section still lands: fleet/tokens is costs/tokens, which Models holds
        let (tab, sec) = moved("fleet", "tokens").unwrap();
        assert_eq!(inner_tab(tab, Some(sec)).map(|i| i.id), Some("models"));
        // a tab with no inner tabs has none
        assert_eq!(inner_tab(resolve("queue").unwrap(), Some("needs")), None);
        // the Queue's old table and state ids still land on a section
        for (old, tab, sec) in [
            ("table", "queue", "needs"),
            ("waiting", "queue", "needs"),
            ("review", "queue", "pr"),
            ("queued", "queue", "next"),
            ("done", "log", "work"),
        ] {
            assert_eq!(
                moved("queue", old).map(|(t, s)| (t.id, s)),
                Some((tab, sec)),
                "{old}"
            );
        }
        // Releases: the apps and an opened one, then Flow; its old Release runs tab is Infra's.
        let rel = resolve("releases").unwrap();
        let at = |w: Option<&str>| inner_tab(rel, w).map(|i| i.id);
        assert_eq!(at(None), Some("apps"));
        assert_eq!(at(Some("detail")), Some("apps"));
        assert_eq!(
            at(Some("runs")),
            Some("apps"),
            "no Release runs tab: falls to the first"
        );
        assert_eq!(at(Some("swimlanes")), Some("flow"));
        assert_eq!(at(Some("project:binks")), Some("apps"));
        let titles: Vec<&str> = rel.inner.iter().map(|i| i.title).collect();
        assert_eq!(titles, ["Apps", "Flow"]);
        // Costs' Sections is on Spend, beside the spend it cuts, and Home has no spend or health.
        assert_eq!(
            inner_tab(costs, Some("sections")).map(|i| i.id),
            Some("spend")
        );
        let home = resolve("home").unwrap();
        for gone in ["spend", "health"] {
            assert!(!home.sections.contains(&gone), "{gone}");
        }
    }

    #[test]
    fn a_count_shows_only_for_flagged_sections_of_that_inner_tab() {
        let costs = resolve("costs").unwrap();
        let n =
            |id: &str, f: &[&str]| inner_count(costs.inner.iter().find(|i| i.id == id).unwrap(), f);
        assert_eq!(n("limits", &[]), 0);
        assert_eq!(n("limits", &["burn"]), 1);
        assert_eq!(n("limits", &["burn", "consumers"]), 2);
        assert_eq!(n("models", &["tokens", "langfuse", "burn"]), 2);
        assert_eq!(n("spend", &["burn"]), 0);
    }
}
