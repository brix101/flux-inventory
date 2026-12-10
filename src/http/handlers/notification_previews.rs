use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::{Notification, User};
use crate::notifications;

/// How many lines the bell opens with; See all lists the rest.
const LATEST: u64 = 20;

/// The bell's latest lines from every company, newest first, read or not. Each names its record
/// only when the user may still view it there (`notifications::lines`).
pub async fn index(user: Authenticated<User>) -> laravel::Result<Response> {
    let latest = notifications::visible_to(&user)
        .order_by(Notification::id.desc())
        .limit(LATEST)
        .get()
        .await?;
    let lines = notifications::lines(&user, latest).await?;

    Ok(Json(lines).with_header("cache-control", "private, no-store"))
}
