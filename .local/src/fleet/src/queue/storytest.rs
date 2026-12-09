//! A notes for tests of the story modules: it records each call and answers by rule.

use super::story::{Extra, Notes};
use project_map::Registry;
use std::cell::RefCell;

/// A notes that records each call as `<profile>|<args>` and answers the first rule whose text the
/// call holds, else `0` and nothing.
pub(crate) struct Fake {
    pub calls: RefCell<Vec<String>>,
    rules: Vec<(&'static str, i32, String)>,
    pub gate_ok: bool,
    pub gated: RefCell<Vec<String>>,
}

impl Fake {
    pub(crate) fn new(rules: &[(&'static str, i32, &str)]) -> Fake {
        Fake {
            calls: RefCell::new(Vec::new()),
            rules: rules
                .iter()
                .map(|(k, rc, o)| (*k, *rc, o.to_string()))
                .collect(),
            gate_ok: true,
            gated: RefCell::new(Vec::new()),
        }
    }
    pub(crate) fn saw(&self, what: &str) -> bool {
        self.calls.borrow().iter().any(|c| c.contains(what))
    }
    pub(crate) fn count(&self, what: &str) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.contains(what))
            .count()
    }
}

impl Notes for Fake {
    fn present(&self) -> bool {
        true
    }
    fn call(&self, prof: &str, args: &[&str], x: &Extra) -> (i32, String) {
        let line = format!("{prof}|{}", args.join(" "));
        self.calls.borrow_mut().push(line.clone());
        if let Some(s) = x.stdin {
            self.calls.borrow_mut().push(format!("stdin {s}"));
        }
        for (k, v) in &x.env {
            self.calls.borrow_mut().push(format!("env {k}={v}"));
        }
        // `row id` reads the add's output: the id is its `row:` line.
        if args == ["row", "id"] {
            let id = x
                .stdin
                .unwrap_or("")
                .lines()
                .find_map(|l| l.strip_prefix("row "))
                .unwrap_or("");
            return (0, id.to_string());
        }
        self.rules
            .iter()
            .find(|(k, _, _)| line.contains(k))
            .map_or((0, String::new()), |(_, rc, o)| (*rc, o.clone()))
    }
    fn gate(&self, row: &str, prof: &str, lane: &str, tags: &[String]) -> (String, bool) {
        self.gated
            .borrow_mut()
            .push(format!("{row} {prof} {lane} {}", tags.join(",")));
        (format!("notes ptask tag {row}"), self.gate_ok)
    }
}

pub(crate) const MAP: &str = r#"{"trackers":{
    "ar":{"lab":"home","code":"ar"},
    "dotfiles":{"owner":"ar"},
    "plain":{"board":"ar"},
    "nolab":{"code":"x"}}}"#;

pub(crate) fn reg() -> Registry {
    Registry::parse(MAP).unwrap()
}
