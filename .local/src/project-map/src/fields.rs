//! The per-project fields of the registry as `agent-core project` reads them: `repo-name`,
//! `field` and `inherited`.

use crate::Registry;
use serde_json::Value;

impl Registry {
    /// The repo key of project `name`: its tracker's `repo`, else `name` itself
    /// (`agent-core project repo-name`).
    pub fn repo_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.tracker(name)
            .and_then(|t| t.get("repo"))
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty())
            .unwrap_or(name)
    }

    /// The repo of a key with a `repo` and no `path`, which no directory resolves to and which
    /// has no anchor of its own; None for any other key.
    pub fn pathless_repo<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        let t = self.tracker(name)?;
        let has = |f: &str| {
            t.get(f)
                .and_then(Value::as_str)
                .is_some_and(|v| !v.is_empty())
        };
        (has("repo") && !has("path")).then(|| self.repo_name(name))
    }

    /// A scalar field of `name`'s tracker as `agent-core project field` prints it (`jq -r`): a string as is,
    /// a number in its JSON text, `true`; empty for a missing, null, false, object or array value.
    pub fn field(&self, name: &str, key: &str) -> String {
        match self.tracker(name).and_then(|t| t.get(key)) {
            Some(Value::String(s)) => s.clone(),
            Some(v @ Value::Number(_)) => v.to_string(),
            Some(Value::Bool(true)) => "true".into(),
            _ => String::new(),
        }
    }

    /// `name`'s own [`Registry::field`], else the one value every project of [`Registry::lab_names`]
    /// shares, else empty (`agent-core project inherited`): `.dotfiles` has no type of its own, but both its
    /// projects are infra.
    pub fn inherited(&self, name: &str, key: &str) -> String {
        let own = self.field(name, key);
        if !own.is_empty() {
            return own;
        }
        let mut vals: Vec<String> = self
            .lab_names(name)
            .iter()
            .map(|n| self.field(n, key))
            .filter(|v| !v.is_empty())
            .collect();
        vals.sort();
        vals.dedup();
        match vals.as_slice() {
            [one] => one.clone(),
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn field_repo_name_and_inherited_read_as_project_name_sh() {
        let r = crate::Registry::parse(
            r#"{"paths": {"/c/dots": "dots"}, "trackers": {
              "dots": {"n": 3, "on": true, "off": false, "list": [1]},
              "a": {"repo": "dots", "type": "infra"}, "b": {"repo": "dots", "type": "infra"},
              "mixed": {}, "m1": {"repo": "mixed", "type": "game"}, "m2": {"repo": "mixed", "type": "app"},
              "own": {"repo": "", "type": "app"}}}"#,
        )
        .unwrap();
        assert_eq!(r.field("dots", "n"), "3");
        assert_eq!(r.field("dots", "on"), "true");
        assert_eq!(r.field("dots", "off"), "");
        assert_eq!(r.field("dots", "list"), "");
        assert_eq!(r.field("nobody", "type"), "");
        assert_eq!(r.repo_name("a"), "dots");
        assert_eq!(r.repo_name("own"), "own");
        assert_eq!(r.repo_path("a"), Some("/c/dots"));
        assert_eq!(r.inherited("dots", "type"), "infra");
        assert_eq!(r.inherited("own", "type"), "app");
        assert_eq!(r.inherited("mixed", "type"), "");
    }
}
