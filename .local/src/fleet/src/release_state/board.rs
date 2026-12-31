//! A project with no release tag ships by its board's versions, so its changelog is the closed rows
//! of each shipped one: `notes projects --roadmap <project> --json`, the one read, already typed.

use agent_core::fmt::plural;

use super::facts;
use super::verbs::CHANGELOG_LINES;
use fleet_base::json::{parse, Value};

/// What a project's board says it shipped, newest first.
pub(super) struct Shipped(Vec<Value>);

impl Shipped {
    /// The project's shipped versions; Err when `notes` does not answer, so a failed read is never
    /// a project that shipped nothing.
    pub fn read(proj: &str) -> Result<Shipped, String> {
        facts::notes(&["projects", "--roadmap", proj, "--json"])
            .and_then(|out| Shipped::of(&out))
            .ok_or_else(|| {
                format!("its board was not read (notes projects --roadmap {proj} --json)")
            })
    }

    /// The feed's versions in state `shipped`; None when it is not a list of versions.
    fn of(out: &str) -> Option<Shipped> {
        match parse(out)? {
            Value::Arr(all) => Some(Shipped(
                all.into_iter()
                    .filter(|v| v.str_at("state") == "shipped")
                    .collect(),
            )),
            _ => None,
        }
    }

    pub fn versions(&self) -> Vec<String> {
        self.0.iter().map(|v| v.str_at("version").into()).collect()
    }

    /// The version shipped before `version`, empty for the first.
    pub fn prev(&self, version: &str) -> String {
        let all = self.versions();
        let at = all.iter().position(|v| v == version);
        at.and_then(|i| all.get(i + 1)).cloned().unwrap_or_default()
    }

    /// `version`'s changelog as markdown: its closed rows that name a PR, by kind, then a count of
    /// the closed ones left out. A `check` row is a watch that cleared, not a change.
    pub fn text(&self, version: &str) -> String {
        let (mut feats, mut fixes, mut other) = (Vec::new(), Vec::new(), Vec::new());
        let (mut checks, mut no_pr) = (0, 0);
        let rows = self.0.iter().find(|v| v.str_at("version") == version);
        let rows = rows.map_or(&[][..], |v| v.at("rows").items());
        for r in rows.iter().filter(|r| r.str_at("state") == "done") {
            let group = match r.str_at("kind") {
                "check" => {
                    checks += 1;
                    continue;
                }
                "feat" => &mut feats,
                "fix" => &mut fixes,
                _ => &mut other,
            };
            let prs: Vec<&str> = r.at("prs").items().iter().filter_map(pr).collect();
            if prs.is_empty() {
                no_pr += 1;
                continue;
            }
            group.push(format!("- {} ({})", r.str_at("title"), prs.join(", ")));
        }
        let mut parts: Vec<String> = [("Features", feats), ("Fixes", fixes), ("Other", other)]
            .into_iter()
            .filter(|(_, lines)| !lines.is_empty())
            .map(|(head, lines)| section(head, lines))
            .collect();
        let mut left = Vec::new();
        if no_pr > 0 {
            left.push(plural(
                no_pr,
                "closed row with no PR",
                "closed rows with no PR",
            ));
        }
        if checks > 0 {
            left.push(plural(checks, "check", "checks"));
        }
        if !left.is_empty() {
            parts.push(format!("Not listed: {}.", left.join(" and ")));
        }
        if parts.is_empty() {
            return "No closed rows.".into();
        }
        parts.join("\n\n")
    }
}

/// A PR reference without its owner: `.dotfiles#12`.
fn pr(v: &Value) -> Option<&str> {
    v.as_str().map(|s| s.rsplit('/').next().unwrap_or(s))
}

/// One kind's heading and lines, cut at [`CHANGELOG_LINES`] with a line saying how many more.
fn section(head: &str, mut lines: Vec<String>) -> String {
    let all = lines.len();
    if all > CHANGELOG_LINES {
        lines.truncate(CHANGELOG_LINES);
        lines.push(format!(
            "- ... and {} more, not shown",
            all - CHANGELOG_LINES
        ));
    }
    format!("### {head} ({all})\n\n{}", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, title: &str, state: &str, prs: &str) -> String {
        format!(r#"{{"kind":"{kind}","title":"{title}","state":"{state}","prs":[{prs}]}}"#)
    }

    fn feed(rows: &[String]) -> Shipped {
        let rows = rows.join(",");
        Shipped::of(&format!(
            r#"[{{"version":"v0.3.0","state":"current","rows":[]}},
                {{"version":"v0.2.0","state":"shipped","rows":[{rows}]}},
                {{"version":"v0.1.0","state":"shipped","rows":[]}}]"#
        ))
        .unwrap()
    }

    #[test]
    fn only_shipped_versions_are_offered_newest_first() {
        let s = feed(&[]);
        assert_eq!(s.versions(), ["v0.2.0", "v0.1.0"]);
        assert_eq!(s.prev("v0.2.0"), "v0.1.0");
        assert_eq!(s.prev("v0.1.0"), "");
        assert_eq!(s.text("v0.1.0"), "No closed rows.");
        // NEGATIVE CONTROL: an answer that is no list of versions is a failed read, not an empty one
        assert!(Shipped::of("").is_none());
        assert!(Shipped::of("{}").is_none());
        assert!(Shipped::of("[]").unwrap().versions().is_empty());
    }

    #[test]
    fn a_version_lists_its_closed_rows_with_a_pr_and_counts_the_rest() {
        let s = feed(&[
            row("fix", "a fix", "done", r#""me/app#2""#),
            row("feat", "a feature", "done", r#""me/app#1","me/lib#9""#),
            row("docs", "a doc", "done", r#""me/app#3""#),
            row("check", "a watch", "done", r#""me/app#4""#),
            row("chore", "no pr", "done", ""),
            row("feat", "still open", "open", r#""me/app#5""#),
        ]);
        assert_eq!(
            s.text("v0.2.0"),
            "### Features (1)\n\n- a feature (app#1, lib#9)\n\n\
             ### Fixes (1)\n\n- a fix (app#2)\n\n\
             ### Other (1)\n\n- a doc (app#3)\n\n\
             Not listed: 1 closed row with no PR and 1 check."
        );
    }

    #[test]
    fn a_long_kind_is_cut_with_its_count_and_hides_no_other() {
        let mut rows: Vec<String> = (0..CHANGELOG_LINES + 2)
            .map(|i| row("feat", &format!("f{i}"), "done", r#""me/app#1""#))
            .collect();
        rows.push(row("fix", "a fix", "done", r#""me/app#2""#));
        let text = feed(&rows).text("v0.2.0");
        assert!(text.contains("- ... and 2 more, not shown"));
        assert!(text.contains("- a fix (app#2)"));
        // NEGATIVE CONTROL: a kind at the cut is whole
        assert!(!feed(&rows[..CHANGELOG_LINES])
            .text("v0.2.0")
            .contains("not shown"));
    }
}
