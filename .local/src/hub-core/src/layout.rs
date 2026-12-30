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
    /// The site that shows it, a [`SITES`] id: the host that serves the tab. Each site is one run
    /// of `TABS`, so a site never splits the order or moves a digit.
    pub site: &'static str,
    /// The sidebar heading over the tab inside its site (agent-web's category, "Live", "Health"),
    /// empty for a root tab titled as its site, which the switcher's link stands for (the
    /// Overview), first in its site and listed under no heading. Each group is one unbroken
    /// run of its site's tabs (`each_group_is_one_run_inside_its_site`), so a heading never splits
    /// the order or moves a digit. The TUI bar does not draw groups.
    pub group: &'static str,
    pub title: &'static str,
    pub question: &'static str,
    pub sections: &'static [&'static str],
    pub inner: &'static [Inner],
}

/// One site: a host's worth of tabs. Its id is what `Tab::site` names. Hostnames are not here
/// (this source is public): home-config's `config/sites.yaml` maps each id to its host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Site {
    pub id: &'static str,
    /// The site's name: its link in agent-web's site switcher, and its heading on the bare page
    /// (no site list), which has no switcher.
    pub title: &'static str,
}

/// The app's name: the brand that links to the front site (`SITES` first) and that site's page name.
pub const BRAND: &str = "kblab";

/// The sites, in the order their tabs run in `TABS`: the overview of everything, the human's work,
/// the agents, and ops. Every tab is on exactly one (`every_tab_is_on_one_site` checks).
pub const SITES: [Site; 4] = [
    Site {
        id: "kblab",
        title: "Overview",
    },
    Site {
        id: "work",
        title: "Work",
    },
    Site {
        id: "agents",
        title: "Agents",
    },
    Site {
        id: "ops",
        title: "Ops",
    },
];

/// The site `id` names.
pub fn site(id: &str) -> Option<&'static Site> {
    SITES.iter().find(|s| s.id == id)
}

/// The tabs one site shows, in order.
pub fn site_tabs(id: &str) -> impl Iterator<Item = &'static Tab> + '_ {
    TABS.iter().filter(move |t| t.site == id)
}

// Flow's sections, each listed once: the first `FLOW_WORK` are its Work inner tab's, those to
// `FLOW_STATS` its Stats', the rest its Factory's.
const FLOW_SECTIONS: &[&str] = &[
    "flow",
    "state",
    "inbox",
    "candidates",
    "gates",
    "intake",
    "controls",
    "stats",
    "factory",
];
const FLOW_WORK: usize = 7; // mechanism: where Work's sections end in FLOW_SECTIONS, layout and no operator choice
const FLOW_STATS: usize = 8; // mechanism: where Stats' sections end in FLOW_SECTIONS, layout and no operator choice

pub const TABS: [Tab; 16] = [
    // The Overview, the front page: is everything OK? Work's, the agents' and ops' headline cards
    // (`cards::overview`), each opening its tab on its own site's host, each section under a
    // heading that opens its site, the vitals (fleet-bench's KPIs against their targets) leading
    // the Agents section. The agents and ops sites have no root of their own: `#agents` and `#ops`
    // land on their section here (`RETIRED`). Then the Directory, every system the site list names
    // in one table, its section a facet (`sites::List::directory`).
    Tab {
        id: "kblab",
        site: "kblab",
        group: "",
        title: "Overview",
        question: "Is everything OK?",
        sections: &["work", "agents", "ops", "directory"],
        inner: &[],
    },
    // The work site's page: every action that waits on the human. Is everything OK is the Overview.
    Tab {
        id: "home",
        site: "work",
        group: "Today",
        title: "Home",
        question: "What needs me?",
        sections: &["needs", "proposals"],
        inner: &[],
    },
    // The daily note behind its nav (the places, Daily first, then the note's parts); the outbox
    // (the doc and Handled today) opens from that nav, so it is a section here, not a tab of its own.
    // The day's briefing is drawn as one of the note's sections.
    Tab {
        id: "daily",
        site: "work",
        group: "Today",
        title: "Daily",
        question: "What is my day?",
        sections: &["nav", "lanes", "briefing", "rollup", "sections", "outbox"],
        inner: &[],
    },
    // Every report an agent filed for the human (`hub_core::reports`, from `notes report list`):
    // Today is one table, what needs the human first, then today's and the week's unread, the
    // day's digests and the human's own captures (its state chips pick one); Archive is every
    // other report, a table of its own with a `day:` filter. Rundowns are the shepherd's sum-ups
    // (`fleet-shepherd log --rundown`): a report to the human too.
    Tab {
        id: "reports",
        site: "work",
        group: "Today",
        title: "Reports",
        question: "What did agents report to me?",
        sections: &["reports", "archive", "rundowns"],
        inner: &[
            Inner {
                id: "today",
                title: "Today",
                sections: &["reports"],
            },
            Inner {
                id: "archive",
                title: "Archive",
                sections: &["archive"],
            },
            Inner {
                id: "rundowns",
                title: "Rundowns",
                sections: &["rundowns"],
            },
        ],
    },
    Tab {
        id: "projects",
        site: "work",
        group: "Plan",
        title: "Projects",
        question: "Where is each project, and its tasks?",
        sections: &[
            "cards",
            "sprints",
            "deliverables",
            "stages",
            "requirements",
            "coverage",
        ],
        // The project list (every project's rows are the Tasks tab, Board until 2026-12-18),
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
                id: "sprints",
                title: "Sprints",
                sections: &["sprints"],
            },
            Inner {
                id: "deliverables",
                title: "Deliverables",
                sections: &["deliverables"],
            },
            // The stage ladder, then Coverage: every product's departments against what its stage
            // requires (Coverage's own inner tab until 2026-12-18).
            Inner {
                id: "ladder",
                title: "Ladder",
                sections: &["stages", "requirements", "coverage"],
            },
        ],
    },
    // Every task at every stage as one list (`hub_core::tasks::all`, agent-web `/api/tasks`): the
    // board's rows, the queue's items and the inbox's lines, each a filter of this table away
    // from the tab that shows it (ar-8178, epic ar-7961).
    Tab {
        id: "tasks",
        site: "work",
        group: "Plan",
        title: "Tasks",
        question: "Which tasks are there, and where is each?",
        sections: &["table"],
        inner: &[],
    },
    Tab {
        id: "flow",
        site: "agents",
        group: "Live",
        title: "Flow",
        question: "Where is work, and what moves it?",
        // The rail, then the picked state's panel: its one table (`state`, under that state's
        // chip), for the inbox every waiting line with its triage actions (`inbox`), for the
        // agent board the candidates, for the intake link its gates (`gates`: the daily
        // cap, the admission window, each board's intake and inbox, and the hours) and every
        // line's trace through them (`intake`), or, for the
        // dispatch link, its controls (`controls`: the dispatch and class mix settings,
        // and each project's dispatch, share and focus). Those are Work; Stats (`stats`) holds the
        // head line, the verdict lines and the picked entry's snapshot figures, and the lanes.
        // Both draw the rail, since picking a node is how either moves between stages. Factory
        // (`factory`, `hub_core::factory`) is the definition each project runs on: its hash, what
        // it changes from the base, its stages, workers and gates.
        sections: FLOW_SECTIONS,
        inner: &[
            Inner {
                id: "work",
                title: "Work",
                sections: FLOW_SECTIONS.split_at(FLOW_WORK).0,
            },
            Inner {
                id: "stats",
                title: "Stats",
                sections: FLOW_SECTIONS.split_at(FLOW_STATS).0.split_at(FLOW_WORK).1,
            },
            Inner {
                id: "factory",
                title: "Factory",
                sections: FLOW_SECTIONS.split_at(FLOW_STATS).1,
            },
        ],
    },
    // Every agent at work: the sessions (one row each, an opened one's page), the runners that
    // work on their own (agentctl's lanes and budgets, each with its page), the shepherd's pass,
    // and each harness and model's real work (`agent_lanes`; an inner tab
    // here, never a tab of its own: the human, 2026-12-20). Runners keeps the `fleet` section id
    // (Fleet was its own tab until 2026-11-12), so `#fleet` and `hub --tab fleet` land on it, as
    // `ci` does on Infra's CI runners.
    Tab {
        id: "sessions",
        site: "agents",
        group: "Live",
        title: "Sessions",
        question: "What is each agent doing, and who is working?",
        sections: &["sessions", "detail", "fleet", "shepherd", "lanes"],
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
            Inner {
                id: "lanes",
                title: "Lanes",
                sections: &["lanes"],
            },
        ],
    },
    Tab {
        id: "log",
        site: "agents",
        group: "Record",
        title: "Log",
        question: "What happened?",
        sections: &["work", "day", "history", "actions", "changes"],
        // One inner tab per record. The day's history is its day picker, so it rides with Day.
        // Intake went to Flow's intake panel and Rundowns to Reports; Judges and Ranked were
        // removed (their CLIs stay: `agentctl-session-outcomes worst`, `fleet-bench`).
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
        ],
    },
    // Every dollar figure the other tabs showed is here, cut nine ways; they keep a one-line
    // badge that links in.
    Tab {
        id: "costs",
        site: "agents",
        group: "Record",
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
            "consumers",
            "cpu",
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
                sections: &["burn", "consumers", "cpu"],
            },
            Inner {
                id: "tokens",
                title: "Tokens",
                sections: &["tokens", "langfuse"],
            },
            Inner {
                id: "budget",
                title: "Budget",
                sections: &["budget"],
            },
        ],
    },
    // The scorecard described once (`scorecard::page`): the vitals, every other KPI past its
    // limit, bottlenecks, the queue and the model lanes. `hub scorecard --md` prints the same page
    // for the briefing. The bash scorecard's other sections (ETA accuracy, rule numbers, release
    // windows, where the time went, agent depth, session time) are still `fleet-bench scorecard`.
    Tab {
        id: "scorecard",
        site: "agents",
        group: "Record",
        title: "Scorecard",
        question: "Is the fleet meeting its bars, and where is it held up?",
        sections: &["front", "past", "bottlenecks", "queue", "models"],
        inner: &[],
    },
    // Every operator-tunable value the fleet reads at run time, each with the value in force, its
    // default, where it came from and until when, set live with no PR (`hub_core::settings_page`,
    // the `settings` CLI is the one writer). Fleet is one shared table of every key whose
    // `settings_page::inner_of` is `fleet` (`settings_rows::SettingRow`, its section a column and a
    // facet); intake's and dispatch's are Flow's link panels (`gates`, `controls`), and home-config's app flags are Releases' Flags. Switches is
    // the live state that has a writer of its own (holds, the machine mode:
    // `hub_core::settings_live`), which the page reads and calls; a Sentinel watch's pause and
    // quarantine are on Alerts' Watches.
    Tab {
        id: "settings",
        site: "agents",
        group: "Setup",
        title: "Settings",
        question: "What can I change on the fleet, and what is changed from its default?",
        sections: &["settings", "switches"],
        inner: &[
            Inner {
                id: "fleet",
                title: "Fleet",
                sections: &["settings"],
            },
            Inner {
                id: "switches",
                title: "Switches",
                sections: &["switches"],
            },
        ],
    },
    // Alerts leads the ops site, so its host opens on what is firing (a site opens on its first tab).
    Tab {
        id: "alerts",
        site: "ops",
        group: "Health",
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
        site: "ops",
        group: "Health",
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
            "providers",
        ],
        // What is red and its fixes moved to Alerts (MOVED). Runners keeps the `ci` section id
        // (the CI head), so `#ci`, `#infra/ci` and `hub --tab ci` still land on it; then the
        // jobs waiting for a runner and the local Unity gate's failures. Runs is every run of 30
        // days (`hub_core::builds`), Pipelines each repo's workflows (`hub_core::pipelines`),
        // Tests the declared test workflows' suites (`hub_core::junit`) and the quarantine.
        // Providers is the third-party services we depend on (`hub_core::providers`).
        inner: &[
            Inner {
                id: "machines",
                title: "Machines",
                sections: &["machines", "pools"],
            },
            Inner {
                id: "runners",
                title: "CI runners",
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
            Inner {
                id: "providers",
                title: "Providers",
                sections: &["providers"],
            },
        ],
    },
    // The channels (`hub_core::releases`) and each opened row, then Timeline: one project's CI and
    // release runs as swimlanes over a window (`hub_core::lanes`). Every CI run, the ones tied to a
    // release included, is Infra's Runs (`release:*`); the Apps page ends in a linked count of them.
    Tab {
        id: "releases",
        site: "ops",
        group: "Delivery",
        title: "Releases",
        question: "What is deployed where, and which builds made it?",
        sections: &["table", "detail", "swimlanes", "flags"],
        // Three questions: what is deployed where (the apps and an opened one), how a project's
        // CI and releases moved over a window, and which flags each app runs with.
        inner: &[
            Inner {
                id: "apps",
                title: "Apps",
                sections: &["table", "detail"],
            },
            Inner {
                id: "flow",
                title: "Timeline",
                sections: &["swimlanes"],
            },
            // home-config's app flags (`hub_core::app_flags`): what each app's flag file says on
            // master and where the rollout is, with the switches. Read only on this inner tab:
            // Forgejo and the cluster are the slowest reads. Settings' Apps until 2026-12-02.
            Inner {
                id: "flags",
                title: "Flags",
                sections: &["flags"],
            },
        ],
    },
    Tab {
        id: "schedules",
        site: "ops",
        group: "Delivery",
        title: "Schedules",
        question: "What runs on its own, and why?",
        sections: &["table", "detail"],
        inner: &[],
    },
];

/// The rows a page of agent-web lists when its section has no `PAGE_ROWS` entry, and the TUI's
/// folded Log sections before "+N older". agent-web's `LOG_ROWS` (static/ui.js) is this number;
/// its assets test checks.
pub const FOLD_ROWS: usize = 50;

/// The sections whose page size comes from their data, read with `page_rows`; every other section
/// pages at `FOLD_ROWS`. Page size is never cut to fit a page's height: a shared table's rows
/// scroll inside its own panel on a desk (app.css `.tbl-body`), so a tab stays under three screens
/// at 1400x900 at any page size (render.mjs, dashboards.md rule 4). The server pages each with its
/// section's data (`table::page`, and `table::page_of` for Reports' rundown cards), so the page
/// holds no copy. Why each size:
/// - A rundown is a card, not a table row, so it does not scroll in a panel: Rundowns was 6,362 px
///   unpaged (2026-11-12).
/// - Candidates page at the TUI fold, `queue::CANDIDATES_SHOWN` (30).
/// - Jobs' rows are one line and Unity gates alone finish about a thousand runs a day: 200; an
///   opened run's jobs page as Jobs, so a matrix run is one page and its Steps fold, drawn from
///   the same rows, lists every job.
/// - Infra's CI runs, a run's suites, the quarantine (and the flake cases under it) are one line a row: 100;
///   an opened suite's tests page as its suites.
pub const PAGE_ROWS: &[(&str, usize)] = &[
    ("rundowns", 30),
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
    // agent-web's Waiting tab (its section id was `asks`) became Home. The TUI's old Overview
    // became Home too, and `overview` is the live Overview's title now (2026-12-02): a title
    // resolves after this list, so the word is no longer retired.
    ("waiting", "home"),
    ("asks", "home"),
    // Home's Numbers heading: the session counts head Running and the spend is its own SPEND line.
    ("numbers", "home"),
    // agent-web's Watch and Shepherd: one row per session on Sessions, the shepherd its inner tab.
    ("watch", "sessions"),
    ("shepherd", "sessions"),
    // Fleet: its runners are Sessions' Runners (the `fleet` section) and its session rows were
    // the Sessions table again (2026-11-12); `#fleet/<runner>` is links::RETIRED_TAB_PAGES.
    ("fleet", "sessions"),
    // The Queue tab became Flow (2026-12-01, P4 of expressive-conjuring-twilight.md): the rail is
    // its header and the queue stays the store behind it. `#queue/<item>` opens that item on Flow.
    ("queue", "flow"),
    // The TUI's Jobs, CI and Machines tabs and agent-web's Jobs tab: sections of Infra now,
    // one MACHINES table in place of POOLS, CI by machine and the Machines tab.
    ("jobs", "infra"),
    ("ci", "infra"),
    ("machines", "infra"),
    // The TUI's Today and History and agent-web's Actions: Log's day view, its day list and its
    // folded Actions section.
    ("today", "log"),
    ("history", "log"),
    ("actions", "log"),
    // The TUI's old Forecast tab, whose last reader (the Sessions ETA and detail timeline) went
    // with epic ar-12039: an old link opens Sessions.
    ("forecast", "sessions"),
    // The Outbox tab (the landing page until 2026-11-05) is a section of Daily, opened from its
    // nav; Focus is Daily, the daily note's own name.
    ("outbox", "daily"),
    ("focus", "daily"),
    // agent-web's Board tab, then Projects' Board inner tab (2026-11-12): every project's rows
    // are the Tasks table (2026-12-18, P6 of after-teh-kblab-refafotdc-cached-teacup.md).
    ("board", "tasks"),
    // The Stack tab (flows, skills, subagents, hooks, rules), cut with P6: its flows are
    // ARCHITECTURE.md's, skill spend is Costs', and the agents site opens on Flow.
    ("stack", "flow"),
    // The Agents and Ops roots: their cards were the Overview's Agents and Ops sections, so an old
    // `#agents` or `#ops` opens that section (`section`), the vitals leading Agents (2026-12-18,
    // P4 of after-teh-kblab-refafotdc-cached-teacup.md). Each site's host opens on its first tab.
    ("agents", "kblab"),
    ("ops", "kblab"),
];

/// Sections that moved to another tab: (old tab, old section, new tab, new section), so
/// `hub tab fleet tokens`, `hub --tab 'fleet tokens'` and agent-web's `#fleet/tokens` still land
/// where the content went. An empty old section is the retired tab itself (`section`). Keep a
/// row here for good once it has shipped.
pub const MOVED: &[(&str, &str, &str, &str)] = &[
    // Projects' Board inner tab and its board section: every project's rows are the Tasks table,
    // whose rows and chips are the board's (2026-12-18). A row link's search carries over.
    ("projects", "all", "tasks", "table"),
    ("projects", "board", "tasks", "table"),
    // The TUI's Today tab is Log's Day, not Log's first inner tab (Work).
    ("today", "", "log", "day"),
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
    // Costs' Models inner tab is Tokens: it holds where the tokens go and what Langfuse sees,
    // while the per-model table is Spend's model cut (P15 of how-comd-hwen-iopen-stateless-quill).
    ("costs", "models", "costs", "tokens"),
    // Costs' Pace config table: every pace number is a Settings row, edited there; Limits keeps the
    // burn (2026-11-30, P2 of settings-page.md).
    ("costs", "pace", "settings", "settings"),
    // Settings' Intake, Projects and Apps groups, each its own inner tab under the Fleet strip
    // (2026-12-01, P2 of let-do-a-pass-dapper-forest.md): the old anchors open it.
    // Settings' Intake inner tab went to Flow's intake link, beside the hold it gates
    // (2026-12-07, the human: "lets just have it in flow").
    ("settings", "settings-intake", "flow", "gates"),
    ("settings", "set-intake", "flow", "gates"),
    ("settings", "intake", "flow", "gates"),
    // Settings' Projects inner tab and Fleet's dispatch groups are Flow's dispatch link panel.
    ("settings", "settings-projects", "flow", "controls"),
    ("settings", "set-projects", "flow", "controls"),
    ("settings", "projects", "flow", "controls"),
    ("settings", "settings-dispatch", "flow", "controls"),
    ("settings", "settings-classes", "flow", "controls"),
    ("settings", "settings-kinds", "flow", "controls"),
    ("settings", "settings-apps", "releases", "flags"),
    // Fleet's KPI section, then Settings' Bars inner tab (2026-12-08): the bars are no settings
    // since ar-11681 (kpi-thresholds is their one home, changed by a PR), so both open the vitals,
    // where each KPI shows against its bar.
    ("settings", "settings-kpi", "kblab", "agents"),
    ("settings", "bars", "kblab", "agents"),
    // Settings' Watches inner tab: one Watches table, Alerts', with each watch's pause and
    // quarantine on its row (2026-12-18, P3 of after-teh-kblab-refafotdc-cached-teacup.md).
    ("settings", "watches", "alerts", "watches"),
    ("settings", "settings-watches", "alerts", "watches"),
    // Home's Running list: Flow's one table under the running chip holds every running item,
    // with its session (2026-11-23, p1 of waht-noise-would-you-jolly-cosmos.md).
    ("home", "running", "flow", "state"),
    // The Queue's state ids and the Flow tab's sections per state: one table now, the picked
    // state's (2026-12-02, P2 of we-ned-to-sclen-lexical-rossum.md). Each opens it under its
    // chip (`MOVED_CHIPS`); what waits on the human is Home's Needs you, and Done left for Log.
    ("queue", "table", "flow", "state"),
    ("queue", "waiting", "home", "needs"),
    ("queue", "review", "flow", "state"),
    ("queue", "queued", "flow", "state"),
    ("queue", "done", "log", "work"),
    ("flow", "needs", "home", "needs"),
    ("flow", "stuck", "flow", "state"),
    ("flow", "running", "flow", "state"),
    ("flow", "pr", "flow", "state"),
    ("flow", "next", "flow", "state"),
    // The vitals head the Overview's Agents section, beside the agents' cards (2026-12-18, P4 of
    // after-teh-kblab-refafotdc-cached-teacup.md); they were Home's, then the Agents root's.
    ("home", "vitals", "kblab", "agents"),
    ("kblab", "vitals", "kblab", "agents"),
    ("agents", "vitals", "kblab", "agents"),
    // The Agents and Ops roots themselves (`RETIRED`): each opens its Overview section, as the
    // TUI's Today opens Log's Day, so agent-web's MOVED scrolls there on a hash change too.
    ("agents", "", "kblab", "agents"),
    ("ops", "", "kblab", "ops"),
    // Settings' Apps inner tab (its `set-apps` section) is Releases' Flags, beside the apps whose
    // flags they are (the same plan).
    ("settings", "apps", "releases", "flags"),
    ("settings", "set-apps", "releases", "flags"),
    // Daily's Intake panel under the outbox: every waiting line and its triage actions are the
    // Flow tab's inbox section, opened from the rail's inbox (2026-12-05, P4 of
    // can-we-do-a-frolicking-mitten.md).
    ("daily", "outbox-intake", "flow", "inbox"),
    // Log down to Work, Day, Actions and Changes (2026-12-18, P5 of
    // after-teh-kblab-refafotdc-cached-teacup.md): a rundown is a report to the human, the intake
    // trace sits under Flow's intake link beside its gates and hours. Judges and Ranked were
    // removed: a judge's page is its runner's on Sessions' Runners, and the sessions a day ran are
    // Day's table.
    ("log", "rundowns", "reports", "rundowns"),
    ("log", "intake", "flow", "intake"),
    ("log", "judges", "sessions", "fleet"),
    ("log", "verdicts", "sessions", "fleet"),
    ("log", "ranked", "log", "day"),
];

/// A moved name that opens its new table under a state chip, on both surfaces: (tab, old
/// section, table, chip). agent-web's app.js MOVED carries the same chips as a query.
pub const MOVED_CHIPS: &[(&str, &str, &str, &str)] = &[
    ("infra", "cloud", "machines", "cloud"),
    ("home", "running", "state", "running"),
    ("queue", "review", "state", "on a PR"),
    ("queue", "queued", "state", "ready"),
    ("flow", "stuck", "state", "stuck"),
    ("flow", "running", "state", "running"),
    ("flow", "pr", "state", "on a PR"),
    ("flow", "next", "state", "ready"),
];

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
    ("#costs/models", "#costs/tokens"),
    ("#settings/settings-intake", "#flow/gates"),
    ("#settings/set-intake", "#flow/gates"),
    ("#settings/intake", "#flow/gates"),
    ("#settings/settings-projects", "#flow/controls"),
    ("#settings/set-projects", "#flow/controls"),
    ("#settings/projects", "#flow/controls"),
    ("#settings/settings-dispatch", "#flow/controls"),
    ("#settings/settings-classes", "#flow/controls"),
    ("#settings/settings-kinds", "#flow/controls"),
    ("#settings/settings-apps", "#releases/flags"),
    ("#settings/settings-kpi", "#kblab/agents"),
    ("#settings/bars", "#kblab/agents"),
    ("#settings/watches", "#alerts/watches"),
    ("#settings/settings-watches", "#alerts/watches"),
    ("#settings/set-apps", "#releases/flags"),
    ("#settings/apps", "#releases/flags"),
    ("#home/vitals", "#kblab/agents"),
    ("#kblab/vitals", "#kblab/agents"),
    ("#agents/vitals", "#kblab/agents"),
    ("#daily/outbox-intake", "#flow/inbox"),
    ("#projects/all", "#tasks/table"),
    ("#projects/board", "#tasks/table"),
    ("#log/rundowns", "#reports/rundowns"),
    ("#log/intake", "#flow/intake"),
    ("#log/judges", "#sessions/fleet"),
    ("#log/verdicts", "#sessions/fleet"),
    ("#log/ranked", "#log/day"),
];

/// The table and chip a moved name opens under (`MOVED_CHIPS`), any case.
pub fn moved_chip(tab: &str, sec: &str) -> Option<(&'static str, &'static str)> {
    let id = resolve(&tab.trim().to_ascii_lowercase())?.id;
    let sec = sec.trim().to_ascii_lowercase();
    // A retired tab's rows (`queue review`) match as `moved` matches them.
    MOVED_CHIPS
        .iter()
        .find(|m| m.1 == sec && resolve(m.0).is_some_and(|t| t.id == id))
        .map(|m| (m.2, m.3))
}

/// An opened project's page, as inner tabs (`#projects/<profile>/<name>/<id>`): what needs the
/// human (the work's and every department's) and the systems at a glance first, then the work:
/// its sprints, its rows, its epics, the next stage's checklist and what happened, then one
/// Departments tab holding the project's departments as chips ([`PROJECT_DEPTS`]). Overview is
/// the default; a section id opens the inner tab holding it.
pub const PROJECT_PAGE: [Inner; 10] = [
    Inner {
        id: "overview",
        title: "Overview",
        sections: &["p-needs", "p-flight", "p-systems"],
    },
    // The project's sprints: its open and queued windows in one table, the scored past
    // (`hub_core::project_sprints`) and By area across sprints; the windows were Board's table.
    Inner {
        id: "sprint",
        title: "Sprint",
        sections: &["p-sprint", "p-sprint-past", "p-sprint-across"],
    },
    Inner {
        id: "rows",
        title: "Board",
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
    // What each version shipped, newest first (`hub_core::releases::changelog`).
    Inner {
        id: "changelog",
        title: "Changelog",
        sections: &["p-changelog"],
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
    // Knowledge's CHANGELOG section (2026-12-29): every version has its own tab.
    ("p-space-changelog", "changelog"),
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

/// The layout's tabs the TUI's number row leaves off: Daily, which only agent-web lists, Tasks,
/// every project's rows, and Scorecard, a daily read whose digit would push Alerts off 0; Tab
/// steps onto the last two.
pub const OFF_BAR: [&str; 3] = ["daily", "tasks", "scorecard"];

/// A tab's key on the TUI's number row: 1 for the first, 0 for the tenth; a tab past the tenth
/// has none. Tab and Shift-Tab step through every tab, so one off the bar is still reached.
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
    if s.is_empty() {
        return None;
    }
    MOVED
        .iter()
        .find(|m| m.1 == s && resolve(m.0).is_some_and(|t| t.id == id))
        .and_then(|m| Some((resolve(m.2)?, m.3)))
}

/// The sections of the tab `resolve` finds, in its order; none for a name it does not know.
pub fn sections(name: &str) -> &'static [&'static str] {
    resolve(name).map_or(&[], |t| t.sections)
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
/// sections (`ci` -> Infra's CI runners head) or its `MOVED` row names one (`today` -> Log's
/// Day), so an old link lands where its content went.
pub fn section(name: &str) -> Option<&'static str> {
    let n = name.trim().to_ascii_lowercase();
    let tab = resolve(&n)?;
    tab.sections
        .iter()
        .copied()
        .find(|s| *s == n && tab.id != n)
        .or_else(|| {
            MOVED
                .iter()
                .find(|m| m.0 == n && m.1.is_empty())
                .map(|m| m.3)
        })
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
/// puts every section in exactly one place. The layout tests hold every tab to it.
#[cfg(test)]
fn groups_check(tab: &Tab) -> Result<(), String> {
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
mod tests;
