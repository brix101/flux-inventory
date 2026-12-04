use laravel::auth::policy;
use laravel::model::{BelongsToMany, Faker, IntoCreate, create, factory, join_row, model};
use laravel::time::Timestamp;

use crate::models::User;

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

    pub fn manage_members(_user: &User, _company: &Company) -> bool {
        false
    }
}
