//! A run's job found in its workflow file, and whether a base commit changed it.

use yaml_rust2::{Yaml, YamlLoader};

/// Whether the job GitHub lists as NAME can be the one a workflow titles TITLE: the title itself, the title and a
/// matrix's values ("title (a, b)"), or a title whose `${{ }}` parts stand for any text.
fn fits(title: &str, name: &str) -> bool {
    let Some((first, mut rest)) = title.split_once("${{") else {
        return name.strip_prefix(title).is_some_and(|values| {
            values.is_empty() || (values.starts_with(" (") && values.ends_with(')'))
        });
    };
    let Some(mut name) = name.strip_prefix(first) else {
        return false;
    };
    loop {
        let after = rest.split_once("}}").map_or("", |(_, after)| after);
        let Some((text, next)) = after.split_once("${{") else {
            return name.ends_with(after);
        };
        let Some(at) = name.find(text) else {
            return false;
        };
        name = &name[at + text.len()..];
        rest = next;
    }
}

/// What the workflow at PATH says of the job GitHub lists as NAME: its block, aliases resolved, and for a job of a
/// called workflow ("caller / job") the caller's block and the called job's. Several when the name fits several, none
/// when no job has it or READ finds no file. Err is a file that is not YAML.
fn blocks(read: &dyn Fn(&str) -> String, path: &str, name: &str) -> Result<Vec<Yaml>, String> {
    let docs = YamlLoader::load_from_str(&read(path)).map_err(|e| format!("{path}: {e}"))?;
    let Some(jobs) = docs.first().and_then(|d| d["jobs"].as_hash()) else {
        return Ok(Vec::new());
    };
    let (mut exact, mut fitting) = (Vec::new(), Vec::new());
    for (key, job) in jobs {
        let title = job["name"].as_str().or(key.as_str()).unwrap_or("");
        let Some(uses) = job["uses"].as_str() else {
            if title == name {
                exact.push(job.clone());
            } else if fits(title, name) {
                fitting.push(job.clone());
            }
            continue;
        };
        for (at, sep) in name.match_indices(" / ") {
            if !fits(title, &name[..at]) {
                continue;
            }
            fitting.push(job.clone());
            if let Some(called) = uses.strip_prefix("./") {
                fitting.extend(blocks(read, called, &name[at + sep.len()..])?);
            }
        }
    }
    Ok(if exact.is_empty() { fitting } else { exact })
}

/// Whether the job GitHub lists as NAME, of the workflow at PATH, reads otherwise in AFTER than in BEFORE. A job BEFORE
/// does not have is the head's own, so no base commit changed it.
pub(super) fn moved(
    before: &dyn Fn(&str) -> String,
    after: &dyn Fn(&str) -> String,
    path: &str,
    name: &str,
) -> Result<bool, String> {
    let was = blocks(before, path, name)?;
    Ok(!was.is_empty() && was != blocks(after, path, name)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WF: &str = "jobs:
  a:
    name: unit
    runs-on: &pool light
    steps: [{run: one}]
  b:
    runs-on: *pool
    steps: [{run: two}]
  c:
    name: shard ${{ matrix.n }} of ${{ matrix.of }}
    runs-on: big
  d:
    uses: ./.github/workflows/called.yml
";
    const CALLED: &str = "jobs:\n  e:\n    runs-on: old\n  f:\n    runs-on: old\n";

    /// Whether NAME moved when FROM became TO in the workflow and the one it calls.
    fn edit(name: &str, from: &str, to: &str) -> bool {
        let text = |p: &str| if p == "w.yml" { WF } else { CALLED }.to_string();
        let edited = |p: &str| text(p).replace(from, to);
        assert!(from.is_empty() || edited("w.yml") != WF || edited("c") != CALLED);
        moved(&text, &edited, "w.yml", name).unwrap()
    }

    #[test]
    fn only_an_edit_to_the_job_itself_moves_it() {
        assert!(!edit("unit", "two", "three"), "another job's step");
        assert!(!edit("unit", "big", "hosted"), "another job's runner");
        assert!(edit("unit", "one", "three"), "its own step");
        assert!(edit("unit", "light", "hosted"), "its runner");
        assert!(edit("b", "light", "hosted"), "its runner, by alias");
        assert!(edit("unit", "name: unit", "name: units"), "renamed");
        assert!(!edit("new", "light", "hosted"), "a job the base lacks");
    }

    #[test]
    fn a_called_workflows_job_moves_with_its_caller_or_its_own_block() {
        assert!(edit(
            "d / e",
            "  e:\n    runs-on: old",
            "  e:\n    runs-on: new"
        ));
        assert!(!edit(
            "d / f",
            "  e:\n    runs-on: old",
            "  e:\n    runs-on: new"
        ));
        assert!(edit(
            "d / f",
            "called.yml",
            "other.yml\n    with: {pool: x}"
        ));
    }

    #[test]
    fn a_listed_name_fits_its_title_a_matrix_suffix_or_an_expression() {
        assert!(fits("unit", "unit") && fits("unit", "unit (1, x)"));
        assert!(!fits("unit", "units") && !fits("unit", "unit tests"));
        let shard = "shard ${{ matrix.n }} of ${{ matrix.of }}";
        assert!(fits(shard, "shard 2 of 4") && !fits(shard, "shard 2"));
        assert!(fits("t (${{ matrix.s }})", "t (ui)") && !fits("t (${{ matrix.s }})", "t (ui"));
        assert!(edit("shard 2 of 4", "big", "hosted"));
    }

    #[test]
    fn an_exact_title_wins_over_one_that_only_fits() {
        let text = |_: &str| {
            "jobs:\n  a:\n    name: Checks\n    runs-on: x\n  b:\n    name: Checks (lint)\n    runs-on: y\n".to_string()
        };
        let edited = |p: &str| text(p).replace("runs-on: x", "runs-on: z");
        assert!(!moved(&text, &edited, "w.yml", "Checks (lint)").unwrap());
        assert!(moved(&text, &edited, "w.yml", "Checks").unwrap());
    }

    #[test]
    fn a_file_that_is_not_yaml_is_an_error_naming_it() {
        let (text, bad) = (|_: &str| WF.to_string(), |_: &str| "a: [".to_string());
        let err = moved(&text, &bad, "w.yml", "unit").unwrap_err();
        assert!(err.starts_with("w.yml: "), "{err}");
    }
}
