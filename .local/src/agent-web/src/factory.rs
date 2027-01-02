//! Flow's Factory inner tab (`GET /api/factory`, `hub_core::factory`): the factory definition each
//! project runs on, with the hash its items are stamped with. A read is a few small JSON files, so
//! it is not kept: the page asks only while the tab shows (dashboards rule 10), and a merged
//! definition shows on the next read.

use axum::http::StatusCode;
use axum::Json;
use hub_core::factory::{self, Factories};

use crate::cache::off;
use crate::ApiResult;

pub async fn get() -> ApiResult<Json<Factories>> {
    off(factory::definitions)
        .await
        .map(Json)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}
