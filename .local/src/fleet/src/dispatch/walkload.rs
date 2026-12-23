//! The board walk's loads that read outside the crate (P257 of the port plan): the gate states and
//! scope holds (load_gates), the kind registry (load_kinds), and each row's
//! kind from the grammar's one home, `notes row parse`, which row-holds and promote read. The
//! walk (candidates.rs) calls them in process, and what stays bash calls them through the ops below.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! gates --hold BIN                       SCOPE_HOLDS (`BIN scopes`), RS, then a `key US state US why US queue US clause` line per gate tag of `agent-queue gate --json --all` (rowfacts gate_lines); exit 1 with why on stdout when a read failed (row-facts.sh)
//! kinds --file F                         `kind TAB rank TAB entry TAB enabled TAB exit TAB cleanup` per kind of F, "-" for empty; exit 78 when F cannot be read or is no JSON object (core.sh)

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
    let g = sys::queue_read(&["gate", "--json", "--all"]);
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
    /// The registry, kinds.json, its one home. No file is no registry: every kind ranks alike,
    /// dispatches and is no cleanup. Err is a file that cannot be read or is no JSON object, which
    /// stops the pass: read as no kinds, it would dispatch the rows of every kind it turns off.
    pub fn load(file: &Path) -> Result<Kinds, String> {
        if !file.exists() {
            return Ok(Kinds(Vec::new()));
        }
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        Kinds::parse(&text).ok_or_else(|| format!("{} is no JSON object", file.display()))
    }

    /// The registry's text; None is a text that is no JSON object.
    pub fn parse(text: &str) -> Option<Kinds> {
        let Some(Value::Obj(pairs)) = json::parse(text.trim()) else {
            return None;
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
        Some(Kinds(kinds))
    }

    /// Whether the registry turns the kind off; one it does not know dispatches.
    pub fn off(&self, kind: &str) -> bool {
        let k = self.0.iter().find(|(n, _)| n == kind);
        k.is_some_and(|(_, k)| k.enabled != "true")
    }

    /// The kind's place in the order; 1 for a kind the registry does not know.
    pub fn rank_of(&self, kind: &str) -> &str {
        let k = self.0.iter().find(|(n, _)| n == kind);
        k.map_or("1", |(_, k)| k.rank.as_str())
    }

    /// The kind as registered, None for one the registry does not name. Its `exit` is "" for one that
    /// opens a PR as any does.
    pub fn get(&self, kind: &str) -> Option<&Kind> {
        self.0.iter().find(|(n, _)| n == kind).map(|(_, k)| k)
    }

    /// The kind's cleanup value: "true", a pattern, or "" for a kind with none or none known.
    pub fn cleanup(&self, kind: &str) -> String {
        let k = self.0.iter().find(|(n, _)| n == kind);
        k.map(|(_, k)| flat(&k.cleanup)).unwrap_or_default()
    }
}

/// Each text's type (row_heads), for a caller that parses many rows at once.
pub fn row_kinds(texts: &[&str]) -> Option<Vec<String>> {
    Some(row_heads(texts)?.into_iter().map(|h| h.kind).collect())
}

/// A row's type and its area, each empty for none.
pub struct RowHead {
    pub kind: String,
    pub area: String,
}

/// Each text's head from one `notes row parse` (a line in, a line out, the type its first field and
/// the area its second; "-" is none), a newline in a text read as a space. None, said once, when the
/// parse fails or answers short: the caller then knows no kind, and parses a row again when it reads
/// its kind.
pub fn row_heads(texts: &[&str]) -> Option<Vec<RowHead>> {
    if texts.is_empty() {
        return Some(Vec::new());
    }
    let input: String = texts.iter().map(|t| t.replace('\n', " ") + "\n").collect();
    let r = sys::read(&["notes", "row", "parse"], Some(&input));
    let field = |f: Option<&str>| f.filter(|k| *k != "-").unwrap_or("").to_string();
    let heads: Vec<RowHead> = r
        .out
        .split('\n')
        .map(|l| {
            let mut fields = l.split('\t');
            RowHead {
                kind: field(fields.next()),
                area: field(fields.next()),
            }
        })
        .collect();
    if !r.ok() || r.out.is_empty() || heads.len() != texts.len() {
        say(
            sys::TOOL,
            "notes row parse failed or answered short (an old notes? notes-bootstrap --build-only)",
        );
        return None;
    }
    Some(heads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_print_as_load_kinds_jq_did() {
        let k = Kinds::parse(
            r#"{"fix":{"rank":0,"entry":"/one-shot","enabled":true,"exit":"pr","cleanup":true},
                "docs":{"cleanup":"^(tidy|drop)\\b","entry":""},"odd":{"rank":2.5,"enabled":null,"exit":"a\tb"}}"#,
        )
        .unwrap();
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
        // NEGATIVE CONTROLS: a kind with no cleanup, and one the registry lacks
        assert_eq!(k.cleanup("odd"), "");
        assert_eq!(k.cleanup("feat"), "");
    }

    #[test]
    fn a_registry_that_is_no_object_is_an_error_not_every_kind_on() {
        let f = std::env::temp_dir().join(format!("kinds-broken-{}.json", std::process::id()));
        for text in ["[1]", "{broken", ""] {
            std::fs::write(&f, text).unwrap();
            let got = Kinds::load(&f).map(|k| k.0.len());
            assert!(got.is_err(), "{text:?} loaded as {got:?}");
        }
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn no_registry_file_is_no_kind() {
        let k = Kinds::load(Path::new("/nonexistent/kinds.json")).unwrap();
        assert!(k.0.is_empty());
    }

    #[test]
    fn no_texts_parse_nothing_and_run_no_notes() {
        assert_eq!(row_kinds(&[]), Some(Vec::new()));
    }
}
