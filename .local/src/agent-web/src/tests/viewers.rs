//! `AGENT_WEB_VIEWERS` (hc-1046): a read-only sign-in, refused on every write by `reads_only`.

use super::phone_routes::{call, stubs};
use super::*;

/// AGENT_WEB_VIEWERS: a viewer session reads and signs out, and every write on any route is a
/// 403; a full session's same write still goes through.
#[tokio::test]
async fn a_viewer_session_reads_and_every_write_it_sends_is_refused() {
    let sessions =
        auth::Sessions::at(stubs().join(format!("sessions-{}", auth::random_hex(6).unwrap())));
    let as_cookie = |id: String| format!("{}={id}", auth::SESSION_COOKIE);
    let viewer = as_cookie(sessions.create("carol", auth::Role::Viewer).unwrap());
    let full = as_cookie(sessions.create("kblack0610", auth::Role::Full).unwrap());
    let phone = phone::Config::new(None, &stubs().join("ok").to_string_lossy());
    let app = router(Arc::new(state(
        sessions,
        Arc::new(sites::Sites::none()),
        phone,
    )));
    let body = r#"{"text":"x"}"#;

    let (code, _) = call(&app, "GET", "/api/phone", &[("cookie", &viewer)], None, "").await;
    assert_eq!(code, StatusCode::OK, "a viewer's GET");
    let own = [("cookie", viewer.as_str()), ("origin", BASE)];
    for (method, path) in [
        ("POST", "/api/phone/add"),
        ("POST", "/api/send"),
        ("POST", "/api/projects/prio"),
        ("PUT", "/api/focus"),
        ("DELETE", "/widget/push-register"),
    ] {
        let (code, _) = call(&app, method, path, &own, None, body).await;
        assert_eq!(code, StatusCode::FORBIDDEN, "a viewer's {method} {path}");
    }
    // The setup page shows the widget key, which writes to the push routes.
    let (code, page) = call(&app, "GET", "/widget/setup", &own, None, "").await;
    assert_eq!(
        code,
        StatusCode::FORBIDDEN,
        "a viewer's widget setup: {page}"
    );
    let (code, _) = call(&app, "POST", "/logout", &own, None, "").await;
    assert_eq!(code, StatusCode::SEE_OTHER, "a viewer signs out");

    let own = [("cookie", full.as_str()), ("origin", BASE)];
    let (code, out) = call(&app, "POST", "/api/phone/add", &own, None, body).await;
    assert_eq!(code, StatusCode::OK, "a full session's POST: {out}");
}
