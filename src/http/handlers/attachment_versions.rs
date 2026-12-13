//! Opening an attachment (`GET /{company}/attachments/{attachment}/{preview|view|original}`):
//! the record's view permission (`attachments::ensure_can_open`), `private, no-store`, `nosniff`
//! and `Cross-Origin-Resource-Policy: same-origin`. An image's preview and view are its WebP versions; a PDF's view is the PDF inline;
//! the original downloads under its original name.

use laravel::auth::Authenticated;
use laravel::prelude::*;
use laravel::storage;
use serde::Deserialize;

use crate::attachments;
use crate::models::{Attachment, AttachmentKind, AttachmentVersion, Company, User};

#[derive(Deserialize)]
pub struct VersionParams {
    version: AttachmentVersion,
}

/// The attachment comes through the company's scoped binding: another company's is 404, as is
/// a missing file on disk.
pub async fn show(
    user: Authenticated<User>,
    company: Company,
    attachment: Attachment,
    Params(params): Params<VersionParams>,
) -> laravel::Result<Response> {
    attachments::ensure_can_open(&user, &company, &attachment, params.version).await?;

    let file = match (params.version, attachment.kind) {
        (AttachmentVersion::Original, _) => storage::download(&attachment.original_path())?
            .name(&attachment.original_name)
            .content_type(&attachment.content_type),
        (AttachmentVersion::View, AttachmentKind::Pdf) => storage::response(&attachment.original_path())?
            .name(&attachment.original_name)
            .content_type("application/pdf"),
        (AttachmentVersion::Preview, _) => {
            storage::response(&attachment.webp_path(Attachment::PREVIEW_SIZE))?.content_type("image/webp")
        }
        (AttachmentVersion::View, AttachmentKind::Image) => {
            storage::response(&attachment.webp_path(Attachment::VIEW_SIZE))?.content_type("image/webp")
        }
    };
    let response = file
        .with_header("cache-control", "private, no-store")
        .with_header("x-content-type-options", "nosniff")
        .with_header("cross-origin-resource-policy", "same-origin");
    // The file response's `sandbox` policy keeps browsers' PDF viewers from showing the file, so
    // an inline PDF gets one that still loads nothing, can't be framed, and posts nowhere.
    Ok(
        if params.version == AttachmentVersion::View && attachment.kind == AttachmentKind::Pdf {
            response.with_header("content-security-policy", PDF_POLICY)
        } else {
            response
        },
    )
}

const PDF_POLICY: &str = "default-src 'none'; frame-ancestors 'none'; form-action 'none'; base-uri 'none'";
