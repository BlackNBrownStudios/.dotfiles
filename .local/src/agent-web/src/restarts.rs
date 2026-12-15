//! `GET /healthz/restarts`: how often agent-web stopped and how many processes the kernel
//! OOM-killed in its cgroup since this start, read with no key (ar-9579). The reader is
//! `hub_core::unit_exits`; this adds only this process's `up_secs`. Nothing in the body comes from
//! a request.

use std::path::PathBuf;
use std::time::Instant;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde_json::Value;

use crate::{bad, ApiResult, Shared};

/// The unit whose record this reads: `agent-web-exit`'s `AGENT_WEB_UNIT` default.
const UNIT: &str = "agent-web.service";

/// Where the route reads: the record, `/proc/self/cgroup`, and the cgroup mount. A test points
/// each at a fixture.
pub struct Sources {
    exits: PathBuf,
    cgroup: PathBuf,
    cgroup_root: PathBuf,
    started: Instant,
}

impl Sources {
    /// The live paths. `AGENT_WEB_EXITS` overrides the record's, as it does for its writer.
    pub fn load() -> Self {
        let exits = agent_core::paths::env_path("AGENT_WEB_EXITS")
            .unwrap_or_else(|| hub_core::unit_exits::record_path(UNIT));
        Self::at(exits, "/proc/self/cgroup".into(), "/sys/fs/cgroup".into())
    }

    pub fn at(exits: PathBuf, cgroup: PathBuf, cgroup_root: PathBuf) -> Self {
        Self {
            exits,
            cgroup,
            cgroup_root,
            started: Instant::now(),
        }
    }

    fn report(&self) -> Value {
        let mut body = hub_core::unit_exits::report(&self.exits, &self.cgroup, &self.cgroup_root);
        body["up_secs"] = self.started.elapsed().as_secs().into();
        body
    }
}

/// `GET /healthz/restarts`: the stop record and the cgroup's oom_kill count, for a watch that
/// holds no credential.
pub async fn health(State(s): State<Shared>) -> ApiResult<Json<Value>> {
    tokio::task::spawn_blocking(move || Json(s.restarts.report()))
        .await
        .map_err(|e| {
            bad(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("restart record: {e}"),
            )
        })
}
