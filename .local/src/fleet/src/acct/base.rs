//! The room inputs one dispatch round reads once (CLAUDE_ACCT_BASE): what no pick of the round
//! changes (the scaled reserves, the 24 h spend, each row's reading, rate, read time and email, the
//! claudes live now and the running queue items' harnesses). Each pick's verdict adds the round's
//! pending starts (CLAUDE_ACCT_PENDING) to these and runs the room rule (fetch.rs, usage.rs), so a
//! shared base never hides an earlier pick. Why: each pick read every input afresh, about 0.5 s a
//! read on razer (ar-9668), while a cache of the whole answer could not count the round's picks
//! (ar-9334, ar-10060).

use super::lives::{Life, Mark};
use fleet_base::json::{self, Value};
use std::fs;
use std::io::Write;
use std::path::Path;

/// One row's inputs: its reading (None when unread), the rate its sessions burn, when it was last
/// read (an unread account's cache age) and its email.
#[derive(Debug, Clone, PartialEq)]
pub struct RowRead {
    pub name: String,
    pub usage: Option<Value>,
    pub rate: String,
    pub read_at: String,
    pub email: String,
}

/// Every input of one usage pass, in row order; `key` names the pass shape it was read for.
#[derive(Debug, Clone, PartialEq)]
pub struct Base {
    pub key: String,
    pub scaled: Vec<String>,
    pub spend: Value,
    pub running: Vec<String>,
    pub lives: Vec<Life>,
    /// Why `lives` misses another machine's sessions (lives.rs `others`), empty when it has them all.
    pub count_gap: String,
    pub rows: Vec<RowRead>,
}

fn strs(v: &[String]) -> Value {
    Value::Arr(v.iter().cloned().map(Value::Str).collect())
}

impl Base {
    /// The row read for `name`, when the base has it.
    pub fn row(&self, name: &str) -> Option<&RowRead> {
        self.rows.iter().find(|r| r.name == name)
    }

    /// Whether this base was read for pass shape `key` over exactly the rows `names`, in order.
    pub fn fits(&self, key: &str, names: &[&str]) -> bool {
        self.key == key
            && self
                .rows
                .iter()
                .map(|r| r.name.as_str())
                .eq(names.iter().copied())
    }

    pub fn to_value(&self) -> Value {
        let life = |l: &Life| {
            Value::obj(vec![
                ("dir", Value::Str(l.dir.clone())),
                ("working", Value::Bool(l.mark == Mark::Working)),
                ("weight", Value::Num(l.weight)),
            ])
        };
        let row = |r: &RowRead| {
            Value::obj(vec![
                ("name", Value::Str(r.name.clone())),
                ("usage", r.usage.clone().unwrap_or(Value::Null)),
                ("rate", Value::Str(r.rate.clone())),
                ("read_at", Value::Str(r.read_at.clone())),
                ("email", Value::Str(r.email.clone())),
            ])
        };
        Value::obj(vec![
            ("key", Value::Str(self.key.clone())),
            ("scaled", strs(&self.scaled)),
            ("spend", self.spend.clone()),
            ("running", strs(&self.running)),
            ("lives", Value::Arr(self.lives.iter().map(life).collect())),
            ("count_gap", Value::Str(self.count_gap.clone())),
            ("rows", Value::Arr(self.rows.iter().map(row).collect())),
        ])
    }

    /// The base `to_value` wrote; None for anything else.
    pub fn of_value(v: &Value) -> Option<Base> {
        let lives = v.get("lives")?.items().iter().map(|l| Life {
            dir: l.at("dir").text(),
            mark: if l.at("working").truthy() {
                Mark::Working
            } else {
                Mark::Idle
            },
            weight: l.at("weight").as_f64().unwrap_or(1.0),
        });
        let rows = v.get("rows")?.items().iter().map(|r| RowRead {
            name: r.at("name").text(),
            usage: Some(r.at("usage").clone()).filter(|u| matches!(u, Value::Obj(_))),
            rate: r.at("rate").text(),
            read_at: r.at("read_at").text(),
            email: r.at("email").text(),
        });
        Some(Base {
            key: v.get("key")?.text(),
            scaled: json::texts(v.get("scaled")?),
            spend: v.at("spend").clone(),
            running: json::texts(v.at("running")),
            lives: lives.collect(),
            count_gap: v.get("count_gap")?.text(),
            rows: rows.collect(),
        })
    }
}

/// The base kept at `path`; None when it is missing or not one.
pub fn load(path: &Path) -> Option<Base> {
    Base::of_value(&json::parse(&fs::read_to_string(path).ok()?)?)
}

/// `base` written to `path` through a temp file beside it, so a pick never reads half of one, and
/// the read's seconds appended as one line to `<path>.reads`, the round's count of input reads that
/// fleet-dispatch's queue step names. A failed write is no fault: the next pick reads live again.
pub fn save(path: &Path, base: &Base, secs: f64) {
    // lossy: a base not saved is no fault, the next pick reads live again (see above).
    let _ = agent_core::files::replace(path, base.to_value().to_json());
    let mut reads = path.as_os_str().to_owned();
    reads.push(".reads");
    let reads = std::path::PathBuf::from(reads);
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&reads)
    {
        agent_core::files::report_write(&reads, writeln!(f, "{secs:.2}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Base {
        Base {
            key: "nospend=true".into(),
            scaled: vec!["5".into(), "10".into()],
            spend: Value::Null,
            running: vec!["codex".into(), "claude".into()],
            lives: vec![
                Life {
                    dir: String::new(),
                    mark: Mark::Working,
                    weight: 0.5,
                },
                Life {
                    dir: "/a".into(),
                    mark: Mark::Idle,
                    weight: 1.0,
                },
            ],
            count_gap: "no answer from b".into(),
            rows: vec![
                RowRead {
                    name: "main".into(),
                    usage: json::parse(r#"{"seven_day":{"utilization":30}}"#),
                    rate: "0.2".into(),
                    read_at: String::new(),
                    email: "a@x".into(),
                },
                RowRead {
                    name: "alt".into(),
                    usage: None,
                    rate: "0.2".into(),
                    read_at: "1799990000".into(),
                    email: String::new(),
                },
            ],
        }
    }

    #[test]
    fn a_base_reads_back_as_written_and_fits_only_its_own_shape_and_rows() {
        let b = base();
        let back = Base::of_value(&json::parse(&b.to_value().to_json()).unwrap()).unwrap();
        assert_eq!(back, b);
        assert!(back.fits("nospend=true", &["main", "alt"]));
        assert!(
            !back.fits("nospend=false", &["main", "alt"]),
            "another pass shape"
        );
        assert!(!back.fits("nospend=true", &["main"]), "a row gone");
        assert!(
            !back.fits("nospend=true", &["alt", "main"]),
            "another order"
        );
        assert_eq!(back.row("alt").unwrap().read_at, "1799990000");
        assert!(back.row("nope").is_none());
        assert!(Base::of_value(&json::parse("{}").unwrap()).is_none());
    }

    #[test]
    fn save_writes_the_base_whole_and_counts_each_read() {
        let dir = std::env::temp_dir().join(format!("acct-base-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("acct-base");
        save(&p, &base(), 0.512);
        save(&p, &base(), 1.0);
        assert_eq!(load(&p), Some(base()));
        assert_eq!(
            fs::read_to_string(dir.join("acct-base.reads")).unwrap(),
            "0.51\n1.00\n"
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no temp file left");
        fs::remove_dir_all(&dir).unwrap();
    }
}
