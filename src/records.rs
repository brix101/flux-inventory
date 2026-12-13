//! The records notes and notifications point at, by type and id: how to find one, its label, its
//! page in a company and who may view it there. Products and contacts are shared; documents
//! (purchase orders and requisitions now, quotations later) belong to one company and are only
//! found there.

use laravel::prelude::*;
use serde::{Deserialize, Serialize};

use crate::access::{self, Grants, Permission};
use crate::models::{Company, Partner, Product, PurchaseOrder, Requisition, User};

/// A record type notes and notifications name, stored by its key (`product`, `partner`): the same
/// keys as the audit log's record types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum RecordType {
    Product,
    Partner,
    PurchaseOrder,
    Requisition,
}

impl RecordType {
    pub const ALL: [RecordType; 4] = [
        RecordType::Product,
        RecordType::Partner,
        RecordType::PurchaseOrder,
        RecordType::Requisition,
    ];

    pub fn key(self) -> &'static str {
        match self {
            RecordType::Product => "product",
            RecordType::Partner => Partner::RECORD_TYPE,
            RecordType::PurchaseOrder => PurchaseOrder::RECORD_TYPE,
            RecordType::Requisition => Requisition::RECORD_TYPE,
        }
    }

    pub fn from_key(key: &str) -> Option<RecordType> {
        RecordType::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// What a line says when the reader may no longer see the record: "a product in Alpha".
    pub fn noun(self) -> &'static str {
        match self {
            RecordType::Product => "product",
            RecordType::Partner => "contact",
            RecordType::PurchaseOrder => "purchase order",
            RecordType::Requisition => "requisition",
        }
    }
}

/// One record a note or notification points at, found through the registry. (Not
/// `audit::Record`, which describes a record for its history.)
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant, reason = "one or two per request, never in a collection")]
pub enum Target {
    Product(Product),
    Partner(Partner),
    PurchaseOrder(PurchaseOrder),
    Requisition(Requisition),
}

impl Target {
    pub async fn find(record_type: RecordType, id: i64) -> laravel::Result<Option<Target>> {
        Ok(match record_type {
            RecordType::Product => Product::find(id).await?.map(Target::Product),
            RecordType::Partner => Partner::find(id).await?.map(Target::Partner),
            RecordType::PurchaseOrder => PurchaseOrder::find(id).await?.map(Target::PurchaseOrder),
            RecordType::Requisition => Requisition::find(id).await?.map(Target::Requisition),
        })
    }

    /// The record a request names by type key and id: 404 for an unknown type or id.
    pub async fn find_or_404(type_key: &str, id: i64) -> laravel::Result<Target> {
        let record_type = RecordType::from_key(type_key).ok_or_else(|| laravel::abort(404))?;
        Target::find(record_type, id).await?.ok_or_else(|| laravel::abort(404))
    }

    pub fn record_type(&self) -> RecordType {
        match self {
            Target::Product(_) => RecordType::Product,
            Target::Partner(_) => RecordType::Partner,
            Target::PurchaseOrder(_) => RecordType::PurchaseOrder,
            Target::Requisition(_) => RecordType::Requisition,
        }
    }

    pub fn id(&self) -> i64 {
        match self {
            Target::Product(product) => product.id,
            Target::Partner(partner) => partner.id,
            Target::PurchaseOrder(order) => order.id,
            Target::Requisition(requisition) => requisition.id,
        }
    }

    /// The name a notification shows: "Hex bolt M8", "Acme Supply", "PO2600012", "REQ2600003".
    pub fn label(&self) -> &str {
        match self {
            Target::Product(product) => &product.name,
            Target::Partner(partner) => &partner.name,
            Target::PurchaseOrder(order) => &order.number,
            Target::Requisition(requisition) => &requisition.number,
        }
    }

    /// The company a document belongs to; none for shared records (products, contacts).
    pub fn company_id(&self) -> Option<i64> {
        match self {
            Target::Product(_) | Target::Partner(_) => None,
            Target::PurchaseOrder(order) => Some(order.company_id),
            Target::Requisition(requisition) => Some(requisition.company_id),
        }
    }

    /// Whether the record can be seen from `company` at all: a shared record anywhere, a
    /// document only in its own company.
    fn belongs_in(&self, company: &Company) -> bool {
        self.company_id().is_none_or(|id| id == company.id)
    }

    /// The record's page in `company`, which checks permission again.
    pub fn url(&self, company: &Company) -> String {
        url(company, self.record_type(), self.id())
    }

    /// Whether `user` may view the record in `company`: a product with `products:view`, a contact
    /// by role ([`Partner::can_view`]), a purchase order only in its own company with
    /// `purchase-orders:view`, a requisition only in its own company with `requisitions:view`.
    /// [`viewers`] decides the same way for many users at once.
    pub async fn can_view(&self, user: &User, company: &Company) -> laravel::Result<bool> {
        match self {
            Target::Product(_) => access::allows(user, company, Permission::ProductsView).await,
            Target::Partner(partner) => partner.can_view(user, company).await,
            Target::PurchaseOrder(_) | Target::Requisition(_) if !self.belongs_in(company) => Ok(false),
            Target::PurchaseOrder(_) => access::allows(user, company, Permission::PurchaseOrdersView).await,
            Target::Requisition(_) => access::allows(user, company, Permission::RequisitionsView).await,
        }
    }

    /// [`Target::can_view`] from the permissions in the database now ([`access::fresh_grants`]),
    /// not the request's cached ones: for a re-check under the record's lock, where access may
    /// have changed since the request (or a test's run) first read it.
    pub async fn can_view_fresh(&self, user: &User, company: &Company) -> laravel::Result<bool> {
        if !self.belongs_in(company) {
            return Ok(false);
        }
        if user.is_super_admin {
            return Ok(true);
        }
        let grants = access::fresh_grants(company.id, user.id).await?;
        Ok(self.viewable_with(|permission| grants.allows(permission)))
    }

    /// Refuses a user who may not view the record in `company`: 404 for another company's
    /// document (its existence stays hidden), 403 otherwise.
    pub async fn ensure_can_view(&self, user: &User, company: &Company) -> laravel::Result<()> {
        laravel::abort_unless(self.belongs_in(company), 404)?;
        laravel::abort_unless(self.can_view(user, company).await?, 403)
    }

    /// Whether `user` may attach files to the record in `company`, and remove them (decided
    /// 2026-12-12): someone who may view it ([`Target::can_view`]) and holds its edit permission:
    /// a product `products:edit`, a contact the edit permission of a role it has
    /// (`customers:edit`, `suppliers:edit`), a purchase order in its own company
    /// `purchase-orders:edit`, a requisition in its own company `requisitions:edit`, in any state.
    /// Super admins may.
    pub async fn can_attach(&self, user: &User, company: &Company) -> laravel::Result<bool> {
        if !self.belongs_in(company) {
            return Ok(false);
        }
        if user.is_super_admin {
            return Ok(true);
        }
        if !self.can_view(user, company).await? {
            return Ok(false);
        }
        let grants = access::grants(company.id, user.id).await?;
        Ok(self.attachable_with(|permission| grants.allows(permission)))
    }

    /// [`Target::can_attach`] from the permissions in the database now ([`access::fresh_grants`]):
    /// for a re-check under a lock (Remove), where access may have changed since the request
    /// first read it.
    pub async fn can_attach_fresh(&self, user: &User, company: &Company) -> laravel::Result<bool> {
        if !self.can_view_fresh(user, company).await? {
            return Ok(false);
        }
        if user.is_super_admin {
            return Ok(true);
        }
        let grants = access::fresh_grants(company.id, user.id).await?;
        Ok(self.attachable_with(|permission| grants.allows(permission)))
    }

    /// Refuses a user who may not attach files to the record in `company`: 404 for another
    /// company's document, 403 otherwise.
    pub async fn ensure_can_attach(&self, user: &User, company: &Company) -> laravel::Result<()> {
        laravel::abort_unless(self.belongs_in(company), 404)?;
        laravel::abort_unless(self.can_attach(user, company).await?, 403)
    }

    /// The edit permission [`Target::can_attach`] asks of someone who may view the record.
    fn attachable_with(&self, allows: impl Fn(Permission) -> bool) -> bool {
        match self {
            Target::Product(_) => allows(Permission::ProductsEdit),
            Target::Partner(partner) => partner.roles().into_iter().any(|role| allows(role.edit_permission())),
            Target::PurchaseOrder(_) => allows(Permission::PurchaseOrdersEdit),
            Target::Requisition(_) => allows(Permission::RequisitionsEdit),
        }
    }

    /// [`Target::can_view`] for someone holding these permissions.
    fn viewable_with(&self, allows: impl Fn(Permission) -> bool) -> bool {
        match self {
            Target::Product(_) => allows(Permission::ProductsView),
            Target::Partner(partner) => partner.roles().into_iter().any(|role| allows(role.view_permission())),
            Target::PurchaseOrder(_) => allows(Permission::PurchaseOrdersView),
            Target::Requisition(_) => allows(Permission::RequisitionsView),
        }
    }
}

/// A record's page in `company`, for a record that may be gone or hidden from the reader.
pub fn url(company: &Company, record_type: RecordType, id: i64) -> String {
    match record_type {
        RecordType::Product => format!("/{}/products/{id}", company.code),
        RecordType::Partner => format!("/{}/contacts/{id}", company.code),
        RecordType::PurchaseOrder => format!("/{}/purchase-orders/{id}", company.code),
        RecordType::Requisition => format!("/{}/requisitions/{id}", company.code),
    }
}

/// The company's members who may view the record there, by name: who the `@` and Ask to check
/// pickers offer. Super admins count only when they are members. A fixed number of queries,
/// whatever the company's size.
pub async fn viewers(company: &Company, target: &Target) -> laravel::Result<Vec<User>> {
    if !target.belongs_in(company) {
        return Ok(Vec::new());
    }
    let members = company
        .users()
        .query()
        .order_by(User::name)
        .order_by(User::id)
        .get()
        .await?;
    let grants = access::grants_by_user(company.id).await?;
    let none = Grants::default();

    Ok(members
        .into_iter()
        .filter(|member| {
            let held = grants.get(&member.id).unwrap_or(&none);
            target.viewable_with(|permission| member.is_super_admin || held.allows(permission))
        })
        .collect())
}

/// Those of `ids` who are among [`viewers`], checked one by one: for a note's few mentions or the
/// person asked to check. Unknown ids and non-members are left out.
pub async fn viewers_among(company: &Company, target: &Target, ids: &[i64]) -> laravel::Result<Vec<User>> {
    let mut viewers = Vec::with_capacity(ids.len());
    for member in members_among(company, ids).await? {
        if target.can_view(&member, company).await? {
            viewers.push(member);
        }
    }
    Ok(viewers)
}

/// [`viewers_among`] with each one's permissions read now ([`Target::can_view_fresh`]): for a
/// re-check under the record's lock.
pub async fn fresh_viewers_among(company: &Company, target: &Target, ids: &[i64]) -> laravel::Result<Vec<User>> {
    let mut viewers = Vec::with_capacity(ids.len());
    for member in members_among(company, ids).await? {
        if target.can_view_fresh(&member, company).await? {
            viewers.push(member);
        }
    }
    Ok(viewers)
}

async fn members_among(company: &Company, ids: &[i64]) -> laravel::Result<Vec<User>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    company.users().query().filter(User::id.is_in(ids.to_vec())).get().await
}
