//! The routes coverage read: unrouted SKILL lines, watches and runners, then owned routes whose row is not open.
use super::{rows_of, Ctx};
use fleet_base::json::Value;
use std::process::{Command, Stdio};

impl Ctx {
    /// triage_coverage: each runner whose SKILL names nothing (`skill_cmd`, words split, under
    /// AGENTCTL_CONF_DIR=`agents`, stdout and stderr as one, `skill ` before each line), then each
    /// key the route half names, then each owned route whose row is not open (owned_closed, off one
    /// `notes board --json --id` read, none with no owned route). A skill check that exits past 1
    /// did not run, so it is a line too: a missing agentctl cannot read as clean.
    pub fn coverage(&mut self, agents: &str, skill_cmd: &str) -> String {
        let mut out = String::new();
        let mut words = skill_cmd.split_whitespace();
        if let Some(prog) = words.next() {
            let mut c = Command::new(prog);
            c.args(words).env("AGENTCTL_CONF_DIR", agents);
            let r = crate::shepherd::sys::run_both(c);
            let text = match r.rc {
                0 | 1 => r.out,
                _ => format!("the SKILL check failed: {}", r.out),
            };
            if !text.is_empty() {
                out.extend(text.split('\n').map(|l| format!("skill {l}\n")));
            }
        }
        let (mut owned, mut ids) = (String::new(), vec!["board", "--json"]);
        let routes = self.triage_coverage(agents);
        for l in routes.lines() {
            match l.split_once('\t') {
                Some((_, id)) => {
                    owned += &format!("{l}\n");
                    ids.extend(["--id", id]);
                }
                None => out += &format!("{l}\n"),
            }
        }
        if owned.is_empty() {
            return out;
        }
        let feed = fleet_base::output(
            Command::new(&self.notes)
                .args(&ids)
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        )
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(String::new, |o| {
            String::from_utf8_lossy(&o.stdout).into_owned()
        });
        out + &owned_closed(owned.trim_end_matches('\n'), &feed)
    }
}

/// coverage's owned half: for each `key TAB row` pair, why its owned route's row is not open (closed,
/// folded into another row, or on no board here), from a `notes board --json --id` feed; nothing
/// for an open row. A feed that cannot be read names every pair unchecked.
pub fn owned_closed(pairs: &str, feed: &str) -> String {
    let pairs: Vec<(&str, &str)> = pairs
        .split('\n')
        .map(|l| {
            let mut f = l.split('\t');
            (f.next().unwrap_or(""), f.next().unwrap_or(""))
        })
        .collect();
    let values: Result<Vec<Value>, _> = fleet_base::json::stream(feed)
        .map(|r| r.map(|(v, _)| v))
        .collect();
    // `jq -e '.rows | type == "array"'`: every value indexable, the last one's rows an array
    let readable = match &values {
        Ok(vs) => {
            vs.iter().all(|v| matches!(v, Value::Obj(_) | Value::Null))
                && vs.last().and_then(rows_of).is_some()
        }
        Err(_) => false,
    };
    if !readable {
        return pairs
            .iter()
            .map(|(k, id)| {
                format!("{k} owned:{id} unchecked: notes board --json --id cannot be read\n")
            })
            .collect();
    }
    let mut out = String::new();
    for v in values.iter().flatten() {
        let Some(rows) = rows_of(v) else { break };
        for (key, id) in &pairs {
            let r: Vec<&Value> = rows
                .iter()
                .filter(|x| x.at("id").as_str() == Some(id))
                .collect();
            let open = r.iter().any(|x| x.at("state").as_str() != Some("done"));
            let dup = r.iter().map(|x| x.at("dup")).find(|d| d.truthy());
            out += &match (r.is_empty(), open, dup) {
                (true, _, _) => format!("{key} owned:{id} is on no board here\n"),
                (_, true, _) => String::new(),
                (_, _, Some(d)) => {
                    format!("{key} owned:{id} is closed, folded into {}\n", d.text())
                }
                (_, _, None) => format!("{key} owned:{id} is closed\n"),
            };
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_rows_read_closed_folded_missing_or_unchecked() {
        let pairs = "watch a\tar-1\nwatch b\tar-2\nwatch c\tar-3\nwatch d\tar-4";
        let feed = r#"{"rows": [{"id": "ar-1", "state": "done", "dup": null},
            {"id": "ar-2", "state": "done", "dup": "ar-9"},
            {"id": "ar-4", "state": "done"}, {"id": "ar-4", "state": "doing"}]}"#;
        assert_eq!(
            owned_closed(pairs, feed),
            "watch a owned:ar-1 is closed\nwatch b owned:ar-2 is closed, folded into ar-9\nwatch c owned:ar-3 is on no board here\n"
        );
        let twice = r#"{"rows": [{"id": "ar-1", "state": "doing", "state": "done"}]}"#;
        assert_eq!(
            owned_closed("watch a\tar-1", twice),
            "watch a owned:ar-1 is closed\n",
            "a repeated key reads its last value, as jq does"
        );
        for bad in ["", "{", r#"{"rows": 1}"#] {
            assert_eq!(
                owned_closed("watch a\tar-1", bad),
                "watch a owned:ar-1 unchecked: notes board --json --id cannot be read\n"
            );
        }
    }
}
