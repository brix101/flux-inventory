//! Files on records (Sprint 16): images and PDFs posted with a note on a product, contact or
//! purchase order, each company's own even on a shared record. Attaching and removing need the
//! record's edit permission ([`Target::can_attach`]); opening needs its view permission. Files sit
//! on the private disk under [`Attachment::folder_path`]; props never carry a storage path.
//!
//! Uploads write no audit entry (the note shows them); Remove and Delete for good write
//! `attachment.removed` and `attachment.deleted` with `audit::change` on
//! [`Attachment::audit_record_on`] ("shelf.jpg on Hex bolt M8"), in this company's history and
//! Audit log only.

use std::collections::HashMap;

use laravel::db;
use laravel::http::UploadedFile;
use laravel::model::{create, update};
use laravel::storage;
use laravel::str::{self, Uuid};
use laravel::time::Timestamp;
use laravel::validation::{InvalidInput, invalid};
use serde::Serialize;

use crate::jobs::{self, OptimizeAttachmentImage};
use crate::models::{Attachment, AttachmentKind, AttachmentStatus, AttachmentVersion, Company, Note, User};
use crate::notes::{self, Draft, Text};
use crate::records::Target;
use crate::{audit, images};

/// The largest file, in bytes (10 MiB).
pub const MAX_FILE_BYTES: u64 = 10 << 20;

/// The most files one note may carry.
pub const MAX_FILES: usize = 10;

/// One attachment as a note shows it (`NoteAttachment` in `types/notes.ts`): no storage path, no
/// URL to the original; the page builds `/{company}/attachments/{id}/{version}` from the id.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentEntry {
    pub id: i64,
    /// The cleaned original name.
    pub name: String,
    pub kind: AttachmentKind,
    /// In bytes.
    pub size: i64,
    pub status: AttachmentStatus,
    /// Set once removed: the chip turns grey with no preview.
    pub removed: Option<Removal>,
    /// Its files are gone for good (it was removed first).
    pub deleted: bool,
}

/// Who removed an attachment and when: "Removed by Ana, 12 Dec".
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Removal {
    /// None when the account is gone.
    pub by_name: Option<String>,
    pub at: Timestamp,
}

/// Posts a note on `target` in `company` with `files` attached, in one save: the note through
/// `notes` rules (mentions, notifications), then one `attachments` row per file with `note_id`,
/// its original under a new folder without its metadata ([`images::without_metadata`]; the size
/// kept is the stored one), and an `OptimizeAttachmentImage` job per image after commit (a PDF is
/// ready at once, stored as uploaded). A note may have files and no text; neither text nor files
/// is a validation error on `body`.
///
/// Refuses (403) an author who may not attach files ([`Target::ensure_can_attach`]) before any
/// file is checked; the upload route checks the same in its request's `authorize`, because its
/// rules run before the handler. Each file must be a JPEG, PNG, WebP or PDF by content
/// ([`Attachment::TYPES`]), at most [`MAX_FILE_BYTES`], an image at most `images::MAX_SIDE` a side
/// and `images::MAX_PIXELS`; at most [`MAX_FILES`] files (`files`). File errors are keyed
/// `files.{index}`. A failed save deletes the files it wrote.
pub async fn store(
    author: &User,
    company: &Company,
    target: &Target,
    body: &str,
    mention_ids: &[i64],
    files: Vec<UploadedFile>,
) -> laravel::Result<Note> {
    target.ensure_can_attach(author, company).await?;

    let mut errors = InvalidInput::new();
    if files.len() > MAX_FILES {
        errors.add("files", format!("A note may have at most {MAX_FILES} files."));
    }
    let mut checked = Vec::with_capacity(files.len());
    for (index, file) in files.into_iter().enumerate() {
        match check(&file).await {
            Ok(kind) => checked.push(NewFile {
                name: clean_name(file.client_name(), kind.2),
                kind,
                content: Content::Uploaded(file),
            }),
            Err(message) => {
                errors.add(format!("files.{index}"), message);
            }
        }
    }
    let draft = prepare(author, company, target, body, mention_ids, &checked, errors).await?;
    save(author, company, target, draft, checked, Optimize::Queued).await
}

/// [`store`] for generated files whose type is known (the dev seeder): JPEG, PNG, WebP or PDF bytes,
/// each with its name. Images are optimized right away rather than queued.
pub async fn store_generated(
    author: &User,
    company: &Company,
    target: &Target,
    body: &str,
    files: Vec<(String, Vec<u8>)>,
) -> laravel::Result<Note> {
    target.ensure_can_attach(author, company).await?;
    let checked = files
        .into_iter()
        .map(|(name, bytes)| {
            let kind =
                sniff(&bytes).ok_or_else(|| laravel::Error::msg(format!("{name} isn't a JPEG, PNG, WebP or PDF")))?;
            Ok(NewFile {
                name: clean_name(&name, kind.2),
                kind,
                content: Content::Bytes(bytes),
            })
        })
        .collect::<laravel::Result<Vec<_>>>()?;
    let draft = prepare(author, company, target, body, &[], &checked, InvalidInput::new()).await?;
    save(author, company, target, draft, checked, Optimize::Now).await
}

/// The attachments of these notes in `company`, by note id, in upload order: what
/// `notes::for_record` adds to each note.
pub async fn for_notes(company_id: i64, note_ids: &[i64]) -> laravel::Result<HashMap<i64, Vec<AttachmentEntry>>> {
    if note_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let attachments = Attachment::query()
        .filter(Attachment::company_id.eq(company_id) & Attachment::note_id.is_in(note_ids.iter().copied()))
        .order_by(Attachment::id)
        .get()
        .await?;

    let mut remover_ids: Vec<i64> = attachments
        .iter()
        .filter_map(|attachment| attachment.removed_by)
        .collect();
    remover_ids.sort_unstable();
    remover_ids.dedup();
    let removers: HashMap<i64, String> = if remover_ids.is_empty() {
        HashMap::new()
    } else {
        User::query()
            .filter(User::id.is_in(remover_ids))
            .get()
            .await?
            .into_iter()
            .map(|user| (user.id, user.name))
            .collect()
    };

    let mut by_note: HashMap<i64, Vec<AttachmentEntry>> = HashMap::new();
    for attachment in attachments {
        let Some(note_id) = attachment.note_id else {
            continue;
        };
        let removed = attachment.removed_at.map(|at| Removal {
            by_name: attachment.removed_by.and_then(|id| removers.get(&id).cloned()),
            at,
        });
        by_note.entry(note_id).or_default().push(AttachmentEntry {
            id: attachment.id,
            deleted: attachment.is_deleted(),
            name: attachment.original_name,
            kind: attachment.kind,
            size: attachment.size,
            status: attachment.status,
            removed,
        });
    }
    Ok(by_note)
}

/// (kind, content type, extension): one of [`Attachment::TYPES`].
type FileType = (AttachmentKind, &'static str, &'static str);

/// A file that passed the checks, waiting to be written.
struct NewFile {
    name: String,
    kind: FileType,
    content: Content,
}

/// A file's original on the disk, without its metadata, waiting for its row.
struct Written {
    name: String,
    kind: FileType,
    /// Of the original as stored.
    size: u64,
    folder: Uuid,
}

enum Content {
    Uploaded(UploadedFile),
    Bytes(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Optimize {
    /// One `OptimizeAttachmentImage` per image after commit.
    Queued,
    /// In this call, after commit (the seeder).
    Now,
}

/// The file's type read from its content, or why it can't be attached.
async fn check(file: &UploadedFile) -> Result<FileType, String> {
    let kind = file
        .content_type()
        .and_then(|content_type| {
            Attachment::TYPES
                .into_iter()
                .find(|(_, known, _)| *known == content_type)
        })
        .ok_or_else(|| "Attach a JPEG, PNG, WebP or PDF file.".to_owned())?;
    if file.size() > MAX_FILE_BYTES {
        return Err(format!("A file may be at most {} MB.", MAX_FILE_BYTES >> 20));
    }
    if kind.0 == AttachmentKind::Image {
        images::check_size(file.path().to_path_buf()).await?;
    }
    Ok(kind)
}

/// The type of generated bytes by their signature.
fn sniff(bytes: &[u8]) -> Option<FileType> {
    let content_type = if bytes.starts_with(b"%PDF") {
        "application/pdf"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return None;
    };
    Attachment::TYPES
        .into_iter()
        .find(|(_, known, _)| *known == content_type)
}

/// The uploader's file name as kept: without any folder part, control, bidi or invisible
/// characters, trimmed, ending in the extension read from the content (`invoice.html` holding a PDF
/// becomes `invoice.html.pdf`; `photo.jpeg` stays as it is for a JPEG), and cut to
/// [`Attachment::MAX_NAME_CHARS`] with that extension kept; `file.{extension}` when nothing (or
/// only dots) is left. It is only ever shown and used as the download name, never as a path.
pub fn clean_name(name: &str, extension: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let kept: String = base.chars().filter(|c| !c.is_control() && !is_invisible(*c)).collect();
    let kept = kept.trim().trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if notes::is_blank(kept) {
        return format!("file.{extension}");
    }
    let (stem, suffix) = match kept.rsplit_once('.') {
        Some((stem, written)) if names_extension(written, extension) => (stem, format!(".{written}")),
        _ => (kept, format!(".{extension}")),
    };
    let room = Attachment::MAX_NAME_CHARS - suffix.chars().count();
    let stem: String = stem.chars().take(room).collect();
    let stem = stem.trim_end();
    if notes::is_blank(stem) {
        format!("file{suffix}")
    } else {
        format!("{stem}{suffix}")
    }
}

/// Bidi controls and characters that show nothing, which could hide a name's real ending.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Whether a name's written extension already says what the content is (`JPEG` for `jpg`).
fn names_extension(written: &str, extension: &str) -> bool {
    written.eq_ignore_ascii_case(extension) || (extension == "jpg" && written.eq_ignore_ascii_case("jpeg"))
}

/// The note's checks ([`notes::prepare`]; text may be left out when files come with it), with the
/// file errors found so far merged into one validation error. A note without text quotes its
/// file names in a mention's notification.
async fn prepare(
    author: &User,
    company: &Company,
    target: &Target,
    body: &str,
    mention_ids: &[i64],
    files: &[NewFile],
    mut errors: InvalidInput,
) -> laravel::Result<Draft> {
    let has_files = !files.is_empty() || !errors.is_empty();
    let text = if has_files { Text::Optional } else { Text::Required };
    let drafted = notes::prepare(author, company, target, body, mention_ids, text).await;
    let draft = match drafted {
        Ok(draft) => Some(draft),
        Err(error) => {
            let Some(invalid) = error.downcast_ref::<InvalidInput>() else {
                return Err(error);
            };
            for (field, messages) in invalid.errors() {
                for message in messages {
                    errors.add(field.clone(), message.clone());
                }
            }
            None
        }
    };
    if !errors.is_empty() {
        return Err(errors.into());
    }
    let mut draft = draft.expect("a draft when nothing was refused");
    if draft.body.is_empty() {
        let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        draft.excerpt = notes::excerpt(&format!("Attached {}", names.join(", ")));
    }
    Ok(draft)
}

/// Writes the originals without their metadata, then the note and its rows in one save, then
/// queues each image's job (a failed save deletes the folders it wrote). Dispatching after the
/// commit is as durable as dispatching inside the transaction, which also pushes only once it
/// commits; a job that can't be queued marks its image failed (its original still downloads).
async fn save(
    author: &User,
    company: &Company,
    target: &Target,
    draft: Draft,
    files: Vec<NewFile>,
    optimize: Optimize,
) -> laravel::Result<Note> {
    let written = match write_originals(company, files).await {
        Ok(written) => written,
        Err((written, error)) => {
            delete_folders(company, &written).await;
            return Err(error);
        }
    };

    let saved = audit::transaction(async || {
        let note = notes::publish(author, company, target, &draft).await?;
        let mut images = Vec::new();
        for file in &written {
            let (kind, content_type, extension) = file.kind;
            let status = match kind {
                AttachmentKind::Image => AttachmentStatus::Processing,
                AttachmentKind::Pdf => AttachmentStatus::Ready,
            };
            let attachment = create!(Attachment {
                company_id: company.id,
                record_type: target.record_type(),
                record_id: target.id(),
                note_id: note.id,
                original_name: file.name.clone(),
                kind: kind,
                content_type: content_type,
                extension: extension,
                size: file.size as i64,
                folder: file.folder,
                status: status,
                uploaded_by: author.id,
                uploaded_at: laravel::now().timestamp(),
            })
            .await?;
            if kind == AttachmentKind::Image {
                images.push(attachment.id);
            }
        }
        Ok((note, images))
    })
    .await;

    let (note, images) = match saved {
        Ok(saved) => saved,
        Err(error) => {
            delete_folders(company, &written).await;
            return Err(error);
        }
    };
    for attachment_id in images {
        match optimize {
            Optimize::Now => jobs::optimize_attachment(attachment_id).await?,
            Optimize::Queued => queue(attachment_id).await?,
        }
    }
    Ok(note)
}

/// Each original under a new folder, without its metadata, one file in memory at a time. On a
/// failure, what was written so far comes back with the error; an image whose metadata can't be
/// read is refused on its own `files.{index}`.
async fn write_originals(
    company: &Company,
    files: Vec<NewFile>,
) -> Result<Vec<Written>, (Vec<Written>, laravel::Error)> {
    let mut written: Vec<Written> = Vec::with_capacity(files.len());
    for (index, file) in files.into_iter().enumerate() {
        let (_, content_type, extension) = file.kind;
        let bytes = match file.content {
            Content::Uploaded(upload) => upload.bytes().await.map_err(laravel::Error::from),
            Content::Bytes(bytes) => Ok(bytes),
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => return Err((written, error)),
        };
        let Ok(bytes) = images::without_metadata(content_type, bytes).await else {
            let mut errors = InvalidInput::new();
            errors.add(
                format!("files.{index}"),
                "This image can't be read. Try a JPEG, PNG or WebP file.",
            );
            return Err((written, errors.into()));
        };
        let folder = str::uuid();
        let path = format!("{}/original.{extension}", directory(company, folder));
        written.push(Written {
            name: file.name,
            kind: file.kind,
            size: bytes.len() as u64,
            folder,
        });
        if let Err(error) = storage::put(&path, bytes).await {
            return Err((written, error));
        }
    }
    Ok(written)
}

/// Queues an image's job after its upload committed. Should the queue refuse it, the image is
/// marked failed so the note stops saying "Processing…". Under the `sync` queue the job runs here,
/// and a failure that used up its tries has already run its `failed` hook.
async fn queue(attachment_id: i64) -> laravel::Result<()> {
    let job = OptimizeAttachmentImage { attachment_id };
    if let Err(error) = job.dispatch().await {
        tracing::warn!(%error, attachment_id, "An attachment's job couldn't be dispatched");
        OptimizeAttachmentImage { attachment_id }.mark_failed().await?;
    }
    Ok(())
}

fn directory(company: &Company, folder: Uuid) -> String {
    format!("companies/{}/attachments/{folder}", company.id)
}

/// Best effort: a failure is logged and leaves files behind.
async fn delete_folders(company: &Company, written: &[Written]) {
    for file in written {
        delete_folder(&directory(company, file.folder)).await;
    }
}

async fn delete_folder(directory: &str) {
    if let Err(error) = storage::delete_directory(directory).await {
        tracing::warn!(%error, %directory, "Couldn't delete an attachment's folder");
    }
}

/// The record an attachment is on: 404 when it is gone.
pub async fn target(attachment: &Attachment) -> laravel::Result<Target> {
    Target::find(attachment.record_type, attachment.record_id)
        .await?
        .ok_or_else(|| laravel::abort(404))
}

/// Refuses a user who may not open this version: another company's attachment or record (404),
/// the record's view permission (403); a removed attachment only for super admins (403); a deleted
/// one, a PDF's preview, or an image's WebP version not ready yet is 404. A PDF's view is the
/// PDF itself, shown inline.
pub async fn ensure_can_open(
    user: &User,
    company: &Company,
    attachment: &Attachment,
    version: AttachmentVersion,
) -> laravel::Result<()> {
    laravel::abort_unless(attachment.company_id == company.id, 404)?;
    target(attachment).await?.ensure_can_view(user, company).await?;
    laravel::abort_if(attachment.is_removed() && !user.is_super_admin, 403)?;
    laravel::abort_if(attachment.is_deleted(), 404)?;
    let webp = match attachment.kind {
        AttachmentKind::Image => version != AttachmentVersion::Original,
        AttachmentKind::Pdf => {
            laravel::abort_if(version == AttachmentVersion::Preview, 404)?;
            false
        }
    };
    laravel::abort_if(webp && attachment.status != AttachmentStatus::Ready, 404)
}

/// Remove: hides the attachment and keeps its files, with the record's edit permission
/// ([`Target::ensure_can_attach`], checked again from fresh grants under the attachment's lock),
/// writing `attachment.removed`. Removing a removed attachment changes nothing and writes nothing.
pub async fn remove(user: &User, company: &Company, attachment: &Attachment) -> laravel::Result<Attachment> {
    laravel::abort_unless(attachment.company_id == company.id, 404)?;
    target(attachment).await?.ensure_can_attach(user, company).await?;

    audit::transaction(async || {
        let mut attachment = locked(attachment.id).await?;
        let target = target(&attachment).await?;
        laravel::abort_unless(target.can_attach_fresh(user, company).await?, 403)?;
        if attachment.is_removed() {
            return Ok(attachment);
        }
        update!(attachment {
            removed_by: Some(user.id),
            removed_at: Some(laravel::now().timestamp())
        })
        .await?;
        audit::change(
            attachment.audit_record_on(&target),
            REMOVED,
            "Attachment",
            Some(attachment.original_name.clone()),
            None,
        )
        .await?;
        Ok(attachment)
    })
    .await
}

/// Delete for good: super admins only (403, checked again under the lock), on a removed attachment
/// not yet deleted (a validation error on `attachment` otherwise); deletes its folder after commit
/// (best effort) and keeps the row, writing `attachment.deleted`.
pub async fn delete_files(user: &User, company: &Company, attachment: &Attachment) -> laravel::Result<Attachment> {
    laravel::abort_unless(attachment.company_id == company.id, 404)?;
    laravel::abort_unless(user.is_super_admin, 403)?;

    audit::transaction(async || {
        let mut attachment = locked(attachment.id).await?;
        let still_super_admin = User::find(user.id).await?.is_some_and(|user| user.is_super_admin);
        laravel::abort_unless(still_super_admin, 403)?;
        if attachment.is_deleted() {
            invalid!(attachment => "This file is already deleted.");
        }
        if !attachment.is_removed() {
            invalid!(attachment => "Remove the file before deleting it for good.");
        }
        let target = target(&attachment).await?;
        update!(attachment {
            deleted_by: Some(user.id),
            deleted_at: Some(laravel::now().timestamp())
        })
        .await?;
        audit::change(
            attachment.audit_record_on(&target),
            DELETED,
            "Attachment",
            Some(attachment.original_name.clone()),
            None,
        )
        .await?;
        let folder = attachment.folder_path();
        db::after_commit(async move || {
            delete_folder(&folder).await;
            Ok(())
        })
        .await?;
        Ok(attachment)
    })
    .await
}

const REMOVED: &str = "attachment.removed";
const DELETED: &str = "attachment.deleted";

async fn locked(attachment_id: i64) -> laravel::Result<Attachment> {
    Attachment::locked(attachment_id)
        .await?
        .ok_or_else(|| laravel::abort(404))
}
