//! The end of a GitHub rate limit the wrapper has marked, for a caller whose `gh` a timeout cut.

use super::{calls_dir_of, now};
use std::path::Path;

/// The epoch the furthest GitHub rate limit the wrapper has marked ends at, None when none stands: an App bucket's
/// `app-spent-*` reset, or the user's core bucket in `budget` read at 0. A caller whose `gh` was cut by a timeout
/// (exit 124, no word) names it, since the wrapper that waited on it could not (ar-13251).
pub fn limited_until() -> Option<i64> {
    let home = fleet_base::var("HOME");
    limited_until_in(&calls_dir_of(&home), now())
}

fn limited_until_in(dir: &Path, t: i64) -> Option<i64> {
    let first = |p: &Path| -> Vec<String> {
        let text = std::fs::read_to_string(p).unwrap_or_default();
        text.lines()
            .next()
            .unwrap_or("")
            .split_whitespace()
            .map(String::from)
            .collect()
    };
    let mut resets = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with("app-spent-") {
            resets.extend(crate::count(&crate::nth(&first(&e.path()), 0)));
        }
    }
    let user = first(&dir.join("budget"));
    if crate::nth(&user, 0) == "0" {
        resets.extend(crate::count(&crate::nth(&user, 1)));
    }
    resets.into_iter().filter(|r| *r > t).max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_until_is_the_furthest_reset_still_ahead_of_an_app_mark_or_an_empty_user_budget() {
        let d = std::env::temp_dir().join(format!("gh-wrap-limited-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(limited_until_in(&d, 100), None);
        std::fs::write(d.join("app-spent-o-core"), "500 240\n").unwrap();
        std::fs::write(d.join("app-spent-o-graphql"), "50\n").unwrap();
        std::fs::write(d.join("budget"), "0 700 90\n").unwrap();
        assert_eq!(limited_until_in(&d, 100), Some(700));
        std::fs::write(d.join("budget"), "12 900 90\n").unwrap();
        assert_eq!(limited_until_in(&d, 100), Some(500));
        assert_eq!(limited_until_in(&d, 600), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
