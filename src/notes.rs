//! Notes on a target, each company's own (even on a shared product or contact), and Ask to check,
//! a note of its own kind. Anyone who can view the record may post; a note can mention, and Ask to
//! check can name, only this company's members who can view it too ([`records::viewers_among`]). Notes
//! are never changed or deleted (a trigger refuses it) and never audited.

use laravel::db::Json;
use laravel::model::create;
use laravel::prelude::*;
use laravel::time::Timestamp;
use laravel::validation::invalid;
use serde::Serialize;

use crate::attachments::{self, AttachmentEntry};
use crate::audit;
use crate::models::{Company, Mention, Note, NoteKind, NotificationData, NotificationKind, User};
use crate::notifications;
use crate::records::{self, RecordType, Target};

pub const MAX_BODY_CHARS: usize = 5_000;
pub const MAX_MESSAGE_CHARS: usize = 500;
pub const MAX_MENTIONS: usize = 20;
/// How much of a note a mention's notification keeps.
pub const EXCERPT_CHARS: usize = 140;
/// How many notes a record page shows, newest first.
pub const LIST_LIMIT: u64 = 200;

/// Posts a note on `target` in `company` and notifies each person it mentions, except the author.
/// Refuses (403) an author who may not view the record; a mention of anyone outside
/// [`records::viewers`], more than [`MAX_MENTIONS`] of them, an empty note (spaces and zero-width
/// characters only), a NUL character or more than [`MAX_BODY_CHARS`] is a validation error
/// (`body`, `mentions`).
pub async fn post(
    author: &User,
    company: &Company,
    target: &Target,
    body: &str,
    mention_ids: &[i64],
) -> laravel::Result<Note> {
    let draft = prepare(author, company, target, body, mention_ids, Text::Required).await?;
    audit::transaction(async || publish(author, company, target, &draft).await).await
}

/// Whether a note needs text: a note with files (Sprint 16) may have none.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Text {
    Required,
    Optional,
}

/// A note checked by [`prepare`], ready for [`publish`].
pub struct Draft {
    /// Trimmed; empty only for a note with [`Text::Optional`] text.
    pub body: String,
    pub mentions: Vec<Mention>,
    /// What a mention's notification quotes: [`excerpt`] of the body. A note without text sets
    /// its own (its file names).
    pub excerpt: String,
}

/// The checks of [`post`], without saving: 403 for an author who may not view the record, then
/// the text (`body`) and who it mentions (`mentions`) as validation errors.
pub async fn prepare(
    author: &User,
    company: &Company,
    target: &Target,
    body: &str,
    mention_ids: &[i64],
    text: Text,
) -> laravel::Result<Draft> {
    target.ensure_can_view(author, company).await?;

    let body = if is_blank(body) { "" } else { body.trim() };
    if body.is_empty() && text == Text::Required {
        invalid!(body => "Write a note.");
    }
    if let Some(refusal) = refused_character(body) {
        invalid!(body => refusal);
    }
    if body.chars().count() > MAX_BODY_CHARS {
        invalid!(body => "A note may have at most 5,000 characters.");
    }
    let mut ids: Vec<i64> = Vec::with_capacity(mention_ids.len());
    for id in mention_ids {
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    if ids.len() > MAX_MENTIONS {
        invalid!(mentions => "A note may mention at most 20 people.");
    }
    let viewers = records::viewers_among(company, target, &ids).await?;
    let mut mentions = Vec::with_capacity(ids.len());
    for id in ids {
        let Some(viewer) = viewers.iter().find(|viewer| viewer.id == id) else {
            invalid!(mentions => format!(
                "You can only mention people who can see this {} in {}.",
                target.record_type().noun(),
                company.name
            ));
        };
        mentions.push(Mention {
            id: viewer.id,
            name: viewer.name.clone(),
        });
    }

    Ok(Draft {
        excerpt: excerpt(body),
        body: body.to_owned(),
        mentions,
    })
}

/// Writes a [`prepare`]d note and notifies each person it mentions, except the author. Call it
/// inside the save's `audit::transaction`.
pub async fn publish(author: &User, company: &Company, target: &Target, draft: &Draft) -> laravel::Result<Note> {
    let note = write(author, company, target, NoteKind::Note, &draft.body, &draft.mentions).await?;
    for mention in draft.mentions.iter().filter(|mention| mention.id != author.id) {
        let data = NotificationData {
            excerpt: Some(draft.excerpt.clone()),
            ..NotificationData::default()
        };
        notifications::send(
            Some(author),
            mention.id,
            company,
            NotificationKind::Mentioned,
            target,
            data,
        )
        .await?;
    }
    Ok(note)
}

/// Ask to check: a `check_request` note naming `person_id` ("Ana asked Ben to check: …") and
/// their notification. The person must be one of [`records::viewers`] and not the author; the
/// message is optional, up to [`MAX_MESSAGE_CHARS`]. Errors on `user_id` and `message`.
pub async fn request_check(
    author: &User,
    company: &Company,
    target: &Target,
    person_id: i64,
    message: &str,
) -> laravel::Result<Note> {
    target.ensure_can_view(author, company).await?;

    let message = if is_blank(message) { "" } else { message.trim() };
    if let Some(refusal) = refused_character(message) {
        invalid!(message => refusal);
    }
    if message.chars().count() > MAX_MESSAGE_CHARS {
        invalid!(message => "The message may have at most 500 characters.");
    }
    if person_id == author.id {
        invalid!(user_id => "Choose someone other than yourself.");
    }
    let viewers = records::viewers_among(company, target, &[person_id]).await?;
    let Some(person) = viewers.into_iter().next() else {
        invalid!(user_id => format!(
            "Choose someone who can see this {} in {}.",
            target.record_type().noun(),
            company.name
        ));
    };
    if asked_recently(author, company, target, person.id).await? {
        invalid!(user_id => format!(
            "You already asked {} to check this a few minutes ago.",
            person.name
        ));
    }
    let mentions = [Mention {
        id: person.id,
        name: person.name.clone(),
    }];

    audit::transaction(async || {
        let note = write(author, company, target, NoteKind::CheckRequest, message, &mentions).await?;
        let data = NotificationData {
            message: (!message.is_empty()).then(|| message.to_owned()),
            ..NotificationData::default()
        };
        notifications::send(
            Some(author),
            person.id,
            company,
            NotificationKind::CheckRequested,
            target,
            data,
        )
        .await?;
        Ok(note)
    })
    .await
}

/// Why `text` can't be saved, if it can't: Postgres text can't hold a NUL (a field error instead
/// of a database error), and bidi overrides and isolates (U+202A–U+202E, U+2066–U+2069) could make
/// a note or a notification read differently from what was written ("Trojan Source"). The plain
/// direction marks U+200E and U+200F stay allowed.
pub fn refused_character(text: &str) -> Option<&'static str> {
    if text.contains('\0') {
        return Some("The text has a character that can't be saved (NUL).");
    }
    if text
        .chars()
        .any(|c| matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
    {
        return Some("The text has a hidden text direction character that can't be saved.");
    }
    None
}

/// How long the same person may not be asked again about the same record by the same author.
pub const REPEAT_ASK_MINUTES: i64 = 10;

/// Whether `author` asked `person_id` to check `target` in `company` in the last
/// [`REPEAT_ASK_MINUTES`].
async fn asked_recently(author: &User, company: &Company, target: &Target, person_id: i64) -> laravel::Result<bool> {
    let since = laravel::now().minus(REPEAT_ASK_MINUTES.minutes()).timestamp();
    let recent = Note::query()
        .filter(
            Note::company_id.eq(company.id)
                & Note::record_type.eq(target.record_type())
                & Note::record_id.eq(target.id())
                & Note::kind.eq(NoteKind::CheckRequest)
                & Note::user_id.eq(author.id)
                & Note::created_at.gt(since),
        )
        .get()
        .await?;
    Ok(recent
        .iter()
        .any(|note| note.mentions.0.iter().any(|mention| mention.id == person_id)))
}

/// Spaces, line breaks and zero-width characters only: nothing anyone would see.
pub fn is_blank(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_whitespace() || matches!(c, '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}'))
}

async fn write(
    author: &User,
    company: &Company,
    target: &Target,
    kind: NoteKind,
    body: &str,
    mentions: &[Mention],
) -> laravel::Result<Note> {
    create!(Note {
        company_id: company.id,
        record_type: target.record_type(),
        record_id: target.id(),
        kind: kind,
        body: body.to_owned(),
        mentions: Json(mentions.to_vec()),
        user_id: Some(author.id),
        user_name: author.name.clone(),
        created_at: laravel::now().timestamp(),
    })
    .await
}

/// The note on one line, cut to [`EXCERPT_CHARS`] with "…".
pub fn excerpt(body: &str) -> String {
    let flat = body.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(EXCERPT_CHARS) {
        Some((end, _)) => format!("{}…", flat[..end].trim_end()),
        None => flat,
    }
}

/// A note as the record page's timeline shows it (`Note` in `types/notes.ts`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteEntry {
    pub id: i64,
    pub kind: NoteKind,
    pub body: String,
    pub mentions: Vec<Mention>,
    pub user_name: String,
    pub created_at: Timestamp,
    /// This company's files posted with it, in upload order; empty when it has none.
    pub attachments: Vec<AttachmentEntry>,
}

impl From<Note> for NoteEntry {
    fn from(note: Note) -> Self {
        NoteEntry {
            id: note.id,
            kind: note.kind,
            body: note.body,
            mentions: note.mentions.0,
            user_name: note.user_name,
            created_at: note.created_at,
            attachments: Vec::new(),
        }
    }
}

/// The company's notes on a target, newest first, at most [`LIST_LIMIT`], each with its
/// attachments: never another company's, even on a shared product or contact.
pub async fn for_record(company_id: i64, record_type: RecordType, record_id: i64) -> laravel::Result<Vec<NoteEntry>> {
    let notes = Note::query()
        .filter(Note::company_id.eq(company_id) & Note::record_type.eq(record_type) & Note::record_id.eq(record_id))
        .order_by(Note::id.desc())
        .limit(LIST_LIMIT)
        .get()
        .await?;
    let ids: Vec<i64> = notes.iter().map(|note| note.id).collect();
    let mut attachments = attachments::for_notes(company_id, &ids).await?;
    Ok(notes
        .into_iter()
        .map(|note| {
            let id = note.id;
            NoteEntry {
                attachments: attachments.remove(&id).unwrap_or_default(),
                ..NoteEntry::from(note)
            }
        })
        .collect())
}
