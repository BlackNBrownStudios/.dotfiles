//! `served-crates`: which of the crate lines on stdin a long-lived process on this host runs, so
//! dotfiles-autopull's after round builds those first and stops for them (served.sh, ar-12448, ar-12390).
//! A crate is served when any of its binaries is a tmux pane's root process (`restart::pane_bins`, hub:board)
//! or has an active user unit of its name (`<bin>.service`, agent-web).

use std::collections::{HashMap, HashSet};

use super::{capped, quiet, restart, units, Ctx};

/// The cap on one `systemctl --user show`: a guard on a wedged user manager, never a budget.
const UNIT_SECS: u64 = 30; // mechanism: as units.rs guards its manager calls

/// The crate lines of `input` (rust_crates' format: tab separated, field 2 the space separated bin names)
/// that a pane or a unit serves, each once, in their order.
pub(super) fn run(c: &Ctx, input: &str) {
    let panes: HashSet<String> = restart::pane_bins(c).into_iter().collect();
    let systemd = units::has_systemctl();
    let mut units: HashMap<String, bool> = HashMap::new();
    let mut unit_active = |b: &str| {
        *units.entry(b.to_string()).or_insert_with(|| {
            systemd && {
                let unit = format!("{b}.service");
                let args = ["--user", "show", &unit, "-p", "ActiveState", "--value"];
                quiet(&mut capped(UNIT_SECS, "systemctl", &args)).1.trim() == "active"
            }
        })
    };
    let kept = served(input, |b| panes.contains(b) || unit_active(b));
    for line in kept {
        println!("{line}");
    }
}

/// The lines of `input` with a binary `serves` says yes to, each once, in order; a line's binaries are
/// its second tab field (the whole line when it has no tab, as cut -f2 reads it).
fn served(input: &str, mut serves: impl FnMut(&str) -> bool) -> Vec<&str> {
    let mut seen = HashSet::new();
    input
        .lines()
        .filter(|line| {
            let line = *line;
            let bins = line.split('\t').nth(1).unwrap_or(line);
            bins.split_whitespace().any(&mut serves) && seen.insert(line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_any_of_whose_bins_is_served_is_kept_once_in_order() {
        let input = "/c/web\tagent-web\tweb\n/c/fleet\tq hub kblab\tfleet\n/c/notes\tnotes\t\n/c/web\tagent-web\tweb\n";
        let on = ["hub", "agent-web"];
        assert_eq!(
            served(input, |b| on.contains(&b)),
            vec!["/c/web\tagent-web\tweb", "/c/fleet\tq hub kblab\tfleet"]
        );
        assert!(served(input, |_| false).is_empty());
        assert!(served("", |_| true).is_empty());
        // field 2 only: a crate path or member that names a served binary is not one
        assert!(served("/c/hub\tnotes\thub\n", |b| b == "hub").is_empty());
        // no tab: the whole line is the field, as cut -f2 reads it
        assert_eq!(served("hub", |b| b == "hub"), vec!["hub"]);
    }

    #[test]
    fn a_bin_is_asked_about_once_its_line_is_kept() {
        let mut asked = Vec::new();
        served("/c/a\tx y z\ta\n", |b| {
            asked.push(b.to_string());
            b == "y"
        });
        assert_eq!(asked, ["x", "y"]);
    }
}
