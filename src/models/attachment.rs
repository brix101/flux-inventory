use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::prelude::*;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

use crate::audit::Record;
use crate::models::{Company, Note, User};
use crate::records::{RecordType, Target};

/// A file on a record in one company (Sprint 16), normally posted with a note: an image (with
/// WebP versions made by its own job) or a PDF kept as uploaded. Even on a shared product or
/// contact, only this company sees it.
///
/// Not audited, so status updates write nothing: uploads show through their note, and only
/// Remove (`attachment.removed`) and Delete for good (`attachment.deleted`) are logged, with
/// `audit::change` on [`Attachment::audit_record_on`]. The row is never deleted.
#[model]
pub struct Attachment {
    pub id: i64,
    pub company_id: i64,
    pub record_type: RecordType,
    pub record_id: i64,
    /// The note it came with, in the same company; None for a file posted without one.
    pub note_id: Option<i64>,
    /// The uploader's file name with control and bidi characters stripped, at most 200
    /// characters, never a path. The original downloads under it.
    pub original_name: String,
    pub kind: AttachmentKind,
    /// Read from the content: one of [`Attachment::TYPES`], with its `extension`.
    pub content_type: String,
    pub extension: String,
    /// In bytes.
    pub size: i64,
    /// Its folder under `companies/{company_id}/attachments/` ([`Attachment::folder_path`]).
    pub folder: Uuid,
    #[default]
    pub status: AttachmentStatus,
    pub uploaded_by: Option<i64>,
    pub uploaded_at: Timestamp,
    /// Remove: the file is hidden but kept; only a super admin still opens it.
    pub removed_by: Option<i64>,
    pub removed_at: Option<Timestamp>,
    /// Delete for good: its files are gone, the row stays (always removed first).
    pub deleted_by: Option<i64>,
    pub deleted_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub company: BelongsTo<Company>,
    #[belongs_to]
    pub note: BelongsTo<Option<Note>>,
    #[belongs_to(foreign_key = "uploaded_by")]
    pub uploader: BelongsTo<Option<User>>,
    #[belongs_to(foreign_key = "removed_by")]
    pub remover: BelongsTo<Option<User>>,
    #[belongs_to(foreign_key = "deleted_by")]
    pub deleter: BelongsTo<Option<User>>,
}

/// What a file is: how it's shown and whether it gets WebP versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    Image,
    Pdf,
}

/// Where an image's WebP versions stand. A PDF is ready as soon as it's stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentStatus {
    /// Waiting for `OptimizeAttachmentImage`: "Processing…".
    #[default]
    Processing,
    Ready,
    /// The job ran out of tries: "Preview unavailable"; the original still downloads.
    Failed,
}

/// The versions `/{company}/attachments/{attachment}/{version}` serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentVersion {
    /// An image's 256 px WebP, for the note and the history panel.
    Preview,
    /// An image's 1600 px WebP, or a PDF inline.
    View,
    /// The file as uploaded, downloaded under its original name.
    Original,
}

impl Attachment {
    /// Its record type in the audit log: entries show on the record, in this company only.
    pub const RECORD_TYPE: &'static str = "attachment";

    /// What may be uploaded, by content: (kind, content type, extension). A database check holds
    /// the three columns to one of these.
    pub const TYPES: [(AttachmentKind, &'static str, &'static str); 4] = [
        (AttachmentKind::Image, "image/jpeg", "jpg"),
        (AttachmentKind::Image, "image/png", "png"),
        (AttachmentKind::Image, "image/webp", "webp"),
        (AttachmentKind::Pdf, "application/pdf", "pdf"),
    ];

    /// The longest original name kept, in characters.
    pub const MAX_NAME_CHARS: usize = 200;

    /// The side of an image's preview and of its "view" version, in pixels.
    pub const PREVIEW_SIZE: u32 = 256;
    pub const VIEW_SIZE: u32 = 1600;

    /// The folder holding its files on the default disk.
    pub fn folder_path(&self) -> String {
        format!("companies/{}/attachments/{}", self.company_id, self.folder)
    }

    /// The file as uploaded: `original.{extension}`.
    pub fn original_path(&self) -> String {
        format!("{}/original.{}", self.folder_path(), self.extension)
    }

    /// An image's WebP version of this size: `{size}.webp`.
    pub fn webp_path(&self, size: u32) -> String {
        format!("{}/{size}.webp", self.folder_path())
    }

    pub fn is_removed(&self) -> bool {
        self.removed_at.is_some()
    }

    pub fn is_deleted(&self) -> bool {
        self.deleted_at.is_some()
    }

    /// How its Remove and Delete for good entries are written: an `attachment` record in its
    /// company, shown in its record's history, named with the record it's on ("shelf.jpg on Hex
    /// bolt M8") so the company-wide Audit log says where the file was.
    pub fn audit_record_on(&self, target: &Target) -> Record {
        Record::new(
            Attachment::RECORD_TYPE,
            self.id,
            format!("{} on {}", self.original_name, target.label()),
            Some(self.company_id),
        )
        .on(self.record_type.key(), self.record_id)
    }

    /// The attachment locked `FOR UPDATE` until the transaction ends: what Remove, Delete for good
    /// and the image job hold while they change it.
    pub async fn locked(id: i64) -> laravel::Result<Option<Attachment>> {
        Attachment::query()
            .filter(Attachment::id.eq(id))
            .lock_for_update()
            .first()
            .await
    }
}

/// A ready JPEG on a product of a new company, without a note; give `company`, `record_id` and
/// `note` as a test needs.
#[factory(Attachment)]
pub struct AttachmentFactory;

impl AttachmentFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Attachment> {
        create!(Attachment {
            company: Company::factory(),
            record_type: RecordType::Product,
            record_id: fake.number(1..=1_000_000),
            original_name: format!("photo-{}.jpg", fake.unique().number(1..=1_000_000)),
            kind: AttachmentKind::Image,
            content_type: "image/jpeg",
            extension: "jpg",
            size: 1_024,
            folder: str::uuid(),
            status: AttachmentStatus::Ready,
            uploaded_at: laravel::now().timestamp(),
        })
    }
}
