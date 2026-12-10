use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::models::User;
use crate::notifications;

/// Mark all read: every company's, matching the bell's count.
pub async fn store(user: Authenticated<User>) -> laravel::Result<Redirect> {
    notifications::mark_all_read(&user).await?;

    Ok(Redirect::back())
}
