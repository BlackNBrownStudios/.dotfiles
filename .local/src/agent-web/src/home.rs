//! The Home tab: its board, waiting list, vitals and directory, and the cache of Home's parts.

use super::*;

/// Home's own sources (`HomeParts`); the queue and infra parts are their own caches.
pub(super) const HOME_KINDS: [&str; 4] = ["watch", "sessions", "asks", "proposals"];
/// The fleet state's sessions move without an event too, so past this Home's parts are read again.
// mechanism: a bound on how stale an unevented read may get, no operator choice
pub(super) const HOME_SECS: u64 = 30;
/// `home::build` judges the fleet state in Home's parts against the clock, so parts kept long
/// enough read as stopped while the timer runs: past this a request waits on a fresh read. With
/// no page open the cards are the only reader, one `READ_EVERY` apart. Half the stale
/// limit leaves the other half for the timer's period and a slow run.
// mechanism: follows FLEET_STATE_STALE_SECS, no operator choice of its own
pub(super) const HOME_MAX_AGE: Duration =
    Duration::from_secs(hub_core::home::FLEET_STATE_STALE_SECS as u64 / 2);
/// Home's parts took 2.7 s at the median on razer: four times that (`cache::EVENT_FLOOR`).
// mechanism: a bound on how often a costly read reruns, no operator choice
pub(super) const HOME_EVERY: Duration = Duration::from_secs(10);

/// `/api/home`'s view keys, the ones the page keeps in its URL. Two tables share Home, so Needs
/// you's are n-prefixed (`nq`, `ns`, `nsort`, `ndir`, `npg`) and Proposals keeps the plain ones.
/// `nopen` is the Needs you rows the page has open, `<kind>:<id>` joined by commas.
#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct HomeQuery {
    #[serde(flatten)]
    pub(super) proposals: proposals::ViewQuery,
    #[serde(rename = "nq")]
    pub(super) q: String,
    #[serde(rename = "ns")]
    pub(super) s: String,
    #[serde(rename = "nsort")]
    pub(super) sort: String,
    #[serde(rename = "ndir")]
    pub(super) dir: String,
    pub(super) npg: String,
    pub(super) nopen: String,
}

/// Home's own fields, the answer cards read (`needs` and `proposals` cut to the rows drawn), and
/// the page both hubs draw (`home_view`): what could not be read, Needs you and Proposals.
#[derive(Serialize)]
pub(super) struct HomeShown {
    #[serde(flatten)]
    pub(super) home: Home,
    pub(super) page: Vec<hub_core::view::Section>,
}

/// The view narrows `needs` here and nowhere else: `build` and everything else that reads Home
/// (the TUI's counts, waybar, the phone) keep the whole list, and so do the totals. Home is a
/// glance: no other tab lists every need, so Needs you sends a page of `SHOWN` rows.
pub(super) fn home_shown(mut home: Home, q: &HomeQuery) -> HomeShown {
    use hub_core::home::SHOWN;
    use hub_core::home_view;
    let now = hub_core::jobs::now();
    let view = View::new::<Need>(&q.q, &q.s, &q.sort, &q.dir);
    let (mut rows, mut table) = view.summary(&home.needs);
    // An open row a rerank moved off this page stays under it, so an answer being typed never
    // leaves the page.
    let open: Vec<&str> = q.nopen.split(',').filter(|k| !k.is_empty()).collect();
    let all = if open.is_empty() {
        Vec::new()
    } else {
        rows.clone()
    };
    table::page(&mut rows, &mut table, q.npg.parse().unwrap_or(1), SHOWN);
    let moved: Vec<&Need> = all
        .into_iter()
        // A board row names its ask in lower case (`Row::asks`), so a link from it may too.
        .filter(|n| open.iter().any(|k| k.eq_ignore_ascii_case(&n.key())))
        .filter(|n| !rows.iter().any(|r| std::ptr::eq(*r, *n)))
        .collect();
    if !moved.is_empty() {
        rows.extend(moved);
        table.links = table::links(&rows);
    }
    let props = proposals::rows(&home, &q.proposals, now);
    let page = [
        Some(home_view::errors(&home.errors)),
        Some(home_view::needs(&rows, table, now)),
        Some(props.section),
    ];
    home.needs = rows.into_iter().cloned().collect();
    home.proposals = props.proposals;
    HomeShown {
        home,
        page: page.into_iter().flatten().collect(),
    }
}

/// The Home tab: hub_core::home over the fleet state (asks read live), the queue and the cached
/// Prometheus answer, the same join the hub TUI's Home draws.
pub(super) async fn home_board(
    State(s): State<Shared>,
    Query(q): Query<HomeQuery>,
) -> ApiResult<Json<HomeShown>> {
    let home = home_read(&s)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(home_shown((*home).clone(), &q)))
}

/// How many rows Needs you lists and where they are answered (`Home::waiting`): the one count the
/// sidebar badge, the Queue and Log show. A failed read is a 502 the badge says, never a 0.
pub(super) async fn home_waiting(
    State(s): State<Shared>,
) -> ApiResult<Json<hub_core::home::Waiting>> {
    home_read(&s)
        .await
        .map(|h| Json(h.waiting()))
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// What Take all picks would answer (`Home::picks`), which its confirm lists.
pub(super) async fn home_picks(
    State(s): State<Shared>,
) -> ApiResult<Json<Vec<hub_core::display::Shown>>> {
    home_read(&s)
        .await
        .map(|h| Json(h.picks()))
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// A Home's vitals: `hub_core::vitals` over the cached infra read, a tile a question; a Prometheus that did
/// not answer is a 502 the page says, never a blank.
pub(super) async fn vitals_board(State(s): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    let infra = s.infra.infra().await;
    if !infra.ok {
        let why = infra.error.as_ref().map_or("did not answer", |e| e.full());
        return Err(bad(StatusCode::BAD_GATEWAY, format!("Prometheus: {why}")));
    }
    Ok(Json(serde_json::json!({
        "vitals": hub_core::vitals::read(&infra)
            .map(|v| serde_json::json!({ "head": v.head, "all_ok": v.all_ok, "tiles": v.tiles() })),
        "grafana": hub_core::infra::grafana(),
    })))
}

/// The kblab Overview's Directory (`hub_core::sites::List::directory`) from the site list in use,
/// the last good one while a read fails, as one shared table under the view keys (q, s, sort,
/// dir); a 503 saying why when there is none.
pub(super) async fn directory(
    State(s): State<Shared>,
    Query(v): Query<infra::ViewQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    match s.sites.current() {
        Some(list) => {
            let d = list.directory();
            let key = |k: &str| v.get(k).map_or("", String::as_str);
            let view =
                View::new::<hub_core::sites::DirHost>(key("q"), key("s"), key("sort"), key("dir"));
            let (rows, mut table) = view.summary(&d.rows);
            table.links = table::links(&rows);
            Ok(Json(serde_json::json!({
                "rows": rows,
                "skipped": d.skipped,
                "unlisted": d.unlisted,
                "table": table,
            })))
        }
        None if s.sites.configured() => Err(bad(
            StatusCode::SERVICE_UNAVAILABLE,
            "The site list has not been read yet, so there is no Directory.",
        )),
        None => Err(bad(
            StatusCode::SERVICE_UNAVAILABLE,
            "This agent-web has no site list set, so there is no Directory.",
        )),
    }
}

/// Home as `/api/home` builds it, before a view narrows it; the widget counts its needs too. The
/// build is kept while each read under it is the same one (`cards::home_from`).
pub(super) async fn home_read(s: &Shared) -> Result<Arc<Home>, String> {
    home_built(s).await.map(|(home, _)| home)
}

/// Home and the reads it was built from.
pub(super) async fn home_built(s: &Shared) -> Result<(Arc<Home>, cards::HomeReads), String> {
    let (infra, queue, parts, feed) = tokio::join!(
        s.infra.answer(),
        s.queue.reads(),
        s.home.get((), HomeParts::read),
        board::kept()
    );
    cards::home_from(&cards::API_HOME, parts, feed, Ok(queue), Ok(infra)).await
}

/// Home with the state and queue it was built from, for a reader that joins more onto them (the
/// briefing), so none of them reads twice.
pub(super) async fn home_inputs(
    s: Shared,
) -> Result<(Home, serde_json::Value, hub_core::queue::Queue), String> {
    let (home, reads) = home_built(&s).await?;
    cache::off(move || {
        let queue = reads.queue.queue();
        ((*home).clone(), reads.parts.state.clone(), queue)
    })
    .await
}

/// Home's reads that no other tab keeps: the fleet state with its live asks and the open
/// proposals. `home_read` joins them with the queue, infra and board caches on each request, so
/// Home is as fresh as the freshest of them and never caches another cache.
#[derive(Serialize, Deserialize)]
pub(super) struct HomeParts {
    pub(super) state: serde_json::Value,
    pub(super) open: Result<Vec<hub_core::proposals::Proposal>, String>,
}

impl HomeParts {
    pub(super) fn read() -> Self {
        HomeParts {
            state: boards::state(&boards::fleet_state(), &actions::System),
            open: hub_core::proposals::read(&actions::System),
        }
    }
}

/// The one cache of Home's parts, as the server and its tests build it.
pub(super) fn home_cache(
    events: tokio::sync::broadcast::Receiver<String>,
) -> cache::EventCache<HomeParts, HOME_SECS> {
    cache::EventCache::new(events, &HOME_KINDS, "home")
        .at_most_every(HOME_EVERY)
        .never_older_than(HOME_MAX_AGE)
}
