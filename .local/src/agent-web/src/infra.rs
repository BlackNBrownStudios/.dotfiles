//! The Infra tab: the hub board's infra pages (`hub`, Prefix i) for the browser. The questions
//! and the judging of the answer are hub-core's `infra::gather`, shared with the TUI, and so are
//! its tables (machines, pools, CI slots, queued jobs) and the local Unity tile; this module caches the
//! answer and applies each table's view from the page's URL.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use axum::http::StatusCode;
use hub_core::infra::Infra;
use hub_core::machine_page::{self, MachinePage};
use hub_core::pool_page::{self, PoolPage};
use hub_core::providers::Providers;
use hub_core::table::{Keys, Row};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::cache::{off, within, ReadCache};

/// Prometheus evaluates the rules every minute; a second tab or a reload inside this window is
/// served the last answer instead of asking again. Alertmanager is asked in the same gather, so
/// this is its cadence too.
const CACHE_SECS: u64 = 30;

/// provider-status's answer for the Providers section (`hub_core::providers`), read beside the
/// gather and never inside it, so a slow status feed never holds the Prometheus numbers.
/// hub-core keeps the answer for `Providers`' `Kept::KEEP_SECS` in a file, so a fill here is mostly a
/// file read; an answer with an error is shown and read again on the next request.
static PROVIDERS: ReadCache<Providers, 60> = ReadCache::new("providers");

/// The Providers section as `hub_core::infra::page::providers_section` describes it under the
/// page's view, beside its verdict for the inner tab's flag.
fn providers_doc(p: &Providers, q: &ViewQuery) -> Value {
    use hub_core::infra::page::{pre, providers_section};
    let v = Keys::of(q, pre("providers")).view::<hub_core::providers::Provider>();
    json!({"level": p.level(), "page": [providers_section(Some(p), &v)]})
}

/// How long a request waits on the Providers read. A cold read runs provider-status, which reads
/// each feed in turn (one dead feed costs about 20s), so past this the page is served with the
/// section saying so, and the read goes on in its own task and fills the cache for the next poll.
const PROVIDERS_WAIT: std::time::Duration = std::time::Duration::from_secs(2); // mechanism: a page answers in about this

/// The shared kept answer, with no page-specific wait bound.
pub(crate) async fn providers_read() -> Arc<Providers> {
    let read = off(hub_core::kept::read::<hub_core::providers::Providers>);
    match PROVIDERS.get_if((), read, |p| p.error.is_none()).await {
        Ok(p) => p,
        Err(e) => Arc::new(Providers::failed(e)),
    }
}

pub(crate) async fn providers() -> Arc<Providers> {
    // The page polls, so a late read needs no announcing.
    match within(PROVIDERS_WAIT, providers_read(), |_| ()).await {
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

/// One list of a record page under the view its `pre` keys ask for, cut to their page of `per`
/// rows: its rows and the controls that drew them.
pub(crate) fn paged<R: Row + Serialize>(rows: &[R], q: &ViewQuery, pre: &str, per: usize) -> Value {
    let (rows, t) = Keys::of(q, pre).shown_page(rows, per);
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

/// The page with its lists described once as `page` sections
/// (`hub_core::infra::page::machine_page_of`), each table under its own view keys
/// (`MACHINE_TABLES`) and paged, not also as the page's own fields.
fn page_json(p: &MachinePage, q: &ViewQuery) -> String {
    use hub_core::infra::page::{machine_page_of, MachineOpts};
    let page = machine_page_of(p, &MachineOpts::of(q), p.at as i64);
    let mut v = match serde_json::to_value(p) {
        Ok(v) => v,
        Err(e) => return json!({"error": e.to_string()}).to_string(),
    };
    if let Some(o) = v.as_object_mut() {
        for k in ["slots", "slots_head", "running", "recent", "alerts"] {
            o.remove(k);
        }
        if let Some(h) = o.get_mut("history").and_then(Value::as_object_mut) {
            h.remove("down");
        }
        // The page's parts say everything a live reading holds; the lists are in `page`.
        o.remove("live");
        o.insert("page".into(), json!(page));
    }
    v.to_string()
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

    /// A machine page sends its lists once, as `page` tables, not also as its own fields.
    #[test]
    fn a_machine_page_sends_its_lists_once_as_page_tables() {
        let p = MachinePage {
            host: "ws".into(),
            recent: vec![hub_core::machine_page::RecentJob {
                job: "bats".into(),
                ..Default::default()
            }],
            history: Some(hub_core::host_history::HostHistory::default()),
            live: Some(hub_core::host_now::HostNow {
                services: vec!["nfs-server".into()],
                inventory: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&page_json(&p, &ViewQuery::new())).unwrap();
        assert_eq!(v["host"], "ws");
        for k in ["recent", "alerts", "slots", "running", "live"] {
            assert!(v.get(k).is_none(), "{k} rides once, in page");
        }
        assert!(v["history"].get("down").is_none() && v["history"].get("hours").is_some());
        assert_eq!(
            page_table(&v, "infra-hj")["rows"][0]["cells"][2]["v"],
            "bats"
        );
        let services = v["page"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "services");
        assert!(services.unwrap().to_string().contains("nfs-server"));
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
        let run = page_table(&v, "infra-hr");
        assert_eq!(run["rows"].as_array().unwrap().len(), 1);
        assert_eq!(run["rows"][0]["cells"][1]["v"], "unity");
        assert_eq!(run["view"]["q"], "pool:unity");
        assert_eq!(
            page_table(&v, "infra-hs")["view"]["q"],
            "",
            "another list's keys leave it alone"
        );
        let pods = page_table(&v, "infra-hp");
        assert_eq!(pods["view"]["shown"], n);
        assert_eq!(pods["view"]["pager"]["page"], 2);
        assert_eq!(pods["rows"].as_array().unwrap().len(), 10);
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
        let w = page_table(&v, "infra-ow");
        assert_eq!(w["rows"].as_array().unwrap().len(), 1);
        assert_eq!(w["rows"][0]["cells"][0]["v"], "Lint");
        assert_eq!(page_table(&v, "infra-om")["view"]["q"], "");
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
        assert_eq!(page_table(&v, "infra-om")["rows"][0]["cells"][0]["v"], "ws");
        assert_eq!(
            page_table(&v, "infra-ow")["rows"][0]["cells"][0]["v"],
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
        // The failed tile, opening Runs on its red chip.
        let ci = ci.to_string();
        assert!(ci.contains("failed 24h") && ci.contains("bs=red"), "{ci}");
    }

    fn view_query(pairs: &[(&str, &str)]) -> ViewQuery {
        (pairs.iter())
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// A page's table `id`, a fold's parts searched too (the runners sit in the `e` fold).
    fn page_table(out: &Value, id: &str) -> Value {
        let parts = |v: &Value| v["parts"].as_array().cloned().unwrap_or_default();
        (out["page"].as_array().unwrap().iter())
            .flat_map(parts)
            .flat_map(|p| [vec![p.clone()], parts(&p)].concat())
            .find(|p| p["kind"] == "table" && p["id"] == id)
            .unwrap_or_else(|| panic!("{id}: {}", out["page"]))
    }

    /// The Providers section rides the answer as hub-core describes it, beside its verdict, under
    /// its own view keys, so infra.js judges nothing.
    #[test]
    fn providers_ride_as_a_described_section_with_their_verdict() {
        let p = hub_core::providers::parse(
            1,
            r#"[{"name":"Claude","state":"ok"},
                {"name":"GitHub","state":"incident","incidents":[{"name":"Actions down","impact":"major"}]}]"#,
            5,
        );
        let d = providers_doc(&p, &ViewQuery::new());
        assert_eq!(d["level"], "bad");
        assert_eq!(
            d["page"][0]["parts"][1]["rows"][0]["cells"][0]["v"],
            "GitHub"
        );
        let incident = providers_doc(&p, &view(&[("vs", "incident")]));
        let t = &incident["page"][0]["parts"][1];
        assert_eq!(
            t["rows"].as_array().unwrap().len(),
            1,
            "its own v keys: {incident}"
        );
        assert_eq!(t["view"]["state"], "incident");
    }
}
