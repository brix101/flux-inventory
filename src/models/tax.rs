use laravel::db::{self, Value};
use laravel::model::{BelongsTo, model};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;
use laravel::validation::invalid;

use crate::audit::{Audited, Format, Record};
use crate::models::Company;

/// A company's tax (Sprint 17, Settings → Taxes): "VAT 12%", added to a line's price or included
/// in it. New companies start with none.
///
/// Rules the app keeps (Settings → Taxes, slice C2), not the database: once any document line uses
/// a tax, its `rate` and `included_in_price` never change (make a new tax), and it can be archived
/// but not deleted (the lines' composite keys also refuse the delete). The database holds the rest:
/// the name unique in the company ignoring case, the rate between 0 and 100, and at most one
/// default for sales and one for purchases per company.
#[model(table = "taxes")]
pub struct Tax {
    pub id: i64,
    pub company_id: i64,
    /// Up to 64 characters; what lines, totals and History call it ("VAT 12%").
    pub name: String,
    /// In percent, 0 to 100, 2 decimals.
    pub rate: Decimal,
    /// The line's price already holds the tax: tax = total × rate ÷ (100 + rate).
    #[default]
    pub included_in_price: bool,
    /// Archived taxes stay on the lines that use them but can't be picked for new ones.
    #[default]
    pub active: bool,
    /// The company's default for sales lines (quotations, Sprint 19) when the product has none.
    #[default]
    pub default_sales: bool,
    /// The company's default for PO lines when the product has none.
    #[default]
    pub default_purchases: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
}

impl Tax {
    /// Its record type in the audit log. Shown to everyone who reads the Audit log.
    pub const RECORD_TYPE: &'static str = "tax";

    /// The longest name, in characters.
    pub const MAX_NAME: usize = 64;

    /// Refuses, as field errors, a name another of the company's taxes has (ignoring case) and a
    /// second default for sales or purchases. `except` is the tax being saved. A save calls it
    /// before writing and again through `unique::explain_unique_violation` when a concurrent save
    /// hits the unique indexes.
    pub async fn ensure_unique(
        company_id: i64,
        name: &str,
        default_sales: bool,
        default_purchases: bool,
        except: Option<i64>,
    ) -> laravel::Result<()> {
        let others = || {
            Tax::query()
                .filter(Tax::company_id.eq(company_id))
                .filter(Tax::id.ne(except.unwrap_or(0)))
        };
        if others()
            .filter(db::raw!("lower(name) = lower({name})"))
            .exists()
            .await?
        {
            invalid!(name => "Another tax in this company already has this name.");
        }
        if default_sales && others().filter(Tax::default_sales.eq(true)).exists().await? {
            invalid!(default_sales => "Another tax is already the default for sales.");
        }
        if default_purchases && others().filter(Tax::default_purchases.eq(true)).exists().await? {
            invalid!(default_purchases => "Another tax is already the default for purchases.");
        }
        Ok(())
    }

    /// A tax id as History shows it: the tax's name, `#id` when it is gone.
    pub async fn display_name(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        let Some(id) = format.readable(value).and_then(|id| id.parse::<i64>().ok()) else {
            return Ok(None);
        };
        Ok(Some(
            Tax::query()
                .filter(Tax::id.eq(id))
                .first()
                .await?
                .map_or_else(|| format!("#{id}"), |tax| tax.name),
        ))
    }
}

impl Audited for Tax {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("rate", "Rate"),
        ("included_in_price", "Included in price"),
        ("active", "Active"),
        ("default_sales", "Default for sales"),
        ("default_purchases", "Default for purchases"),
    ];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new(
            Tax::RECORD_TYPE,
            self.id,
            &self.name,
            Some(self.company_id),
        ))
    }

    /// The first save lists what was set, not the defaults it started from.
    fn logged_on_create(column: &'static str, value: &Value<'static>) -> bool {
        match (column, value) {
            ("active", Value::Boolean(Some(active))) => !active,
            ("included_in_price" | "default_sales" | "default_purchases", Value::Boolean(Some(set))) => *set,
            _ => true,
        }
    }

    /// The rate as people read it: "12%", "12.5%".
    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match (column, value) {
            ("rate", Value::Decimal(Some(rate))) => Ok(Some(format!("{}%", rate.normalized()))),
            _ => Ok(format.readable(value)),
        }
    }
}
