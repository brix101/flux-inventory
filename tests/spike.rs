use app::models::{SpikeCompany, SpikeItem, SpikeItemPolicy, User};
use laravel::db::{self, col};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::testing::prelude::*;

async fn audit_rows() -> laravel::Result<Vec<serde_json::Value>> {
    let rows: Vec<serde_json::Value> = db::table("spike_audits").order_by("id").pluck("changes").await?;
    Ok(rows)
}

async fn audit_company_ids() -> laravel::Result<Vec<Option<i64>>> {
    db::table("spike_audits").order_by("id").pluck("company_id").await
}

// S3: in-transaction listener sees old/new values and the request context...
#[laravel::test]
async fn s3_update_writes_audit_row_with_old_and_new_values(_app: Application) -> laravel::Result<()> {
    let company = create!(SpikeCompany { name: "Alpha" }).await?;
    let mut item = create!(SpikeItem {
        spike_company: &company,
        name: "Bolt",
        qty: 10_i64
    })
    .await?;

    laravel::context::add_hidden("company_id", company.id);
    update!(item { qty: 7_i64 }).await?;

    let rows = audit_rows().await?;
    println!("audit rows: {rows:?}");
    assert_eq!(rows.len(), 1);
    assert!(rows[0].get("qty").is_some());
    assert_eq!(audit_company_ids().await?, vec![Some(company.id)]);
    Ok(())
}

// S3: a failed transaction leaves neither the change nor the audit row...
#[laravel::test]
async fn s3_rolled_back_transaction_leaves_no_audit_row(_app: Application) -> laravel::Result<()> {
    let company = create!(SpikeCompany { name: "Alpha" }).await?;
    let item = create!(SpikeItem {
        spike_company: &company,
        name: "Bolt",
        qty: 10_i64
    })
    .await?;
    let id = item.id;

    let result: laravel::Result<()> = db::transaction(async |_| {
        let mut item = SpikeItem::query().find_or_fail(id).await?;
        update!(item { qty: 1_i64 }).await?;
        Err(laravel::abort(422))
    })
    .await;

    assert!(result.is_err());
    assert!(audit_rows().await?.is_empty());
    assert_eq!(SpikeItem::query().find_or_fail(id).await?.qty, 10);
    Ok(())
}

// S6: bulk updates skip events, so they skip the audit...
#[laravel::test]
async fn s6_bulk_update_skips_audit(_app: Application) -> laravel::Result<()> {
    let company = create!(SpikeCompany { name: "Alpha" }).await?;
    create!(SpikeItem {
        spike_company: &company,
        name: "Bolt",
        qty: 10_i64
    })
    .await?;

    let changed = update!(SpikeItem::query().filter(SpikeItem::spike_company_id.eq(company.id)) {
        qty: 0_i64,
    })
    .await?;

    assert_eq!(changed, 1);
    assert!(audit_rows().await?.is_empty());
    Ok(())
}

// S2: locking queries emit FOR UPDATE (real concurrency can't be tested inside one test transaction)...
#[laravel::test]
async fn s2_lock_for_update_emits_for_update(_app: Application) -> laravel::Result<()> {
    let sql = db::table("spike_items")
        .filter(col("id").eq(1_i64))
        .lock_for_update()
        .to_sql()?;
    println!("lock sql: {sql:?}");
    assert!(format!("{sql:?}").to_lowercase().contains("for update"));

    let model_sql = SpikeItem::query()
        .filter(SpikeItem::id.eq(1_i64))
        .lock_for_update()
        .to_sql()?;
    println!("model lock sql: {model_sql:?}");
    assert!(format!("{model_sql:?}").to_lowercase().contains("for update"));
    Ok(())
}

// S1: nested route with scope_bindings refuses another company's item...
#[laravel::test]
async fn s1_scoped_binding_hides_other_companys_item(app: Application) -> laravel::Result<()> {
    let alpha = create!(SpikeCompany { name: "Alpha" }).await?;
    let beta = create!(SpikeCompany { name: "Beta" }).await?;
    let alpha_item = create!(SpikeItem {
        spike_company: &alpha,
        name: "Bolt",
        qty: 1_i64
    })
    .await?;
    let beta_item = create!(SpikeItem {
        spike_company: &beta,
        name: "Nut",
        qty: 1_i64
    })
    .await?;

    app.get(&format!("/spike/{}/items/{}", alpha.id, alpha_item.id))
        .await
        .assert_ok();
    app.get(&format!("/spike/{}/items/{}", alpha.id, beta_item.id))
        .await
        .assert_not_found();
    Ok(())
}

// S4: a policy can read the active company from the request context...
#[laravel::test]
async fn s4_policy_reads_active_company(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let alpha = create!(SpikeCompany { name: "Alpha" }).await?;
    let beta = create!(SpikeCompany { name: "Beta" }).await?;
    let alpha_item = create!(SpikeItem {
        spike_company: &alpha,
        name: "Bolt",
        qty: 1_i64
    })
    .await?;
    let beta_item = create!(SpikeItem {
        spike_company: &beta,
        name: "Nut",
        qty: 1_i64
    })
    .await?;

    laravel::context::add_hidden("company_id", alpha.id);

    assert!(user.can(SpikeItemPolicy::update, &alpha_item).await?);
    assert!(!user.can(SpikeItemPolicy::update, &beta_item).await?);
    Ok(())
}
