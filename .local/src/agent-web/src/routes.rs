//! The route table: which handler answers each path, and the layers around them.

use super::*;

/// `/api/phone*`: merged beside `api` after its `require_auth` (cookie only) was layered on, so outside it, behind `phone::gate`, which
/// also takes the HA token from the LAN. Nothing else takes that token.
pub(super) fn phone_routes(state: &Shared) -> Router<Shared> {
    Router::new()
        .route("/api/phone", get(phone::list))
        .route("/api/phone/add", post(phone::add))
        .route("/api/phone/done", post(phone::done))
        .route("/api/phone/undo", post(phone::undo))
        .route("/api/phone/rm", post(phone::rm))
        .route("/api/phone/edit", post(phone::edit))
        .layer(middleware::from_fn_with_state(state.clone(), phone::gate))
}

/// The probe and the keyless health documents: no credential and nothing from a request, so a watch needs no Secret.
pub(super) fn health_routes() -> Router<Shared> {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/healthz/phone", get(phone::health))
        .route("/healthz/restarts", get(restarts::health))
}

/// The Log tab's per-record routes: one read-only table over each record.
pub(super) fn log_routes() -> Router<Shared> {
    Router::new()
        .route("/api/log/intake", get(intake::get))
        .route("/api/intake/dropped", get(intake_dropped::get))
        .route("/api/intake/twins", get(intake::twins))
        .route("/api/log/intake/hours", get(intake::hours))
        .route("/api/log/bench", get(logbench::get))
        .route("/api/log/changes", get(log_changes))
        .route("/api/outbox/handled", get(outbox::handled))
}

/// Every route, behind the layers each one needs.
pub(super) fn router(state: Shared) -> Router {
    let api = Router::new()
        .route("/api/agents", get(agents))
        .route("/api/transcript", get(transcript_page))
        .route("/api/screen", get(screen))
        .route("/api/send", post(send))
        .route("/api/session-options", get(session_options))
        .route("/api/sessions/table", get(sessions_table))
        .route("/api/sessions/page", get(sessions_page))
        .route("/api/sessions/capacity", get(sessions_capacity))
        .route("/api/asks/parked", get(parked_asks::get))
        .route("/api/asks/{id}/trace", get(ask_trace))
        .route("/api/asks/{id}/preview/{n}", get(ask_preview))
        .route("/api/watch", get(watch_board))
        .route("/api/log", get(log_day))
        .merge(home_routes())
        .merge(head_routes())
        .route("/api/briefing", get(briefing_night))
        .route("/api/infra", get(infra_board))
        .route("/api/infra/machine", get(infra_machine))
        .route("/api/infra/pool", get(infra_pool))
        .route("/api/fleet", get(fleet_board))
        .route("/api/fleet/runner", get(fleet_runner))
        .merge(flow_lanes::routes().merge(agent_lanes::routes().merge(scorecard::routes())))
        .route("/api/jobs", get(jobs_list))
        .route("/api/jobs/log", get(job_log))
        .route("/api/schedules", get(schedules_list))
        .route("/api/releases", get(releases_list))
        .route("/api/releases/changelog", get(releases::changelog))
        .route("/api/releases/app", get(releases_app))
        .route("/api/releases/lanes", get(releases_lanes))
        .route("/api/releases/release", get(releases_release))
        .route("/api/releases/version", get(releases_version))
        .route("/api/builds", get(builds_list))
        .route("/api/builds/log", get(build_log))
        .route("/api/builds/detail", get(build_detail))
        .route("/api/builds/joblog", get(build_job_log))
        .route("/api/tests", get(tests_list))
        .route("/api/pipelines", get(pipelines_list))
        .route("/api/pipelines/detail", get(pipelines_detail))
        .route("/api/tests/cases", get(tests_cases))
        .route("/api/board", get(board::feed))
        .route("/api/sprints", get(sprints::get))
        .route("/api/sprints/page", get(sprints::page))
        .route("/api/sprints/across", get(sprints::across))
        .route("/api/deliverables", get(deliverables::get))
        .route("/api/stages", get(stages::get_projects))
        .route("/api/stages/requirements", get(stages::get_requirements))
        .route("/api/projects", get(projects::get))
        .merge(project_lists::routes().merge(task_page::routes()))
        .route("/api/projects/{name}/departments", get(project_departments))
        .route("/api/coverage", get(departments::get))
        .route("/api/focus", get(focus::get).put(focus::save))
        .merge(reports::routes())
        .merge(settings::routes().merge(action::routes()))
        .merge(outbox::routes().merge(queue::routes()))
        .merge(alerts::routes().merge(tab_hits::routes()))
        .route("/api/shepherd", get(shepherd::get))
        .route("/api/costs", get(costs::get))
        .route("/api/actions", get(feed::get))
        .merge(log_routes())
        .route("/api/events", get(events_stream))
        .layer(middleware::from_fn_with_state(state.clone(), wrote))
        .layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let app = signin::routes()
        .merge(health_routes())
        // The assets are this public repo's code and carry no data, so they load with no cookie;
        // every read of data stays behind sign-in or the widget key.
        .route("/static/{name}", get(static_file))
        .route("/widget.json", get(widget::doc))
        // A literal, not push::REGISTER, so audit's route test reads it.
        .route(
            "/widget/push-register",
            post(push::register).delete(push::register),
        )
        .route("/widget/push-send", post(push::send))
        // Behind the session sign-in, which each handler checks: never the widget key.
        .route("/widget/setup", get(setup::page))
        .merge(api.merge(phone_routes(&state)));
    outer_layers(app, state)
}

/// The layers over every route, innermost first: the viewer refusal, the write guards, the site
/// by Host, the audit log, the asset headers, the request log, compression.
pub(super) fn outer_layers(app: Router<Shared>, state: Shared) -> Router {
    let app = guard_writes(reads_only(app, &state), state.oauth.base());
    hosts::mount(app, &state)
        .layer(middleware::from_fn_with_state(state.clone(), audit::layer))
        .layer(middleware::map_response(assets::headers))
        .layer(middleware::from_fn(reqlog::log))
        .layer(compression())
        .with_state(state)
}

/// Outermost, so every body leaves compressed: Cloudflare compresses off the LAN, and nothing
/// did on it. SSE, images, fonts (woff2 is compressed already) and bodies under 32 bytes go as
/// they are.
pub(super) fn compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new()
        .compress_when(DefaultPredicate::new().and(NotForContentType::const_new("font/")))
}

/// The reads Home draws: its board, the waiting count, what Take all picks answers, the proposals.
fn home_routes() -> Router<Shared> {
    Router::new()
        .route("/api/home", get(home_board))
        .route("/api/home/waiting", get(home_waiting))
        .route("/api/home/picks", get(home_picks))
        .route("/api/home/proposals", get(proposals::list))
}

/// The reads that head the front pages: the Overview's vitals, sections and Directory.
pub(super) fn head_routes() -> Router<Shared> {
    Router::new()
        .route("/api/vitals", get(vitals_board))
        .route("/api/opening", get(cards::opening))
        .route("/api/directory", get(directory))
}
