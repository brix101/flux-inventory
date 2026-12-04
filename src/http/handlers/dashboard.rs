use laravel::inertia::{self, Page, props};

use crate::models::Company;

pub async fn show(company: Company) -> Page {
    inertia::render("Dashboard", props! { "company" => company })
}
