//! The epics document's project read (plan P202): each project the notes
//! stats list (only the one asked for, when one is) with its roadmap, its open ideas and the epic
//! each of its briefs names. The stats go through the run's read cache (sources_read.rs
//! `read_cached`), so another read of the same command line shares the answer. A project whose
//! roadmap cannot be read, or is not one JSON array, is left out and named on stderr.

use super::sources_read::{read_cached, words};
use crate::plans;
use fleet_base::json::Value;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Roadmaps read at once: each is a notes process of about 0.1 to 0.3 s (2 MB for agent-runtime).
const ROADMAP_JOBS: usize = 4; // mechanism: bounds the notes processes one page read starts

/// The commands and the cache the read runs with.
pub struct Reads<'a> {
    /// BENCH_PROJECTS_CMD, words split on blanks; the project, when given, is its last word.
    pub projects_cmd: &'a str,
    /// BENCH_ROADMAP_CMD, run as `<cmd> <project> --json`.
    pub roadmap_cmd: &'a str,
    /// Whether a project with no roadmap goes unsaid: the chain count reads the doc for a count only.
    pub quiet: bool,
    /// BENCH_READ_CACHE, when the run has one.
    pub cache: Option<&'a Path>,
    pub project: Option<&'a str>,
}

/// Each project as `{name, profile, dir, rm, ideas, briefs}`, in the stats' order; an error when
/// the stats cannot be read, or no project is left.
pub fn read(r: &Reads) -> Result<Vec<Value>, String> {
    let mut argv = words(r.projects_cmd);
    argv.extend(r.project.map(String::from));
    // a named project's roadmap is read beside the stats, not after them (ar-8853)
    let (stats, named) = std::thread::scope(|s| {
        let rm = r
            .project
            .map(|p| s.spawn(move || roadmap(r.roadmap_cmd, p)));
        let stats = read_cached(r.cache, &argv);
        (
            stats,
            rm.map(|h| h.join().expect("a roadmap read panicked")),
        )
    });
    let rows = stats_rows(&stats, r.project)
        .ok_or_else(|| format!("epics: the projects could not be read ({})", r.projects_cmd))?;
    let rms = match named {
        Some(rm) => vec![rm; rows.len()],
        None => roadmaps(r.roadmap_cmd, &rows),
    };
    let mut out = Vec::new();
    for ((name, profile, dir), rm) in rows.into_iter().zip(rms) {
        match rm {
            Some(rm) => out.push(project(name, profile, dir, rm)),
            None if r.quiet => {}
            None => eprintln!("fleet-bench: epics: no roadmap for {name}"),
        }
    }
    if out.is_empty() {
        return Err(match r.project {
            Some(p) => {
                format!("epics: no project {p}: not listed, or its roadmap could not be read")
            }
            None => "epics: no project could be read".into(),
        });
    }
    Ok(out)
}

/// `[.name, .profile // "", .dir // ""]` of each listed project, only `project`'s when given; none
/// when the read failed or is not one JSON array.
fn stats_rows(
    read: &(i32, String),
    project: Option<&str>,
) -> Option<Vec<(String, String, String)>> {
    let (0, text) = read else { return None };
    let Value::Arr(all) = fleet_base::json::parse(text)? else {
        return None;
    };
    Some(
        all.iter()
            .filter(|p| project.is_none_or(|n| p.at("name").as_str() == Some(n)))
            .map(|p| (cell(p.at("name")), cell(p.at("profile")), cell(p.at("dir"))))
            .collect(),
    )
}

/// A field as `@tsv` wrote it, with `// ""`'s alternative for null and false.
fn cell(v: &Value) -> String {
    match v {
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    }
}

/// Every project's roadmap, `ROADMAP_JOBS` at a time, in the rows' order.
fn roadmaps(cmd: &str, rows: &[(String, String, String)]) -> Vec<Option<Value>> {
    let next = AtomicUsize::new(0);
    let got = Mutex::new(vec![None; rows.len()]);
    std::thread::scope(|s| {
        for _ in 0..ROADMAP_JOBS.min(rows.len()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((name, ..)) = rows.get(i) else { break };
                let rm = roadmap(cmd, name);
                got.lock().expect("a roadmap read panicked")[i] = rm;
            });
        }
    });
    got.into_inner().expect("a roadmap read panicked")
}

/// `<cmd> <project> --json` when it exits 0 with one JSON array; none else.
fn roadmap(cmd: &str, project: &str) -> Option<Value> {
    let w = words(cmd);
    let (prog, args) = w.split_first()?;
    let o = fleet_base::output(
        Command::new(prog)
            .args(args)
            .args([project, "--json"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()
    .filter(|o| o.status.success())?;
    fleet_base::json::parse(&String::from_utf8_lossy(&o.stdout))
        .filter(|v| matches!(v, Value::Arr(_)))
}

/// One project's object: the roadmap, the open ideas (`- [ ]` lines of `<dir>/ideas.md`) and each
/// brief (`<dir>/docs/briefs/*.md`, in name order) with the epic its `Epic:` line names ("" with none).
fn project(name: String, profile: String, dir: String, rm: Value) -> Value {
    let ideas = std::fs::read(format!("{dir}/ideas.md")).map_or(0, |b| {
        b.split(|&c| c == b'\n')
            .filter(|l| l.starts_with(b"- [ ]"))
            .count()
    });
    let briefs = briefs(&dir)
        .into_iter()
        .map(|file| {
            let epic = std::fs::read(&file)
                .ok()
                .and_then(|b| plans::key_id(&String::from_utf8_lossy(&b), "Epic"))
                .unwrap_or_default();
            Value::obj(vec![("file", Value::Str(file)), ("epic", Value::Str(epic))])
        })
        .collect();
    Value::obj(vec![
        ("name", Value::Str(name)),
        ("profile", Value::Str(profile)),
        ("dir", Value::Str(dir)),
        ("rm", rm),
        ("ideas", Value::Num(ideas as f64)),
        ("briefs", Value::Arr(briefs)),
    ])
}

/// The glob `<dir>/docs/briefs/*.md`: the regular files (a link to one too) whose name ends in
/// `.md` and does not start with a dot, sorted.
fn briefs(dir: &str) -> Vec<String> {
    let at = format!("{dir}/docs/briefs");
    let Ok(rd) = std::fs::read_dir(&at) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".md") && !n.starts_with('.'))
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|n| format!("{at}/{n}"))
        .filter(|f| Path::new(f).is_file())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn stub(s: &Scratch, name: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let f = s.0.join(name);
        write(&f, &format!("#!/usr/bin/env bash\n{body}\n"));
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        f.display().to_string()
    }

    /// A lab dir `game` with ideas and briefs, a stats stub listing game, bare (no dir) and lost (a
    /// roadmap that is no array), and a roadmap stub: (scratch, game's dir, stats cmd, roadmap cmd).
    fn fixture(name: &str) -> (Scratch, std::path::PathBuf, String, String) {
        let s = Scratch::new(name);
        let d = s.0.join("game");
        write(
            &d.join("ideas.md"),
            "- [ ] one\n- [ ] two\n  - [ ] under it\n- [x] done\n",
        );
        write(
            &d.join("docs/briefs/b.md"),
            "# B\n\n```\nEpic: gm-9\n```\nEpic: gm-1 (menus)\n",
        );
        write(&d.join("docs/briefs/a.md"), "# A, no epic\n");
        write(&d.join("docs/briefs/.hidden.md"), "Epic: gm-3\n");
        write(&d.join("docs/briefs/notes.txt"), "Epic: gm-4\n");
        let stats = format!(
            r#"[{{"name":"game","profile":"lab","dir":"{}"}},{{"name":"bare","profile":null}},{{"name":"lost","dir":"/no/such"}}]"#,
            d.display()
        );
        write(&s.0.join("stats.json"), &stats);
        let cat = format!("cat '{}'", s.0.join("stats.json").display());
        let projects = stub(&s, "projects", &cat);
        let roadmap = stub(
            &s,
            "roadmap",
            r#"case "$1 $2" in "game --json") echo '[{"version":"v1"}]';; "bare --json") echo '[]';; *) echo '{}';; esac"#,
        );
        (s, d, projects, roadmap)
    }

    fn read_of(projects: &str, roadmap: &str, project: Option<&str>) -> Result<Vec<Value>, String> {
        read(&Reads {
            projects_cmd: projects,
            roadmap_cmd: roadmap,
            quiet: false,
            cache: None,
            project,
        })
    }

    #[test]
    fn each_project_carries_its_roadmap_ideas_and_brief_epics() {
        let (_s, d, projects, roadmap) = fixture("bench-epic-projects");
        let all = read_of(&projects, &roadmap, None).unwrap();
        let b = d.join("docs/briefs");
        assert_eq!(
            all[0].to_json(),
            format!(
                r#"{{"name":"game","profile":"lab","dir":"{}","rm":[{{"version":"v1"}}],"ideas":2,"briefs":[{{"file":"{}/a.md","epic":""}},{{"file":"{}/b.md","epic":"gm-1"}}]}}"#,
                d.display(),
                b.display(),
                b.display()
            )
        );
        assert_eq!(
            all[1].to_json(),
            r#"{"name":"bare","profile":"","dir":"","rm":[],"ideas":0,"briefs":[]}"#
        );
        // NEGATIVE CONTROL: a roadmap that is no array leaves its project out
        assert_eq!(all.len(), 2, "lost's roadmap is an object");
        assert_eq!(read_of(&projects, &roadmap, Some("bare")).unwrap().len(), 1);
    }

    #[test]
    fn an_unread_stats_list_or_no_project_left_fails_saying_which() {
        let (_s, _d, projects, roadmap) = fixture("bench-epic-projects-fail");
        for p in ["lost", "nope"] {
            assert_eq!(
                read_of(&projects, &roadmap, Some(p)).unwrap_err(),
                format!("epics: no project {p}: not listed, or its roadmap could not be read")
            );
        }
        assert_eq!(
            read_of("false", &roadmap, None).unwrap_err(),
            "epics: the projects could not be read (false)"
        );
        assert_eq!(
            read_of("echo []", &roadmap, None).unwrap_err(),
            "epics: no project could be read"
        );
    }

    #[test]
    fn the_stats_read_shares_the_run_cache_under_bash_key() {
        let s = Scratch::new("bench-epic-projects-cache");
        let cache = s.0.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        // bash's bench_read of `notes projects --stats --json game` left this answer
        let key = fleet_base::sha1::hex(b"notes\0projects\0--stats\0--json\0game\0");
        std::fs::write(
            cache.join(format!("read.{key}.out")),
            r#"[{"name":"game"}]"#,
        )
        .unwrap();
        std::fs::write(cache.join(format!("read.{key}.ok")), "").unwrap();
        let roadmap = stub(&s, "roadmap", "echo '[]'");
        let got = read(&Reads {
            projects_cmd: "notes projects --stats --json",
            roadmap_cmd: &roadmap,
            quiet: false,
            cache: Some(&cache),
            project: Some("game"),
        })
        .unwrap();
        assert_eq!(
            got[0].at("name").text(),
            "game",
            "read from the cache, no notes run"
        );
        // NEGATIVE CONTROL: with no cache the same line runs notes, which lists no project game
        let cold = read(&Reads {
            projects_cmd: "notes projects --stats --json",
            roadmap_cmd: &roadmap,
            quiet: false,
            cache: None,
            project: Some("game"),
        });
        assert!(cold.is_err());
    }
}
