//! The Daily tab: one note through `hub_core::focus` (the same reader as the hub TUI's Daily
//! tab), today's daily note by default. The page sends a link target (`daily:2026-11-04`,
//! `outbox`, `status/inbox`), never a path: `notes show` resolves it and refuses anything
//! outside the notes, so this handler never touches the filesystem itself. `PUT /api/focus
//! {t, base, text}` saves an edit through `notes put --base` (`cli.rs`): the CLI writes only when
//! the note's hash is still the one the page read, else the page gets 409 and the note as it is
//! now. Writing to the outbox is Daily's outbox view's (`outbox.rs`); `notes put` refuses it.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use hub_core::focus::{self, View};
use hub_core::session_actions::System;
use serde::Deserialize;

use crate::{bad, cli, ApiResult};

/// The longest target a page may ask for; a wikilink target is a short vault-relative name.
const MAX_TARGET: usize = 300;
/// The largest note the page may save; the biggest notes in the vault are a few hundred KB.
const MAX_NOTE: usize = 1024 * 1024;

#[derive(Deserialize)]
pub struct Q {
    #[serde(default)]
    t: String,
}

/// The target as `notes show` takes it: blank is today, and a control character never reaches
/// the CLI.
fn target(t: &str) -> Result<String, &'static str> {
    let t = t.trim();
    if t.len() > MAX_TARGET || t.chars().any(char::is_control) {
        return Err("not a note name");
    }
    Ok(if t.is_empty() {
        "daily".into()
    } else {
        t.into()
    })
}

/// Read each time, not kept: this is the editor's base (`notes put --base`), and a kept note older
/// than the page's own save would merge back as a deletion. One `notes show`, tens of ms.
pub async fn get(Query(q): Query<Q>) -> ApiResult<Json<View>> {
    let t = target(&q.t).map_err(|e| bad(StatusCode::BAD_REQUEST, e))?;
    tokio::task::spawn_blocking(move || focus::read(&System, &t))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    #[serde(default)]
    t: String,
    base: String,
    text: String,
}

/// What a save asks the CLI for, or why it is refused before it gets there.
fn put_args(e: &Edit) -> Result<(Vec<String>, String), &'static str> {
    let t = target(&e.t)?;
    if !cli::is_base(&e.base) {
        return Err("base is the hash the page last read");
    }
    let text = cli::plain_text(&e.text, MAX_NOTE).ok_or("a note is plain text, under 1 MB")?;
    let argv = ["notes", "put", "--base", &e.base, "--", &t]
        .map(String::from)
        .to_vec();
    Ok((argv, text))
}

pub async fn save(Json(e): Json<Edit>) -> Response {
    let (argv, text) = match put_args(&e) {
        Ok(a) => a,
        Err(m) => return bad(StatusCode::BAD_REQUEST, m).into_response(),
    };
    match tokio::task::spawn_blocking(move || {
        // The note as written or as it is now, with its briefing and places like a read.
        cli::put(&argv, &text, |j| focus::view_of(&System, j))
    })
    .await
    {
        Ok(o) => cli::respond(o),
        Err(e) => bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_target_is_today_and_a_strange_one_never_reaches_the_cli() {
        assert_eq!(target("").unwrap(), "daily");
        assert_eq!(target(" outbox ").unwrap(), "outbox");
        assert!(target("a\nb").is_err());
        assert!(target(&"x".repeat(MAX_TARGET + 1)).is_err());
    }

    #[test]
    fn a_save_reaches_the_cli_as_argv_with_the_text_apart() {
        let e = |t: &str, base: &str, text: &str| Edit {
            t: t.into(),
            base: base.into(),
            text: text.into(),
        };
        let (args, text) = put_args(&e("", "00ff", "# Thu\r\n- [x] a\n")).unwrap();
        assert_eq!(args, ["notes", "put", "--base", "00ff", "--", "daily"]);
        assert_eq!(text, "# Thu\n- [x] a\n");
        // A target that starts with a dash is still the target, after `--`.
        assert_eq!(put_args(&e("-rf", "1", "")).unwrap().0[5], "-rf");
        assert!(put_args(&e("a\nb", "1", "x")).is_err());
        assert!(put_args(&e("daily", "", "x")).is_err());
        assert!(put_args(&e("daily", "--x", "x")).is_err());
        assert!(put_args(&e("daily", "1", "\u{1b}[2J")).is_err());
        assert!(put_args(&e("daily", "1", &"x".repeat(MAX_NOTE + 1))).is_err());
    }
}
