//! Shared pieces of the list pages: the page size, the search length, the Group by headers, the
//! Product filter's chip and a record page's place in its list.

use std::collections::HashMap;
use std::fmt::Display;

use laravel::db;
use serde::Serialize;

use crate::export::MAX_ROWS;
use crate::models::Product;
use crate::purchasing::product_label;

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

/// A filter's chosen value with its label, so its chip names it (`FilterOption` in `types/list.ts`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FilterOption {
    pub value: String,
    pub label: String,
}

/// The chip of a list's Product filter (`?product=`): any product of the shared catalog as
/// "[SKU] Name", archived and hidden-here ones too, or `#id` for an id that doesn't exist. Moves,
/// Purchase orders and Receipts send it as `productFilter`, and their exports' filter text uses its
/// label.
pub async fn product_filter(product: Option<i64>) -> laravel::Result<Option<FilterOption>> {
    let Some(id) = product else { return Ok(None) };
    let product = Product::query().filter(Product::id.eq(id)).first().await?;
    Ok(Some(FilterOption {
        value: id.to_string(),
        label: product.map_or_else(
            || format!("#{id}"),
            |product| product_label(&product.sku, &product.name),
        ),
    }))
}

/// A record's place in the list it was opened from, for the record page's previous/next arrows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Neighbours {
    /// 1 for the first record of the list.
    pub position: usize,
    pub total: usize,
    pub previous_id: Option<i64>,
    pub next_id: Option<i64>,
    /// The list page holding the record, for the breadcrumb back to the list.
    pub page: usize,
}

/// Where `id` sits in `ids` (a list's ids in page order), with `per_page` rows per page.
///
/// None when the record isn't in the list (archived or hidden since it was opened), or when the
/// list has more than [`MAX_ROWS`] rows: callers fetch one id more than that to know. No
/// wrap-around: the first record has no previous, the last no next.
pub fn neighbours(ids: &[i64], id: i64, per_page: u64) -> Option<Neighbours> {
    if ids.len() > MAX_ROWS {
        return None;
    }
    let index = ids.iter().position(|&candidate| candidate == id)?;
    let per_page = usize::try_from(per_page.max(1)).unwrap_or(usize::MAX);
    Some(Neighbours {
        position: index + 1,
        total: ids.len(),
        previous_id: index.checked_sub(1).map(|before| ids[before]),
        next_id: ids.get(index + 1).copied(),
        page: index / per_page + 1,
    })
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

    #[test]
    fn neighbours_give_the_position_the_ids_around_and_the_page() {
        let ids = [7, 3, 9, 4];

        assert_eq!(
            neighbours(&ids, 9, 2),
            Some(Neighbours {
                position: 3,
                total: 4,
                previous_id: Some(3),
                next_id: Some(4),
                page: 2,
            })
        );
    }

    #[test]
    fn neighbours_do_not_wrap_around_the_ends() {
        let ids = [7, 3, 9];

        let first = neighbours(&ids, 7, 50).unwrap();
        assert_eq!((first.previous_id, first.next_id, first.page), (None, Some(3), 1));
        let last = neighbours(&ids, 9, 50).unwrap();
        assert_eq!((last.previous_id, last.next_id, last.position), (Some(3), None, 3));
        let alone = neighbours(&[5], 5, 50).unwrap();
        assert_eq!((alone.previous_id, alone.next_id, alone.total), (None, None, 1));
    }

    #[test]
    fn neighbours_put_the_26th_record_on_page_2_of_25() {
        let ids: Vec<i64> = (1..=60).collect();

        assert_eq!(neighbours(&ids, 25, 25).unwrap().page, 1);
        assert_eq!(neighbours(&ids, 26, 25).unwrap().page, 2);
        assert_eq!(neighbours(&ids, 51, 25).unwrap().page, 3);
        assert_eq!(neighbours(&ids, 51, 100).unwrap().page, 1);
    }

    #[test]
    fn neighbours_are_none_off_the_list_or_above_the_limit() {
        assert_eq!(neighbours(&[1, 2, 3], 4, 50), None);
        assert_eq!(neighbours(&[], 4, 50), None);

        let at_limit: Vec<i64> = (1..=MAX_ROWS as i64).collect();
        let last = neighbours(&at_limit, MAX_ROWS as i64, 50).unwrap();
        assert_eq!((last.position, last.total, last.page), (10_000, 10_000, 200));

        let over: Vec<i64> = (1..=MAX_ROWS as i64 + 1).collect();
        assert_eq!(neighbours(&over, 1, 50), None);
    }

    #[test]
    fn neighbours_serialize_in_camel_case() {
        assert_eq!(
            serde_json::to_value(neighbours(&[7, 3], 3, 50).unwrap()).unwrap(),
            serde_json::json!({ "position": 2, "total": 2, "previousId": 7, "nextId": null, "page": 1 })
        );
    }
}
