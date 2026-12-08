//! Shared pieces of the list pages: the page size, the search length and the Group by headers.

use std::collections::HashMap;
use std::fmt::Display;

use laravel::db;
use serde::Serialize;

/// Rows per page when the URL doesn't choose 25 or 100.
pub const DEFAULT_PAGE_SIZE: u64 = 50;

/// The `groupKey` of rows, and the `key` of the header, for rows with no group ("No category").
pub const NO_GROUP: &str = "none";

/// Longer searches are cut to this many characters rather than refused: a lenient query would turn
/// a refused search into none, listing everything.
pub const MAX_SEARCH_CHARS: usize = 100;

/// A list's search, cut to its first [`MAX_SEARCH_CHARS`] characters.
pub fn search_term(search: Option<&str>) -> Option<&str> {
    let search = search?;
    Some(
        search
            .char_indices()
            .nth(MAX_SEARCH_CHARS)
            .map_or(search, |(end, _)| &search[..end]),
    )
}

/// The rows per page for a list's `per_page`.
///
/// The list's query struct validates `per_page` with `one_of("25", "50", "100")`, so a bookmark
/// with `?per_page=7` arrives as `None`; anything outside those values falls back here too, so a
/// list that forgets the rule still can't ask for a million rows.
pub fn page_size(per_page: Option<u64>) -> u64 {
    match per_page {
        Some(size @ (25 | 50 | 100)) => size,
        _ => DEFAULT_PAGE_SIZE,
    }
}

/// The text key of a group: the id or value as text, or [`NO_GROUP`] for rows without one.
/// Rows send it as `groupKey` and headers as `key`, so React can match them.
pub fn group_key<K: Display>(key: Option<K>) -> String {
    key.map_or_else(|| NO_GROUP.to_owned(), |key| key.to_string())
}

/// One row of a list's counting query: a group and how many rows it has across every page.
///
/// Select the grouped column as `key` and the count as `count`. A model `Column` has no `alias`,
/// so turn the model query into a row query with `select_column`, then replace the selection with
/// `Column::expr().alias(..)` (the type of `key` follows the column: `GroupCount<ProductType>`):
///
/// ```ignore
/// let counts: Vec<GroupCount> = filtered
///     .select_column(Product::category_id)
///     .select((Product::category_id.expr().alias("key"), col("*").count().alias("count")))
///     .group_by([Product::category_id])
///     .get()
///     .await?;
/// ```
#[derive(Debug, db::FromRow)]
pub struct GroupCount<K = Option<i64>> {
    pub key: K,
    pub count: i64,
}

/// A group header on a list page: its key (matching the rows' `groupKey`), its label ("Hardware /
/// Fasteners", "No category") and its row count across every page. Pages send only the groups on
/// the current page, in page order; React never counts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GroupHeader {
    pub key: String,
    pub label: String,
    pub count: i64,
}

impl GroupHeader {
    pub fn new(key: impl Into<String>, label: impl Into<String>, count: i64) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            count,
        }
    }
}

/// The headers of the groups on a page, in page order, with their counts across every page.
///
/// `page_keys` are the rows' group keys in page order; only consecutive repeats are dropped, so
/// a group split by the sort shows a header each time it starts again. A group missing from
/// `counts` shows 0.
pub fn headers(
    page_keys: impl IntoIterator<Item = String>,
    counts: &HashMap<String, i64>,
    label: impl Fn(&str) -> String,
) -> Vec<GroupHeader> {
    let mut keys: Vec<String> = page_keys.into_iter().collect();
    keys.dedup();
    keys.into_iter()
        .map(|key| {
            let count = counts.get(&key).copied().unwrap_or(0);
            let label = label(&key);
            GroupHeader::new(key, label, count)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_size_takes_only_25_50_and_100() {
        assert_eq!(page_size(Some(25)), 25);
        assert_eq!(page_size(Some(50)), 50);
        assert_eq!(page_size(Some(100)), 100);
        assert_eq!(page_size(None), 50);
        assert_eq!(page_size(Some(7)), 50);
        assert_eq!(page_size(Some(0)), 50);
        assert_eq!(page_size(Some(1_000_000)), 50);
    }

    #[test]
    fn group_key_is_the_value_as_text_or_none() {
        assert_eq!(group_key(Some(3_i64)), "3");
        assert_eq!(group_key(Some("sales")), "sales");
        assert_eq!(group_key(None::<i64>), "none");
    }

    #[test]
    fn headers_follow_the_page_order_and_drop_only_consecutive_repeats() {
        let counts = HashMap::from([("3".to_owned(), 12), ("7".to_owned(), 2)]);
        let keys = ["3", "3", "7", "3", "none"].map(str::to_owned);

        let headers = headers(keys, &counts, |key| format!("Group {key}"));

        assert_eq!(
            headers,
            [
                GroupHeader::new("3", "Group 3", 12),
                GroupHeader::new("7", "Group 7", 2),
                GroupHeader::new("3", "Group 3", 12),
                GroupHeader::new("none", "Group none", 0),
            ]
        );
        assert!(super::headers(Vec::new(), &counts, str::to_owned).is_empty());
    }

    #[test]
    fn group_header_serializes_key_label_and_count() {
        let header = GroupHeader::new("3", "Hardware / Fasteners", 12);

        assert_eq!(
            serde_json::to_value(&header).unwrap(),
            serde_json::json!({ "key": "3", "label": "Hardware / Fasteners", "count": 12 })
        );
    }
}
