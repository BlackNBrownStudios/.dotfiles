//! `/api/transcript` for an ended session: its page comes from this disk when the file is here, else
//! from the host the registry names, through the stub `fleet-host-run` (`phone_routes::stubs`), and
//! a missing file is never a 500 (ar-11217).

use super::phone_routes::stubs;
use super::*;

/// The answer for the transcript at `path` that `host` wrote.
async fn answer(path: &Path, host: Option<&str>, before: Option<u64>) -> (StatusCode, String) {
    stubs();
    let at = session_table::Recorded {
        path: path.to_path_buf(),
        host: host.map(String::from),
    };
    let q = PageQuery {
        t: "s".into(),
        before,
        after: None,
        limit: Some(5),
    };
    let res = page_of(at, &q).await.into_response();
    let code = res.status();
    let body = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (code, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn a_transcript_on_another_host_is_paged_there() {
    let gone = Path::new("/nonexistent/s.jsonl");
    for (before, asked) in [
        (None, "hub transcript /nonexistent/s.jsonl --limit 5"),
        (
            Some(9),
            "hub transcript /nonexistent/s.jsonl --before 9 --limit 5",
        ),
    ] {
        let (code, body) = answer(gone, Some("peer"), before).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["asked"], asked, "the host's own answer is the body");
    }
}

#[tokio::test]
async fn a_purged_transcript_is_a_404_and_a_host_that_cannot_answer_a_502_naming_it() {
    let gone = Path::new("/nonexistent/s.jsonl");
    for host in [None, Some("purged")] {
        let (code, body) = answer(gone, host, None).await;
        assert_eq!(code, StatusCode::NOT_FOUND, "{host:?}: {body}");
        assert!(body.contains("purged"), "{body}");
    }
    for host in ["down", "older"] {
        let (code, body) = answer(gone, Some(host), None).await;
        assert_eq!(code, StatusCode::BAD_GATEWAY, "{host}: {body}");
        assert!(body.contains(host) && body.lines().count() == 1, "{body}");
    }
}

#[tokio::test]
async fn a_transcript_on_this_disk_asks_no_host() {
    let file = stubs().join("local.jsonl");
    std::fs::write(
        &file,
        "{\"type\":\"user\",\"message\":{\"content\":\"hello\"}}\n",
    )
    .unwrap();
    // `peer` would answer with its own body, `down` with a 502.
    for host in ["peer", "down"] {
        let (code, body) = answer(&file, Some(host), None).await;
        assert_eq!(code, StatusCode::OK, "{host}: {body}");
        assert!(body.contains("hello") && !body.contains("asked"), "{body}");
    }
}
