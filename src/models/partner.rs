use laravel::db::{self, Condition, Value};
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use serde::Serialize;

use crate::access::{self, Permission};
use crate::audit::{Audited, Format, ModelEvent, Record, current_company_id};
use crate::models::{Company, User};

/// A customer or supplier every company shares, like Odoo's partners. Each company's terms,
/// notes and Hide here live in [`CompanyPartner`].
///
/// Like products, `Company` has no relationship to contacts, and the contact routes call
/// `without_scoped_bindings()`: scoped through `owner_company`, every company but the owner
/// would get a 404.
#[model]
pub struct Partner {
    pub id: i64,
    pub name: String,
    /// As typed; [`Partner::find_duplicate`] compares letters and digits only.
    pub tax_id: Option<String>,
    /// In lowercase ([`Partner::normalize_email`]).
    pub email: Option<String>,
    pub phone: Option<String>,
    pub address: Option<String>,
    #[default]
    pub is_customer: bool,
    #[default]
    pub is_supplier: bool,
    #[default]
    pub active: bool,
    /// The company it was created in: a label ("Owned by Beta Supply") that grants nothing. Only
    /// a super admin changes it.
    pub owner_company_id: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub owner_company: BelongsTo<Company>,
}

/// What a contact is to the companies: someone they sell to, buy from, or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartnerRole {
    Customer,
    Supplier,
}

impl PartnerRole {
    pub fn label(self) -> &'static str {
        match self {
            PartnerRole::Customer => "Customer",
            PartnerRole::Supplier => "Supplier",
        }
    }

    /// The permission that lets a company see contacts with this role.
    pub fn view_permission(self) -> Permission {
        match self {
            PartnerRole::Customer => Permission::CustomersView,
            PartnerRole::Supplier => Permission::SuppliersView,
        }
    }

    /// The permission to give a contact this role, and to take it away.
    pub fn create_permission(self) -> Permission {
        match self {
            PartnerRole::Customer => Permission::CustomersCreate,
            PartnerRole::Supplier => Permission::SuppliersCreate,
        }
    }

    /// The permission to hide a contact with this role in a company (Hide here).
    pub fn delete_permission(self) -> Permission {
        match self {
            PartnerRole::Customer => Permission::CustomersDelete,
            PartnerRole::Supplier => Permission::SuppliersDelete,
        }
    }
}

/// The roles a user may see in a company: customers with `customers:view`, suppliers with
/// `suppliers:view`. The contact page, list, export, search and Audit log all decide by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewableRoles {
    pub customers: bool,
    pub suppliers: bool,
}

impl ViewableRoles {
    /// Both roles, as a super admin sees them.
    pub const ALL: ViewableRoles = ViewableRoles {
        customers: true,
        suppliers: true,
    };

    pub async fn load(user: &User, company: &Company) -> laravel::Result<Self> {
        Ok(ViewableRoles {
            customers: access::allows(user, company, PartnerRole::Customer.view_permission()).await?,
            suppliers: access::allows(user, company, PartnerRole::Supplier.view_permission()).await?,
        })
    }

    pub fn allows(self, role: PartnerRole) -> bool {
        match role {
            PartnerRole::Customer => self.customers,
            PartnerRole::Supplier => self.suppliers,
        }
    }

    /// Whether the user may see some contacts.
    pub fn any(self) -> bool {
        self.customers || self.suppliers
    }

    /// Refuses (403) a user who may see neither role.
    pub fn ensure_any(self) -> laravel::Result<()> {
        laravel::abort_unless(self.any(), 403)
    }

    /// A condition on `partners`: the contacts these roles show (a contact that is both shows
    /// with either). Neither gives nothing.
    pub fn condition(self) -> Condition {
        db::any(
            [
                self.customers.then(|| Partner::is_customer.eq(true)),
                self.suppliers.then(|| Partner::is_supplier.eq(true)),
            ]
            .into_iter()
            .flatten(),
        )
    }

    pub fn roles(self) -> Vec<PartnerRole> {
        [
            self.customers.then_some(PartnerRole::Customer),
            self.suppliers.then_some(PartnerRole::Supplier),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Another contact already holding a tax id or email ([`Partner::find_duplicate`]).
#[derive(Debug)]
pub struct Duplicate {
    /// `tax_id` or `email`: the form field the clash is shown on.
    pub field: &'static str,
    pub partner: Partner,
}

impl Duplicate {
    /// "Already used by Acme Trading (archived)."
    pub fn message(&self) -> String {
        let archived = if self.partner.active { "" } else { " (archived)" };
        format!("Already used by {}{archived}.", self.partner.name)
    }

    /// [`Duplicate::message`] when `user` may see the other contact in `company`; otherwise
    /// "Already used by another contact.", so the save never names a contact they may not see.
    pub async fn message_for(&self, user: &User, company: &Company) -> laravel::Result<String> {
        Ok(if self.partner.can_view(user, company).await? {
            self.message()
        } else {
            "Already used by another contact.".to_owned()
        })
    }
}

impl Partner {
    /// The record type of a contact's history entries.
    pub const RECORD_TYPE: &'static str = "partner";

    pub fn roles(&self) -> Vec<PartnerRole> {
        let mut roles = Vec::new();
        if self.is_customer {
            roles.push(PartnerRole::Customer);
        }
        if self.is_supplier {
            roles.push(PartnerRole::Supplier);
        }
        roles
    }

    /// A tax id the way clashes are found: letters and digits only, in uppercase
    /// ("123-456.789 000" and "123456789000" are the same), as the `partners_tax_id_unique` index
    /// keys it.
    pub fn tax_id_key(tax_id: &str) -> String {
        tax_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect()
    }

    /// An email the way it's stored: trimmed, in lowercase.
    pub fn normalize_email(email: &str) -> String {
        email.trim().to_lowercase()
    }

    /// The contact, other than `except`, that already holds this tax id or email, archived
    /// contacts included; the tax id is checked first. Use the same check in
    /// `unique::explain_unique_violation` for a save that races another.
    pub async fn find_duplicate(
        tax_id: Option<&str>,
        email: Option<&str>,
        except: Option<i64>,
    ) -> laravel::Result<Option<Duplicate>> {
        if let Some(tax_id) = tax_id.filter(|tax_id| !Partner::tax_id_key(tax_id).is_empty()) {
            // The same expression as the `partners_tax_id_unique` index, so the index answers it.
            let clash = db::raw!(
                "upper(regexp_replace(tax_id, '[^A-Za-z0-9]', '', 'g')) \
                 = upper(regexp_replace({tax_id}, '[^A-Za-z0-9]', '', 'g'))"
            );
            if let Some(partner) = Partner::other_than(except).filter(clash).first().await? {
                return Ok(Some(Duplicate {
                    field: "tax_id",
                    partner,
                }));
            }
        }
        if let Some(email) = email.map(Partner::normalize_email).filter(|email| !email.is_empty()) {
            let clash = db::raw!("lower(email) = {email}");
            if let Some(partner) = Partner::other_than(except).filter(clash).first().await? {
                return Ok(Some(Duplicate {
                    field: "email",
                    partner,
                }));
            }
        }
        Ok(None)
    }

    fn other_than(except: Option<i64>) -> db::Builder<Partner> {
        Partner::query().when_some(except, |query, id| query.filter(Partner::id.ne(id)))
    }

    /// Whether `user` may see this contact in `company`: a customer with `customers:view`, a
    /// supplier with `suppliers:view` ([`ViewableRoles`]).
    pub async fn can_view(&self, user: &User, company: &Company) -> laravel::Result<bool> {
        let viewable = ViewableRoles::load(user, company).await?;
        Ok(self.roles().into_iter().any(|role| viewable.allows(role)))
    }

    /// Refuses (403) a user who may not see this contact in `company`. Every contact handler
    /// calls it, on top of its own permission check.
    pub async fn ensure_can_view(&self, user: &User, company: &Company) -> laravel::Result<()> {
        laravel::abort_unless(self.can_view(user, company).await?, 403)
    }

    /// A condition on `partners`: the company hid the contact (its `company_partners` row is
    /// inactive). Negate it for the contacts shown there.
    pub fn hidden_in(company_id: i64) -> Condition {
        db::raw!(
            "exists (select 1 from company_partners cp where cp.partner_id = partners.id \
             and cp.company_id = {company_id} and not cp.active)"
        )
        .into()
    }
}

impl Audited for Partner {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("tax_id", "Tax ID"),
        ("email", "Email"),
        ("phone", "Phone"),
        ("address", "Address"),
        ("is_customer", "Customer"),
        ("is_supplier", "Supplier"),
        ("active", "Active"),
        ("owner_company_id", "Owner"),
    ];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(
            Record::new(Partner::RECORD_TYPE, self.id, &self.name, current_company_id())
                .owned_by(self.owner_company_id),
        )
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match (event, changed) {
            (ModelEvent::Updated, ["active"]) if self.active => Some("partner.restored"),
            (ModelEvent::Updated, ["active"]) => Some("partner.archived"),
            _ => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "owner_company_id" => Company::display_name(value, format).await,
            _ => Ok(format.readable(value)),
        }
    }
}

#[factory(Partner)]
pub struct PartnerFactory;

impl PartnerFactory {
    /// A customer with a numbered company name, no tax id and no email (so contacts never clash
    /// by chance).
    fn definition(fake: &mut Faker) -> impl IntoCreate<Partner> {
        let number = fake.unique().number(1..=999_999);
        create!(Partner {
            name: format!("{} {number}", fake.company()),
            is_customer: true,
            // A short code: the company factory's slug sometimes passes the 32 characters a code may have.
            owner_company: Company::factory()
                .state(|company, fake| company.code(format!("owner-{}", fake.unique().number(1..=999_999_999)))),
        })
    }

    pub fn customer(self) -> Self {
        self.state(|partner, _| partner.is_customer(true).is_supplier(false))
    }

    pub fn supplier(self) -> Self {
        self.state(|partner, _| partner.is_customer(false).is_supplier(true))
    }

    pub fn both(self) -> Self {
        self.state(|partner, _| partner.is_customer(true).is_supplier(true))
    }
}

/// A company's own settings for a shared contact. A company with no row uses the defaults
/// (shown, due at once, no notes); the row is created the first time the company changes one.
#[model]
pub struct CompanyPartner {
    pub id: i64,
    pub company_id: i64,
    pub partner_id: i64,
    #[default]
    pub active: bool,
    /// Days after the invoice or order date; empty means due at once.
    pub customer_payment_days: Option<i32>,
    pub supplier_payment_days: Option<i32>,
    pub notes: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[belongs_to]
    pub partner: BelongsTo<Partner>,
}

impl CompanyPartner {
    /// The record type of a company's settings entries, shown on the contact's history.
    pub const RECORD_TYPE: &'static str = "partner_settings";

    /// The company's settings row for the contact, if it has changed any setting yet.
    pub async fn for_company(company_id: i64, partner_id: i64) -> laravel::Result<Option<CompanyPartner>> {
        CompanyPartner::query()
            .filter(CompanyPartner::company_id.eq(company_id) & CompanyPartner::partner_id.eq(partner_id))
            .first()
            .await
    }

    /// The contact, locked until the transaction ends, and the company's row for it (as
    /// [`CompanyPartner::for_company`]). Two saves of the company's settings run one after the
    /// other and the second sees the row the first created; check access again on the returned
    /// contact, which may have changed since the request loaded it. Call it inside
    /// `audit::transaction`.
    pub async fn locked_for(company_id: i64, partner_id: i64) -> laravel::Result<(Partner, Option<CompanyPartner>)> {
        let partner = Partner::query()
            .filter(Partner::id.eq(partner_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        Ok((partner, CompanyPartner::for_company(company_id, partner_id).await?))
    }
}

impl Audited for CompanyPartner {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("active", "Active"),
        ("customer_payment_days", "Customer payment terms"),
        ("supplier_payment_days", "Supplier payment terms"),
        ("notes", "Notes"),
    ];

    /// The row only exists because a setting changed, so its first save reads as a change.
    const CREATED_AS_CHANGE: bool = true;

    async fn audit_record(&self) -> laravel::Result<Record> {
        let partner = Partner::query().filter(Partner::id.eq(self.partner_id)).first().await?;
        let label = partner.map_or_else(|| format!("#{}", self.partner_id), |partner| partner.name);
        Ok(
            Record::new(CompanyPartner::RECORD_TYPE, self.id, label, Some(self.company_id))
                .on(Partner::RECORD_TYPE, self.partner_id),
        )
    }

    /// The first save lists what was set, not the defaults the row started from.
    fn logged_on_create(column: &'static str, value: &Value<'static>) -> bool {
        match (column, value) {
            ("active", Value::Boolean(Some(active))) => !active,
            _ => true,
        }
    }

    fn audit_event(&self, event: ModelEvent, changed: &[&'static str]) -> Option<&'static str> {
        match (event, changed) {
            (ModelEvent::Created | ModelEvent::Updated, ["active"]) if self.active => Some("partner.shown"),
            (ModelEvent::Created | ModelEvent::Updated, ["active"]) => Some("partner.hidden"),
            _ => None,
        }
    }

    /// Empty terms and 0 days both mean due at once, and read the same.
    fn display_empty(column: &'static str) -> Option<&'static str> {
        match column {
            "customer_payment_days" | "supplier_payment_days" => Some("Due at once"),
            _ => None,
        }
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "customer_payment_days" | "supplier_payment_days" => {
                Ok(format.readable(value).map(|days| match days.as_str() {
                    "0" => "Due at once".to_owned(),
                    "1" => "1 day".to_owned(),
                    _ => format!("{days} days"),
                }))
            }
            _ => Ok(format.readable(value)),
        }
    }
}

#[factory(CompanyPartner)]
pub struct CompanyPartnerFactory;

impl CompanyPartnerFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<CompanyPartner> {
        create!(CompanyPartner {
            company: Company::factory(),
            partner: Partner::factory(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tax_id_key_keeps_letters_and_digits_in_uppercase() {
        assert_eq!(Partner::tax_id_key("123-456.789 000"), "123456789000");
        assert_eq!(Partner::tax_id_key("ab/12 c"), "AB12C");
        assert_eq!(Partner::tax_id_key(" - . / "), "");
    }

    #[test]
    fn an_email_is_stored_trimmed_in_lowercase() {
        assert_eq!(Partner::normalize_email("  Sales@Acme.PH "), "sales@acme.ph");
    }
}
