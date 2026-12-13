use laravel::auth::policy;
use laravel::db::Value;
use laravel::model::{BelongsToMany, Faker, HasMany, IntoCreate, create, factory, join_row, model};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use serde::Serialize;

use crate::access::{self, Permission};
use crate::audit::{Audited, Format, Record};
use crate::models::{Attachment, Group, Location, PurchaseOrder, Receipt, Requisition, Tax, User, Warehouse};
use crate::money;
use crate::numbering;

#[model(route_key = "code")]
pub struct Company {
    pub id: i64,
    pub name: String,
    pub code: String,
    pub currency: String,
    pub timezone: String,
    #[default]
    pub is_active: bool,
    /// The prefix pattern new products' SKUs start with, such as `P{yy}` (see
    /// `numbering::next_sku`); a new company gets `numbering::DEFAULT_SKU_PREFIX`.
    #[default]
    pub sku_prefix: String,
    /// How many digits the SKU's number is padded to (1 to 10).
    #[default]
    pub sku_padding: i16,
    /// How far above the ordered quantity a PO line may be received, in percent (0 to 100, 2
    /// decimals; 0 by default): `purchasing::receipt_cap`. Settings → Company, Receiving card.
    #[default]
    pub receipt_tolerance: Decimal,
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
    #[has_many]
    pub purchase_orders: HasMany<PurchaseOrder>,
    #[has_many]
    pub receipts: HasMany<Receipt>,
    /// Its requisitions, so `{requisition}` routes bind only this company's.
    #[has_many]
    pub requisitions: HasMany<Requisition>,
    /// Its attachments, so `{attachment}` routes bind only this company's.
    #[has_many]
    pub attachments: HasMany<Attachment>,
    /// Its taxes, so `{tax}` routes bind only this company's.
    #[has_many]
    pub taxes: HasMany<Tax>,
}

/// A company as a page names it: "Owned by Beta Supply", "Also used by Alpha".
#[derive(Serialize)]
pub struct CompanyName {
    pub id: i64,
    pub name: String,
}

impl From<Company> for CompanyName {
    fn from(company: Company) -> Self {
        CompanyName {
            id: company.id,
            name: company.name,
        }
    }
}

impl Company {
    /// A company id from a history entry, as the company's name ("#7" once it's gone): how an
    /// owner change on a shared record (a product, a contact) reads.
    pub async fn display_name(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        let Some(id) = format.readable(value).and_then(|id| id.parse::<i64>().ok()) else {
            return Ok(None);
        };
        Ok(Some(
            Company::query()
                .filter(Company::id.eq(id))
                .first()
                .await?
                .map_or_else(|| format!("#{id}"), |company| company.name),
        ))
    }
}

impl Audited for Company {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("currency", "Currency"),
        ("timezone", "Timezone"),
        ("is_active", "Active"),
        ("sku_prefix", "SKU prefix"),
        ("sku_padding", "SKU digits"),
        ("receipt_tolerance", "Over-receipt tolerance (%)"),
    ];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("company", self.id, &self.name, Some(self.id)))
    }

    /// A new company's created entry leaves out the SKU prefix and digits while they are the
    /// defaults every company starts with; other values are listed.
    fn logged_on_create(column: &'static str, value: &Value<'static>) -> bool {
        match (column, value) {
            ("sku_prefix", Value::Text(Some(prefix))) => prefix.as_ref() != numbering::DEFAULT_SKU_PREFIX,
            ("sku_padding", Value::SmallInteger(Some(padding))) => *padding != numbering::DEFAULT_SKU_PADDING,
            ("receipt_tolerance", Value::Decimal(Some(tolerance))) => !tolerance.is_zero(),
            _ => true,
        }
    }

    /// The tolerance with its 2 decimals, whatever scale the save held: "0.00 → 2.00".
    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("receipt_tolerance", Value::Decimal(Some(tolerance))) => {
                Ok(Some(money::round_half_up(tolerance, 2).to_string()))
            }
            _ => Ok(format.readable(value)),
        }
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
