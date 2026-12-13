//! The audited models. Each line registers the model's create, update and delete listeners,
//! which run inside the transaction (`at_dispatch`) so the entry is saved with the change.

use laravel::event::Dispatcher;

use crate::audit;
use crate::models::{
    Category, Company, CompanyPartner, CompanyProduct, Group, Invitation, Location, Partner, Pricelist, PricelistItem,
    Product, PurchaseOrder, PurchaseOrderLine, Requisition, RequisitionLine, StockMove, SupplierPrice, Tax, Unit,
    Warehouse,
};

pub fn register(events: &mut Dispatcher) {
    audit::listen::<Company>(events);
    audit::listen::<Group>(events);
    audit::listen::<Invitation>(events);
    audit::listen::<Product>(events);
    audit::listen::<CompanyProduct>(events);
    audit::listen::<Category>(events);
    audit::listen::<Unit>(events);
    audit::listen::<Warehouse>(events);
    audit::listen::<Location>(events);
    audit::listen::<StockMove>(events);
    audit::listen::<Partner>(events);
    audit::listen::<CompanyPartner>(events);
    audit::listen::<SupplierPrice>(events);
    audit::listen::<PurchaseOrder>(events);
    audit::listen::<PurchaseOrderLine>(events);
    audit::listen::<Requisition>(events);
    audit::listen::<RequisitionLine>(events);
    audit::listen::<Pricelist>(events);
    audit::listen::<PricelistItem>(events);
    audit::listen::<Tax>(events);
}
