//! A red that an earlier merged PR fixed came back, so that fix missed: the PR that fixes it again names that PR on a
//! `Came back: #N` line and adds to a test or check, which fails if the fault returns a third time (the global CLAUDE.md,
//! No Workarounds). In the 7 days to 2026-12-31, 16 merged red fixes were a second fix of one red, and nothing read the line.
//! Two fixes are of one red by `red_fix`'s key, the one `fleet-bench reds` counts "came back" by, over the same
//! days (REDS_DAYS). Not asked: an item not tagged `red`, a first fix, a later PR of an item whose first PR merged (the
//! one that landed first carried both), and a PR of reverts only, which puts back what was there. A watch or alert
//! definition is no check here: fix-red never lets a fix change its alarm. A queue or diff it cannot read stops the landing.

use super::ctx::{git_for, has_word, Ctx};
use super::{fail, Gate};
use crate::item_prs::prkeys;
use crate::land::body;
use crate::red_fix;
use fleet_base::json::{self, Value};

const STEP: &str = "comeback";

// gate: al-comeback-gate
pub fn gate(c: &Ctx) -> Gate {
    if !has_word(&c.of("tags"), "red") || !c.of("merged").is_empty() {
        return Ok(());
    }
    let items = recent().or_else(unread)?;
    let fix = red_fix::earlier(&c.it, &items, &c.bare_ref()).or_else(unread)?;
    let Some(fix) = fix else {
        println!("comeback: no earlier merged fix of this red");
        return Ok(());
    };
    let mb = git_for(STEP, &["merge-base", "HEAD", &c.onto()])?;
    let mb = mb.trim();
    let range = format!("{mb}..HEAD");
    if reverts(&git_for(
        STEP,
        &["log", "--no-merges", "--format=%B%x00", &range],
    )?) {
        println!("comeback: this PR only reverts");
        return Ok(());
    }
    let prs = prkeys(fix);
    let named = named(&c.body, &prs, c.nwo().unwrap_or(""));
    let check = check_in(mb)?;
    if let (true, Some(check)) = (named, &check) {
        println!("comeback: names {}, adds to {check}", prs.join(" "));
        return Ok(());
    }
    // gate: al-comeback-gate
    fail(STEP, refusal(fix, &prs, named, check.is_some()))
}

/// The queue items of the last REDS_DAYS, in every state.
fn recent() -> Result<Vec<Value>, String> {
    let days = crate::var_or("REDS_DAYS", red_fix::DAYS);
    let days: i64 = days
        .parse()
        .map_err(|_| format!("REDS_DAYS is {days:?}, not a whole number"))?;
    let since = fleet_base::clock::local_day(fleet_base::clock::now() - days * 86400);
    let args = [
        "list", "--json", "--cached", "--state", "all", "--since", &since,
    ];
    let r = crate::queue::TOOL.call(&args).run();
    if r.rc != 0 {
        return Err(format!("agent-queue list: exit {}", r.rc));
    }
    json::slurp(&r.out, "agent-queue list")
}

fn unread<T>(why: String) -> Gate<T> {
    // gate: al-comeback-gate
    fail(STEP, format!("the queue is unreadable ({why}), so whether this red was fixed before is unknown. Nothing merged: re-run agent-land"))
}

/// What is missing, and the fix that missed.
fn refusal(fix: &Value, prs: &[String], named: bool, checked: bool) -> String {
    let line = format!("a line \"Came back: {}\" in the PR body (gh pr edit <N> --body-file <file>; no new commit)", prs[0]);
    let test = "a test or check in the diff that fails if the fault returns (a test file, a test in a Rust file's tests module, a lint, a git hook or a CI workflow)";
    let want = match (named, checked) {
        (false, false) => format!("{line}, and {test}"),
        (false, true) => line,
        _ => test.to_string(),
    };
    format!(
        "this red came back: {} ({}) fixed it, finished {}. Read why that fix missed, then add {want}, and re-run agent-land",
        prs.join(" "),
        fix.at("slug").text(),
        fix.at("finished").text()
    )
}

/// Whether a `Came back:` line of BODY names one of PRS: in full, by its URL, or as `#N` for a PR of this repo (NWO; by
/// its name alone, since a moved repo keeps its PR numbers).
fn named(body: &str, prs: &[String], nwo: &str) -> bool {
    let repo = |r: &str| r.rsplit('/').next().unwrap_or(r).to_lowercase();
    body::texts(body, "Came back").any(|said| {
        let full = prkeys(&Value::Obj(vec![("pr".into(), Value::Str(said.into()))]));
        let bare = |n: &str| {
            let w = said.split(|c: char| !(c.is_alphanumeric() || "#/._-".contains(c)));
            w.map(|w| w.trim_end_matches('.'))
                .any(|w| w.strip_prefix('#') == Some(n))
        };
        prs.iter().any(|p| {
            full.contains(p)
                || p.split_once('#')
                    .is_some_and(|(r, n)| repo(r) == repo(nwo) && bare(n))
        })
    })
}

/// Whether every commit message of LOG (each ended by a NUL) is `git revert`'s; no commit is no revert.
fn reverts(log: &str) -> bool {
    let mut all = log.split('\0').map(str::trim).filter(|m| !m.is_empty());
    let revert = |m: &str| m.contains("This reverts commit ");
    all.next().is_some_and(revert) && all.all(revert)
}

/// The first file with a test or check the diff from MB adds to, None when it has none.
fn check_in(mb: &str) -> Gate<Option<String>> {
    let names = git_for(
        STEP,
        &["diff", "--name-only", "--diff-filter=d", mb, "HEAD"],
    )?;
    for f in names.lines() {
        if !is_check(f) && !f.ends_with(".rs") {
            continue;
        }
        let path = format!(":(top,literal){f}");
        let hunks = git_for(
            STEP,
            &["diff", "-U0", "--no-color", mb, "HEAD", "--", &path],
        )?;
        let hit = if is_check(f) {
            added(&hunks).next().is_some()
        } else {
            let src = git_for(STEP, &["show", &format!("HEAD:{f}")])?;
            tests_from(&src).is_some_and(|t| added(&hunks).any(|end| end >= t))
        };
        if hit {
            return Ok(Some(f.to_string()));
        }
    }
    Ok(None)
}

/// Whether PATH is a test or a check by its place or name: a test directory, a test file's name as its runner finds it, a
/// git hook, a CI workflow, or a `check-`/`lint-` script. A document or a fixture proves nothing alone, and a source file
/// that is only named like one (`check_in.rs`, `test_util.rs`, `src/workflows/run.ts`) is no check.
fn is_check(path: &str) -> bool {
    const DIRS: [&str; 7] = [
        "test",
        "tests",
        "__tests__",
        "spec",
        "specs",
        "e2e",
        ".githooks",
    ];
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let dir = dir.to_lowercase();
    if matches!(ext, "md" | "txt") || dir.split('/').any(|d| d == "fixtures" || d == "testdata") {
        return false;
    }
    let data = matches!(ext, "yaml" | "yml" | "json" | "toml");
    let last = stem.rsplit(['.', '_', '-']).next().unwrap_or(stem);
    let script = matches!(ext, "" | "sh" | "py" | "js" | "mjs");
    ext == "bats"
        || dir.split('/').any(|d| DIRS.contains(&d))
        || matches!(dir.as_str(), ".github/workflows" | ".forgejo/workflows")
        || (!data && matches!(last, "test" | "tests" | "spec"))
        || (ext == "py" && stem.starts_with("test_"))
        || (script && (stem.starts_with("check-") || stem.starts_with("lint-")))
        || stem.ends_with("Test")
        || stem.ends_with("Tests")
}

/// The last line each hunk of a `-U0` diff adds, as the new file numbers it; a hunk that only deletes adds none.
fn added(hunks: &str) -> impl Iterator<Item = usize> + '_ {
    hunks.lines().filter_map(|l| {
        let new = l.strip_prefix("@@ -")?.split(' ').nth(1)?;
        let new = new.strip_prefix('+')?;
        let (at, n) = new.split_once(',').unwrap_or((new, "1"));
        let (at, n): (usize, usize) = (at.parse().ok()?, n.parse().ok()?);
        (n > 0).then(|| at + n - 1)
    })
}

/// The line a Rust source's tests module starts on, None when it has none.
fn tests_from(src: &str) -> Option<usize> {
    let lines: Vec<&str> = src.lines().collect();
    let at = lines
        .windows(2)
        .position(|w| w[0] == "#[cfg(test)]" && w[1].contains("mod ") && w[1].ends_with('{'));
    at.map(|i| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::land::gate::Stop;
    use fleet_base::test_util::calls::Script;

    const RED: &str = "fix(unit): x.service failed: exit-code";

    /// The gate on PR o/r#42 of a red item queued after o/r#7 fixed the same red: BODY, the FILES its diff changes and
    /// its commits' messages LOG.
    fn second_fix(body: &str, files: &str, log: &str) -> (Script, Gate) {
        let fixed = format!(
            r#"{{"slug":"first","title":"{RED}","tags":"red unit","merged":"abc","pr":"o/r#7","queued":"2026-12-27T00:00:00Z","finished":"2026-12-28T00:00:00Z"}}"#
        );
        let s = Script::new();
        s.ok("agent-queue list", &fixed)
            .ok("git merge-base", "5eed\n")
            .ok("git log", log)
            .ok("--name-only", files)
            .ok("git diff -U0", "@@ -1 +1 @@\n-a\n+b\n");
        let got = gate(&item("red unit", "", body));
        (s, got)
    }

    fn item(tags: &str, merged: &str, body: &str) -> Ctx {
        let it = format!(
            r#"{{"slug":"again","title":"{RED}","tags":"{tags}","merged":"{merged}","queued":"2026-12-30T00:00:00Z"}}"#
        );
        Ctx {
            pr_ref: "o/r#42".into(),
            remote: "origin".into(),
            base: "main".into(),
            body: body.into(),
            it: json::parse(&it).unwrap(),
            ..Ctx::default()
        }
    }

    fn refused(got: Gate) -> String {
        match got {
            Err(Stop::Fail(STEP, why)) => why,
            other => panic!("not a comeback failure: {other:?}"),
        }
    }

    #[test]
    fn a_second_fix_of_one_red_needs_the_line_and_a_test() {
        let (line, test) = ("a line \"Came back: o/r#7\"", "a test or check in the diff");
        let why = refused(second_fix("The change.", "src/a.sh\n", "fix: x\n\0").1);
        assert!(
            why.starts_with("this red came back: o/r#7 (first) fixed it, finished 2026-12-28"),
            "{why}"
        );
        assert!(why.contains(line) && why.contains(test), "{why}");
        let named = "The change.\nCame back: #7, it missed the retry\n";
        let why = refused(second_fix(named, "src/a.sh\n", "fix: x\n\0").1);
        assert!(!why.contains(line) && why.contains(test), "{why}");
        let files = "src/a.sh\ntests/unit/a.bats\n";
        let why = refused(second_fix("The change.", files, "fix: x\n\0").1);
        assert!(why.contains(line) && !why.contains(test), "{why}");
        assert_eq!(second_fix(named, files, "fix: x\n\0").1, Ok(()));
    }

    #[test]
    fn a_pr_of_reverts_alone_needs_neither() {
        let log = "Revert \"x\"\n\nThis reverts commit abc.\n\0";
        assert_eq!(second_fix("The change.", "src/a.sh\n", log).1, Ok(()));
    }

    #[test]
    fn a_first_fix_lands_with_no_git_read_and_an_unreadable_queue_refuses() {
        let s = Script::new();
        s.ok("agent-queue list", "")
            .on("agent-queue list", 1, "", "");
        assert_eq!(gate(&item("red unit", "", "")), Ok(()));
        assert_eq!(s.count("git "), 0);
        let why = refused(gate(&item("red unit", "", "")));
        assert!(
            why.starts_with("the queue is unreadable (agent-queue list: exit 1)"),
            "{why}"
        );
    }

    #[test]
    fn an_item_not_red_or_with_a_pr_already_merged_is_not_asked() {
        let s = Script::new();
        for (tags, merged) in [("unit", ""), ("redo unit", ""), ("red unit", "abc")] {
            assert_eq!(gate(&item(tags, merged, "")), Ok(()), "{tags} {merged}");
        }
        assert_eq!(s.count("agent-queue"), 0);
    }

    #[test]
    fn a_came_back_line_names_the_fix_in_full_by_url_or_by_its_number_in_this_repo() {
        let prs = ["new/r.x#7".to_string()];
        for (body, nwo, want) in [
            ("Came back: #7, it missed the retry", "New/r.x", true),
            ("text\n- Came back: #7.", "old/r.x", true),
            ("Came back: New/r.x#7", "o/other", true),
            (
                "Came back: https://github.com/new/r.x/pull/7",
                "o/other",
                true,
            ),
            ("Came back: #7", "o/other", false),
            ("Came back: #77", "new/r.x", false),
            ("Came back: other/r#7", "new/r.x", false),
            ("It came back after #7", "new/r.x", false),
            ("Came back:", "new/r.x", false),
        ] {
            assert_eq!(named(body, &prs, nwo), want, "{body} in {nwo}");
        }
    }

    #[test]
    fn only_a_branch_of_reverts_alone_is_a_revert() {
        let r = "Revert \"x\"\n\nThis reverts commit abc.\n\0";
        assert!(reverts(r));
        assert!(reverts(&format!("{r}\n{r}")));
        assert!(!reverts(&format!("{r}\nfix: more\n\0")));
        assert!(!reverts(""));
    }

    #[test]
    fn a_test_or_check_is_known_by_its_place_or_name() {
        for p in [
            "tests/unit/a.bats",
            "src/a.spec.ts",
            "Assets/Tests/Foo.cs",
            "FooTests.cs",
            "test_a.py",
            "src/flow_tests.rs",
            "pkg/a_test.go",
            "scripts/check-images.sh",
            ".github/workflows/ci.yml",
            ".githooks/pre-push",
        ] {
            assert!(is_check(p), "{p}");
        }
        for p in [
            "src/latest.py",
            "src/checks.rs",
            "src/check_in.rs",
            "src/lint-rules.rs",
            "src/test_util.rs",
            "src/workflows/run.ts",
            "deploy/job-spec.yaml",
            "tests/README.md",
            "tests/fixtures/a.json",
            "config/watches/queue-held.yaml",
            "apps/health-check.yaml",
        ] {
            assert!(!is_check(p), "{p}");
        }
    }

    #[test]
    fn a_rust_file_counts_only_for_lines_added_in_its_tests_module() {
        let src =
            "fn a() {}\n#[cfg(test)]\nfn helper() {}\n\n#[cfg(test)]\nmod tests {\n    x\n}\n";
        assert_eq!(tests_from(src), Some(5));
        assert_eq!(tests_from("#[cfg(test)]\nmod tests;\n"), None);
        let ends = |h: &str| added(h).collect::<Vec<_>>();
        assert_eq!(
            ends("@@ -1 +1 @@ fn\n-a\n+b\n@@ -5,0 +6,2 @@\n+x\n+y\n"),
            [1, 7]
        );
        assert_eq!(ends("@@ -7,2 +6,0 @@\n-x\n-y\n"), Vec::<usize>::new());
    }
}
