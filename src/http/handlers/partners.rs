//! Contacts: the shared details every company sees (name, tax id, email, phone, address, roles).
//! This company's terms and notes are `partner_settings`; archiving is `partner_archives`.

use laravel::auth::Authenticated;
use laravel::http::Method;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, ValidRequest, ValidatesRequest, invalid};
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyName, CompanyPartner, CompanyPolicy, Partner, PartnerRole, User};
use crate::unique::explain_unique_violation;

#[laravel::input]
pub struct PartnerForm {
    #[validate(required, max_length(255))]
    name: String,
    #[validate(
        max_length(32),
        regex(r"\A[A-Za-z0-9 ./-]*[A-Za-z0-9][A-Za-z0-9 ./-]*\z").message(
            "The tax ID may only contain letters, digits, spaces, - . and /, with at least one letter or digit."
        ),
        label = "tax ID"
    )]
    tax_id: Option<String>,
    #[transform(lowercase)]
    #[validate(max_length(255), email)]
    email: Option<String>,
    #[validate(max_length(50))]
    phone: Option<String>,
    #[validate(max_length(1000))]
    address: Option<String>,
    #[serde(default)]
    is_customer: bool,
    #[serde(default)]
    is_supplier: bool,
}

/// Creating needs `customers:create` or `suppliers:create`; changing needs to see the contact and
/// `partners:edit`. Refused before the form is read, so its errors (a duplicate names another
/// contact) never reach someone who may not save it. The handlers check each role on top.
impl ValidatesRequest for PartnerForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        if request.method() == Method::POST {
            let can_create = CreateAbilities::load(&user, &company).await?;
            return Ok(can_create.customer || can_create.supplier);
        }
        let partner: Partner = request.model("partner").await?;
        Ok(partner.can_view(&user, &company).await?
            && user
                .can(CompanyPolicy::allows, (&company, &Permission::PartnersEdit))
                .await?)
    }
}

/// The owner select, read only from a super admin: from anyone else the field is never decoded,
/// so whatever it holds can't fail their save.
#[laravel::input]
#[validate(authenticated)]
pub struct OwnerChange {
    #[validate(label = "owner")]
    owner_company_id: Option<i64>,
}

/// `?role=customer|supplier` on the new-contact page preselects that role.
#[laravel::query]
pub struct NewPartner {
    #[validate(one_of("customer", "supplier"))]
    role: Option<String>,
}

/// The fields every company shares (`PartnerDetail` in `types/contacts.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PartnerDetail {
    id: i64,
    name: String,
    tax_id: Option<String>,
    email: Option<String>,
    phone: Option<String>,
    address: Option<String>,
    is_customer: bool,
    is_supplier: bool,
    active: bool,
    owner_company: CompanyName,
    /// The other active companies using it, for the "also uses this contact" confirm.
    used_by: Vec<CompanyName>,
}

impl PartnerDetail {
    async fn load(partner: &Partner, company: &Company) -> laravel::Result<Self> {
        let owner = Company::find_or_fail(partner.owner_company_id).await?;
        let others: Vec<i64> = CompanyPartner::query()
            .filter(CompanyPartner::partner_id.eq(partner.id) & CompanyPartner::company_id.ne(company.id))
            .pluck(CompanyPartner::company_id)
            .await?;
        let used_by = Company::query()
            .filter(Company::id.is_in(others) & Company::is_active.eq(true))
            .order_by(Company::name)
            .get()
            .await?;

        Ok(PartnerDetail {
            id: partner.id,
            name: partner.name.clone(),
            tax_id: partner.tax_id.clone(),
            email: partner.email.clone(),
            phone: partner.phone.clone(),
            address: partner.address.clone(),
            is_customer: partner.is_customer,
            is_supplier: partner.is_supplier,
            active: partner.active,
            owner_company: owner.into(),
            used_by: used_by.into_iter().map(CompanyName::from).collect(),
        })
    }
}

/// This company's settings for the contact, or the defaults without a row (`PartnerSettings`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PartnerSettings {
    active: bool,
    customer_payment_days: Option<i32>,
    supplier_payment_days: Option<i32>,
    notes: Option<String>,
}

impl PartnerSettings {
    fn new(row: Option<CompanyPartner>) -> Self {
        match row {
            Some(row) => PartnerSettings {
                active: row.active,
                customer_payment_days: row.customer_payment_days,
                supplier_payment_days: row.supplier_payment_days,
                notes: row.notes,
            },
            None => PartnerSettings {
                active: true,
                customer_payment_days: None,
                supplier_payment_days: None,
                notes: None,
            },
        }
    }
}

/// The roles this user may give a contact in the company.
#[derive(Clone, Copy, Serialize)]
struct CreateAbilities {
    customer: bool,
    supplier: bool,
}

impl CreateAbilities {
    async fn load(user: &User, company: &Company) -> laravel::Result<Self> {
        Ok(CreateAbilities {
            customer: user
                .can(
                    CompanyPolicy::allows,
                    (company, &create_permission(PartnerRole::Customer)),
                )
                .await?,
            supplier: user
                .can(
                    CompanyPolicy::allows,
                    (company, &create_permission(PartnerRole::Supplier)),
                )
                .await?,
        })
    }

    fn allows(self, role: PartnerRole) -> bool {
        match role {
            PartnerRole::Customer => self.customer,
            PartnerRole::Supplier => self.supplier,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Abilities {
    create: CreateAbilities,
    edit_shared: bool,
    edit_customer_terms: bool,
    edit_supplier_terms: bool,
    hide: bool,
    change_owner: bool,
}

/// The permission to give a contact this role, and to take it away.
fn create_permission(role: PartnerRole) -> Permission {
    match role {
        PartnerRole::Customer => Permission::CustomersCreate,
        PartnerRole::Supplier => Permission::SuppliersCreate,
    }
}

fn delete_permission(role: PartnerRole) -> Permission {
    match role {
        PartnerRole::Customer => Permission::CustomersDelete,
        PartnerRole::Supplier => Permission::SuppliersDelete,
    }
}

async fn abilities(user: &User, company: &Company, partner: Option<&Partner>) -> laravel::Result<Abilities> {
    let can = async |permission: Permission| user.can(CompanyPolicy::allows, (company, &permission)).await;
    let mut hide = partner.is_some();
    for role in partner.map(Partner::roles).unwrap_or_default() {
        hide = hide && can(delete_permission(role)).await?;
    }
    Ok(Abilities {
        create: CreateAbilities::load(user, company).await?,
        edit_shared: can(Permission::PartnersEdit).await?,
        edit_customer_terms: can(Permission::CustomersEdit).await?,
        edit_supplier_terms: can(Permission::SuppliersEdit).await?,
        hide,
        change_owner: user.is_super_admin,
    })
}

pub async fn index(_user: Authenticated<User>, _company: Company) -> laravel::Result<Page> {
    Err(laravel::abort(404))
}

pub async fn create(
    user: Authenticated<User>,
    company: Company,
    Query(new): Query<NewPartner>,
) -> laravel::Result<Page> {
    let can_create = CreateAbilities::load(&user, &company).await?;
    laravel::abort_unless(can_create.customer || can_create.supplier, 403)?;
    let role = match new.role.as_deref() {
        Some("customer") if can_create.customer => Some("customer"),
        Some("supplier") if can_create.supplier => Some("supplier"),
        _ => None,
    };

    Ok(inertia::render(
        "contacts/Form",
        props! {
            "partner" => None::<PartnerDetail>,
            "settings" => None::<PartnerSettings>,
            "role" => role,
            "can" => abilities(&user, &company, None).await?,
            "company" => company,
        },
    ))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<PartnerForm>,
) -> laravel::Result<Redirect> {
    // `PartnerForm::authorize` needs one of the create permissions; each role sent needs its own,
    // refused before the duplicate check, which names other contacts.
    for role in form.roles() {
        user.authorize(CompanyPolicy::allows, (&company, &create_permission(role)))
            .await?;
    }
    check(&form, None, &user, &company).await?;

    let saved = audit::transaction(async || {
        create!(Partner {
            name: &form.name,
            tax_id: form.tax_id.as_deref(),
            email: form.email.as_deref(),
            phone: form.phone.as_deref(),
            address: form.address.as_deref(),
            is_customer: form.is_customer,
            is_supplier: form.is_supplier,
            owner_company_id: company.id,
        })
        .await
    })
    .await;
    let partner = explain_unique_violation(saved, async || check(&form, None, &user, &company).await).await?;

    inertia::flash("toast", format!("Contact {} created.", partner.name))?;

    Ok(Redirect::to(format!("/{}/contacts/{}", company.code, partner.id)))
}

pub async fn edit(user: Authenticated<User>, company: Company, partner: Partner) -> laravel::Result<Page> {
    partner.ensure_can_view(&user, &company).await?;

    let settings = CompanyPartner::for_company(company.id, partner.id).await?;
    let (company_id, partner_id) = (company.id, partner.id);
    let history = async move || audit::history(company_id, Partner::RECORD_TYPE, partner_id).await;

    Ok(inertia::render(
        "contacts/Form",
        props! {
            "history" => inertia::defer(history).rescue(),
            "partner" => Some(PartnerDetail::load(&partner, &company).await?),
            "settings" => Some(PartnerSettings::new(settings)),
            "can" => abilities(&user, &company, Some(&partner)).await?,
            "company" => company,
        },
    ))
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    partner: Partner,
    input: ValidRequest<PartnerForm>,
) -> laravel::Result<Redirect> {
    partner.ensure_can_view(&user, &company).await?;
    user.authorize(CompanyPolicy::allows, (&company, &Permission::PartnersEdit))
        .await?;
    let partner_id = partner.id;
    let requested_owner = requested_owner(&user, &partner, input.request()).await?;
    let (form, _) = input.into_parts();
    let can_create = CreateAbilities::load(&user, &company).await?;

    let saved = audit::transaction(async || {
        let mut partner = Partner::query()
            .filter(Partner::id.eq(partner_id))
            .lock_for_update()
            .first_or_fail()
            .await?;
        // Checked against the locked row, so a role another save just gave it can't be read or
        // undone by someone who may not see or change it.
        partner.ensure_can_view(&user, &company).await?;
        let flips = [
            (PartnerRole::Customer, partner.is_customer != form.is_customer),
            (PartnerRole::Supplier, partner.is_supplier != form.is_supplier),
        ];
        for (role, flipped) in flips {
            laravel::abort_if(flipped && !can_create.allows(role), 403)?;
        }
        // After the role check: refused there, nobody learns which contact holds a tax id.
        check(&form, Some(partner_id), &user, &company).await?;
        let owner_company_id = requested_owner.unwrap_or(partner.owner_company_id);
        update!(partner {
            name: &form.name,
            tax_id: form.tax_id.as_deref(),
            email: form.email.as_deref(),
            phone: form.phone.as_deref(),
            address: form.address.as_deref(),
            is_customer: form.is_customer,
            is_supplier: form.is_supplier,
            owner_company_id: owner_company_id,
        })
        .await?;
        Ok(partner)
    })
    .await;
    let partner =
        explain_unique_violation(saved, async || check(&form, Some(partner_id), &user, &company).await).await?;

    inertia::flash("toast", format!("Contact {} saved.", partner.name))?;

    Ok(Redirect::back())
}

impl PartnerForm {
    fn roles(&self) -> Vec<PartnerRole> {
        [
            self.is_customer.then_some(PartnerRole::Customer),
            self.is_supplier.then_some(PartnerRole::Supplier),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Every check of the form, so all their errors show at once. The role check and the unique
/// indexes are the last guard. A duplicate the user may not see here isn't named.
async fn check(form: &PartnerForm, except: Option<i64>, user: &User, company: &Company) -> laravel::Result<()> {
    let mut errors = InvalidInput::new();
    if !form.is_customer && !form.is_supplier {
        errors.add("is_customer", "Pick Customer, Supplier or both.");
    }
    if let Some(duplicate) = Partner::find_duplicate(form.tax_id.as_deref(), form.email.as_deref(), except).await? {
        errors.add(duplicate.field, duplicate.message_for(user, company).await?);
    }
    if !errors.is_empty() {
        return Err(errors.into());
    }
    Ok(())
}

/// The owner a super admin asked for, or `None` to keep the owner the locked row has (apply it
/// inside the save's transaction, so a change made meanwhile isn't undone). Only a super admin
/// changes it, and only to an active company; the current owner stays even when it's no longer
/// active.
async fn requested_owner(user: &User, partner: &Partner, request: &Request) -> laravel::Result<Option<i64>> {
    if !user.is_super_admin {
        return Ok(None);
    }
    let change: OwnerChange = request.validate().await?;
    match change.owner_company_id {
        Some(id) if id != partner.owner_company_id => {
            if !Company::find(id).await?.is_some_and(|company| company.is_active) {
                invalid!(owner_company_id => "Pick an active company.");
            }
            Ok(Some(id))
        }
        _ => Ok(None),
    }
}
