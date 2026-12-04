//! One set of listeners per audited model. They run inside the transaction (`at_dispatch`), so
//! an entry is written, or collected by `audit::transaction`, together with the change itself.

use laravel::event::{Event, listener};
use laravel::model::{Created, Deleted, Updated};

use crate::audit;
use crate::models::{Company, Group, Invitation};

#[listener(at_dispatch)]
pub async fn group_created(event: Event<Created<Group>>) -> laravel::Result<()> {
    audit::created(&event.model).await
}

#[listener(at_dispatch)]
pub async fn group_updated(event: Event<Updated<Group>>) -> laravel::Result<()> {
    audit::updated(&event.model, &event.changes).await
}

#[listener(at_dispatch)]
pub async fn group_deleted(event: Event<Deleted<Group>>) -> laravel::Result<()> {
    audit::deleted(&event.model).await
}

#[listener(at_dispatch)]
pub async fn invitation_created(event: Event<Created<Invitation>>) -> laravel::Result<()> {
    audit::created(&event.model).await
}

#[listener(at_dispatch)]
pub async fn invitation_updated(event: Event<Updated<Invitation>>) -> laravel::Result<()> {
    audit::updated(&event.model, &event.changes).await
}

#[listener(at_dispatch)]
pub async fn invitation_deleted(event: Event<Deleted<Invitation>>) -> laravel::Result<()> {
    audit::deleted(&event.model).await
}

#[listener(at_dispatch)]
pub async fn company_created(event: Event<Created<Company>>) -> laravel::Result<()> {
    audit::created(&event.model).await
}

#[listener(at_dispatch)]
pub async fn company_updated(event: Event<Updated<Company>>) -> laravel::Result<()> {
    audit::updated(&event.model, &event.changes).await
}

#[listener(at_dispatch)]
pub async fn company_deleted(event: Event<Deleted<Company>>) -> laravel::Result<()> {
    audit::deleted(&event.model).await
}
