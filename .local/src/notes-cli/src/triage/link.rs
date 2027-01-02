//! The `--link` pass: each managed project's open, typed, unparented leaves on both boards go
//! under an epic, the project with the most first. One model call per batch names each row's
//! system and, when one fits, an open feature epic or a new one; a row with neither goes under
//! its system's standing epic (`ptask edit --link`). A project with no system list is passed
//! over: there is no standing epic to fall back on. A `--dry-run` keeps its answers (cache.rs).
//! The model's picks are checked here, because `#of/` is not refused at write time: an id it
//! invents would sit on the row as a dangling parent until `notes doctor --projects` found it.

use super::cache::key;
use super::model::{answered, clean, jstr, numbered};
use super::{by_line, field, grouped, Pass};
use crate::standing::{self, system_of, System};
use serde_json::Value;

/// An open epic: its id, project and the `id<TAB>project<TAB>title` line the prompt lists.
pub(super) struct Epic {
    pub id: String,
    pub project: String,
    pub line: String,
}

/// Every open epic of the board, each line cut to 160 characters.
pub(super) fn epics_open(board: &Value) -> Vec<Epic> {
    let rows = board["rows"].as_array().into_iter().flatten();
    let open = |r: &&Value| {
        agent_core::rows::is_epic(Some(field(r, "type")))
            && field(r, "state") != "done"
            && !field(r, "id").is_empty()
    };
    let line = |r: &Value| {
        format!(
            "{}\t{}\t{}",
            field(r, "id"),
            field(r, "project"),
            field(r, "text")
        )
    };
    let epic = |r: &Value| Epic {
        id: field(r, "id").to_string(),
        project: field(r, "project").to_string(),
        line: line(r).chars().take(160).collect(),
    };
    rows.filter(open).map(epic).collect()
}

pub(super) fn epic_known(id: &str, p: &str, epics: &[Epic]) -> bool {
    !id.is_empty() && epics.iter().any(|e| e.project == p && e.id == id)
}

/// `<project>: <id>, <id> (also: <alias>=<id>, ...)`, or nothing for a project with no systems.
pub(super) fn systems_line(p: &str, systems: &[System]) -> String {
    let ids: Vec<&str> = systems.iter().map(|s| s.id.as_str()).collect();
    let also: Vec<String> = systems
        .iter()
        .flat_map(|s| s.aliases.iter().map(move |a| format!("{a}={}", s.id)))
        .collect();
    match (ids.is_empty(), also.is_empty()) {
        (true, _) => String::new(),
        (_, true) => format!("{p}: {}", ids.join(", ")),
        _ => format!("{p}: {} (also: {})", ids.join(", "), also.join(", ")),
    }
}

/// The row's words without its checkbox and trailing id comment.
pub(super) fn row_text(raw: &str) -> String {
    let t = raw.trim_start();
    let boxed = t
        .strip_prefix("- [")
        .and_then(|r| r.char_indices().nth(1).map(|(i, _)| &r[i..]));
    let t = boxed
        .and_then(|r| r.strip_prefix("] "))
        .unwrap_or(t)
        .trim_end();
    let cut = t
        .strip_suffix("-->")
        .and(t.find("<!--"))
        .map_or(t, |i| t[..i].trim_end());
    cut.to_string()
}

/// The words without their hashtags (`#p:`, `#from/`, a priority), one space apart.
pub(super) fn untagged(s: &str) -> String {
    let tag = |w: &str| {
        let rest = w.strip_prefix('#').unwrap_or("");
        rest.starts_with(|x: char| x.is_ascii_alphabetic())
            && rest
                .chars()
                .all(|x| x.is_ascii_alphanumeric() || "_/:.-".contains(x))
    };
    let words: Vec<&str> = s.split(' ').filter(|w| !w.is_empty() && !tag(w)).collect();
    words.join(" ")
}

/// The row with `#of/<id>` added unless it names a parent already.
pub(super) fn under_epic(text: &str, id: &str) -> String {
    if format!(" {text} ").contains(" #of/") {
        text.to_string()
    } else {
        format!("{text} #of/{id}")
    }
}

/// The id a `ptask add` printed for an epic row: the last `epic(...) ... <!-- ... id:<id>` line.
pub(super) fn printed_id(out: &str) -> Option<String> {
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
        .next_back()
}

/// The row's text with its area made a system of the project, and that system ("" when none):
/// an area that already names one stays, else the model's pick replaces it, and a row whose text
/// does not start with its `type(area):` keeps its text (the area cannot be swapped in place).
fn retarget(raw: &str, pick_sys: &str, systems: &[System]) -> (String, String) {
    let text = row_text(raw);
    let parsed = crate::md::row_parse_tsv(&text);
    let mut cols = parsed.split('\t');
    let ty = cols.next().unwrap_or("-");
    let area = cols.next().filter(|a| *a != "-").unwrap_or("");
    if let Some(own) = system_of(systems, area) {
        return (text.clone(), own.to_string());
    }
    let named = system_of(systems, pick_sys).unwrap_or("");
    let paren = if area.is_empty() {
        String::new()
    } else {
        format!("({area})")
    };
    match text.strip_prefix(&format!("{ty}{paren}:")) {
        Some(rest) if !named.is_empty() => (
            format!("{ty}({named}): {}", rest.trim_start_matches(' ')),
            named.to_string(),
        ),
        _ => (text.clone(), String::new()),
    }
}

impl Pass {
    /// The model's new feature epic filed on the project's human sheet, tagged `#new`; an open
    /// twin's id when it is already there. None when the text is not
    /// `epic(<system>): <outcome>` or `notes` refuses it (no such system, a standing title): the
    /// rows are then filed without it and `ptask` puts them under their standing epics.
    fn epic_new(&mut self, p: &str, epic: &str) -> Option<String> {
        match self.epic_add(p, epic) {
            Ok(Some((id, _))) => Some(id),
            Ok(None) => Some("<new>".into()),
            Err(_) => None,
        }
    }

    /// [`Pass::epic_new`] with what happened: Ok(Some((id, twin))), Ok(None) under `--dry-run`,
    /// Err the reason it was not filed.
    pub(super) fn epic_add(
        &mut self,
        p: &str,
        epic: &str,
    ) -> Result<Option<(String, bool)>, String> {
        let text = untagged(epic);
        let sys_ok = |s: &str| {
            s.starts_with(|c: char| c.is_ascii_lowercase())
                && s.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        let shaped = (text.strip_prefix("epic(").and_then(|r| r.split_once("): ")))
            .is_some_and(|(sys, why)| sys_ok(sys) && !why.is_empty());
        if !shaped {
            return Err("not epic(<system>): <outcome>".into());
        }
        let arg = format!("{text} #new");
        if self.dry {
            let q = agent_core::conf::shell_quote;
            eprintln!("would run: notes ptask {} add -- {}", q(p), q(&arg));
            return Ok(None);
        }
        // The add names inbox-triage, so `notes` checks the system against `project-stage-check <p> --list`
        // and files the epic directly; from any other caller it goes to the outbox (exit 4).
        let o = self.notes(&["ptask", p, "add", "--", &arg]);
        let both = format!("{}{}", o.out, o.err);
        if !matches!(o.code, 0 | 3) {
            let last = both.lines().rfind(|l| !l.is_empty()).unwrap_or("");
            let why: String = last
                .trim_start_matches("Error: ")
                .chars()
                .take(160)
                .collect();
            return Err(if why.is_empty() {
                format!("notes exited {}", o.code)
            } else {
                why
            });
        }
        printed_id(&both)
            .map(|id| Some((id, o.code == 3)))
            .ok_or_else(|| "notes printed no epic id".to_string())
    }

    /// One row under an epic. An area that already names a system (its id or an alias) stays; any
    /// other area becomes the model's system id. Then the row takes the open epic the model
    /// named, else the new epic it proposed, else its system's standing epic through `edit
    /// --link`. A row with neither an open epic nor a system of the project is left as it is,
    /// and so is a row whose text does not start with its `type(area):` (a tag first, say),
    /// since its area cannot be swapped in place.
    pub(super) fn link_one(
        &mut self,
        at: (&str, &str),
        raw: &str,
        pick: (&str, &str, &str),
        epics: &[Epic],
        systems: &[System],
    ) {
        let (p, lane) = at;
        let (pick_sys, of, epic) = pick;
        let (text, sys) = retarget(raw, pick_sys, systems);
        let mut of = if epic_known(of, p, epics) {
            of.to_string()
        } else {
            String::new()
        };
        // A dry run files no epic, so its row prints under the placeholder `#of/<new>`. A proposal counts once a pass.
        if of.is_empty() && !sys.is_empty() && !epic.is_empty() {
            let epic = clean(epic, 150);
            of = self.epic_new(p, &epic).unwrap_or_default();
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
    fn link_batch(
        &mut self,
        at: (&str, &str),
        batch: &[Value],
        epics: &[Epic],
        systems: &[System],
    ) -> Result<(), i32> {
        let (p, lane) = at;
        let lines: Vec<String> = (batch.iter().enumerate())
            .map(|(i, r)| numbered(i, field(r, "id"), "", field(r, "text")))
            .collect();
        let listing = lines.join("\n");
        let listed = systems_line(p, systems);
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
            ("project_systems", listed.as_str()),
            ("feature_epics", &features.join("\n")),
        ];
        let answers = self.ask("area.md", &vars, batch.len(), &label)?;
        let cache = self.link_cache(p);
        let given = answered(&answers, batch.len());
        self.kept += (batch.len() - given.len()) as u32;
        for (i, v) in given {
            let raw = field(&batch[i], "raw").to_string();
            let sys = clean(&one_line(&jstr(v.get("system"))), 40);
            let of = clean(&one_line(&jstr(v.get("of"))), 40);
            let epic = one_line(&jstr(v.get("epic")));
            if self.dry {
                self.answer_put(&cache, &serde_json::json!({"owner": lane, "raw": raw, "system": sys, "of": of, "epic": epic}));
            }
            self.link_one((p, lane), &raw, (&sys, &of, &epic), epics, systems);
        }
        Ok(())
    }

    /// The rows this pass asks.
    fn link_rows(&self, board: &Value) -> Vec<Value> {
        let live = |r: &&Value| {
            let has = |k: &str| !r.get(k).is_none_or(Value::is_null);
            let tags = r["tags"].as_array().into_iter().flatten();
            let of = tags.filter_map(Value::as_str).any(|s| s.starts_with("of/"));
            let state = field(r, "state");
            has("owner") && has("id") && has("type") && (state == "open" || state == "doing") && !of
        };
        let rows = board["rows"].as_array().into_iter().flatten();
        rows.filter(live)
            .filter(|r| {
                !agent_core::rows::is_epic(Some(field(r, "type")))
                    && !field(r, "raw").starts_with(char::is_whitespace)
            })
            .filter(|r| self.only.is_empty() || field(r, "project") == self.only)
            .cloned()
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
            let systems = standing::systems(standing::SYSTEMS_BIN, &p).unwrap_or_default();
            if systems.is_empty() {
                self.say(&format!("{p}: no system list, passed over"));
                continue;
            }
            self.report_item(&p);
            match self.link_project(&p, &rows, &epics, &systems) {
                Ok(f) => failed |= f,
                Err(true) => return self.verdict(failed),
                Err(false) => failed = true,
            }
        }
        self.verdict(failed)
    }

    /// One project: the kept answers replayed, then each lane's new rows asked. Ok(a batch
    /// failed), Err(true) on a budget stop, Err(false) when the cache did not read.
    fn link_project(
        &mut self,
        p: &str,
        rows: &[Value],
        epics: &[Epic],
        systems: &[System],
    ) -> Result<bool, bool> {
        let cache = self.link_cache(p);
        let before = self.failed;
        let Ok(kept) = self.answers_kept(&cache, p, rows) else {
            self.read_failed(&format!("{p}'s cached link answers"));
            return Err(false);
        };
        for a in &kept {
            self.link_one(
                (p, field(a, "owner")),
                field(a, "raw"),
                (field(a, "system"), field(a, "of"), field(a, "epic")),
                epics,
                systems,
            );
        }
        let have: Vec<String> = kept
            .iter()
            .map(|a| key(field(a, "owner"), field(a, "raw")))
            .collect();
        let mut failed = false;
        for lane in ["human", "agent"] {
            let new = |r: &&Value| {
                field(r, "project") == p
                    && field(r, "owner") == lane
                    && !have.contains(&key(lane, field(r, "raw")))
            };
            let mine = by_line(rows.iter().filter(new).cloned().collect());
            if self.answers_left(&cache, p, lane, mine.len()) {
                continue;
            }
            let (f, stop) = self.walk(&mine, |s, b| s.link_batch((p, lane), b, epics, systems));
            failed |= f;
            if stop {
                return Err(true);
            }
        }
        self.answers_done(p, &cache, before);
        Ok(failed)
    }
}

/// A model's field with its control characters as spaces, one line.
fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sys(id: &str, aliases: &[&str]) -> Vec<System> {
        vec![System {
            id: id.into(),
            aliases: aliases.iter().map(|a| a.to_string()).collect(),
        }]
    }

    #[test]
    fn the_systems_line_lists_ids_then_aliases() {
        let mut l = sys("menu", &["menus", "ui"]);
        l.extend(sys("save", &[]));
        assert_eq!(
            systems_line("p", &l),
            "p: menu, save (also: menus=menu, ui=menu)"
        );
        assert_eq!(systems_line("p", &sys("menu", &[])), "p: menu");
        assert_eq!(systems_line("p", &[]), "");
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

    #[test]
    fn a_rows_area_becomes_a_system_of_its_project() {
        let l = sys("menu", &["ui"]);
        let to = |raw: &str, pick: &str| retarget(raw, pick, &l);
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        // an area that names a system, by id or alias, stays whatever the model picked
        let row = "- [ ] fix(ui): a <!-- id:s-1 -->";
        assert_eq!(to(row, ""), pair("fix(ui): a", "menu"));
        assert_eq!(
            to("- [ ] fix(menu): a", "nope"),
            pair("fix(menu): a", "menu")
        );
        // any other takes the model's pick, when that is a system
        assert_eq!(to("- [ ] fix(zz): a", "ui"), pair("fix(menu): a", "menu"));
        assert_eq!(to("- [ ] fix(zz): a", "nope"), pair("fix(zz): a", ""));
        // a tag first: the area cannot be swapped in place
        let tagged = "#high fix(zz): a";
        assert_eq!(to(&format!("- [ ] {tagged}"), "menu"), pair(tagged, ""));
    }

    fn dry() -> Pass {
        Pass {
            dry: true,
            ..Default::default()
        }
    }

    #[test]
    fn a_row_goes_under_the_open_epic_else_a_new_one_else_its_systems_standing_epic() {
        let l = sys("menu", &[]);
        let open = [Epic {
            id: "e-1".into(),
            project: "p".into(),
            line: String::new(),
        }];
        let mut p = dry();
        let mut link = |raw: &str, of: &str, epic: &str| {
            p.link_one(("p", "agent"), raw, ("", of, epic), &open, &l);
            [p.linked, p.new_epics, p.standing, p.kept]
        };
        let row = "- [ ] fix(menu): a";
        assert_eq!(link(row, "e-1", "epic(menu): new"), [1, 0, 0, 0]);
        // an id the model made up is no parent: its new epic is, counted once a pass
        assert_eq!(link(row, "e-9", "epic(menu): new"), [2, 1, 0, 0]);
        assert_eq!(link(row, "", "epic(menu): new"), [3, 1, 0, 0]);
        assert_eq!(link(row, "", "epic(menu): other"), [4, 2, 0, 0]);
        assert_eq!(link(row, "e-9", ""), [4, 2, 1, 0]);
        assert_eq!(link(row, "", "a better menu"), [4, 2, 2, 0]);
        // no system of the project: no new epic is filed for it
        let none = "- [ ] fix(zz): a";
        assert_eq!(link(none, "", "epic(menu): third"), [4, 2, 2, 1]);
        assert_eq!(link(none, "e-1", ""), [5, 2, 2, 1]);
    }

    #[test]
    fn a_new_epic_names_a_system_and_an_outcome() {
        let mut p = dry();
        for ok in ["epic(menu): x", "epic(me-nu2): x #new"] {
            assert_eq!(p.epic_add("p", ok), Ok(None), "{ok}");
        }
        for bad in [
            "epic(Menu): x",
            "epic(me nu): x",
            "epic(9a): x",
            "epic(): x",
            "epic(menu): ",
            "epic(menu) x",
            "fix(menu): x",
        ] {
            assert!(p.epic_add("p", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_prompt_line_is_one_line_and_an_epics_is_cut() {
        assert_eq!(one_line("a\nb\tc d"), "a b c d");
        let b = json!({"rows": [{"id": "e-1", "project": "s", "type": "epic", "state": "open", "text": "x".repeat(200)}]});
        assert_eq!(epics_open(&b)[0].line.len(), 160);
    }
}
