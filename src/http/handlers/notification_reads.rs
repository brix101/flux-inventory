use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::http::handlers::notifications::NotificationParams;
use crate::models::User;
use crate::notifications;

/// Mark read: one of the user's own notifications, from any of their companies' pages.
pub async fn store(user: Authenticated<User>, Params(params): Params<NotificationParams>) -> laravel::Result<Redirect> {
    let mut notification = notifications::find_visible(&user, params.notification).await?;
    notifications::mark_read(&mut notification).await?;

    Ok(Redirect::back())
}
