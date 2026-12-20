//! Flow's Dropped table over the synced intake stores.

use axum::extract::{Query, State};
use axum::Json;
use hub_core::intake_dropped::{self, Gathered, Line};
use hub_core::session_actions::System;
use hub_core::table::{self, Keys};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::broadcast;

use crate::cache::EventCache;
use crate::Shared;

const KINDS: [&str; 2] = ["outbox", "settings"];

pub struct Cache(EventCache<Gathered, 60>);

impl Cache {
    pub fn new(events: broadcast::Receiver<String>) -> Self {
        Self(EventCache::new(events, &KINDS, "intake-dropped"))
    }

    pub fn clear(&self) {
        self.0.clear();
    }

    async fn gathered(&self) -> Arc<Gathered> {
        self.0
            .get_if(
                (),
                || intake_dropped::read(&System),
                |g| g.errors.is_empty(),
            )
            .await
            .unwrap_or_else(|e| {
                Arc::new(Gathered {
                    errors: vec![hub_core::display::Shown::note(&e)],
                    ..Gathered::default()
                })
            })
    }
}

pub async fn get(State(s): State<Shared>, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let g = s.dropped.gathered().await;
    let keys = Keys::of(&q, "d");
    let (mut rows, mut table) = keys.view::<Line>().summary(&g.rows);
    table::page(
        &mut rows,
        &mut table,
        keys.page(),
        hub_core::layout::page_rows("flow/inbox"),
    );
    Json(json!({"rows": rows, "errors": g.errors, "table": table}))
}
