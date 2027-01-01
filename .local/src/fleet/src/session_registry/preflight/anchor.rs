//! The anchor (`<anchors store>/<project>.md`, the project's front door) as turn 1 carries it.
//! Its `## Decisions log`, append-only and newest first, is never injected: one pointer line
//! stands in for it, since past Claude Code's ~10 KB hook-output cap the model gets a 2 KB
//! preview. A `## Blockers` section holding only a `_(none ...)_` placeholder says nothing and
//! is left out, as are the `<!-- AUTO:START/END` marker comments, which are for the file's
//! editors. Read-only: anchor writes belong to `sessions anchor` (`super::super::anchor`).

use std::path::Path;

/// The H2 sections whose title `keep` accepts, rendered; nothing for a missing anchor.
pub(super) fn render(anchor: &Path, keep: impl Fn(&str) -> bool) -> String {
    let Ok(text) = std::fs::read_to_string(anchor) else {
        return String::new();
    };
    let mut r = Render {
        out: String::new(),
        held: String::new(),
        real: false,
        log: None,
        blockers: false,
        path: anchor.display().to_string(),
    };
    let mut on = keep("");
    for line in text.lines() {
        if line.starts_with("<!-- AUTO:START") || line.starts_with("<!-- AUTO:END") {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ") {
            r.close();
            on = keep(title);
            if on && title.starts_with("Decisions log") {
                r.log = Some(0);
                continue;
            }
            r.blockers = on && title.starts_with("Blockers");
        }
        r.line(line, on);
    }
    r.close();
    r.out
}

/// The anchor less the sections a preflight places itself, or never shows.
pub(super) fn facts(anchor: &Path) -> String {
    render(anchor, |t| {
        !(t == "Active plans" || t.starts_with("Active plans (") || t == "Lab" || t == "Links")
    })
}

/// The anchor's `Active plans` sections alone.
pub(super) fn plans(anchor: &Path) -> String {
    render(anchor, |t| t.starts_with("Active plans"))
}

struct Render {
    out: String,
    /// A Blockers section, held back until it shows a real line.
    held: String,
    real: bool,
    /// The entries counted in a Decisions log being skipped.
    log: Option<usize>,
    blockers: bool,
    path: String,
}

impl Render {
    fn line(&mut self, line: &str, on: bool) {
        if let Some(n) = self.log.as_mut() {
            // Entries are the top-level dated bullets `sessions anchor --rotate` rotates on.
            *n += usize::from(line.starts_with("- **"));
        } else if on && self.blockers {
            self.held.push_str(line);
            self.held.push('\n');
            self.real |= !line.starts_with("## ") && !line.trim().is_empty() && !placeholder(line);
        } else if on {
            self.out.push_str(line);
            self.out.push('\n');
        }
    }

    /// End the section in hand: the log's pointer line, or a Blockers section that said something.
    fn close(&mut self) {
        if let Some(n) = self.log.take() {
            let noun = if n == 1 { "entry" } else { "entries" };
            self.out.push_str(&format!(
                "## Decisions log: {n} {noun}, newest first, not injected - read {}\n\n",
                self.path
            ));
        }
        if self.blockers && self.real {
            self.out.push_str(&self.held);
        }
        self.blockers = false;
        self.held.clear();
        self.real = false;
    }
}

/// A `- _(none ...)_` bullet.
fn placeholder(line: &str) -> bool {
    let rest = line.trim_end();
    let Some(rest) = rest
        .strip_prefix("- _(none")
        .or_else(|| rest.strip_prefix("* _(none"))
    else {
        return false;
    };
    rest.ends_with(")_") && !rest[..rest.len() - 2].contains(')')
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    const ANCHOR: &str = "# demo - anchor\n\n<!-- AUTO:START -->\n## Key facts\n- repo: x\n\n## Decisions log\n- **2026-01-02** two\n  more\n- **2026-01-01** one\n\n## Blockers\n- _(none yet)_\n\n## Active plans (most recent)\n- `p.md`\n<!-- AUTO:END -->\n## Lab\n- l\n## Links\n- k\n";

    fn anchor(body: &str) -> (Scratch, std::path::PathBuf) {
        let s = Scratch::new("anchor");
        let p = s.0.join("demo.md");
        write(&p, body);
        (s, p)
    }

    #[test]
    fn facts_drop_plans_lab_links_markers_and_an_empty_blockers_and_point_at_the_log() {
        let (_s, p) = anchor(ANCHOR);
        let got = facts(&p);
        let want = format!("# demo - anchor\n\n## Key facts\n- repo: x\n\n## Decisions log: 2 entries, newest first, not injected - read {}\n\n", p.display());
        assert_eq!(got, want);
    }

    #[test]
    fn plans_keep_only_the_active_plans_section() {
        let (_s, p) = anchor(ANCHOR);
        assert_eq!(plans(&p), "## Active plans (most recent)\n- `p.md`\n");
    }

    #[test]
    fn a_blockers_section_with_a_real_line_is_kept_whole() {
        let (_s, p) =
            anchor("## Blockers\n- _(none yet)_\n- the CI runner is down\n\n## Next\n- n\n");
        assert_eq!(
            facts(&p),
            "## Blockers\n- _(none yet)_\n- the CI runner is down\n\n## Next\n- n\n"
        );
    }

    #[test]
    fn one_entry_reads_entry_and_a_log_at_the_end_still_points() {
        let (_s, p) = anchor("## Decisions log\n- **2026-01-01** one\n");
        assert!(facts(&p).starts_with("## Decisions log: 1 entry, newest first"));
    }

    #[test]
    fn a_missing_anchor_renders_nothing() {
        assert_eq!(facts(Path::new("/nonexistent/anchor.md")), "");
    }

    #[test]
    fn a_placeholder_is_a_none_bullet_alone() {
        assert!(placeholder("- _(none)_"));
        assert!(placeholder("* _(none open)_  "));
        assert!(!placeholder("- _(none)_ but also this"));
        assert!(!placeholder("- the build is broken"));
    }
}
