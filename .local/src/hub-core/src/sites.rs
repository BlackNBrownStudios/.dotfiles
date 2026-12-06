//! The list of kblab sites and every system they front: home-config's `config/sites.yaml`, which
//! its generator writes as `sites.json` and serves at `<front host>/sites.json`. One parser for
//! both surfaces (dashboards.md rule 8): agent-web reads the list from its URL, keeps the last good
//! copy ([`copy_path`], mode 600) and builds its Host allowlist from `sites`; the hub TUI reads
//! that copy. Hostnames are never in this public source, only in the list.
//!
//! The Directory, a section of the kblab Overview, is [`List::directory`]: every host a person can
//! open, grouped by its section. It is the live view of home-config's static front page, which
//! nginx serves only while agent-web is unreachable.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// One site: a host's worth of tabs. `id` is a `layout::SITES` id.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub id: String,
    pub title: String,
    pub host: String,
    #[serde(default)]
    pub order: u32,
}

/// One heading of the Directory, in `order`. `site` is the site that owns it.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Section {
    pub id: String,
    pub title: String,
    pub order: u32,
    pub site: String,
}

/// One system: its host, the name a person knows it by, the URL that opens it and its section.
/// An `api` host has nothing to open in a browser (a webhook receiver, an S3 API).
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Host {
    pub host: String,
    pub name: String,
    pub url: String,
    pub api: bool,
    pub section: String,
}

/// The list as read: the sites in `order`, the sections in `order`, the hosts as listed.
#[derive(Deserialize, Clone, Debug)]
pub struct List {
    pub sites: Vec<Site>,
    #[serde(default)]
    pub sections: Vec<Section>,
    #[serde(default)]
    pub hosts: Vec<Host>,
}

/// One Directory heading and the systems under it.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct DirSection {
    pub id: String,
    pub title: String,
    pub hosts: Vec<DirHost>,
}

/// One system the Directory links to.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct DirHost {
    pub name: String,
    pub host: String,
    pub url: String,
}

/// The Directory: its sections, and the names of hosts left out because their URL is not one a
/// browser should open (anything but `http://` or `https://`), so a bad entry is said, not hidden.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Directory {
    pub sections: Vec<DirSection>,
    pub skipped: Vec<String>,
}

/// The heading of hosts whose section the list does not name.
const OTHER: &str = "Other";

/// A hostname the list may carry: letters, digits, `-` and `.`, no port, no path. Whatever else it
/// holds is refused, so a URL built from it is never anything but `scheme://host`.
pub fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && !h.starts_with(['.', '-'])
        && !h.ends_with(['.', '-'])
        && h.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

/// A URL the Directory may link: `http(s)://` and nothing that could break out of an attribute.
fn openable(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && url.len() > "http://".len()
        && !url
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'"' || b == b'<' || b == b'>')
}

impl List {
    /// Reads the file's JSON. A list with no site, a site that is no `layout::SITES` id, a bad or
    /// repeated site host, is an error, so one bad read keeps the last good list rather than
    /// serving a shorter one. Sections and hosts only feed the Directory, which says what it
    /// leaves out, so a bad one there refuses nothing.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut doc: List =
            serde_json::from_str(text).map_err(|e| format!("sites.json is not the list: {e}"))?;
        if doc.sites.is_empty() {
            return Err("sites.json names no site".into());
        }
        let mut seen = HashSet::new();
        for s in &mut doc.sites {
            s.host = s.host.to_ascii_lowercase();
            if crate::layout::site(&s.id).is_none() {
                return Err(format!("site {:?} is not in hub_core::layout::SITES", s.id));
            }
            if !valid_host(&s.host) {
                return Err(format!("site {} has no usable host: {:?}", s.id, s.host));
            }
            if !seen.insert(s.host.clone()) {
                return Err(format!("host {} names two sites", s.host));
            }
        }
        doc.sites.sort_by_key(|s| s.order);
        doc.sections.sort_by_key(|s| s.order);
        Ok(doc)
    }

    /// Every host a person can open (no `api` host), under its section in section order, each
    /// section's hosts in the list's order. A host whose section the list does not name goes under
    /// a last "Other" heading; a section with no host is left out.
    pub fn directory(&self) -> Directory {
        let mut d = Directory::default();
        let known: HashSet<&str> = self.sections.iter().map(|s| s.id.as_str()).collect();
        // Each shown host under its section's id, None for one the list does not name.
        let mut by: Vec<(Option<&str>, DirHost)> = vec![];
        for h in self.hosts.iter().filter(|h| !h.api) {
            if !openable(&h.url) {
                d.skipped.push(h.name.clone());
                continue;
            }
            let id = Some(h.section.as_str()).filter(|s| known.contains(s));
            by.push((
                id,
                DirHost {
                    name: h.name.clone(),
                    host: h.host.clone(),
                    url: h.url.clone(),
                },
            ));
        }
        let heads = self.sections.iter().map(|s| {
            let title = if s.title.is_empty() { &s.id } else { &s.title };
            (Some(s.id.as_str()), title.as_str())
        });
        for (id, title) in heads.chain([(None, OTHER)]) {
            let hosts: Vec<DirHost> = by
                .iter()
                .filter(|(of, _)| *of == id)
                .map(|(_, h)| h.clone())
                .collect();
            if !hosts.is_empty() {
                d.sections.push(DirSection {
                    id: id.unwrap_or_default().into(),
                    title: title.into(),
                    hosts,
                });
            }
        }
        d
    }
}

/// Where agent-web keeps the last good list: `$XDG_CONFIG_HOME/agent-web/sites.json`, else
/// `~/.config/agent-web/sites.json`.
pub fn copy_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| agent_core::session::home().join(".config"))
        .join("agent-web")
        .join("sites.json")
}

/// The list agent-web last kept, for a reader that does not fetch it (the hub TUI). A machine
/// whose agent-web never read one has none, and the error says so.
pub fn read_copy() -> Result<List, String> {
    let path = copy_path();
    let text = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            "no site list on this machine: agent-web keeps it once it reads one".to_string()
        }
        _ => format!("could not read the site list: {e}"),
    })?;
    List::parse(&text)
}

/// A list for tests (here and agent-web's): the four sites on `*.example`, a section of each kind, an `api` host and a
/// host whose section the list does not name.
#[doc(hidden)]
pub const TEST_LIST: &str = r#"{
  "sites": [
    {"id": "kblab", "title": "kblab", "order": 1, "host": "kblab.example"},
    {"id": "work", "title": "Work", "order": 2, "host": "work.example"},
    {"id": "agents", "title": "Agents", "order": 3, "host": "agents.example"},
    {"id": "ops", "title": "Ops", "order": 4, "host": "ops.example"}
  ],
  "sections": [
    {"id": "ops", "title": "Ops", "order": 3, "site": "ops"},
    {"id": "public", "title": "Public", "order": 1, "site": "kblab"},
    {"id": "agents", "title": "Agents", "order": 2, "site": "agents"},
    {"id": "media", "title": "Media", "order": 4, "site": "kblab"}
  ],
  "hosts": [
    {"host": "kblab.example", "name": "Front", "url": "https://kblab.example", "section": "public", "api": false},
    {"host": "ops.example", "name": "Ops", "url": "https://ops.example", "section": "ops", "api": false},
    {"host": "status.example", "name": "Status", "url": "https://status.example", "section": "ops", "api": false},
    {"host": "ntfy.example", "name": "Ntfy", "url": "https://ntfy.example", "section": "ops", "api": true},
    {"host": "mem0.example", "name": "Mem0", "url": "https://mem0.example", "section": "agents", "api": false},
    {"host": "lost.example", "name": "Lost", "url": "https://lost.example", "section": "gone", "api": false}
  ]
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(d: &Directory) -> Vec<(&str, Vec<&str>)> {
        d.sections
            .iter()
            .map(|s| {
                (
                    s.title.as_str(),
                    s.hosts.iter().map(|h| h.name.as_str()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn the_directory_lists_every_openable_host_by_section_in_order() {
        let d = List::parse(TEST_LIST).unwrap().directory();
        assert_eq!(
            titles(&d),
            [
                ("Public", vec!["Front"]),
                ("Agents", vec!["Mem0"]),
                ("Ops", vec!["Ops", "Status"]),
                ("Other", vec!["Lost"]),
            ],
            "api hosts (Ntfy) are left out, an empty section (Media) too, an unknown one goes last"
        );
        assert!(d.skipped.is_empty());
    }

    #[test]
    fn a_url_a_browser_should_not_open_is_skipped_and_named() {
        let text = TEST_LIST
            .replace("https://status.example", "javascript:alert(1)")
            .replace("https://mem0.example", "https://mem0.example\" onclick=\"x")
            .replace("https://lost.example", "");
        let d = List::parse(&text).unwrap().directory();
        assert_eq!(d.skipped, ["Status", "Mem0", "Lost"]);
        assert_eq!(
            titles(&d),
            [("Public", vec!["Front"]), ("Ops", vec!["Ops"])]
        );
    }

    #[test]
    fn a_list_with_no_sections_or_hosts_still_reads() {
        let l = List::parse(r#"{"sites": [{"id": "ops", "title": "Ops", "host": "ops.example"}]}"#)
            .unwrap();
        assert_eq!(l.directory(), Directory::default());
    }

    #[test]
    fn a_bad_site_list_is_refused_whole() {
        for bad in [
            "not json",
            r#"{"sites": []}"#,
            r#"{"sites": [{"id": "nope", "title": "x", "host": "a.example"}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": "a.example/x"}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": "a.example:80"}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": ""}]}"#,
            r#"{"sites": [{"id": "ops", "title": "x", "host": "a.example"}, {"id": "work", "title": "y", "host": "A.example"}]}"#,
        ] {
            assert!(List::parse(bad).is_err(), "{bad}");
        }
    }
}
