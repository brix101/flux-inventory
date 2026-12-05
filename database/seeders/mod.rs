use laravel::db::seeder;
use laravel::model::{create, joined};

use crate::access::{self, ADMINISTRATOR};
use crate::models::{Company, CompanyUser, Group, GroupUser, User};

#[seeder(default, without_events)]
pub async fn database() -> laravel::Result<()> {
    let admin = create!(User::factory() {
        name: "Flux Admin",
        email: "admin@flux.test",
        is_super_admin: true,
    })
    .await?;
    let ana = create!(User::factory() {
        name: "Ana Reyes",
        email: "ana@flux.test",
    })
    .await?;
    let ben = create!(User::factory() {
        name: "Ben Cruz",
        email: "ben@flux.test",
    })
    .await?;
    let carl = create!(User::factory() {
        name: "Carl Santos",
        email: "carl@flux.test",
    })
    .await?;
    let dana = create!(User::factory() {
        name: "Dana Lim",
        email: "dana@flux.test",
    })
    .await?;

    let alpha = create!(Company::factory() { name: "Alpha Trading", code: "alpha" }).await?;
    let beta = create!(Company::factory() { name: "Beta Supply", code: "beta" }).await?;

    alpha
        .users()
        .attach([
            (&admin, joined!(CompanyUser { is_default: true })),
            (&ana, joined!(CompanyUser { is_default: true })),
            (&carl, joined!(CompanyUser { is_default: true })),
            (&dana, joined!(CompanyUser { is_default: true })),
        ])
        .await?;
    beta.users()
        .attach([
            (&ana, joined!(CompanyUser { is_default: false })),
            (&ben, joined!(CompanyUser { is_default: true })),
            (&dana, joined!(CompanyUser { is_default: false })),
        ])
        .await?;

    access::create_default_groups(&alpha).await?;
    access::create_default_groups(&beta).await?;

    put_in_groups(&alpha, &ana, &[ADMINISTRATOR, "sales_manager", "inventory_user"]).await?;
    put_in_groups(&beta, &ana, &["sales_own", "inventory_user"]).await?;
    put_in_groups(&beta, &ben, &[ADMINISTRATOR, "inventory_manager", "purchase_manager"]).await?;
    put_in_groups(&alpha, &carl, &["sales_all", "inventory_user"]).await?;
    put_in_groups(&alpha, &dana, &["inventory_manager", "purchase_user"]).await?;
    put_in_groups(&beta, &dana, &["sales_manager", "inventory_user"]).await?;

    Ok(())
}

async fn put_in_groups(company: &Company, user: &User, keys: &[&str]) -> laravel::Result<()> {
    for key in keys {
        let group = Group::query()
            .filter(Group::company_id.eq(company.id) & Group::key.eq(*key))
            .first_or_fail()
            .await?;
        group
            .users()
            .attach((user, joined!(GroupUser { company_id: company.id })))
            .await?;
    }
    Ok(())
}
