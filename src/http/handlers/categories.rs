use std::collections::{BTreeMap, HashMap};

use laravel::auth::Authenticated;
use laravel::db::{self, col};
use laravel::inertia::{self, Page, props};
use laravel::model::{create, update};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::access::Permission;
use crate::audit;
use crate::models::{Category, Company, CompanyPolicy, Product, User};
use crate::unique::explain_unique_violation;

#[laravel::input]
#[validate(authenticated)]
pub struct CategoryForm {
    #[validate(
        required,
        max_length(100),
        regex(r"\A[^/]*\z").message("The name can't contain \"/\": it separates the levels of a path.")
    )]
    name: String,
    #[validate(exists(Category::id))]
    parent_id: Option<i64>,
}

#[laravel::query]
#[derive(Serialize)]
pub struct CategoryFilters {
    #[validate(max_length(100))]
    search: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CategoryRow {
    id: i64,
    name: String,
    path: String,
    product_count: i64,
    child_count: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CategoryDetail {
    id: i64,
    name: String,
    path: String,
    parent_id: Option<i64>,
    product_count: i64,
    child_count: i64,
}

#[derive(Serialize)]
struct CategoryOption {
    value: String,
    label: String,
}

pub async fn index(
    user: Authenticated<User>,
    company: Company,
    Query(filters): Query<CategoryFilters>,
) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CategoriesView))
        .await?;

    // Paths are built in Rust, so search and order happen here and the query keeps that order...
    let paths = Category::category_paths().await?;
    let ids = ordered_ids(&paths, filters.search.as_deref());
    let page = Category::query()
        .filter(Category::id.is_in(ids.clone()))
        // `db::raw!` refuses an empty list, and with no match there's nothing to order...
        .when(!ids.is_empty(), |q| {
            q.order_by(db::raw!("array_position(array[{...ids}]::bigint[], id)"))
        })
        .simple_paginate(50)
        .await?
        .appends(&filters)
        .with_path(format!("/{}/categories", company.code));

    let page_ids: Vec<i64> = page.items().iter().map(|category| category.id).collect();
    let product_counts = product_counts(&page_ids).await?;
    let child_counts = child_counts(&page_ids).await?;
    let categories = page.map(|category| CategoryRow {
        path: paths.get(&category.id).cloned().unwrap_or_default(),
        product_count: product_counts.get(&category.id).copied().unwrap_or(0),
        child_count: child_counts.get(&category.id).copied().unwrap_or(0),
        id: category.id,
        name: category.name,
    });

    Ok(inertia::render(
        "categories/Index",
        props! {
            "company" => company,
            "categories" => categories,
            "filters" => filters,
        },
    ))
}

pub async fn create(user: Authenticated<User>, company: Company) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CategoriesCreate))
        .await?;

    let paths = Category::category_paths().await?;

    Ok(inertia::render(
        "categories/Form",
        props! {
            "company" => company,
            "category" => None::<CategoryDetail>,
            "parents" => parent_options(&paths, &[]),
        },
    ))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    Valid(form): Valid<CategoryForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CategoriesCreate))
        .await?;
    ensure_unique_name(&form, None).await?;

    let saved = audit::transaction(async || {
        create!(Category {
            parent_id: form.parent_id,
            name: &form.name,
        })
        .await
    })
    .await;
    let category = explain_unique_violation(saved, async || ensure_unique_name(&form, None).await).await?;

    inertia::flash("toast", format!("Category {} created.", category.name))?;

    Ok(Redirect::to(format!("/{}/categories/{}", company.code, category.id)))
}

pub async fn edit(user: Authenticated<User>, company: Company, category: Category) -> laravel::Result<Page> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CategoriesView))
        .await?;

    let paths = Category::category_paths().await?;
    let subtree = Category::descendant_ids(category.id).await?;
    let detail = CategoryDetail {
        id: category.id,
        name: category.name.clone(),
        path: paths.get(&category.id).cloned().unwrap_or_default(),
        parent_id: category.parent_id,
        product_count: product_counts(&[category.id])
            .await?
            .get(&category.id)
            .copied()
            .unwrap_or(0),
        child_count: child_counts(&[category.id])
            .await?
            .get(&category.id)
            .copied()
            .unwrap_or(0),
    };
    let (company_id, category_id) = (company.id, category.id);

    Ok(inertia::render(
        "categories/Form",
        props! {
            "history" => inertia::defer(async move || audit::history(company_id, "category", category_id).await).rescue(),
            "company" => company,
            "category" => Some(detail),
            "parents" => parent_options(&paths, &subtree),
        },
    ))
}

pub async fn update(
    user: Authenticated<User>,
    company: Company,
    category: Category,
    Valid(form): Valid<CategoryForm>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CategoriesEdit))
        .await?;
    if let Some(parent_id) = form.parent_id
        && Category::descendant_ids(category.id).await?.contains(&parent_id)
    {
        invalid!(parent_id => "A category can't move under itself or one of its subcategories.");
    }
    let category_id = category.id;
    ensure_unique_name(&form, Some(category_id)).await?;

    let saved = audit::transaction(async || {
        let mut category = category;
        update!(category {
            parent_id: form.parent_id,
            name: &form.name,
        })
        .await?;
        Ok(category)
    })
    .await;
    let category = explain_unique_violation(saved, async || ensure_unique_name(&form, Some(category_id)).await).await?;

    inertia::flash("toast", format!("Category {} saved.", category.name))?;

    Ok(Redirect::back())
}

pub async fn destroy(user: Authenticated<User>, company: Company, category: Category) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CategoriesDelete))
        .await?;
    if Category::query()
        .filter(Category::parent_id.eq(category.id))
        .exists()
        .await?
    {
        invalid!(category => "This category has subcategories. Move or delete them first.");
    }
    if Product::query()
        .filter(Product::category_id.eq(category.id))
        .exists()
        .await?
    {
        invalid!(category => "Products use this category. Move them to another category first.");
    }

    let name = category.name.clone();
    audit::transaction(async || category.delete().await).await?;

    inertia::flash("toast", format!("Category {name} deleted."))?;

    Ok(Redirect::to(format!("/{}/categories", company.code)))
}

/// The ids of the categories whose path contains `search`, ordered like a tree: by path segments.
fn ordered_ids(paths: &BTreeMap<i64, String>, search: Option<&str>) -> Vec<i64> {
    let search = search.map(str::to_lowercase);
    let mut matching: Vec<(i64, Vec<String>)> = paths
        .iter()
        .filter(|(_, path)| search.as_ref().is_none_or(|term| path.to_lowercase().contains(term)))
        .map(|(id, path)| (*id, path.to_lowercase().split(" / ").map(str::to_owned).collect()))
        .collect();
    matching.sort_by(|(a_id, a), (b_id, b)| a.cmp(b).then(a_id.cmp(b_id)));
    matching.into_iter().map(|(id, _)| id).collect()
}

/// Every category as a parent choice, leaving out `excluded` (a category and its subcategories).
fn parent_options(paths: &BTreeMap<i64, String>, excluded: &[i64]) -> Vec<CategoryOption> {
    ordered_ids(paths, None)
        .into_iter()
        .filter(|id| !excluded.contains(id))
        .map(|id| CategoryOption {
            value: id.to_string(),
            label: paths[&id].clone(),
        })
        .collect()
}

async fn product_counts(category_ids: &[i64]) -> laravel::Result<HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = db::table("products")
        .select(("category_id", col("*").count()))
        .filter(col("category_id").is_in(category_ids.to_vec()))
        .group_by(["category_id"])
        .get()
        .await?;
    Ok(rows.into_iter().collect())
}

async fn child_counts(category_ids: &[i64]) -> laravel::Result<HashMap<i64, i64>> {
    let rows: Vec<(i64, i64)> = db::table("categories")
        .select(("parent_id", col("*").count()))
        .filter(col("parent_id").is_in(category_ids.to_vec()))
        .group_by(["parent_id"])
        .get()
        .await?;
    Ok(rows.into_iter().collect())
}

/// Names are unique under the same parent, ignoring case; the unique index is the last guard.
async fn ensure_unique_name(form: &CategoryForm, except: Option<i64>) -> laravel::Result<()> {
    let name = form.name.as_str();
    let parent = match form.parent_id {
        Some(parent_id) => Category::parent_id.eq(parent_id),
        None => Category::parent_id.is_null(),
    };
    let taken = Category::query()
        .filter(parent & db::raw!("lower(name) = lower({name})"))
        .filter(Category::id.ne(except.unwrap_or(0)))
        .exists()
        .await?;
    if taken {
        invalid!(name => "Another category under the same parent already has this name.");
    }
    Ok(())
}
