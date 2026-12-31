//! `/widget/setup`: hands a phone the widget key with no adb and no typing. Behind the session
//! sign-in, never the widget key: an "Add to Tilecast" link (`tilecast://add?url=<base>/widget.json
//! &auth=bearer&key=<key>`) and the same link as a QR for setting up from a computer, then one link
//! per `WIDGETS` view, its `?cards=` in the URL. It never writes the key: home-config's ansible
//! gives every host that can serve this page the same one. The key is only ever in this page's body.

use std::fmt::Write;
use std::path::Path;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use qrcodegen::{QrCode, QrCodeEcc};

use crate::{auth, Shared};

const PAGE: &str = include_str!("setup.html");
pub(crate) const PATH: &str = "/widget/setup";

/// The one-view widgets the page offers beside the every-card one: a name and the card ids its
/// `?cards=` lists (`hub_core::cards::ORDER`), drawn in that order (`cards::pick`). A new view is a
/// row here; a new domain is a card in `hub_core::cards` first.
const WIDGETS: &[(&str, &str)] = &[
    // The top bar's work pod, left to right (.config/noctalia/config.toml).
    ("Chain", "inbox,needs,board,queue,sessions,ci,done"),
    ("Bar", "bar"),
    ("Flow", "flow,board"),
    ("Ops", "red,ci,alerts,health"),
    ("Trader", "trader"),
];

/// A viewer (`AGENT_WEB_VIEWERS`) gets a 403: the page shows the widget key, which opens the push
/// routes' writes.
pub async fn page(State(s): State<Shared>, headers: HeaderMap) -> Response {
    let role = crate::session(&s, &headers).map(|(_, role)| role);
    if role == Some(auth::Role::Viewer) {
        return (StatusCode::FORBIDDEN, "this sign-in is read-only").into_response();
    }
    show(role.is_some(), s.oauth.base(), &auth::widget_token_path())
}

/// A signed-out visit goes to `/`, the sign-in page with the Forgejo button and the key form,
/// with `?next=` this page, so either sign-in comes back here.
fn to_sign_in() -> Response {
    let to = format!("/?next={}", auth::pct_encode(PATH));
    (StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response()
}

fn show(signed_in: bool, base: &str, key_file: &Path) -> Response {
    if !signed_in {
        return to_sign_in();
    }
    let body = match auth::read_token(key_file) {
        Some(key) => {
            let link = add_link(base, &key, "");
            let qr = match qr_svg(&link) {
                Some(svg) => format!(
                    r#"{svg}<p class="cap">Setting up from a computer? Scan this with the phone.</p>"#
                ),
                None => r#"<p class="err">The link is too long for a QR code.</p>"#.into(),
            };
            let mut views = String::new();
            for (name, cards) in WIDGETS {
                let _ = write!(
                    views,
                    r#"<a class="btn" href="{}">Add {name} widget</a>"#,
                    escape(&add_link(base, &key, cards))
                );
            }
            format!(
                r#"<a class="btn" href="{}">Add to Tilecast</a>{qr}<p class="cap">Or one widget per view:</p>{views}"#,
                escape(&link)
            )
        }
        None => r#"<p class="err">This server has no widget key. home-config sets it: docs/credentials.md, agent-web widget key.</p>"#.into(),
    };
    let page = crate::assets::card_page(PAGE).replacen("{{body}}", &body, 1);
    ([crate::widget::NO_STORE], Html(page)).into_response()
}

/// The link the Tilecast app's `tilecast://add` handler reads, for the cards `cards` lists (every
/// card when empty).
fn add_link(base: &str, key: &str, cards: &str) -> String {
    let url = match cards {
        "" => format!("{base}/widget.json"),
        c => format!("{base}/widget.json?cards={c}"),
    };
    format!(
        "tilecast://add?url={}&auth=bearer&key={}",
        auth::pct_encode(&url),
        auth::pct_encode(key)
    )
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `text` as an inline SVG QR code, with the standard 4-module quiet zone; None when it is too
/// long for one.
fn qr_svg(text: &str) -> Option<String> {
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    const QUIET: i32 = 4;
    let side = qr.size() + 2 * QUIET;
    let mut d = String::new();
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                let _ = write!(d, "M{},{}h1v1h-1z", x + QUIET, y + QUIET);
            }
        }
    }
    Some(format!(
        r##"<svg class="qr" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}" shape-rendering="crispEdges" role="img" aria-label="QR code of the Add to Tilecast link"><rect width="{side}" height="{side}" fill="#fff"/><path d="{d}" fill="#000"/></svg>"##
    ))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const BASE: &str = "https://agents.example";

    fn temp_dir() -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("agent-web-setup-{}", auth::random_hex(6).unwrap()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn location(r: &Response) -> Option<&str> {
        r.headers().get(header::LOCATION)?.to_str().ok()
    }

    async fn body(r: Response) -> String {
        let b = axum::body::to_bytes(r.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(b.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn a_signed_out_visit_goes_to_sign_in() {
        let dir = temp_dir();
        let file = dir.join("widget.token");
        let r = show(false, BASE, &file);
        assert_eq!(r.status(), StatusCode::SEE_OTHER);
        assert_eq!(location(&r), Some("/?next=%2Fwidget%2Fsetup"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn a_signed_in_page_carries_the_add_link_with_the_key_and_its_qr() {
        let dir = temp_dir();
        let file = dir.join("widget.token");
        std::fs::write(&file, "k3y+/\n").unwrap();
        let r = show(true, BASE, &file);
        assert_eq!(r.status(), StatusCode::OK);
        let html = body(r).await;
        assert!(html.contains(
            "widget.json%3Fcards%3Dbar&amp;auth=bearer&amp;key=k3y%2B%2F\">Add Bar widget</a>"
        ));
        assert!(html.contains(
            r#"href="tilecast://add?url=https%3A%2F%2Fagents.example%2Fwidget.json&amp;auth=bearer&amp;key=k3y%2B%2F""#
        ));
        assert!(html.contains(r#"<svg class="qr""#));
        assert!(html.contains(
            r#"href="tilecast://add?url=https%3A%2F%2Fagents.example%2Fwidget.json%3Fcards%3Dflow%2Cboard&amp;auth=bearer&amp;key=k3y%2B%2F">Add Flow widget</a>"#
        ));
        assert!(!html.contains("{{"));
        // Negative control: with no key file the page has no link and says so.
        std::fs::remove_file(&file).unwrap();
        let html = body(show(true, BASE, &file)).await;
        assert!(!html.contains("tilecast://") && !html.contains("<svg"));
        assert!(html.contains("This server has no widget key"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_widget_view_names_cards_that_exist() {
        for (name, cards) in WIDGETS {
            for c in cards.split(',') {
                let id = hub_core::cards::id(c);
                assert!(hub_core::cards::ORDER.contains(&id), "{name}: no card {c}");
            }
        }
    }

    /// The Chain view is the bar's pod, so the bar figures it lists keep the bar's order.
    #[test]
    fn the_chain_view_keeps_the_bars_order() {
        let order = hub_core::cards::ORDER;
        let bar = order.iter().position(|c| *c == "trader").unwrap();
        let (_, cards) = WIDGETS.iter().find(|(name, _)| *name == "Chain").unwrap();
        let at: Vec<_> = cards
            .split(',')
            .filter_map(|c| {
                order[..bar]
                    .iter()
                    .position(|o| *o == hub_core::cards::id(c))
            })
            .collect();
        assert!(at.len() > 1 && at.is_sorted(), "{cards}");
    }
}
