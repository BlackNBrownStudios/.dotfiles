//! The opened project's Changelog tab: which version it shows, the keys that step it, its lines.

use super::*;

pub(crate) const CHANGELOG: &str = "changelog";

impl ProjView {
    /// Ask for one version's changelog (None is the newest): read when the tab next shows.
    pub fn show_changelog(&mut self, tag: Option<String>) {
        self.cl_tag = tag;
        self.cl = PaneRead::default();
    }

    /// `[` and `]` on a tab that has them: the open department chip, or the changelog's version
    /// (`[` is older). False on every other tab and key.
    pub(super) fn bracket(&mut self, k: KeyCode) -> bool {
        let KeyCode::Char(c @ ('[' | ']')) = k else {
            return false;
        };
        match self.inner {
            layout::DEPT_TAB => self.step_dept(c == '['),
            CHANGELOG => self.step_changelog(c == '['),
            _ => return false,
        }
        true
    }

    fn step_changelog(&mut self, older: bool) {
        if let Some(tag) = self.cl.neighbour(if older { 1 } else { -1 }) {
            self.show_changelog(Some(tag));
        } else if matches!(self.cl.read, Some(Err(_))) {
            // A refused version has no place in the picker: back to the newest.
            self.show_changelog(None);
        }
    }
}

/// The lines of a tab with a read of its own, which never waits for the page's: a department's
/// coverage, or the changelog. None on every other tab.
pub(super) fn own_read(
    pv: &ProjView,
    cov: Option<&Coverage>,
    key: &str,
    p: Palette,
    w: usize,
) -> Option<Vec<Line<'static>>> {
    if let Some(id) = pv.dept() {
        return Some(crate::coveragetab::dept(cov, key, id, p, w));
    }
    (pv.inner == CHANGELOG).then(|| crate::releases::changelog_lines(pv.cl.read.as_ref(), p, w))
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    fn a_changelog(tag: &str, tags: &[&str], text: &str) -> Changelog {
        Changelog {
            project: "garden".into(),
            tag: tag.into(),
            source: "board rows".into(),
            tag_range: tag.into(),
            changelog_md: text.into(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..Default::default()
        }
    }

    /// The Changelog tab draws without the page's read: reading, the version with its place, an empty
    /// project and a refused read each say so.
    #[test]
    fn the_changelog_tab_draws_its_version_or_says_why_not() {
        let pr = fixture();
        let mut pv = ProjView {
            inner: CHANGELOG,
            ..Default::default()
        };
        let shows = |pv: &ProjView, want: &str| {
            let t = draw(&pr.cards[0], None, pv).join("\n");
            assert!(t.contains(want), "{want:?} in:\n{t}");
            assert!(!t.contains("reading the page"), "{t}");
        };
        shows(&pv, "reading...");
        pv.cl.read = Some(Ok(a_changelog(
            "v0.2.0",
            &["v0.2.0", "v0.1.0"],
            "- a gate (#3)",
        )));
        shows(&pv, "v0.2.0 (v0.2.0, from board rows, 1 of 2)");
        shows(&pv, "- a gate (#3)");
        let none = "release-state: garden has no release tags and no shipped board version";
        pv.cl.read = Some(Err(none.into()));
        shows(&pv, none);
    }

    /// A refused version has no neighbours, so either key goes back to the newest.
    #[test]
    fn a_refused_version_steps_back_to_the_newest() {
        for c in ['[', ']'] {
            let mut pv = ProjView {
                inner: CHANGELOG,
                cl_tag: Some("v0.1.0".into()),
                ..Default::default()
            };
            pv.cl.read = Some(Err("release-state: gone".into()));
            let mut tv = TaskView::default();
            let k = KeyEvent::from(KeyCode::Char(c));
            assert!(pv.page_key(&mut tv, k, None, None, 10));
            assert_eq!(pv.cl_tag, None, "{c}");
            assert!(pv.cl.read.is_none(), "{c}: read again");
        }
    }
}
