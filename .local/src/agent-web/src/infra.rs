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
use hub_core::table::{Keys, Row, View};
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::cache::{off, within, ReadCache};

/// Prometheus evaluates the rules every minute; a second tab or a reload inside this window is
/// served the last answer instead of asking again. Alertmanager is asked in the same gather, so
/// this is its cadence too.
pub(crate) const CACHE_SECS: u64 = 30;

/// The tables on the tab and the prefix of each one's view keys in the URL (`mq`, `ms`, `msort`,
/// `mdir` for Machines); infra.js `INFRA_TABLES` names the same. Jobs keeps the plain keys.
pub const TABLES: [(&str, &str); 5] = [
    ("space", "sp"),
    ("machines", "m"),
    ("pools", "p"),
    ("runners", "r"),
    ("queued", "w"),
];

/// provider-status's answer for the Providers section (`hub_core::providers`), read beside the
/// gather and never inside it, so a slow status feed never holds the Prometheus numbers.
/// hub-core keeps the answer for `providers::KEEP_SECS` in a file, so a fill here is mostly a
/// file read; an answer with an error is shown and read again on the next request.
static PROVIDERS: ReadCache<Value, 60> = ReadCache::new("providers");

/// The Providers section's document: `Providers::doc` with its rows as a page table, each row
/// with its `level` (a minor incident is amber, a major one red), as a machine row carries its own.
fn providers_doc(p: &hub_core::providers::Providers) -> Value {
    let (rows, table) = View::new::<hub_core::providers::Provider>("", "", "", "").summary(&p.rows);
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

pub(crate) async fn providers() -> Value {
    use hub_core::providers::Providers;
    let fill = async {
        let read = off(|| providers_doc(&hub_core::providers::read()));
        match PROVIDERS.get_if((), read, |d| d["error"].is_null()).await {
            Ok(d) => (*d).clone(),
            Err(e) => providers_doc(&Providers::failed(e)),
        }
    };
    // The page polls, so a late read needs no announcing.
    match within(PROVIDERS_WAIT, fill, |_| ()).await {
        Some(Ok(d)) => d,
        Some(Err(e)) => providers_doc(&Providers::failed(format!("the read failed: {e}"))),
        None => providers_doc(&Providers::failed("still reading; the next poll shows it")),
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

/// One table's rows under its view, and the controls that drew them.
fn shown<R: Row + Serialize>(rows: &[R], q: &ViewQuery, pre: &str) -> Value {
    let (rows, table) = Keys::of(q, pre).view::<R>().summary(rows);
    json!({ "rows": rows, "table": table })
}

/// Space's table under its view, each column worded by what heads it (`Space::labels`: a class over
/// its slot) and a slot no class fills left out, so the phone's sort menu says `sort: ci`, never
/// `sort: c1`.
fn space_table(infra: &Infra, q: &ViewQuery, pre: &str) -> Value {
    let mut t = shown(&infra.space.rows(), q, pre);
    let labels = &infra.space.labels;
    if let Some(cols) = t["table"]["columns"].as_array_mut() {
        cols.retain(|c| c["key"].as_str().is_some_and(|k| labels.contains_key(k)));
        for c in cols.iter_mut() {
            let label = c["key"].as_str().and_then(|k| labels.get(k)).copied();
            c["label"] = json!(label);
        }
    }
    t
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
    tables: Map<String, Value>,
    providers: &'a Value,
}

/// The answer as JSON with each table under its view (`tables`).
pub fn render(
    infra: &Infra,
    base: &Map<String, Value>,
    providers: &Value,
    q: &ViewQuery,
) -> String {
    let mut tables = Map::new();
    for (name, pre) in TABLES {
        let t = match name {
            "space" => space_table(infra, q, pre),
            "machines" => shown(&infra.machines, q, pre),
            "pools" => shown(&infra.pools, q, pre),
            "runners" => shown(&infra.ci.rows, q, pre),
            _ => shown(&infra.ci.queue, q, pre),
        };
        tables.insert(name.into(), t);
    }
    serde_json::to_string(&Body {
        base,
        tables,
        providers,
    })
    .unwrap_or_else(|e| json!({"ok": false, "error": e.to_string()}).to_string())
}

impl Cache {
    async fn answer(&self) -> Arc<(Infra, Map<String, Value>)> {
        let read = async { off(hub_core::infra::gather).await.map(with_base) };
        self.0.get((), read).await.unwrap_or_else(|e| {
            Arc::new(with_base(Infra {
                error: Some(e),
                ..Default::default()
            }))
        })
    }

    /// The Infra tab's answer with the page's views and the Providers section, as JSON.
    pub async fn get(&self, q: ViewQuery) -> String {
        let (a, p) = tokio::join!(self.answer(), providers());
        off(move || render(&a.0, &a.1, &p, &q))
            .await
            .unwrap_or_else(|e| json!({"ok": false, "error": e}).to_string())
    }

    /// The same answer for Home's health strip and red-now rows.
    pub async fn infra(&self) -> Infra {
        self.answer().await.0.clone()
    }
}

/// One record page cache (a machine's, a pool's; an app's is releases::AppPages), kept for the name last asked for: each page's
/// history is three week-long range queries (a machine's recent jobs also a pass over the jobs
/// archive), so a reload or the page's own refresh inside `CACHE_SECS` is served the last read.
/// The app keeps one per kind of page, so opening a pool does not drop the machine read.
pub struct Pages(ReadCache<String, CACHE_SECS, String>);

impl Pages {
    pub const fn new(name: &'static str) -> Self {
        Self(ReadCache::new(name))
    }
}

/// The page, its lists sent once: as tables with their rows and links (`shown`, in their own
/// order), not also as the page's own fields.
fn page_json(p: &MachinePage) -> String {
    let none = ViewQuery::new();
    let down = p.history.as_ref().map_or(&[][..], |h| h.down.as_slice());
    let empty = hub_core::host_now::HostNow::default();
    let live = p.live.as_ref().unwrap_or(&empty);
    with_tables(
        p,
        [
            ("slots", shown(&p.slots, &none, "")),
            ("recent", shown(&p.recent, &none, "")),
            ("down", shown(down, &none, "")),
            ("alerts", shown(&p.alerts, &none, "")),
            ("devices", shown(&live.devices, &none, "")),
            ("pods", shown(&live.pods, &none, "")),
            ("containers", shown(&live.containers, &none, "")),
            ("processes", shown(&live.processes, &none, "")),
            ("sessions", shown(&live.sessions, &none, "")),
        ],
        |o| {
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
fn with_tables<const N: usize>(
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

/// The page, its machines and waiting jobs sent once, as tables (`shown`, in their own order).
fn pool_json(p: &PoolPage) -> String {
    let none = ViewQuery::new();
    with_tables(
        p,
        [
            ("machines", shown(&p.machines, &none, "")),
            ("waiting", shown(&p.waiting, &none, "")),
        ],
        |_| {},
    )
}

impl Pages {
    /// `name`'s page: `inputs` reads what the page is made from, only on a miss, and hands back
    /// the read that makes it off the async threads. A name its reader does not know is a 404,
    /// and is not kept.
    pub(crate) async fn get<F>(
        &self,
        name: String,
        inputs: impl Future<Output = F> + Send + 'static,
    ) -> Result<String, (StatusCode, String)>
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        let read = async move {
            off(inputs.await)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
                .map_err(|e| (StatusCode::NOT_FOUND, e))
        };
        self.0.get(name, read).await.map(|s| (*s).clone())
    }

    /// `#infra/machines/<host>`'s read (`hub_core::machine_page`).
    pub async fn machine(
        &self,
        s: crate::Shared,
        host: String,
    ) -> Result<String, (StatusCode, String)> {
        let h = host.clone();
        self.get(host, async move {
            let i = s.infra.infra().await;
            let firing = s.alerts.firing(&s.infra).await;
            let now = hub_core::jobs::now().max(0) as u64;
            let jobs = hub_core::builds::Paths::from_env().jobs;
            move || {
                machine_page::read(&i, &h, firing.as_deref().map_err(Clone::clone), &jobs, now)
                    .map(|p| page_json(&p))
            }
        })
        .await
    }

    /// `#infra/pools/<pool>`'s read (`hub_core::pool_page`).
    pub async fn pool(
        &self,
        s: crate::Shared,
        name: String,
    ) -> Result<String, (StatusCode, String)> {
        let n = name.clone();
        self.get(name, async move {
            let i = s.infra.infra().await;
            let now = hub_core::jobs::now().max(0) as u64;
            move || pool_page::read(&i, &n, now).map(|p| pool_json(&p))
        })
        .await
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
                now: "busy".into(),
                ..Default::default()
            }],
            history: Some(hub_core::host_history::HostHistory::default()),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&page_json(&p)).unwrap();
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
                    tests: "bats 1.20".into(),
                    ..Default::default()
                }],
                inventory: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let v: Value = serde_json::from_str(&page_json(&p)).unwrap();
        assert!(v["live"].get("pods").is_none() && v["live"]["services"][0] == "nfs-server");
        assert!(v["live"].get("sessions").is_none());
        assert_eq!(v["tables"]["sessions"]["rows"][0]["project"], "dotfiles");
        assert_eq!(v["tables"]["pods"]["rows"][0]["pod"], "frigate-0");
        assert!(v["tables"]["devices"]["rows"].is_array());
    }

    /// A pool page sends its machines and waiting jobs once, as tables.
    #[test]
    fn a_pool_page_sends_its_lists_once_as_tables() {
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
        let v: Value = serde_json::from_str(&pool_json(&p)).unwrap();
        assert_eq!(v["pool"], "unity");
        assert!(v.get("machines").is_none() && v.get("waiting").is_none());
        assert_eq!(v["tables"]["machines"]["rows"][0]["host"], "ws");
        assert_eq!(
            v["tables"]["machines"]["table"]["links"][0]["machine"],
            "#infra/machines/ws"
        );
        assert_eq!(v["tables"]["waiting"]["rows"][0]["job"], "Tests");
    }

    /// Each table reads its own prefixed keys, and the CI lists are sent once, as tables.
    #[test]
    fn each_infra_table_takes_its_own_view() {
        let mut infra = Infra {
            ok: true,
            ..Default::default()
        };
        infra.machines = vec![
            hub_core::machines::Machine {
                host: "a".into(),
                place: "cloud".into(),
                ..Default::default()
            },
            hub_core::machines::Machine {
                host: "b".into(),
                place: "local".into(),
                ..Default::default()
            },
        ];
        let q: ViewQuery = [("ms", "cloud"), ("ps", "waiting")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let (infra, base) = with_base(infra);
        let out: Value = serde_json::from_str(&render(&infra, &base, &Value::Null, &q)).unwrap();
        let m = &out["tables"]["machines"];
        assert_eq!(m["table"]["state"], "cloud");
        assert_eq!(m["rows"].as_array().unwrap().len(), 1);
        assert_eq!(m["rows"][0]["where"], "cloud");
        assert_eq!(out["tables"]["pools"]["table"]["state"], "waiting");
        assert_eq!(out["tables"]["runners"]["table"]["state"], "");
        assert_eq!(out["tables"]["space"]["table"]["state"], "");
        assert!(
            out["tables"]["space"]["table"]["columns"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| c["key"] != "c1"),
            "no class fills a slot here, so none is sent"
        );
        for (name, _) in TABLES {
            assert!(out["tables"][name]["table"].is_object(), "{name}");
        }
        assert!(out["ci"].get("rows").is_none());
        assert!(out["ci"]["red"].is_array());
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
        let d = providers_doc(&p);
        assert_eq!(d["level"], "bad");
        assert_eq!(d["says"][0], "GitHub: Actions down (major)");
        assert_eq!(d["rows"][0]["name"], "GitHub");
        assert_eq!(d["rows"][0]["level"], "bad");
        assert_eq!(d["rows"][1]["level"], "ok");
        assert_eq!(d["table"]["columns"][0]["key"], "provider");
    }
}
