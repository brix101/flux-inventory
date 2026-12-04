use laravel::auth::policy;
use laravel::event::{Event, listener};
use laravel::model::{BelongsTo, HasMany, Updated, model};
use laravel::time::Timestamp;
use laravel::{context, db};

use crate::models::User;

#[model]
pub struct SpikeCompany {
    pub id: i64,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[has_many]
    pub spike_items: HasMany<SpikeItem>,
}

#[model]
pub struct SpikeItem {
    pub id: i64,
    pub spike_company_id: i64,
    pub name: String,
    pub qty: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub spike_company: BelongsTo<SpikeCompany>,
}

pub struct SpikeItemPolicy;

#[policy]
impl SpikeItemPolicy {
    pub fn update(_user: &User, item: &SpikeItem) -> bool {
        context::get_hidden::<i64>("company_id") == Some(item.spike_company_id)
    }
}

#[listener(at_dispatch)]
pub async fn audit_spike_item(event: Event<Updated<SpikeItem>>) -> laravel::Result<()> {
    let company_id = context::get_hidden::<i64>("company_id");
    let entity_id = event.model.id;
    let changes = serde_json::Value::Object(
        event
            .changes
            .iter()
            .map(|change| {
                (
                    change.column.to_owned(),
                    serde_json::json!([format!("{:?}", change.old), format!("{:?}", change.new)]),
                )
            })
            .collect(),
    );
    let changes = db::Value::json(changes);

    db::query!(
        "INSERT INTO spike_audits (company_id, entity, entity_id, changes, created_at, updated_at) \
         VALUES ({company_id}, 'spike_item', {entity_id}, {changes}, now(), now())"
    )
    .insert()
    .await?;

    Ok(())
}
