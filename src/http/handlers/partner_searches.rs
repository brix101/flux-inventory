//! The contact search behind the record pickers and ⌘K (JSON).

use laravel::auth::Authenticated;
use laravel::db;
use laravel::prelude::*;
use serde::Serialize;

use crate::http::handlers::partners;
use crate::list::search_term;
use crate::models::{Company, Partner, User, ViewableRoles};

const LIMIT: u64 = 20;

#[laravel::query]
pub struct PartnerSearch {
    /// Cut to [`crate::list::MAX_SEARCH_CHARS`] by [`search_term`], never dropped.
    q: Option<String>,
    /// `customer` or `supplier` for the PO and quotation pickers. Checked in code, not by a rule:
    /// a refused value would become no role and list every contact. A list or a repeated `role`
    /// also decodes to `None`, so [`role_params`] tells it apart from no role.
    role: Option<String>,
}

/// A record picker option (`RecordOption` in `lib/record-search.ts`).
#[derive(Serialize)]
pub struct PartnerOption {
    value: i64,
    label: String,
    /// The tax id, else the email.
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

/// Contacts of the roles the user may view, active here and not archived, matching the name, tax
/// id (ignoring punctuation) or email; an exact tax id or email first, then by name. Never
/// cached: what a user may see changes with their access.
pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(search): Query<PartnerSearch>,
    request: Request,
) -> laravel::Result<Response> {
    let viewable = ViewableRoles::load(&user, &company).await?;
    viewable.ensure_any()?;
    // Anything but no role or one known role (an unknown one, a list, a repeat, a blank one the
    // framework still reads as a value) finds nothing: a picker asking for suppliers must never
    // get customers back.
    let role = match (role_params(&request.full_url()), search.role.as_deref()) {
        (0, None) => None,
        (1, Some("customer")) => Some(Partner::is_customer.eq(true)),
        (1, Some("supplier")) => Some(Partner::is_supplier.eq(true)),
        _ => return Ok(options(Vec::new())),
    };
    let term = search_term(search.q.as_deref()).filter(|term| !term.is_empty());

    let found = Partner::query()
        .filter(viewable.condition() & Partner::active.eq(true) & !Partner::hidden_in(company.id))
        .filter(role)
        .when_some(term, |q, term| {
            let key = Partner::tax_id_key(term);
            let email = Partner::normalize_email(term);
            q.filter(partners::matching(term)).order_by(db::raw!(
                "case when upper(regexp_replace(partners.tax_id, '[^A-Za-z0-9]', '', 'g')) = {key} \
                 or partners.email = {email} then 0 else 1 end"
            ))
        })
        .order_by(Partner::name)
        .order_by(Partner::id)
        .limit(LIMIT)
        .get()
        .await?;

    Ok(options(
        found
            .into_iter()
            .map(|partner| PartnerOption {
                value: partner.id,
                description: partner.tax_id.or(partner.email),
                label: partner.name,
            })
            .collect(),
    ))
}

fn options(options: Vec<PartnerOption>) -> Response {
    Json(options).with_header("cache-control", "private, no-store")
}

/// How many non-empty `role` parameters the URL's query string has, lists (`role[]`, `role[0]`)
/// and percent-encoded keys included. `?role=` counts as none, as the framework reads it as no role.
fn role_params(url: &str) -> usize {
    let Some((_, query)) = url.split_once('?') else {
        return 0;
    };
    let query = query.split('#').next().unwrap_or_default();
    query
        .split('&')
        .filter_map(|pair| pair.split_once('=').or(Some((pair, ""))))
        .filter(|(key, value)| {
            let key = percent_decode(key).to_ascii_lowercase();
            (key == "role" || key.starts_with("role[")) && !percent_decode(value).trim().is_empty()
        })
        .count()
}

/// `%XX` escapes and `+` decoded; anything malformed is kept as written.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                i += 3;
            }
            (b'+', _) => {
                decoded.push(b' ');
                i += 1;
            }
            (byte, _) => {
                decoded.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_params_counts_every_non_empty_role_key() {
        assert_eq!(role_params("/alpha/contacts/search?q=acme"), 0);
        assert_eq!(role_params("/alpha/contacts/search"), 0);
        assert_eq!(role_params("/alpha/contacts/search?q=&role="), 0);
        assert_eq!(role_params("/alpha/contacts/search?q=&role=supplier"), 1);
        assert_eq!(role_params("https://x.test/a/contacts/search?role=supplier#top"), 1);
        assert_eq!(role_params("/a?role[]=supplier"), 1);
        assert_eq!(role_params("/a?role%5B%5D=supplier"), 1);
        assert_eq!(role_params("/a?r%6Fle=supplier"), 1);
        assert_eq!(role_params("/a?ROLE=supplier"), 1);
        assert_eq!(role_params("/a?role=supplier&role=supplier"), 2);
        assert_eq!(role_params("/a?role[0]=supplier&role[1]=customer"), 2);
        assert_eq!(role_params("/a?roles=supplier&q=role"), 0);
        assert_eq!(role_params("/a?q=%ZZ&role"), 0);
    }
}
