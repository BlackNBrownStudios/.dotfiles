//! The read-only board views behind the other tabs (watch, log, infra, releases, fleet, builds,
//! tests, pipelines, schedules, sessions), static files and the event stream.

use super::*;

pub(super) async fn watch_board(State(s): State<Shared>) -> ApiResult<Response> {
    let read = s
        .watch
        .get_if((), read_watch, |(_, keep)| *keep)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], read.0.clone()).into_response())
}

/// `/api/watch`'s body, and whether it may be kept: one that did not serialize is served, never
/// kept. Blocking: the fleet state read runs it.
pub(super) fn read_watch() -> (Bytes, bool) {
    let watch = boards::watch(
        &boards::fleet_state(),
        &boards::shepherd_dir().join("watch.log"),
        &actions::System,
    );
    match serde_json::to_vec(&watch) {
        Ok(b) => (Bytes::from(b), true),
        Err(e) => {
            eprintln!("agent-web: watch: {e}");
            (
                Bytes::from_static(br#"{"state":null,"transitions":[]}"#),
                false,
            )
        }
    }
}

#[derive(Deserialize)]
pub(super) struct LogQuery {
    pub(super) date: Option<String>,
}

/// Log's Day: `hub_core::day`'s sections for the URL's day (or the latest) and the history
/// charts, as `page`, with the days either side of it and the latest, so the stepper asks for
/// nothing else.
pub(super) async fn log_day(Query(q): Query<LogQuery>) -> ApiResult<Json<serde_json::Value>> {
    if q.date.as_deref().is_some_and(|d| !boards::is_day(d)) {
        return Err(bad(StatusCode::BAD_REQUEST, "date is YYYY-MM-DD"));
    }
    tokio::task::spawn_blocking(move || {
        let dir = boards::daylog_dir();
        let rec = boards::record(&dir, q.date.as_deref());
        if q.date.is_some() && rec.is_none() {
            return None;
        }
        let days = boards::days(&dir);
        let date = rec
            .as_ref()
            .and_then(|r| r["date"].as_str())
            .unwrap_or("")
            .to_string();
        let at = days.iter().position(|d| *d == date);
        let near = |i: Option<usize>| i.and_then(|i| days.get(i)).cloned();
        let grid = boards::merges_by_hour(
            rec.as_ref().unwrap_or(&serde_json::Value::Null),
            &chrono::Local,
        );
        let mut page = hub_core::day::day(rec.as_ref(), &grid, chrono::Local::now().timestamp());
        page.extend(hub_core::day::history(
            &boards::history(&dir, hub_core::day::CHART_DAYS),
            &date,
        ));
        Some(serde_json::json!({
            "date": date,
            "prev": near(at.and_then(|i| i.checked_sub(1))),
            "next": near(at.map(|i| i + 1)),
            "latest": days.last(),
            "page": page,
        }))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no day-log record for that day"))
}

#[derive(Deserialize)]
pub(super) struct ChangesQuery {
    #[serde(default)]
    pub(super) noisy: String,
}

/// Log's Changes: `hub_core::changes::feed` over watch.log's last lines, as `page`.
pub(super) async fn log_changes(
    Query(q): Query<ChangesQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let noisy = q.noisy == "1";
    tokio::task::spawn_blocking(move || {
        let all = boards::transitions(&boards::shepherd_dir().join("watch.log"));
        let now = chrono::Local::now().naive_local();
        let kept = hub_core::changes::kept(&all, noisy, now);
        let today = now.date().to_string();
        let vocab = hub_core::vocab::Vocab::read();
        let sec = hub_core::changes::feed(&kept, noisy, &today, &vocab);
        serde_json::json!({ "page": [sec] })
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Home's "Since last night" (briefing.rs): the briefing's areas that are not ok since last night.
pub(super) async fn briefing_night(State(s): State<Shared>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.briefing.get(home_inputs(s.clone())).await,
    )
        .into_response()
}

pub(super) async fn infra_board(
    State(s): State<Shared>,
    Query(q): Query<infra::ViewQuery>,
) -> Response {
    // The CI runs that failed in 24h, the CI section's warn line: the same count Runs shows.
    let failed = async {
        let b = builds::current(s.queue.items().await).await.ok()?;
        Some(b.counts.recent_red)
    };
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.infra.get(q, failed).await,
    )
        .into_response()
}

#[derive(Deserialize)]
pub(super) struct MachineQuery {
    pub(super) host: String,
    /// Its tables' view keys (`hub_core::infra::page::MACHINE_TABLES`).
    #[serde(flatten)]
    pub(super) view: infra::ViewQuery,
}

/// One machine's page, read only when `#infra/machines/<host>` opens. An unknown name is a 404.
pub(super) async fn infra_machine(
    State(s): State<Shared>,
    Query(q): Query<MachineQuery>,
) -> ApiResult<Response> {
    let json = s.machines.machine(s.clone(), q.host, q.view).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

/// One app's status page, read only when `#releases/apps/<app>` opens, its incidents under the
/// view the page's `ri` keys ask for. An unknown name is a 404.
pub(super) async fn releases_app(
    State(s): State<Shared>,
    Query(q): Query<infra::ViewQuery>,
) -> ApiResult<Response> {
    let app = q.get("app").cloned().unwrap_or_default();
    if app.is_empty() {
        return Err(bad(StatusCode::BAD_REQUEST, "an app is required"));
    }
    let json = s.apps.app(app, q).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

#[derive(Deserialize)]
pub(super) struct PoolQuery {
    pub(super) name: String,
    /// Its tables' view keys (`hub_core::infra::page::POOL_TABLES`).
    #[serde(flatten)]
    pub(super) view: infra::ViewQuery,
}

/// One pool's page, read only when `#infra/pools/<pool>` opens. An unknown name is a 404.
pub(super) async fn infra_pool(
    State(s): State<Shared>,
    Query(q): Query<PoolQuery>,
) -> ApiResult<Response> {
    let json = s.pools.pool(s.clone(), q.name, q.view).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

pub(super) async fn fleet_board(
    State(s): State<Shared>,
    Query(q): Query<fleet::FleetQuery>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        fleet::get(s, q).await,
    )
        .into_response()
}

pub(super) async fn fleet_runner(
    State(s): State<Shared>,
    Query(q): Query<fleet::RunnerQuery>,
) -> ApiResult<Response> {
    let json = fleet::runner(s, q)
        .await
        .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

pub(super) async fn jobs_list(
    State(s): State<Shared>,
    Query(q): Query<jobs::JobsQuery>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.jobs.get(q).await,
    )
        .into_response()
}

pub(super) async fn releases_list(
    State(s): State<Shared>,
    Query(q): Query<infra::ViewQuery>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        releases::get(q.into(), s.queue.items().await).await,
    )
        .into_response()
}

/// One release's page (`hub_core::release_page`), read when `#releases/apps/<app>/<version>` opens.
pub(super) async fn releases_release(
    State(s): State<Shared>,
    Query(q): Query<infra::ViewQuery>,
) -> Response {
    match releases::release(q, s.queue.items().await).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// One version's page (`hub_core::version_page`), read when `#releases/versions/<project>/<version>` opens.
pub(super) async fn releases_version(
    State(s): State<Shared>,
    Query(q): Query<infra::ViewQuery>,
) -> Response {
    match releases::version(q, s.queue.items().await).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// Releases > Timeline's lanes (`hub_core::lanes`).
pub(super) async fn releases_lanes(
    State(s): State<Shared>,
    Query(q): Query<releases::LanesQuery>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        releases::lanes(q, s.queue.items().await).await,
    )
        .into_response()
}

pub(super) async fn builds_list(
    State(s): State<Shared>,
    Query(q): Query<builds::Query>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        builds::get(q, s.queue.items().await).await,
    )
        .into_response()
}

/// The run is named by its ledger key, never by a URL or a path.
pub(super) async fn build_log(Query(key): Query<hub_core::builds::RunKey>) -> ApiResult<Response> {
    let text = builds::log(key)
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

/// The opened run's header, jobs and steps, its jobs cut to the view keys under `j` (`builds::JOBS_PRE`).
pub(super) async fn build_detail(
    State(s): State<Shared>,
    Query(key): Query<hub_core::builds::RunKey>,
    Query(view): Query<std::collections::HashMap<String, String>>,
) -> ApiResult<Response> {
    let keys = hub_core::table::Keys::of(&view, builds::JOBS_PRE);
    let body = builds::detail(
        key,
        keys.view::<hub_core::run_detail::JobRow>(),
        keys.page(),
        s.queue.items().await,
    )
    .await
    .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

/// A job of an opened run, named by the run's key and the job's id (it must be one of that run's).
#[derive(serde::Deserialize)]
pub(super) struct BuildJobLogQuery {
    pub(super) forge: String,
    pub(super) repo: String,
    pub(super) run: u64,
    pub(super) attempt: u32,
    pub(super) job: u64,
}

pub(super) async fn build_job_log(
    State(s): State<Shared>,
    Query(q): Query<BuildJobLogQuery>,
) -> ApiResult<Response> {
    let key = hub_core::builds::RunKey {
        forge: q.forge,
        repo: q.repo,
        id: q.run,
        attempt: q.attempt,
    };
    let text = builds::job_log(key, q.job, s.queue.items().await)
        .await
        .map_err(|e| match e {
            hub_core::builds::JobLogError::Refused(m) => bad(StatusCode::NOT_FOUND, m),
            hub_core::builds::JobLogError::Upstream(m) => bad(StatusCode::BAD_GATEWAY, m),
        })?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

pub(super) async fn tests_list(
    State(s): State<Shared>,
    Query(q): Query<suites::Query>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        suites::get(q, s.queue.items().await).await,
    )
        .into_response()
}

pub(super) async fn pipelines_list(
    State(s): State<Shared>,
    Query(q): Query<pipelines::Query>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        pipelines::get(q, s.queue.items().await).await,
    )
        .into_response()
}

/// The pipeline `q` names, its last runs cut to the view keys under `lr` (`pipelines::RUNS_PRE`).
pub(super) async fn pipelines_detail(
    State(s): State<Shared>,
    Query(q): Query<pipelines::DetailQuery>,
    Query(view): Query<std::collections::HashMap<String, String>>,
) -> ApiResult<Response> {
    let keys = hub_core::table::Keys::of(&view, pipelines::RUNS_PRE);
    let body = pipelines::detail(
        q,
        keys.view::<hub_core::pipelines::DetailRun>(),
        keys.page(),
        s.queue.items().await,
    )
    .await
    .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

/// A suite is named by its run and its place in that run's results, never by a path.
pub(super) async fn tests_cases(
    State(s): State<Shared>,
    Query(q): Query<suites::CasesQuery>,
) -> ApiResult<Response> {
    let body = suites::cases(q, s.queue.items().await)
        .await
        .map_err(|(code, e)| bad(code, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

pub(super) async fn schedules_list(
    State(s): State<Shared>,
    Query(q): Query<schedules::Query>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.schedules.get(&s.alerts, q).await,
    )
        .into_response()
}

pub(super) async fn sessions_table(
    State(s): State<Shared>,
    Query(q): Query<sessions::TableQuery>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.session_table.table(&s, q).await,
    )
        .into_response()
}

pub(super) async fn sessions_page(
    State(s): State<Shared>,
    Query(q): Query<TargetQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let page = s
        .session_table
        .page(&s, q.t)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let page = (*page)
        .as_ref()
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no such session"))?;
    Ok(Json(serde_json::json!(page)))
}

pub(super) async fn sessions_capacity(
    State(s): State<Shared>,
) -> ApiResult<Json<serde_json::Value>> {
    let got = s
        .session_table
        .capacity()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!(&*got)))
}

#[derive(Deserialize)]
pub(super) struct JobLogQuery {
    #[serde(rename = "ref")]
    pub(super) log: String,
}

pub(super) async fn job_log(Query(q): Query<JobLogQuery>) -> ApiResult<Response> {
    let text = jobs::log(q.log)
        .await
        .map_err(|e| bad(StatusCode::BAD_REQUEST, e))?
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

#[derive(Deserialize)]
pub(super) struct StaticQuery {
    pub(super) v: Option<String>,
}

pub(super) async fn static_file(
    UrlPath(name): UrlPath<String>,
    Query(q): Query<StaticQuery>,
) -> Response {
    assets::file(&name, q.v.as_deref())
}

pub(super) async fn events_stream(
    State(s): State<Shared>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    // Each page first learns whether live updates are on, then gets the changes.
    let off = live_msg(&s.watch_off.lock().unwrap_or_else(|e| e.into_inner()));
    let changes = BroadcastStream::new(s.events.subscribe()).map(|m| {
        // A lagged receiver skipped messages; tell the page to refetch everything.
        m.unwrap_or_else(|_| RESYNC_EVENT.to_string())
    });
    // A stop ends the stream, so the drain is not held open by a page that is only listening.
    let stream = until_stopped(tokio_stream::once(off).chain(changes), s.stopping.clone())
        .map(|data| Ok(SseEvent::default().data(data)));
    Sse::new(stream).keep_alive(KeepAlive::default())
}
