//! The third-party services the fleet depends on (GitHub, Claude, Cloudflare, AWS, ...), each
//! green or with its open incidents: Infra's Providers section on both surfaces and the waybar
//! providers chip (`hub providers --json`).
//!
//! `provider-status --json` is the one reader of the roster (`~/.config/provider-status/providers.tsv`)
//! and of each provider's feed; this module only keeps its answer. The sentinel watch runs it on
//! the lease holder alone, so the machine that renders a surface runs it here, at most once per
//! `KEEP_SECS` for every surface on that machine (a file under `~/.cache/hub`). A failed run is
//! never kept, and is never shown as all clear: no rows reads as an error, and a feed that could
//! not be read is an `unreachable` row (dashboards.md rule 6).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::links::Link;
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use crate::vocab::Level;

/// How long one answer serves every reader on this machine.
pub const KEEP_SECS: i64 = 300; // mechanism: the provider-status watch's own cadence; a feed answers no faster

/// One open incident on a component we use, as provider-status names it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Incident {
    #[serde(deserialize_with = "crate::display::read::name")]
    pub name: Shown,
    /// minor, major or critical (Statuspage's words; AWS's status mapped onto them), sent as
    /// `impact`.
    #[serde(default, rename = "impact")]
    pub severity: String,
    #[serde(default)]
    pub url: Option<String>,
}

/// One roster row's verdict.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Provider {
    /// The roster's name for it (`GitHub`), sent as `name`.
    #[serde(rename = "name")]
    pub provider: String,
    #[serde(default)]
    pub kind: String,
    /// The provider's status page.
    #[serde(default)]
    pub page: String,
    /// ok, incident or unreachable.
    pub state: String,
    #[serde(default)]
    pub incidents: Vec<Incident>,
}

impl Provider {
    /// Red for a major or critical incident, amber for a minor one or a feed that could not be
    /// read, green only for `ok`. A state word this does not know is amber, never green.
    pub fn level(&self) -> Level {
        match self.state.as_str() {
            "ok" => Level::Ok,
            "incident"
                if self
                    .incidents
                    .iter()
                    .any(|i| matches!(i.severity.as_str(), "major" | "critical")) =>
            {
                Level::Bad
            }
            _ => Level::Warn,
        }
    }

    /// `GitHub: Incident with Actions (critical)`, one per incident, or `AWS: feed not read`.
    pub fn says(&self) -> Vec<String> {
        match self.state.as_str() {
            "ok" => vec![],
            "incident" if !self.incidents.is_empty() => self
                .incidents
                .iter()
                .map(|i| format!("{}: {} ({})", self.provider, i.name.full(), i.severity))
                .collect(),
            "unreachable" => vec![format!("{}: feed not read", self.provider)],
            s => vec![format!("{}: {s}", self.provider)],
        }
    }
}

/// The Providers section's rows, problems first then the roster's order.
impl Row for Provider {
    const COLUMNS: &'static [&'static str] = &["provider", "state", "incident"];
    const STATES: &'static [&'static str] = &["all", "incident", "unreachable"];
    const FACETS: &'static [&'static str] = &["state"];
    const LEAD: &'static str = "provider";
    const GLANCE: &'static [&'static str] = &["state"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            "incident",
            "the provider names an open incident on a component we use",
        ),
        (
            "unreachable",
            "its status feed could not be read, so it is not known to be up",
        ),
    ];
    const TONES: &'static [(&'static str, Level)] =
        &[("incident", Level::Bad), ("unreachable", Level::Warn)];

    fn val(&self, col: &str) -> Val {
        match col {
            "provider" => Val::Text(self.provider.clone()),
            "state" => Val::Text(self.state.clone()),
            "incident" => Val::Text(
                self.incidents
                    .iter()
                    .map(|i| format!("{} ({})", i.name.full(), i.severity))
                    .collect::<Vec<_>>()
                    .join("; "),
            ),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.state == s
    }

    /// The provider's status page, and its first open incident's own page.
    fn link(&self, col: &str) -> Option<Link> {
        let url = match col {
            "provider" => Some(self.page.as_str()),
            "incident" => self.incidents.iter().find_map(|i| i.url.as_deref()),
            _ => None,
        }?;
        (!url.is_empty()).then(|| Link::Url(url.to_string()))
    }
}

/// provider-status's answer, or why there is none.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Providers {
    /// When provider-status answered, unix seconds; 0 when it did not.
    pub at: i64,
    /// Why there are no rows: provider-status could not run, or printed no roster.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::display::read::note_opt"
    )]
    pub error: Option<Shown>,
    pub rows: Vec<Provider>,
}

impl Providers {
    /// No answer, and why.
    pub fn failed(e: impl AsRef<str>) -> Self {
        Self {
            error: Some(Shown::note(e.as_ref())),
            ..Default::default()
        }
    }

    /// The rows that are not `ok`.
    pub fn open(&self) -> Vec<&Provider> {
        self.rows.iter().filter(|p| p.state != "ok").collect()
    }

    /// The worst row's level; amber when there is no answer.
    pub fn level(&self) -> Level {
        if self.error.is_some() || self.rows.is_empty() {
            return Level::Warn;
        }
        self.rows
            .iter()
            .map(Provider::level)
            .min()
            .unwrap_or(Level::Ok)
    }

    /// What a head says while something is open, one item each: every incident and unreadable
    /// feed, or why nothing was read. Empty when every provider is ok.
    pub fn says(&self) -> Vec<String> {
        match &self.error {
            Some(e) => vec![format!("provider-status not read: {}", e.full())],
            None if self.rows.is_empty() => vec!["provider-status not read".into()],
            None => self.rows.iter().flat_map(Provider::says).collect(),
        }
    }

    /// The answer with its `level`, `says` and `open` (the count of providers not ok), as
    /// agent-web and `hub providers --json` send it, so no reader judges the rows again.
    pub fn doc(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        v["level"] = serde_json::json!(self.level());
        v["says"] = serde_json::json!(self.says());
        v["open"] = serde_json::json!(self.open().len());
        v
    }
}

/// provider-status's exit and stdout as rows. It exits 0, 1 (an incident) or 2 (a feed not
/// read) with the JSON on stdout each time; anything else, or output that is not the array,
/// is an error.
pub fn parse(code: i32, out: &str, now: i64) -> Providers {
    if !(0..=2).contains(&code) {
        return Providers::failed(format!("provider-status exited {code}"));
    }
    match serde_json::from_str::<Vec<Provider>>(out) {
        Ok(rows) if rows.is_empty() => Providers::failed("provider-status printed no rows"),
        Ok(mut rows) => {
            rows.sort_by_key(Provider::level);
            Providers {
                at: now,
                error: None,
                rows,
            }
        }
        Err(e) => Providers::failed(format!("provider-status --json: {e}")),
    }
}

/// Where this machine keeps the last answer: hub's cache dir.
pub fn cache_path() -> PathBuf {
    crate::jobs::Paths::from_env().cache.join("providers.json")
}

/// The answer kept at `path` while it is younger than `KEEP_SECS`, else a fresh run of
/// provider-status, kept there when it answered.
pub fn read_with(runner: &dyn Runner, path: &Path, now: i64) -> Providers {
    let kept = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Providers>(&s).ok())
        .filter(|p| p.error.is_none() && (0..KEEP_SECS).contains(&(now - p.at)));
    if let Some(p) = kept {
        return p;
    }
    let argv = ["provider-status".to_string(), "--json".to_string()];
    let fresh = match runner.output(&argv) {
        Ok((code, out)) => parse(code, &out, now),
        Err(e) => Providers::failed(e),
    };
    if fresh.error.is_none() {
        keep(path, &fresh);
    }
    fresh
}

/// Write the answer whole or not at all: a reader never sees half a file, and two writers in one
/// process (agent-web's refresh beside a request) each write their own temp file.
fn keep(path: &Path, p: &Providers) {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let Ok(body) = serde_json::to_string(p) else {
        return;
    };
    let Some(dir) = path.parent() else { return };
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".providers.{}.{n}.tmp", std::process::id()));
    if std::fs::create_dir_all(dir).is_ok() && std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// This machine's answer: the kept one, or provider-status run now.
pub fn read() -> Providers {
    read_with(
        &crate::session_actions::System,
        &cache_path(),
        crate::jobs::now(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const OUT: &str = r#"[
      {"name":"GitHub","kind":"statuspage","page":"https://www.githubstatus.com","state":"incident",
       "incidents":[{"name":"Incident with Webhooks and Actions","impact":"critical","url":"https://stspg.io/x"}]},
      {"name":"Claude","kind":"statuspage","page":"https://status.claude.com","state":"ok","incidents":[]},
      {"name":"AWS","kind":"aws-health","page":"https://health.aws.amazon.com","state":"unreachable","incidents":[]}
    ]"#;

    struct Fake {
        answer: Result<(i32, String), String>,
        calls: RefCell<usize>,
    }

    impl Runner for Fake {
        fn run(&self, _: &[String]) -> Result<String, String> {
            unreachable!()
        }
        fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
            assert_eq!(argv, ["provider-status", "--json"]);
            *self.calls.borrow_mut() += 1;
            self.answer.clone()
        }
    }

    fn fake(answer: Result<(i32, &str), &str>) -> Fake {
        Fake {
            answer: answer
                .map(|(c, s)| (c, s.to_string()))
                .map_err(str::to_string),
            calls: RefCell::new(0),
        }
    }

    #[test]
    fn an_incident_leads_and_names_itself() {
        let p = parse(1, OUT, 100);
        let names: Vec<_> = p.rows.iter().map(|r| r.provider.as_str()).collect();
        assert_eq!(names, ["GitHub", "AWS", "Claude"]);
        assert_eq!(p.level(), Level::Bad);
        assert_eq!(p.doc()["level"], "bad");
        assert_eq!(p.doc()["says"][1], "AWS: feed not read");
        assert_eq!(
            p.says(),
            [
                "GitHub: Incident with Webhooks and Actions (critical)",
                "AWS: feed not read"
            ]
        );
    }

    #[test]
    fn a_minor_incident_is_amber_and_all_clear_says_nothing() {
        let minor = OUT.replace("critical", "minor");
        assert_eq!(parse(1, &minor, 0).rows[0].level(), Level::Warn);
        let clear = r#"[{"name":"Claude","state":"ok","incidents":[]}]"#;
        let p = parse(0, clear, 0);
        assert_eq!(p.level(), Level::Ok);
        assert!(p.says().is_empty());
    }

    /// Negative control: nothing provider-status could not answer ever reads as all clear.
    #[test]
    fn no_answer_is_never_ok() {
        for p in [
            parse(0, "[]", 0),
            parse(0, "not json", 0),
            parse(127, OUT, 0),
            parse(0, r#"[{"name":"X","state":"maybe"}]"#, 0),
        ] {
            assert_ne!(p.level(), Level::Ok, "{p:?}");
            assert!(!p.says().is_empty(), "{p:?}");
        }
    }

    #[test]
    fn an_answer_is_kept_for_its_window_and_a_failure_never() {
        let dir = std::env::temp_dir().join(format!("hub-providers-{}", std::process::id()));
        let path = dir.join("providers.json");
        let _ = std::fs::remove_dir_all(&dir);

        let failing = fake(Err("provider-status: not found"));
        assert!(read_with(&failing, &path, 1000).error.is_some());
        assert!(!path.exists(), "a failure is not kept");

        let ok = fake(Ok((1, OUT)));
        assert_eq!(read_with(&ok, &path, 1000).rows.len(), 3);
        assert_eq!(read_with(&ok, &path, 1000 + KEEP_SECS - 1).at, 1000);
        assert_eq!(*ok.calls.borrow(), 1, "a kept answer is not asked again");
        assert_eq!(read_with(&ok, &path, 1000 + KEEP_SECS).at, 1000 + KEEP_SECS);
        assert_eq!(*ok.calls.borrow(), 2, "a stale answer is asked again");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
