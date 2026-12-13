//! A company's own settings for a contact: payment terms, the customer's pricelist and notes,
//! saved in this company only.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes, ValidRequest, ValidatesRequest, ValidationError, invalid};
use serde::de::DeserializeOwned;

use crate::access::{self, Permission};
use crate::audit;
use crate::models::{Company, CompanyPartner, CompanyPolicy, Partner, Pricelist, User};

/// The notes, which either terms permission saves. Each role's terms are read on their own
/// ([`CustomerTerms`], [`SupplierTerms`]), and only from someone who may edit them, so a field
/// they can't edit is ignored and never fails their save. Its own form name keeps its errors
/// apart from the contact form's on the same page.
#[laravel::input]
#[validate(form = "settings")]
pub struct SettingsForm {
    #[validate(max_length(2000))]
    notes: Sometimes<Option<String>>,
}

/// Saving needs to see the contact and `customers:edit` or `suppliers:edit`, refused before the
/// form is read.
impl ValidatesRequest for SettingsForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        let partner: Partner = request.model("partner").await?;
        Ok(partner.can_view(&user, &company).await? && EditAbilities::load(&user, &company).await?.any())
    }
}

/// Days after the invoice; empty means due at once.
#[laravel::input]
#[validate(authenticated, form = "settings")]
pub struct CustomerTerms {
    #[validate(min_value(0), max_value(365), label = "customer payment terms")]
    customer_payment_days: Sometimes<Option<i32>>,
}

/// The customer's pricelist in this company (Sprint 17); empty means the company's own prices.
/// Read from everyone, so sending it without `customers:edit` is refused rather than ignored.
#[laravel::input]
#[validate(authenticated, form = "settings")]
pub struct PricelistChoice {
    pricelist_id: Sometimes<Option<i64>>,
}

/// Days after the order; empty means due at once.
#[laravel::input]
#[validate(authenticated, form = "settings")]
pub struct SupplierTerms {
    #[validate(min_value(0), max_value(365), label = "supplier payment terms")]
    supplier_payment_days: Sometimes<Option<i32>>,
}

#[derive(Clone, Copy)]
struct EditAbilities {
    customer_terms: bool,
    supplier_terms: bool,
}

impl EditAbilities {
    async fn load(user: &User, company: &Company) -> laravel::Result<Self> {
        Ok(EditAbilities {
            customer_terms: user
                .can(CompanyPolicy::allows, (company, &Permission::CustomersEdit))
                .await?,
            supplier_terms: user
                .can(CompanyPolicy::allows, (company, &Permission::SuppliersEdit))
                .await?,
        })
    }

    fn any(self) -> bool {
        self.customer_terms || self.supplier_terms
    }
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    partner: Partner,
    input: ValidRequest<SettingsForm>,
) -> laravel::Result<Redirect> {
    partner.ensure_can_view(&user, &company).await?;
    let can = EditAbilities::load(&user, &company).await?;
    laravel::abort_unless(can.any(), 403)?;
    let mut errors = InvalidInput::new();
    let customer_days = read_terms::<CustomerTerms>(input.request(), can.customer_terms, &mut errors)
        .await?
        .map_or(Sometimes::Missing, |terms| terms.customer_payment_days);
    let supplier_days = read_terms::<SupplierTerms>(input.request(), can.supplier_terms, &mut errors)
        .await?
        .map_or(Sometimes::Missing, |terms| terms.supplier_payment_days);
    let pricelist_choice = read_pricelist(input.request(), can.customer_terms, &mut errors).await?;
    if !errors.is_empty() {
        return Err(errors.into());
    }
    let (form, _) = input.into_parts();
    let partner_id = partner.id;

    let name = audit::transaction(async || {
        // Two first saves at once would both create the row: the second waits here and finds it.
        let (partner, existing) = CompanyPartner::locked_for(company.id, partner_id).await?;
        // Checked on the locked row: a role changed meanwhile may hide the contact or change which
        // terms apply.
        partner.ensure_can_view(&user, &company).await?;

        // 0 days and empty both mean due at once: stored one way, as empty.
        let customer_payment_days = match customer_days.present() {
            Some(days) if partner.is_customer => days.filter(|days| *days != 0),
            _ => existing.as_ref().and_then(|row| row.customer_payment_days),
        };
        let supplier_payment_days = match supplier_days.present() {
            Some(days) if partner.is_supplier => days.filter(|days| *days != 0),
            _ => existing.as_ref().and_then(|row| row.supplier_payment_days),
        };
        // Only a change is checked: a stored pricelist archived since keeps working until it's changed.
        let stored_pricelist = existing.as_ref().and_then(|row| row.pricelist_id);
        let pricelist_id = match pricelist_choice.present() {
            Some(&chosen) if chosen != stored_pricelist => {
                check_pricelist(&user, &company, &partner, chosen).await?;
                chosen
            }
            _ => stored_pricelist,
        };
        let notes = match form.notes.present() {
            Some(notes) => notes.clone(),
            None => existing.as_ref().and_then(|row| row.notes.clone()),
        };

        match existing {
            Some(mut row) => {
                update!(row {
                    customer_payment_days: customer_payment_days,
                    supplier_payment_days: supplier_payment_days,
                    notes: notes,
                    pricelist_id: pricelist_id,
                })
                .await?;
            }
            // The row is created the first time the company changes a setting.
            None if customer_payment_days.is_none()
                && supplier_payment_days.is_none()
                && notes.is_none()
                && pricelist_id.is_none() => {}
            None => {
                create!(CompanyPartner {
                    company_id: company.id,
                    partner_id: partner_id,
                    customer_payment_days: customer_payment_days,
                    supplier_payment_days: supplier_payment_days,
                    notes: notes,
                    pricelist_id: pricelist_id,
                })
                .await?;
            }
        }
        Ok(partner.name)
    })
    .await?;

    inertia::flash("toast", format!("{} settings for {name} saved.", company.name))?;

    Ok(Redirect::back())
}

/// The pricelist the request sends, if any. Someone without `customers:edit` who sends one is
/// refused (403); without one, their save goes on.
async fn read_pricelist(
    request: &Request,
    allowed: bool,
    errors: &mut InvalidInput,
) -> laravel::Result<Sometimes<Option<i64>>> {
    let choice = match request.validate::<PricelistChoice>().await {
        Ok(choice) => choice.pricelist_id,
        Err(ValidationError::Invalid(_)) if !allowed => return Err(laravel::abort(403)),
        Err(ValidationError::Invalid(invalid)) => {
            merge(errors, &invalid);
            return Ok(Sometimes::Missing);
        }
        Err(ValidationError::Failed(error)) => return Err(error),
    };
    laravel::abort_unless(allowed || choice.present().is_none(), 403)?;
    Ok(choice)
}

/// Whether the contact may be given `chosen` here, checked under the contact's lock with the
/// pricelist read `FOR SHARE`, so an archive or a lost permission since the page loaded counts:
/// `customers:edit` now, a customer, and an active pricelist in the company's currency. Clearing
/// it needs only `customers:edit`, also on a contact that lost the customer role: a kept id would
/// otherwise block the pricelist's Delete for good.
async fn check_pricelist(
    user: &User,
    company: &Company,
    partner: &Partner,
    chosen: Option<i64>,
) -> laravel::Result<()> {
    if !user.is_super_admin {
        let grants = access::fresh_grants(company.id, user.id).await?;
        laravel::abort_unless(grants.allows(Permission::CustomersEdit), 403)?;
    }
    let Some(id) = chosen else {
        return Ok(());
    };
    if !partner.is_customer {
        invalid!(pricelist_id => format!("{} isn't a customer, so it has no pricelist.", partner.name));
    }
    let pricelist = Pricelist::query()
        .filter(Pricelist::id.eq(id))
        .shared_lock()
        .first()
        .await?;
    match pricelist {
        None => invalid!(pricelist_id => "This pricelist no longer exists."),
        Some(pricelist) if !pricelist.active => {
            invalid!(pricelist_id => format!("{} is archived.", pricelist.name))
        }
        Some(pricelist) if pricelist.currency != company.currency => invalid!(pricelist_id => format!(
            "{} is in {}, and {} works in {}.",
            pricelist.name, pricelist.currency, company.name, company.currency
        )),
        Some(_) => Ok(()),
    }
}

fn merge(errors: &mut InvalidInput, invalid: &InvalidInput) {
    for (field, messages) in invalid.errors() {
        for message in messages {
            errors.add(field.as_str(), message.as_str());
        }
    }
}

/// The terms `T` when the user may edit them, else `None` without reading them. Their errors
/// join `errors`, so both terms' errors show at once.
async fn read_terms<T: DeserializeOwned + ValidatesRequest + Send>(
    request: &Request,
    allowed: bool,
    errors: &mut InvalidInput,
) -> laravel::Result<Option<T>> {
    if !allowed {
        return Ok(None);
    }
    match request.validate::<T>().await {
        Ok(terms) => Ok(Some(terms)),
        Err(ValidationError::Invalid(invalid)) => {
            merge(errors, &invalid);
            Ok(None)
        }
        Err(ValidationError::Failed(error)) => Err(error),
    }
}
