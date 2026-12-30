//! The search picker's preview layout, the one panel-lib.sh gives every panel: it opens in the
//! layout ctrl-/ last left it in (the state file panel-lib.sh reads and writes for the panel
//! `sessions`), else `$PANEL_LAYOUT`, else stacked; ctrl-/ steps stacked -> side -> hidden.

use std::path::PathBuf;

const PANEL: &str = "sessions";
/// panel-lib.sh's PANEL_SCROLL_BINDS.
const SCROLL: &str = "ctrl-d:preview-half-page-down,ctrl-u:preview-half-page-up,page-down:preview-page-down,page-up:preview-page-up";

fn file() -> PathBuf {
    let state = match crate::var("XDG_STATE_HOME") {
        s if s.is_empty() => agent_core::session::home().join(".local/state"),
        s => PathBuf::from(s),
    };
    state.join(format!("panels/{PANEL}.layout"))
}

/// The --preview-window value for a layout; hidden keeps stacked's shape to come back in.
fn spec(layout: &str) -> Option<&'static str> {
    match layout {
        "stacked" => Some("down,60%,border-top,wrap"),
        "side" => Some("right,65%,border-left,wrap"),
        "hidden" => Some("down,60%,border-top,wrap,hidden"),
        _ => None,
    }
}

/// The fzf arguments: the opening window, the ctrl-/ bind (`<me> _layout-next`) and the scroll keys.
pub(crate) fn args(me_q: &str) -> Vec<String> {
    let saved = std::fs::read_to_string(file()).unwrap_or_default();
    let first = [saved.trim().to_string(), crate::var("PANEL_LAYOUT")]
        .into_iter()
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| "stacked".into());
    let Some(window) = spec(&first) else {
        eprintln!(
            "sessions: unknown layout: {first} (stacked, side or hidden; saved in {}?)",
            file().display()
        );
        return Vec::new();
    };
    vec![
        format!("--preview-window={window}"),
        format!("--bind=ctrl-/:transform({me_q} _layout-next)"),
        format!("--bind={SCROLL}"),
    ]
}

/// The step after the one fzf is on, read from the preview geometry fzf exports: no columns is
/// hidden, a preview under three quarters of fzf's width is side.
fn next(preview_cols: u64, cols: u64) -> &'static str {
    if preview_cols == 0 {
        "stacked"
    } else if preview_cols * 4 < cols * 3 {
        "hidden"
    } else {
        "side"
    }
}

/// ctrl-/'s transform: save the next layout and print it as an fzf action.
pub(crate) fn next_cmd() -> i32 {
    let num = |k: &str| crate::var(k).trim().parse().unwrap_or(0);
    let step = next(num("FZF_PREVIEW_COLUMNS"), num("FZF_COLUMNS"));
    let f = file();
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&f, format!("{step}\n"));
    println!("change-preview-window({})", spec(step).unwrap_or_default());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stacked_side_hidden() {
        assert_eq!(next(100, 100), "side");
        assert_eq!(next(60, 100), "hidden");
        assert_eq!(next(0, 100), "stacked");
        assert!(spec("bogus").is_none());
    }
}
