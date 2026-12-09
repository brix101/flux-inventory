//! A company's own settings for a contact: payment terms and notes, saved in this company only.

use laravel::auth::Authenticated;
use laravel::inertia;
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::{InvalidInput, Sometimes, ValidRequest, ValidatesRequest, ValidationError};
use serde::de::DeserializeOwned;

use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPartner, CompanyPolicy, Partner, User};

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
                })
                .await?;
            }
            // The row is created the first time the company changes a setting.
            None if customer_payment_days.is_none() && supplier_payment_days.is_none() && notes.is_none() => {}
            None => {
                create!(CompanyPartner {
                    company_id: company.id,
                    partner_id: partner_id,
                    customer_payment_days: customer_payment_days,
                    supplier_payment_days: supplier_payment_days,
                    notes: notes,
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
            for (field, messages) in invalid.errors() {
                for message in messages {
                    errors.add(field.as_str(), message.as_str());
                }
            }
            Ok(None)
        }
        Err(ValidationError::Failed(error)) => Err(error),
    }
}
