//! One sign-in on the front site covers every host (`signin::handoff`, `auth::Handoffs`): the
//! negative controls of plan do-we-have-preorp-twinkly-squid P1.

use super::hosts::{app, send, OPS};
use super::*;
use tower::ServiceExt;

const FRONT: &str = "kblab.example";

/// One GET: its status, `Location`, and the value its `Set-Cookie` gives cookie `name`, if any.
async fn get_cookie(
    app: &Router,
    host: &str,
    path: &str,
    cookie: &str,
    name: &str,
) -> (StatusCode, String, Option<String>) {
    let mut req = Request::builder().uri(path).header("host", host);
    if !cookie.is_empty() {
        req = req.header("cookie", cookie);
    }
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
    let set = res
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|c| c.strip_prefix(&format!("{name}=")))
        .map(|c| c.split(';').next().unwrap().to_string())
        .filter(|v| !v.is_empty());
    (res.status(), loc, set)
}

/// A signed-out visit to `host`: the front path it is sent to, and its nonce as a cookie header.
async fn start(app: &Router, host: &str) -> (String, String) {
    let path = "/login?next=%2Fwidget%2Fsetup";
    let (code, loc, nonce) = get_cookie(app, host, path, "", auth::HANDOFF_COOKIE).await;
    assert_eq!(code, StatusCode::SEE_OTHER, "{loc}");
    let path = loc
        .strip_prefix("https://kblab.example")
        .unwrap()
        .to_string();
    (path, format!("{}={}", auth::HANDOFF_COOKIE, nonce.unwrap()))
}

/// The signed-in front's answer to `start`'s path: the `/oauth/handoff?...` path on the target.
async fn handed(app: &Router, front_cookie: &str, path: &str) -> (String, String) {
    let hdr = [("cookie", front_cookie)];
    let (code, loc, _) = send(app, "GET", Some(FRONT), path, &hdr).await;
    assert_eq!(code, StatusCode::SEE_OTHER, "{loc}");
    let (origin, query) = loc.split_once("/oauth/handoff?").unwrap();
    (origin.to_string(), format!("/oauth/handoff?{query}"))
}

/// The session id a redemption sets, as a cookie header, with its status and `Location`.
async fn redeem(
    app: &Router,
    host: &str,
    path: &str,
    nonce: &str,
) -> (StatusCode, String, Option<String>) {
    let (code, loc, id) = get_cookie(app, host, path, nonce, auth::SESSION_COOKIE).await;
    (
        code,
        loc,
        id.map(|id| format!("{}={id}", auth::SESSION_COOKIE)),
    )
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
        let (code, loc, nonce) =
            get_cookie(&app, host, "/login?next=%2Fx", "", auth::HANDOFF_COOKIE).await;
        assert_eq!(code, StatusCode::SEE_OTHER, "{host}");
        assert!(
            loc.starts_with("https://kblab.example/handoff?to="),
            "{host}: {loc}"
        );
        let nonce = nonce.expect("a nonce cookie");
        assert!(
            loc.ends_with(&format!("&n={nonce}&next=%2Fx")),
            "{host}: {loc}"
        );
        assert!(!loc.contains("redirect_uri"), "{host}: {loc}");
    }
}

#[tokio::test]
async fn a_signed_out_front_shows_its_sign_in_which_comes_back_to_the_handoff() {
    let (app, _) = app();
    let (code, loc, _) = send(&app, "GET", Some(OPS), "/?next=%2Fwidget%2Fsetup", &[]).await;
    assert_eq!(code, StatusCode::SEE_OTHER);
    assert!(
        loc.starts_with("https://kblab.example/handoff?to=ops&n="),
        "{loc}"
    );
    let path = loc.strip_prefix("https://kblab.example").unwrap();
    let (code, _, body) = send(&app, "GET", Some(FRONT), path, &[]).await;
    assert_eq!(code, StatusCode::OK);
    assert!(body.contains("<title>Sign in - kblab</title>"), "{body}");
    assert!(
        body.contains(&format!("/login?next={}", auth::pct_encode(path))),
        "{body}"
    );
}

#[tokio::test]
async fn a_long_next_is_dropped_rather_than_the_whole_handoff() {
    let (app, _) = app();
    let long = format!("/x?{}", "a%26b%3D".repeat(60));
    let path = format!("/login?next={}", auth::pct_encode(&long));
    let (_, loc, _) = send(&app, "GET", Some(OPS), &path, &[]).await;
    assert!(loc.ends_with("&next=%2F"), "{loc}");
    let back = loc.strip_prefix("https://kblab.example").unwrap();
    assert_eq!(auth::next_path(Some(back)), back);
}

#[tokio::test]
async fn a_code_works_once_and_only_on_its_own_site_and_browser() {
    let (app, cookie) = app();
    let (path, nonce) = start(&app, OPS).await;
    let (origin, code_path) = handed(&app, &cookie, &path).await;
    assert_eq!(origin, "https://ops.example");
    let other = format!("{}={}", auth::HANDOFF_COOKIE, "0".repeat(32));
    for (host, n) in [
        ("work.example", nonce.as_str()),
        (OPS, other.as_str()),
        (OPS, nonce.as_str()),
    ] {
        let (code, _, id) = redeem(&app, host, &code_path, n).await;
        assert_eq!(
            (code, id),
            (StatusCode::BAD_REQUEST, None),
            "{host} {n}: spent by the first try"
        );
    }
    let (path, nonce) = start(&app, OPS).await;
    let (_, code_path) = handed(&app, &cookie, &path).await;
    let (code, loc, id) = redeem(&app, OPS, &code_path, &nonce).await;
    assert_eq!(
        (code, loc.as_str()),
        (StatusCode::SEE_OTHER, "/widget/setup")
    );
    let (code, ..) = send(
        &app,
        "GET",
        Some(OPS),
        "/api/agents",
        &[("cookie", &id.unwrap())],
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    let (code, _, id) = redeem(&app, OPS, &code_path, &nonce).await;
    assert_eq!((code, id), (StatusCode::BAD_REQUEST, None), "a reused code");
}

#[tokio::test]
async fn a_browser_that_keeps_no_cookie_gets_a_page_not_a_loop() {
    let (app, cookie) = app();
    let (path, _) = start(&app, OPS).await;
    let (_, code_path) = handed(&app, &cookie, &path).await;
    let (code, _, body) = send(&app, "GET", Some(OPS), &code_path, &[]).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(
        body.contains("did not keep this site's sign-in cookie"),
        "{body}"
    );
}

#[tokio::test]
async fn signing_out_on_a_handed_host_signs_the_front_out_too() {
    let (app, cookie) = app();
    let (path, nonce) = start(&app, OPS).await;
    let (_, code_path) = handed(&app, &cookie, &path).await;
    let ops = redeem(&app, OPS, &code_path, &nonce).await.2.unwrap();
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
    let n = "0".repeat(32);
    for (host, path) in [
        (FRONT, format!("/handoff?to=evil&n={n}")),
        (FRONT, format!("/handoff?to=kblab&n={n}")),
        (
            FRONT,
            format!("/handoff?to=https%3A%2F%2Fevil.example&n={n}"),
        ),
        (FRONT, "/handoff?to=ops".to_string()),
        (FRONT, "/handoff?to=ops&n=short".to_string()),
        (OPS, format!("/handoff?to=work&n={n}")),
        ("unlisted.example", format!("/handoff?to=ops&n={n}")),
        ("unlisted.example", "/oauth/handoff?code=x".to_string()),
    ] {
        let (code, loc, body) = send(&app, "GET", Some(host), &path, &[("cookie", &cookie)]).await;
        assert_eq!(code, StatusCode::NOT_FOUND, "{host} {path}");
        assert!(loc.is_empty() && !body.contains("evil"), "{host} {path}");
    }
    // An off-site next never leaves the target host.
    let path = format!("/handoff?to=ops&n={n}&next=https%3A%2F%2Fevil.example");
    let (_, loc, _) = send(&app, "GET", Some(FRONT), &path, &[("cookie", &cookie)]).await;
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
