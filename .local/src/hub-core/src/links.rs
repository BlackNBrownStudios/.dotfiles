//! The one link resolver (docs/dashboards.md rule 8): an entity is a kind plus an id, it has
//! exactly one page, and every place that names it links there through [`Link`]. agent-web draws
//! [`Link::href`] (a `#tab/...` hash, or a URL for a page outside the hub), the hub TUI opens
//! [`Link::tab_args`] (what `hub tab` takes). Nothing else builds a `#...` string for a record.
//!
//! A page that lives inside an inner tab (`#infra/machines/<host>`) is listed in [`PAGES`], which
//! app.js mirrors as `ENTITY_PAGES` (agent-web's `entity_pages_are_the_links` test), so its router
//! keeps the id after the inner tab instead of dropping it.

use serde::{Serialize, Serializer};

/// What a record is: each kind has one page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A tab's front (`#home`), for a fact whose home is a whole tab.
    Tab,
    Project,
    /// A session, by its tmux target or session id (`#sessions/sessions/<id>` takes either), on
    /// Sessions' Sessions inner tab, under a word so an id named like an inner tab still opens.
    Session,
    /// An agent-queue item, by its slug.
    Queue,
    /// A board row, task or epic, by its id (`ar-1494`): Projects' Board filtered to exactly that
    /// id. The default chip lists the row it names, an open epic too (`tasks::Row`'s `PIN`).
    Row,
    /// The rows under an epic, by the epic's id: Projects' Board filtered to its `of/<id>` tag.
    Children,
    /// An agentctl runner's page, on Sessions' Runners (`#sessions/runners/<name>`).
    Runner,
    /// A watch or a Prometheus red, by its alert id.
    Alert,
    Machine,
    Pool,
    /// A CI run's record.
    CiRun,
    /// A job that runs on its own, by its name.
    Job,
    /// A PR's CI runs, by `owner/repo#N`: Infra's runs table filtered to that PR.
    PrRuns,
    /// Every CI run tied to a release (its id is unused): Infra's runs table filtered to
    /// `release:*`. Releases' footer count links here, so the runs have one full home.
    ReleaseRuns,
    /// Infra's Jobs filtered by a query, as its search box takes it (`jobs::UNITY_FAILED`).
    JobsView,
    /// One project's queue: the Flow tab filtered to `project:<name>`.
    ProjectQueue,
    /// One session's row in Costs' Spend table, by its session id: the per-session cost has its
    /// one full home there, so a session's page links to it instead of drawing a column.
    SessionCost,
    /// A Schedules row, by its name: the Schedules tab filtered to exactly that name.
    Schedule,
    /// An app on the Releases tab, by its project name: its channels, releases, builds, changelog.
    App,
    /// One version of a project across its apps (`hub_core::version_page`), by `<project>/<version>`:
    /// its rows, their state and who works them, then each app's cut of it as a pipeline.
    Version,
    /// A skill, by its name: Stack's Skills filtered to exactly that name, whose row opens it.
    Skill,
    /// Home's Needs you filtered to one kind, by its state label (`Question`), as its tile does.
    Needs,
    /// One pending ask on Home, opened on its answer card (`#home/ask/<id>`, home.js `takeAskArg`).
    Ask,
    /// One sprint's page (`hub_core::sprint_page`), by `<profile>/<project>/<version>`: the
    /// project's Sprint inner tab opened on that window. Not in `PAGES`: its word sits after the
    /// project, not after the tab.
    Sprint,
    /// A report on the Reports tab, by its id (`<date>-<slug>`), or one day of them by its date:
    /// the tab opens with that report unfolded, or that day's reports.
    Report,
    /// An inner tab, by `<tab>/<inner>` (`infra/runs`): the section a fact's count links to.
    Section,
    /// A note on the Daily tab, by its path under the notes root (`profile/2026-11-29`).
    Note,
    /// Costs' Spend cut by one key, by that key (`project`): `#costs?by=project`.
    CostBy,
    /// Costs' Spend cut by skill and filtered to one skill, by its name.
    SkillCost,
    /// Stack's rules ledger filtered to the rules one source holds, by the source.
    SourceRules,
    /// One project's releases: the Releases tab filtered to `project:<name>`.
    ProjectReleases,
    /// One project's alerts: the Alerts tab filtered to `project:<name>`.
    ProjectAlerts,
}

/// An entity page that sits inside a tab's inner tab: its kind, the tab, the `#tab/<word>/<id>`
/// word that names it, and the inner tab it opens on.
pub struct Page {
    pub kind: Kind,
    pub tab: &'static str,
    pub word: &'static str,
    pub inner: &'static str,
}

pub const PAGES: &[Page] = &[
    Page {
        kind: Kind::Machine,
        tab: "infra",
        word: "machines",
        inner: "machines",
    },
    Page {
        kind: Kind::Pool,
        tab: "infra",
        word: "pools",
        inner: "machines",
    },
    Page {
        kind: Kind::CiRun,
        tab: "infra",
        word: "runs",
        inner: "runs",
    },
    Page {
        kind: Kind::Job,
        tab: "infra",
        word: "jobs",
        inner: "jobs",
    },
    Page {
        kind: Kind::App,
        tab: "releases",
        word: "apps",
        inner: "apps",
    },
    Page {
        kind: Kind::Version,
        tab: "releases",
        word: "versions",
        inner: "apps",
    },
    Page {
        kind: Kind::Runner,
        tab: "sessions",
        word: "runners",
        inner: "runners",
    },
    Page {
        kind: Kind::Session,
        tab: "sessions",
        word: "sessions",
        inner: "sessions",
    },
];

/// A page's old word, still read so a saved link or a `hub tab` habit lands on the page; nothing
/// draws it. A run page was `#infra/ci/<repo>/<id>` until Runs got its own inner tab (2026-11-12).
pub const RETIRED_PAGES: &[Page] = &[Page {
    kind: Kind::CiRun,
    tab: "infra",
    word: "ci",
    inner: "runs",
}];

/// A retired tab whose `#<tab>/<id>` was a record's page, and that record's kind, so a saved
/// link or a `hub tab '<tab> <id>'` habit still lands on the page. `#fleet/<runner>` was a
/// runner's page until Fleet became Sessions' Runners (2026-11-12). app.js `RETIRED_TAB_PAGES`
/// mirrors it (agent-web's `retired_tab_pages_are_the_links` test).
pub const RETIRED_TAB_PAGES: &[(&str, Kind)] = &[("fleet", Kind::Runner)];

/// The record `<tab> <id>` names on a retired tab (`RETIRED_TAB_PAGES`): `("fleet",
/// "inbox-triage")` is that runner's page. None for a live tab or a blank id; a section that
/// moved off the retired tab (`layout::moved`) is the caller's to try first.
pub fn retired_tab_page(tab: &str, id: &str) -> Option<Link> {
    let (tab, id) = (tab.trim(), id.trim());
    RETIRED_TAB_PAGES
        .iter()
        .find(|(t, _)| t.eq_ignore_ascii_case(tab))
        .filter(|_| !id.is_empty())
        .map(|(_, kind)| Link::to(*kind, id))
}

/// The page `hub tab '<tab> <word>/<id>'` names (`PAGES`, or a `RETIRED_PAGES` word), as
/// `Link::tab_args` writes it.
pub fn page_of<'a>(tab: &str, arg: &'a str) -> Option<(Kind, &'a str)> {
    let (word, id) = arg.trim().split_once('/')?;
    let p = PAGES
        .iter()
        .chain(RETIRED_PAGES)
        .find(|p| p.tab.eq_ignore_ascii_case(tab) && p.word.eq_ignore_ascii_case(word))?;
    Some((p.kind, id.trim())).filter(|(_, id)| !id.is_empty())
}

/// `kind`'s row, when its records have a page.
pub fn page(kind: Kind) -> Option<&'static Page> {
    PAGES.iter().find(|p| p.kind == kind)
}

/// Where a cell, a part or a row leads: a record's page in the hub, or a page outside it (a PR,
/// its checks), which is already a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    To(Kind, String),
    Url(String),
}

impl Link {
    pub fn to(kind: Kind, id: impl Into<String>) -> Link {
        Link::To(kind, id.into())
    }

    /// A tab's front page.
    pub fn tab(id: &str) -> Link {
        Link::to(Kind::Tab, id)
    }

    /// The web's address for it: agent-web's hash for a record, the URL itself for the rest.
    pub fn href(&self) -> String {
        let (kind, id) = match self {
            Link::Url(u) => return u.clone(),
            Link::To(k, id) => (*k, id.as_str()),
        };
        let seg = component(id);
        if let Some(p) = page(kind) {
            return format!("#{}/{}/{seg}", p.tab, p.word);
        }
        match kind {
            Kind::Tab => format!("#{seg}"),
            Kind::Project => format!("#projects/{seg}"),
            Kind::Queue => format!("#flow/{seg}"),
            // `id:ar-1` alone would match `ar-10`.
            Kind::Row => format!("#projects/all?q=id:={seg}"),
            // Every lane's rows: Board opens on `mine`, and an epic's rows are mostly the agents'.
            Kind::Children => format!("#projects/all?q=tag:=of/{seg}&s=all"),
            Kind::Alert => format!("#alerts/{seg}"),
            // ci.js's runs table keys its view with `b` (`bq`); `pr:=` is exact, so #1 is not #10.
            Kind::PrRuns => format!("#infra/runs?bq=pr:={seg}"),
            Kind::ReleaseRuns => format!("#infra/runs?bq=release:{}", crate::table::ANY),
            // The query is a table's, so `q=` carries it whole: its spaces and colons escaped.
            Kind::JobsView => format!("#infra/jobs?q={seg}"),
            Kind::ProjectQueue => format!("#flow?q=project:{seg}"),
            Kind::SessionCost => format!("#costs/spend?sid={seg}"),
            // A cron row's name (`repo / Tests (all)`) holds spaces: quoted, it stays one term.
            Kind::Schedule if id.chars().any(char::is_whitespace) => {
                format!("#schedules?q=name:={}", component(&format!("\"{id}\"")))
            }
            Kind::Schedule => format!("#schedules?q=name:={seg}"),
            Kind::Skill => format!("#stack/skills?q=skill:={seg}"),
            // home.js keys Needs you's view with `n`: `ns` is the state its tiles set.
            Kind::Needs => format!("#home?ns={seg}"),
            Kind::Ask => format!("#home/ask/{seg}"),
            Kind::Report => format!("#reports/{seg}"),
            Kind::Section => format!("#{}", path(id)),
            Kind::Note => format!("#daily/{}", path(id)),
            Kind::CostBy => format!("#costs?by={seg}"),
            Kind::SkillCost => format!("#costs?by=skill&q={seg}"),
            Kind::SourceRules => format!(
                "#stack/rules?rs=mechanisms&rq={}",
                component(&format!("source:={id}"))
            ),
            Kind::ProjectReleases => format!("#releases?q=project:{seg}"),
            Kind::ProjectAlerts => format!("#alerts?q=project:{seg}"),
            Kind::Sprint => {
                let (key, version) = id.rsplit_once('/').unwrap_or((id, ""));
                format!("#projects/{}/sprint/{}", component(key), component(version))
            }
            Kind::Machine
            | Kind::Pool
            | Kind::CiRun
            | Kind::Job
            | Kind::App
            | Kind::Version
            | Kind::Runner
            | Kind::Session => {
                unreachable!("in PAGES")
            }
        }
    }

    /// What `hub tab` takes for it (the tab, then the word that tab opens), or None for a page
    /// outside the hub. A page inside an inner tab is its `word/id`, as on the web.
    pub fn tab_args(&self) -> Option<(&'static str, String)> {
        let Link::To(kind, id) = self else {
            return None;
        };
        if let Some(p) = page(*kind) {
            return Some((p.tab, format!("{}/{id}", p.word)));
        }
        Some(match kind {
            // A retired tab name (`board`) opens the section it became, as `hub tab board` does.
            Kind::Tab => {
                let section = crate::layout::section(id).unwrap_or_default().to_string();
                return crate::layout::resolve(id).map(|t| (t.id, section));
            }
            Kind::Project => ("projects", id.clone()),
            Kind::Queue => ("flow", id.clone()),
            Kind::Row => ("projects", format!("all id:={id}")),
            Kind::Children => ("projects", format!("all tag:=of/{id}")),
            Kind::Alert => ("alerts", String::new()),
            Kind::PrRuns => ("infra", format!("runs pr:={id}")),
            Kind::ReleaseRuns => ("infra", format!("runs release:{}", crate::table::ANY)),
            Kind::JobsView => ("infra", format!("jobs {id}")),
            Kind::ProjectQueue => ("flow", format!("project:{id}")),
            Kind::SessionCost => ("costs", format!("spend sid={id}")),
            // The hub's Schedules tab takes no word (hub-tui main.rs), so it opens unfiltered.
            Kind::Schedule => ("schedules", String::new()),
            Kind::Skill => ("stack", format!("skills skill:={id}")),
            // The hub's Home takes no filter word, so it opens the whole list.
            Kind::Needs | Kind::Ask => ("home", String::new()),
            Kind::Report => ("reports", id.clone()),
            // The tab and its inner tab, as `hub tab '<tab> <inner>'` takes them.
            Kind::Section => {
                let (tab, inner) = id.split_once('/').unwrap_or((id, ""));
                return crate::layout::resolve(tab).map(|t| (t.id, inner.to_string()));
            }
            // The hub's Daily and Costs open on their front; a cut and a filter are the web's.
            Kind::Note => ("daily", String::new()),
            Kind::CostBy | Kind::SkillCost => ("costs", "spend".to_string()),
            Kind::SourceRules => ("stack", "rules".to_string()),
            // The project filter is the web's `q=project:<name>`; the hub opens the whole tab.
            Kind::ProjectReleases => ("releases", String::new()),
            Kind::ProjectAlerts => ("alerts", String::new()),
            // The project's key, then `sprint/<version>`, as the web's hash after the project.
            Kind::Sprint => {
                let (key, version) = id.rsplit_once('/').unwrap_or((id, ""));
                ("projects", format!("{key}/sprint/{version}"))
            }
            Kind::Machine
            | Kind::Pool
            | Kind::CiRun
            | Kind::Job
            | Kind::App
            | Kind::Version
            | Kind::Runner
            | Kind::Session => {
                unreachable!("in PAGES")
            }
        })
    }
}

/// It goes to the page as the href it draws, so a field that held a `#...` string keeps its shape.
impl Serialize for Link {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.href())
    }
}

/// `id` with each slash-separated segment as one URL component.
fn path(id: &str) -> String {
    id.split('/').map(component).collect::<Vec<_>>().join("/")
}

/// The kinds a page builds an address for with no server round trip (ui.js `hrefTo`), by the name
/// it uses: `(name, kind)`. [`web_templates`] writes each as the address with `{}` where the id
/// goes, or `{/}` for a kind whose id is a path, written segment by segment (`Section`, `Note`).
pub const WEB_KINDS: &[(&str, Kind)] = &[
    ("tab", Kind::Tab),
    ("section", Kind::Section),
    ("project", Kind::Project),
    ("queue", Kind::Queue),
    ("session", Kind::Session),
    ("runner", Kind::Runner),
    ("pool", Kind::Pool),
    ("app", Kind::App),
    ("note", Kind::Note),
    ("cost_by", Kind::CostBy),
    ("skill_cost", Kind::SkillCost),
    ("source_rules", Kind::SourceRules),
    ("project_releases", Kind::ProjectReleases),
    ("project_alerts", Kind::ProjectAlerts),
];

/// The id the templates are cut from: letters only, so `component` leaves it as it is.
#[cfg(any(test, feature = "fixtures"))]
const PROBE: &str = "ID";

/// `WEB_KINDS` as `(name, template)`: the kind's href for [`PROBE`] with `{}` in its place, or
/// `{/}` when a slash in the id stays a slash. ui.js's `LINK_KINDS` is this, so the page cannot
/// spell an address the resolver does not: agent-web's asset test writes it into ui.js.
#[cfg(any(test, feature = "fixtures"))]
pub fn web_templates() -> Vec<(&'static str, String)> {
    WEB_KINDS
        .iter()
        .map(|(name, kind)| {
            let nested = format!("{PROBE}/{PROBE}");
            let slot = if Link::to(*kind, nested.as_str()).href().contains(&nested) {
                "{/}"
            } else {
                "{}"
            };
            (*name, Link::to(*kind, PROBE).href().replace(PROBE, slot))
        })
        .collect()
}

/// `id` as one URL component, what the page's `encodeURIComponent` gives: a slash or a colon in
/// a session id (`lab/x:1`) stays inside its segment, and route() decodes it back.
fn component(id: &str) -> String {
    let mut out = String::with_capacity(id.len());
    for b in id.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_tab_args_writes_is_the_page_page_of_reads() {
        for p in PAGES {
            let (tab, arg) = Link::to(p.kind, "x1").tab_args().unwrap();
            assert_eq!(page_of(tab, &arg), Some((p.kind, "x1")), "{}", p.word);
        }
        assert_eq!(
            page_of("Infra", " CI/4412 "),
            Some((Kind::CiRun, "4412")),
            "a retired word"
        );
        assert_eq!(page_of("infra", "runs/4412"), Some((Kind::CiRun, "4412")));
        assert_eq!(page_of("infra", "ci/"), None, "no id, no page");
        assert_eq!(page_of("infra", "runs pr:=o/r#7"), None);
        assert_eq!(
            page_of("costs", "machines/w"),
            None,
            "a page is on its own tab"
        );
    }

    #[test]
    fn the_counts_kinds_have_one_address_on_each_surface() {
        let rows = [
            (
                Kind::ReleaseRuns,
                "",
                "#infra/runs?bq=release:*",
                "infra",
                "runs release:*",
            ),
            (
                Kind::JobsView,
                "source:unity result:fail",
                "#infra/jobs?q=source%3Aunity%20result%3Afail",
                "infra",
                "jobs source:unity result:fail",
            ),
            (
                Kind::SessionCost,
                "ab12cd",
                "#costs/spend?sid=ab12cd",
                "costs",
                "spend sid=ab12cd",
            ),
            (
                Kind::ProjectQueue,
                "dotfiles",
                "#flow?q=project:dotfiles",
                "flow",
                "project:dotfiles",
            ),
        ];
        for (kind, id, href, tab, args) in rows {
            let l = Link::to(kind, id);
            assert_eq!(l.href(), href);
            assert_eq!(l.tab_args(), Some((tab, args.to_string())));
        }
    }

    #[test]
    fn the_cut_and_section_kinds_have_one_address_on_each_surface() {
        let rows = [
            (Kind::Section, "infra/runs", "#infra/runs", "infra", "runs"),
            (Kind::Section, "board/all", "#board/all", "projects", "all"),
            (
                Kind::Note,
                "kb/2026-11-29",
                "#daily/kb/2026-11-29",
                "daily",
                "",
            ),
            (Kind::Note, "kb/a b", "#daily/kb/a%20b", "daily", ""),
            (
                Kind::CostBy,
                "project",
                "#costs?by=project",
                "costs",
                "spend",
            ),
            (
                Kind::SkillCost,
                "one-shot",
                "#costs?by=skill&q=one-shot",
                "costs",
                "spend",
            ),
            (
                Kind::SourceRules,
                "~/.claude/CLAUDE.md",
                "#stack/rules?rs=mechanisms&rq=source%3A%3D~%2F.claude%2FCLAUDE.md",
                "stack",
                "rules",
            ),
            (
                Kind::ProjectReleases,
                "dotfiles",
                "#releases?q=project:dotfiles",
                "releases",
                "",
            ),
            (
                Kind::ProjectAlerts,
                "dotfiles",
                "#alerts?q=project:dotfiles",
                "alerts",
                "",
            ),
        ];
        for (kind, id, href, tab, args) in rows {
            let l = Link::to(kind, id);
            assert_eq!(l.href(), href);
            assert_eq!(l.tab_args(), Some((tab, args.to_string())), "{href}");
        }
        assert_eq!(Link::to(Kind::Section, "nope/runs").tab_args(), None);
    }

    #[test]
    fn each_web_template_has_one_slot_for_the_id() {
        let t = web_templates();
        assert_eq!(t.len(), WEB_KINDS.len());
        for (name, tpl) in &t {
            assert_eq!(
                tpl.matches("{}").count() + tpl.matches("{/}").count(),
                1,
                "{name}: {tpl}"
            );
            assert!(tpl.starts_with('#'), "{name}: {tpl}");
        }
        let get = |n: &str| t.iter().find(|(k, _)| *k == n).unwrap().1.clone();
        assert_eq!(get("runner"), "#sessions/runners/{}");
        assert_eq!(get("section"), "#{/}");
        assert_eq!(get("note"), "#daily/{/}");
        assert_eq!(get("project"), "#projects/{}");
        assert_eq!(get("project_alerts"), "#alerts?q=project:{}");
    }

    #[test]
    fn each_kind_has_one_address_on_each_surface() {
        let both = |k, id: &str| {
            let l = Link::to(k, id);
            (l.href(), l.tab_args())
        };
        let a = |t: &'static str, w: &str| Some((t, w.to_string()));
        assert_eq!(
            both(Kind::Project, "agent-runtime"),
            (
                "#projects/agent-runtime".into(),
                a("projects", "agent-runtime")
            )
        );
        assert_eq!(
            both(Kind::Session, "lab/dotfiles-agent-11:1"),
            (
                "#sessions/sessions/lab%2Fdotfiles-agent-11%3A1".into(),
                a("sessions", "sessions/lab/dotfiles-agent-11:1")
            )
        );
        assert_eq!(
            both(Kind::Queue, "the-item"),
            ("#flow/the-item".into(), a("flow", "the-item"))
        );
        assert_eq!(
            both(Kind::Row, "ar-455"),
            (
                "#projects/all?q=id:=ar-455".into(),
                a("projects", "all id:=ar-455")
            )
        );
        assert_eq!(
            both(Kind::Children, "ar-1282"),
            (
                "#projects/all?q=tag:=of/ar-1282&s=all".into(),
                a("projects", "all tag:=of/ar-1282")
            )
        );
        assert_eq!(
            both(Kind::Runner, "inbox-triage"),
            (
                "#sessions/runners/inbox-triage".into(),
                a("sessions", "runners/inbox-triage")
            )
        );
        assert_eq!(both(Kind::Tab, "home"), ("#home".into(), a("home", "")));
        // A retired name opens the section it became on both surfaces: Home's Board card.
        assert_eq!(
            both(Kind::Tab, "board"),
            ("#board".into(), a("projects", "board"))
        );
        assert_eq!(
            both(Kind::Alert, "w-1"),
            ("#alerts/w-1".into(), a("alerts", ""))
        );
        assert_eq!(
            both(Kind::Machine, "razer-laptop"),
            (
                "#infra/machines/razer-laptop".into(),
                a("infra", "machines/razer-laptop")
            )
        );
        assert_eq!(
            both(Kind::Pool, "unity"),
            ("#infra/pools/unity".into(), a("infra", "pools/unity"))
        );
        assert_eq!(
            both(Kind::CiRun, "4412"),
            ("#infra/runs/4412".into(), a("infra", "runs/4412"))
        );
        assert_eq!(
            both(Kind::Job, "agentctl-dream"),
            (
                "#infra/jobs/agentctl-dream".into(),
                a("infra", "jobs/agentctl-dream")
            )
        );
        assert_eq!(
            both(Kind::PrRuns, "Kblack0610-lab/.dotfiles#1924"),
            (
                "#infra/runs?bq=pr:=Kblack0610-lab%2F.dotfiles%231924".into(),
                a("infra", "runs pr:=Kblack0610-lab/.dotfiles#1924")
            )
        );
        assert_eq!(
            Link::to(Kind::Schedule, "yard / Tests (all)").href(),
            "#schedules?q=name:=%22yard%20%2F%20Tests%20(all)%22"
        );
        assert_eq!(
            both(Kind::Skill, "one-shot"),
            (
                "#stack/skills?q=skill:=one-shot".into(),
                a("stack", "skills skill:=one-shot")
            )
        );
        assert_eq!(
            both(Kind::Needs, "Plan to approve"),
            ("#home?ns=Plan%20to%20approve".into(), a("home", ""))
        );
        assert_eq!(
            both(Kind::Ask, "KKuNfh"),
            ("#home/ask/KKuNfh".into(), a("home", ""))
        );
        assert_eq!(
            both(Kind::Report, "2026-11-24-ups-switch"),
            (
                "#reports/2026-11-24-ups-switch".into(),
                a("reports", "2026-11-24-ups-switch")
            )
        );
        assert_eq!(
            both(Kind::Sprint, "bnb/unity/v0.5.5"),
            (
                "#projects/bnb%2Funity/sprint/v0.5.5".into(),
                a("projects", "bnb/unity/sprint/v0.5.5")
            )
        );
        assert_eq!(
            both(Kind::Schedule, "playground-night"),
            (
                "#schedules?q=name:=playground-night".into(),
                a("schedules", "")
            )
        );
    }

    #[test]
    fn a_url_is_drawn_as_it_is_and_the_tui_cannot_open_it_as_a_tab() {
        let u = Link::Url("https://github.com/o/r/pull/1".into());
        assert_eq!(u.href(), "https://github.com/o/r/pull/1");
        assert_eq!(u.tab_args(), None);
        assert_eq!(
            serde_json::to_value(&u).unwrap(),
            serde_json::json!("https://github.com/o/r/pull/1")
        );
    }

    #[test]
    fn an_id_cannot_leave_its_segment_or_start_a_new_query_key() {
        assert_eq!(
            Link::to(Kind::Project, "bnb/demo").href(),
            "#projects/bnb%2Fdemo"
        );
        assert_eq!(
            Link::to(Kind::Row, "a&q=x #y").href(),
            "#projects/all?q=id:=a%26q%3Dx%20%23y"
        );
        assert_eq!(Link::tab("nope").tab_args(), None, "no such tab");
    }

    #[test]
    fn every_page_is_on_a_tab_and_inner_tab_of_the_layout() {
        for p in PAGES.iter().chain(RETIRED_PAGES) {
            let tab = crate::layout::resolve(p.tab).unwrap_or_else(|| panic!("{}", p.tab));
            assert_eq!(tab.id, p.tab, "{} is a tab id, not a retired name", p.tab);
            assert!(
                tab.inner.iter().any(|i| i.id == p.inner),
                "{}/{} names inner tab {} the layout lacks",
                p.tab,
                p.word,
                p.inner
            );
        }
        for k in [
            Kind::Project,
            Kind::Session,
            Kind::Queue,
            Kind::Row,
            Kind::Children,
            Kind::Schedule,
        ] {
            let (tab, _) = Link::to(k, "x").tab_args().unwrap();
            assert!(crate::layout::resolve(tab).is_some(), "{k:?}: {tab}");
        }
    }

    #[test]
    fn a_retired_tabs_record_link_lands_on_the_page() {
        for (tab, _) in RETIRED_TAB_PAGES {
            let t = crate::layout::resolve(tab).unwrap();
            assert_ne!(t.id, *tab, "{tab} is a retired name, not a live tab");
        }
        let l = retired_tab_page("Fleet", " inbox-triage ").unwrap();
        assert_eq!(l.href(), "#sessions/runners/inbox-triage");
        assert_eq!(
            page_of("sessions", "runners/inbox-triage"),
            Some((Kind::Runner, "inbox-triage"))
        );
        assert_eq!(retired_tab_page("fleet", " "), None);
        assert_eq!(retired_tab_page("sessions", "x"), None, "a live tab");
    }
}
