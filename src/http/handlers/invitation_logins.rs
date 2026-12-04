use laravel::auth::Authenticated;
use laravel::prelude::*;

use crate::http::handlers::invitations;
use crate::models::{Invitation, User};

/// "Log in to accept" on an invitation for an existing account. A guest is sent to the login
/// page, which brings them back here afterwards (`Redirect::intended`); a logged-in user goes
/// on to the invitation.
pub async fn show(_user: Authenticated<User>, invitation: Invitation) -> laravel::Result<Redirect> {
    Ok(Redirect::to(invitations::link(&invitation)?))
}
