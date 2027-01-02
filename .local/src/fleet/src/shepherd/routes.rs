//! The routing table, `.config/fleet-lead/functions.tsv` in the checkout the entry lives in (the
//! entry's FUNCTIONS, `--functions`): one tab-separated row per function, `function`, `skill`, its
//! due-line prefixes split by `|`, the `section` of the skill that answers them. A due line routes to
//! the first row with a prefix the line starts with (after any `unhandled: `), ending at a word
//! boundary, so `nudge` does not claim `nudged`; a bare `*` prefix is the default row, the lead's
//! own, which runs the pass and so is never loaded as a role. A `#` line is a comment.

use super::{ledger, Ctx};
use fleet_base::ere;
use std::path::Path;

struct Row {
    skill: String,
    prefixes: String,
    section: String,
}

pub struct Table(Vec<Row>);

/// A skill and the section of it that answers a line.
pub type Route = (String, String);

impl Table {
    /// The table at `path`, `None` when it cannot be read.
    pub fn read(path: &Path) -> Option<Table> {
        let text = std::fs::read_to_string(path).ok()?;
        let rows = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                let at = |i: usize| f.get(i).copied().unwrap_or("").to_string();
                Row {
                    skill: at(1),
                    prefixes: at(2),
                    section: at(3),
                }
            })
            .collect();
        Some(Table(rows))
    }

    /// The skill and section of the first row a prefix of which the line starts with; `None` when
    /// no row has one (a table with no default row).
    pub fn route(&self, line: &str) -> Option<Route> {
        let line = line.strip_prefix("unhandled: ").unwrap_or(line);
        let claims = |p: &str| {
            p == "*"
                || (!p.is_empty()
                    && line.strip_prefix(p).is_some_and(|rest| {
                        !rest
                            .chars()
                            .next()
                            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                    }))
        };
        self.0
            .iter()
            .filter(|r| !r.prefixes.is_empty())
            .find(|r| r.prefixes.split('|').any(claims))
            .map(|r| (r.skill.clone(), r.section.clone()))
    }

    /// The skill that answers the line, empty when none does; the default row's is the lead's own.
    pub fn role(&self, line: &str) -> String {
        self.route(line).map(|r| r.0).unwrap_or_default()
    }

    /// The default row's skill: the one running the pass.
    pub fn lead(&self) -> Option<&str> {
        self.0
            .iter()
            .find(|r| r.prefixes.split('|').any(|p| p == "*"))
            .map(|r| r.skill.as_str())
    }

    /// The role skills these lines need, with their sections, once each, the lead's left out.
    pub fn routes_for(&self, due: &[&str]) -> Vec<Route> {
        let lead = self.lead().unwrap_or("");
        let mut out: Vec<Route> = Vec::new();
        for r in due
            .iter()
            .filter(|l| !l.is_empty())
            .filter_map(|l| self.route(l))
        {
            if r.0 != lead && !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }
}

/// The role skills a pass needs, reverse sorted in the locale's order (`sort -u -r`), comma
/// separated; `none` when there are none, so a headless pass loads only those.
pub fn roles(routes: &[Route]) -> String {
    let mut skills: Vec<&str> = routes.iter().map(|r| r.0.as_str()).collect();
    skills.sort_by(|a, b| ere::collate(b, a));
    skills.dedup();
    let r = skills.join(", ");
    if r.is_empty() {
        "none".into()
    } else {
        r
    }
}

/// Where to read for each role: the skill's path and the section. A headless pass lists no unlisted
/// skill (`paths:`), so the path is what it opens.
pub fn block(routes: &[Route]) -> String {
    routes
        .iter()
        .map(|(skill, section)| {
            format!("  {skill}: ~/.claude/skills/{skill}/SKILL.md, \"{section}\"")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The table, or exit 2 unless it is readable and has a default row. Every verb that routes calls
/// it first, so a broken table stops the verb, not only its role column.
pub fn require(ctx: &Ctx) -> Result<Table, i32> {
    let shown = ctx.functions.display();
    let Some(t) = Table::read(&ctx.functions) else {
        return Err(ledger::die(&format!("no routing table at {shown}")));
    };
    if t.lead().is_none_or(str::is_empty) {
        return Err(ledger::die(&format!(
            "routing table {shown} has no default (*) row"
        )));
    }
    Ok(t)
}

/// `route LINE`: the line's skill and section, tab separated; nothing for a line no row claims.
pub fn route_op(ctx: &Ctx, line: &str) -> i32 {
    let Some(t) = Table::read(&ctx.functions) else {
        return ledger::die(&format!("no routing table at {}", ctx.functions.display()));
    };
    if let Some((skill, section)) = t.route(line) {
        println!("{skill}\t{section}");
    }
    0
}

/// A pass prompt's roles for its due lines: `Roles due: <roles>` and, unless none, where to read
/// for each. A table that cannot be read routes nothing (run_locked required it first).
pub fn pass_roles(ctx: &Ctx, due: &str) -> String {
    let t = Table::read(&ctx.functions).unwrap_or(Table(Vec::new()));
    let routes = t.routes_for(&due.lines().collect::<Vec<_>>());
    let roles = roles(&routes);
    if roles == "none" {
        return format!("Roles due: {roles}\n");
    }
    format!("Roles due: {roles}\nRead, per role:\n{}\n", block(&routes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Table {
        let s = fleet_base::test_util::Scratch::new("shep-routes");
        let p = s.0.join("functions.tsv");
        std::fs::write(&p, text).unwrap();
        Table::read(&p).unwrap()
    }

    const TSV: &str = "# function\tskill\tprefixes\tsection\n\
        pace\tfleet-pace\tpace:\tAssess\n\
        shepherd\tshepherd\tnudge|escalate\tNudge\n\
        empty\tnobody\t\tNever\n\
        lead\tfleet-lead\tfinding|*\tVerb: pass\n";

    #[test]
    fn a_line_routes_by_its_prefix_at_a_word_boundary_and_else_to_the_default() {
        let t = table(TSV);
        assert_eq!(
            t.route("pace: parked x"),
            Some(("fleet-pace".into(), "Assess".into()))
        );
        assert_eq!(t.role("unhandled: nudge STALLED: a"), "shepherd");
        assert_eq!(
            t.role("nudged twice"),
            "fleet-lead",
            "nudge does not claim nudged"
        );
        assert_eq!(t.role("nudge-x"), "fleet-lead", "a dash continues the word");
        assert_eq!(t.lead(), Some("fleet-lead"));
    }

    #[test]
    fn routes_drop_the_lead_and_repeats_and_roles_sort_in_reverse() {
        let t = table(TSV);
        let r = t.routes_for(&["nudge a", "", "pace: b", "escalate c", "finding: d"]);
        assert_eq!(
            r,
            vec![
                ("shepherd".to_string(), "Nudge".to_string()),
                ("fleet-pace".to_string(), "Assess".to_string())
            ]
        );
        assert_eq!(roles(&r), "shepherd, fleet-pace");
        assert_eq!(roles(&[]), "none");
        assert_eq!(
            block(&r[..1]),
            "  shepherd: ~/.claude/skills/shepherd/SKILL.md, \"Nudge\""
        );
    }

    #[test]
    fn a_table_with_no_default_row_routes_nothing() {
        let t = table("x\tfleet-pace\tpace:\tAssess\n");
        assert_eq!(t.lead(), None);
        assert_eq!(t.route("nudge a"), None);
        assert_eq!(t.role("nudge a"), "");
    }

    #[test]
    fn a_pass_prompt_names_its_roles_and_where_to_read_only_when_it_has_any() {
        let s = fleet_base::test_util::Scratch::new("shep-pass-roles");
        let c = crate::shepherd::cli::tests::ctx(&s.0);
        std::fs::write(&c.functions, TSV).unwrap();
        let some = pass_roles(&c, "nudge a\n");
        assert!(
            some.starts_with("Roles due: shepherd\nRead, per role:\n"),
            "{some}"
        );
        assert_eq!(pass_roles(&c, ""), "Roles due: none\n");
    }
}
