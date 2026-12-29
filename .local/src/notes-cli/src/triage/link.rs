//! The `--link` pass: each managed project's open, typed, unparented leaves on both boards go
//! under an epic, the project with the most first. One model call per batch names each row's
//! system and, when one fits, an open feature epic or a new one; a row with neither goes under
//! its system's standing epic (`ptask edit --link`). A project with no system list is passed
//! over: there is no standing epic to fall back on. A `--dry-run` keeps its answers (cache.rs).
//! The model's picks are checked here, because `#of/` is not refused at write time: an id it
//! invents would sit on the row as a dangling parent until `notes doctor --projects` found it.

use super::cache::key;
use super::model::{answer_object, clean, jstr};
use super::{by_line, field, grouped, Pass, NAME};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

/// An open epic: its id, project and the `id<TAB>project<TAB>title` line the prompt lists.
pub(super) struct Epic {
    id: String,
    project: String,
    line: String,
}

/// Every open epic of the board, each line cut to 160 characters.
fn epics_open(board: &Value) -> Vec<Epic> {
    let rows = board
        .get("rows")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    rows.iter()
        .filter(|r| {
            field(r, "type") == "epic"
                && field(r, "state") != "done"
                && r.get("id").is_some_and(|v| !v.is_null())
        })
        .map(|r| Epic {
            id: field(r, "id").to_string(),
            project: field(r, "project").to_string(),
            line: format!(
                "{}\t{}\t{}",
                field(r, "id"),
                field(r, "project"),
                field(r, "text")
            )
            .chars()
            .take(160)
            .collect(),
        })
        .collect()
}

fn epic_known(id: &str, p: &str, epics: &[Epic]) -> bool {
    !id.is_empty() && epics.iter().any(|e| e.project == p && e.id == id)
}

/// The id of the system the word names, by its id or an alias (`id<TAB>?<TAB>alias,alias` lines).
pub(super) fn system_named(word: &str, tsv: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    let w = word.to_lowercase();
    for line in tsv.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        let id = cols.first().copied().unwrap_or("");
        if id.to_lowercase() == w
            || cols
                .get(2)
                .is_some_and(|a| a.to_lowercase().split(',').any(|x| x == w))
        {
            return id.to_string();
        }
    }
    String::new()
}

/// `<project>: <id>, <id> (also: <alias>=<id>, ...)`, or nothing for a list with no ids.
fn systems_line(p: &str, tsv: &str) -> String {
    let (mut ids, mut aliases) = (Vec::new(), Vec::new());
    for line in tsv.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        ids.push(cols.first().copied().unwrap_or(""));
        for a in cols
            .get(2)
            .copied()
            .unwrap_or("")
            .split(',')
            .filter(|a| !a.is_empty())
        {
            aliases.push(format!("{a}={}", cols[0]));
        }
    }
    if ids.iter().all(|i| i.is_empty()) {
        return String::new();
    }
    let also = if aliases.is_empty() {
        String::new()
    } else {
        format!(" (also: {})", aliases.join(", "))
    };
    format!("{p}: {}{also}", ids.join(", "))
}

/// The row's words without its checkbox and trailing id comment.
fn row_text(raw: &str) -> String {
    let t = raw.trim_start();
    let t = t
        .strip_prefix("- [")
        .and_then(|r| r.char_indices().nth(1).map(|(i, _)| &r[i..]))
        .and_then(|r| r.strip_prefix("] "))
        .unwrap_or(t);
    let t = t.trim_end();
    match t.strip_suffix("-->").and(t.find("<!--")) {
        Some(i) => t[..i].trim_end().to_string(),
        None => t.to_string(),
    }
}

/// The words without their hashtags (`#p:`, `#from/`, a priority), one space apart.
fn untagged(s: &str) -> String {
    let tag = |w: &str| {
        let mut c = w.chars();
        c.next() == Some('#')
            && c.next().is_some_and(|x| x.is_ascii_alphabetic())
            && w[1..]
                .chars()
                .all(|x| x.is_ascii_alphanumeric() || "_/:.-".contains(x))
    };
    s.split(' ')
        .filter(|w| !w.is_empty() && !tag(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The row with `#of/<id>` added unless it names a parent already.
fn under_epic(text: &str, id: &str) -> String {
    if format!(" {text} ").contains(" #of/") {
        text.to_string()
    } else {
        format!("{text} #of/{id}")
    }
}

/// An epic filed on the model's say: its id, or why it was not (a dry run files none).
enum Filed {
    Id(String),
    Dry,
    No,
}

/// The id a `ptask add` printed for an epic row: the last `epic(...) ... <!-- ... id:<id>` line.
fn printed_id(out: &str) -> Option<String> {
    out.lines()
        .filter_map(|l| {
            let c = l[l.find("epic(")?..].split_once("<!--")?.1;
            let at = c
                .match_indices("id:")
                .map(|(i, _)| i)
                .filter(|i| *i == 0 || c[..*i].ends_with(char::is_whitespace))
                .last()?;
            Some(c[at + 3..].split_whitespace().next()?.to_string())
        })
        .last()
}

impl Pass {
    /// The model's new feature epic filed on the project's human sheet, tagged `#new`; an open
    /// twin's id when it is already there. `No` (the reason said) when the text is not
    /// `epic(<system>): <outcome>` or `notes` refuses it (no such system, a standing title): the
    /// rows are then filed without it and `ptask` puts them under their standing epics.
    fn epic_new(&mut self, p: &str, epic: &str) -> Filed {
        let text = untagged(epic);
        let shaped = text
            .strip_prefix("epic(")
            .and_then(|r| r.split_once("): "))
            .is_some_and(|(sys, why)| {
                sys.starts_with(|c: char| c.is_ascii_lowercase())
                    && sys
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                    && !why.is_empty()
            });
        if !shaped {
            return Filed::No;
        }
        let arg = format!("{text} #new");
        if self.dry {
            eprintln!(
                "would run: notes ptask {} add -- {}",
                agent_core::conf::shell_quote(p),
                agent_core::conf::shell_quote(&arg)
            );
            return Filed::Dry;
        }
        // The add names inbox-triage, so `notes` checks the system against `project-stage-check <p> --list`
        // and files the epic directly; from any other caller it goes to the outbox (exit 4).
        let out = Command::new(&self.exe)
            .args(["ptask", p, "add", "--", &arg])
            .env("AGENTCTL_NAME", NAME)
            .output();
        let Ok(out) = out else { return Filed::No };
        let rc = out.status.code().unwrap_or(1);
        if rc != 0 && rc != 3 {
            return Filed::No;
        }
        let both = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        printed_id(&both).map_or(Filed::No, Filed::Id)
    }

    /// One row under an epic. An area that already names a system (its id or an alias) stays; any
    /// other area becomes the model's system id. Then the row takes the open epic the model
    /// named, else the new epic it proposed, else its system's standing epic through `edit
    /// --link`. A row with neither an open epic nor a system of the project is left as it is,
    /// and so is a row whose text does not start with its `type(area):` (a tag first, say),
    /// since its area cannot be swapped in place.
    pub(super) fn link_row(
        &mut self,
        at: (&str, &str),
        raw: &str,
        pick: (&str, &str, &str),
        epics: &[Epic],
        tsv: &str,
    ) {
        let (p, lane) = at;
        let (sys, of, epic) = pick;
        let mut text = row_text(raw);
        let parsed = crate::projects::row_parse_tsv(&text);
        let mut cols = parsed.split('\t');
        let ty = cols.next().unwrap_or("-").to_string();
        let area = cols.next().filter(|a| *a != "-").unwrap_or("").to_string();
        let own = system_named(&area, tsv);
        let sys = if !own.is_empty() {
            own
        } else {
            let sys = system_named(sys, tsv);
            let prefix = format!(
                "{ty}{}:",
                if area.is_empty() {
                    String::new()
                } else {
                    format!("({area})")
                }
            );
            match text.strip_prefix(&prefix) {
                Some(rest) if !sys.is_empty() => {
                    text = format!("{ty}({sys}): {}", rest.trim_start_matches(' '));
                    sys
                }
                _ => String::new(),
            }
        };
        let mut of = if epic_known(of, p, epics) {
            of.to_string()
        } else {
            String::new()
        };
        // A dry run files no epic, so its row prints under the placeholder `#of/<new>`. A proposal counts once a pass.
        if of.is_empty() && !sys.is_empty() && !epic.is_empty() {
            let epic = clean(epic, 150);
            match self.epic_new(p, &epic) {
                Filed::Id(id) => of = id,
                Filed::Dry => of = "<new>".into(),
                Filed::No => {}
            }
            if !of.is_empty() && self.new_seen.insert(format!("{p} {epic}")) {
                self.new_epics += 1;
            }
        }
        if !of.is_empty() {
            let under = under_epic(&text, &of);
            if self.pt(p, lane, &["--exact", "edit", "--text", &under, "--", raw]) {
                self.linked += 1;
            }
        } else if !sys.is_empty() {
            if self.pt(
                p,
                lane,
                &["--exact", "edit", "--link", "--text", &text, "--", raw],
            ) {
                self.standing += 1;
            }
        } else {
            self.kept += 1;
        }
    }

    /// One call names each row's system and epic; a `--dry-run` keeps the answers in the cache.
    fn link_batch(&mut self, at: (&str, &str), batch: &[Value], epics: &[Epic], tsv: &str) -> i32 {
        let (p, lane) = at;
        let listing = batch
            .iter()
            .enumerate()
            .map(|(i, r)| {
                format!("{}. [{}] {}", i + 1, field(r, "id"), field(r, "text"))
                    .chars()
                    .take(300)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let systems = systems_line(p, tsv);
        let features: Vec<&str> = epics
            .iter()
            .filter(|e| e.project == p && !e.line.to_lowercase().ends_with(" to standard"))
            .map(|e| e.line.as_str())
            .collect();
        let label = format!("{p} ({lane}) link");
        let vars = [
            ("p", p),
            ("lane", lane),
            ("listing", listing.as_str()),
            ("project_systems", systems.as_str()),
            ("feature_epics", &features.join("\n")),
        ];
        let answers = match self.ask("area.md", &vars, batch.len(), &label) {
            Ok(a) => a,
            Err(rc) => return rc,
        };
        let cache = self.link_cache(p);
        let mut seen = vec![false; batch.len() + 1];
        for line in &answers {
            let Some((n, v)) = answer_object(line) else {
                continue;
            };
            if n < 1 || n as usize > batch.len() || seen[n as usize] {
                continue; // one answer per row
            }
            seen[n as usize] = true;
            let raw = field(&batch[n as usize - 1], "raw").to_string();
            let sys = clean(&one_line(&jstr(v.get("system"))), 40);
            let of = clean(&one_line(&jstr(v.get("of"))), 40);
            let epic = one_line(&jstr(v.get("epic")));
            if self.dry {
                self.answer_put(&cache, &serde_json::json!({"owner": lane, "raw": raw, "system": sys, "of": of, "epic": epic}));
            }
            self.link_row((p, lane), &raw, (&sys, &of, &epic), epics, tsv);
        }
        self.kept += seen[1..].iter().filter(|s| !**s).count() as u32;
        0
    }

    /// The rows this pass asks.
    fn link_rows(&self, board: &Value) -> Vec<Value> {
        let rows = board
            .get("rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        rows.into_iter()
            .filter(|r| {
                let state = field(r, "state");
                let tagged = r.get("tags").and_then(Value::as_array).is_some_and(|t| {
                    t.iter()
                        .any(|x| x.as_str().is_some_and(|s| s.starts_with("of/")))
                });
                let null = |k: &str| r.get(k).is_none_or(Value::is_null);
                !null("owner")
                    && !null("id")
                    && (state == "open" || state == "doing")
                    && !null("type")
                    && field(r, "type") != "epic"
                    && !tagged
                    && !field(r, "raw").starts_with(char::is_whitespace)
                    && (self.only.is_empty() || field(r, "project") == self.only)
            })
            .collect()
    }

    /// The pass: 0, 1 when a batch or read failed, or the budget stop.
    pub(super) fn link_pass(&mut self) -> i32 {
        let Some(board) = self.board(&[]) else {
            return 1;
        };
        let epics = epics_open(&board);
        let rows = self.link_rows(&board);
        let mut projects = grouped(&rows, |r| field(r, "project").to_string());
        projects.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
        let mut failed = false;
        for (p, _) in projects {
            if p.is_empty() {
                continue;
            }
            let tsv = project_systems(&p);
            if tsv.is_empty() {
                self.say(&format!("{p}: no system list, passed over"));
                continue;
            }
            self.report_item(&p);
            match self.link_project(&p, &rows, &epics, &tsv) {
                Ok(f) => failed |= f,
                Err(true) => return fleet::EX_TEMPFAIL,
                Err(false) => failed = true,
            }
        }
        match (failed, self.budget_stop) {
            (false, true) => fleet::EX_TEMPFAIL,
            (f, _) => i32::from(f),
        }
    }

    /// One project: the kept answers replayed, then each lane's new rows asked. Ok(a batch
    /// failed), Err(true) on a budget stop, Err(false) when the cache did not read.
    fn link_project(
        &mut self,
        p: &str,
        rows: &[Value],
        epics: &[Epic],
        tsv: &str,
    ) -> Result<bool, bool> {
        let cache = self.link_cache(p);
        let before = self.failed;
        let kept = match self.answers_kept(&cache, p, rows) {
            Ok(k) => k,
            Err(_) => {
                self.read_failed(&format!("{p}'s cached link answers"));
                return Err(false);
            }
        };
        for a in &kept {
            self.link_row(
                (p, field(a, "owner")),
                field(a, "raw"),
                (field(a, "system"), field(a, "of"), field(a, "epic")),
                epics,
                tsv,
            );
        }
        let have: std::collections::HashSet<String> = kept
            .iter()
            .map(|a| key(field(a, "owner"), field(a, "raw")))
            .collect();
        let mut failed = false;
        for lane in ["human", "agent"] {
            let mine: Vec<Value> = rows
                .iter()
                .filter(|r| {
                    field(r, "project") == p
                        && field(r, "owner") == lane
                        && !have.contains(&key(lane, field(r, "raw")))
                })
                .cloned()
                .collect();
            let mine = by_line(mine);
            if self.answers_left(&cache, p, lane, mine.len()) {
                continue;
            }
            let (f, stop) = self.walk(&mine, |s, b| s.link_batch((p, lane), b, epics, tsv));
            failed |= f;
            if stop {
                return Err(true);
            }
        }
        self.answers_done(p, &cache, before);
        Ok(failed)
    }
}

/// `project-stage-check <project> --list`: `id<TAB>?<TAB>alias,alias` per system, empty when
/// the project has none or the tool is missing.
fn project_systems(p: &str) -> String {
    Command::new("project-stage-check")
        .args([p, "--list"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string()
        })
        .unwrap_or_default()
}

/// A model's field with its control characters as spaces, one line.
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[allow(dead_code)]
fn _path_used(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TSV: &str = "menu\t-\tmenus,ui\nsave\t-\t";

    #[test]
    fn a_system_is_named_by_its_id_or_an_alias_in_any_case() {
        assert_eq!(system_named("Menu", TSV), "menu");
        assert_eq!(system_named("UI", TSV), "menu");
        assert_eq!(system_named("nope", TSV), "");
        assert_eq!(system_named("", TSV), "");
    }

    #[test]
    fn the_systems_line_lists_ids_then_aliases() {
        assert_eq!(
            systems_line("p", TSV),
            "p: menu, save (also: menus=menu, ui=menu)"
        );
        assert_eq!(systems_line("p", ""), "");
    }

    #[test]
    fn row_text_drops_the_checkbox_and_the_id_comment() {
        assert_eq!(
            row_text("- [ ] feat(menu): x #high <!-- id:s-1 -->"),
            "feat(menu): x #high"
        );
        assert_eq!(row_text("- [x] plain"), "plain");
    }

    #[test]
    fn untagged_drops_hashtags_and_under_epic_keeps_a_parent() {
        assert_eq!(untagged("epic(menu): a #new #p:x  b"), "epic(menu): a b");
        assert_eq!(under_epic("fix(a): b", "e-1"), "fix(a): b #of/e-1");
        assert_eq!(under_epic("fix(a): b #of/e-2", "e-1"), "fix(a): b #of/e-2");
    }

    #[test]
    fn the_new_epic_id_is_the_last_one_a_printed_epic_row_carries() {
        let out = "filed\n  - [ ] epic(menu): menus #new <!-- id:s-12 filed:2026-12-29 -->\n";
        assert_eq!(printed_id(out).unwrap(), "s-12");
        assert_eq!(printed_id("<!-- id:s-1 -->"), None);
    }

    #[test]
    fn epics_are_the_open_ones_and_known_only_in_their_project() {
        let b = json!({"rows": [{"id": "e-1", "project": "s", "type": "epic", "state": "open", "text": "a"},
                                {"id": "e-2", "project": "s", "type": "epic", "state": "done", "text": "b"},
                                {"id": "x", "project": "s", "type": "fix", "state": "open", "text": "c"}]});
        let e = epics_open(&b);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].line, "e-1\ts\ta");
        assert!(epic_known("e-1", "s", &e));
        assert!(!epic_known("e-1", "t", &e));
        assert!(!epic_known("", "s", &e));
    }

    #[test]
    fn rows_are_the_typed_unparented_leaves_of_the_asked_project() {
        let row = |id: &str, extra: Value| {
            let mut o = json!({"id": id, "project": "s", "owner": "agent", "type": "fix", "state": "open", "tags": [], "raw": "- [ ] fix(a): x"});
            for (k, v) in extra.as_object().unwrap() {
                o[k] = v.clone();
            }
            o
        };
        let board = json!({"rows": [row("a", json!({})), row("b", json!({"tags": ["of/e-1"]})), row("c", json!({"type": "epic"})),
                                    row("d", json!({"raw": "  - [ ] child"})), row("e", json!({"type": null})), row("f", json!({"project": "t"})),
                                    row("g", json!({"state": "done"}))]});
        let mut p = Pass::with_max(&super::super::Args::default(), 10).unwrap();
        p.only = "s".into();
        let ids: Vec<String> = p
            .link_rows(&board)
            .iter()
            .map(|r| field(r, "id").to_string())
            .collect();
        assert_eq!(ids, ["a"]);
    }
}
