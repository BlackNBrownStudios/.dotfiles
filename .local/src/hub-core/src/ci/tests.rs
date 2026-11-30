mod glance;
mod runners;

use super::*;
use serde_json::{json, Value};

/// GitHub's own runners: a place a job runs, never a kind.
mod hosted;

fn series(rows: Vec<(Value, &str)>) -> Vec<Series> {
    let res: Vec<Value> = rows
        .into_iter()
        .map(|(m, v)| json!({"metric": m, "value": [0, v]}))
        .collect();
    crate::prom::flatten(&json!({"status": "success", "data": {"result": res}})).unwrap()
}

fn runner(
    host: &str,
    name: &str,
    state: &str,
    v: &'static str,
    labels: &str,
    kw: Value,
) -> (Value, &'static str) {
    let mut m = json!({"host": host, "name": name, "state": state, "labels": labels});
    for (k, x) in kw.as_object().unwrap() {
        m[k] = x.clone();
    }
    (m, v)
}

fn waiting(job: &str, labels: &str, v: &'static str) -> (Value, &'static str) {
    (
        json!({"pool": "unity", "repo": "game", "branch": "main", "stuck": "false", "job_name": job,
                "workflow": job, "labels": labels}),
        v,
    )
}

const FULL: &str = "self-hosted,linux,unity-full,lan";
const WIDE: &str = "self-hosted,Linux,unity-full";

fn board() -> Infra {
    let mut i = Infra {
        ok: true,
        ..Default::default()
    };
    i.instant.insert(
            "runners",
            series(vec![
                runner("razer", "razer-unity-pool-1", "running", "6000", FULL,
                    json!({"repo": "game", "branch": "main", "job_name": "Multi", "workflow": "Multi"})),
                runner("razer", "razer-unity-pool-2", "running", "1320", FULL,
                    json!({"repo": "game", "pr": "2210", "job_name": "Tests shard 2/3", "workflow": "Tests"})),
                runner("aws", "aws-unity-pool-1", "idle", "0", WIDE, json!({})),
                runner("aws", "aws-unity-pool-2", "idle", "0", WIDE, json!({})),
                runner("aws", "aws-unity-pool-3", "idle", "0", WIDE, json!({})),
                runner("aws", "aws-unity-pool-4", "idle", "0", WIDE, json!({})),
                runner("spot", "spot-unity-pool-1", "offline", "0", WIDE, json!({})),
                runner("spot", "spot-unity-pool-2", "offline", "0", WIDE, json!({})),
            ]),
        );
    i.instant.insert(
        "job_kind",
        series(vec![
            (
                json!({"runner": "razer-unity-pool-1", "kind": "unity"}),
                "1",
            ),
            (
                json!({"runner": "razer-unity-pool-2", "kind": "unity"}),
                "1",
            ),
        ]),
    );
    i.instant.insert(
        "waiting",
        series(vec![
            waiting(
                "HD tests",
                "self-hosted,linux,unity-full,hd-library",
                "4320",
            ),
            waiting("HD tests", "self-hosted,linux,unity-full,hd-library", "100"),
            waiting("Soak", FULL, "3480"),
            waiting("Wide", WIDE, "30"),
            (
                json!({"pool": "other", "repo": "x", "stuck": "true"}),
                "999999",
            ),
        ]),
    );
    i.instant.insert(
        "job_usual",
        series(vec![
            (
                json!({"pool": "unity", "workflow": "Multi", "quantile": "0.5"}),
                "9180",
            ),
            (
                json!({"pool": "unity", "workflow": "Multi", "quantile": "0.9"}),
                "10000",
            ),
            (
                json!({"pool": "unity", "workflow": "Tests", "quantile": "0.5"}),
                "2640",
            ),
            (
                json!({"pool": "unity", "workflow": "Tests", "quantile": "0.9"}),
                "3000",
            ),
        ]),
    );
    i
}

/// The fleet plus the cluster (`jobpods::tests::cluster`): two light pods running and a
/// forgejo job starting on ms-a2, tuf-b550 an idle CI node, one light pod with no room, and the exporter's row for
/// one of the ms-a2 pods under its scale set's owner, `arc-org`.
/// A machine's work as `set job xN`, one per line joined by `, `.
fn works(h: &Host) -> String {
    h.work
        .iter()
        .map(|w| format!("{} {} x{}", w.set, w.job, w.n))
        .collect::<Vec<_>>()
        .join(", ")
}

fn clustered() -> Infra {
    let mut i = crate::machines::tests::fleet();
    for (k, s) in crate::jobpods::tests::cluster() {
        i.instant.insert(k, s);
    }
    i.instant
        .entry("runners")
        .or_default()
        .extend(series(vec![runner(
            "arc-org",
            "arc-org-light-runner-z5wfp",
            "running",
            "40",
            "self-hosted,linux,light",
            json!({"repo": "home-config", "job_name": "lint"}),
        )]));
    i
}

fn pool(name: &str, labels: &str, max: &'static str) -> (Value, &'static str) {
    (
        json!({"name": name, "forge": "github", "scope": "org", "labels": labels}),
        max,
    )
}

/// Forgejo `one-job --wait` pods running on ms-a2, `n` of them, added to the fleet.
fn forgejo_pods(i: &mut Infra, n: usize) {
    let (mut pods, mut req) = (vec![], vec![]);
    for k in 0..n {
        let name = format!("forgejo-runner-aaaaa-{k}");
        let (p, r) = crate::jobpods::tests::pod(
            &name,
            "Job",
            "forgejo-runner-aaaaa",
            "ms-a2",
            "Running",
            "1",
            "100000000",
        );
        pods.push(p);
        req.extend(r);
    }
    i.instant.insert("job_pods", pods);
    i.instant.insert("job_requests", req);
    i.instant.insert(
        "ci_alloc",
        crate::jobpods::tests::alloc("ms-a2", "32", "98768805888")
            .into_iter()
            .collect(),
    );
}

fn forgejo_busy(i: &mut Infra, n: &'static str) {
    i.instant.insert(
        "pool_running",
        series(vec![(
            json!({"__name__": "github_pool_jobs_running", "pool": "forgejo"}),
            n,
        )]),
    );
}

fn running_of(g: &Glance, kind: &str) -> u32 {
    g.kinds
        .iter()
        .find(|k| k.kind == kind)
        .map_or(0, |k| k.running.unwrap_or(0.0) as u32)
}
