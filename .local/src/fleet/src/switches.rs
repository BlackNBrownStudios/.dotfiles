//! The off list, for agentctl-release-cut and the verbs that run without the bash (adopt-prs, fleet-bench prs):
//! the DISPATCH_OFF_PROJECTS value, the environment's when it is set (a test, a hand override, empty
//! included), else the projects whose pages carry `#dispatch/off`, as `notes projects --switches`
//! prints them (`<project>\t<field>\t<value>`; DISPATCH_SWITCHES_CMD, one command, for a test). A
//! read that fails is an error, never an empty list: every off project would then dispatch.

use crate::ask::sys::{run, Opt};

/// Why no worker covers a project the list names.
pub fn off_why(project: &str) -> String {
    format!("no worker covers {project}: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human")
}

/// The off projects, space-separated, or the line saying why they could not be read.
pub fn off_list() -> Result<String, String> {
    if let Some(v) = fleet_base::exported::var_os("DISPATCH_OFF_PROJECTS") {
        return Ok(v.to_string_lossy().into_owned());
    }
    Ok(off_of(&lines()?, "dispatch"))
}

/// The project switches, `<project>\t<field>\t<value>` a line, or the line saying why they could not be read.
pub fn lines() -> Result<String, String> {
    let cmd = std::env::var("DISPATCH_SWITCHES_CMD").unwrap_or_default();
    let (words, shown) = if cmd.is_empty() {
        (
            vec!["notes", "projects", "--switches"],
            "notes projects --switches",
        )
    } else {
        (vec![cmd.as_str()], cmd.as_str())
    };
    let r = run(&words, &Opt::default());
    if !r.ok() {
        return Err(format!(
            "{shown} failed, so which projects are off is unknown (the tag #dispatch/off on their pages)"
        ));
    }
    Ok(r.out)
}

/// dispatch_switches_off over `sort -u` of the lines: each project whose `field` is `off`.
pub fn off_of(lines: &str, field: &str) -> String {
    let lines: std::collections::BTreeSet<&str> = lines.lines().collect();
    let off: Vec<&str> = lines
        .into_iter()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let (p, k, v) = (f.next()?, f.next()?, f.next()?);
            (k == field && v == "off").then_some(p)
        })
        .collect();
    off.join(" ")
}

#[cfg(test)]
mod tests {
    use super::off_of;

    #[test]
    fn off_lists_each_dispatch_off_project_once_sorted() {
        let lines =
            "game\tdispatch\toff\napp\tdispatch\toff\ngame\tdispatch\toff\nweb\tprio\toff\n";
        assert_eq!(off_of(lines, "dispatch"), "app game");
        assert_eq!(off_of(lines, "prio"), "web");
        assert_eq!(off_of("", "dispatch"), "");
    }
}
