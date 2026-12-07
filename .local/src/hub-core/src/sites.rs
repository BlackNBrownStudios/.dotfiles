//! The list of kblab sites and every system they front: home-config's `config/sites.yaml`, which
//! its generator writes as `sites.json` and serves at `<front host>/sites.json`. One parser for
//! both surfaces (dashboards.md rule 8): agent-web reads the list from its URL, keeps the last good
//! copy ([`copy_path`], mode 600) and builds its Host allowlist from `sites`; the hub TUI reads
//! that copy. Hostnames are never in this public source, only in the list.
//!
//! The Directory, a section of the kblab Overview, is [`List::directory`]: every host a person can
//! open, one row each in section order, a table on the shared table (`impl Row for DirHost`). It
//! is the live view of home-config's static front page, which
//! nginx serves only while agent-web is unreachable.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};

use crate::display::Shown;
use crate::links::Link;
use crate::table::{Row, Val};

/// One site: a `layout::SITES` id and the host that serves it. Its title and its place come from
/// `layout::SITES`, the one home of both; a `title` or `order` key in the file is ignored.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Site {
    pub id: String,
    pub host: String,
}

impl Site {
    /// Its `layout::SITES` title: the sidebar heading and the site switcher's name for it.
    pub fn title(&self) -> &'static str {
        crate::layout::site(&self.id)
            .expect("List::parse admits only layout::SITES ids")
            .title
    }

    /// The name a page on it goes by: the brand on the front site (`layout::SITES` first), its
    /// title on any other.
    pub fn name(&self) -> &'static str {
        if self.id == crate::layout::SITES[0].id {
            crate::layout::BRAND
        } else {
            self.title()
        }
    }
}

/// One heading of the Directory, in `order`. `site` is the site that owns it.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Section {
    pub id: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: Shown,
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

/// The list as read: the sites in `layout::SITES` order, the sections in `order` (one per id), the hosts as
/// listed. Sections and hosts read entry by entry ([`each`]): one that does not read is None, so a
/// bad Directory entry never refuses the list the Host allowlist comes from.
#[derive(Deserialize, Clone, Debug)]
pub struct List {
    pub sites: Vec<Site>,
    #[serde(default, deserialize_with = "each")]
    pub sections: Vec<Option<Section>>,
    #[serde(default, deserialize_with = "each")]
    pub hosts: Vec<Option<Host>>,
}

/// Reads an array entry by entry, None for an entry that is not a `T`.
fn each<'de, D: Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> Result<Vec<Option<T>>, D::Error> {
    let raw = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(raw
        .into_iter()
        .map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// One system the Directory links to, and the title of the section it is under.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct DirHost {
    pub name: String,
    pub section: Shown,
    pub host: String,
    pub url: String,
}

/// The Directory on the shared table: one row a system, its section a column and a dropdown, so a
/// search or a section pick narrows every section at once. The list's order is the default.
impl Row for DirHost {
    const COLUMNS: &'static [&'static str] = &["name", "section", "host"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["section"];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["section", "host"];

    fn val(&self, col: &str) -> Val {
        match col {
            "name" => Val::Text(self.name.clone()),
            "section" => Val::Text(self.section.full().to_string()),
            "host" => Val::Text(self.host.clone()),
            _ => Val::None,
        }
    }

    fn in_state(&self, _state: &str) -> bool {
        true
    }

    /// The name opens the system, in a new tab.
    fn link(&self, col: &str) -> Option<Link> {
        (col == "name").then(|| Link::Url(self.url.clone()))
    }
}

/// The Directory: every host a person can open, by section, the names of hosts left out because their URL is not one a
/// browser should open (anything but `http://` or `https://`), and the titles of `layout::SITES`
/// sites the list gives no host, so a bad or missing entry is said, not hidden.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Directory {
    pub hosts: Vec<DirHost>,
    pub skipped: Vec<String>,
    pub unlisted: Vec<String>,
}

/// The heading of hosts whose section the list does not name.
const OTHER: &str = "Other";

/// How a hosts entry that does not read is named among the skipped.
const UNREADABLE: &str = "an entry that does not read";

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
        doc.sites
            .sort_by_key(|s| crate::layout::SITES.iter().position(|l| l.id == s.id));
        let mut ids = HashSet::new();
        doc.sections
            .retain(|s| s.as_ref().is_some_and(|s| ids.insert(s.id.clone())));
        doc.sections
            .sort_by_key(|s| s.as_ref().map_or(0, |s| s.order));
        Ok(doc)
    }

    /// The title of each `layout::SITES` site the list gives no host, in `SITES` order: a site
    /// whose tabs no host serves.
    pub fn unlisted(&self) -> Vec<String> {
        crate::layout::SITES
            .iter()
            .filter(|l| !self.sites.iter().any(|s| s.id == l.id))
            .map(|l| l.title.to_string())
            .collect()
    }

    /// Every host a person can open (no `api` host), by its section in section order, each
    /// section's hosts in the list's order, named by `name` or else its host. A host whose section
    /// the list does not name goes under a last "Other" section; a section with no host is left
    /// out. A host with no URL to open, or an entry that does not read, is named in `skipped`.
    pub fn directory(&self) -> Directory {
        let mut d = Directory {
            unlisted: self.unlisted(),
            ..Directory::default()
        };
        let sections = || self.sections.iter().flatten();
        let known: HashSet<&str> = sections().map(|s| s.id.as_str()).collect();
        // Each shown host under its section's id, None for one the list does not name, with its
        // name, host and URL.
        let mut by: Vec<(Option<&str>, &str, &str, &str)> = vec![];
        for h in &self.hosts {
            let Some(h) = h.as_ref().filter(|h| !h.api) else {
                if h.is_none() {
                    d.skipped.push(UNREADABLE.into());
                }
                continue;
            };
            let name = if h.name.is_empty() { &h.host } else { &h.name };
            if !openable(&h.url) {
                d.skipped.push(name.clone());
                continue;
            }
            let id = Some(h.section.as_str()).filter(|s| known.contains(s));
            by.push((id, name, &h.host, &h.url));
        }
        let heads = sections().map(|s| {
            let title = if s.title.is_empty() {
                Shown::name(&s.id)
            } else {
                s.title.clone()
            };
            (Some(s.id.as_str()), title)
        });
        for (id, title) in heads.chain([(None, Shown::name(OTHER))]) {
            d.hosts.extend(
                by.iter()
                    .filter(|(of, ..)| *of == id)
                    .map(|(_, name, host, url)| DirHost {
                        name: name.to_string(),
                        section: title.clone(),
                        host: host.to_string(),
                        url: url.to_string(),
                    }),
            );
        }
        d
    }
}

/// agent-web's state directory: `$XDG_CONFIG_HOME/agent-web`, else `~/.config/agent-web`. The one
/// resolver, so the hub TUI reads the copy where agent-web keeps it.
pub fn agent_web_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| agent_core::session::home().join(".config"))
        .join("agent-web")
}

/// Where agent-web keeps the last good list, `sites.json` in [`agent_web_dir`].
pub fn copy_path() -> PathBuf {
    agent_web_dir().join("sites.json")
}

/// The list agent-web last kept, for a reader that does not fetch it (the hub TUI). A machine
/// whose agent-web never read one has none, and the error says so.
pub fn read_copy() -> Result<List, String> {
    let path = copy_path();
    let text = std::fs::read_to_string(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            "no site list on this machine: agent-web keeps it once it reads one".to_string()
        }
        _ => format!("site list {}: {e}", crate::reading::NOT_READ),
    })?;
    List::parse(&text)
}

/// A list for tests (here and, by the `fixtures` feature, in agent-web and the hub TUI): the four
/// sites on `*.example`, a section of each kind, an `api` host and a host whose section the list
/// does not name.
#[cfg(any(test, feature = "fixtures"))]
pub const TEST_LIST: &str = r#"{
  "sites": [
    {"id": "kblab", "host": "kblab.example"},
    {"id": "ops", "host": "ops.example"},
    {"id": "agents", "host": "agents.example"},
    {"id": "work", "host": "work.example"}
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

    /// The hosts grouped by section, in order, as the Directory used to nest them.
    fn titles(d: &Directory) -> Vec<(&str, Vec<&str>)> {
        let mut out: Vec<(&str, Vec<&str>)> = vec![];
        for h in &d.hosts {
            match out.last_mut() {
                Some((t, names)) if *t == h.section.text() => names.push(&h.name),
                _ => out.push((h.section.text(), vec![&h.name])),
            }
        }
        out
    }

    #[test]
    fn the_directory_table_narrows_by_section_and_by_a_word() {
        use crate::table::View;
        let d = List::parse(TEST_LIST).unwrap().directory();
        let names = |q: &str| -> Vec<String> {
            View::new::<DirHost>(q, "", "", "")
                .summary(&d.hosts)
                .0
                .iter()
                .map(|h| h.name.clone())
                .collect()
        };
        assert_eq!(
            names("section:Ops"),
            ["Ops", "Status"],
            "a section pick keeps its rows"
        );
        assert_eq!(
            names("mem0"),
            ["Mem0"],
            "a bare word finds a row by its text"
        );
        assert_eq!(
            names("").len(),
            d.hosts.len(),
            "the one chip keeps every row"
        );
        let (_, t) = View::new::<DirHost>("", "", "", "").summary(&d.hosts);
        assert_eq!(
            serde_json::to_value(&t).unwrap()["links"][0]["name"],
            "https://kblab.example",
            "the name opens the system"
        );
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
            .replace(
                "https://mem0.example",
                r#"https://mem0.example\" onclick=\"x"#,
            )
            .replace("https://lost.example", "");
        let d = List::parse(&text).unwrap().directory();
        assert_eq!(d.skipped, ["Status", "Mem0", "Lost"]);
        assert_eq!(
            titles(&d),
            [("Public", vec!["Front"]), ("Ops", vec!["Ops"])]
        );
    }

    #[test]
    fn a_bad_directory_entry_is_named_and_refuses_nothing() {
        let text = TEST_LIST
            .replace(r#""url": "https://status.example""#, r#""url": null"#)
            .replace(r#""order": 2, "site": "agents""#, r#""order": "2", "site": "agents""#)
            .replace(r#""name": "Lost", "#, "")
            .replace(
                r#"{"id": "ops", "title": "Ops", "order": 3"#,
                r#"{"id": "ops", "title": "Ops", "order": 3, "site": "ops"}, {"id": "ops", "title": "Again", "order": 5"#,
            );
        let l = List::parse(&text).unwrap();
        assert_eq!(
            l.sites.len(),
            4,
            "the sites, and so the allowlist, still read"
        );
        let d = l.directory();
        assert_eq!(d.skipped, [UNREADABLE]);
        assert_eq!(
            titles(&d),
            [
                ("Public", vec!["Front"]),
                ("Ops", vec!["Ops"]),
                ("Other", vec!["Mem0", "lost.example"]),
            ],
            "a repeated section id is one heading; an unread section's hosts go under Other; no name reads as the host"
        );
    }

    #[test]
    fn a_sites_title_and_place_are_hub_cores_and_the_lists_own_are_ignored() {
        // TEST_LIST names ops before agents and work; the order is `layout::SITES`.
        let l = List::parse(TEST_LIST).unwrap();
        let ids: Vec<&str> = l.sites.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["kblab", "work", "agents", "ops"]);
        let old = r#"{"sites": [{"id": "ops", "title": "Elsewhere", "order": 1, "host": "ops.example"},
            {"id": "kblab", "title": "kblab", "order": 9, "host": "kblab.example"}]}"#;
        let l = List::parse(old).unwrap();
        let names: Vec<(&str, &str)> = l.sites.iter().map(|s| (s.title(), s.name())).collect();
        assert_eq!(names, [("Overview", "kblab"), ("Ops", "Ops")]);
    }

    #[test]
    fn a_hub_core_site_with_no_host_is_named_in_the_directory() {
        assert!(List::parse(TEST_LIST)
            .unwrap()
            .directory()
            .unlisted
            .is_empty());
        let l = List::parse(r#"{"sites": [{"id": "ops", "host": "ops.example"}]}"#).unwrap();
        assert_eq!(l.directory().unlisted, ["Overview", "Work", "Agents"]);
    }

    #[test]
    fn a_list_with_no_sections_or_hosts_still_reads() {
        let l = List::parse(r#"{"sites": [{"id": "ops", "host": "ops.example"}]}"#).unwrap();
        let d = l.directory();
        let unlisted = ["Overview", "Work", "Agents"].map(String::from).to_vec();
        assert_eq!(
            d,
            Directory {
                unlisted,
                ..Directory::default()
            }
        );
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
