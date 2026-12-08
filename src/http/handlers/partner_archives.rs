//! Archiving a contact in every company (`store`) and restoring it (`destroy`). An archived
//! contact still opens and keeps its history.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;

use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, Partner, User};

pub async fn store(user: Authenticated<User>, company: Company, partner: Partner) -> laravel::Result<Redirect> {
    authorize(&user, &company, &partner).await?;

    let name = partner.name.clone();
    set_active(&user, &company, partner.id, false).await?;
    inertia::flash("toast", format!("{name} archived in every company."))?;

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, company: Company, partner: Partner) -> laravel::Result<Redirect> {
    authorize(&user, &company, &partner).await?;

    let name = partner.name.clone();
    set_active(&user, &company, partner.id, true).await?;
    inertia::flash("toast", format!("{name} restored."))?;

    Ok(Redirect::back())
}

async fn authorize(user: &User, company: &Company, partner: &Partner) -> laravel::Result<()> {
    partner.ensure_can_view(user, company).await?;
    user.authorize(CompanyPolicy::allows, (company, &Permission::PartnersEdit))
        .await
}

async fn set_active(user: &User, company: &Company, partner_id: i64, active: bool) -> laravel::Result<()> {
    audit::transaction(async || {
        let mut partner = Partner::query()
            .filter(Partner::id.eq(partner_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // Again on the locked row: a role taken away meanwhile may have hidden it from the user.
        partner.ensure_can_view(user, company).await?;
        update!(partner { active: active }).await?;
        Ok(())
    })
    .await
}
