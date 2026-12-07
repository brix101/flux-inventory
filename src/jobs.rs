//! Queued jobs. Each use of the image optimizer gets its own small job.

use laravel::db;
use laravel::model::update;
use laravel::queue::{Queueable, job};
use laravel::storage;
use laravel::stream::TryStreamExt;

use crate::audit::{self, Audited};
use crate::images;
use crate::models::{ImageSize, Product};

const IMAGE_FAILED: &str = "product.image_failed";

/// Writes the 96 and 512 px versions of an uploaded product image, then shows it: the product's
/// `image_pending_version` becomes its `image_version`, and the original and the previous version
/// are deleted. An upload that is no longer pending (a newer one, or Remove image, came after it)
/// only deletes its own folder.
///
/// Safe to run again: a retry after its commit, or a redelivery, finds its version already shown
/// and does nothing. The folder of the version shown is never deleted.
///
/// It touches untracked columns only, so it writes no history: the upload already did.
#[derive(Queueable)]
pub struct OptimizeProductImage {
    pub product_id: i64,
    pub version: String,
}

/// Where an upload stands against its product.
enum Upload {
    /// The product shows it: the work is done.
    Shown,
    Pending,
    /// A newer upload or a removal replaced it, or the product is gone.
    Replaced,
}

#[job(
    name = "products.optimize_image",
    tries = 3,
    backoff = [10.seconds(), 1.minutes()],
    timeout = 2.minutes(),
)]
impl OptimizeProductImage {
    async fn handle(self) -> laravel::Result<()> {
        let folder = Product::image_folder(self.product_id, &self.version);
        match self.upload().await? {
            Upload::Shown => return Ok(()),
            Upload::Replaced => {
                delete_folder(self.product_id, &self.version).await;
                return Ok(());
            }
            Upload::Pending => {}
        }
        // Still pending without its original: fail, so the `failed` hook drops the upload.
        let original = original_in(&folder)
            .await?
            .ok_or_else(|| laravel::Error::msg(format!("No uploaded original in {folder}")))?;

        let sizes = ImageSize::ALL.map(ImageSize::pixels);
        images::optimize(&original, &folder, &sizes).await?;

        audit::transaction(async || {
            let Some(mut product) = locked(self.product_id).await? else {
                return delete_after_commit(self.product_id, self.version.clone()).await;
            };
            if self.is_shown_by(&product) {
                return Ok(());
            }
            if product.image_pending_version.as_deref() != Some(self.version.as_str()) {
                return delete_after_commit(self.product_id, self.version.clone()).await;
            }

            let previous = product.image_version.clone();
            update!(product {
                image_version: Some(self.version.clone()),
                image_pending_version: None::<String>,
            })
            .await?;

            let original = original.clone();
            db::after_commit(async move || {
                if let Err(error) = storage::delete(&original).await {
                    tracing::warn!(%error, path = %original, "Couldn't delete an optimized image's original");
                }
                Ok(())
            })
            .await?;
            if let Some(previous) = previous {
                delete_after_commit(self.product_id, previous).await?;
            }
            Ok(())
        })
        .await
    }

    /// Out of tries: drop the upload, so the product page stops saying "Processing image…".
    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        self.drop_upload().await
    }
}

impl OptimizeProductImage {
    /// Clears the product's pending upload if it is still this one, noting in its history that the
    /// image couldn't be processed, and deletes the upload's folder. Does nothing to the image the
    /// product shows, even when it is this version.
    pub async fn drop_upload(&self) -> laravel::Result<()> {
        audit::transaction(async || {
            let product = locked(self.product_id).await?;
            if product.as_ref().is_some_and(|product| self.is_shown_by(product)) {
                return Ok(());
            }
            if let Some(mut product) = product
                && product.image_pending_version.as_deref() == Some(self.version.as_str())
            {
                update!(product {
                    image_pending_version: None::<String>
                })
                .await?;
                audit::change(
                    product.audit_record().await?,
                    IMAGE_FAILED,
                    "Image",
                    None,
                    Some("couldn't be processed".to_owned()),
                )
                .await?;
            }
            delete_after_commit(self.product_id, self.version.clone()).await
        })
        .await
    }

    /// Whether the product still waits for this upload.
    pub(crate) async fn is_pending(&self) -> laravel::Result<bool> {
        Ok(matches!(self.upload().await?, Upload::Pending))
    }

    async fn upload(&self) -> laravel::Result<Upload> {
        let product = Product::query().filter(Product::id.eq(self.product_id)).first().await?;
        Ok(match product {
            Some(product) if self.is_shown_by(&product) => Upload::Shown,
            Some(product) if product.image_pending_version.as_deref() == Some(self.version.as_str()) => Upload::Pending,
            _ => Upload::Replaced,
        })
    }

    fn is_shown_by(&self, product: &Product) -> bool {
        product.image_version.as_deref() == Some(self.version.as_str())
    }
}

async fn locked(product_id: i64) -> laravel::Result<Option<Product>> {
    Product::query()
        .filter(Product::id.eq(product_id))
        .lock_for_update()
        .first()
        .await
}

/// The uploaded original in a version folder (`original.jpg`, `original.png`, ..), if it's there.
async fn original_in(folder: &str) -> laravel::Result<Option<String>> {
    let files: Vec<String> = storage::files(folder)?.try_collect().await?;
    Ok(files.into_iter().find(|path| {
        path.rsplit('/')
            .next()
            .is_some_and(|name| name.starts_with("original."))
    }))
}

/// Deletes an image version's folder once the save commits, so a failed save keeps the files it
/// points at. The data is already committed by then, so a failed delete only leaves files behind:
/// it is logged, and never fails the save or the job.
pub(crate) async fn delete_after_commit(product_id: i64, version: String) -> laravel::Result<()> {
    db::after_commit(async move || {
        delete_folder(product_id, &version).await;
        Ok(())
    })
    .await
}

/// Deletes an image version's folder, then the product's own folder if nothing is left in it.
/// Best effort: a failure is logged and leaves files behind.
pub(crate) async fn delete_folder(product_id: i64, version: &str) {
    let folder = Product::image_folder(product_id, version);
    if let Err(error) = storage::delete_directory(&folder).await {
        tracing::warn!(%error, %folder, "Couldn't delete an image folder");
        return;
    }
    if let Err(error) = delete_images_folder_if_empty(product_id).await {
        tracing::warn!(%error, product_id, "Couldn't delete an empty product image folder");
    }
}

/// An upload writes its original under the product's row lock, so holding that lock here means
/// no upload can land in the folder between the check and the delete.
async fn delete_images_folder_if_empty(product_id: i64) -> laravel::Result<()> {
    db::transaction(async |_| {
        locked(product_id).await?;
        let folder = Product::images_folder(product_id);
        let directories: Vec<String> = storage::directories(&folder)?.try_collect().await?;
        let files: Vec<String> = storage::files(&folder)?.try_collect().await?;
        if directories.is_empty() && files.is_empty() {
            storage::delete_directory(&folder).await?;
        }
        Ok(())
    })
    .await
}
