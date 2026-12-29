//! The page, its static assets, and the headers every response carries.
//!
//! Everything is embedded at build time. The page links each asset as `/static/<name>?v=<version>`,
//! where the version is a hash of every asset, so a browser keeps them for a year
//! (`immutable`) and a new build is a new URL: one changed file never serves stale beside fresh.
//! The page itself is `no-cache`, so it always names the current version.

use std::sync::OnceLock;

use axum::body::Bytes;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

const INDEX: &str = include_str!("index.html");
pub const LOGIN: &str = include_str!("login.html");
/// The card the sign-in and widget setup pages share, at `{{card_css}}` in each, on top of the
/// kit's tokens.css that each links at `{{v}}` (`card_page`).
const CARD_CSS: &str = include_str!("card.css");
/// Where the page and every CSS file name the asset version: web-kit's tokens.css versions the
/// fonts with it (`css_names_the_fonts_at_the_current_version`).
const VERSION_MARK: &str = "{{v}}";
/// Where the page takes its tab list.
const NAV_MARK: &str = "{{nav}}";
const BRAND_MARK: &str = "{{brand}}";
const META_MARK: &str = "{{site_meta}}";
/// Where the page takes its browser title: the site's name, which app.js `setTab` puts after the
/// open tab's.
const TITLE_MARK: &str = "{{title}}";
/// The page's name with no site list: its brand and its browser title.
const BARE_SITE: &str = "Agents";

const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const WOFF2: &str = "font/woff2";

/// `(name, content type, body)`. tokens.css, shell.css, ui.css, components.css, kb-shell.js, kb-ui.js and the fonts are web-kit's
/// (`../../web-kit`, shared with every kblab site), served flat beside agent-web's own.
/// ui.js is the shared helpers, query.js the one read layer, md.js the markdown renderer,
/// app.js the open session and the event stream, sessions.js the Sessions table, waiting.js the answer cards, cards.js the status card the
/// Overview draws, home.js the Home tab; each other script is one board tab.
const FILES: &[(&str, &str, &[u8])] = &[
    (
        "tokens.css",
        CSS,
        include_bytes!("../../web-kit/tokens.css"),
    ),
    ("shell.css", CSS, include_bytes!("../../web-kit/shell.css")),
    ("ui.css", CSS, include_bytes!("../../web-kit/ui.css")),
    (
        "components.css",
        CSS,
        include_bytes!("../../web-kit/components.css"),
    ),
    ("kb-ui.js", JS, include_bytes!("../../web-kit/kb-ui.js")),
    (
        "kb-shell.js",
        JS,
        include_bytes!("../../web-kit/kb-shell.js"),
    ),
    ("app.css", CSS, include_bytes!("../static/app.css")),
    ("ui.js", JS, include_bytes!("../static/ui.js")),
    ("query.js", JS, include_bytes!("../static/query.js")),
    ("actbar.js", JS, include_bytes!("../static/actbar.js")),
    ("md.js", JS, include_bytes!("../static/md.js")),
    ("charts.js", JS, include_bytes!("../static/charts.js")),
    ("convo.js", JS, include_bytes!("../static/convo.js")),
    ("app.js", JS, include_bytes!("../static/app.js")),
    ("waiting.js", JS, include_bytes!("../static/waiting.js")),
    ("cards.js", JS, include_bytes!("../static/cards.js")),
    ("home.js", JS, include_bytes!("../static/home.js")),
    ("overview.js", JS, include_bytes!("../static/overview.js")),
    ("outbox.js", JS, include_bytes!("../static/outbox.js")),
    ("triage.js", JS, include_bytes!("../static/triage.js")),
    ("watch.js", JS, include_bytes!("../static/watch.js")),
    ("changelog.js", JS, include_bytes!("../static/changelog.js")),
    ("log.js", JS, include_bytes!("../static/log.js")),
    ("infra.js", JS, include_bytes!("../static/infra.js")),
    ("table.js", JS, include_bytes!("../static/table.js")),
    ("flow.js", JS, include_bytes!("../static/flow.js")),
    ("jobs.js", JS, include_bytes!("../static/jobs.js")),
    ("ci.js", JS, include_bytes!("../static/ci.js")),
    ("schedules.js", JS, include_bytes!("../static/schedules.js")),
    (
        "settings-live.js",
        JS,
        include_bytes!("../static/settings-live.js"),
    ),
    ("setrow.js", JS, include_bytes!("../static/setrow.js")),
    ("settings.js", JS, include_bytes!("../static/settings.js")),
    (
        "flow-intake.js",
        JS,
        include_bytes!("../static/flow-intake.js"),
    ),
    (
        "flow-dispatch.js",
        JS,
        include_bytes!("../static/flow-dispatch.js"),
    ),
    ("alerts.js", JS, include_bytes!("../static/alerts.js")),
    ("releases.js", JS, include_bytes!("../static/releases.js")),
    ("page.js", JS, include_bytes!("../static/page.js")),
    ("costs.js", JS, include_bytes!("../static/costs.js")),
    ("lanes.js", JS, include_bytes!("../static/lanes.js")),
    ("sessions.js", JS, include_bytes!("../static/sessions.js")),
    ("queue.js", JS, include_bytes!("../static/queue.js")),
    ("board.js", JS, include_bytes!("../static/board.js")),
    ("tasks.js", JS, include_bytes!("../static/tasks.js")),
    ("ladder.js", JS, include_bytes!("../static/ladder.js")),
    (
        "departments.js",
        JS,
        include_bytes!("../static/departments.js"),
    ),
    ("projects.js", JS, include_bytes!("../static/projects.js")),
    ("sprints.js", JS, include_bytes!("../static/sprints.js")),
    ("shepherd.js", JS, include_bytes!("../static/shepherd.js")),
    ("work.js", JS, include_bytes!("../static/work.js")),
    ("intake.js", JS, include_bytes!("../static/intake.js")),
    ("actions.js", JS, include_bytes!("../static/actions.js")),
    ("fleet.js", JS, include_bytes!("../static/fleet.js")),
    ("reports.js", JS, include_bytes!("../static/reports.js")),
    ("focus.js", JS, include_bytes!("../static/focus.js")),
    (
        "inter.woff2",
        WOFF2,
        include_bytes!("../../web-kit/inter.woff2"),
    ),
    (
        "jetbrains-mono.woff2",
        WOFF2,
        include_bytes!("../../web-kit/jetbrains-mono.woff2"),
    ),
];

/// A year: the longest lifetime caches honour. The URL changes whenever the bytes do.
const IMMUTABLE: &str = "private, max-age=31536000, immutable";
/// Store it, but ask the server before every use.
const REVALIDATE: &str = "no-cache";
/// Inline `style="..."` attributes carry per-element colours (`--c`), so styles allow inline;
/// scripts do not, and nothing loads from anywhere but this origin.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; \
    form-action 'self'; frame-ancestors 'none'";

struct Built {
    version: String,
    index: String,
    files: Vec<(&'static str, &'static str, Bytes)>,
}

fn built() -> &'static Built {
    static BUILT: OnceLock<Built> = OnceLock::new();
    BUILT.get_or_init(|| {
        let brand = format!("<h1 class=\"kb-brand\">{BARE_SITE}</h1>");
        let page = page(&nav_html(None), &brand, "", BARE_SITE);
        let mut h = fnv(FNV_OFFSET, page.as_bytes());
        for (name, _, body) in FILES {
            h = fnv(fnv(h, name.as_bytes()), body);
        }
        let version = format!("{:012x}", h & 0xffff_ffff_ffff);
        let files = FILES
            .iter()
            .map(|&(name, ctype, body)| {
                let body = if ctype == CSS {
                    let css = String::from_utf8_lossy(body).replace(VERSION_MARK, &version);
                    Bytes::from(css)
                } else {
                    Bytes::from_static(body)
                };
                (name, ctype, body)
            })
            .collect();
        Built {
            index: page.replace(VERSION_MARK, &version),
            version,
            files,
        }
    })
}

/// The app page with its four site-dependent parts filled in; `title` is HTML text.
fn page(nav: &str, brand: &str, meta: &str, title: &str) -> String {
    INDEX
        .replace(META_MARK, meta)
        .replace(BRAND_MARK, brand)
        .replace(NAV_MARK, nav)
        .replace(TITLE_MARK, title)
}

/// The sidebar's tabs, from `hub_core::layout`; four carry a count that their own script fills in.
/// With `only` a site id (a host of the site list), the switcher above names the site, so its tabs
/// sit under their category headings (`Tab.group`), and the
/// tabs of the other sites stay in the page (app.js wires every tab) but hidden, with no heading.
/// A tab whose id is the site's (kblab, the Overview) is hidden too, to avoid repeating the site
/// name. The switcher opens the site's first tab.
/// With no site (a bare router, no switcher) every tab shows under its site's heading.
fn nav_html(only: Option<&str>) -> String {
    let mut html = String::new();
    let (mut site, mut group) = ("", "");
    for t in &hub_core::layout::TABS {
        // Keep the site name from appearing twice in its navigation.
        let shown = only.is_none_or(|o| o == t.site && t.id != t.site);
        let head = match only {
            None if t.site != site => site_heading(t.site),
            Some(_) if shown && (t.site != site || t.group != group) => {
                Some(t.group).filter(|g| !g.is_empty())
            }
            _ => None,
        };
        (site, group) = (t.site, t.group);
        if let Some(h) = head {
            html += &format!("<div class=\"kb-group\">{h}</div>\n");
        }
        let hidden = if shown { "" } else { " hidden" };
        let badge = match t.id {
            "home" => "<span id=\"ask-badge\"></span>",
            "reports" => "<span id=\"reports-badge\"></span>",
            "flow" => "<span id=\"queue-badge\"></span>",
            "sessions" => "<span id=\"wait-badge\"></span>",
            _ => "",
        };
        html += &format!(
            "<button id=\"tab-{}\"{hidden}>{}{badge}</button>\n",
            t.id, t.title
        );
    }
    html
}

/// The heading over a site's run of tabs, none for a site of one tab.
fn site_heading(id: &str) -> Option<&'static str> {
    (hub_core::layout::site_tabs(id).count() > 1)
        .then(|| hub_core::layout::site(id).map(|s| s.title))
        .flatten()
}

/// FNV-1a, 64-bit: stable across builds and Rust versions, unlike `DefaultHasher`, so the
/// same bytes always give the same URL and a rebuild alone never empties browser caches.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

fn fnv(h: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(h, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// A sign-in or widget setup page template with its card look filled in: card.css, and the
/// current asset version in its tokens.css link. Run on the template, before any other fill.
pub fn card_page(template: &str) -> String {
    template
        .replacen("{{card_css}}", CARD_CSS, 1)
        .replace(VERSION_MARK, &built().version)
}

/// The app page, with the current asset version in its links.
pub fn index() -> &'static str {
    &built().index
}

/// The app page for the site `id` of `list`: its name as the title, the site switcher (every
/// site, the open one marked) as the nav's first group, then only that site's tabs, the brand back
/// to the front site, and the `kb-site` meta app.js reads to send a tab to its own host. `stale` is
/// why the last read of the list failed, shown under the switcher: a list that is the last good
/// copy never passes for a fresh one.
pub fn index_for(list: &crate::sites::SiteList, id: &str, stale: Option<&str>) -> String {
    let Some(site) = list.site(id) else {
        return index().to_string();
    };
    let front = list.front();
    let brand = if front.id == id {
        format!(
            "<a class=\"kb-brand\" href=\"/\">{}</a>",
            esc(hub_core::layout::BRAND)
        )
    } else {
        format!(
            "<a class=\"kb-brand\" href=\"{}\">{}</a>",
            esc(&list.origin(front)),
            esc(hub_core::layout::BRAND)
        )
    };
    let origins: serde_json::Map<String, serde_json::Value> = list
        .origins()
        .into_iter()
        .map(|(k, v)| (k, serde_json::Value::String(v)))
        .collect();
    let meta = serde_json::json!({ "site": site.id, "origins": origins, "stale": stale.is_some() });
    let meta = format!(
        "<meta name=\"kb-site\" content=\"{}\">\n",
        esc(&meta.to_string())
    );
    let nav = switcher_html(list, id, stale.is_some()) + &nav_html(Some(id));
    page(&nav, &brand, &meta, &site_name(Some(site))).replace(VERSION_MARK, &built().version)
}

/// The name a page on `site` goes by, as HTML text: `Site::name` (the brand on the front, the
/// `layout::SITES` title elsewhere), or the bare page's name with no site. The sign-in page uses it, so each host names itself before sign-in as its
/// app page does after.
pub fn site_name(site: Option<&crate::sites::Site>) -> String {
    site.map_or_else(|| BARE_SITE.to_string(), |s| esc(s.name()))
}

/// The nav's first group: a `.kb-site` link to each site of `list`, the one `id` names marked
/// `aria-current` (web-kit README, Site switcher). Its name is the `layout::SITES` title, so the
/// front reads Overview, not the brand.
fn switcher_html(list: &crate::sites::SiteList, id: &str, stale: bool) -> String {
    let mut html = String::from("<div class=\"kb-group\">Sites</div>\n");
    for s in list.sites() {
        let title = s.title();
        let cur = if s.id == id {
            " aria-current=\"true\""
        } else {
            ""
        };
        html += &format!(
            "<a class=\"kb-site\" href=\"{}\"{cur}>{}</a>\n",
            esc(&list.origin(s)),
            esc(title)
        );
    }
    if stale {
        html += "<div class=\"cline warn\">Site list not read: showing the last copy</div>\n";
    }
    html
}

/// `s` as HTML text or a double-quoted attribute.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        // A `{{` in a title is text, never a placeholder a later replace in `page` fills.
        .replace('{', "&#123;")
}

/// One asset. Only a request naming the current version may be cached for good; any other
/// (an old page, a hand-typed URL) is revalidated, so it never pins a stale copy.
pub fn file(name: &str, v: Option<&str>) -> Response {
    let b = built();
    let Some((_, ctype, body)) = b.files.iter().find(|(n, _, _)| *n == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cache = if v == Some(b.version.as_str()) {
        IMMUTABLE
    } else {
        REVALIDATE
    };
    (
        [
            (header::CONTENT_TYPE, *ctype),
            (header::CACHE_CONTROL, cache),
        ],
        body.clone(),
    )
        .into_response()
}

/// Headers for every response: no MIME sniffing, no full URL leaked to another origin, and on
/// a page the CSP, plus `no-cache` so it always names the current assets.
pub async fn headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    let html = h
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    if html {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        );
        h.entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static(REVALIDATE));
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phone render harness (tests/agent-web/phone/render.mjs) serves exactly these pages and CSP.
    #[test]
    #[ignore = "writes files; run by the phone render harness"]
    fn dump_index_for_phone_harness() {
        let out =
            std::env::var("AGENT_WEB_INDEX_OUT").expect("AGENT_WEB_INDEX_OUT is the output path");
        std::fs::write(&out, index()).unwrap();
        // One host's page: the ops site of the test list, for the one-menu check.
        let list = crate::sites::SiteList::parse(crate::sites::TEST_LIST, "https").unwrap();
        std::fs::write(format!("{out}.site"), index_for(&list, "ops", None)).unwrap();
        std::fs::write(format!("{out}.csp"), CSP).unwrap();
        let roles = serde_json::to_string(&hub_core::table::phone_tables()).unwrap();
        std::fs::write(format!("{out}.roles"), roles).unwrap();
    }

    const APP_JS: &str = include_str!("../static/app.js");
    const FLEET_JS: &str = include_str!("../static/fleet.js");

    /// The quoted names in the `[...]` or `{...}` after `const <name> = ` in `js`.
    fn js_list(js: &str, name: &str) -> Vec<String> {
        let at = js
            .find(&format!("const {name} = "))
            .unwrap_or_else(|| panic!("no {name}"));
        let rest = &js[at..];
        let body = &rest[..rest.find(';').unwrap()];
        body.split('"')
            .skip(1)
            .step_by(2)
            .map(String::from)
            .collect()
    }

    /// The keys of a `const <name> = { key: [...], ... };` column map.
    fn col_keys<'a>(js: &'a str, name: &str) -> Vec<&'a str> {
        let at = js.find(name).expect("no column map");
        let body = &js[at..at + js[at..].find('}').unwrap()];
        body.split(['{', ','])
            .filter_map(|p| p.split_once(':').map(|(k, _)| k.trim()))
            .filter(|k| !k.contains('"') && !k.is_empty())
            .collect()
    }

    #[test]
    fn the_web_tables_headers_are_hub_cores_columns() {
        // Rule 8: the web draws the columns hub_core::table sorts and filters, every one of them.
        use hub_core::table::Row;
        let jobs = include_str!("../static/jobs.js");
        assert_eq!(
            col_keys(jobs, "const JOB_COLS = {"),
            hub_core::jobs::Job::COLUMNS
        );
        let actions = include_str!("../static/actions.js");
        assert_eq!(
            col_keys(actions, "const ACTION_COLS = {"),
            hub_core::actions::Action::COLUMNS
        );
        // Work draws the done rows of /api/tasks/work: each key is a `tasks::Row` column, in its order.
        let work = col_keys(include_str!("../static/work.js"), "const WORK_COLS = {");
        let at: Vec<usize> = (work.iter())
            .map(|k| {
                hub_core::tasks::Row::COLUMNS
                    .iter()
                    .position(|c| c == k)
                    .unwrap()
            })
            .collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "{work:?}");
        assert_eq!(
            col_keys(include_str!("../static/intake.js"), "const INTAKE_COLS = {"),
            hub_core::intake_trace::Line::COLUMNS
        );
        assert_eq!(
            col_keys(include_str!("../static/infra.js"), "const POOL_COLS = {"),
            hub_core::machines::Pool::COLUMNS
        );
    }

    #[test]
    fn the_schedules_headers_are_hub_cores_columns() {
        // Rule 8, less `result` and `repo`: the state and the name say them, and they still sort
        // and filter.
        use hub_core::table::Row;
        let js = include_str!("../static/schedules.js");
        let at = js.find("const SCHED_COLS = {").expect("no SCHED_COLS");
        let body = &js[at..at + js[at..].find('}').unwrap()];
        let keys: Vec<&str> = body
            .split(['{', ','])
            .filter_map(|p| p.split_once(':').map(|(k, _)| k.trim()))
            .filter(|k| !k.contains('"') && !k.is_empty())
            .collect();
        let all = hub_core::schedules::Schedule::COLUMNS;
        assert_eq!(keys, all[..all.len() - 2]);
        assert_eq!(all[all.len() - 2..], ["result", "repo"]);
    }

    #[test]
    fn the_release_lists_prefixes_are_the_servers() {
        // The page sends each list's view keys under its REL_TABLES prefix; the server reads them
        // under releases::TABLES', so the two are one map.
        let js = include_str!("../static/releases.js");
        let at = js.find("const REL_TABLES = {").expect("no REL_TABLES");
        let body = &js[at + "const REL_TABLES = {".len()..at + js[at..].find('}').unwrap()];
        let pairs: Vec<(&str, &str)> = body
            .split(',')
            .filter_map(|p| p.split_once(':'))
            .map(|(k, v)| (k.trim(), v.trim().trim_matches('"')))
            .collect();
        assert_eq!(pairs, crate::releases::TABLES);
    }

    #[test]
    fn the_release_lists_headers_are_hub_cores_columns() {
        // relBody writes a list's cells in its map's order, so each map is COLUMNS, in order.
        use hub_core::table::Row;
        let js = include_str!("../static/releases.js");
        assert_eq!(
            col_keys(js, "const REL_CH_COLS = {"),
            hub_core::releases::Release::COLUMNS
        );
        assert_eq!(
            col_keys(js, "const REL_HIST_COLS = {"),
            hub_core::release_graph::Shipment::COLUMNS
        );
        assert_eq!(
            col_keys(js, "const REL_BUILD_COLS = {"),
            hub_core::releases::AppBuild::COLUMNS
        );
        assert_eq!(
            col_keys(js, "const REL_FLAG_COLS = {"),
            hub_core::release_lists::Flag::COLUMNS
        );
        assert_eq!(
            col_keys(js, "const REL_CUT_COLS = {"),
            hub_core::release_page::Cut::COLUMNS
        );
        assert_eq!(
            col_keys(js, "const REL_ROW_COLS = {"),
            hub_core::version_page::Row::COLUMNS
        );
        assert_eq!(
            col_keys(js, "const REL_APP_COLS = {"),
            hub_core::version_page::AppRelease::COLUMNS
        );
        assert_eq!(
            col_keys(js, "const REL_INC_COLS = {"),
            hub_core::app_status::Incident::COLUMNS
        );
    }

    #[test]
    fn the_backlog_headers_are_task_list_columns() {
        // The backlog panel draws the task rows of /api/tasks/backlog in the server's column order,
        // so each key its map names is a `tasks::Row` column.
        use hub_core::table::Row;
        for key in col_keys(include_str!("../static/queue.js"), "const CAND_COLS = {") {
            assert!(hub_core::tasks::Row::COLUMNS.contains(&key), "{key}");
        }
    }

    #[test]
    fn the_releases_headers_are_hub_cores_columns() {
        // Rule 8, less `channel` and `id`: they only filter, an opened app lists its channels.
        use hub_core::table::Row;
        let js = include_str!("../static/releases.js");
        let at = js.find("const REL_COLS = {").expect("no REL_COLS");
        let body = &js[at..at + js[at..].find('}').unwrap()];
        let keys: Vec<&str> = body
            .split(['{', ','])
            .filter_map(|p| p.split_once(':').map(|(k, _)| k.trim()))
            .filter(|k| !k.contains('"') && !k.is_empty())
            .collect();
        let all = hub_core::releases::App::COLUMNS;
        assert_eq!(keys, all[..all.len() - 2]);
        assert_eq!(all[all.len() - 2..], ["channel", "id"]);
    }

    #[test]
    fn the_builds_headers_are_hub_cores_columns() {
        // Rule 8: the CI run tables draw the first columns hub_core::builds sorts and filters;
        // `forge` and `event` are dropdowns, `title` the open row's heading, and `id`, `pr` and
        // `cost` only a query's (a run's record `id:=`, a PR's runs `pr:=`).
        use hub_core::table::Row;
        let js = include_str!("../static/ci.js");
        let at = js.find("const BLD_COLS = {").expect("no BLD_COLS");
        let body = &js[at..at + js[at..].find('}').unwrap()];
        let keys: Vec<&str> = body
            .split(['{', ','])
            .filter_map(|p| p.split_once(':').map(|(k, _)| k.trim()))
            .filter(|k| !k.contains('"') && !k.is_empty())
            .collect();
        let all = hub_core::builds::Run::COLUMNS;
        assert_eq!(keys, all[..all.len() - 6]);
        assert_eq!(
            all[all.len() - 6..],
            ["forge", "event", "title", "id", "pr", "cost"]
        );
    }

    #[test]
    fn the_fleet_headers_are_hub_cores_columns() {
        // Rule 8: the Runners table draws the columns hub_core::fleet::who sorts and filters.
        use hub_core::table::Row;
        let at = FLEET_JS
            .find("const FLEET_COLS = {")
            .expect("no FLEET_COLS");
        let body = &FLEET_JS[at..at + FLEET_JS[at..].find('}').unwrap()];
        let keys: Vec<&str> = body
            .split(['{', ','])
            .filter_map(|p| p.split_once(':').map(|(k, _)| k.trim()))
            .filter(|k| !k.contains('"') && !k.is_empty())
            .collect();
        assert_eq!(keys, hub_core::fleet::who::Who::COLUMNS);
    }

    #[test]
    fn the_runner_page_headers_are_hub_cores_columns() {
        // Rule 8: each list on a runner's page draws the columns hub_core sorts and filters, in
        // its order; the runs leave out what every row of one runner shares (its name, source, host).
        use hub_core::fleet::{Call, Cell, Outcome, Score};
        use hub_core::table::Row;
        let keys = |name: &str| col_keys(FLEET_JS, &format!("const {name} = {{"));
        assert_eq!(keys("ACT_COLS"), Outcome::COLUMNS);
        assert_eq!(keys("CALL_COLS"), Call::COLUMNS);
        assert_eq!(keys("EVAL_COLS"), Score::COLUMNS);
        assert_eq!(keys("CELL_COLS"), Cell::COLUMNS);
        let runs = keys("RUNS_COLS");
        let job: Vec<&str> = hub_core::jobs::Job::COLUMNS
            .iter()
            .copied()
            .filter(|c| runs.contains(c))
            .collect();
        assert_eq!(
            runs, job,
            "every run column is the Job table's, in its order"
        );
    }

    #[test]
    fn the_project_headers_are_hub_cores_columns() {
        // Rule 8, as above; `"7d"` is a quoted key, so quotes come off each key here.
        use hub_core::table::Row;
        let js = include_str!("../static/projects.js");
        let at = js.find("const P_COLS = {").expect("no P_COLS");
        let body = &js[at..at + js[at..].find('}').unwrap()];
        let keys: Vec<&str> = body
            .split(['{', ','])
            .filter_map(|p| p.split_once(':').map(|(k, _)| k.trim().trim_matches('"')))
            .filter(|k| !k.is_empty())
            .collect();
        assert_eq!(keys, hub_core::projects::Card::COLUMNS);
    }

    #[test]
    fn the_project_lists_are_hub_cores_view_prefixes() {
        // The page's lists read /api/projects/<name>/lists/<kind> under the prefix hub_core gives the kind.
        let js = include_str!("../static/projects.js");
        let at = js.find("const P_LIST_PRE = {").expect("no P_LIST_PRE");
        let body = &js[at + "const P_LIST_PRE = {".len()..at + js[at..].find("};").unwrap()];
        let got: Vec<(&str, &str)> = body
            .split(',')
            .filter_map(|p| p.split_once(':'))
            .map(|(k, v)| (k.trim().trim_matches('"'), v.trim().trim_matches('"')))
            .collect();
        assert_eq!(got, hub_core::project_lists::LISTS);
    }

    #[test]
    fn the_session_headers_are_hub_cores_columns() {
        // Rule 8, as above; `item`, `source` and `session` are search keys with no column here.
        use hub_core::table::Row;
        let js = include_str!("../static/sessions.js");
        let at = js.find("const SESSION_COLS = {").expect("no SESSION_COLS");
        let body = &js[at..at + js[at..].find('}').unwrap()];
        let keys: Vec<&str> = body
            .split(['{', ','])
            .filter_map(|p| p.split_once(':').map(|(k, _)| k.trim()))
            .filter(|k| !k.contains('"') && !k.is_empty())
            .collect();
        let columns: Vec<&str> = hub_core::session_table::SessionRow::COLUMNS
            .iter()
            .copied()
            .filter(|c| !["item", "source", "session"].contains(c))
            .collect();
        assert_eq!(keys, columns);
    }

    #[test]
    fn the_lane_headers_are_hub_cores_columns() {
        // Rule 8, as above: Sessions > Lanes heads every column the server words a cell for.
        use hub_core::table::Row;
        assert_eq!(
            col_keys(include_str!("../static/lanes.js"), "const LANE_COLS = {"),
            hub_core::agent_lanes::Lane::COLUMNS
        );
    }

    #[test]
    fn the_queue_tab_draws_the_line_and_a_click_picks_a_step() {
        let flow = include_str!("../static/flow.js");
        let queue = include_str!("../static/queue.js");
        assert!(flow.contains("function railHtml(") && flow.contains("data-rail="));
        assert!(queue.contains("railHtml(r, qPicked())") && queue.contains("[data-rail]"));
        assert!(
            queue.contains("railPanel(e, isLink, acts)"),
            "the picked entry's panel is under the rail on Work"
        );
        assert!(
            queue.contains("railFigures(e, p[1], qst.open, railSnap(r))"),
            "the picked entry's figures are under the rail on Stats"
        );
        assert!(
            !queue.contains("qfl.data.flow"),
            "/api/flow carries the line now"
        );
    }

    #[test]
    fn the_flow_switch_holds_for_a_span_the_hold_action_takes() {
        let flow = include_str!("../static/flow.js");
        let hours = flow
            .split("const RAIL_HOLD = { hours: ")
            .nth(1)
            .and_then(|t| t.split(',').next())
            .and_then(|n| n.trim().parse::<u32>().ok())
            .expect("RAIL_HOLD.hours in flow.js");
        assert!(
            hub_core::settings_live::HOLD_HOURS.contains(&hours),
            "flow.js RAIL_HOLD.hours {hours} is not in HOLD_HOURS, so every Flow hold is refused"
        );
    }

    #[test]
    fn the_flow_tab_is_the_layout_tab_and_an_old_queue_link_retires_to_it() {
        let ids: Vec<&str> = hub_core::layout::TABS.iter().map(|t| t.id).collect();
        assert!(ids.contains(&"flow") && !ids.contains(&"queue"));
        assert!(hub_core::layout::RETIRED.contains(&("queue", "flow")));
        assert!(include_str!("../static/queue.js").contains("TABS.flow = {"));
        assert!(include_str!("../src/index.html").contains("<section id=\"flow\""));
        // The rail is a header, never a fold, drawn in hub-core's order with each state's loops
        // and exits in its own figures on Stats (flow.js `railFigures`).
        let flow = include_str!("../static/flow.js");
        assert!(flow.contains("r.order.map") && flow.contains("railMoves(e.moves)"));
        assert!(!flow.contains("pfold"));
    }

    #[test]
    fn each_flow_chip_reads_a_stage_the_server_serves() {
        let js = include_str!("../static/queue.js");
        let line = js
            .lines()
            .find(|l| l.starts_with("const Q_STAGE = {"))
            .expect("queue.js maps each chip to its stage (Q_STAGE)");
        let stages: Vec<&str> = line
            .split(':')
            .skip(1)
            .filter_map(|v| v.split('"').nth(1))
            .collect();
        assert_eq!(stages.len(), 6, "six chips: {line}");
        for s in stages {
            assert!(
                hub_core::tasks::PRESET_STAGES.contains(&s),
                "queue.js reads /api/tasks/{s}, a stage the server has no preset for"
            );
        }
    }

    #[test]
    fn the_flow_page_is_one_table_under_the_rail() {
        // The rail picks a state and one table lists it: Work keeps the rail, that table, the
        // inbox's waiting lines, the candidates, the intake and dispatch link panels and the
        // intake trace under the intake panel; Stats the figures (P2 of
        // we-ned-stats-on-composed-thunder.md).
        let tab = hub_core::layout::resolve("flow").expect("flow");
        let work = [
            "flow",
            hub_core::flow::STATE_TABLE,
            hub_core::flow::INBOX_TABLE,
            "candidates",
            "gates",
            "intake",
            "controls",
        ];
        let groups: Vec<(&str, &[&str])> = tab.inner.iter().map(|i| (i.id, i.sections)).collect();
        assert_eq!(groups, [("work", &work[..]), ("stats", &["stats"][..])]);
        // Work's panels share one slot under the panel head, and the rail draws on both: queue.js
        // puts the slot in Work's group and the figures in Stats'.
        let js = include_str!("../static/queue.js");
        for s in ["state", "stats"] {
            assert!(
                js.contains(&format!("innerWrap(\"flow\", \"{s}\"")),
                "queue.js never puts {s} in its inner tab"
            );
        }
        assert!(
            !js.contains("Q_PRE") && !js.contains("/api/queue/stats") && !js.contains("counts=1")
        );
        // Each picked state's columns are real task list columns (`#` is quoted in the map): the
        // rows are `tasks::Row`s (`/api/tasks/<stage>`).
        use hub_core::table::Row;
        for (sec, key) in [
            ("ready", "ready"),
            ("held", "held"),
            ("running", "running"),
            ("on a PR", "\"on a PR\""),
            ("done", "done"),
        ] {
            let head = format!("  {key}: {{");
            let line = js
                .lines()
                .find(|l| l.starts_with(&head))
                .unwrap_or_else(|| panic!("no Q_COLS row for {sec}"));
            let keys: Vec<&str> = line[head.len()..]
                .split(": [")
                .filter_map(|p| p.rsplit([' ', '{']).next())
                .map(|k| k.trim_matches('"'))
                .filter(|k| !k.is_empty() && !k.contains(']') && !k.contains('}'))
                .collect();
            assert!(keys.contains(&"title"), "{sec}: {keys:?}");
            for key in keys {
                assert!(hub_core::tasks::Row::COLUMNS.contains(&key), "{sec}: {key}");
            }
        }
    }

    #[test]
    fn the_nav_is_the_layout() {
        // docs/dashboards.md rule 8: every tab, in the layout's order, under its site's heading.
        let page = index();
        assert!(!page.contains(NAV_MARK), "the nav mark was not filled");
        let mut at = 0;
        let mut site = "";
        for t in &hub_core::layout::TABS {
            if t.site != site {
                site = t.site;
                if let Some(h) = site_heading(site) {
                    let head = format!(">{h}</div>");
                    at += page[at..]
                        .find(&head)
                        .unwrap_or_else(|| panic!("{head} missing or out of order"));
                }
            }
            let id = format!("id=\"tab-{}\"", t.id);
            at += page[at..]
                .find(&id)
                .unwrap_or_else(|| panic!("{id} missing or out of order"));
        }
    }

    #[test]
    fn a_site_page_lists_its_tabs_under_their_category_headings() {
        // docs/dashboards.md Sidebar: on a site's host the switcher names the site, then its tabs
        // follow under their `Tab.group` headings in layout order, with no heading repeating the
        // site's name and no heading for another site's hidden tabs. Agents has no root tab (P4 of
        // after-teh-kblab-refafotdc-cached-teacup.md): the switcher opens Flow.
        let list = crate::sites::SiteList::parse(crate::sites::TEST_LIST, "https").unwrap();
        let page = index_for(&list, "agents", None);
        let nav = &page[page
            .find("aria-current=\"true\">Agents</a>")
            .expect("switcher")..];
        assert!(
            !nav.contains(">Agents</div>"),
            "the site's name repeats as a heading"
        );
        assert!(!nav.contains(">Today</div>") && !nav.contains(">Health</div>"));
        let mut at = 0;
        let mut group = "";
        assert!(
            !page.contains("id=\"tab-agents\"") && !page.contains("id=\"tab-ops\""),
            "the retired roots have no button"
        );
        assert_eq!(
            hub_core::layout::site_tabs("agents").next().map(|t| t.id),
            Some("flow")
        );
        for t in hub_core::layout::site_tabs("agents") {
            if t.group != group {
                group = t.group;
                let head = format!(
                    "<div class=\"kb-group\">{group}</div>\n<button id=\"tab-{}\">",
                    t.id
                );
                at += nav[at..]
                    .find(&head)
                    .unwrap_or_else(|| panic!("{head} missing or out of order"));
            }
            let id = format!("<button id=\"tab-{}\">", t.id);
            at += nav[at..]
                .find(&id)
                .unwrap_or_else(|| panic!("{id} missing or out of order"));
        }
        // The other sites' tabs stay in the page, hidden.
        assert!(nav.contains("<button id=\"tab-alerts\" hidden>"));
    }

    /// The view a moved section opens under: a chip opens its table under that state
    /// (`ms=cloud`), a query under that search (`bq=release:*`): the table's view prefix, then
    /// `s` or `q`. Runs is ci.js's `b`. The Flow tab's one table keeps the plain keys.
    fn moved_view(tab: &str, old: &str) -> Option<String> {
        let chip = hub_core::layout::MOVED_CHIPS
            .iter()
            .find(|m| m.0 == tab && m.1 == old)
            .map(|m| {
                let pre = if m.2 == hub_core::flow::STATE_TABLE {
                    ""
                } else {
                    crate::infra::TABLES
                        .iter()
                        .find(|t| t.0 == m.2)
                        .unwrap_or_else(|| panic!("no table {}", m.2))
                        .1
                };
                format!("{pre}s={}", m.3.replace(' ', "%20"))
            });
        let query = hub_core::layout::MOVED_QUERIES
            .iter()
            .find(|m| m.0 == tab && m.1 == old)
            .map(|m| {
                assert_eq!(m.2, "runs", "{}: only ci.js's runs table is searched", m.1);
                format!("bq={}", m.3)
            });
        chip.or(query)
    }

    /// The body of the `MOVED` declaration: one `"tab/old": [to, section, view?]` line each.
    fn moved_lines() -> String {
        hub_core::layout::MOVED
            .iter()
            .map(|(tab, old, to, sec)| {
                let view = moved_view(tab, old)
                    .map(|v| format!(", \"{v}\""))
                    .unwrap_or_default();
                format!("  \"{tab}/{old}\": [\"{to}\", \"{sec}\"{view}],\n")
            })
            .collect::<String>()
    }

    /// The body of a declaration keyed by tone: `word` of each `home::Level`, in lower case,
    /// since a pill is sentence case (ui.md rule 6). The no-data word is written as ui.js's
    /// NO_DATA, the mirror above it, so the page spells that word once (hub_core::reading's guard
    /// test). TONE_WORD is `home::Level::word`, ALERT_WORD `alerts::head_word`.
    fn tone_words(word: fn(hub_core::home::Level) -> String) -> String {
        hub_core::home::Level::ALL
            .iter()
            .map(|l| {
                let tone = serde_json::to_value(hub_core::vocab::Level::from(*l)).unwrap();
                let word = word(*l).to_lowercase();
                if word == hub_core::reading::NO_DATA {
                    format!("{tone}: NO_DATA")
                } else {
                    format!("{tone}: \"{word}\"")
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The body of TILE_WORD: each `vocab::TILES` label in lower case, which `.kb-tile .tl`
    /// uppercases (ui.md rule 6).
    fn tile_words() -> String {
        hub_core::vocab::TILES
            .iter()
            .map(|(k, label)| format!("\"{k}\": \"{}\"", label.to_lowercase()))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The `const NAME = ...;` declarations the page mirrors from hub-core, as `(file, name, text)`:
    /// the text is the whole declaration, from `const` to its closing `;`. Rule 8: the layout, the
    /// link shapes, the health words and the tile labels are written once, in hub_core, and these
    /// are what it writes. Infra's view-key prefixes are written once in infra.rs.
    fn generated() -> Vec<(&'static str, &'static str, String)> {
        let tabs = |f: fn(&hub_core::layout::Tab) -> String| {
            hub_core::layout::TABS
                .iter()
                .map(f)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let tab_names = tabs(|t| format!("\"{}\"", t.id));
        let tab_site = tabs(|t| format!("\"{}\": \"{}\"", t.id, t.site));
        // forecast was only ever a TUI tab; the web never had it.
        let retired = hub_core::layout::RETIRED
            .iter()
            .filter(|(old, _)| *old != "forecast")
            .map(|(old, new)| format!("\"{old}\": \"{new}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let moved = moved_lines();
        let kinds = hub_core::links::web_templates()
            .iter()
            .map(|(name, tpl)| format!("\"{name}\": \"{tpl}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let tone_word = tone_words(hub_core::home::Level::word);
        let alert_word = tone_words(hub_core::alerts::head_word);
        let review_kinds = crate::outbox::REVIEW_KINDS
            .map(|k| format!("\"{k}\""))
            .join(", ");
        [
            ("app.js", "TAB_NAMES", format!("[{tab_names}]")),
            ("app.js", "TAB_SITE", format!("{{ {tab_site} }}")),
            ("app.js", "RETIRED_TABS", format!("{{ {retired} }}")),
            ("app.js", "MOVED", format!("{{\n{moved}}}")),
            ("ui.js", "LINK_KINDS", format!("{{ {kinds} }}")),
            ("ui.js", "TONE_WORD", format!("{{ {tone_word} }}")),
            ("ui.js", "TILE_WORD", format!("{{ {} }}", tile_words())),
            ("alerts.js", "ALERT_WORD", format!("{{ {alert_word} }}")),
            ("triage.js", "TRI_EVENT_KINDS", format!("[{review_kinds}]")),
            (
                "infra.js",
                "PROV_PRE",
                format!("\"{}\"", crate::infra::PROVIDERS_PRE),
            ),
            (
                "lanes.js",
                "LANES_PRE",
                format!("\"{}\"", crate::agent_lanes::LANES_PRE),
            ),
        ]
        .into_iter()
        .chain(view_keys())
        .map(|(file, name, body)| (file, name, format!("const {name} = {body};")))
        .collect()
    }

    /// The pages' table-name -> view-key prefix maps, each written once beside its route.
    fn view_keys() -> [(&'static str, &'static str, String); 4] {
        let prefixes = |t: &[(&str, &str)]| {
            let pairs = t.iter().map(|(name, pre)| format!("{name}: \"{pre}\""));
            format!("{{ {} }}", pairs.collect::<Vec<_>>().join(", "))
        };
        [
            ("infra.js", "INFRA_TABLES", prefixes(&crate::infra::TABLES)),
            (
                "infra.js",
                "MACHINE_TABLES",
                prefixes(&crate::infra::MACHINE_TABLES),
            ),
            (
                "infra.js",
                "POOL_TABLES",
                prefixes(&crate::infra::POOL_TABLES),
            ),
            (
                "fleet.js",
                "RUNNER_TABLES",
                prefixes(&crate::fleet::RUNNER_TABLES),
            ),
        ]
    }

    /// `text` with the declaration of `name` swapped for `new`: from its `const` line to the first
    /// line that ends in `;`.
    fn with_declaration(text: &str, name: &str, new: &str) -> String {
        let at = text
            .find(&format!("const {name} = "))
            .unwrap_or_else(|| panic!("no const {name}"));
        let rest = &text[at..];
        let len = rest
            .match_indices(";\n")
            .next()
            .unwrap_or_else(|| panic!("const {name} has no end"))
            .0
            + 1;
        format!("{}{new}{}", &text[..at], &rest[len..])
    }

    #[test]
    fn the_mirrored_declarations_are_what_hub_core_writes() {
        // docs/dashboards.md rule 8: hub_core::layout's tabs, retired names and moved sections,
        // and hub_core::links' address shapes, are written into app.js and ui.js by this test.
        // `AGENT_WEB_REGEN=1 cargo test the_mirrored_declarations` rewrites them; without it a
        // declaration that differs fails, so a change in hub-core is one command in the PR.
        let regen = std::env::var_os("AGENT_WEB_REGEN").is_some();
        for (file, name, want) in generated() {
            let path = format!("{}/static/{file}", env!("CARGO_MANIFEST_DIR"));
            let text = std::fs::read_to_string(&path).unwrap();
            let fresh = with_declaration(&text, name, &want);
            if regen {
                std::fs::write(&path, &fresh).unwrap();
            } else {
                assert!(
                    text == fresh,
                    "{file} const {name} is stale: run AGENT_WEB_REGEN=1 cargo test the_mirrored_declarations"
                );
            }
        }
    }

    #[test]
    fn a_retired_name_is_never_a_live_tab_and_lands_where_hub_core_says() {
        let names = js_list(APP_JS, "TAB_NAMES");
        let retired = js_list(APP_JS, "RETIRED_TABS");
        for pair in retired.chunks(2) {
            let (old, new) = (&pair[0], &pair[1]);
            assert!(!names.contains(old), "{old} is retired and live");
            assert_eq!(
                hub_core::layout::resolve(old).map(|t| t.id),
                Some(new.as_str()),
                "{old}"
            );
        }
        let ui = include_str!("../static/ui.js");
        let rows = format!("const LOG_ROWS = {};", hub_core::layout::FOLD_ROWS);
        assert!(ui.contains(&rows), "ui.js lacks {rows}");
    }

    #[test]
    fn entity_pages_are_the_links() {
        // Rule 8 for record pages: app.js's ENTITY_PAGES is hub_core::links::PAGES (and the old
        // words it still reads), so the router keeps the id of every page Link::href draws inside
        // an inner tab, and of a saved link to one.
        let mut want = serde_json::Map::new();
        for p in hub_core::links::PAGES
            .iter()
            .chain(hub_core::links::RETIRED_PAGES)
        {
            let tab = want.entry(p.tab).or_insert_with(|| serde_json::json!({}));
            tab[p.word] = p.inner.into();
        }
        let line = APP_JS
            .lines()
            .find_map(|l| l.strip_prefix("const ENTITY_PAGES = "))
            .expect("app.js has ENTITY_PAGES");
        let got: serde_json::Value =
            serde_json::from_str(line.trim_end_matches(';')).expect("ENTITY_PAGES is JSON");
        assert_eq!(got, serde_json::Value::Object(want));
    }

    #[test]
    fn retired_tab_pages_are_the_links() {
        // app.js's RETIRED_TAB_PAGES is hub_core::links::RETIRED_TAB_PAGES: `#fleet/<runner>`
        // opens the page Link::href draws for that runner, and the old table's view keys take
        // the prefix fleet.js's table reads.
        let line = APP_JS
            .lines()
            .find_map(|l| l.strip_prefix("const RETIRED_TAB_PAGES = "))
            .expect("app.js has RETIRED_TAB_PAGES");
        let got: serde_json::Value =
            serde_json::from_str(line.trim_end_matches(';')).expect("RETIRED_TAB_PAGES is JSON");
        let got = got.as_object().expect("an object");
        assert_eq!(got.len(), hub_core::links::RETIRED_TAB_PAGES.len());
        for (tab, kind) in hub_core::links::RETIRED_TAB_PAGES {
            let (new, arg) = hub_core::links::Link::to(*kind, "x")
                .tab_args()
                .expect("a page on a tab");
            let word = arg.strip_suffix("/x").expect("a page arg");
            let pre = format!(
                "const RUNNERS_PRE = \"{}\";",
                got[*tab][2].as_str().unwrap()
            );
            assert_eq!(got[*tab][0], new, "{tab}");
            assert_eq!(got[*tab][1], word, "{tab}");
            assert!(FLEET_JS.contains(&pre), "fleet.js lacks {pre}");
        }
    }

    #[test]
    fn every_old_hash_alias_is_in_apps_moved() {
        // Rule 8 for an old address: each layout::ALIASES row is a MOVED entry in app.js, opening
        // its new tab and section, with the search it carries (layout::MOVED_QUERIES) under the
        // table's prefix, so the web router and the hub's `--tab` read one contract.
        for (old, new) in hub_core::layout::ALIASES {
            let key = old.trim_start_matches('#').to_ascii_lowercase();
            let (path, query) = new
                .split_once('?')
                .map_or((*new, None), |(p, q)| (p, Some(q)));
            let (tab, sec) = path.trim_start_matches('#').split_once('/').unwrap();
            let want = match query {
                Some(q) => format!(r#""{key}": ["{tab}", "{sec}", "{q}"]"#),
                None => format!(r#""{key}": ["{tab}", "{sec}"]"#),
            };
            assert!(APP_JS.contains(&want), "app.js MOVED lacks {want}");
        }
    }

    #[test]
    fn project_page_is_the_layout() {
        // Rule 8 for an opened project: app.js's PROJECT_PAGE is hub_core::layout::PROJECT_PAGE.
        let want: Vec<serde_json::Value> = hub_core::layout::PROJECT_PAGE
            .iter()
            .map(|i| serde_json::json!([i.id, i.title, i.sections]))
            .collect();
        let line = APP_JS
            .lines()
            .find_map(|l| l.strip_prefix("const PROJECT_PAGE = "))
            .expect("app.js has PROJECT_PAGE");
        let got: serde_json::Value =
            serde_json::from_str(line.trim_end_matches(';')).expect("PROJECT_PAGE is JSON");
        assert_eq!(got, serde_json::Value::Array(want));
        let retired: serde_json::Map<_, _> = hub_core::layout::PROJECT_RETIRED
            .iter()
            .map(|(o, n)| (o.to_string(), serde_json::json!(n)))
            .collect();
        let chips: Vec<serde_json::Value> = hub_core::layout::PROJECT_DEPTS
            .iter()
            .map(|i| serde_json::json!([i.id, i.title, i.sections]))
            .collect();
        for want in [
            format!("const PROJECT_DEPTS = {};", serde_json::Value::Array(chips)),
            format!(
                "const PROJECT_RETIRED = {};",
                serde_json::Value::Object(retired)
            ),
        ] {
            assert!(APP_JS.contains(&want), "app.js lacks {want}");
        }
        // Every section a group names is an anchor projects.js draws or one hub_core::page::view
        // describes (page.js draws it); a chip's section is one departments.js draws by its
        // suffix (D_PART).
        let js = include_str!("../static/projects.js");
        let depts = include_str!("../static/departments.js");
        let described = |s: &str| {
            hub_core::page::view::PAGE_SECTIONS.contains(&s) || s == hub_core::page::view::NOTE
        };
        for i in hub_core::layout::PROJECT_PAGE {
            for s in i.sections {
                assert!(
                    js.contains(&format!("\"{s}\"")) || described(s),
                    "no script draws {s}"
                );
            }
        }
        for i in hub_core::layout::PROJECT_DEPTS {
            for s in i.sections {
                let drawn = s
                    .strip_prefix(&format!("p-{}", i.id))
                    .is_some_and(|suffix| depts.contains(&format!("\"{suffix}\": ")));
                assert!(drawn, "no script draws {s}");
            }
        }
    }

    #[test]
    fn the_coverage_headers_are_hub_cores_columns() {
        // Rule 8: Coverage draws every column hub_core::departments::Product sorts and filters.
        use hub_core::table::Row;
        assert_eq!(
            col_keys(include_str!("../static/departments.js"), "const C_COLS = {"),
            hub_core::departments::Product::COLUMNS
        );
    }

    /// Each section of a tab with inner tabs is put in its inner tab's group by the tab's page.
    fn assert_page_wraps_its_sections(t: &hub_core::layout::Tab) {
        // A tab's page is its own `<id>.js`.
        let (_, _, bytes) = FILES
            .iter()
            .find(|f| f.0 == format!("{}.js", t.id))
            .unwrap_or_else(|| panic!("{} has inner tabs but no page here", t.id));
        let js = std::str::from_utf8(bytes).expect("a page is UTF-8");
        // A page drawn from a hub-core description (`viewPage`) wraps each section by the id
        // the description gives it; hub-core checks every layout id has a builder
        // (`every_costs_section_the_layout_names_has_a_builder`).
        if js.contains(&format!("viewPage(\"{}\"", t.id)) {
            return;
        }
        for s in t.inner.iter().flat_map(|i| i.sections) {
            let at = format!("(\"{}\", \"{s}\"", t.id);
            assert!(
                js.contains(&format!("innerWrap{at}")) || js.contains(&format!("innerHide{at}")),
                "{}'s page never puts {s} in its inner tab",
                t.id
            );
        }
    }

    #[test]
    fn inner_tabs_are_the_layout() {
        // Rule 8 for inner tabs: app.js's INNER_TABS is hub_core::layout's groups, as JSON.
        let mut want = serde_json::Map::new();
        for t in hub_core::layout::TABS
            .iter()
            .filter(|t| !t.inner.is_empty())
        {
            let tabs: Vec<serde_json::Value> = t
                .inner
                .iter()
                .map(|i| serde_json::json!([i.id, i.title, i.sections]))
                .collect();
            want.insert(t.id.to_string(), serde_json::json!({ "tabs": tabs }));
        }
        let line = APP_JS
            .lines()
            .find_map(|l| l.strip_prefix("const INNER_TABS = "))
            .expect("app.js has INNER_TABS");
        let got: serde_json::Value =
            serde_json::from_str(line.trim_end_matches(';')).expect("INNER_TABS is JSON");
        assert_eq!(got, serde_json::Value::Object(want));
        // Every section a group names is one the page wraps in its inner tab's group, so a
        // section never shows under every inner tab or under none. Releases is checked per
        // inner tab below: its table and detail share one group. Flow's is
        // `the_flow_page_is_one_table_under_the_rail`.
        for t in hub_core::layout::TABS.iter().filter(|t| {
            !t.inner.is_empty() && !["releases", "log", "sessions", "flow"].contains(&t.id)
        }) {
            assert_page_wraps_its_sections(t);
        }
        // Log's sections are index.html's `sec-` anchors, which log.js puts in their inner tab's
        // group by id; one log.js draws (the day's history) it wraps where it draws it.
        let log_js = include_str!("../static/log.js");
        assert!(
            log_js.contains(r#"innerHide("log", el.id.slice(4), el)"#),
            "log.js never puts Log's sections in their inner tabs"
        );
        let index = include_str!("index.html");
        for s in hub_core::layout::resolve("log").expect("log").sections {
            let id = format!("id=\"sec-{s}\"");
            let drawn = log_js.contains(&format!("innerWrap(\"log\", \"{s}\", `<div {id}"));
            assert!(
                index.contains(&id) || drawn,
                "Log's {s} has no {id} in its inner tab's group"
            );
        }
        // Every Sessions inner tab has a group on the page: app.js's overview wraps one of its
        // sections (an open session's `detail` replaces the page, so it is in no group).
        for i in hub_core::layout::resolve("sessions")
            .expect("sessions")
            .inner
        {
            assert!(
                i.sections
                    .iter()
                    .any(|s| APP_JS.contains(&format!("innerWrap(\"sessions\", \"{s}\""))),
                "app.js never draws the {} inner tab",
                i.id
            );
        }
        // Every Releases inner tab has a group on the page: releases.js wraps one of its sections.
        let releases = include_str!("../static/releases.js");
        for i in hub_core::layout::resolve("releases")
            .expect("releases")
            .inner
        {
            assert!(
                i.sections
                    .iter()
                    .any(|s| releases.contains(&format!("innerWrap(\"releases\", \"{s}\""))),
                "releases.js never draws the {} inner tab",
                i.id
            );
        }
    }

    #[test]
    fn log_folds_are_the_layout() {
        // Rule 8 for sections: each folded Log section in hub_core::layout is a `sec-<name>`
        // fold in index.html, in its order. The day and its history are the day view
        // (log.js).
        let html = include_str!("index.html");
        let log = hub_core::layout::resolve("log").expect("log is a tab");
        let mut at = 0;
        for s in log.sections {
            if ["day", "history"].contains(s) {
                continue;
            }
            let id = format!("id=\"sec-{s}\"");
            let i = html
                .find(&id)
                .unwrap_or_else(|| panic!("index.html lacks {id}"));
            assert!(i > at, "{id} is out of layout order");
            at = i;
        }
    }

    fn header_of(res: &Response, name: header::HeaderName) -> String {
        res.headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default()
    }

    #[test]
    fn every_page_link_is_served_at_the_current_version() {
        let b = built();
        assert!(!b.index.contains(VERSION_MARK));
        for part in b.index.split("/static/").skip(1) {
            let (name, rest) = part.split_once('?').expect("a versioned link");
            assert!(
                rest.starts_with(&format!("v={}\"", b.version)),
                "{name} is not linked at the current version"
            );
            assert!(
                b.files.iter().any(|(n, _, _)| *n == name),
                "{name} is linked but not served"
            );
        }
        // Every script and the stylesheet; a file no page links is dead weight.
        for (name, ctype, _) in &b.files {
            if *ctype != WOFF2 {
                let link = format!("/static/{name}?");
                assert!(
                    b.index.contains(&link),
                    "{name} is served but no page loads it"
                );
            }
        }
    }

    #[test]
    fn settings_js_loads_before_the_flow_panels_that_read_its_prefixes() {
        // flow-intake.js and flow-dispatch.js read GATES_PRE and CONTROLS_PRE, declared in
        // settings.js, at load: either one listed first throws and drops its whole panel.
        let at = |s: &str| {
            INDEX
                .find(&format!("/static/{s}?"))
                .unwrap_or_else(|| panic!("{s} not loaded"))
        };
        assert!(at("settings.js") < at("flow-intake.js"));
        assert!(at("settings.js") < at("flow-dispatch.js"));
    }

    #[test]
    fn card_pages_link_tokens_at_the_current_version() {
        // The sign-in and widget setup pages take their palette from the kit, never their own.
        let link = format!(r#"href="/static/tokens.css?v={}""#, built().version);
        for t in [LOGIN, include_str!("setup.html")] {
            let p = card_page(t);
            assert!(
                p.contains(&link),
                "no tokens.css link at the current version"
            );
            assert!(!p.contains("{{card_css}}") && !p.contains(VERSION_MARK));
        }
    }

    #[test]
    fn css_names_the_fonts_at_the_current_version() {
        // web-kit's tokens.css names the fonts relative to itself, so they resolve under /static/.
        let b = built();
        let css = b.files.iter().find(|(n, _, _)| *n == "tokens.css").unwrap();
        let css = std::str::from_utf8(&css.2).unwrap();
        assert!(!css.contains(VERSION_MARK));
        assert!(css.contains(&format!("url(inter.woff2?v={})", b.version)));
        assert!(css.contains(&format!("url(jetbrains-mono.woff2?v={})", b.version)));
    }

    #[test]
    fn only_the_current_version_is_cached_for_good() {
        let v = built().version.clone();
        assert_eq!(
            header_of(&file("app.js", Some(&v)), header::CACHE_CONTROL),
            IMMUTABLE
        );
        assert_eq!(
            header_of(&file("app.js", Some("0")), header::CACHE_CONTROL),
            REVALIDATE
        );
        assert_eq!(
            header_of(&file("app.js", None), header::CACHE_CONTROL),
            REVALIDATE
        );
        assert_eq!(
            header_of(&file("inter.woff2", None), header::CONTENT_TYPE),
            WOFF2
        );
        assert_eq!(file("../main.rs", None).status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn pages_get_the_csp_and_everything_gets_nosniff() {
        let page = headers(axum::response::Html("x").into_response()).await;
        assert_eq!(header_of(&page, header::CONTENT_SECURITY_POLICY), CSP);
        assert_eq!(header_of(&page, header::CACHE_CONTROL), REVALIDATE);
        assert_eq!(header_of(&page, header::X_CONTENT_TYPE_OPTIONS), "nosniff");

        let js = headers(file("ui.js", Some(&built().version))).await;
        assert_eq!(header_of(&js, header::CONTENT_SECURITY_POLICY), "");
        assert_eq!(header_of(&js, header::CACHE_CONTROL), IMMUTABLE);
        assert_eq!(header_of(&js, header::REFERRER_POLICY), "same-origin");
    }

    /// The page's scripts share one global scope, so a top-level name declared in two of them
    /// is a SyntaxError that drops the later script whole (2026-11-04: `sumOf` in infra.js and
    /// actions.js left Log's Actions section blank). `node --check` sees one file and cannot catch it.
    #[test]
    fn no_top_level_name_is_declared_by_two_scripts() {
        let mut seen: std::collections::HashMap<String, &str> = Default::default();
        for (file, ctype, body) in FILES {
            if *ctype != JS {
                continue;
            }
            for line in std::str::from_utf8(body).unwrap().lines() {
                let rest = [
                    "const ",
                    "let ",
                    "var ",
                    "function ",
                    "async function ",
                    "class ",
                ]
                .iter()
                .find_map(|k| line.strip_prefix(k));
                let Some(rest) = rest else { continue };
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                    .collect();
                if name.is_empty() {
                    continue;
                }
                if let Some(first) = seen.insert(name.clone(), file) {
                    assert_eq!(
                        first, *file,
                        "{name} is declared in both {first} and {file}"
                    );
                }
            }
        }
    }
}
