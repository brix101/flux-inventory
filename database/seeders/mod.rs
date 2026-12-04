use laravel::db::seeder;
use laravel::model::{create, joined};

use crate::models::{Company, CompanyUser, User};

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

    let alpha = create!(Company::factory() { name: "Alpha Trading", code: "alpha" }).await?;
    let beta = create!(Company::factory() { name: "Beta Supply", code: "beta" }).await?;

    alpha
        .users()
        .attach([
            (&admin, joined!(CompanyUser { is_default: true })),
            (&ana, joined!(CompanyUser { is_default: true })),
        ])
        .await?;
    beta.users()
        .attach([
            (&ana, joined!(CompanyUser { is_default: false })),
            (&ben, joined!(CompanyUser { is_default: true })),
        ])
        .await?;

    Ok(())
}
