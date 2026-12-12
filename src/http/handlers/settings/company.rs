//! Settings → Company: the company's own settings, one card each. Name, code, currency and
//! timezone are shown, not edited here. The Products card holds the SKU sequence, the Document
//! numbers card each document type's sequence (Sprint 13), the Receiving card the over-receipt
//! tolerance (Sprint 15).

use std::collections::BTreeMap;

use laravel::auth::Authenticated;
use laravel::inertia::{self, Page, props};
use laravel::model::update;
use laravel::numeric::Decimal;
use laravel::prelude::*;
use laravel::validation::{Field, InputValue, InvalidInput, RuleError, Sometimes, ValidatesRequest, ValidationRule};
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::models::{Company, CompanyPolicy, User};
use crate::numbering;

/// Every card's fields, flat: field errors keep the names the save helpers use
/// (`next_sku_number`). Anything else sent (a name, a currency) is ignored. Every check is a
/// field rule (odd types included), so all of the form's field errors come back together.
#[laravel::input]
pub struct CompanySettingsForm {
    // Products card.
    #[validate(required.message("Enter a prefix."), PrefixPattern)]
    sku_prefix: String,
    #[validate(
        required.message("Pick from 1 to 10 digits."),
        min_value(1).message("Pick from 1 to 10 digits."),
        max_value(10).message("Pick from 1 to 10 digits."),
        invalid = "Pick from 1 to 10 digits.",
    )]
    sku_padding: i16,
    /// Sent only when changed.
    #[validate(
        required.message("Enter the next number."),
        min_value(1).message("Pick a number from 1 to 999,999,999."),
        max_value(999_999_999).message("Pick a number from 1 to 999,999,999."),
        invalid = "Pick a number from 1 to 999,999,999.",
    )]
    next_sku_number: Sometimes<i64>,
    // Document numbers card: only the changed rows, keyed by code, each with only its changed
    // fields. `bail` stops at a bad key, so no error is ever keyed by a code the client made up.
    #[validate(bail, DocumentCodes, invalid = "Unknown document type.")]
    document_numbers: Option<BTreeMap<String, DocumentNumberRow>>,
    // Receiving card: sent only when changed. `decimal` refuses exponents and a third decimal.
    #[validate(
        required.message("Enter a percentage from 0 to 100, with up to 2 decimals."),
        decimal(0, 2).message("Enter a percentage from 0 to 100, with up to 2 decimals."),
        min_value(0).message("Enter a percentage from 0 to 100, with up to 2 decimals."),
        max_value(100).message("Enter a percentage from 0 to 100, with up to 2 decimals."),
        invalid = "Enter a percentage from 0 to 100, with up to 2 decimals.",
    )]
    receipt_tolerance: Sometimes<Decimal>,
}

/// A changed row of the Document numbers card; fields left out stay as they are. A `label` or
/// anything else sent is ignored.
#[laravel::input]
pub struct DocumentNumberRow {
    #[validate(
        required.message("Enter a prefix."),
        PrefixPattern,
        invalid = "Use capital letters, digits, - / . _ and {year}, {yy}, {month}.",
    )]
    prefix: Sometimes<String>,
    #[validate(
        required.message("Pick from 1 to 10 digits."),
        min_value(1).message("Pick from 1 to 10 digits."),
        max_value(10).message("Pick from 1 to 10 digits."),
        invalid = "Pick from 1 to 10 digits.",
    )]
    padding: Sometimes<i16>,
    #[validate(
        required.message("Enter the next number."),
        min_value(1).message("Pick a number from 1 to 999,999,999."),
        max_value(999_999_999).message("Pick a number from 1 to 999,999,999."),
        invalid = "Pick a number from 1 to 999,999,999.",
    )]
    next_number: Sometimes<i64>,
}

/// The Document numbers map: an object of registered codes (`numbering::DOCUMENT_TYPES`), at most
/// one row per type. The message never repeats a key the client sent.
pub struct DocumentCodes;

impl ValidationRule for DocumentCodes {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let rows = match field.value {
            None | Some(InputValue::Null) => return Ok(()),
            Some(InputValue::Object(rows)) => rows,
            Some(_) => return Err(field.reject("Unknown document type.")),
        };
        if rows.len() > numbering::DOCUMENT_TYPES.len()
            || rows.keys().any(|code| numbering::document_type(code).is_none())
        {
            return Err(field.reject("Unknown document type."));
        }
        Ok(())
    }
}

const DIGITS_MESSAGE: &str = "Pick from 1 to 10 digits.";
const NEXT_NUMBER_MESSAGE: &str = "Pick a number from 1 to 999,999,999.";

/// A prefix pattern (SKU or document number), checked by `numbering::check_prefix_pattern`.
pub struct PrefixPattern;

impl ValidationRule for PrefixPattern {
    async fn validate(&self, field: &Field<'_>) -> Result<(), RuleError> {
        let pattern = field.value.and_then(|value| value.as_str()).unwrap_or_default();
        match numbering::check_prefix_pattern(pattern) {
            Some(message) => Err(field.reject(message)),
            None => Ok(()),
        }
    }
}

/// Saving needs `settings:edit`, refused before the form is read.
impl ValidatesRequest for CompanySettingsForm {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        user.can(CompanyPolicy::allows, (&company, &Permission::SettingsEdit))
            .await
    }
}

/// The Receiving card (`Receiving` in `types/settings.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Receiving {
    /// With its 2 decimals: "2.00".
    receipt_tolerance: Decimal,
}

/// The Products card (`ProductNumbering` in `types/settings.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductNumbering {
    sku_prefix: String,
    sku_padding: i16,
    /// For today's filled-in prefix.
    next_sku_number: i64,
    next_sku: String,
    default_sku_prefix: &'static str,
    /// The other companies whose saved pattern fills in the same prefix today, by name only:
    /// they share its counter.
    shared_with: Vec<String>,
}

pub async fn edit(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::SettingsView))
        .await?;

    let next_sku_number = numbering::peek_sku_number(&company).await?;
    let products = ProductNumbering {
        next_sku: numbering::format_number(
            &numbering::sku_prefix_today(&company),
            next_sku_number,
            company.sku_padding,
        ),
        next_sku_number,
        sku_prefix: company.sku_prefix.clone(),
        sku_padding: company.sku_padding,
        default_sku_prefix: numbering::DEFAULT_SKU_PREFIX,
        shared_with: numbering::companies_sharing_sku_prefix(&company)
            .await?
            .into_iter()
            .map(|other| other.name)
            .collect(),
    };
    let document_numbers = numbering::document_numberings(&company).await?;
    let receiving = Receiving {
        receipt_tolerance: company.receipt_tolerance.with_scale(2),
    };
    let company_id = company.id;

    Ok(inertia::render(
        "settings/company/Edit",
        props! {
            // The company's own settings entries: not its exports or invitations.
            "history" => inertia::defer(async move || {
                audit::history_without(company_id, "company", company_id, &["invitation"], &["data.exported"]).await
            })
            .rescue(),
            // The company's local date, which the patterns' previews fill in.
            "today" => numbering::company_today(&company).to_string(),
            "products" => products,
            "documentNumbers" => document_numbers,
            "receiving" => receiving,
            "company" => company,
        },
    ))
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<CompanySettingsForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::SettingsEdit))
        .await?;
    let mut errors = InvalidInput::new();
    let next_sku_number = check_products(&form, &mut errors);
    let document_numbers = document_number_changes(&form);
    numbering::check_document_number_changes(&document_numbers, &mut errors);
    if !errors.is_empty() {
        return Err(errors.into());
    }
    let company_id = company.id;

    audit::transaction(async || {
        // Never `lock_for_update`: it would deadlock with a product or document save.
        numbering::lock_company_settings(&company).await?;
        let mut company = Company::query()
            .filter(Company::id.eq(company_id))
            .first_or_fail()
            .await?;
        // Both cards' database checks run even when the first refuses, so one Save shows every
        // problem; any refusal rolls the whole save back.
        let mut errors = InvalidInput::new();
        collect_invalid(save_products(&mut company, &form, next_sku_number).await, &mut errors)?;
        if let Some(tolerance) = form.receipt_tolerance.present() {
            save_receiving(&mut company, tolerance).await?;
        }
        if !document_numbers.is_empty() {
            collect_invalid(
                numbering::save_document_numbers(&company, &document_numbers).await,
                &mut errors,
            )?;
        }
        if !errors.is_empty() {
            return Err(errors.into());
        }
        Ok(())
    })
    .await?;

    inertia::flash("toast", "Company settings saved.")?;

    Ok(Redirect::back())
}

/// The Products card's checks again, as the last guard before saving (the field rules already
/// ran them), added to `errors` so other cards' checks can join; returns the next number to set,
/// if one was sent.
fn check_products(form: &CompanySettingsForm, errors: &mut InvalidInput) -> Option<i64> {
    if let Some(message) = numbering::check_prefix_pattern(&form.sku_prefix) {
        errors.add("sku_prefix", message);
    }
    if !numbering::PADDING_DIGITS.contains(&form.sku_padding) {
        errors.add("sku_padding", DIGITS_MESSAGE);
    }
    let number = form.next_sku_number.present().copied();
    if number.is_some_and(|number| !(1..=numbering::NEXT_NUMBER_MAX).contains(&number)) {
        errors.add("next_sku_number", NEXT_NUMBER_MESSAGE);
    }
    number
}

/// Moves a refused save's field errors into `errors`; any other error is returned as it is.
fn collect_invalid(result: laravel::Result<()>, errors: &mut InvalidInput) -> laravel::Result<()> {
    let Err(error) = result else {
        return Ok(());
    };
    let Some(invalid) = error.downcast_ref::<InvalidInput>() else {
        return Err(error);
    };
    for (field, messages) in invalid.errors() {
        for message in messages {
            errors.add(field.clone(), message.clone());
        }
    }
    Ok(())
}

/// The Document numbers card's changed rows, as the engine takes them (codes already checked
/// against the registry by `DocumentCodes`).
fn document_number_changes(form: &CompanySettingsForm) -> Vec<numbering::DocumentNumberChange> {
    form.document_numbers
        .iter()
        .flatten()
        .map(|(code, row)| numbering::DocumentNumberChange {
            code: code.clone(),
            prefix: row.prefix.present().cloned(),
            padding: row.padding.present().copied(),
            next_number: row.next_number.present().copied(),
        })
        .collect()
}

/// Saves the Products card on the locked company: the pattern and digits, then the next number
/// for the new pattern's prefix today (its history line joins the save's entry).
async fn save_products(
    company: &mut Company,
    form: &CompanySettingsForm,
    next_sku_number: Option<i64>,
) -> laravel::Result<()> {
    update!(company {
        sku_prefix: &form.sku_prefix,
        sku_padding: form.sku_padding,
    })
    .await?;
    if let Some(number) = next_sku_number {
        numbering::set_next_sku_number(company, number).await?;
    }
    Ok(())
}

/// Saves the Receiving card on the locked company, only when the tolerance changed (`2` and
/// `2.00` are the same), so an unchanged value writes no history line.
async fn save_receiving(company: &mut Company, tolerance: &Decimal) -> laravel::Result<()> {
    if *tolerance == company.receipt_tolerance {
        return Ok(());
    }
    update!(company {
        receipt_tolerance: tolerance.clone()
    })
    .await?;
    Ok(())
}
