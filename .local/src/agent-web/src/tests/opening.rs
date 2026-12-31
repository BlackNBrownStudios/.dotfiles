use super::*;
use tower::ServiceExt;

#[tokio::test]
async fn the_opening_route_rejects_unknown_sites_and_the_old_overview_is_gone() {
    let (app, cookie) = phone_routes::app(None, "ok");
    for (path, expected) in [
        ("/api/overview", StatusCode::NOT_FOUND),
        ("/api/opening?site=unknown", StatusCode::BAD_REQUEST),
        ("/api/opening?site=work", StatusCode::BAD_REQUEST),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header("cookie", &cookie)
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{path}");
    }
}
