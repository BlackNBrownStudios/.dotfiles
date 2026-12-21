//! The board walk's loads that read outside the crate (P257 of the port plan): the gate states and
//! scope holds (load_gates), the kind registry under its live settings (load_kinds), and each row's
//! kind from the grammar's one home, `notes row parse`, which row-holds reads (row_holds_load). The
//! walk (candidates.rs) calls them in process, and what stays bash calls them through the ops below.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! gates --hold BIN                       SCOPE_HOLDS (`BIN scopes`), RS, then a `key US state US why US queue US clause` line per gate tag of `agent-queue gate --json --all` (rowfacts gate_lines); exit 1 with why on stdout when a read failed (row-facts.sh)
//! kinds --file F                         `kind TAB rank TAB entry TAB enabled TAB exit TAB cleanup` per kind of F under its live `kinds.*` settings, "-" for empty; exit 78 when the overlay fails (core.sh)

use super::op::{lines, text_out, Ops};
use super::rowfacts::gate_lines;
use super::sys;
use crate::call::{need, say};
use crate::json::{self, Value};
use std::path::Path;

pub(super) const OPS: &Ops = &[
    ("gates", &["--hold"], 0, |c| {
        match gates(need(c, "--hold")?) {
            Ok(g) => Ok(text_out(&format!("{}\x1e{}", g.scopes, g.lines.join("\n")))),
            Err(why) => {
                text_out(&why);
                Ok(1)
            }
        }
    }),
    ("kinds", &["--file"], 0, |c| {
        match Kinds::load(Path::new(need(c, "--file")?)) {
            Ok(k) => lines(k.0.iter().map(|(name, k)| k.line(name)).collect()),
            Err(why) => {
                say(sys::TOOL, &why);
                Ok(sys::EX_CONFIG)
            }
        }
    }),
];

/// What the gates read once a pass: the scope holds in force (`agent-hold scopes`, which scope_off
/// reads) and gate_lines' line for each gate tag an open row carries.
pub struct Gates {
    pub scopes: String,
    pub lines: Vec<String>,
}

/// load_gates' reads: `<hold> scopes`, then `agent-queue gate --json --all` (the one evaluator; exit 3
/// is a gate that is not clear, an answer). Err says which read failed, and then no board row starts.
pub fn gates(hold: &str) -> Result<Gates, String> {
    let s = sys::read(&[hold, "scopes"], None);
    if !s.ok() {
        return Err("agent-hold scopes failed".into());
    }
    let g = sys::read(&["agent-queue", "gate", "--json", "--all"], None);
    if g.code != 0 && g.code != 3 {
        return Err(format!("agent-queue gate --all failed (exit {})", g.code));
    }
    Ok(Gates {
        scopes: s.out,
        lines: gate_lines(&g.out),
    })
}

/// One kind of the registry, each value as load_kinds' jq printed it: `rank` (1 unset), `entry` and
/// `exit` ("" unset), `enabled` ("false" unset), and `cleanup`: "true", the pattern a body must match
/// too, or "" for none.
pub struct Kind {
    pub rank: String,
    pub entry: String,
    pub enabled: String,
    pub exit: String,
    pub cleanup: String,
}

impl Kind {
    /// load_kinds' line: tab-separated, "-" for an empty field, since bash's read folds empty tab fields.
    fn line(&self, name: &str) -> String {
        let d = |s: &str| if s.is_empty() { "-".into() } else { flat(s) };
        let (r, e, on) = (flat(&self.rank), d(&self.entry), flat(&self.enabled));
        format!(
            "{}\t{r}\t{e}\t{on}\t{}\t{}",
            flat(name),
            d(&self.exit),
            d(&self.cleanup)
        )
    }
}

/// A tab or newline in a value read as one space, as the jq's gsub did.
fn flat(s: &str) -> String {
    s.replace(['\t', '\n'], " ")
}

/// The kind registry (kinds.json) in file order.
pub struct Kinds(pub Vec<(String, Kind)>);

impl Kinds {
    /// The registry with each live `kinds.<kind>.*` setting laid over it (agent-core's json-overlay),
    /// so a kind turned off by hand moves its rows in the same pass. No file is no registry: every
    /// kind ranks alike, dispatches and is no cleanup. Err is an overlay that failed.
    pub fn load(file: &Path) -> Result<Kinds, String> {
        if !file.exists() {
            return Ok(Kinds(Vec::new()));
        }
        let text = crate::front::settings()?.json_overlay("kinds", file)?;
        Ok(Kinds::parse(&text))
    }

    /// load_kinds' jq over the overlaid text; a text that is no object holds no kind, as the jq's
    /// to_entries failed and printed none.
    pub fn parse(text: &str) -> Kinds {
        let Some(Value::Obj(pairs)) = json::parse(text.trim()) else {
            return Kinds(Vec::new());
        };
        let or = |v: Option<&Value>, d: &str| match v {
            None | Some(Value::Null | Value::Bool(false)) => d.to_string(),
            Some(v) => v.text(),
        };
        let kinds = pairs
            .into_iter()
            .map(|(name, v)| {
                let cleanup = match v.get("cleanup") {
                    Some(Value::Bool(true)) => "true".into(),
                    Some(Value::Str(s)) => s.clone(),
                    _ => String::new(),
                };
                let k = Kind {
                    rank: or(v.get("rank"), "1"),
                    entry: or(v.get("entry"), ""),
                    enabled: or(v.get("enabled"), "false"),
                    exit: or(v.get("exit"), ""),
                    cleanup,
                };
                (name, k)
            })
            .collect();
        Kinds(kinds)
    }

    /// The kind's place in the order; 1 for a kind the registry does not know.
    pub fn rank_of(&self, kind: &str) -> &str {
        let k = self.0.iter().find(|(n, _)| n == kind);
        k.map_or("1", |(_, k)| k.rank.as_str())
    }

    /// The kind's cleanup value: "true", a pattern, or "" for a kind with none or none known.
    pub fn cleanup(&self, kind: &str) -> String {
        let k = self.0.iter().find(|(n, _)| n == kind);
        k.map(|(_, k)| flat(&k.cleanup)).unwrap_or_default()
    }
}

/// Each text's type from one `notes row parse` (a line in, a line out, the type its first field; "-"
/// is none), a newline in a text read as a space. None, said once, when the parse fails or answers
/// short: the caller then knows no kind, and parses a row again when it reads its kind.
pub fn row_kinds(texts: &[&str]) -> Option<Vec<String>> {
    if texts.is_empty() {
        return Some(Vec::new());
    }
    let input: String = texts.iter().map(|t| t.replace('\n', " ") + "\n").collect();
    let r = sys::read(&["notes", "row", "parse"], Some(&input));
    let kinds: Vec<String> = r
        .out
        .split('\n')
        .map(|l| match l.split('\t').next().unwrap_or("") {
            "-" => String::new(),
            k => k.to_string(),
        })
        .collect();
    if !r.ok() || r.out.is_empty() || kinds.len() != texts.len() {
        say(
            sys::TOOL,
            "notes row parse failed or answered short (an old notes? notes-bootstrap --build-only)",
        );
        return None;
    }
    Some(kinds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_print_as_load_kinds_jq_did() {
        let k = Kinds::parse(
            r#"{"fix":{"rank":0,"entry":"/one-shot","enabled":true,"exit":"pr","cleanup":true},
                "docs":{"cleanup":"^(tidy|drop)\\b","entry":""},"odd":{"rank":2.5,"enabled":null,"exit":"a\tb"}}"#,
        );
        let got: Vec<String> = k.0.iter().map(|(n, k)| k.line(n)).collect();
        assert_eq!(
            got,
            [
                "fix\t0\t/one-shot\ttrue\tpr\ttrue",
                "docs\t1\t-\tfalse\t-\t^(tidy|drop)\\b",
                "odd\t2.5\t-\tfalse\ta b\t-",
            ]
        );
        assert_eq!(k.cleanup("fix"), "true");
        assert_eq!(k.cleanup("docs"), "^(tidy|drop)\\b");
        // NEGATIVE CONTROLS: a kind with no cleanup, one the registry lacks, and a registry that is no object
        assert_eq!(k.cleanup("odd"), "");
        assert_eq!(k.cleanup("feat"), "");
        assert!(Kinds::parse("[1]").0.is_empty());
        assert!(Kinds::parse("{broken").0.is_empty());
    }

    #[test]
    fn no_registry_file_is_no_kind_and_no_overlay_read() {
        let k = Kinds::load(Path::new("/nonexistent/kinds.json")).unwrap();
        assert!(k.0.is_empty());
    }

    #[test]
    fn no_texts_parse_nothing_and_run_no_notes() {
        assert_eq!(row_kinds(&[]), Some(Vec::new()));
    }
}
