//! The one prompt renderer. A model call's instructions are a template file named by its conf's
//! PROMPT (content is data, ~/.local/src/docs/layout.md), and the caller that makes the call fills
//! in the run's values, so every template means the same thing:
//!
//!   {{name}}              the value of `name`; one with no value is an error
//!   {{#name}}..{{/name}}  the text between, kept only when `name` is not empty
//!   {{^name}}..{{/name}}  the text between, kept only when `name` is empty
//!   {{> path}}            the text of another file, relative to this one (its trailing newlines dropped)
//!
//! A value is never read as template: a row whose text holds `{{x}}` is passed as it is. A section
//! cannot hold a section of the same name. The file's trailing newlines are dropped and a value's are
//! kept, so `text)\n{{open}}` with an empty open ends in a newline.
//!
//! [`sha`] is the version judge-eval scores a lane by (judges.md): the git blob hash of the file with
//! its includes in place, so a file with no include hashes as `git hash-object` does, and a change to
//! an included rule is a new prompt for every template that includes it. Its bash callers reach it
//! through `agent-core prompt` ([`crate::core_cli`]).

use agent_core::trim_newlines;
use fleet_base::text::find;
use std::path::Path;

/// How deep `{{> path}}` includes nest before a file is refused as a cycle.
const INCLUDE_DEPTH: usize = 8; // mechanism: a cycle guard, deeper than any real include chain

/// A prompt file's bytes with each `{{> path}}` replaced by that file's text, relative to the file
/// and its trailing newlines dropped. Err says why: not a readable file, an unclosed include, or
/// nesting past INCLUDE_DEPTH.
pub fn expand(file: &Path) -> Result<Vec<u8>, String> {
    expand_at(file, 0)
}

fn expand_at(file: &Path, depth: usize) -> Result<Vec<u8>, String> {
    let shown = file.display();
    if depth > INCLUDE_DEPTH {
        return Err(format!(
            "prompt: {shown}: includes nest past {INCLUDE_DEPTH} (a cycle?)"
        ));
    }
    let bytes = file
        .is_file()
        .then(|| std::fs::read(file).ok())
        .flatten()
        .ok_or_else(|| format!("prompt: {shown} is not a readable file"))?;
    // a shell value cannot hold a NUL, so a template stops at the first one
    let mut t = &bytes[..bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len())];
    let mut out = Vec::new();
    while let Some(at) = find(t, b"{{>") {
        out.extend_from_slice(&t[..at]);
        let rest = &t[at + 3..];
        let Some(end) = find(rest, b"}}") else {
            return Err(format!(
                "prompt: {shown}: an include is not closed with }}}}"
            ));
        };
        let inc = String::from_utf8_lossy(&rest[..end]);
        let dir = file.parent().unwrap_or(Path::new(""));
        let body = expand_at(&dir.join(inc.trim()), depth + 1)?;
        out.extend_from_slice(trim_newlines(&body));
        t = &rest[end + 2..];
    }
    out.extend_from_slice(t);
    Ok(out)
}

/// The git blob hash of `bytes`, as `git hash-object --stdin` prints it.
pub fn blob_sha(bytes: &[u8]) -> String {
    let mut b = format!("blob {}\0", bytes.len()).into_bytes();
    b.extend_from_slice(bytes);
    fleet_base::sha1::hex(&b)
}

/// The prompt version of `file`: the blob hash of its expanded text.
pub fn sha(file: &Path) -> Result<String, String> {
    expand(file).map(|b| blob_sha(&b))
}

/// `[a-z][a-z0-9_]*`, the only names a tag may use.
fn is_name(n: &[u8]) -> bool {
    n.first().is_some_and(u8::is_ascii_lowercase)
        && n.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// A tag's kind (`#`, `^`, `/` or none for a value) and its name.
fn split_tag(tag: &[u8]) -> (Option<u8>, &[u8]) {
    match tag.first() {
        Some(c @ (b'#' | b'^' | b'/')) => (Some(*c), &tag[1..]),
        _ => (None, tag),
    }
}

/// The variable names the expanded text uses, each once, in first-use order. An empty list is plain
/// text, which may reach a model as it is; a template must be filled by its caller first.
pub fn vars(text: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut t = text;
    while let Some(at) = find(t, b"{{") {
        t = &t[at + 2..];
        let Some(end) = find(t, b"}}") else { break };
        let (_, n) = split_tag(&t[..end]);
        if is_name(n) {
            let n = String::from_utf8_lossy(n).into_owned();
            if !out.contains(&n) {
                out.push(n);
            }
            t = &t[end + 2..];
        }
    }
    out
}

/// The template `file` filled from `val`, which gives a name's value or None when it has none.
pub fn render<'a>(file: &Path, val: impl Fn(&str) -> Option<&'a [u8]>) -> Result<Vec<u8>, String> {
    let shown = file.display();
    let bytes = expand(file)?;
    let mut t = trim_newlines(&bytes);
    let mut out = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    while let Some(at) = find(t, b"{{") {
        out.extend_from_slice(&t[..at]);
        t = &t[at + 2..];
        let Some(end) = find(t, b"}}") else {
            return Err(format!("prompt: {shown}: a {{{{ is not closed with }}}}"));
        };
        let tag = String::from_utf8_lossy(&t[..end]).into_owned();
        let (kind, n) = split_tag(&t[..end]);
        t = &t[end + 2..];
        // a name is ASCII, so it is valid UTF-8
        let Some(n) = is_name(n).then(|| std::str::from_utf8(n).ok()).flatten() else {
            return Err(format!(
                "prompt: {shown}: {{{{{tag}}}}} is not a variable name"
            ));
        };
        if kind == Some(b'/') {
            if open.last() != Some(&n) {
                return Err(format!(
                    "prompt: {shown}: {{{{/{n}}}}} closes no open section"
                ));
            }
            open.pop();
            continue;
        }
        let Some(v) = val(n) else {
            return Err(format!(
                "prompt: {shown}: {{{{{tag}}}}} has no value (no variable {n} is set)"
            ));
        };
        match kind {
            Some(c @ (b'#' | b'^')) => {
                if (c == b'#') != v.is_empty() {
                    open.push(n);
                } else {
                    t = past_close(t, n).ok_or_else(|| {
                        format!("prompt: {shown}: {{{{{tag}}}}} is not closed with {{{{/{n}}}}}")
                    })?;
                }
            }
            _ => out.extend_from_slice(v),
        }
    }
    if let Some(n) = open.last() {
        return Err(format!("prompt: {shown}: {{{{#{n}}}}} is not closed"));
    }
    out.extend_from_slice(t);
    Ok(out)
}

/// The text after the first `{{/name}}` of `t`, None when it has none: a section not kept.
fn past_close<'t>(t: &'t [u8], n: &str) -> Option<&'t [u8]> {
    let close = format!("{{{{/{n}}}}}");
    find(t, close.as_bytes()).map(|e| &t[e + close.len()..])
}

/// `name=value` records, each ended by a NUL, as a shell caller writes them: the values a render
/// reads. A value cannot hold a NUL, and a later record of a name wins.
pub fn values(input: &[u8]) -> Vec<(&str, &[u8])> {
    let mut out: Vec<(&str, &[u8])> = Vec::new();
    for rec in input.split(|b| *b == 0) {
        let Some(eq) = rec.iter().position(|b| *b == b'=') else {
            continue;
        };
        let Ok(n) = std::str::from_utf8(&rec[..eq]) else {
            continue;
        };
        out.retain(|(k, _)| *k != n);
        out.push((n, &rec[eq + 1..]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn fill(file: &Path, vals: &[(&str, &str)]) -> Result<String, String> {
        render(file, |n| {
            vals.iter()
                .find(|(k, _)| *k == n)
                .map(|(_, v)| v.as_bytes())
        })
        .map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn expand_puts_includes_in_place_and_hashes_as_git_does() {
        let t = Scratch::new("prompt-expand");
        write(&t.0.join("rules/one.md"), "rule one\n\n");
        write(&t.0.join("route.md"), "head\n{{> rules/one.md }}\ntail\n");
        let got = expand(&t.0.join("route.md")).unwrap();
        assert_eq!(got, b"head\nrule one\ntail\n");
        // `printf 'head\nrule one\ntail\n' | git hash-object --stdin`
        assert_eq!(blob_sha(&got), "54dd74099173031ef58ba675f873297493abb5aa");
        assert_eq!(blob_sha(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
        assert_eq!(
            sha(&t.0.join("rules/one.md")).unwrap(),
            blob_sha(b"rule one\n\n")
        );
        write(&t.0.join("open.md"), "a {{> rules/one.md");
        assert!(expand(&t.0.join("open.md"))
            .unwrap_err()
            .contains("not closed"));
        write(&t.0.join("loop.md"), "{{> loop.md}}");
        assert!(expand(&t.0.join("loop.md"))
            .unwrap_err()
            .contains("nest past 8"));
        assert!(expand(&t.0.join("gone.md"))
            .unwrap_err()
            .contains("not a readable file"));
    }

    #[test]
    fn a_changed_include_is_a_new_sha() {
        let t = Scratch::new("prompt-sha");
        write(&t.0.join("rules/r.md"), "v1\n");
        write(&t.0.join("p.md"), "Top\n{{> rules/r.md}}\n");
        let before = sha(&t.0.join("p.md")).unwrap();
        write(&t.0.join("rules/r.md"), "v2\n");
        assert_ne!(sha(&t.0.join("p.md")).unwrap(), before);
    }

    #[test]
    fn a_value_is_text_and_the_files_trailing_newlines_go() {
        let t = Scratch::new("prompt-value");
        let p = t.0.join("p.md");
        write(&p, "Row: {{line}}.\n");
        assert_eq!(
            fill(&p, &[("line", r"a & b \1 {{other}}")]).unwrap(),
            r"Row: a & b \1 {{other}}."
        );
        write(&p, "one\n\ntwo {{x}}\n\n");
        assert_eq!(fill(&p, &[("x", "X")]).unwrap(), "one\n\ntwo X");
        write(&p, "rows:\n{{open}}\n");
        assert_eq!(fill(&p, &[("open", "")]).unwrap(), "rows:\n");
    }

    #[test]
    fn a_section_is_kept_when_its_value_is_not_empty_an_inverted_one_when_it_is() {
        let t = Scratch::new("prompt-section");
        let p = t.0.join("p.md");
        write(
            &p,
            "a{{#on}} on={{on}}{{/on}}{{^on}} off{{/on}} b{{#off}} gone{{/off}}{{^off}} kept{{/off}}.\n",
        );
        assert_eq!(
            fill(&p, &[("on", "yes"), ("off", "")]).unwrap(),
            "a on=yes b kept."
        );
    }

    #[test]
    fn an_include_renders_in_place() {
        let t = Scratch::new("prompt-include");
        write(&t.0.join("rules/r.md"), "Rule {{n}}.\n\n");
        write(&t.0.join("p.md"), "Head.\n{{> rules/r.md}}\nTail.\n");
        assert_eq!(
            fill(&t.0.join("p.md"), &[("n", "1")]).unwrap(),
            "Head.\nRule 1.\nTail."
        );
    }

    #[test]
    fn a_missing_value_a_bad_tag_or_an_unbalanced_section_is_an_error() {
        let t = Scratch::new("prompt-errors");
        let p = t.0.join("p.md");
        write(&p, "x {{missing}}\n");
        assert!(fill(&p, &[]).unwrap_err().contains("has no value"));
        assert_eq!(fill(&p, &[("missing", "")]).unwrap(), "x ");
        for (text, why) in [
            ("{{#v}} open\n", "is not closed"),
            ("close {{/v}}\n", "closes no open section"),
            ("{{_pr_f}}\n", "is not a variable name"),
            ("a {{v\n", "is not closed with }}"),
        ] {
            write(&p, text);
            let e = fill(&p, &[("v", "1")]).unwrap_err();
            assert!(e.contains(why), "{text:?}: {e}");
        }
        write(&p, "{{#v}} skipped, never closed\n");
        assert!(fill(&p, &[("v", "")])
            .unwrap_err()
            .contains("is not closed with {{/v}}"));
    }

    #[test]
    fn vars_names_each_tag_once_through_includes_and_plain_text_has_none() {
        let t = Scratch::new("prompt-vars");
        write(&t.0.join("plain.md"), "Plain text {not a var} {{> }}.\n");
        assert!(vars(&expand(&t.0.join("plain.md")).unwrap_or_default()).is_empty());
        assert!(vars(b"Plain {{Upper}} {{_x}} {{a b}}").is_empty());
        write(&t.0.join("rules/r.md"), "{{#x}}y {{x}}{{/x}}{{^z}}{{/z}}\n");
        write(&t.0.join("p.md"), "{{> rules/r.md}} {{a}}\n");
        assert_eq!(vars(&expand(&t.0.join("p.md")).unwrap()), ["x", "z", "a"]);
    }

    #[test]
    fn values_reads_nul_ended_records_a_later_one_winning() {
        let got = values(b"a=1\0b=x=y\nz\0junk\0a=2\0c=\0");
        assert_eq!(
            got,
            vec![("b", &b"x=y\nz"[..]), ("a", &b"2"[..]), ("c", &b""[..])]
        );
    }
}
