//! Which site a host serves: the list of kblab sites (home-config's `config/sites.yaml`, served
//! as `<front host>/sites.json`, parsed by `hub_core::sites`, the one reader the hub TUI shares),
//! and the Host allowlist, per-host base URL, site switcher and brand that come from it. This
//! module fetches the list and keeps its last good copy (`hub_core::sites::copy_path`).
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

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};

pub use hub_core::sites::Site;

/// How often the list is read again. A file served by another host sends no event, so this is the
/// one place agent-web samples; a site added to the list shows up within it, with no restart.
pub const REFRESH: Duration = Duration::from_secs(600);

/// The list as read (`hub_core::sites::List`, the one parser the hub TUI reads too), with the
/// scheme and port its URLs are built with: `AGENT_WEB_BASE_URL`'s, so a dev instance on
/// `http://127.0.0.1:8799` links `http://work.localhost:8799` and the live one `https://work.<domain>`.
#[derive(Clone, Debug)]
pub struct SiteList {
    list: hub_core::sites::List,
    scheme: String,
    /// `:<port>` when the base URL names one, else empty. The list's hosts never carry a port
    /// (`hub_core::sites::valid_host`), so the instance's own port is the only one a URL gets.
    port: String,
}

/// The scheme and `:<port>` of `base` (`AGENT_WEB_BASE_URL`, or a bare `http`/`https`): http only
/// when it says so, and a port only when it names one (`split_port`) other than the scheme's
/// default, which browsers leave out of `Origin` (`hosts::same_origin` compares it exactly).
fn shape(base: &str) -> (&'static str, String) {
    let scheme = if base == "http" || base.starts_with("http://") {
        "http"
    } else {
        "https"
    };
    let authority = base
        .split_once("://")
        .map_or("", |(_, rest)| rest.split('/').next().unwrap_or(""));
    let port = match split_port(authority).1 {
        Some(p) if !(scheme == "https" && p == "443" || scheme == "http" && p == "80") => {
            format!(":{p}")
        }
        _ => String::new(),
    };
    (scheme, port)
}

/// `authority` (a `Host` header or a URL's host part) split into its host and its port of digits:
/// `[::1]:8799` keeps its brackets' colons and only the port is cut; a bare `::1` has no port.
/// The one port rule `host_only` and `shape` share.
fn split_port(authority: &str) -> (&str, Option<&str>) {
    match authority.rsplit_once(':') {
        Some((h, p))
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) && !h.ends_with(':') =>
        {
            (h, Some(p))
        }
        _ => (authority, None),
    }
}

impl SiteList {
    /// Reads the file's JSON (`hub_core::sites::List::parse`): a list with no site, a site that is
    /// no `layout::SITES` id, a bad or repeated host, is an error, so one bad read keeps the last
    /// good list rather than serving a shorter one.
    /// `base` is `AGENT_WEB_BASE_URL` (or a bare scheme), whose scheme and port every URL shares.
    pub fn parse(text: &str, base: &str) -> Result<Self> {
        let (scheme, port) = shape(base);
        Ok(Self {
            list: hub_core::sites::List::parse(text).map_err(|e| anyhow!(e))?,
            scheme: scheme.into(),
            port,
        })
    }

    /// The site `host` (a `Host` header: port and case ignored) serves, None for a host the list
    /// does not name.
    pub fn site_for(&self, host: &str) -> Option<&Site> {
        let host = host_only(host);
        self.list.sites.iter().find(|s| s.host == host)
    }

    pub fn site(&self, id: &str) -> Option<&Site> {
        self.list.sites.iter().find(|s| s.id == id)
    }

    /// `scheme://host[:port]` of a site: its base URL and the `Origin` its own pages send.
    pub fn origin(&self, s: &Site) -> String {
        format!("{}://{}{}", self.scheme, s.host, self.port)
    }

    /// Where the brand goes: the first listed site in `layout::SITES` order, the kblab overview,
    /// or the next listed site when the list has no kblab host (the Directory names it unlisted).
    pub fn front(&self) -> &Site {
        &self.list.sites[0]
    }

    /// Every site, in `layout::SITES` order: the site switcher.
    pub fn sites(&self) -> &[Site] {
        &self.list.sites
    }

    /// The kblab Overview's Directory: every system the list names, in section order.
    pub fn directory(&self) -> hub_core::sites::Directory {
        self.list.directory()
    }

    /// Every site's id and origin, for app.js to send a tab to the host that has it.
    pub fn origins(&self) -> Vec<(String, String)> {
        self.list
            .sites
            .iter()
            .map(|s| (s.id.clone(), self.origin(s)))
            .collect()
    }
}

/// A `Host` header without its port, lowercased.
pub fn host_only(host: &str) -> String {
    split_port(host)
        .0
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// The list in use, and whether the last read of it failed.
pub struct Sites {
    url: Option<String>,
    /// `AGENT_WEB_BASE_URL`, whose scheme and port the list's URLs take (`SiteList::parse`).
    base: String,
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
    pub fn load(url: Option<String>, base: &str, copy: PathBuf) -> Self {
        let list = std::fs::read_to_string(&copy)
            .ok()
            .and_then(|t| SiteList::parse(&t, base).ok())
            .map(Arc::new);
        Self {
            url,
            base: base.into(),
            copy,
            state: RwLock::new(State { list, failed: None }),
        }
    }

    /// `load` from `AGENT_WEB_SITES_URL` and the last good copy in the config dir.
    pub fn from_env(base: &str) -> Self {
        let url = std::env::var("AGENT_WEB_SITES_URL")
            .ok()
            .filter(|u| !u.trim().is_empty());
        Self::load(url, base, hub_core::sites::copy_path())
    }

    /// No list and no place to read one: the app as it was before the split.
    #[cfg(test)]
    pub fn none() -> Self {
        Self {
            url: None,
            base: "https".into(),
            copy: PathBuf::new(),
            state: RwLock::default(),
        }
    }

    /// A fixed list, for a test of the router.
    #[cfg(test)]
    pub(crate) fn fixed(text: &str, base: &str) -> Self {
        let s = Self::none();
        s.state.write().unwrap().list = Some(Arc::new(SiteList::parse(text, base).unwrap()));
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
            let list = SiteList::parse(&t, &self.base)?;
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
pub(crate) use hub_core::sites::TEST_LIST;

/// The Directory as the Overview's shared table views it: the page of hosts the `d`-prefixed view
/// keys keep (`rows`), the `table` that drew them, and the hosts left out (`skipped`, `unlisted`).
pub fn directory(d: &hub_core::sites::Directory, q: &HashMap<String, String>) -> serde_json::Value {
    use hub_core::sites::DirHost;
    let k = hub_core::table::Keys::of(q, "d");
    let (mut rows, mut table) = k.view::<DirHost>().summary(&d.hosts);
    hub_core::table::page(
        &mut rows,
        &mut table,
        k.page(),
        hub_core::layout::page_rows("kblab/directory"),
    );
    serde_json::json!({ "rows": rows, "table": table, "skipped": d.skipped, "unlisted": d.unlisted })
}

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
    fn the_origin_keeps_the_base_urls_scheme_and_port() {
        let live = SiteList::parse(TEST_LIST, "https://agents.example").unwrap();
        assert_eq!(
            live.origin(live.site("work").unwrap()),
            "https://work.example"
        );
        let dev = SiteList::parse(TEST_LIST, "http://127.0.0.1:8799").unwrap();
        assert_eq!(
            dev.origin(dev.site("work").unwrap()),
            "http://work.example:8799"
        );
        assert_eq!(dev.site_for("work.example:8799").unwrap().id, "work");
        // Negative controls: no port, a path, an IPv6 base without one, a port that is not digits,
        // and the scheme's default port, which a browser's `Origin` leaves out.
        for (base, want) in [
            ("https://a.example/x:9", "https://work.example"),
            ("http://[::1]", "http://work.example"),
            ("http://[::1]:8799", "http://work.example:8799"),
            ("http://a.example:x", "http://work.example"),
            ("https://a.example:443", "https://work.example"),
            ("http://a.example:80", "http://work.example"),
            ("http://a.example:443", "http://work.example:443"),
        ] {
            let l = SiteList::parse(TEST_LIST, base).unwrap();
            assert_eq!(l.origin(l.site("work").unwrap()), want, "{base}");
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
