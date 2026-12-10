use laravel::auth::Authenticated;
use laravel::prelude::*;
use serde::Serialize;

use crate::models::User;
use crate::notifications;

#[derive(Serialize)]
struct UnreadCount {
    count: u64,
}

/// The bell's unread count across every active company the user belongs to, which the bell asks
/// for every minute while the tab is visible. Never cached: it changes with every mention.
pub async fn show(user: Authenticated<User>) -> laravel::Result<Response> {
    let count = notifications::unread_count(&user).await?;

    Ok(Json(UnreadCount { count }).with_header("cache-control", "private, no-store"))
}
