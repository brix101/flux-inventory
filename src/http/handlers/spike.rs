use laravel::prelude::*;

use crate::models::{SpikeCompany, SpikeItem};

pub async fn show(_company: SpikeCompany, item: SpikeItem) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "id": item.id, "name": item.name }))
}
