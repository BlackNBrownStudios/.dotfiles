//! project-map: add a project to the registry in one step, check the registry's integrity, and
//! list the forge each registered checkout lands on. Usage: notes-cli docs/projects.md, "Project verbs".
//!
//! `add`: `--repo` makes the project part of a registered repo, `--repo-dir` makes it that
//! checkout; with neither, a key `paths` already holds gains its type and lab, or the project has
//! no code. With `--lab` it scaffolds the lab project; then it regenerates the anchor and runs
//! the doctor. The edit is left uncommitted in the private checkout ([`splice`] keeps its
//! layout); a failed lab scaffold reverts it. `--scaffold` first cuts the code from the type's
//! template ([`scaffold`]), and last prints the stage check's rows.
//!
//! `doctor`: referential integrity for the map, PASS/FAIL/WARN/SKIP lines, exit 1 on a FAIL
//! ([`doctor`]).
//!
//! `forges`: one row per checkout in `paths`: the forge its PRs land on (agent-core
//! `forge_remote`, the rule agent-land uses), that repo, whether it commits the GitHub mirror
//! workflow, and every remote ([`forges`]).

pub(crate) mod add;
mod doctor;
mod forges;
mod scaffold;
mod splice;

/// `--help`: the command lines.
const PMAP_USAGE: &str = include_str!("usage.txt");

/// A call refused before anything changed, as the bash tool exited.
const REFUSED: i32 = 2; // mechanism: the exit code callers read as "refused"

/// `project-map: <msg>` on stderr, and the exit of a refused call.
fn die(msg: &str) -> i32 {
    eprintln!("project-map: {msg}");
    REFUSED
}

/// `<path>` in this binary's checkout, where its config and the anchors writer live.
fn checkout_file(path: &str) -> Result<std::path::PathBuf, String> {
    fleet_base::checkout::local().map(|l| agent_core::settings::checkout(&l).join(path))
}

/// The usage on stdout, and `code`.
fn usage(code: i32) -> i32 {
    print!("{PMAP_USAGE}");
    code
}

/// The front's entry: `add`, `doctor`, `forges`, or the usage.
pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("add") => add::run(&args[1..]),
        Some("doctor") => doctor::run(&args[1..]),
        Some("forges") => forges::run(&args[1..]),
        Some("-h" | "--help") => usage(0),
        _ => usage(REFUSED),
    }
}
