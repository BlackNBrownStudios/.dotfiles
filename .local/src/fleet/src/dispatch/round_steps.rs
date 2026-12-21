//! The start round's summary and bounded JSONL record, formerly queue.sh round_steps_say and
//! round_steps_record. Missing or malformed timing files contribute no host timing.
//!
//! round-steps --dir D --phases 'pick push_before launches finish push_after pull' --pull-hosts HOSTS --marks JSON --nested BOOL --log FILE --keep N --ts TIME < index-tab-slug-tab-host-rows

use super::op::{json_of, Ops};
use crate::call::{emit, need, say, whole, Call};
use crate::json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::Path;

const PHASES: [&str; 6] = [
    "pick",
    "push_before",
    "launches",
    "finish",
    "push_after",
    "pull",
];

struct Round {
    starts: usize,
    phases: [u64; 6],
    launch: BTreeMap<String, u64>,
    pull: BTreeMap<String, u64>,
    slowest: Option<(String, String, u64)>,
    slow_pull: Option<(String, u64)>,
}

fn seconds(path: &Path) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_end_matches('\n');
    (!text.is_empty() && text.bytes().all(|c| c.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

impl Round {
    fn read(dir: &Path, rows: &str, hosts: &str, phases: [u64; 6]) -> Self {
        let mut r = Self {
            starts: rows.lines().filter(|row| !row.is_empty()).count(),
            phases,
            launch: BTreeMap::new(),
            pull: BTreeMap::new(),
            slowest: None,
            slow_pull: None,
        };
        for row in rows.lines().filter(|row| !row.is_empty()) {
            let mut fields = row.splitn(3, '\t');
            let Some(i) = fields.next().and_then(|i| i.parse::<usize>().ok()) else {
                continue;
            };
            let slug = fields.next().unwrap_or("");
            let host = fields.next().unwrap_or("");
            let host = if host.is_empty() { "local" } else { host };
            let Some(s) = seconds(&dir.join(format!("{i}.secs"))) else {
                continue;
            };
            if r.slowest.as_ref().is_none_or(|(_, _, old)| s > *old) {
                r.slowest = Some((slug.into(), host.into(), s));
            }
            r.launch
                .entry(host.into())
                .and_modify(|old| *old = (*old).max(s))
                .or_insert(s);
        }
        for host in hosts.lines().filter(|h| !h.is_empty()) {
            let Some(s) = seconds(&dir.join(format!("pull.{host}"))) else {
                continue;
            };
            if r.slow_pull.as_ref().is_none_or(|(_, old)| s > *old) {
                r.slow_pull = Some((host.into(), s));
            }
            r.pull.insert(host.into(), s);
        }
        r
    }

    fn summary(&self) -> String {
        let [pick, before, launches, finish, after, pull] = self.phases;
        let mut line = format!(
            "round steps: {} starts, pick {pick}s, push before {before}s, launches {launches}s",
            self.starts
        );
        if let Some((item, host, _)) = &self.slowest {
            line.push_str(&format!(" (slowest {item} on {host})"));
        }
        line.push_str(&format!(
            ", finish {finish}s, push after {after}s, pull {pull}s"
        ));
        if let Some((host, _)) = &self.slow_pull {
            line.push_str(&format!(" (slowest {host})"));
        }
        line.push_str(&format!("; {}s in all", self.phases.iter().sum::<u64>()));
        let hosts: Vec<String> = self
            .launch
            .iter()
            .map(|(h, s)| format!("launch {h} {s}s"))
            .chain(self.pull.iter().map(|(h, s)| format!("pull {h} {s}s")))
            .collect();
        if !hosts.is_empty() {
            line.push_str(&format!("; by host: {}", hosts.join(", ")));
        }
        line
    }

    fn record(&self, ts: &str, nested: bool, marks: Value) -> Value {
        let num = |n: u64| Value::Num(n as f64);
        let host_map = |map: &BTreeMap<String, u64>| {
            Value::Obj(map.iter().map(|(h, s)| (h.clone(), num(*s))).collect())
        };
        let (item, host, secs) = self.slowest.clone().unwrap_or_default();
        Value::obj(vec![
            ("ts", Value::Str(ts.into())),
            ("starts", num(self.starts as u64)),
            ("secs", num(self.phases.iter().sum())),
            (
                "phases",
                Value::Obj(
                    PHASES
                        .iter()
                        .zip(self.phases)
                        .map(|(p, s)| ((*p).into(), num(s)))
                        .collect(),
                ),
            ),
            ("pick_marks", marks),
            ("nested", Value::Bool(nested)),
            ("launch", host_map(&self.launch)),
            ("pull", host_map(&self.pull)),
            (
                "slowest",
                Value::obj(vec![
                    ("item", Value::Str(item)),
                    ("host", Value::Str(host)),
                    ("secs", num(secs)),
                ]),
            ),
        ])
    }
}

fn append_record(log: &Path, keep: usize, record: &Value) -> std::io::Result<()> {
    if let Some(parent) = log.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let line = format!("{}\n", record.to_json());
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?
        .write_all(line.as_bytes())?;
    let text = fs::read_to_string(log)?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    // mechanism: the existing round log retains its last keep lines after 100 extra records.
    if lines.len() > keep.saturating_add(100) {
        let mut tmp = log.as_os_str().to_owned();
        tmp.push(format!(".{}", std::process::id()));
        let result = fs::write(&tmp, lines[lines.len() - keep..].concat())
            .and_then(|()| fs::rename(&tmp, log));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result?;
    }
    Ok(())
}

fn run(c: &Call) -> Result<i32, String> {
    let dir = Path::new(need(c, "--dir")?);
    let phases: Vec<u64> = need(c, "--phases")?
        .split_whitespace()
        .map(str::parse)
        .collect::<Result<_, _>>()
        .map_err(|_| "round-steps: phases must be nonnegative whole seconds")?;
    let phases: [u64; 6] = phases
        .try_into()
        .map_err(|_| "round-steps: phases needs six second counts")?;
    let nested = need(c, "--nested")?
        .parse::<bool>()
        .map_err(|_| "round-steps: nested must be true or false")?;
    let (hosts, ts, log, keep) = (
        need(c, "--pull-hosts")?,
        need(c, "--ts")?,
        Path::new(need(c, "--log")?),
        whole(c, "--keep")?,
    );
    let marks = json_of(c, "--marks")?;
    let r = Round::read(dir, &c.stdin_text()?, hosts, phases);
    emit(r.summary());
    if r.starts >= 2 {
        if let Err(e) = append_record(log, keep, &r.record(ts, nested, marks)) {
            say(
                "fleet-dispatch",
                &format!("round steps: cannot record in {}: {e}", log.display()),
            );
        }
    }
    Ok(0)
}

pub(crate) const OPS: &Ops = &[(
    "round-steps",
    &[
        "--dir",
        "--phases",
        "--pull-hosts",
        "--marks",
        "--nested",
        "--log",
        "--keep",
        "--ts",
    ],
    0,
    run,
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    use crate::test_util::{write, Scratch};

    #[test]
    fn summary_and_record_keep_phase_marks_and_slowest_host_times() {
        let d = Scratch::new("round-steps");
        for (name, text) in [
            ("0.secs", "4\n"),
            ("1.secs", "7\n"),
            ("2.secs", "bad\n"),
            ("pull.worker", "3\n"),
        ] {
            write(&d.0.join(name), text);
        }
        let r = Round::read(
            &d.0,
            "0\tone\t\n1\ttwo\tworker\n2\tthree\tworker\n",
            "worker\nmissing\n",
            [1, 2, 3, 4, 5, 6],
        );
        assert_eq!(
            r.summary(),
            "round steps: 3 starts, pick 1s, push before 2s, launches 3s (slowest two on worker), finish 4s, push after 5s, pull 6s (slowest worker); 21s in all; by host: launch local 4s, launch worker 7s, pull worker 3s"
        );
        let marks = json::parse(r#"[{"attempt":1,"part":"acct","us":23}]"#).unwrap();
        let value = r.record("time", true, marks.clone());
        assert_eq!(value.at("pick_marks"), &marks);
        assert_eq!(value.at("nested"), &Value::Bool(true));
        assert_eq!(value.at("starts"), &Value::Num(3.0));
        assert_eq!(value.at("slowest").at("secs"), &Value::Num(7.0));
        let empty = Round::read(&d.0.join("absent"), "0\tone\t\n", "worker", [0; 6]);
        assert_eq!(
            empty
                .record("time", false, Value::Arr(vec![]))
                .at("slowest")
                .at("item"),
            &Value::Str(String::new())
        );
        assert!(!empty.summary().contains("slowest"));
    }

    #[test]
    fn sparse_indices_keep_their_launch_file_instead_of_renumbering() {
        let d = Scratch::new("round-steps-sparse");
        write(&d.0.join("0.secs"), "2\n");
        write(&d.0.join("1.secs"), "99\n");
        write(&d.0.join("2.secs"), "4\n");
        let r = Round::read(&d.0, "0\tfirst\tworker\n2\tthird\tworker\n", "", [0; 6]);
        assert_eq!(r.starts, 2);
        assert_eq!(r.launch["worker"], 4);
        assert_eq!(r.slowest, Some(("third".into(), "worker".into(), 4)));
    }

    #[test]
    fn an_empty_here_string_has_no_starts_or_launch_timings() {
        let d = Scratch::new("round-steps-empty");
        write(&d.0.join("0.secs"), "99\n");
        let r = Round::read(&d.0, "\n", "", [0; 6]);
        assert_eq!(r.starts, 0);
        assert!(r.launch.is_empty());
        assert!(r.slowest.is_none());
        assert_eq!(r.summary(), "round steps: 0 starts, pick 0s, push before 0s, launches 0s, finish 0s, push after 0s, pull 0s; 0s in all");
    }

    #[test]
    fn retention_waits_until_more_than_keep_plus_one_hundred() {
        let d = Scratch::new("round-steps-retain");
        let log = d.0.join("nested/round-steps.jsonl");
        write(&log, &"0\n".repeat(101));
        append_record(&log, 2, &Value::Num(1.0)).unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap().lines().count(), 102);
        append_record(&log, 2, &Value::Num(2.0)).unwrap();
        assert_eq!(fs::read_to_string(&log).unwrap(), "1\n2\n");
        let new = d.0.join("new/round-steps.jsonl");
        append_record(&new, 2, &Value::Num(3.0)).unwrap();
        assert_eq!(fs::read_to_string(new).unwrap(), "3\n");
        assert!(append_record(&d.0, 2, &Value::Null).is_err());
    }
}
