//! Hide here (`store`) and Show here (`destroy`): a contact leaves or rejoins this company's lists
//! only. It still opens and keeps its history; other companies are not affected.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;

use crate::audit;
use crate::models::{Company, CompanyPartner, CompanyPolicy, Partner, User};

pub async fn store(user: Authenticated<User>, company: Company, partner: Partner) -> laravel::Result<Redirect> {
    authorize(&user, &company, &partner).await?;

    let name = set_active(&user, &company, partner.id, false).await?;
    inertia::flash("toast", format!("{name} hidden in {}.", company.name))?;

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, company: Company, partner: Partner) -> laravel::Result<Redirect> {
    authorize(&user, &company, &partner).await?;

    let name = set_active(&user, &company, partner.id, true).await?;
    inertia::flash("toast", format!("{name} shown in {} again.", company.name))?;

    Ok(Redirect::back())
}

/// Seeing the contact and the delete permission of every role it has.
async fn authorize(user: &User, company: &Company, partner: &Partner) -> laravel::Result<()> {
    partner.ensure_can_view(user, company).await?;
    for role in partner.roles() {
        user.authorize(CompanyPolicy::allows, (company, &role.delete_permission()))
            .await?;
    }
    Ok(())
}

/// Without a settings row the contact is shown, so showing it needs no row. Returns the contact's
/// name as locked, for the toast.
async fn set_active(user: &User, company: &Company, partner_id: i64, active: bool) -> laravel::Result<String> {
    audit::transaction(async || {
        let (partner, existing) = CompanyPartner::locked_for(company.id, partner_id).await?;
        // Again on the locked row: a role given meanwhile needs its delete permission too.
        authorize(user, company, &partner).await?;
        match existing {
            Some(mut row) => {
                update!(row { active: active }).await?;
            }
            None if !active => {
                create!(CompanyPartner {
                    company_id: company.id,
                    partner_id: partner_id,
                    active: false,
                })
                .await?;
            }
            None => {}
        }
        Ok(partner.name)
    })
    .await
}
