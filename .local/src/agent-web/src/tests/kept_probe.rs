//! The deploy check's requests (`cache::KEPT_UA`) are answered from the kept reads alone.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One request through `wrote` to a route that outdates a kept read and asks it, with `ua`: how
/// many refreshes it started once they have run.
async fn refreshes(ua: &str) -> usize {
    use tower::ServiceExt;
    let c: Arc<cache::ReadCache<u32, 60>> = Arc::new(cache::ReadCache::new("probe"));
    c.get((), async { Ok::<u32, String>(1) }).await.unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let (rc, rr) = (c.clone(), reads.clone());
    let app = Router::new()
        .route(
            "/r",
            get(move || {
                let (c, reads) = (rc.clone(), rr.clone());
                async move {
                    c.outdate();
                    let read = async move {
                        reads.fetch_add(1, Ordering::SeqCst);
                        Ok::<u32, String>(2)
                    };
                    c.get((), read).await.unwrap().to_string()
                }
            }),
        )
        .layer(middleware::from_fn_with_state(shared(), wrote));
    let req = Request::builder()
        .uri("/r")
        .header(header::USER_AGENT, ua)
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    // Let a refresh the request spawned run to its end.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    reads.load(Ordering::SeqCst)
}

/// A state for `wrote` alone: no session file is written.
fn shared() -> Shared {
    let dir = std::env::temp_dir().join(format!("agent-web-kept-probe-{}", std::process::id()));
    Arc::new(state(
        auth::Sessions::at(dir.join("sessions")),
        Arc::new(sites::Sites::none()),
        phone::Config::new(None, ""),
    ))
}

#[tokio::test]
async fn a_request_from_the_deploy_check_starts_no_refresh() {
    let shot = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/agent-web-shot"),
    )
    .expect("agent-web-shot is read from .local/bin beside this crate");
    let ua = shot
        .lines()
        .find_map(|l| l.strip_prefix("KEPT_UA = \""))
        .and_then(|l| l.strip_suffix('"'))
        .expect("agent-web-shot sets KEPT_UA");
    assert!(
        ua.contains(cache::KEPT_UA),
        "agent-web-shot --kept sends {ua}"
    );
    assert_eq!(
        refreshes(ua).await,
        0,
        "the deploy check's request is answered as kept"
    );
    assert_eq!(
        refreshes("Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0").await,
        1,
        "a page's request refreshes the stale read"
    );
}
