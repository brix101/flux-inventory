use laravel::db::Value;
use laravel::model::{BelongsTo, BelongsToMany, HasMany, join_row, model};
use laravel::numeric::Decimal;
use laravel::time::Timestamp;

use crate::access::App;
use crate::audit::{Audited, Format, Record};
use crate::models::{Company, User};
use crate::money;

/// An access group in one company, like Odoo's "Sales: Manager". A user's permissions
/// are everything their groups (and the groups those imply) give.
#[model]
pub struct Group {
    pub id: i64,
    pub company_id: i64,
    /// Set on the default groups, which can be edited but not deleted.
    pub key: Option<String>,
    pub name: String,
    pub app: Option<String>,
    #[default]
    pub level: i32,
    /// The most a member may approve a purchase order for through this group, in the company's
    /// currency; `None` is no limit. Counts only while the group gives `purchase-orders:approve`
    /// (`access::Grants::po_approval_limit`).
    pub po_approval_limit: Option<Decimal>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[belongs_to_many]
    pub users: BelongsToMany<User, GroupUser>,
    #[belongs_to_many(
        table = "group_implies",
        foreign_join_key = "group_id",
        related_join_key = "implied_group_id"
    )]
    pub implies: BelongsToMany<Group>,
    #[has_many]
    pub permissions: HasMany<GroupPermission>,
}

impl Group {
    pub fn is_default(&self) -> bool {
        self.key.is_some()
    }

    /// "Sales: Manager", or just the name for groups outside an app.
    pub fn full_name(&self) -> String {
        match self.app.as_deref().and_then(App::from_key) {
            Some(app) => format!("{}: {}", app.label(), self.name),
            None => self.name.clone(),
        }
    }
}

impl Audited for Group {
    const TRACKED: &'static [(&'static str, &'static str)] = &[
        ("name", "Name"),
        ("app", "App"),
        ("level", "Level"),
        ("po_approval_limit", "PO approval limit"),
    ];

    async fn audit_record(&self) -> laravel::Result<Record> {
        Ok(Record::new("group", self.id, self.full_name(), Some(self.company_id)))
    }

    async fn display(column: &'static str, value: &Value<'static>, format: &Format) -> laravel::Result<Option<String>> {
        let text = format.readable(value);
        Ok(match column {
            "app" => text.map(|key| App::from_key(&key).map_or(key, |app| app.label().to_owned())),
            "level" => text.map(|level| format!("Level {level}")),
            "po_approval_limit" => match value {
                Value::Decimal(Some(limit)) => Some(money::amount_text(limit)),
                _ => text,
            },
            _ => text,
        })
    }

    /// An empty limit is no limit, so "50,000.00 → No limit" reads right.
    fn display_empty(column: &'static str) -> Option<&'static str> {
        match column {
            "po_approval_limit" => Some("No limit"),
            _ => None,
        }
    }
}

#[join_row(table = "group_user")]
pub struct GroupUser {
    pub company_id: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[model]
pub struct GroupPermission {
    pub id: i64,
    pub group_id: i64,
    pub permission: String,
}

/// Grants (`granted = true`) or denies one permission to one user in one company,
/// on top of what their groups give.
#[model]
pub struct PermissionOverride {
    pub id: i64,
    pub company_id: i64,
    pub user_id: i64,
    pub permission: String,
    pub granted: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
