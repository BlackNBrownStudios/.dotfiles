//! The one parse of a plan's `## Phases` checklist in Rust, twin of `.local/lib/plan-phases.sh`
//! (`_PLAN_PHASES_AWK`, `_PLAN_SUP_AWK`, `plan_phase_key`, `PHASE_LIST_JQ`), which keeps its bash
//! for the readers not yet ported: change both together. `- [x]` landed and `- [-]` deferred count
//! as done, `- [ ]` does not; only unindented items are phases. A superseded plan's open phases
//! are another plan's now: they count as done and list as deferred.

use crate::json::Value;
use std::path::Path;

/// One phase of the checklist: `done`, `deferred` or `open`, and its name (tabs as spaces).
#[derive(Debug, PartialEq)]
pub struct Phase {
    pub state: &'static str,
    pub name: String,
}

/// The file's text, or nothing for a path that is not a file. Bytes that are not UTF-8 read as
/// U+FFFD, as jq reads them.
fn read(file: &str) -> Option<String> {
    let p = Path::new(file);
    if !p.is_file() {
        return None;
    }
    std::fs::read(p)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The file's lines as awk reads its records: split on `\n` alone, so a `\r` stays in the line.
fn records(text: &str) -> impl Iterator<Item = &str> {
    let t = text.strip_suffix('\n').unwrap_or(text);
    t.split('\n').filter(move |_| !text.is_empty())
}

/// POSIX `[[:space:]]`.
fn space(c: char) -> bool {
    matches!(c, ' ' | '\t'..='\r')
}

/// `_PLAN_SUP_AWK`: the first non-blank line under the `# ` title says `Superseded by`, in any case,
/// after any `>`, `*`, `_` or space.
fn superseded_text(text: &str) -> bool {
    let mut titled = false;
    for l in records(text) {
        if !titled {
            titled = l.starts_with("# ");
            continue;
        }
        if l.chars().all(space) {
            continue;
        }
        let l = l.to_lowercase();
        return l
            .trim_start_matches(['>', '*', '_', ' '])
            .starts_with("superseded by");
    }
    false
}

/// plan_superseded: the plan file is there and superseded.
pub fn superseded(file: &str) -> bool {
    read(file).is_some_and(|t| superseded_text(&t))
}

/// A checklist line `[-*] [<mark>] <name>`: its mark and name, else nothing.
fn tick(l: &str) -> Option<(u8, &str)> {
    let b = l.as_bytes();
    let ok = b.len() >= 6
        && matches!(b[0], b'-' | b'*')
        && &b[1..3] == b" ["
        && matches!(b[3], b'x' | b'X' | b'-' | b' ')
        && &b[4..6] == b"] ";
    ok.then(|| (b[3], &l[6..]))
}

/// The awk's list mode over a plan's text: each phase in file order. With `sup`, an open phase
/// lists as deferred.
fn phases_text(text: &str, sup: bool) -> Vec<Phase> {
    let mut inp = false;
    let mut out = Vec::new();
    for l in records(text) {
        if let Some(h) = l.strip_prefix("## ") {
            inp = h
                .strip_prefix("Phases")
                .is_some_and(|r| r.is_empty() || r.starts_with(space));
            continue;
        }
        let Some((mark, name)) = tick(l).filter(|_| inp) else {
            continue;
        };
        let state = match mark {
            b' ' if sup => "deferred",
            b' ' => "open",
            b'-' => "deferred",
            _ => "done",
        };
        out.push(Phase {
            state,
            name: name.replace('\t', " "),
        });
    }
    out
}

/// The phases of the plan file, nothing for one that is not there. `sup` reads it superseded
/// when it is (plan_phase_list); off, every unchecked phase is open (plan_phase_key).
pub fn phases(file: &str, sup: bool) -> Vec<Phase> {
    read(file).map_or_else(Vec::new, |t| phases_text(&t, sup && superseded_text(&t)))
}

/// plan_phases: `[done, total, first unchecked]`, the first one whose name is not empty, or `-`;
/// `[-, -, -]` for no file, no `## Phases` section or no checklist line in it.
pub fn counts(file: &str) -> [String; 3] {
    let ps = phases(file, true);
    if ps.is_empty() {
        return ["-".into(), "-".into(), "-".into()];
    }
    let done = ps.iter().filter(|p| p.state != "open").count();
    let next = ps
        .iter()
        .find(|p| p.state == "open" && !p.name.is_empty())
        .map_or("-", |p| p.name.as_str());
    [done.to_string(), ps.len().to_string(), next.to_string()]
}

/// The leading run of ASCII digits in `s`, by its length.
fn digits(s: &str) -> usize {
    s.bytes().take_while(u8::is_ascii_digit).count()
}

/// After `P`/`p`: `<digits>` then the end or a byte that is not an ASCII letter or digit.
fn ends_word(s: &str, at: usize) -> bool {
    s.as_bytes()
        .get(at)
        .is_none_or(|c| !c.is_ascii_alphanumeric())
}

/// A sub-phase label: `3b.`, `3b:` or `3b)` leading the name, or `P3b` as a word.
fn sub_label(name: &str) -> Option<&str> {
    let b = name.as_bytes();
    let d = digits(name);
    if d > 0
        && b.get(d).is_some_and(u8::is_ascii_lowercase)
        && b.get(d + 1).is_some_and(|c| b".:)".contains(c))
    {
        return Some(&name[..=d]);
    }
    let rest = name.strip_prefix(['P', 'p'])?;
    let d = digits(rest);
    let lettered = d > 0 && rest.as_bytes().get(d).is_some_and(u8::is_ascii_lowercase);
    (lettered && ends_word(rest, d + 1)).then(|| &rest[..=d])
}

/// A numbered label, `P3` as a word.
fn number_label(name: &str) -> Option<f64> {
    let rest = name.strip_prefix(['P', 'p'])?;
    let d = digits(rest);
    (d > 0 && ends_word(rest, d)).then(|| rest[..d].parse().ok())?
}

/// PHASE_LIST_JQ's numbering over phases: each `{state, name, n}`, `n` a sub-phase's label (a
/// string, which takes no place), else its `P<n>` label, else its place among the rest.
pub fn numbered(ps: &[Phase]) -> Vec<Value> {
    let mut pos = 0.0;
    ps.iter()
        .map(|p| {
            let n = match sub_label(&p.name) {
                Some(l) => Value::Str(l.to_string()),
                None => {
                    pos += 1.0;
                    Value::Num(number_label(&p.name).unwrap_or(pos))
                }
            };
            Value::obj(vec![
                ("state", Value::Str(p.state.to_string())),
                ("name", Value::Str(p.name.clone())),
                ("n", n),
            ])
        })
        .collect()
}

/// plan_phase_list: the plan's phases numbered, `[]` for no file.
pub fn phase_list(file: &str) -> Vec<Value> {
    numbered(&phases(file, true))
}

/// `name` without the PR references a landed tick appends: the trailing run of `(...#N...)` groups
/// with no parens inside, each with the space before it, and the space after the last; the whole
/// name for none (plan_phase_key's sed).
fn unticked(name: &str) -> &str {
    let mut end = name.trim_end_matches(space).len();
    let mut cut = None;
    while name[..end].ends_with(')') {
        let Some(open) = name[..end - 1].rfind(['(', ')']) else {
            break;
        };
        let inner = &name[open + 1..end - 1];
        let refd = inner
            .match_indices('#')
            .any(|(i, _)| inner[i + 1..].starts_with(|c: char| c.is_ascii_digit()));
        if name.as_bytes()[open] != b'(' || !refd {
            break;
        }
        end = name[..open].trim_end_matches(space).len();
        cut = Some(end);
    }
    cut.map_or(name, |c| &name[..c])
}

/// plan_phase_key: its phase names without their PR references, nothing for a plan with fewer than
/// two phases, too few to tell two plans apart.
pub fn phase_key(file: &str) -> Vec<String> {
    let ps = phases(file, false);
    if ps.len() < 2 {
        return Vec::new();
    }
    ps.iter().map(|p| unticked(&p.name).to_string()).collect()
}

/// The `<path>.md` a stub line names after `Phase N of `: `~` or `/`, then the longest run before
/// any `(` or `:` that ends in `.md`, as plan_pointer's sed reads it.
fn pointed(rest: &str) -> Option<&str> {
    if !rest.starts_with(['~', '/']) {
        return None;
    }
    let run = rest[1..].find(['(', ':']).map_or(rest.len(), |i| i + 1);
    rest[1..run].rfind(".md").map(|i| &rest[..i + 4])
}

/// plan_pointer: `(canonical plan, N)` when `file` is a pointer stub, a file of at most 40 lines
/// whose first 8 hold a line `Phase N of <path>.md` (agent-queue writes one into ~/.claude*/plans/)
/// whose plan exists (`~` read as `home`); else None. The queue items name the canonical plan and
/// hold its phase numbers, so a stub's open phase is the canonical's phase N. 2026-11-14: three
/// sessions with a stub read LANDED, next phase, while their phases were queue items. The bash
/// twin in plan-phases.sh keeps its other callers: change both together.
pub fn pointer(file: &str, home: &str) -> Option<(String, u64)> {
    let text = read(file)?;
    if text.matches('\n').count() > 40 {
        return None;
    }
    let (n, path) = records(&text).take(8).find_map(|l| {
        let rest = l.strip_prefix("Phase ")?;
        let d = rest.bytes().take_while(u8::is_ascii_digit).count();
        let path = pointed(rest[d..].strip_prefix(" of ").filter(|_| d > 0)?)?;
        Some((rest[..d].parse::<u64>().ok()?, path))
    })?;
    let path = match path.strip_prefix('~') {
        Some(r) => format!("{home}{r}"),
        None => path.to_string(),
    };
    if !Path::new(&path).is_file() {
        return None;
    }
    let real = std::fs::canonicalize(&path).map_or(path, |r| r.to_string_lossy().into_owned());
    Some((real, n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn plan(s: &Scratch, name: &str, body: &str) -> String {
        let p = s.0.join(name);
        write(&p, body);
        p.to_string_lossy().into_owned()
    }

    fn json(v: &[Value]) -> String {
        Value::Arr(v.to_vec()).to_json()
    }

    #[test]
    fn counts_reads_only_the_phases_section() {
        let s = Scratch::new("plans-counts");
        let f = plan(
            &s,
            "a.md",
            "# A\n- [ ] not a phase\n## Phases\n- [x] one (#1)\n- [-] two\n  - [ ] a step\n* [X] three\n- [ ] four\n- [ ] five\n## Results\n- [ ] after\n",
        );
        assert_eq!(counts(&f), ["3", "5", "four"].map(String::from));
        let none = plan(&s, "b.md", "# B\n## Phases\nprose only\n");
        assert_eq!(counts(&none), ["-", "-", "-"].map(String::from));
        assert_eq!(
            counts("/no/such/plan.md"),
            ["-", "-", "-"].map(String::from)
        );
        let crlf = plan(&s, "c.md", "# C\r\n## Phases\r\n- [ ] one\r\n- [x] two\r\n");
        assert_eq!(counts(&crlf), ["1", "2", "one\r"].map(String::from));
        let blank = plan(&s, "d.md", "## Phases\n- [ ] \n- [ ] real\n");
        assert_eq!(counts(&blank), ["0", "2", "real"].map(String::from));
        let headed = plan(
            &s,
            "e.md",
            "## Phases (P1-P3)\n- [ ] one\n## Phasesx\n- [ ] no\n",
        );
        assert_eq!(counts(&headed), ["0", "1", "one"].map(String::from));
    }

    #[test]
    fn a_superseded_plan_has_no_open_phase() {
        let s = Scratch::new("plans-sup");
        let f = plan(
            &s,
            "a.md",
            "# A\n\n> **Superseded by** b.md\n## Phases\n- [ ] one\n- [x] two\n",
        );
        assert!(superseded(&f));
        assert_eq!(counts(&f), ["2", "2", "-"].map(String::from));
        assert_eq!(
            json(&phase_list(&f)),
            r#"[{"state":"deferred","name":"one","n":1},{"state":"done","name":"two","n":2}]"#
        );
        let late = plan(
            &s,
            "b.md",
            "# B\nfirst line\nSuperseded by c.md\n## Phases\n- [ ] one\n",
        );
        assert!(!superseded(&late));
        let untitled = plan(&s, "c.md", "Superseded by d.md\n");
        assert!(!superseded(&untitled));
        assert_eq!(phase_key(&f), ["one", "two"]);
    }

    #[test]
    fn phase_list_numbers_labels_and_places() {
        let s = Scratch::new("plans-list");
        let f = plan(
            &s,
            "a.md",
            "## Phases\n- [x] P4 four\n- [ ] 4b. sub\n- [ ] P4c: sub\n- [ ] plain\n- [-] P2P sync\n- [ ] p10 ten\n",
        );
        assert_eq!(
            json(&phase_list(&f)),
            concat!(
                r#"[{"state":"done","name":"P4 four","n":4},{"state":"open","name":"4b. sub","n":"4b"},"#,
                r#"{"state":"open","name":"P4c: sub","n":"4c"},{"state":"open","name":"plain","n":2},"#,
                r#"{"state":"deferred","name":"P2P sync","n":3},{"state":"open","name":"p10 ten","n":10}]"#
            )
        );
        assert_eq!(json(&phase_list("/no/such/plan.md")), "[]");
    }

    #[test]
    fn phase_key_drops_the_pr_ticks() {
        let s = Scratch::new("plans-key");
        let f = plan(
            &s,
            "a.md",
            "## Phases\n- [x] one (#2651)\n- [x] two (o/r#5, #6) (#7)  \n- [ ] three (see notes)\n- [ ] four (a)(#9)\n",
        );
        assert_eq!(
            phase_key(&f),
            ["one", "two", "three (see notes)", "four (a)"]
        );
        let one = plan(&s, "b.md", "## Phases\n- [ ] only\n");
        assert!(phase_key(&one).is_empty());
    }

    #[test]
    fn pointer_reads_a_short_stub_through_to_its_plan() {
        let s = Scratch::new("plans-pointer");
        let canon = plan(&s, "canon.md", "## Phases\n- [ ] one\n");
        let home = s.0.to_string_lossy().into_owned();
        let stub = plan(
            &s,
            "stub.md",
            "# stub\n\nPhase 07 of ~/canon.md (see: it.md): go\n",
        );
        assert_eq!(pointer(&stub, &home), Some((canon.clone(), 7)));
        let abs = plan(&s, "abs.md", &format!("Phase 3 of {canon}: run\n"));
        assert_eq!(pointer(&abs, "/nowhere"), Some((canon.clone(), 3)));
        // a plan that is not there, a line past the eighth, a long file and no number read as none
        let gone = plan(&s, "gone.md", "Phase 2 of /no/such/plan.md\n");
        assert_eq!(pointer(&gone, &home), None);
        let late = plan(
            &s,
            "late.md",
            &format!("{}Phase 2 of {canon}\n", "x\n".repeat(8)),
        );
        assert_eq!(pointer(&late, &home), None);
        let long = plan(
            &s,
            "long.md",
            &format!("Phase 2 of {canon}\n{}", "x\n".repeat(40)),
        );
        assert_eq!(pointer(&long, &home), None);
        let bare = plan(&s, "bare.md", &format!("Phase of {canon}\n"));
        assert_eq!(pointer(&bare, &home), None);
        assert_eq!(pointer("/no/such/stub.md", &home), None);
    }
}
