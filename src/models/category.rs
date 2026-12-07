use std::collections::BTreeMap;

use laravel::db::Value;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use crate::audit::{Audited, Format, Record, current_company_id};

/// A product category, shared by every company. Categories nest to any depth and show as a
/// path ("Hardware / Fasteners").
#[model]
pub struct Category {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub name: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub parent: BelongsTo<Option<Category>>,
}

impl Category {
    /// Every category's path, by id ("Hardware / Fasteners").
    pub async fn category_paths() -> laravel::Result<BTreeMap<i64, String>> {
        Ok(Category::paths(&Category::query().get().await?))
    }

    /// The paths of `categories`, by id. Pass every category: a path stops at a missing parent.
    pub fn paths(categories: &[Category]) -> BTreeMap<i64, String> {
        let parents: BTreeMap<i64, (Option<i64>, &str)> = categories
            .iter()
            .map(|category| (category.id, (category.parent_id, category.name.as_str())))
            .collect();

        categories
            .iter()
            .map(|category| (category.id, path_of(category.id, &parents)))
            .collect()
    }

    /// The ids in `paths` whose path contains `search` (any letter case), ordered like a tree:
    /// by path segments, so a parent comes right before its children.
    pub fn tree_order(paths: &BTreeMap<i64, String>, search: Option<&str>) -> Vec<i64> {
        let search = search.map(str::to_lowercase);
        let mut matching: Vec<(i64, Vec<String>)> = paths
            .iter()
            .filter(|(_, path)| search.as_ref().is_none_or(|term| path.to_lowercase().contains(term)))
            .map(|(id, path)| (*id, path.to_lowercase().split(" / ").map(str::to_owned).collect()))
            .collect();
        matching.sort_by(|(a_id, a), (b_id, b)| a.cmp(b).then(a_id.cmp(b_id)));
        matching.into_iter().map(|(id, _)| id).collect()
    }

    /// The category and every category under it, at any depth.
    pub async fn descendant_ids(id: i64) -> laravel::Result<Vec<i64>> {
        Ok(Category::descendants(&Category::query().get().await?, id))
    }

    /// The category and every category under it in `categories`, at any depth.
    pub fn descendants(categories: &[Category], id: i64) -> Vec<i64> {
        let mut ids = vec![id];
        let mut next = 0;
        while next < ids.len() {
            let parent = ids[next];
            ids.extend(
                categories
                    .iter()
                    .filter(|category| category.parent_id == Some(parent) && !ids.contains(&category.id))
                    .map(|category| category.id)
                    .collect::<Vec<_>>(),
            );
            next += 1;
        }
        ids
    }
}

/// Walks up to the root. The seen list stops a loop, which the handlers never allow anyway.
fn path_of(id: i64, parents: &BTreeMap<i64, (Option<i64>, &str)>) -> String {
    let mut names = Vec::new();
    let mut seen = Vec::new();
    let mut current = Some(id);
    while let Some(id) = current {
        if seen.contains(&id) {
            break;
        }
        seen.push(id);
        let Some((parent, name)) = parents.get(&id) else {
            break;
        };
        names.push(*name);
        current = *parent;
    }
    names.reverse();
    names.join(" / ")
}

impl Audited for Category {
    const TRACKED: &'static [(&'static str, &'static str)] = &[("name", "Name"), ("parent_id", "Parent")];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("category", self.id, &self.name, current_company_id()))
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        match column {
            "parent_id" => category_path(value, format).await,
            _ => Ok(format.readable(value)),
        }
    }
}

/// A `category_id`-style value shown as the category's path.
pub async fn category_path(value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
    let Some(id) = format.readable(value).and_then(|id| id.parse::<i64>().ok()) else {
        return Ok(None);
    };
    Ok(Some(
        Category::category_paths()
            .await?
            .remove(&id)
            .unwrap_or_else(|| format!("#{id}")),
    ))
}

#[factory(Category)]
pub struct CategoryFactory;

impl CategoryFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Category> {
        create!(Category {
            name: format!("{} {}", fake.word(), fake.unique().number(1..=1_000_000)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_order_puts_children_right_after_their_parent_and_filters_by_path() {
        let paths = BTreeMap::from([
            (1, "Hardware".to_owned()),
            (2, "Hardware-Tools".to_owned()),
            (3, "Hardware / Fasteners".to_owned()),
            (4, "Electrical".to_owned()),
        ]);

        assert_eq!(Category::tree_order(&paths, None), [4, 1, 3, 2]);
        assert_eq!(Category::tree_order(&paths, Some("FAST")), [3]);
        assert!(Category::tree_order(&paths, Some("paint")).is_empty());
    }
}
