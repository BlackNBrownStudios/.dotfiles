//! provider-status - is an upstream we depend on having an incident right now?
//!
//! An upstream outage reaches the fleet as its own fault (API Error passes, red CI, offline
//! runners), so the sentinel `provider-status` watch reads each provider's status feed to name it.
//! Only incidents on components we use count. The roster (which providers, which feed, which
//! components) is data: ~/.config/provider-status/providers.tsv, which says why each row filters
//! as it does. A feed that cannot be read is not evidence that all is well, so it never exits 0.
//! The watch keeps what it prints as the trip's evidence, so a red names its incident.
//!
//! Usage:
//!   provider-status [<name>...]          one line per relevant incident or unreachable feed
//!   provider-status --json [<name>...]   a JSON array, one object per roster row:
//!                            {name, kind, page, state: ok|incident|unreachable,
//!                             incidents: [{name, impact, url, components: [<name>]}]}
//! Names read only those roster rows (agent-land's outage wait reads GitHub alone, once a
//! minute, instead of every feed); a name no row has leaves no rows, which is unreachable.
//! A roster that cannot be read or holds no rows is one unreachable row named "roster", so
//! neither form ever reads it as all clear. A malformed row (not four tab-separated fields) is
//! unreachable too, with its line number on stderr.
//! Exit (both forms): 0 all clear, 1 a relevant incident is open, 2 a feed or the roster could
//! not be read.
//! Impact is always Statuspage's word (minor, major, critical: degraded, partial outage, major
//! outage); every other kind maps its feed onto it, so the hub and this page level read one scale.
//! Page level: on exit 1 the text form ends with one `page: <level>` line, which Sentinel pages the
//! trip at (~/.config/agentctl/SENTINEL.md, "A trip's level"): urgent when an incident is critical (a
//! major outage), high when one is major (a partial outage), normal for a minor one or one with no
//! impact (frequent degradations, as before).
//! On exit 2 a feed that did not answer (no connection, 403, 408, 429, 5xx) ends it with one
//! `unreadable: <names>` line instead, which Sentinel reads as UNKNOWN: the watch keeps its state, and
//! reads ERROR once that lasts. Such a page once paged as an open incident (SambaNova, 2026-12-23,
//! ar-11574). A feed or roster row that is ours to repair (moved, a new format, malformed) still trips,
//! with a `reason:` line and `page: normal`, since triage gives only a trip an owner. Neither line goes
//! beside an incident: `unreadable:` would hide its trip.
//! Env: PROVIDER_STATUS_ROSTER, the roster file (default under $XDG_CONFIG_HOME).

mod feeds;
mod forgejo;

use crate::ask::sys::{run, Opt};
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// `-h`: the doc above, as the bash printed its header.
fn help() -> String {
    include_str!("mod.rs")
        .lines()
        .take_while(|l| l.starts_with("//!"))
        .map(|l| {
            let l = l.strip_prefix("//!").unwrap_or(l);
            format!("{}\n", l.strip_prefix(' ').unwrap_or(l))
        })
        .collect()
}

/// A private directory for the feeds' bodies (curl -o), gone when the run ends.
struct Tmp(PathBuf);

impl Tmp {
    fn new() -> std::io::Result<Tmp> {
        use std::hash::{BuildHasher, Hasher};
        use std::os::unix::fs::DirBuilderExt;
        let random = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        let dir = std::env::temp_dir().join(format!("provider-status.{random:016x}"));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Tmp(dir))
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One roster row's verdict.
struct Row {
    name: String,
    kind: String,
    page: String,
    state: &'static str,
    incidents: Value,
}

impl Row {
    fn doc(&self) -> Value {
        Value::obj(vec![
            ("name", Value::Str(self.name.clone())),
            ("kind", Value::Str(self.kind.clone())),
            ("page", Value::Str(self.page.clone())),
            ("state", Value::Str(self.state.into())),
            ("incidents", self.incidents.clone()),
        ])
    }

    /// Its text lines: UNREACHABLE with the page, else one per incident.
    fn lines(&self) -> Vec<String> {
        if self.state == "unreachable" {
            let page = self.page.strip_prefix("https://").unwrap_or(&self.page);
            return vec![format!("UNREACHABLE {}: {page}", self.name)];
        }
        self.incidents
            .items()
            .iter()
            .map(|i| {
                format!(
                    "{}: {} ({})",
                    self.name,
                    i.at("name").text(),
                    i.at("impact").text()
                )
            })
            .collect()
    }
}

/// The rows and the exit: an incident outranks an unreachable feed.
#[derive(Default)]
struct Verdicts {
    rows: Vec<Row>,
    rc: i32,
    /// The names of the rows that are ours to repair.
    broken: Vec<String>,
}

impl Verdicts {
    fn add(&mut self, name: &str, kind: &str, page: &str, state: &'static str, incidents: &str) {
        match state {
            "incident" => self.rc = 1,
            "unreachable" if self.rc == 0 => self.rc = 2,
            _ => {}
        }
        self.rows.push(Row {
            name: name.into(),
            kind: kind.into(),
            page: page.into(),
            state,
            incidents: json::values(incidents)
                .into_iter()
                .next()
                .unwrap_or_default(),
        });
    }

    /// The text form's trailing line(s) for its exit.
    fn tail(&self) -> Vec<String> {
        match self.rc {
            1 => page_line(&self.rows).into_iter().collect(),
            2 if !self.broken.is_empty() => vec![
                format!(
                    "reason: status feed or roster row to repair: {}",
                    self.broken.join(",")
                ),
                "page: normal".into(),
            ],
            2 => {
                let names: Vec<&str> = self
                    .rows
                    .iter()
                    .filter(|r| r.state == "unreachable")
                    .map(|r| r.name.as_str())
                    .collect();
                vec![format!("unreadable: status of {}", names.join(", "))]
            }
            _ => Vec::new(),
        }
    }
}

/// `page: <level>` by the worst impact: critical urgent, major high, anything else normal. None
/// when an impact is no string, where jq's lookup failed and printed nothing.
fn page_line(rows: &[Row]) -> Option<String> {
    let mut worst = 0;
    for i in rows.iter().flat_map(|r| r.incidents.items()) {
        let rank = match i.at("impact") {
            Value::Str(s) if s == "critical" => 3,
            Value::Str(s) if s == "major" => 2,
            Value::Str(_) => 1,
            _ => return None,
        };
        worst = worst.max(rank);
    }
    let level = ["", "normal", "high", "urgent"][worst];
    Some(format!("page: {level}"))
}

/// `IFS=$'\t' read -r` into `n` fields: tab is IFS whitespace, so the row's leading and trailing
/// tabs go and a run of tabs is one break; the last field takes the rest.
fn read_fields(line: &str, n: usize) -> Vec<&str> {
    let mut rest = line.trim_matches('\t');
    let mut out = Vec::with_capacity(n);
    for _ in 1..n {
        let (f, r) = rest.split_once('\t').unwrap_or((rest, ""));
        out.push(f);
        rest = r.trim_start_matches('\t');
    }
    out.push(rest);
    out
}

/// A feed URL's host: past the scheme, up to the first slash.
fn host_of(feed: &str) -> &str {
    let h = feed.split_once("://").map_or(feed, |(_, h)| h);
    h.split('/').next().unwrap_or(h)
}

/// The roster file: PROVIDER_STATUS_ROSTER, else under XDG_CONFIG_HOME or ~/.config.
fn roster_path() -> String {
    fleet_base::env_set("PROVIDER_STATUS_ROSTER").unwrap_or_else(|| {
        let conf = fleet_base::env_set("XDG_CONFIG_HOME")
            .unwrap_or_else(|| format!("{}/.config", fleet_base::var("HOME")));
        format!("{conf}/provider-status/providers.tsv")
    })
}

/// `fleet-forge hosts`: the private runner conf names the Forgejo hosts (SO_FORGEJO_HOSTS), which
/// this public roster cannot; empty when it fails.
fn forge_hosts() -> String {
    let r = run(&["fleet-forge", "hosts"], &Opt::quiet());
    if r.ok() {
        r.out.trim_end_matches('\n').to_string()
    } else {
        String::new()
    }
}

/// The relevant incidents of a feed's `all`, through the roster's jq test (profile data, so jq stays
/// its interpreter). Err with jq's exit when it failed.
fn relevant(all: &str, test: &str) -> Result<String, i32> {
    let filter = format!(
        "map(select({test}) | {{name, impact, url: (.shortlink // null), components: [.components[]?.name]}})"
    );
    let input = format!("{all}\n");
    let o = Opt {
        stdin: Some(&input),
        quiet: true,
        ..Opt::default()
    };
    let r = run(&["jq", "-ce", &filter], &o);
    if r.ok() {
        Ok(r.out.trim_end_matches('\n').to_string())
    } else {
        Err(r.code)
    }
}

pub fn cli(args: &[String]) -> i32 {
    let mut as_json = false;
    let mut only: Vec<&str> = Vec::new();
    for a in args {
        match a.as_str() {
            "--json" => as_json = true,
            "-h" | "--help" => {
                print!("{}", help());
                return 0;
            }
            s if s.starts_with('-') => {
                eprintln!("provider-status: unknown argument: {s}");
                return fleet_base::EX_USAGE;
            }
            s => only.push(s),
        }
    }
    let roster = roster_path();
    let tmp = match Tmp::new() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("provider-status: no temp dir: {e}");
            return 2;
        }
    };
    let v = judge(&roster, &only, &tmp.0);
    if as_json {
        let rows = Value::Arr(v.rows.iter().map(Row::doc).collect());
        println!("{}", rows.to_pretty());
    } else {
        for line in v.rows.iter().flat_map(Row::lines).chain(v.tail()) {
            println!("{line}");
        }
    }
    v.rc
}

/// Every roster row `only` keeps (all when empty), judged; a roster with no such row is one
/// unreachable row named "roster".
fn judge(roster: &str, only: &[&str], tmp: &Path) -> Verdicts {
    let mut v = Verdicts::default();
    let mut rows = 0;
    let wanted = format!(" {} ", only.join(" "));
    let text = std::fs::read(roster)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut lines: Vec<&str> = text.split('\n').collect();
    if text.ends_with('\n') || text.is_empty() {
        lines.pop();
    }
    for (lineno, line) in lines.iter().enumerate().map(|(i, l)| (i + 1, *l)) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let name = read_fields(line, 4)[0];
        if !only.is_empty() && !wanted.contains(&format!(" {name} ")) {
            continue;
        }
        rows += 1;
        judge_row(&mut v, (roster, lineno), line, tmp);
    }
    if rows == 0 {
        let named = if only.is_empty() {
            String::new()
        } else {
            format!(" named {}", only.join(" "))
        };
        eprintln!("provider-status: no roster rows{named} in {roster}");
        v.broken.push("roster".into());
        v.add("roster", "roster", roster, "unreachable", "[]");
    }
    v
}

/// The host a roster row's page is on, plus the forge host list a forgejo row reads (empty
/// otherwise).
fn row_host(kind: &str, feed: &str) -> (String, String) {
    if kind != "forgejo" {
        return (host_of(feed).to_string(), String::new());
    }
    let hosts = forge_hosts();
    // read -r host _: the first word of the first line
    let host = hosts
        .split('\n')
        .next()
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("")
        .to_string();
    (host, hosts)
}

/// Judge one roster line (`at` is the roster path and line number) into `v`.
fn judge_row(v: &mut Verdicts, at: (&str, usize), line: &str, tmp: &Path) {
    let (roster, lineno) = at;
    let f = read_fields(line, 4);
    let (name, kind, feed, test) = (f[0], f[1], f[2], f[3]);
    let (host, hosts) = row_host(kind, feed);
    let page = format!("https://{host}");
    if line.matches('\t').count() != 3 || test.is_empty() {
        eprintln!("provider-status: {roster}:{lineno}: not four tab-separated fields");
        v.broken.push(name.into());
        v.add(name, kind, &page, "unreachable", "[]");
    } else if kind == "forgejo" && host.is_empty() {
        eprintln!("provider-status: {name}: fleet-forge hosts lists no Forgejo host");
        v.broken.push(name.into());
        v.add(name, kind, "fleet-forge hosts", "unreachable", "[]");
    } else {
        let read = if kind == "forgejo" {
            forgejo::incidents(feed, &hosts, tmp)
        } else {
            feeds::incidents(kind, feed, tmp)
        };
        match read.and_then(|all| relevant(&all, test)) {
            Ok(hits) if hits == "[]" => v.add(name, kind, &page, "ok", "[]"),
            Ok(hits) => v.add(name, kind, &page, "incident", &hits),
            Err(rc) => {
                if rc != 1 {
                    v.broken.push(name.into());
                }
                v.add(name, kind, &page, "unreachable", "[]");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_reads_as_bash_read_splits_on_tabs() {
        assert_eq!(read_fields("a\tb\tc\td e\tf", 4), ["a", "b", "c", "d e\tf"]);
        // a run of tabs is one break, so a doubled tab leaves the last field empty
        assert_eq!(
            read_fields("Two\t\tstatuspage\thttps://x/z", 4),
            ["Two", "statuspage", "https://x/z", ""]
        );
        assert_eq!(read_fields("\tA\tB\t", 4), ["A", "B", "", ""]);
    }

    #[test]
    fn a_feed_host_drops_the_scheme_and_the_path() {
        assert_eq!(
            host_of("https://www.githubstatus.com/api/v2/x.json"),
            "www.githubstatus.com"
        );
        assert_eq!(host_of("https://status.hetzner.com/"), "status.hetzner.com");
        assert_eq!(host_of("/api/healthz"), "");
    }

    fn row(name: &str, state: &'static str, incidents: &str) -> Row {
        Row {
            name: name.into(),
            kind: "statuspage".into(),
            page: format!("https://{}.test", name.to_lowercase()),
            state,
            incidents: json::parse(incidents).unwrap(),
        }
    }

    #[test]
    fn the_text_lines_name_each_incident_or_the_unread_page() {
        let r = row(
            "GitHub",
            "incident",
            r#"[{"name":"Actions delayed","impact":"minor","url":null,"components":[]}]"#,
        );
        assert_eq!(r.lines(), ["GitHub: Actions delayed (minor)"]);
        let r = row("Claude", "unreachable", "[]");
        assert_eq!(r.lines(), ["UNREACHABLE Claude: claude.test"]);
    }

    #[test]
    fn the_page_level_is_the_worst_impact() {
        let rows = [
            row("A", "incident", r#"[{"impact":"none"},{"impact":"minor"}]"#),
            row("B", "ok", "[]"),
        ];
        assert_eq!(page_line(&rows).as_deref(), Some("page: normal"));
        let rows = [
            row("A", "incident", r#"[{"impact":"major"}]"#),
            row("B", "incident", r#"[{"impact":"critical"}]"#),
        ];
        assert_eq!(page_line(&rows).as_deref(), Some("page: urgent"));
        assert_eq!(
            page_line(&[row("A", "incident", r#"[{"impact":null}]"#)]),
            None
        );
    }

    #[test]
    fn an_unreadable_feed_holds_and_a_broken_one_trips_for_repair() {
        let mut v = Verdicts::default();
        v.add("SambaNova", "statuspage", "https://s", "unreachable", "[]");
        v.add("GitHub", "statuspage", "https://g", "ok", "[]");
        assert_eq!(v.rc, 2);
        assert_eq!(v.tail(), ["unreadable: status of SambaNova"]);
        v.broken.push("Odd".into());
        assert_eq!(
            v.tail(),
            [
                "reason: status feed or roster row to repair: Odd",
                "page: normal"
            ]
        );
        v.add(
            "Claude",
            "statuspage",
            "https://c",
            "incident",
            r#"[{"impact":"major"}]"#,
        );
        assert_eq!((v.rc, v.tail()), (1, vec!["page: high".to_string()]));
    }

    #[test]
    fn help_is_the_module_doc() {
        let h = help();
        assert!(h.starts_with("provider-status - is an upstream"));
        assert!(h.contains("\n  provider-status --json [<name>...]"));
        assert!(h.ends_with("(default under $XDG_CONFIG_HOME).\n"));
    }
}
