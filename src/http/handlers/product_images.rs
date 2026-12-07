//! A product's main image, shared by every company: uploading or removing it needs
//! `catalog:edit`, seeing it `products:view`. Uploads are optimized by `OptimizeProductImage`;
//! only its WebP versions are ever served, never the original.

use laravel::auth::Authenticated;
use laravel::db::AfterCommitError;
use laravel::http::UploadedFile;
use laravel::inertia;
use laravel::model::update;
use laravel::prelude::*;
use laravel::validation::{ValidatesRequest, invalid};
use laravel::{storage, str};
use serde::Deserialize;

use crate::access::Permission;
use crate::audit::{self, Audited};
use crate::images;
use crate::jobs::{OptimizeProductImage, delete_after_commit};
use crate::models::{Company, CompanyPolicy, ImageSize, Product, User};

const IMAGE_CHANGED: &str = "product.image_changed";
const IMAGE_REMOVED: &str = "product.image_removed";

/// `mimes` rather than `image`, which also takes GIF and BMP. Both check the content, so a text
/// file named `.jpg` and an SVG are refused.
#[laravel::input]
pub struct ImageUpload {
    #[validate(required, mimes("image/jpeg", "image/png", "image/webp"), max_kilobytes(5120))]
    image: UploadedFile,
}

/// Someone who may not change the catalog is refused before the file is checked.
impl ValidatesRequest for ImageUpload {
    async fn authorize(request: &Request) -> laravel::Result<bool> {
        let Some(user) = request.user::<User>().await? else {
            return Ok(false);
        };
        let company: Company = request.model("company").await?;
        user.can(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
            .await
    }
}

#[derive(Deserialize)]
pub struct ImageParams {
    size: ImageSize,
}

#[laravel::query]
pub struct ImageQuery {
    v: Option<String>,
}

pub async fn show(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    Params(params): Params<ImageParams>,
    Query(query): Query<ImageQuery>,
) -> laravel::Result<Response> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::ProductsView))
        .await?;
    let Some(version) = product.image_version.as_deref() else {
        return Err(laravel::abort(404));
    };

    let path = format!(
        "{}/{}",
        Product::image_folder(product.id, version),
        params.size.file_name()
    );
    // The URL names its version, so the current one never changes; an old URL may show a newer
    // image, so the browser asks again each time. `private`: the web group sets cookies.
    let cache = if query.v.as_deref() == Some(version) {
        "private, max-age=31536000, immutable"
    } else {
        "private, no-cache"
    };

    Ok(storage::response(&path)?
        .content_type("image/webp")
        .with_header("cache-control", cache))
}

pub async fn store(
    user: Authenticated<User>,
    company: Company,
    product: Product,
    Valid(form): Valid<ImageUpload>,
) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;
    let Ok((width, height)) = images::dimensions(form.image.path().to_path_buf()).await else {
        invalid!(image => "This image can't be read. Try a JPEG, PNG or WebP file.");
    };
    if width > images::MAX_SIDE || height > images::MAX_SIDE {
        invalid!(image => "The image may be at most 10,000 pixels on each side.");
    }
    if u64::from(width) * u64::from(height) > images::MAX_PIXELS {
        invalid!(image => "The image may be at most 40 megapixels.");
    }

    let version = str::uuid().to_string();
    let folder = Product::image_folder(product.id, &version);
    let extension = form.image.extension().unwrap_or("jpg");

    let saved = audit::transaction(async || {
        let mut product = locked(product.id).await?;
        // Stored under the row lock, so the job's cleanup of an empty product folder can't race it.
        form.image.store_as(&folder, format!("original.{extension}")).await?;
        // An upload still processing is left to its job, which sees it lost and deletes its folder.
        update!(product {
            image_pending_version: Some(version.clone())
        })
        .await?;
        audit::change(
            product.audit_record().await?,
            IMAGE_CHANGED,
            "Image",
            None,
            Some("changed".to_owned()),
        )
        .await?;
        OptimizeProductImage {
            product_id: product.id,
            version: version.clone(),
        }
        .dispatch()
        .await?;
        Ok(())
    })
    .await;
    match saved {
        Ok(()) => {}
        Err(error) if error.is::<AfterCommitError>() => {
            let job = OptimizeProductImage {
                product_id: product.id,
                version,
            };
            if !queue_again(&job, error).await? {
                inertia::flash(
                    "error",
                    format!("The image for {} couldn't be processed.", product.name),
                )?;
                return Ok(Redirect::back());
            }
        }
        Err(error) => {
            if let Err(cleanup) = storage::delete_directory(&folder).await {
                tracing::warn!(error = %cleanup, %folder, "Couldn't delete a failed upload's folder");
            }
            return Err(error);
        }
    }

    inertia::flash("toast", format!("Image uploaded for {}.", product.name))?;
    Ok(Redirect::back())
}

/// The upload committed but its job didn't reach the queue (`failed` is the push's error). The
/// docs say to dispatch again rather than save again; if that fails too, the upload is dropped so
/// the page doesn't wait for it forever, and the push's error is returned. Under the `sync` queue
/// the job itself ran and failed (its `failed` hook already dropped the upload): that is `false`.
async fn queue_again(job: &OptimizeProductImage, failed: laravel::Error) -> laravel::Result<bool> {
    if !job.is_pending().await? {
        tracing::warn!(error = %failed, "An uploaded image's job failed when it was dispatched");
        return Ok(false);
    }
    let again = OptimizeProductImage {
        product_id: job.product_id,
        version: job.version.clone(),
    };
    if let Err(error) = again.dispatch().await {
        tracing::warn!(%error, "Dispatching an uploaded image's job again failed");
        if let Err(error) = job.drop_upload().await {
            tracing::warn!(%error, "Couldn't drop an upload whose job never queued");
        }
        return Err(failed);
    }
    Ok(true)
}

pub async fn destroy(user: Authenticated<User>, company: Company, product: Product) -> laravel::Result<Redirect> {
    user.authorize(CompanyPolicy::allows, (&company, &Permission::CatalogEdit))
        .await?;

    audit::transaction(async || {
        let mut product = locked(product.id).await?;
        let versions: Vec<String> = [&product.image_version, &product.image_pending_version]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        if versions.is_empty() {
            return Ok(());
        }

        update!(product {
            image_version: None::<String>,
            image_pending_version: None::<String>,
        })
        .await?;
        audit::change(
            product.audit_record().await?,
            IMAGE_REMOVED,
            "Image",
            None,
            Some("removed".to_owned()),
        )
        .await?;
        for version in versions {
            delete_after_commit(product.id, version).await?;
        }
        Ok(())
    })
    .await?;

    inertia::flash("toast", format!("Image removed from {}.", product.name))?;
    Ok(Redirect::back())
}

async fn locked(product_id: i64) -> laravel::Result<Product> {
    Product::query()
        .filter(Product::id.eq(product_id))
        .lock_for_update()
        .first_or_fail()
        .await
}
