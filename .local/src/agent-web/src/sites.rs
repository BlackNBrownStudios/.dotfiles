//! Which site a host serves: the list of kblab sites (home-config's `config/sites.yaml`, served
//! as `<front host>/sites.json`), and the Host allowlist, per-host base URL, Apps menu and brand that
//! come from it.
//!
//! One agent-web serves every host; the Host header picks the site and the site picks its tabs
//! (`hub_core::layout::Tab::site`). Hostnames are not in this public source: they come from the
//! list, read from `AGENT_WEB_SITES_URL` with `curl`. The last good copy is kept beside the
//! sessions (`sites.json`, mode 600), so a restart while the list is unreachable still has it. With
//! no list at all (no URL, no copy) agent-web is as it was before the split: every tab on every
//! host, `AGENT_WEB_BASE_URL` the one base.
//!
//! The base URL of a request is built from the list's entry the Host names, never from the raw
//! Host header: a Host that is not in the list gets a 404 and builds nothing.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

/// How often the list is read again. A file served by another host sends no event, so this is the
/// one place agent-web samples; a site added to the list shows up within it, with no restart.
pub const REFRESH: Duration = Duration::from_secs(600);

/// One site: a host's worth of tabs. `id` is a `hub_core::layout::SITES` id.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub id: String,
    pub title: String,
    pub host: String,
    #[serde(default)]
    pub order: u32,
}

#[derive(Deserialize, Clone, Debug)]
struct Section {
    id: String,
    site: String,
}

/// One system of the directory (`hosts` in the file): the Apps menu lists those of the open site's
/// sections.
#[derive(Deserialize, Clone, Debug)]
struct Entry {
    host: String,
    name: String,
    section: String,
    #[serde(default)]
    api: bool,
}

#[derive(Deserialize)]
struct Doc {
    sites: Vec<Site>,
    #[serde(default)]
    sections: Vec<Section>,
    #[serde(default)]
    hosts: Vec<Entry>,
}

/// The list as read, with the scheme its URLs are built with (the one `AGENT_WEB_BASE_URL` has).
#[derive(Clone, Debug)]
pub struct SiteList {
    sites: Vec<Site>,
    sections: Vec<Section>,
    entries: Vec<Entry>,
    scheme: String,
}

/// A hostname the list may carry: letters, digits, `-` and `.`, no port, no path. Whatever else it
/// holds is refused, so a URL built from it is never anything but `scheme://host`.
fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && !h.starts_with(['.', '-'])
        && !h.ends_with(['.', '-'])
        && h.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

impl SiteList {
    /// Reads the file's JSON. A list with no site, a site that is no `layout::SITES` id, a bad or
    /// repeated host, is an error, so one bad read keeps the last good list rather than serving a
    /// shorter one.
    pub fn parse(text: &str, scheme: &str) -> Result<Self> {
        let mut doc: Doc = serde_json::from_str(text).context("sites.json is not the list")?;
        if doc.sites.is_empty() {
            bail!("sites.json names no site");
        }
        let mut seen = HashSet::new();
        for s in &mut doc.sites {
            s.host = s.host.to_ascii_lowercase();
            if hub_core::layout::site(&s.id).is_none() {
                bail!("site {:?} is not in hub_core::layout::SITES", s.id);
            }
            if !valid_host(&s.host) {
                bail!("site {} has no usable host: {:?}", s.id, s.host);
            }
            if !seen.insert(s.host.clone()) {
                bail!("host {} names two sites", s.host);
            }
        }
        doc.sites.sort_by_key(|s| s.order);
        let mut entries = doc.hosts;
        for e in &mut entries {
            e.host = e.host.to_ascii_lowercase();
        }
        entries.retain(|e| valid_host(&e.host));
        Ok(Self {
            sites: doc.sites,
            sections: doc.sections,
            entries,
            scheme: if scheme == "http" { "http" } else { "https" }.into(),
        })
    }

    /// The site `host` (a `Host` header: port and case ignored) serves, None for a host the list
    /// does not name.
    pub fn site_for(&self, host: &str) -> Option<&Site> {
        let host = host_only(host);
        self.sites.iter().find(|s| s.host == host)
    }

    pub fn site(&self, id: &str) -> Option<&Site> {
        self.sites.iter().find(|s| s.id == id)
    }

    /// `scheme://host` of a site: its base URL and the `Origin` its own pages send.
    pub fn origin(&self, s: &Site) -> String {
        format!("{}://{}", self.scheme, s.host)
    }

    /// Where the brand goes: the first site, the overview of everything.
    pub fn front(&self) -> &Site {
        &self.sites[0]
    }

    /// The Apps menu of site `id`: every site (the open one marked), then, on a site other than
    /// the front one (whose Directory lists every system), the systems of its own sections.
    pub fn apps(&self, id: &str) -> Vec<App> {
        let mut out: Vec<App> = self
            .sites
            .iter()
            .map(|s| App {
                name: s.title.clone(),
                url: self.origin(s),
                current: s.id == id,
            })
            .collect();
        if id != self.front().id {
            let own: HashSet<&str> = self
                .sections
                .iter()
                .filter(|s| s.site == id)
                .map(|s| s.id.as_str())
                .collect();
            let hosts: HashSet<&str> = self.sites.iter().map(|s| s.host.as_str()).collect();
            out.extend(
                self.entries
                    .iter()
                    .filter(|e| own.contains(e.section.as_str()) && !e.api)
                    .filter(|e| !hosts.contains(e.host.as_str()))
                    .map(|e| App {
                        name: e.name.clone(),
                        url: format!("{}://{}", self.scheme, e.host),
                        current: false,
                    }),
            );
        }
        out
    }

    /// Every site's id and origin, for app.js to send a tab to the host that has it.
    pub fn origins(&self) -> Vec<(String, String)> {
        self.sites
            .iter()
            .map(|s| (s.id.clone(), self.origin(s)))
            .collect()
    }
}

/// One Apps menu link.
pub struct App {
    pub name: String,
    pub url: String,
    pub current: bool,
}

/// A `Host` header without its port, lowercased.
pub fn host_only(host: &str) -> String {
    let h = match host.rsplit_once(':') {
        // `[::1]:8799` keeps its brackets' colons and only the port is cut; a bare `::1` has no
        // port to cut.
        Some((h, p))
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && !h.ends_with(':') =>
        {
            h
        }
        _ => host,
    };
    h.trim_end_matches('.').to_ascii_lowercase()
}

/// The list in use, and whether the last read of it failed.
pub struct Sites {
    url: Option<String>,
    scheme: String,
    copy: PathBuf,
    state: RwLock<State>,
}

#[derive(Default)]
struct State {
    list: Option<Arc<SiteList>>,
    /// Why the last read failed; None after a good read. The list in use is then the last good one.
    failed: Option<String>,
}

impl Sites {
    /// The list from the last good copy; `url` is where `run` reads a fresh one from.
    pub fn load(url: Option<String>, scheme: &str, copy: PathBuf) -> Self {
        let list = std::fs::read_to_string(&copy)
            .ok()
            .and_then(|t| SiteList::parse(&t, scheme).ok())
            .map(Arc::new);
        Self {
            url,
            scheme: scheme.into(),
            copy,
            state: RwLock::new(State { list, failed: None }),
        }
    }

    /// `load` from `AGENT_WEB_SITES_URL` and the last good copy in the config dir.
    pub fn from_env(scheme: &str) -> Self {
        let url = std::env::var("AGENT_WEB_SITES_URL")
            .ok()
            .filter(|u| !u.trim().is_empty());
        Self::load(url, scheme, crate::auth::config_dir().join("sites.json"))
    }

    /// No list and no place to read one: the app as it was before the split.
    #[cfg(test)]
    pub fn none() -> Self {
        Self {
            url: None,
            scheme: "https".into(),
            copy: PathBuf::new(),
            state: RwLock::default(),
        }
    }

    /// A fixed list, for a test of the router.
    #[cfg(test)]
    pub(crate) fn fixed(text: &str, scheme: &str) -> Self {
        let s = Self::none();
        s.state.write().unwrap().list = Some(Arc::new(SiteList::parse(text, scheme).unwrap()));
        s
    }

    /// True when a list is meant to be read (a URL is set), whether or not one has been yet.
    pub fn configured(&self) -> bool {
        self.url.is_some()
    }

    pub fn current(&self) -> Option<Arc<SiteList>> {
        self.state.read().unwrap().list.clone()
    }

    /// Why the last read failed, None when it worked or there is nothing to read.
    pub fn failed(&self) -> Option<String> {
        self.state.read().unwrap().failed.clone()
    }

    /// Reads the list now: a good one replaces the list in use and is kept as the copy; a bad one
    /// is logged and leaves the last good one in use.
    pub async fn read(&self) {
        let Some(url) = &self.url else { return };
        match fetch(url).await.and_then(|t| {
            let list = SiteList::parse(&t, &self.scheme)?;
            Ok((t, list))
        }) {
            Ok((text, list)) => {
                if let Err(e) = crate::auth::write_private(&self.copy, text.as_bytes()) {
                    eprintln!("agent-web: could not keep the site list: {e:#}");
                }
                let mut st = self.state.write().unwrap();
                st.list = Some(Arc::new(list));
                st.failed = None;
            }
            Err(e) => {
                eprintln!("agent-web: could not read the site list from {url}: {e:#}");
                self.state.write().unwrap().failed = Some(format!("{e:#}"));
            }
        }
    }

    /// Reads the list again every `REFRESH`, until the process ends. `main` reads it once before
    /// it serves, so the first read is not here.
    pub async fn run(self: Arc<Self>) {
        loop {
            tokio::time::sleep(REFRESH).await;
            self.read().await;
        }
    }
}

async fn fetch(url: &str) -> Result<String> {
    let out = tokio::process::Command::new("curl")
        .args([
            "-sS",
            "--fail",
            "--max-time",
            "10",
            "--max-filesize",
            "1048576",
            "--",
            url,
        ])
        .output()
        .await
        .context("could not run curl")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    String::from_utf8(out.stdout).context("the list is not text")
}

#[cfg(test)]
pub(crate) const TEST_LIST: &str = r#"{
  "sites": [
    {"id": "kblab", "title": "kblab", "order": 1, "host": "kblab.example"},
    {"id": "work", "title": "Work", "order": 2, "host": "work.example"},
    {"id": "agents", "title": "Agents", "order": 3, "host": "agents.example"},
    {"id": "ops", "title": "Ops", "order": 4, "host": "ops.example"}
  ],
  "sections": [
    {"id": "public", "site": "kblab"},
    {"id": "agents", "site": "agents"},
    {"id": "ops", "site": "ops"}
  ],
  "hosts": [
    {"host": "kblab.example", "name": "Front", "section": "public", "api": false},
    {"host": "ops.example", "name": "Ops", "section": "ops", "api": false},
    {"host": "status.example", "name": "Status", "section": "ops", "api": false},
    {"host": "ntfy.example", "name": "Ntfy", "section": "ops", "api": true},
    {"host": "mem0.example", "name": "Mem0", "section": "agents", "api": false}
  ]
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> SiteList {
        SiteList::parse(TEST_LIST, "https").unwrap()
    }

    #[test]
    fn a_host_names_its_site_ignoring_port_and_case() {
        let l = list();
        assert_eq!(l.site_for("ops.example").unwrap().id, "ops");
        assert_eq!(l.site_for("OPS.example:8443").unwrap().id, "ops");
        assert_eq!(l.site_for("ops.example.").unwrap().id, "ops");
        for no in [
            "hass.example",
            "ops.example.evil",
            "evil-ops.example",
            "",
            "127.0.0.1:8799",
        ] {
            assert!(l.site_for(no).is_none(), "{no:?}");
        }
    }

    #[test]
    fn the_origin_is_built_from_the_entry_not_the_header() {
        let l = list();
        let s = l.site_for("OPS.example:8443").unwrap();
        assert_eq!(l.origin(s), "https://ops.example");
        let dev = SiteList::parse(TEST_LIST, "http").unwrap();
        assert_eq!(dev.origin(dev.site("work").unwrap()), "http://work.example");
    }

    #[test]
    fn the_apps_menu_lists_every_site_and_a_sites_own_systems() {
        let l = list();
        let names = |id: &str| -> Vec<(String, bool)> {
            l.apps(id)
                .into_iter()
                .map(|a| (a.name, a.current))
                .collect()
        };
        // The front site has no extras: its Directory lists every system.
        assert_eq!(names("kblab").len(), 4);
        assert!(names("kblab")[0].1 && !names("kblab")[1].1);
        // Ops adds Status; its own host and an api-only host are not links.
        let ops: Vec<String> = l.apps("ops").into_iter().map(|a| a.name).collect();
        assert_eq!(ops, ["kblab", "Work", "Agents", "Ops", "Status"]);
        let agents: Vec<String> = l.apps("agents").into_iter().map(|a| a.name).collect();
        assert_eq!(agents, ["kblab", "Work", "Agents", "Ops", "Mem0"]);
        assert_eq!(l.front().id, "kblab");
    }

    #[test]
    fn a_bad_list_is_refused_whole() {
        for bad in [
            "not json",
            r#"{"sites": []}"#,
            r#"{"sites": [{"id": "nope", "title": "x", "host": "a.example"}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": "a.example/x"}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": "a.example:80"}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": ""}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": "a.example"}, {"id": "work", "title": "y", "host": "A.example"}]}"#,
        ] {
            assert!(SiteList::parse(bad, "https").is_err(), "{bad}");
        }
    }

    #[test]
    fn the_last_good_copy_is_read_at_start_and_a_bad_one_is_not() {
        let dir = std::env::temp_dir().join(format!(
            "agent-web-sites-{}",
            crate::auth::random_hex(6).unwrap()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("sites.json");
        assert!(Sites::load(None, "https", copy.clone()).current().is_none());
        std::fs::write(&copy, "garbage").unwrap();
        assert!(Sites::load(None, "https", copy.clone()).current().is_none());
        std::fs::write(&copy, TEST_LIST).unwrap();
        let s = Sites::load(None, "https", copy);
        assert_eq!(s.current().unwrap().front().host, "kblab.example");
        assert!(s.failed().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn host_only_cuts_a_port_and_a_trailing_dot() {
        assert_eq!(host_only("A.b:443"), "a.b");
        assert_eq!(host_only("a.b."), "a.b");
        assert_eq!(host_only("[::1]:8799"), "[::1]");
        assert_eq!(host_only("::1"), "::1");
        assert_eq!(host_only("a.b"), "a.b");
    }
}
