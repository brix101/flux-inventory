use laravel::auth::policy;
use laravel::model::{BelongsToMany, Faker, HasMany, IntoCreate, create, factory, join_row, model};
use laravel::time::Timestamp;

use crate::access::{self, Permission};
use crate::audit::{Audited, Record};
use crate::models::{Group, Location, User, Warehouse};

#[model(route_key = "code")]
pub struct Company {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub currency: String,
    pub timezone: String,
    #[default]
    pub is_active: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to_many]
    pub users: BelongsToMany<User, CompanyUser>,
    #[has_many]
    pub groups: HasMany<Group>,
    #[has_many]
    pub warehouses: HasMany<Warehouse>,
    #[has_many]
    pub locations: HasMany<Location>,
}

impl Audited for Company {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("currency", "Currency"),
        ("timezone", "Timezone"),
        ("is_active", "Active"),
    ];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("company", self.id, &self.name, Some(self.id)))
    }
}

#[join_row(table = "company_user")]
pub struct CompanyUser {
    #[default]
    pub is_default: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[factory(Company)]
pub struct CompanyFactory;

impl CompanyFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Company> {
        create!(Company {
            name: fake.company(),
            code: fake.unique().slug(),
            currency: "PHP",
            timezone: "Asia/Manila",
        })
    }
}

pub struct CompanyPolicy;

#[policy]
impl CompanyPolicy {
    fn before(user: &User) -> Option<bool> {
        user.is_super_admin.then_some(true)
    }

    pub async fn view(user: &User, company: &Company) -> laravel::Result<bool> {
        user.companies()
            .query()
            .filter(Company::id.eq(company.id))
            .exists()
            .await
    }

    /// `user.authorize(CompanyPolicy::allows, (&company, &Permission::UsersManage))`
    pub async fn allows(user: &User, company: &Company, permission: &Permission) -> laravel::Result<bool> {
        access::allows(user, company, *permission).await
    }
}
