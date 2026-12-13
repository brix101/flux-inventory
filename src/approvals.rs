//! Approvals (Sprint 14), shared by every document that waits on one: purchase orders now,
//! requisitions (Sprint 16) and quotations later. It decides who may approve a document, and
//! writes requests and decisions under the document's row lock (`lock_for_update`, its state
//! re-checked under it) inside `audit::transaction`, with their history entries and notifications.
//!
//! One approver is enough; no chains. Someone may approve a document when they may view it, hold
//! the kind's approve permission with a limit covering the amount (POs: the highest limit among
//! their groups), and it isn't their own (they created it, requested it, or changed its lines since
//! its last approval), unless they hold the kind's approve-own permission. A super admin may approve anything, but is
//! never notified or offered as an approver: a request nobody in the company can decide waits.
//!
//! Each step also says what the page showed ([`Request::version`], the `seen` approval id), and is
//! refused when the document moved on since ("This purchase order changed since you opened it.
//! Reload."). That only guards against acting on a stale page; who may act is decided as above.

use std::sync::Arc;

use laravel::db::{self, Json};
use laravel::model::{create, update};
use laravel::numeric::Decimal;
use laravel::validation::invalid;
use serde::Serialize;

use crate::access::{self, ApprovalLimit, Grants, Permission};
use crate::audit::{self, Audited};
use crate::models::{
    Approval, ApprovalReason, ApprovalState, Company, Notification, NotificationData, NotificationKind, PoState,
    PurchaseOrder, PurchaseOrderLine, User,
};
use crate::records::{RecordType, Target};
use crate::{money, notes, notifications, purchasing};

/// The most characters a request's note or a refusal's reason may have.
pub const MAX_NOTE_CHARS: usize = 500;

/// Reason codes, with the text the requester reads ("Over your limit of 50,000.00").
pub const OVER_LIMIT: &str = "over_limit";
pub const OWN_DOCUMENT: &str = "own_document";
pub const NO_PERMISSION: &str = "no_permission";

/// Where an approver's limit comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// `purchase-orders:approve` with the highest `groups.po_approval_limit`.
    PurchaseOrder,
    /// The approve permission alone; no amount (requisitions).
    None,
}

/// The history events of each step, on the document's own entry.
#[derive(Clone, Copy, Debug)]
pub struct Events {
    pub requested: &'static str,
    /// Approved (at once or deciding a request); the document's own `audit_event` gives the same.
    pub approved: &'static str,
    pub refused: &'static str,
    pub withdrawn: &'static str,
}

/// What one kind of document needs from approvals.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub record_type: RecordType,
    /// "purchase order", "purchase orders": in reasons and messages.
    pub noun: &'static str,
    pub plural: &'static str,
    pub view: Permission,
    pub approve: Permission,
    pub approve_own: Permission,
    /// Asks for approval, and withdraws anyone's request (the requester may always withdraw).
    pub request: Permission,
    /// Refuses instead of `approve` (requisitions), with the same view and "own" rules; `None`:
    /// whoever may approve the open request may refuse it (POs).
    pub refuse: Option<Permission>,
    pub limit: Limit,
    /// Request notifications carry the amount ("Ana asked you to approve PO2600012 (₱75,000.00)").
    pub shows_amount: bool,
    pub events: Events,
}

/// Where a document stands, as approvals see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// May be asked for approval (or approved at once).
    Draft,
    /// Has an open request; read-only.
    Waiting,
    Approved,
    /// Anything else (received, cancelled): approvals don't touch it.
    Closed,
}

/// A document that waits on approvals. Implemented here for [`PurchaseOrder`]; requisitions and
/// quotations add their own impl.
pub trait Approvable: Audited + Clone + Send + Sync {
    const RULES: Rules;

    /// The company's document, locked `FOR UPDATE` until the transaction ends; 404 when it isn't
    /// this company's.
    fn locked(company: &Company, id: i64) -> impl Future<Output = laravel::Result<Self>> + Send;

    /// The company's document without a lock; 404 when it isn't this company's.
    fn find_in(company: &Company, id: i64) -> impl Future<Output = laravel::Result<Self>> + Send;

    fn document_id(&self) -> i64;
    fn company_id(&self) -> i64;
    /// Its number, as notifications name it ("PO2600012").
    fn number(&self) -> &str;
    fn creator_id(&self) -> Option<i64>;
    /// Everyone who changed what is approved (a PO's lines, prices or supplier) since its last
    /// approval: "own", like the creator. [`Approvable::mark_approved`] empties it.
    fn editor_ids(&self) -> &[i64];
    /// What a page showed of the document, to refuse Approve or Request approval taken on a stale
    /// page: changes whenever the document is saved.
    fn version(&self) -> String;
    fn approval_id(&self) -> Option<i64>;
    fn stage(&self) -> Stage;

    /// The amount checked against limits, recalculated from the stored lines (never a client's
    /// amount or a stale total). Call it under the lock.
    fn amount(&self) -> impl Future<Output = laravel::Result<Decimal>> + Send;

    /// Why the document can't go for approval yet ("Add a line first."), or `None` when it can.
    fn not_ready(&self) -> impl Future<Output = laravel::Result<Option<&'static str>>> + Send;

    fn mark_waiting(&mut self, approval: &Approval) -> impl Future<Output = laravel::Result<()>> + Send;
    fn mark_approved(&mut self, approval: &Approval) -> impl Future<Output = laravel::Result<()>> + Send;
    fn mark_draft(&mut self) -> impl Future<Output = laravel::Result<()>> + Send;

    /// The documents waiting on one of these approvals (never empty), and not `not_own_to`'s own
    /// (created by them, or with them among its editors) when given: the "Waiting for me" filter.
    fn waiting_on(approval_ids: Vec<i64>, not_own_to: Option<i64>) -> db::Condition;

    fn target(&self) -> Target;
}

impl Approvable for PurchaseOrder {
    const RULES: Rules = Rules {
        record_type: RecordType::PurchaseOrder,
        noun: PurchaseOrder::NOUN,
        plural: "purchase orders",
        view: Permission::PurchaseOrdersView,
        approve: Permission::PurchaseOrdersApprove,
        approve_own: Permission::PurchaseOrdersApproveOwn,
        request: Permission::PurchaseOrdersEdit,
        refuse: None,
        limit: Limit::PurchaseOrder,
        shows_amount: true,
        events: Events {
            requested: "po.approval_requested",
            approved: "po.approved",
            refused: "po.refused",
            withdrawn: "po.approval_withdrawn",
        },
    };

    async fn locked(company: &Company, id: i64) -> laravel::Result<Self> {
        PurchaseOrder::query()
            .filter(PurchaseOrder::id.eq(id) & PurchaseOrder::company_id.eq(company.id))
            .lock_for_update()
            .first()
            .await?
            .ok_or_else(|| laravel::abort(404))
    }

    async fn find_in(company: &Company, id: i64) -> laravel::Result<Self> {
        PurchaseOrder::query()
            .filter(PurchaseOrder::id.eq(id) & PurchaseOrder::company_id.eq(company.id))
            .first()
            .await?
            .ok_or_else(|| laravel::abort(404))
    }

    fn document_id(&self) -> i64 {
        self.id
    }

    fn company_id(&self) -> i64 {
        self.company_id
    }

    fn number(&self) -> &str {
        &self.number
    }

    fn creator_id(&self) -> Option<i64> {
        self.created_by
    }

    fn editor_ids(&self) -> &[i64] {
        &self.editor_ids.0
    }

    /// Every save writes `updated_at`, the lines' saves included (they update the totals).
    fn version(&self) -> String {
        self.updated_at.to_string()
    }

    fn approval_id(&self) -> Option<i64> {
        self.approval_id
    }

    fn stage(&self) -> Stage {
        match self.state {
            PoState::Draft => Stage::Draft,
            PoState::ToApprove => Stage::Waiting,
            PoState::Approved => Stage::Approved,
            PoState::PartiallyReceived | PoState::Received | PoState::Cancelled => Stage::Closed,
        }
    }

    /// The PO total from its lines (`purchasing::totals`; with taxes from Sprint 16).
    async fn amount(&self) -> laravel::Result<Decimal> {
        let lines = PurchaseOrderLine::query()
            .filter(
                PurchaseOrderLine::purchase_order_id.eq(self.id) & PurchaseOrderLine::company_id.eq(self.company_id),
            )
            .get()
            .await?;
        Ok(purchasing::totals(lines.iter().map(|line| (&line.quantity, &line.unit_price))).total)
    }

    async fn not_ready(&self) -> laravel::Result<Option<&'static str>> {
        let has_lines = PurchaseOrderLine::query()
            .filter(
                PurchaseOrderLine::purchase_order_id.eq(self.id) & PurchaseOrderLine::company_id.eq(self.company_id),
            )
            .exists()
            .await?;
        Ok((!has_lines).then_some("Add a line first."))
    }

    async fn mark_waiting(&mut self, approval: &Approval) -> laravel::Result<()> {
        update!(self {
            state: PoState::ToApprove,
            approval_id: Some(approval.id),
        })
        .await
    }

    async fn mark_approved(&mut self, approval: &Approval) -> laravel::Result<()> {
        update!(self {
            state: PoState::Approved,
            approval_id: Some(approval.id),
            approved_at: Some(laravel::now().timestamp()),
            editor_ids: Json(Vec::new()),
        })
        .await
    }

    async fn mark_draft(&mut self) -> laravel::Result<()> {
        update!(self {
            state: PoState::Draft,
            approved_at: None,
        })
        .await
    }

    fn waiting_on(approval_ids: Vec<i64>, not_own_to: Option<i64>) -> db::Condition {
        let waiting = PurchaseOrder::state.eq(PoState::ToApprove) & PurchaseOrder::approval_id.is_in(approval_ids);
        match not_own_to {
            Some(user_id) => {
                waiting
                    & (PurchaseOrder::created_by.is_null() | PurchaseOrder::created_by.ne(user_id))
                    & !PurchaseOrder::editor_ids.json_contains(user_id)
            }
            None => waiting,
        }
    }

    fn target(&self) -> Target {
        Target::PurchaseOrder(self.clone())
    }
}

/// What someone may approve up to, from their grants; `None` when they may not approve at all.
fn limit_from<D: Approvable>(grants: &Grants) -> Option<ApprovalLimit> {
    match D::RULES.limit {
        Limit::PurchaseOrder => grants.po_approval_limit().cloned(),
        Limit::None => grants.allows(D::RULES.approve).then_some(ApprovalLimit::Unlimited),
    }
}

/// [`limit_from`] for one user in the company; a super admin has no limit.
async fn limit_of<D: Approvable>(user: &User, company: &Company) -> laravel::Result<Option<ApprovalLimit>> {
    match D::RULES.limit {
        Limit::PurchaseOrder => access::po_approval_limit(user, company).await,
        Limit::None => Ok(access::allows(user, company, D::RULES.approve)
            .await?
            .then_some(ApprovalLimit::Unlimited)),
    }
}

/// Whether `user_id` created the document, changed its lines since its last approval, or asked
/// for its approval.
fn is_own<D: Approvable>(document: &D, user_id: i64, requester_id: Option<i64>) -> bool {
    document.creator_id() == Some(user_id) || document.editor_ids().contains(&user_id) || requester_id == Some(user_id)
}

/// Refuses a step taken on a page that showed an older state of the document: `seen` is what the
/// page showed, `now` what the locked row holds. `None` (no page: tests, server-side steps) checks
/// nothing. Never decides who may act.
fn ensure_seen<T: PartialEq>(rules: &Rules, seen: Option<T>, now: T) -> laravel::Result<()> {
    if seen.is_some_and(|seen| seen != now) {
        invalid!(approval => format!("This {} changed since you opened it. Reload.", rules.noun));
    }
    Ok(())
}

/// Who reads a reason, which decides its wording.
#[derive(Clone, Copy, Debug)]
pub enum Reader<'a> {
    /// The person it is about: "Over your limit of 50,000.00".
    Themselves,
    /// Anyone else, in the third person: "Over Dana Lim's limit", with the figure only when
    /// `limit_shown` ("Over Dana Lim's limit of 50,000.00").
    Other { name: &'a str, limit_shown: bool },
}

/// A reason in `reader`'s words. A code this version doesn't know keeps its stored text.
pub fn reason_text(rules: &Rules, reason: &ApprovalReason, reader: Reader) -> String {
    let text = match (reason.code.as_str(), reader) {
        (OVER_LIMIT, Reader::Themselves) => match &reason.limit {
            Some(limit) => format!("Over your limit of {limit}"),
            None => reason.text.clone(),
        },
        (OVER_LIMIT, Reader::Other { name, limit_shown }) => match (&reason.limit, limit_shown) {
            (Some(limit), true) => format!("Over {name}'s limit of {limit}"),
            _ => format!("Over {name}'s limit"),
        },
        (OWN_DOCUMENT, Reader::Themselves) => format!("Your own {}", rules.noun),
        (OWN_DOCUMENT, Reader::Other { name, .. }) => format!("{name}'s own {}", rules.noun),
        (NO_PERMISSION, Reader::Themselves) => format!("You can't approve {}", rules.plural),
        (NO_PERMISSION, Reader::Other { name, .. }) => format!("{name} can't approve {}", rules.plural),
        _ => reason.text.clone(),
    };
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

/// What `user` holds in the company for a check: `None` for a super admin (they may do
/// anything). `Fresh` reads it from the database now, for checks under the document's lock, so an
/// access save committed since the request began (a lowered limit) counts; `Cached` uses the
/// request's grants, for pages and lists.
#[derive(Clone, Copy)]
enum Read {
    Cached,
    Fresh,
}

async fn held(user: &User, company: &Company, read: Read) -> laravel::Result<Option<Arc<Grants>>> {
    if user.is_super_admin {
        return Ok(None);
    }
    Ok(Some(match read {
        Read::Cached => access::grants(company.id, user.id).await?,
        Read::Fresh => Arc::new(access::fresh_grants(company.id, user.id).await?),
    }))
}

/// Whether `held` (from [`held`]) allows `permission`; a super admin (`None`) holds everything.
fn holds(held: Option<&Grants>, permission: Permission) -> bool {
    held.is_none_or(|grants| grants.allows(permission))
}

/// Why `user` may not approve the document for `amount` (empty: they may), in their own words:
/// "Over your limit of 50,000.00", "Your own purchase order". A super admin may approve
/// anything. Never a cost or margin figure. Reads the request's grants; steps under the lock use
/// [`reasons_for`] with fresh ones.
pub async fn reasons<D: Approvable>(
    user: &User,
    company: &Company,
    document: &D,
    amount: &Decimal,
    requester_id: Option<i64>,
) -> laravel::Result<Vec<ApprovalReason>> {
    let held = held(user, company, Read::Cached).await?;
    Ok(reasons_for(held.as_deref(), user.id, document, amount, requester_id))
}

/// [`reasons`] from grants already read (`None`: a super admin).
fn reasons_for<D: Approvable>(
    held: Option<&Grants>,
    user_id: i64,
    document: &D,
    amount: &Decimal,
    requester_id: Option<i64>,
) -> Vec<ApprovalReason> {
    let Some(grants) = held else {
        return Vec::new();
    };
    let rules = D::RULES;
    let mut reasons = Vec::new();
    match limit_from::<D>(grants) {
        None => reasons.push(reason(&rules, NO_PERMISSION, None)),
        Some(limit) => {
            if let ApprovalLimit::UpTo(up_to) = &limit
                && !limit.covers(amount)
            {
                reasons.push(reason(&rules, OVER_LIMIT, Some(money::amount_text(up_to))));
            }
        }
    }
    if is_own(document, user_id, requester_id) && !grants.allows(rules.approve_own) {
        reasons.push(reason(&rules, OWN_DOCUMENT, None));
    }
    reasons
}

/// A reason as stored: its code, the limit figure it's about, and the requester's own words.
fn reason(rules: &Rules, code: &str, limit: Option<String>) -> ApprovalReason {
    let mut reason = ApprovalReason {
        code: code.to_owned(),
        text: String::new(),
        limit,
    };
    reason.text = reason_text(rules, &reason, Reader::Themselves);
    reason
}

/// Whether someone holding `held` may decide the document for `amount`: view it, and nothing in
/// [`reasons_for`].
fn may_decide<D: Approvable>(
    held: Option<&Grants>,
    user_id: i64,
    document: &D,
    amount: &Decimal,
    requester_id: Option<i64>,
) -> bool {
    holds(held, D::RULES.view) && reasons_for(held, user_id, document, amount, requester_id).is_empty()
}

/// Whether someone holding `held` may refuse the open request: as [`may_decide`] for a kind
/// without its own refuse permission (POs); otherwise view, that permission, and not their own
/// without approve-own (no limit: a refusal spends nothing).
fn may_refuse<D: Approvable>(
    held: Option<&Grants>,
    user_id: i64,
    document: &D,
    amount: &Decimal,
    requester_id: Option<i64>,
) -> bool {
    let rules = D::RULES;
    let Some(refuse) = rules.refuse else {
        return may_decide(held, user_id, document, amount, requester_id);
    };
    holds(held, rules.view)
        && holds(held, refuse)
        && (!is_own(document, user_id, requester_id) || holds(held, rules.approve_own))
}

/// The company's members who could decide the document for `amount`, by name: they may view it
/// and approve it (a covering limit), and are neither the requester nor, without approve-own, its
/// creator or one of its editors. Never a super admin (decided 2026-12-11): they may still decide, but
/// aren't asked, so "Nobody in Alpha can approve ..." shows when no one else can. A fixed number of
/// queries.
pub async fn eligible_approvers<D: Approvable>(
    company: &Company,
    document: &D,
    amount: &Decimal,
    requester_id: Option<i64>,
) -> laravel::Result<Vec<User>> {
    if document.company_id() != company.id {
        return Ok(Vec::new());
    }
    let rules = D::RULES;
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
            if requester_id == Some(member.id) {
                return false;
            }
            if member.is_super_admin {
                return false;
            }
            let held = grants.get(&member.id).unwrap_or(&none);
            held.allows(rules.view)
                && limit_from::<D>(held).is_some_and(|limit| limit.covers(amount))
                && (!is_own(document, member.id, requester_id) || held.allows(rules.approve_own))
        })
        .collect())
}

/// "Nobody in Alpha Trading can approve ₱2,000,000.00": a request no member can decide waits
/// for a super admin.
pub fn nobody_can_approve(company: &Company, amount: &Decimal) -> String {
    format!(
        "Nobody in {} can approve {}.",
        company.name,
        with_currency(&company.currency, amount)
    )
}

/// "Nobody in Beta can approve requisitions.": [`nobody_can_approve`] for a kind without an
/// amount ([`Rules::shows_amount`] false).
pub fn nobody_can_approve_kind(company: &Company, rules: &Rules) -> String {
    format!("Nobody in {} can approve {}.", company.name, rules.plural)
}

/// "Ana Reyes", "Ana Reyes and Ben Cruz", "Ana Reyes and 2 others": who a request notified, in
/// the step's toast.
pub fn people(names: &[String]) -> String {
    match names {
        [] => "nobody".to_owned(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [first, rest @ ..] => format!("{first} and {} others", rest.len()),
    }
}

/// An amount with its currency's sign where it has a common one ("₱75,000.00"), else its code
/// ("SGD 75,000.00").
fn with_currency(currency: &str, amount: &Decimal) -> String {
    let text = money::amount_text(amount);
    match currency {
        "PHP" => format!("₱{text}"),
        "USD" => format!("${text}"),
        "EUR" => format!("€{text}"),
        "GBP" => format!("£{text}"),
        "JPY" => format!("¥{text}"),
        _ => format!("{currency} {text}"),
    }
}

/// What Approve or Request approval did ([`submit`]).
#[derive(Debug)]
pub enum Submitted {
    /// The user could approve it, so it's approved.
    Approved,
    /// It waits for an approver. `notified` names those told; `nobody` is the message when no
    /// member can decide it.
    Requested {
        notified: Vec<String>,
        nobody: Option<String>,
    },
}

/// The optional parts of a request.
#[derive(Debug, Default, Clone)]
pub struct Request {
    pub note: Option<String>,
    /// Narrows who is notified to this eligible approver; any eligible approver may still decide.
    pub approver_id: Option<i64>,
    /// The document's [`Approvable::version`] the page showed; a different one is refused as stale.
    pub version: Option<String>,
}

/// Approve, or Request approval, on a draft. It approves at once (an approved approval by the
/// user) when the user could decide it ([`reasons`] is empty); otherwise, with the kind's request
/// permission, it opens a request with those reasons and notifies the eligible approvers (or only
/// the chosen one). 403 without view, or without the request permission when it can't approve;
/// field errors `approval` (not a draft, no lines, a stale page), `note`, `approver_id`.
pub async fn submit<D: Approvable>(
    user: &User,
    company: &Company,
    id: i64,
    request: Request,
) -> laravel::Result<Submitted> {
    let rules = D::RULES;
    laravel::abort_unless(access::allows(user, company, rules.view).await?, 403)?;
    let note = checked_note("note", "The note", request.note.as_deref(), false)?;

    audit::transaction(async || {
        let mut document = D::locked(company, id).await?;
        if document.stage() != Stage::Draft {
            invalid!(approval => format!("Only a draft {} can be sent for approval.", rules.noun));
        }
        if let Some(message) = document.not_ready().await? {
            invalid!(approval => message);
        }
        ensure_seen(&rules, request.version.as_deref(), document.version().as_str())?;
        let amount = document.amount().await?;
        let held = held(user, company, Read::Fresh).await?;
        laravel::abort_unless(holds(held.as_deref(), rules.view), 403)?;
        // A draft has no request yet: having created it or changed its lines since its last approval
        // makes it the user's own.
        let reasons = reasons_for(held.as_deref(), user.id, &document, &amount, None);
        let now = laravel::now().timestamp();

        if reasons.is_empty() {
            let approval = create!(Approval {
                company_id: document.company_id(),
                record_type: rules.record_type,
                record_id: document.document_id(),
                reasons: Json(Vec::new()),
                amount: amount.clone(),
                requested_by: Some(user.id),
                requested_at: now,
                request_note: note.clone(),
                state: ApprovalState::Approved,
                decided_by: Some(user.id),
                decided_at: Some(now),
            })
            .await?;
            document.mark_approved(&approval).await?;
            // Approving at once has no request to show the note on: it goes with the approval's entry.
            if note.is_some() {
                audit::change(
                    document.audit_record().await?,
                    rules.events.approved,
                    "Note",
                    None,
                    note.clone(),
                )
                .await?;
            }
            return Ok(Submitted::Approved);
        }

        laravel::abort_unless(holds(held.as_deref(), rules.request), 403)?;
        let eligible = eligible_approvers(company, &document, &amount, Some(user.id)).await?;
        let recipients: Vec<&User> = match request.approver_id {
            Some(approver_id) => match eligible.iter().find(|approver| approver.id == approver_id) {
                Some(approver) => vec![approver],
                None => invalid!(approver_id => format!(
                    "Choose someone in {} who can approve this {}.",
                    company.name, rules.noun
                )),
            },
            None => eligible.iter().collect(),
        };

        let approval = create!(Approval {
            company_id: document.company_id(),
            record_type: rules.record_type,
            record_id: document.document_id(),
            reasons: Json(reasons.clone()),
            amount: amount.clone(),
            requested_by: Some(user.id),
            requested_at: now,
            request_note: note.clone(),
            approver_id: request.approver_id,
        })
        .await?;
        document.mark_waiting(&approval).await?;
        let record = document.audit_record().await?;
        // History is read by anyone who may view the document: third person, no limit figure.
        let about = Reader::Other {
            name: &user.name,
            limit_shown: false,
        };
        let texts: Vec<String> = reasons
            .iter()
            .map(|reason| reason_text(&rules, reason, about))
            .collect();
        if rules.shows_amount {
            audit::change(
                record.clone(),
                rules.events.requested,
                "Amount",
                None,
                Some(money::amount_text(&amount)),
            )
            .await?;
        }
        audit::change(
            record.clone(),
            rules.events.requested,
            "Reasons",
            None,
            Some(texts.join("; ")),
        )
        .await?;
        audit::change(record, rules.events.requested, "Note", None, note.clone()).await?;

        let target = document.target();
        for recipient in &recipients {
            let data = NotificationData {
                number: Some(document.number().to_owned()),
                amount: rules.shows_amount.then(|| amount.with_scale(2).to_string()),
                ..NotificationData::default()
            };
            notifications::send(
                Some(user),
                recipient.id,
                company,
                NotificationKind::ApprovalRequested,
                &target,
                data,
            )
            .await?;
        }
        Ok(Submitted::Requested {
            notified: recipients.iter().map(|recipient| recipient.name.clone()).collect(),
            nobody: eligible.is_empty().then(|| {
                if rules.shows_amount {
                    nobody_can_approve(company, &amount)
                } else {
                    nobody_can_approve_kind(company, &rules)
                }
            }),
        })
    })
    .await
}

/// Approves the document's open request. 403 for someone who may not decide it (an approver over
/// their limit, the requester or creator without approve-own); a field error `approval` when
/// nothing is waiting (already approved, withdrawn), or when the open request isn't `seen`, the one
/// the page showed (it was withdrawn and asked again since).
pub async fn approve<D: Approvable>(user: &User, company: &Company, id: i64, seen: Option<i64>) -> laravel::Result<D> {
    decide::<D>(user, company, id, seen, None).await
}

/// Refuses the document's open request with a reason (required, `decision_note`): it goes back to
/// draft, the reason shown on it until it's requested again. Who may: as [`approve`], or, for a
/// kind with its own refuse permission, that permission instead of approve ([`may_refuse`]);
/// `seen` as for [`approve`].
pub async fn refuse<D: Approvable>(
    user: &User,
    company: &Company,
    id: i64,
    seen: Option<i64>,
    reason: &str,
) -> laravel::Result<D> {
    let reason = checked_note("decision_note", "The reason", Some(reason), true)?.unwrap_or_default();
    decide::<D>(user, company, id, seen, Some(reason)).await
}

async fn decide<D: Approvable>(
    user: &User,
    company: &Company,
    id: i64,
    seen: Option<i64>,
    refusal: Option<String>,
) -> laravel::Result<D> {
    let rules = D::RULES;
    laravel::abort_unless(access::allows(user, company, rules.view).await?, 403)?;

    audit::transaction(async || {
        let mut document = D::locked(company, id).await?;
        // A request left open on a document that moved on (cancelled, back to draft) is stale.
        if document.stage() != Stage::Waiting {
            invalid!(approval => format!("This {} isn't waiting for approval.", rules.noun));
        }
        let Some(mut approval) = open_approval(&document).await? else {
            invalid!(approval => format!("This {} isn't waiting for approval.", rules.noun));
        };
        ensure_seen(&rules, seen, approval.id)?;
        let amount = document.amount().await?;
        // Every permission (view, approve or refuse, approve-own) is read fresh under the lock.
        let held = held(user, company, Read::Fresh).await?;
        let may = match &refusal {
            Some(_) => may_refuse(held.as_deref(), user.id, &document, &amount, approval.requested_by),
            None => may_decide(held.as_deref(), user.id, &document, &amount, approval.requested_by),
        };
        laravel::abort_unless(may, 403)?;

        let now = laravel::now().timestamp();
        let state = match &refusal {
            Some(_) => ApprovalState::Refused,
            None => ApprovalState::Approved,
        };
        update!(approval {
            state: state,
            decided_by: Some(user.id),
            decided_at: Some(now),
            decision_note: refusal.clone(),
        })
        .await?;
        match &refusal {
            Some(reason) => {
                document.mark_draft().await?;
                audit::change(
                    document.audit_record().await?,
                    rules.events.refused,
                    "Reason",
                    None,
                    Some(reason.clone()),
                )
                .await?;
            }
            None => document.mark_approved(&approval).await?,
        }

        settle_requests(&document).await?;
        if let Some(requester_id) = approval.requested_by
            && requester_id != user.id
            && let Some(requester) = member_who_can_view::<D>(company, requester_id).await?
        {
            let data = NotificationData {
                number: Some(document.number().to_owned()),
                reason: refusal.clone(),
                decision: Some(state.key().to_owned()),
                ..NotificationData::default()
            };
            notifications::send(
                Some(user),
                requester.id,
                company,
                NotificationKind::ApprovalDecided,
                &document.target(),
                data,
            )
            .await?;
        }
        Ok(document)
    })
    .await
}

/// Withdraw: takes a waiting document back to draft (the requester, or anyone with the kind's
/// request permission). Its request becomes withdrawn and the approvers' unread request
/// notifications are marked read. A field error `approval` when nothing is waiting, or when the
/// open request isn't `seen` (as for [`approve`]).
pub async fn withdraw<D: Approvable>(user: &User, company: &Company, id: i64, seen: Option<i64>) -> laravel::Result<D> {
    let rules = D::RULES;
    laravel::abort_unless(access::allows(user, company, rules.view).await?, 403)?;

    audit::transaction(async || {
        let mut document = D::locked(company, id).await?;
        let open = match document.stage() {
            Stage::Waiting => open_approval(&document).await?,
            _ => None,
        };
        // Who may comes first: someone who could never withdraw gets 403, not the PO's state.
        let requested_by_user = open
            .as_ref()
            .is_some_and(|approval| approval.requested_by == Some(user.id));
        // Read fresh under the lock, as `decide` does: edit taken away since the request began counts.
        let may = requested_by_user || holds(held(user, company, Read::Fresh).await?.as_deref(), rules.request);
        laravel::abort_unless(may, 403)?;
        let Some(approval) = open else {
            invalid!(approval => format!("This {} isn't waiting for approval.", rules.noun));
        };
        ensure_seen(&rules, seen, approval.id)?;

        close(approval, user).await?;
        document.mark_draft().await?;
        audit::change(
            document.audit_record().await?,
            rules.events.withdrawn,
            "Approval request",
            Some("Open".to_owned()),
            Some("Withdrawn".to_owned()),
        )
        .await?;
        settle_requests(&document).await?;
        Ok(document)
    })
    .await
}

/// For a step that ends a document's open request itself (Cancel by `by`), under that step's
/// lock and inside its transaction: the request becomes withdrawn and the approvers' unread
/// request notifications are marked read. Nothing when none is open. The caller changes the
/// document and writes its history.
pub async fn close_open_request<D: Approvable>(document: &D, by: &User) -> laravel::Result<()> {
    if let Some(approval) = open_approval(document).await? {
        close(approval, by).await?;
        settle_requests(document).await?;
    }
    Ok(())
}

async fn close(mut approval: Approval, by: &User) -> laravel::Result<()> {
    update!(approval {
        state: ApprovalState::Withdrawn,
        decided_by: Some(by.id),
        decided_at: Some(laravel::now().timestamp()),
    })
    .await
}

/// The document's current approval when it's open and really the document's.
async fn open_approval<D: Approvable>(document: &D) -> laravel::Result<Option<Approval>> {
    let Some(approval_id) = document.approval_id() else {
        return Ok(None);
    };
    Approval::query()
        .filter(
            Approval::id.eq(approval_id)
                & Approval::company_id.eq(document.company_id())
                & Approval::record_type.eq(D::RULES.record_type)
                & Approval::record_id.eq(document.document_id())
                & Approval::state.eq(ApprovalState::Open),
        )
        .first()
        .await
}

/// The document's current approval, open or decided, for its page.
pub async fn current<D: Approvable>(document: &D) -> laravel::Result<Option<Approval>> {
    let Some(approval_id) = document.approval_id() else {
        return Ok(None);
    };
    Approval::query()
        .filter(
            Approval::id.eq(approval_id)
                & Approval::company_id.eq(document.company_id())
                & Approval::record_type.eq(D::RULES.record_type)
                & Approval::record_id.eq(document.document_id()),
        )
        .first()
        .await
}

/// Marks every unread request notification about the document read: once it's decided or
/// withdrawn there is nothing left to do about them. Notifications aren't audited, so a bulk
/// write is fine.
async fn settle_requests<D: Approvable>(document: &D) -> laravel::Result<()> {
    update!(Notification::query().filter(
        Notification::company_id.eq(document.company_id())
            & Notification::kind.eq(NotificationKind::ApprovalRequested)
            & Notification::record_type.eq(D::RULES.record_type)
            & Notification::record_id.eq(document.document_id())
            & Notification::read_at.is_null()
    ) {
        read_at: Some(laravel::now().timestamp())
    })
    .await?;
    Ok(())
}

/// The member of the company with this id when they may still view the kind there.
async fn member_who_can_view<D: Approvable>(company: &Company, user_id: i64) -> laravel::Result<Option<User>> {
    let Some(member) = company.users().query().filter(User::id.eq(user_id)).first().await? else {
        return Ok(None);
    };
    Ok(access::allows(&member, company, D::RULES.view).await?.then_some(member))
}

/// A request's note or a refusal's reason, trimmed: `None` when blank (an error when `required`),
/// refused with a NUL or bidi override, or over [`MAX_NOTE_CHARS`]. `label` names it in the error
/// ("The note").
fn checked_note(
    field: &'static str,
    label: &str,
    text: Option<&str>,
    required: bool,
) -> laravel::Result<Option<String>> {
    let text = text.unwrap_or_default();
    if notes::is_blank(text) {
        if required {
            invalid!(field.to_owned() => "Give a reason.");
        }
        return Ok(None);
    }
    let text = text.trim();
    if let Some(refusal) = notes::refused_character(text) {
        invalid!(field.to_owned() => refusal);
    }
    if text.chars().count() > MAX_NOTE_CHARS {
        invalid!(field.to_owned() => format!("{label} may have at most {MAX_NOTE_CHARS} characters."));
    }
    Ok(Some(text.to_owned()))
}

/// The documents the user could decide now: waiting, with an open request they may decide (their
/// limit covers its amount, and it isn't their own without approve-own). The "Waiting for me"
/// filter; a condition matching nothing when they may not approve at all. It compares the
/// request's stored amount with the limit, which holds because a waiting document is read-only
/// (its lines can't change behind the request); `decide` still recalculates under the lock.
pub async fn waiting_for<D: Approvable>(user: &User, company: &Company) -> laravel::Result<db::Condition> {
    let rules = D::RULES;
    let nothing = || -> db::Condition { db::raw!("false").into() };
    if !access::allows(user, company, rules.view).await? {
        return Ok(nothing());
    }
    let Some(limit) = limit_of::<D>(user, company).await? else {
        return Ok(nothing());
    };
    let own_too = user.is_super_admin || access::allows(user, company, rules.approve_own).await?;

    let mut open = Approval::query().filter(
        Approval::company_id.eq(company.id)
            & Approval::record_type.eq(rules.record_type)
            & Approval::state.eq(ApprovalState::Open),
    );
    if let ApprovalLimit::UpTo(up_to) = &limit {
        open = open.filter(Approval::amount.le(up_to.clone()));
    }
    if !own_too {
        open = open.filter(Approval::requested_by.is_null() | Approval::requested_by.ne(user.id));
    }
    let ids = open.pluck(Approval::id).await?;
    if ids.is_empty() {
        return Ok(nothing());
    }
    Ok(D::waiting_on(ids, (!own_too).then_some(user.id)))
}

/// A document's approval as its page's approval bar shows it (`Approval` in
/// `types/purchasing.ts`).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalView {
    pub id: i64,
    pub state: ApprovalState,
    pub reasons: Vec<ApprovalReason>,
    /// Only for kinds that show one ([`Rules::shows_amount`]); requisitions have none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<String>,
    pub requested_by: Option<String>,
    pub requested_at: laravel::time::Timestamp,
    pub request_note: Option<String>,
    pub approver: Option<Person>,
    pub decided_by: Option<String>,
    pub decided_at: Option<laravel::time::Timestamp>,
    pub decision_note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Person {
    pub id: i64,
    pub name: String,
}

/// What the approval bar needs (`ApprovalBarProps` in `types/purchasing.ts`): the current
/// approval, what the viewer may do, and why they can't approve themselves.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    pub approval: Option<ApprovalView>,
    /// The viewer asked for the open request.
    pub requested_by_me: bool,
    /// On a draft: Approve (at once) rather than Request approval.
    pub can_approve: bool,
    /// On a draft without `can_approve`: Request approval.
    pub can_request: bool,
    /// On a waiting document: Approve.
    pub can_decide: bool,
    /// On a waiting document: Refuse (the same as `can_decide` for POs).
    pub can_refuse: bool,
    pub can_withdraw: bool,
    /// Why the viewer can't approve a draft at once (empty otherwise).
    pub reasons: Vec<ApprovalReason>,
    /// Why a draft can't go for approval yet ("Add a line first."), for anyone who could take a
    /// step on it once it can.
    pub not_ready: Option<&'static str>,
    /// The document's [`Approvable::version`], sent back with Approve or Request approval.
    pub version: String,
}

/// The approval bar for `user` on the document (not locked; the steps check again).
pub async fn bar<D: Approvable>(user: &User, company: &Company, document: &D) -> laravel::Result<Bar> {
    let rules = D::RULES;
    let approval = current(document).await?;
    let amount = document.amount().await?;
    let may_view = access::allows(user, company, rules.view).await?;
    let may_request = access::allows(user, company, rules.request).await?;
    let open = approval
        .as_ref()
        .filter(|approval| approval.state == ApprovalState::Open);
    let requested_by_me = open.is_some_and(|approval| approval.requested_by == Some(user.id));

    let mut bar = Bar {
        approval: None,
        requested_by_me,
        can_approve: false,
        can_request: false,
        can_decide: false,
        can_refuse: false,
        can_withdraw: false,
        reasons: Vec::new(),
        not_ready: None,
        version: document.version(),
    };
    match document.stage() {
        Stage::Draft if may_view => {
            bar.reasons = reasons(user, company, document, &amount, None).await?;
            let not_ready = document.not_ready().await?;
            let ready = not_ready.is_none();
            bar.can_approve = ready && bar.reasons.is_empty();
            bar.can_request = ready && !bar.reasons.is_empty() && may_request;
            if bar.reasons.is_empty() || may_request {
                bar.not_ready = not_ready;
            }
        }
        Stage::Waiting if may_view => {
            if let Some(open) = open {
                let held = held(user, company, Read::Cached).await?;
                bar.can_decide = may_decide(held.as_deref(), user.id, document, &amount, open.requested_by);
                bar.can_refuse = may_refuse(held.as_deref(), user.id, document, &amount, open.requested_by);
                bar.can_withdraw = requested_by_me || may_request;
            }
        }
        _ => {}
    }
    // A refusal is shown on the draft until it's asked again; a cancelled document has moved on.
    let stale_refusal =
        |approval: &Approval| document.stage() == Stage::Closed && approval.state == ApprovalState::Refused;
    bar.approval = match approval {
        Some(approval) if !stale_refusal(&approval) => Some(view_of::<D>(approval, user, company).await?),
        _ => None,
    };
    Ok(bar)
}

/// The approval for `viewer`: its reasons in their words (about the requester in the third person,
/// with the limit figure only for the requester and those who manage groups).
async fn view_of<D: Approvable>(approval: Approval, viewer: &User, company: &Company) -> laravel::Result<ApprovalView> {
    let mut ids: Vec<i64> = [approval.requested_by, approval.approver_id, approval.decided_by]
        .into_iter()
        .flatten()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let people = if ids.is_empty() {
        Vec::new()
    } else {
        User::query().filter(User::id.is_in(ids)).get().await?
    };
    let name = |id: Option<i64>| {
        id.and_then(|id| people.iter().find(|person| person.id == id))
            .map(|person| person.name.clone())
    };
    let requester = name(approval.requested_by);
    let reader = if approval.requested_by == Some(viewer.id) {
        Reader::Themselves
    } else {
        Reader::Other {
            name: requester.as_deref().unwrap_or("the requester"),
            limit_shown: access::allows(viewer, company, Permission::RolesManage).await?,
        }
    };
    let reasons = approval
        .reasons
        .0
        .iter()
        .map(|reason| ApprovalReason {
            code: reason.code.clone(),
            text: reason_text(&D::RULES, reason, reader),
            limit: None,
        })
        .collect();
    Ok(ApprovalView {
        id: approval.id,
        state: approval.state,
        reasons,
        amount: D::RULES.shows_amount.then(|| approval.amount.with_scale(2).to_string()),
        requested_by: requester.clone(),
        requested_at: approval.requested_at,
        request_note: approval.request_note.clone(),
        approver: approval
            .approver_id
            .and_then(|id| name(Some(id)).map(|name| Person { id, name })),
        decided_by: name(approval.decided_by),
        decided_at: approval.decided_at,
        decision_note: approval.decision_note.clone(),
    })
}
