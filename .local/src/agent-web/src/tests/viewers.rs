//! `AGENT_WEB_VIEWERS` (hc-1046): a read-only sign-in, refused on every write by `reads_only`.

use super::phone_routes::{call, stubs};
use super::*;

/// AGENT_WEB_VIEWERS: a viewer session reads, signs out and may use the key form, and every
/// other write on any route is a 403; a full session's same write still goes through. The role
/// comes from the lists on each request (`OAuth::for_test`: carol views), not from the session,
/// and a session whose login is on neither list is signed out.
#[tokio::test]
async fn a_viewer_session_reads_and_every_write_it_sends_is_refused() {
    let sessions =
        auth::Sessions::at(stubs().join(format!("sessions-{}", auth::random_hex(6).unwrap())));
    let as_cookie = |id: String| format!("{}={id}", auth::SESSION_COOKIE);
    let viewer = as_cookie(sessions.create("carol").unwrap());
    let full = as_cookie(sessions.create("kblack0610").unwrap());
    let dropped = as_cookie(sessions.create("mallory").unwrap());
    let phone = phone::Config::new(None, &stubs().join("ok").to_string_lossy());
    let app = router(Arc::new(state(
        sessions,
        Arc::new(sites::Sites::none()),
        phone,
    )));
    let body = r#"{"text":"x"}"#;

    let (code, _) = call(&app, "GET", "/api/phone", &[("cookie", &viewer)], None, "").await;
    assert_eq!(code, StatusCode::OK, "a viewer's GET");
    let (code, _) = call(&app, "GET", "/api/phone", &[("cookie", &dropped)], None, "").await;
    assert_eq!(code, StatusCode::UNAUTHORIZED, "a login on neither list");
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
    let (_, out) = call(&app, "POST", "/login/key", &own, None, "key=x").await;
    assert!(
        !out.contains("read-only"),
        "a viewer may sign in with the key: {out}"
    );
    let (code, _) = call(&app, "POST", "/logout", &own, None, "").await;
    assert_eq!(code, StatusCode::SEE_OTHER, "a viewer signs out");

    let own = [("cookie", full.as_str()), ("origin", BASE)];
    let (code, out) = call(&app, "POST", "/api/phone/add", &own, None, body).await;
    assert_eq!(code, StatusCode::OK, "a full session's POST: {out}");
}
