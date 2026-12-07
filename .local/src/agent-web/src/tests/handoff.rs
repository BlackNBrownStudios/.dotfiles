//! One sign-in on the front site covers every host (`signin::handoff`, `auth::Handoffs`): the
//! negative controls of plan do-we-have-preorp-twinkly-squid P1.

use super::hosts::{app, send, OPS};
use super::*;
use tower::ServiceExt;

const FRONT: &str = "kblab.example";

/// One GET: its status, `Location`, and the session id its `Set-Cookie` sets, if any.
async fn get_session(app: &Router, host: &str, path: &str) -> (StatusCode, String, Option<String>) {
    let req = Request::builder().uri(path).header("host", host);
    let res = app
        .clone()
        .oneshot(req.body(axum::body::Body::empty()).unwrap())
        .await
        .unwrap();
    let loc = res
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let id = res
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|c| c.strip_prefix(&format!("{}=", auth::SESSION_COOKIE)))
        .map(|c| c.split(';').next().unwrap().to_string())
        .filter(|id| !id.is_empty());
    (res.status(), loc, id)
}

/// The signed-in front's handoff to `to`: the `/oauth/handoff?...` path it sends the browser to.
async fn handed(app: &Router, cookie: &str, to: &str) -> (String, String) {
    let path = format!("/handoff?to={to}&next=%2Fwidget%2Fsetup");
    let (code, loc, _) = send(app, "GET", Some(FRONT), &path, &[("cookie", cookie)]).await;
    assert_eq!(code, StatusCode::SEE_OTHER, "{loc}");
    let (origin, query) = loc.split_once("/oauth/handoff?").unwrap();
    (origin.to_string(), format!("/oauth/handoff?{query}"))
}

#[tokio::test]
async fn only_the_front_runs_the_forgejo_flow_and_its_callback_is_the_one_uri() {
    let (app, _) = app();
    let (code, loc, _) = send(&app, "GET", Some(FRONT), "/login", &[]).await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    assert!(
        loc.contains("redirect_uri=https%3A%2F%2Fkblab.example%2Foauth%2Fcallback"),
        "{loc}"
    );
    for host in [OPS, "agents.example:8443", "work.example"] {
        let (code, loc, _) = send(&app, "GET", Some(host), "/login?next=%2Fx", &[]).await;
        assert_eq!(code, StatusCode::SEE_OTHER, "{host}");
        assert!(
            loc.starts_with("https://kblab.example/handoff?to="),
            "{host}: {loc}"
        );
        assert!(
            loc.ends_with("&next=%2Fx") && !loc.contains("redirect_uri"),
            "{host}: {loc}"
        );
    }
}

#[tokio::test]
async fn a_signed_out_host_goes_to_the_fronts_sign_in_which_comes_back() {
    let (app, _) = app();
    let (code, loc, _) = send(&app, "GET", Some(OPS), "/?next=%2Fwidget%2Fsetup", &[]).await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    assert_eq!(
        loc,
        "https://kblab.example/handoff?to=ops&next=%2Fwidget%2Fsetup"
    );
    let path = "/handoff?to=ops&next=%2Fwidget%2Fsetup";
    let (code, _, body) = send(&app, "GET", Some(FRONT), path, &[]).await;
    assert_eq!(code, StatusCode::OK);
    assert!(body.contains("<title>Sign in - kblab</title>"), "{body}");
    let back = "/login?next=%2Fhandoff%3Fto%3Dops%26next%3D%252Fwidget%252Fsetup";
    assert!(body.contains(back), "{body}");
}

#[tokio::test]
async fn a_code_works_once_and_only_on_its_own_site() {
    let (app, cookie) = app();
    let (origin, path) = handed(&app, &cookie, "ops").await;
    assert_eq!(origin, "https://ops.example");
    // Tried on work first: refused, and the try spends it.
    let (code, _, id) = get_session(&app, "work.example", &path).await;
    assert_eq!((code, id), (StatusCode::BAD_REQUEST, None));
    let (code, _, id) = get_session(&app, OPS, &path).await;
    assert_eq!((code, id), (StatusCode::BAD_REQUEST, None), "a spent code");
    // A fresh one sets ops' own session, once.
    let (_, path) = handed(&app, &cookie, "ops").await;
    let (code, loc, id) = get_session(&app, OPS, &path).await;
    assert_eq!(
        (code, loc.as_str()),
        (StatusCode::SEE_OTHER, "/widget/setup")
    );
    let ops = format!("{}={}", auth::SESSION_COOKIE, id.expect("ops session"));
    let (code, ..) = send(&app, "GET", Some(OPS), "/api/agents", &[("cookie", &ops)]).await;
    assert_eq!(code, StatusCode::OK);
    let (code, _, id) = get_session(&app, OPS, &path).await;
    assert_eq!((code, id), (StatusCode::BAD_REQUEST, None), "a reused code");
}

#[tokio::test]
async fn signing_out_on_a_handed_host_signs_the_front_out_too() {
    let (app, cookie) = app();
    let (_, path) = handed(&app, &cookie, "ops").await;
    let ops = format!(
        "{}={}",
        auth::SESSION_COOKIE,
        get_session(&app, OPS, &path).await.2.unwrap()
    );
    let hdrs = [("cookie", ops.as_str()), ("origin", "https://ops.example")];
    let (code, ..) = send(&app, "POST", Some(OPS), "/logout", &hdrs).await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    let (code, ..) = send(
        &app,
        "GET",
        Some(FRONT),
        "/api/agents",
        &[("cookie", &cookie)],
    )
    .await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_front_hands_out_only_to_another_listed_site_and_only_from_itself() {
    let (app, cookie) = app();
    for (host, path) in [
        (FRONT, "/handoff?to=evil"),
        (FRONT, "/handoff?to=kblab"),
        (FRONT, "/handoff?to=https%3A%2F%2Fevil.example"),
        (FRONT, "/handoff"),
        (OPS, "/handoff?to=work"),
    ] {
        let (code, loc, body) = send(&app, "GET", Some(host), path, &[("cookie", &cookie)]).await;
        assert_eq!(code, StatusCode::NOT_FOUND, "{host} {path}");
        assert!(loc.is_empty() && !body.contains("evil"), "{host} {path}");
    }
    // An off-site next never leaves the target host.
    let path = "/handoff?to=ops&next=https%3A%2F%2Fevil.example";
    let (_, loc, _) = send(&app, "GET", Some(FRONT), path, &[("cookie", &cookie)]).await;
    assert!(
        loc.starts_with("https://ops.example/oauth/handoff?code="),
        "{loc}"
    );
    assert!(loc.ends_with("&next=%2F"), "{loc}");
}

#[tokio::test]
async fn with_no_list_there_is_no_front_and_a_host_signs_itself_in() {
    let (bare, _) = phone_routes::app_on(None, "ok", Arc::new(sites::Sites::none()));
    let host = Some("anything.example");
    let (code, ..) = send(&bare, "GET", host, "/handoff?to=ops", &[]).await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    let (code, loc, _) = send(&bare, "GET", host, "/login", &[]).await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    assert!(loc.contains("/login/oauth/authorize"), "{loc}");
}
