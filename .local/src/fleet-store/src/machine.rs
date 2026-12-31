//! This machine's own notes profile and which projects it lists: project_machine_profile and
//! project_visible in project-name.sh.

use project_map::Registry;

/// A program's stdout, its trailing newlines cut, and its exit: `hold::run`'s shape.
pub type Runner<'a> = &'a dyn Fn(&str, &[&str]) -> (i32, String);

/// This machine's own notes profile (`notes config --machine-profile`), read once and kept.
/// `PROJECT_MACHINE_PROFILE` stands in for it when set. When notes cannot say, the warning goes on
/// stderr and the answer is `personal`, so the box hides work rather than listing it
/// (project_machine_profile in project-name.sh).
pub struct Machine<'a> {
    env: Option<String>,
    run: Runner<'a>,
    kept: Option<String>,
}

impl<'a> Machine<'a> {
    pub fn new(env: Option<String>, run: Runner<'a>) -> Self {
        Machine {
            env: env.filter(|p| !p.is_empty()),
            run,
            kept: None,
        }
    }

    pub fn profile(&mut self) -> String {
        if let Some(p) = self.kept.as_ref().or(self.env.as_ref()) {
            return p.clone();
        }
        let (_, out) = (self.run)("notes", &["config", "--machine-profile"]);
        let p = if out.is_empty() {
            eprintln!("project-name: `notes config --machine-profile` failed, so work projects are hidden here; rebuild notes (notes-bootstrap --build-only)");
            "personal".to_string()
        } else {
            out
        };
        self.kept = Some(p.clone());
        p
    }

    /// Whether project `p` is listed on this machine. A project that names no client is listed
    /// everywhere, so notes is asked the profile only about a client's.
    pub fn sees(&mut self, reg: &Registry, p: &str) -> bool {
        reg.project_visible(p, "") || reg.project_visible(p, &self.profile())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clients_project_is_listed_on_that_clients_machine_only() {
        let map = r#"{"clients": {"acme": {"profile": "acmework"}},
            "trackers": {"app": {}, "job": {"client": "acme"}, "typo": {"client": "acne"}}}"#;
        let reg = Registry::parse(map).unwrap();
        let asked = std::cell::Cell::new(0);
        let notes = |_: &str, _: &[&str]| -> (i32, String) {
            asked.set(asked.get() + 1);
            (1, String::new())
        };
        let mut m = Machine::new(None, &notes);
        assert!(m.sees(&reg, "app"));
        assert_eq!(asked.get(), 0, "no client: notes is not asked");
        // notes cannot say: personal, so the client's project is hidden
        assert!(!m.sees(&reg, "job"));
        let mut work = Machine::new(Some("acmework".into()), &notes);
        assert!(work.sees(&reg, "job"));
        assert!(!work.sees(&reg, "typo"));
    }
}
