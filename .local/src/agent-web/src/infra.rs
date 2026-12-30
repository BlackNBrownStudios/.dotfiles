//! The Infra tab: the hub board's infra pages (`hub`, Prefix i) for the browser. The questions
//! and the judging of the answer are hub-core's `infra::gather`, shared with the TUI, and so are
//! its tables (machines, pools, CI slots, queued jobs) and the local Unity count line; this module caches the
//! answer and applies each table's view from the page's URL.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use axum::http::StatusCode;
use hub_core::infra::Infra;
use hub_core::machine_page::{self, MachinePage};
use hub_core::pool_page::{self, PoolPage};
use hub_core::providers::{Provider, Providers};
use hub_core::table::{self, Keys, Row};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::cache::{off, within, ReadCache};

/// Prometheus evaluates the rules every minute; a second tab or a reload inside this window is
/// served the last answer instead of asking again. Alertmanager is asked in the same gather, so
/// this is its cadence too.
const CACHE_SECS: u64 = 30;

/// The machine page's tables (`#infra/machines/<host>`) and the prefix of each one's view keys in
/// the URL, beside the tab's own; infra.js `MACHINE_TABLES` is written from it.
pub const MACHINE_TABLES: [(&str, &str); 10] = [
    ("devices", "hd"),
    ("slots", "hs"),
    ("running", "hr"),
    ("pods", "hp"),
    ("containers", "hc"),
    ("processes", "hx"),
    ("sessions", "ha"),
    ("down", "hw"),
    ("recent", "hj"),
    ("alerts", "hl"),
];

/// The Providers table's view-key prefix; infra.js `PROV_PRE` is written from it.
pub const PROVIDERS_PRE: &str = "v";

/// provider-status's answer for the Providers section (`hub_core::providers`), read beside the
/// gather and never inside it, so a slow status feed never holds the Prometheus numbers.
/// hub-core keeps the answer for `Providers`' `Kept::KEEP_SECS` in a file, so a fill here is mostly a
/// file read; an answer with an error is shown and read again on the next request.
static PROVIDERS: ReadCache<Providers, 60> = ReadCache::new("providers");

/// The Providers section's document: `Providers::doc` with its rows as a table under the page's
/// view, each row with its `level` (a minor incident is amber, a major one red), as a machine row
/// carries its own.
fn providers_doc(p: &Providers, q: &ViewQuery) -> Value {
    let (rows, table) = Keys::of(q, PROVIDERS_PRE)
        .view::<Provider>()
        .summary(&p.rows);
    let rows: Vec<Value> = rows
        .iter()
        .map(|r| {
            let mut v = json!(r);
            v["level"] = json!(r.level());
            v
        })
        .collect();
    let mut doc = p.doc();
    doc["rows"] = json!(rows);
    doc["table"] = json!(table);
    doc
}

/// How long a request waits on the Providers read. A cold read runs provider-status, which reads
/// each feed in turn (one dead feed costs about 20s), so past this the page is served with the
/// section saying so, and the read goes on in its own task and fills the cache for the next poll.
const PROVIDERS_WAIT: std::time::Duration = std::time::Duration::from_secs(2); // mechanism: a page answers in about this

pub(crate) async fn providers() -> Arc<Providers> {
    let fill = async {
        let read = off(hub_core::kept::read::<hub_core::providers::Providers>);
        match PROVIDERS.get_if((), read, |p| p.error.is_none()).await {
            Ok(p) => p,
            Err(e) => Arc::new(Providers::failed(e)),
        }
    };
    // The page polls, so a late read needs no announcing.
    match within(PROVIDERS_WAIT, fill, |_| ()).await {
        Some(Ok(p)) => p,
        Some(Err(e)) => Arc::new(Providers::failed(format!("the read failed: {e}"))),
        None => Arc::new(Providers::failed("still reading; the next poll shows it")),
    }
}

/// The page's URL query: every table's view keys, by their prefix.
pub type ViewQuery = HashMap<String, String>;

/// The last answer beside its JSON less the CI lists, made once per fill; kept as a failed
/// gather is, inside the answer. A panic in the gather is shown, not kept.
pub struct Cache(ReadCache<(Infra, Map<String, Value>), CACHE_SECS>);

impl Default for Cache {
    fn default() -> Self {
        Self(ReadCache::new("infra"))
    }
}

/// A record page's list `(name, pre)` under its view and cut to the page its keys ask for
/// (`layout::page_rows` of `infra/<name>` a page), beside its name.
fn page_shown<'a, R: Row + Serialize>(
    rows: &[R],
    q: &ViewQuery,
    (name, pre): (&'a str, &str),
) -> (&'a str, Value) {
    let per = hub_core::layout::page_rows(&format!("infra/{name}"));
    (name, paged(rows, q, pre, per))
}

/// One list of a record page under the view its `pre` keys ask for, cut to their page of `per`
/// rows: its rows and the controls that drew them.
pub(crate) fn paged<R: Row + Serialize>(rows: &[R], q: &ViewQuery, pre: &str, per: usize) -> Value {
    let k = Keys::of(q, pre);
    let (mut rows, mut t) = k.view::<R>().summary(rows);
    table::page(&mut rows, &mut t, k.page(), per);
    json!({ "rows": rows, "table": t })
}

/// The answer as JSON less the CI lists, which ride only in `tables`: once per cache fill.
fn with_base(infra: Infra) -> (Infra, Map<String, Value>) {
    let mut base = match serde_json::to_value(&infra) {
        Ok(Value::Object(m)) => m,
        Ok(_) => Map::new(),
        Err(e) => json!({"ok": false, "error": e.to_string()})
            .as_object()
            .cloned()
            .unwrap_or_default(),
    };
    if let Some(ci) = base.get_mut("ci").and_then(Value::as_object_mut) {
        for k in ["rows", "queue"] {
            ci.remove(k);
        }
    }
    (infra, base)
}

/// The cached base with each table under the page's view: the base is written, not copied.
#[derive(Serialize)]
struct Body<'a> {
    #[serde(flatten)]
    base: &'a Map<String, Value>,
    /// The Machines inner tab described once (`hub_core::infra::page`), drawn by page.js.
    page: Vec<hub_core::view::Section>,
    providers: Value,
}

/// The answer as JSON, its tables in the page under their views; `failed` is the CI runs that
/// failed in 24h (`builds`), `None` until that read lands.
pub fn render(
    infra: &Infra,
    base: &Map<String, Value>,
    providers: &Providers,
    q: &ViewQuery,
    failed: Option<usize>,
) -> String {
    use hub_core::infra::page::{self, pre, Opts};
    let opts = Opts {
        space: Keys::of(q, pre("space")).view::<hub_core::workload::HostSpace>(),
        machines: Keys::of(q, pre("machines")).view::<hub_core::machines::Machine>(),
        pools: Keys::of(q, pre("pools")).view::<hub_core::machines::Pool>(),
        queued: Keys::of(q, pre("queued")).view::<hub_core::ci::Queued>(),
        runners: Keys::of(q, pre("runners")).view::<hub_core::ci::Slot>(),
        failed,
    };
    serde_json::to_string(&Body {
        base,
        // A clock is told against the read, so a cached answer draws the same page.
        page: page::page_of(infra, &opts, infra.at as i64, &page::SECTIONS),
        providers: providers_doc(providers, q),
    })
    .unwrap_or_else(|e| json!({"ok": false, "error": e.to_string()}).to_string())
}

impl Cache {
    /// The kept answer, the `Arc` a view over it keys on (`cache::Same`).
    pub(crate) async fn answer(&self) -> Arc<(Infra, Map<String, Value>)> {
        let read = async { off(hub_core::infra::gather).await.map(with_base) };
        self.0.get((), read).await.unwrap_or_else(|e| {
            Arc::new(with_base(Infra {
                error: Some(hub_core::display::Shown::note(&e)),
                ..Default::default()
            }))
        })
    }

    /// The Infra tab's answer with the page's views and the Providers section, as JSON; `failed`
    /// reads the CI runs that failed in 24h beside the answer.
    pub async fn get(&self, q: ViewQuery, failed: impl Future<Output = Option<usize>>) -> String {
        let (a, p, f) = tokio::join!(self.answer(), providers(), failed);
        off(move || render(&a.0, &a.1, &p, &q, f))
            .await
            .unwrap_or_else(|e| json!({"ok": false, "error": e}).to_string())
    }

    /// The same answer for Home's health strip and red-now rows.
    pub async fn infra(&self) -> Infra {
        self.answer().await.0.clone()
    }
}

/// One record page cache (a machine's, a pool's, an app's), kept for the name last asked for: each page's
/// history is three week-long range queries (a machine's recent jobs also a pass over the jobs
/// archive), so a reload or the page's own refresh inside `CACHE_SECS` is served the last read.
/// The app keeps one per kind of page, so opening a pool does not drop the machine read. A page
/// with tables keeps its read, `T`, so each request applies its own view without reading again.
pub struct Pages<T = String>(ReadCache<T, CACHE_SECS, String>);

impl<T> Pages<T> {
    pub const fn new(name: &'static str) -> Self {
        Self(ReadCache::new(name))
    }
}

/// The page, its lists sent once: as tables with their rows and links, each under its own view
/// keys (`MACHINE_TABLES`) and paged, not also as the page's own fields.
fn page_json(p: &MachinePage, q: &ViewQuery) -> String {
    let down = p.history.as_ref().map_or(&[][..], |h| h.down.as_slice());
    let empty = hub_core::host_now::HostNow::default();
    let live = p.live.as_ref().unwrap_or(&empty);
    let [devices, slots, running, pods, containers, processes, sessions, down_t, recent, alerts] =
        MACHINE_TABLES;
    with_tables(
        p,
        [
            page_shown(&live.devices, q, devices),
            page_shown(&p.slots, q, slots),
            page_shown(&p.running, q, running),
            page_shown(&live.pods, q, pods),
            page_shown(&live.containers, q, containers),
            page_shown(&live.processes, q, processes),
            page_shown(&live.sessions, q, sessions),
            page_shown(down, q, down_t),
            page_shown(&p.recent, q, recent),
            page_shown(&p.alerts, q, alerts),
        ],
        |o| {
            // Whether any sensor runs hot, over the whole list: the rows sent are its view's page.
            let hot = live.devices.iter().any(|d| d.in_state("hot"));
            o.insert("sensors_hot".into(), hot.into());
            if let Some(h) = o.get_mut("history").and_then(Value::as_object_mut) {
                h.remove("down");
            }
            if let Some(l) = o.get_mut("live").and_then(Value::as_object_mut) {
                for k in ["devices", "pods", "containers", "processes", "sessions"] {
                    l.remove(k);
                }
            }
        },
    )
}

/// A page as JSON with each of `tables` in place of its own field of that name, and `also`
/// for any other field a table replaces.
pub(crate) fn with_tables<const N: usize>(
    p: &impl Serialize,
    tables: [(&str, Value); N],
    also: impl FnOnce(&mut Map<String, Value>),
) -> String {
    let mut v = match serde_json::to_value(p) {
        Ok(v) => v,
        Err(e) => return json!({"error": e.to_string()}).to_string(),
    };
    if let Some(o) = v.as_object_mut() {
        also(o);
        let mut t = Map::new();
        for (k, rows) in tables {
            o.remove(k);
            t.insert(k.into(), rows);
        }
        o.insert("tables".into(), Value::Object(t));
    }
    v.to_string()
}

/// The page with its machines and waiting jobs described once as `page` sections
/// (`hub_core::infra::page::pool_page_of`), each table under its own view keys
/// (`POOL_TABLES`), not also as the page's own fields.
fn pool_json(p: &PoolPage, q: &ViewQuery) -> String {
    use hub_core::infra::page::{pool_page_of, PoolOpts, POOL_TABLES};
    let [(_, machines), (_, waiting)] = POOL_TABLES;
    let o = PoolOpts {
        machines: Keys::of(q, machines).view::<hub_core::machines::Machine>(),
        waiting: Keys::of(q, waiting).view::<hub_core::ci::Queued>(),
    };
    let page = pool_page_of(&p.machines, &p.waiting, &o, p.at as i64);
    let mut v = match serde_json::to_value(p) {
        Ok(v) => v,
        Err(e) => return json!({"error": e.to_string()}).to_string(),
    };
    if let Some(o) = v.as_object_mut() {
        o.remove("machines");
        o.remove("waiting");
        o.insert("page".into(), json!(page));
    }
    v.to_string()
}

impl<T: Send + Sync + 'static> Pages<T> {
    /// `name`'s page: `inputs` reads what the page is made from, only on a miss, and hands back
    /// the read that makes it off the async threads. A name its reader does not know is a 404,
    /// and is not kept.
    pub(crate) async fn get<F>(
        &self,
        name: String,
        inputs: impl Future<Output = F> + Send + 'static,
    ) -> Result<Arc<T>, (StatusCode, String)>
    where
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let read = async move {
            off(inputs.await)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
                .map_err(|e| (StatusCode::NOT_FOUND, e))
        };
        self.0.get(name, read).await
    }
}

/// A kept page as JSON under the request's view, made off the async threads.
pub(crate) async fn as_json<T: Send + Sync + 'static>(
    page: Arc<T>,
    q: ViewQuery,
    json: fn(&T, &ViewQuery) -> String,
) -> Result<String, (StatusCode, String)> {
    off(move || json(&page, &q))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

impl Pages<MachinePage> {
    /// `#infra/machines/<host>`'s read (`hub_core::machine_page`), its tables under `q`.
    pub async fn machine(
        &self,
        s: crate::Shared,
        host: String,
        q: ViewQuery,
    ) -> Result<String, (StatusCode, String)> {
        let h = host.clone();
        let page = self
            .get(host, async move {
                let i = s.infra.infra().await;
                let firing = s.alerts.firing(&s.infra).await;
                let now = hub_core::jobs::now().max(0) as u64;
                let jobs = hub_core::builds::Paths::from_env().jobs;
                move || {
                    machine_page::read(&i, &h, firing.as_deref().map_err(Clone::clone), &jobs, now)
                }
            })
            .await?;
        as_json(page, q, page_json).await
    }
}

impl Pages<PoolPage> {
    /// `#infra/pools/<pool>`'s read (`hub_core::pool_page`), its tables under `q`.
    pub async fn pool(
        &self,
        s: crate::Shared,
        name: String,
        q: ViewQuery,
    ) -> Result<String, (StatusCode, String)> {
        let n = name.clone();
        let page = self
            .get(name, async move {
                let i = s.infra.infra().await;
                let now = hub_core::jobs::now().max(0) as u64;
                move || pool_page::read(&i, &n, now)
            })
            .await?;
        as_json(page, q, pool_json).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine page sends its lists once, as tables.
    #[test]
    fn a_machine_page_sends_its_lists_once_as_tables() {
        let p = MachinePage {
            host: "ws".into(),
            recent: vec![hub_core::machine_page::RecentJob {
                job: "bats".into(),
                ..Default::default()
            }],
            slots: vec![hub_core::machine_page::SlotUse {
                slot: "ws-unity-1".into(),
                state: "busy".into(),
                ..Default::default()
            }],
            history: Some(hub_core::host_history::HostHistory::default()),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&page_json(&p, &ViewQuery::new())).unwrap();
        assert_eq!(v["host"], "ws");
        assert!(v.get("recent").is_none() && v.get("alerts").is_none() && v.get("slots").is_none());
        let slot = &v["tables"]["slots"]["rows"][0];
        assert_eq!(
            (&slot["slot"], &slot["now"]),
            (&json!("ws-unity-1"), &json!("busy"))
        );
        assert!(
            slot["mem"].is_null(),
            "no reading rides as null, never 0: {slot}"
        );
        assert!(v["history"].get("down").is_none() && v["history"].get("hours").is_some());
        assert_eq!(v["tables"]["recent"]["rows"][0]["job"], "bats");
        assert!(v["tables"]["down"]["rows"].is_array() && v["tables"]["alerts"]["rows"].is_array());
        assert!(v["live"].is_null(), "not read: no live part");
        assert!(v["tables"]["pods"]["rows"].as_array().unwrap().is_empty());
    }

    /// Its sensors, pods, containers, processes and sessions ride once, as tables; services stay in `live`.
    #[test]
    fn a_machine_pages_live_lists_ride_as_tables() {
        let p = MachinePage {
            live: Some(hub_core::host_now::HostNow {
                pods: vec![hub_core::host_now::Pod {
                    pod: "frigate-0".into(),
                    ..Default::default()
                }],
                services: vec!["nfs-server".into()],
                sessions: vec![hub_core::host_now::Session {
                    project: "dotfiles".into(),
                    tests: hub_core::display::Shown::note("bats 1.20"),
                    ..Default::default()
                }],
                inventory: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&page_json(&p, &ViewQuery::new())).unwrap();
        assert!(v["live"].get("pods").is_none() && v["live"]["services"][0] == "nfs-server");
        assert!(v["live"].get("sessions").is_none());
        assert_eq!(v["tables"]["sessions"]["rows"][0]["project"], "dotfiles");
        assert_eq!(v["tables"]["pods"]["rows"][0]["pod"], "frigate-0");
        assert!(v["tables"]["devices"]["rows"].is_array());
    }

    #[test]
    fn a_hot_sensor_warns_whatever_its_list_shows() {
        let dev = |name: &str, c: f64| hub_core::host_now::Device {
            device: name.into(),
            hottest: Some(c),
            ..Default::default()
        };
        let p = MachinePage {
            live: Some(hub_core::host_now::HostNow {
                devices: vec![dev("cpu", 96.0), dev("gpu", 52.0)],
                ..Default::default()
            }),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&page_json(&p, &view(&[("hdq", "gpu")]))).unwrap();
        assert_eq!(v["tables"]["devices"]["rows"].as_array().unwrap().len(), 1);
        assert_eq!(
            v["sensors_hot"], true,
            "a search hiding the hot sensor keeps the warning"
        );
    }

    /// The view keys of a request as a map.
    fn view(keys: &[(&str, &str)]) -> ViewQuery {
        keys.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// Each machine page list reads its own prefixed keys and pages: a search on Running leaves
    /// Slots alone, and a page pick on Pods cuts only Pods.
    #[test]
    fn a_machine_page_list_takes_its_own_view_and_pages() {
        use hub_core::ci::Slot;
        use hub_core::host_now::{HostNow, Pod};
        let slot = |pool: &str| Slot {
            host: "ws".into(),
            slot: "1".into(),
            state: "busy".into(),
            pool: pool.into(),
            ..Default::default()
        };
        let n = hub_core::layout::FOLD_ROWS + 10;
        let p = MachinePage {
            running: vec![slot("unity"), slot("gates")],
            live: Some(HostNow {
                pods: (0..n)
                    .map(|i| Pod {
                        pod: format!("p{i}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let q = view(&[("hrq", "pool:unity"), ("hppg", "2")]);
        let v: Value = serde_json::from_str(&page_json(&p, &q)).unwrap();
        assert!(v.get("running").is_none(), "Running rides once, as a table");
        let run = &v["tables"]["running"];
        assert_eq!(run["rows"].as_array().unwrap().len(), 1);
        assert_eq!(run["rows"][0]["pool"], "unity");
        assert_eq!(run["table"]["q"], "pool:unity");
        assert_eq!(
            v["tables"]["slots"]["table"]["q"], "",
            "another list's keys leave it alone"
        );
        let pods = &v["tables"]["pods"];
        assert_eq!(pods["table"]["shown"], n);
        assert_eq!(pods["table"]["pager"]["page"], 2);
        assert_eq!(pods["rows"].as_array().unwrap().len(), 10);
        for (name, _) in MACHINE_TABLES {
            assert!(v["tables"][name]["table"].is_object(), "{name}");
        }
    }

    /// A pool page's lists read their own o-prefixed keys.
    #[test]
    fn a_pool_page_list_takes_its_own_view() {
        let job = |job: &str| hub_core::ci::Queued {
            job: job.into(),
            ..Default::default()
        };
        let p = PoolPage {
            waiting: vec![job("Tests"), job("Lint")],
            ..Default::default()
        };
        let v: Value =
            serde_json::from_str(&pool_json(&p, &view(&[("owq", "Lint"), ("q", "Tests")])))
                .unwrap();
        let w = pool_table(&v, "infra-ow");
        assert_eq!(w["rows"].as_array().unwrap().len(), 1);
        assert_eq!(w["rows"][0]["cells"][0]["v"], "Lint");
        assert_eq!(pool_table(&v, "infra-om")["view"]["q"], "");
    }

    /// One table of a pool page's `page` sections, by its id.
    fn pool_table(v: &Value, id: &str) -> Value {
        v["page"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|s| s["parts"].as_array().unwrap())
            .find(|p| p["kind"] == "table" && p["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id}: {}", v["page"]))
    }

    /// A pool page sends its machines and waiting jobs once, as described tables.
    #[test]
    fn a_pool_page_sends_its_lists_once_as_described_tables() {
        let p = PoolPage {
            pool: "unity".into(),
            machines: vec![hub_core::machines::Machine {
                host: "ws".into(),
                ..Default::default()
            }],
            waiting: vec![hub_core::ci::Queued {
                job: "Tests".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&pool_json(&p, &ViewQuery::new())).unwrap();
        assert_eq!(v["pool"], "unity");
        assert!(v.get("machines").is_none() && v.get("waiting").is_none());
        assert!(v.get("tables").is_none());
        assert_eq!(pool_table(&v, "infra-om")["rows"][0]["cells"][0]["v"], "ws");
        assert_eq!(
            pool_table(&v, "infra-ow")["rows"][0]["cells"][0]["v"],
            "Tests"
        );
    }

    /// Each table reads its own prefixed keys, the Machines tab's in its page, and the CI lists are
    /// sent once, as tables.
    #[test]
    fn each_infra_table_takes_its_own_view() {
        let mut infra = Infra {
            ok: true,
            ..Default::default()
        };
        infra.machines = vec![
            hub_core::machines::Machine {
                host: "a".into(),
                site: "cloud".into(),
                ..Default::default()
            },
            hub_core::machines::Machine {
                host: "b".into(),
                site: "local".into(),
                ..Default::default()
            },
        ];
        let q = view_query(&[("ms", "cloud"), ("ps", "waiting")]);
        let (infra, base) = with_base(infra);
        let out: Value =
            serde_json::from_str(&render(&infra, &base, &Providers::default(), &q, None)).unwrap();
        // The Machines tab's tables ride the page hub-core describes, each under its own keys.
        let table = |id: &str| page_table(&out, id);
        let m = table("infra-m");
        assert_eq!(m["view"]["state"], "cloud");
        assert_eq!(m["rows"].as_array().unwrap().len(), 1);
        assert_eq!(m["rows"][0]["cells"][0]["v"], "a");
        assert_eq!(table("infra-p")["view"]["state"], "waiting");
        assert_eq!(table("infra-sp")["view"]["state"], "");
        assert!(
            table("infra-sp")["cols"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["key"] != "c1"),
            "no class fills a slot here, so none is a column"
        );
        assert_eq!(table("infra-w")["view"]["state"], "");
        assert!(out.get("tables").is_none(), "every table rides the page");
        assert!(out["ci"].get("rows").is_none());
        assert!(out["ci"]["red"].is_array());
    }

    /// The CI runners ride the page's `ci` section under their own keys, in its fold, and the
    /// failed count read beside the gather is its warn line.
    #[test]
    fn the_runners_and_the_failed_count_ride_the_ci_section() {
        let mut infra = Infra {
            ok: true,
            ..Default::default()
        };
        infra.ci.rows = ["razer", "tuf"]
            .map(|host| hub_core::ci::Slot {
                host: host.into(),
                state: "busy".into(),
                ..Default::default()
            })
            .to_vec();
        let (infra, base) = with_base(infra);
        let q = view_query(&[("rq", "tuf")]);
        let out: Value =
            serde_json::from_str(&render(&infra, &base, &Providers::default(), &q, Some(2)))
                .unwrap();
        let r = page_table(&out, "infra-r");
        assert_eq!(r["view"]["q"], "tuf");
        assert_eq!(r["rows"].as_array().unwrap().len(), 1);
        let ci = out["page"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "ci")
            .unwrap();
        assert!(ci.to_string().contains("2 failed in 24h"), "{ci}");
    }

    fn view_query(pairs: &[(&str, &str)]) -> ViewQuery {
        (pairs.iter())
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// The page's table `id`, a fold's parts searched too (the runners sit in the `e` fold).
    fn page_table(out: &Value, id: &str) -> Value {
        let parts = |v: &Value| v["parts"].as_array().cloned().unwrap_or_default();
        (out["page"].as_array().unwrap().iter())
            .flat_map(parts)
            .flat_map(|p| [vec![p.clone()], parts(&p)].concat())
            .find(|p| p["kind"] == "table" && p["id"] == id)
            .unwrap_or_else(|| panic!("{id}: {}", out["page"]))
    }

    /// The Providers section rides the answer as a page table with hub-core's verdict, problems
    /// first, so infra.js judges nothing.
    #[test]
    fn providers_ride_as_a_page_table_with_their_verdict() {
        let p = hub_core::providers::parse(
            1,
            r#"[{"name":"Claude","state":"ok"},
                {"name":"GitHub","state":"incident","incidents":[{"name":"Actions down","impact":"major"}]}]"#,
            5,
        );
        let d = providers_doc(&p, &ViewQuery::new());
        assert_eq!(d["level"], "bad");
        assert_eq!(d["says"][0], "GitHub: Actions down (major)");
        assert_eq!(d["rows"][0]["name"], "GitHub");
        assert_eq!(d["rows"][0]["level"], "bad");
        assert_eq!(d["rows"][1]["level"], "ok");
        assert_eq!(d["table"]["columns"][0]["key"], "provider");
        let incident = providers_doc(&p, &view(&[("vs", "incident")]));
        assert_eq!(
            incident["rows"].as_array().unwrap().len(),
            1,
            "its own v keys: {incident}"
        );
        assert_eq!(incident["rows"][0]["level"], "bad");
        assert_eq!(incident["table"]["state"], "incident");
    }
}
