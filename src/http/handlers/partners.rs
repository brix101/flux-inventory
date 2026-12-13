//! Contacts: the shared details every company sees (name, email, phone, address, description,
//! roles).
//! This company's terms, the customer's pricelist and notes are `partner_settings`; archiving is
//! `partner_archives`.

use std::collections::HashMap;

use laravel::auth::Authenticated;
use laravel::db::{self, Condition};
use laravel::http::Method;
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, ValidRequest, ValidatesRequest, invalid};
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::export::MAX_ROWS;
use crate::list::{self, page_size, search_term};
use crate::models::{
    Company, CompanyName, CompanyPartner, CompanyPolicy, Partner, PartnerRole, Pricelist, User, ViewableRoles,
};
use crate::notes;
use crate::purchasing;
use crate::records::{RecordType, Target};
use crate::requisitions;
use crate::unique::explain_unique_violation;

#[laravel::input]
pub struct PartnerForm {
    #[validate(required, max_length(255))]
    name: String,
    #[transform(lowercase)]
    #[validate(max_length(255), email)]
    email: Option<String>,
    #[validate(max_length(50))]
    phone: Option<String>,
    #[validate(max_length(1000))]
    address: Option<String>,
    #[validate(max_length(2000))]
    description: Option<String>,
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
    email: Option<String>,
    phone: Option<String>,
    address: Option<String>,
    description: Option<String>,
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
        let mut others: Vec<i64> = CompanyPartner::query()
            .filter(CompanyPartner::partner_id.eq(partner.id) & CompanyPartner::company_id.ne(company.id))
            .pluck(CompanyPartner::company_id)
            .await?;
        others.extend(purchasing::companies_ordering_from(partner.id, company.id).await?);
        others.extend(requisitions::companies_requesting_from(partner.id, company.id).await?);
        let used_by = Company::query()
            .filter(Company::id.is_in(others) & Company::is_active.eq(true))
            .order_by(Company::name)
            .get()
            .await?;

        Ok(PartnerDetail {
            id: partner.id,
            name: partner.name.clone(),
            email: partner.email.clone(),
            phone: partner.phone.clone(),
            address: partner.address.clone(),
            description: partner.description.clone(),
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
    /// Shown to anyone who sees the contact, without `pricelists:view` (decided 2026-12-13).
    pricelist: Option<ChosenPricelist>,
}

/// The customer's pricelist here. It was active and in the company's currency when it was given,
/// but may be archived (or, in principle, another currency) since; the picker says so.
#[derive(Serialize)]
struct ChosenPricelist {
    id: i64,
    name: String,
    active: bool,
    currency: String,
}

/// A pricelist the company may give a customer: active and in its currency.
#[derive(Serialize)]
struct PricelistOption {
    id: i64,
    name: String,
}

impl PartnerSettings {
    /// The terms and pricelist of a role the contact no longer has stay stored but are sent as
    /// `null`, so they show again if it gets the role back.
    async fn new(row: Option<CompanyPartner>, partner: &Partner) -> laravel::Result<Self> {
        Ok(match row {
            Some(row) => {
                let pricelist = match row.pricelist_id.filter(|_| partner.is_customer) {
                    Some(id) => Pricelist::query()
                        .filter(Pricelist::id.eq(id))
                        .first()
                        .await?
                        .map(|pricelist| ChosenPricelist {
                            id: pricelist.id,
                            name: pricelist.name,
                            active: pricelist.active,
                            currency: pricelist.currency,
                        }),
                    None => None,
                };
                PartnerSettings {
                    active: row.active,
                    customer_payment_days: row.customer_payment_days.filter(|_| partner.is_customer),
                    supplier_payment_days: row.supplier_payment_days.filter(|_| partner.is_supplier),
                    notes: row.notes,
                    pricelist,
                }
            }
            None => PartnerSettings {
                active: true,
                customer_payment_days: None,
                supplier_payment_days: None,
                notes: None,
                pricelist: None,
            },
        })
    }
}

/// The pricelists the user may give the contact here: none unless it is a customer and they hold
/// `customers:edit`; otherwise the active ones in the company's currency, by name.
async fn pricelist_options(user: &User, company: &Company, partner: &Partner) -> laravel::Result<Vec<PricelistOption>> {
    if !partner.is_customer
        || !user
            .can(CompanyPolicy::allows, (company, &Permission::CustomersEdit))
            .await?
    {
        return Ok(Vec::new());
    }
    Ok(Pricelist::query()
        .filter(Pricelist::active.eq(true) & Pricelist::currency.eq(company.currency.clone()))
        .order_by(Pricelist::name)
        .order_by(Pricelist::id)
        .get()
        .await?
        .into_iter()
        .map(|pricelist| PricelistOption {
            id: pricelist.id,
            name: pricelist.name,
        })
        .collect())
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
                    (company, &PartnerRole::Customer.create_permission()),
                )
                .await?,
            supplier: user
                .can(
                    CompanyPolicy::allows,
                    (company, &PartnerRole::Supplier.create_permission()),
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

async fn abilities(user: &User, company: &Company, partner: Option<&Partner>) -> laravel::Result<Abilities> {
    let can = async |permission: Permission| user.can(CompanyPolicy::allows, (company, &permission)).await;
    let mut hide = partner.is_some();
    for role in partner.map(Partner::roles).unwrap_or_default() {
        hide = hide && can(role.delete_permission()).await?;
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

/// The Contacts list's search, filters, sort and page size, in the URL.
#[laravel::query]
#[derive(Serialize)]
pub struct PartnerFilters {
    /// Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`], never dropped.
    search: Option<String>,
    #[validate(one_of("customer", "supplier"))]
    role: Option<String>,
    #[validate(one_of("active", "hidden", "archived", "all"))]
    status: Option<String>,
    #[validate(one_of("name", "-name"))]
    sort: Option<String>,
    #[validate(one_of("25", "50", "100"))]
    per_page: Option<u64>,
}

/// A row of the Contacts list (`PartnerRow` in `types/contacts.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PartnerRow {
    id: i64,
    name: String,
    roles: Vec<PartnerRole>,
    email: Option<String>,
    phone: Option<String>,
    /// The owning company's name.
    owner: String,
    status: PartnerStatus,
}

/// A contact's status here: archived for every company, hidden in this one, or active.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PartnerStatus {
    Active,
    Hidden,
    Archived,
}

impl PartnerStatus {
    pub(crate) fn label(self) -> &'static str {
        match self {
            PartnerStatus::Active => "Active",
            PartnerStatus::Hidden => "Hidden here",
            PartnerStatus::Archived => "Archived",
        }
    }
}

#[derive(Serialize)]
struct RoleOption {
    value: PartnerRole,
    label: &'static str,
}

/// Contacts: the shared customers and suppliers, only the roles the user may view, with this
/// company's Hide here.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<PartnerFilters>,
) -> laravel::Result<Page> {
    let viewable = ViewableRoles::load(&user, &company).await?;
    viewable.ensure_any()?;

    let page = query(&company, &filters, viewable)
        .paginate(page_size(filters.per_page))
        .await?
        .on_each_side(1);
    let rows = Rows::load(&company, page.items()).await?;
    let partners = page
        .appends(&filters)
        // Relative links, so they never carry the request's Host header.
        .with_path(format!("/{}/contacts", company.code))
        .map(|partner| rows.row(partner));

    let can_create = CreateAbilities::load(&user, &company).await?;
    let roles: Vec<RoleOption> = viewable
        .roles()
        .into_iter()
        .map(|role| RoleOption {
            value: role,
            label: role.label(),
        })
        .collect();

    Ok(inertia::render(
        "contacts/Index",
        props! {
            "partners" => partners,
            "filters" => filters,
            "roles" => roles,
            "canCreate" => can_create.customer || can_create.supplier,
            "company" => company,
        },
    ))
}

/// The contacts of the list in page order: the Contacts page pages through it and its export
/// reads it whole. Only the roles `viewable` shows.
pub(crate) fn query(company: &Company, filters: &PartnerFilters, viewable: ViewableRoles) -> db::Builder<Partner> {
    let status = match filters.status.as_deref() {
        Some("all") => None,
        Some("archived") => Some(Partner::active.eq(false)),
        Some("hidden") => Some(Partner::active.eq(true) & Partner::hidden_in(company.id)),
        _ => Some(Partner::active.eq(true) & !Partner::hidden_in(company.id)),
    };
    let role = match filters.role.as_deref() {
        Some("customer") => Some(Partner::is_customer.eq(true)),
        Some("supplier") => Some(Partner::is_supplier.eq(true)),
        _ => None,
    };
    let ordered = Partner::query()
        .filter(viewable.condition())
        .filter(status)
        .filter(role)
        .when_some(search_term(filters.search.as_deref()), |q, term| {
            q.filter(matching(term) | Partner::phone.contains(term))
        });
    let ordered = match filters.sort.as_deref() {
        Some("-name") => ordered.order_by(Partner::name.desc()),
        _ => ordered,
    };
    ordered.order_by(Partner::name).order_by(Partner::id)
}

/// A condition on `partners`: the name or email contains `term`.
pub(crate) fn matching(term: &str) -> Condition {
    Partner::name.contains(term) | Partner::email.contains(term)
}

/// What the rows need besides the contacts: this company's settings rows and the owners' names.
pub(crate) struct Rows {
    settings: HashMap<i64, CompanyPartner>,
    owners: HashMap<i64, String>,
}

impl Rows {
    pub(crate) async fn load(company: &Company, partners: &[Partner]) -> laravel::Result<Self> {
        let ids: Vec<i64> = partners.iter().map(|partner| partner.id).collect();
        let owner_ids: Vec<i64> = partners.iter().map(|partner| partner.owner_company_id).collect();
        let settings = CompanyPartner::query()
            .filter(CompanyPartner::company_id.eq(company.id) & CompanyPartner::partner_id.is_in(ids))
            .get()
            .await?
            .into_iter()
            .map(|row| (row.partner_id, row))
            .collect();
        let owners = Company::query()
            .filter(Company::id.is_in(owner_ids))
            .get()
            .await?
            .into_iter()
            .map(|owner| (owner.id, owner.name))
            .collect();
        Ok(Rows { settings, owners })
    }

    /// This company's settings row for the contact, if it has one.
    pub(crate) fn settings(&self, partner_id: i64) -> Option<&CompanyPartner> {
        self.settings.get(&partner_id)
    }

    pub(crate) fn owner(&self, partner: &Partner) -> String {
        self.owners.get(&partner.owner_company_id).cloned().unwrap_or_default()
    }

    pub(crate) fn status(&self, partner: &Partner) -> PartnerStatus {
        match (partner.active, self.settings(partner.id).is_some_and(|row| !row.active)) {
            (false, _) => PartnerStatus::Archived,
            (true, true) => PartnerStatus::Hidden,
            (true, false) => PartnerStatus::Active,
        }
    }

    fn row(&self, partner: Partner) -> PartnerRow {
        PartnerRow {
            roles: partner.roles(),
            owner: self.owner(&partner),
            status: self.status(&partner),
            id: partner.id,
            name: partner.name,
            email: partner.email,
            phone: partner.phone,
        }
    }
}

/// The list's filters in words, for the export's history entry: `Search "acme"; Role Customer;
/// Status Archived; sorted by Name (Z–A)`, or `No filters`.
pub(crate) fn describe(filters: &PartnerFilters) -> String {
    let mut parts = Vec::new();
    if let Some(term) = search_term(filters.search.as_deref()) {
        parts.push(format!("Search \"{term}\""));
    }
    match filters.role.as_deref() {
        Some("customer") => parts.push("Role Customer".to_owned()),
        Some("supplier") => parts.push("Role Supplier".to_owned()),
        _ => {}
    }
    match filters.status.as_deref() {
        Some("hidden") => parts.push("Status Hidden here".to_owned()),
        Some("archived") => parts.push("Status Archived".to_owned()),
        Some("all") => parts.push("Status All".to_owned()),
        _ => {}
    }
    match filters.sort.as_deref() {
        Some("name") => parts.push("sorted by Name (A–Z)".to_owned()),
        Some("-name") => parts.push("sorted by Name (Z–A)".to_owned()),
        _ => {}
    }
    if parts.is_empty() {
        "No filters".to_owned()
    } else {
        parts.join("; ")
    }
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
            "pricelistOptions" => Vec::<PricelistOption>::new(),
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
        user.authorize(CompanyPolicy::allows, (&company, &role.create_permission()))
            .await?;
    }
    check(&form, None, &user, &company).await?;

    let saved = audit::transaction(async || {
        create!(Partner {
            name: &form.name,
            email: form.email.as_deref(),
            phone: form.phone.as_deref(),
            address: form.address.as_deref(),
            description: form.description.as_deref(),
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

/// The contact page. `filters` are the query of the list it was opened from (none: the default
/// list), for the previous/next arrows.
pub async fn edit(
    user: Authenticated<User>,
    company: Company,
    partner: Partner,
    Query(filters): Query<PartnerFilters>,
) -> laravel::Result<Page> {
    partner.ensure_can_view(&user, &company).await?;

    let settings = CompanyPartner::for_company(company.id, partner.id).await?;
    let (company_id, partner_id) = (company.id, partner.id);
    let history = async move || audit::history(company_id, Partner::RECORD_TYPE, partner_id).await;
    // This company's notes only, even on a shared contact.
    let notes = async move || notes::for_record(company_id, RecordType::Partner, partner_id).await;
    // The arrows skip contacts the user may not see, as the list does.
    let viewable = ViewableRoles::load(&user, &company).await?;
    // The note box's paperclip.
    let can_attach = Target::Partner(partner.clone()).can_attach(&user, &company).await?;
    let list_company = company.clone();
    let neighbours = async move || -> laravel::Result<Option<list::Neighbours>> {
        let ids: Vec<i64> = query(&list_company, &filters, viewable)
            .limit(MAX_ROWS as u64 + 1)
            .pluck(Partner::id)
            .await?;
        Ok(list::neighbours(&ids, partner_id, page_size(filters.per_page)))
    };

    Ok(inertia::render(
        "contacts/Form",
        props! {
            "history" => inertia::defer(history).rescue(),
            "notes" => inertia::defer(notes).rescue(),
            "neighbours" => inertia::defer(neighbours).group("neighbours").rescue(),
            "partner" => Some(PartnerDetail::load(&partner, &company).await?),
            "settings" => Some(PartnerSettings::new(settings, &partner).await?),
            "pricelistOptions" => pricelist_options(&user, &company, &partner).await?,
            "can" => abilities(&user, &company, Some(&partner)).await?,
            "canAttach" => can_attach,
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
        // After the role check: refused there, nobody learns which contact holds an email.
        check(&form, Some(partner_id), &user, &company).await?;
        let owner_company_id = requested_owner.unwrap_or(partner.owner_company_id);
        update!(partner {
            name: &form.name,
            email: form.email.as_deref(),
            phone: form.phone.as_deref(),
            address: form.address.as_deref(),
            description: form.description.as_deref(),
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
    if let Some(duplicate) = Partner::find_duplicate(form.email.as_deref(), except).await? {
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
