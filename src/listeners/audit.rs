//! The audited models. Each line registers the model's create, update and delete listeners,
//! which run inside the transaction (`at_dispatch`) so the entry is saved with the change.

use laravel::event::Dispatcher;

use crate::audit;
use crate::models::{Company, Group, Invitation};

pub fn register(events: &mut Dispatcher) {
    audit::listen::<Company>(events);
    audit::listen::<Group>(events);
    audit::listen::<Invitation>(events);
}
