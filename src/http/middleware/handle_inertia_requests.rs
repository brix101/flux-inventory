use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::access;
use crate::models::{Company, User};

pub struct HandleInertiaRequests;

#[derive(Serialize)]
struct SharedUser {
    id: i64,
    name: String,
    email: String,
    is_super_admin: bool,
}

#[derive(Serialize)]
struct SharedApp {
    version: &'static str,
}

#[derive(Serialize)]
struct SharedCompany {
    id: i64,
    name: String,
    code: String,
    currency: String,
    timezone: String,
}

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let user: Option<User> = request.user().await?;
        let companies: Vec<SharedCompany> = match &user {
            Some(user) => visible_companies(user)
                .await?
                .into_iter()
                .map(|company| SharedCompany {
                    id: company.id,
                    name: company.name,
                    code: company.code,
                    currency: company.currency,
                    timezone: company.timezone,
                })
                .collect(),
            None => Vec::new(),
        };
        let code_in_path = request.path().split('/').nth(1).unwrap_or_default();
        let current_company_id = companies
            .iter()
            .find(|company| company.code == code_in_path)
            .map(|company| company.id);
        let permissions = match (&user, current_company_id) {
            (Some(user), Some(company_id)) => access::effective_names(user, company_id).await?,
            _ => Vec::new(),
        };

        Ok(props! {
            name => laravel::config().app.name.clone(),
            app => SharedApp {
                version: env!("CARGO_PKG_VERSION"),
            },
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
            auth => props! {
                user => user.map(|user| SharedUser {
                    id: user.id,
                    name: user.name,
                    email: user.email,
                    is_super_admin: user.is_super_admin,
                }),
                permissions => permissions,
            },
            companies => companies,
            currentCompanyId => current_company_id,
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }
}

async fn visible_companies(user: &User) -> laravel::Result<Vec<Company>> {
    let active = Company::is_active.eq(true);

    if user.is_super_admin {
        return Company::query().filter(active).order_by(Company::name).get().await;
    }

    user.companies()
        .query()
        .filter(active)
        .order_by(Company::name)
        .get()
        .await
}
