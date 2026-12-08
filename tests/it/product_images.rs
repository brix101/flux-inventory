use std::io::Cursor;

use crate::support::{
    assert_cannot_reach, entries, join, manager_of, page_history, product, put_in_groups, two_companies,
};
use app::jobs::OptimizeProductImage;
use app::models::{Product, User};
use image::{DynamicImage, ImageFormat, RgbImage};
use laravel::http::client::Attachment;
use laravel::queue;
use laravel::storage;
use laravel::stream::TryStreamExt;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::Value;

/// A JPEG photo-like gradient of this size.
fn jpeg(width: u32, height: u32) -> Vec<u8> {
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x * 255 / width) as u8, (y * 255 / height) as u8, 90])
    }));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Jpeg).unwrap();
    bytes.into_inner()
}

/// A PNG of random-looking pixels, which doesn't compress: about `width * height * 3` bytes.
fn noise_png(width: u32, height: u32) -> Vec<u8> {
    let mut state: u32 = 2_463_534_242;
    let image = DynamicImage::ImageRgb8(RgbImage::from_fn(width, height, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        let [r, g, b, _] = state.to_le_bytes();
        image::Rgb([r, g, b])
    }));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn photo() -> Attachment {
    Attachment::from_data(jpeg(800, 600), "photo.jpg")
}

fn product_url(code: &str, product: &Product) -> String {
    format!("/{code}/products/{}", product.id)
}

fn image_url(code: &str, product: &Product) -> String {
    format!("/{code}/products/{}/image", product.id)
}

async fn upload(app: &Application, user: &User, code: &str, product: &Product, file: Attachment) -> TestResponse {
    app.post(image_url(code, product))
        .acting_as(user)
        .from(&product_url(code, product))
        .attach("image", file)
        .await
}

async fn reload(product: &Product) -> laravel::Result<Product> {
    Product::find_or_fail(product.id).await
}

fn folder(product: &Product, version: &str) -> String {
    Product::image_folder(product.id, version)
}

async fn dimensions(path: &str) -> (u32, u32) {
    let bytes = storage::get(path).await.expect("the file is on the disk");
    let image = image::load_from_memory_with_format(&bytes, ImageFormat::WebP).expect("a WebP image");
    (image.width(), image.height())
}

#[laravel::test]
async fn the_job_writes_both_sizes_as_webp_and_deletes_the_original(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(
        &app,
        &ana,
        "alpha",
        &bolt,
        Attachment::from_data(jpeg(4000, 3000), "big.jpg"),
    )
    .await
    .assert_redirect_back_without_errors();

    let bolt = reload(&bolt).await?;
    let version = bolt.image_version.clone().expect("the image shows once the job ran");
    assert_eq!(bolt.image_pending_version, None);
    let folder = folder(&bolt, &version);
    disk.assert_missing(&format!("{folder}/original.jpg")).await;
    assert_eq!(dimensions(&format!("{folder}/512.webp")).await, (512, 384));
    assert_eq!(dimensions(&format!("{folder}/96.webp")).await, (96, 72));

    Ok(())
}

#[laravel::test]
async fn a_small_image_is_not_enlarged(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(&app, &ana, "alpha", &bolt, Attachment::fake_image("tiny.png", 50, 50))
        .await
        .assert_redirect_back_without_errors();

    let bolt = reload(&bolt).await?;
    let folder = folder(&bolt, bolt.image_version.as_deref().unwrap());
    assert_eq!(dimensions(&format!("{folder}/512.webp")).await, (50, 50));
    assert_eq!(dimensions(&format!("{folder}/96.webp")).await, (50, 50));

    Ok(())
}

#[laravel::test]
async fn svg_gif_text_and_oversized_files_are_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let big = noise_png(1700, 1700);
    assert!(big.len() > 8_000_000, "an 8 MB image, got {} bytes", big.len());

    // Each refused by the rule meant for it (the type by content, then the size), not by the
    // optimizer failing to read it later.
    let refused = [
        (
            Attachment::from_path("tests/fixtures/drawing.svg"),
            "must be a file of type",
        ),
        (
            Attachment::from_path("tests/fixtures/pixel.gif"),
            "must be a file of type",
        ),
        (
            Attachment::from_data("not a photo at all", "photo.jpg"),
            "must be a file of type",
        ),
        (Attachment::from_data(big, "huge.png"), "5120"),
    ];
    for (file, message) in refused {
        app.post(image_url("alpha", &bolt))
            .acting_as(&ana)
            .header("accept", "application/json")
            .attach("image", file)
            .await
            .assert_invalid_messages(&[("image", message)]);
    }

    let bolt = reload(&bolt).await?;
    assert_eq!((bolt.image_version, bolt.image_pending_version), (None, None));
    let stored: Vec<String> = storage::all_files("products")?.try_collect().await?;
    assert!(stored.is_empty(), "nothing stored: {stored:?}");
    assert!(
        entries("product", bolt.id)
            .await?
            .iter()
            .all(|entry| entry.event != "product.image_changed")
    );

    Ok(())
}

#[laravel::test]
async fn an_image_over_10000_pixels_a_side_is_refused(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(
        &app,
        &ana,
        "alpha",
        &bolt,
        Attachment::fake_image("strip.png", 10_001, 10),
    )
    .await
    .assert_redirect_back_with_errors(&["image"]);
    app.post(image_url("alpha", &bolt))
        .acting_as(&ana)
        .header("accept", "application/json")
        .attach("image", Attachment::fake_image("strip.png", 10_001, 10))
        .await
        .assert_invalid_messages(&[("image", "at most 10,000 pixels")]);
    assert_eq!(reload(&bolt).await?.image_pending_version, None);

    Ok(())
}

#[laravel::test]
async fn changing_or_removing_needs_catalog_edit(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    // Inventory User sees products but can't edit the shared catalog.
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_user"]).await?;

    upload(&app, &s.alpha_user, "alpha", &bolt, photo())
        .await
        .assert_forbidden();
    app.delete(image_url("alpha", &bolt))
        .acting_as(&s.alpha_user)
        .await
        .assert_forbidden();
    assert_eq!(reload(&bolt).await?.image_pending_version, None);

    // Catalog edit in Beta is enough for a product Alpha owns: the catalog is shared.
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@images.test").await?;
    upload(&app, &ben, "beta", &bolt, photo())
        .await
        .assert_redirect_back_without_errors();
    assert!(reload(&bolt).await?.image_version.is_some());

    Ok(())
}

#[laravel::test]
async fn the_same_image_url_works_in_every_company_its_users_belong_to(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    join(&s.beta, &ana).await?;
    put_in_groups(&s.beta, &ana, &["inventory_user"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_version.unwrap();

    for code in ["alpha", "beta"] {
        app.get(format!("{}/512?v={version}", image_url(code, &bolt)))
            .acting_as(&ana)
            .await
            .assert_ok()
            .assert_header("content-type", "image/webp")
            .assert_header("x-content-type-options", "nosniff");
    }

    Ok(())
}

#[laravel::test]
async fn another_companys_image_and_upload_are_out_of_reach(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@images.test").await?;
    let bolt = product(&s.beta, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ben, "beta", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_version.unwrap();

    // Ana belongs to Alpha only.
    assert_cannot_reach(&app, &ana, &format!("{}/96?v={version}", image_url("beta", &bolt))).await;
    upload(&app, &ana, "beta", &bolt, photo()).await.assert_forbidden();
    app.delete(image_url("beta", &bolt))
        .acting_as(&ana)
        .await
        .assert_forbidden();
    assert_eq!(reload(&bolt).await?.image_version, Some(version));

    Ok(())
}

#[laravel::test]
async fn seeing_an_image_needs_products_view(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let url = format!("{}/96", image_url("alpha", &bolt));

    // A member with no groups.
    app.get(&url).acting_as(&s.alpha_user).await.assert_forbidden();
    put_in_groups(&s.alpha, &s.alpha_user, &["viewer"]).await?;
    app.get(&url).acting_as(&s.alpha_user).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn only_the_two_sizes_are_served(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    // No image yet: a 404, and React shows the placeholder.
    app.get(format!("{}/96", image_url("alpha", &bolt)))
        .acting_as(&ana)
        .await
        .assert_not_found();

    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    for size in ["300", "original", "0"] {
        app.get(format!("{}/{size}", image_url("alpha", &bolt)))
            .acting_as(&ana)
            .await
            .assert_not_found();
    }

    Ok(())
}

#[laravel::test]
async fn list_rows_carry_only_the_small_image(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    product(&s.alpha, "Hex nut M8", "HN-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_version.unwrap();

    let page = app
        .get("/alpha/products")
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia();
    let rows = page.prop("products.data").and_then(Value::as_array).cloned().unwrap();
    let url_of = |name: &str| {
        rows.iter()
            .find(|row| row["name"] == name)
            .map(|row| row["imageUrl"].clone())
            .unwrap()
    };
    assert_eq!(
        url_of("Hex bolt M8"),
        format!("/alpha/products/{}/image/96?v={version}", bolt.id)
    );
    assert_eq!(url_of("Hex nut M8"), Value::Null);
    for row in &rows {
        let url = row["imageUrl"].as_str().unwrap_or("/image/96?v=");
        assert!(url.contains("/image/96?v="), "rows carry only the small image: {url}");
    }

    let page = app
        .get(product_url("alpha", &bolt))
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_inertia();
    assert_eq!(
        page.prop("product.imageUrl"),
        Some(&Value::from(format!(
            "/alpha/products/{}/image/512?v={version}",
            bolt.id
        )))
    );
    assert_eq!(page.prop("product.imagePending"), Some(&Value::Bool(false)));

    Ok(())
}

#[laravel::test]
async fn replacing_deletes_the_old_folder_and_changes_the_version(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let first = reload(&bolt).await?.image_version.unwrap();

    upload(
        &app,
        &ana,
        "alpha",
        &bolt,
        Attachment::fake_image("other.png", 300, 200),
    )
    .await
    .assert_redirect_back_without_errors();

    let second = reload(&bolt).await?.image_version.unwrap();
    assert_ne!(first, second);
    disk.assert_missing(&format!("{}/96.webp", folder(&bolt, &first))).await;
    disk.assert_exists(&format!("{}/96.webp", folder(&bolt, &second))).await;

    // The old URL still answers (with the new image), but must not be cached for good.
    app.get(format!("{}/96?v={first}", image_url("alpha", &bolt)))
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_header("cache-control", "private, no-cache");
    app.get(format!("{}/96?v={second}", image_url("alpha", &bolt)))
        .acting_as(&ana)
        .await
        .assert_ok()
        .assert_header("cache-control", "private, max-age=31536000, immutable");

    Ok(())
}

#[laravel::test]
async fn removing_clears_the_image_and_writes_history(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_version.unwrap();

    app.delete(image_url("alpha", &bolt))
        .acting_as(&ana)
        .from(&product_url("alpha", &bolt))
        .await
        .assert_redirect_back();

    let bolt = reload(&bolt).await?;
    assert_eq!(
        (bolt.image_version.clone(), bolt.image_pending_version.clone()),
        (None, None)
    );
    disk.assert_missing(&format!("{}/96.webp", folder(&bolt, &version)))
        .await;
    let logs = entries("product", bolt.id).await?;
    let removed = logs.last().unwrap();
    assert_eq!(removed.event, "product.image_removed");
    assert_eq!(removed.user_name, "Ana Reyes");
    assert_eq!(removed.changes.0.len(), 1);
    assert_eq!(removed.changes.0[0].field, "Image");
    assert_eq!(removed.changes.0[0].new.as_deref(), Some("removed"));
    app.get(format!("{}/96", image_url("alpha", &bolt)))
        .acting_as(&ana)
        .await
        .assert_not_found();

    // Removing again changes nothing and writes nothing.
    app.delete(image_url("alpha", &bolt))
        .acting_as(&ana)
        .await
        .assert_redirect();
    assert_eq!(entries("product", bolt.id).await?.len(), logs.len());

    Ok(())
}

#[laravel::test]
async fn an_upload_writes_one_entry_that_every_company_shows(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    let before = entries("product", bolt.id).await?.len();

    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();

    // The job ran too (sync queue): it writes nothing.
    let logs = entries("product", bolt.id).await?;
    assert_eq!(logs.len(), before + 1, "one upload, one entry");
    let entry = &logs[before];
    assert_eq!(entry.event, "product.image_changed");
    assert_eq!(entry.user_name, "Ana Reyes");
    assert_eq!(entry.company_id, Some(s.alpha.id));
    assert_eq!(entry.owner_company_id, Some(s.alpha.id));
    assert_eq!(entry.changes.0[0].field, "Image");
    assert_eq!(entry.changes.0[0].new.as_deref(), Some("changed"));

    let history = page_history(&app, &ben, product_url("beta", &bolt)).await;
    assert!(
        history.iter().any(|entry| entry["event"] == "product.image_changed"),
        "Beta's product page shows Alpha's upload: {history:?}"
    );

    Ok(())
}

#[laravel::test]
async fn a_change_from_beta_shows_in_the_owners_audit_log(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let ben = manager_of(&s.beta, "Ben Cruz", "ben@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(&app, &ben, "beta", &bolt, photo()).await.assert_redirect();

    let entry = entries("product", bolt.id).await?.pop().unwrap();
    assert_eq!(entry.event, "product.image_changed");
    assert_eq!(
        (entry.company_id, entry.owner_company_id),
        (Some(s.beta.id), Some(s.alpha.id))
    );
    for (user, code) in [(&ana, "alpha"), (&ben, "beta")] {
        let page = app
            .get(format!("/{code}/settings/audit?event=product.image_changed"))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia();
        let rows = page.prop("entries.data").and_then(Value::as_array).cloned().unwrap();
        assert_eq!(rows.len(), 1, "{code}'s Audit log lists the change once");
    }

    Ok(())
}

#[laravel::test]
async fn a_second_upload_before_the_first_job_runs_wins(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;

    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let first = reload(&bolt).await?.image_pending_version.unwrap();
    upload(
        &app,
        &ana,
        "alpha",
        &bolt,
        Attachment::fake_image("second.png", 120, 80),
    )
    .await
    .assert_redirect();
    let second = reload(&bolt).await?.image_pending_version.unwrap();
    assert_ne!(first, second);
    queue.assert_pushed_times::<OptimizeProductImage>(2);

    // Not shown yet: the product page says "Processing image…".
    let page = app
        .get(product_url("alpha", &bolt))
        .acting_as(&ana)
        .await
        .assert_inertia();
    assert_eq!(page.prop("product.imagePending"), Some(&Value::Bool(true)));
    assert_eq!(page.prop("product.imageUrl"), Some(&Value::Null));

    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: first.clone(),
    })
    .await
    .assert_succeeded();
    let after_first = reload(&bolt).await?;
    assert_eq!(after_first.image_version, None, "the older upload never shows");
    assert_eq!(after_first.image_pending_version.as_deref(), Some(second.as_str()));
    disk.assert_missing(&format!("{}/original.jpg", folder(&bolt, &first)))
        .await;

    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version: second.clone(),
    })
    .await
    .assert_succeeded();
    let bolt = reload(&bolt).await?;
    assert_eq!(bolt.image_version.as_deref(), Some(second.as_str()));
    assert_eq!(bolt.image_pending_version, None);
    let files: Vec<String> = storage::all_files("products")?.try_collect().await?;
    let mut files: Vec<&str> = files.iter().map(String::as_str).collect();
    files.sort_unstable();
    assert_eq!(
        files,
        [
            format!("{}/512.webp", folder(&bolt, &second)),
            format!("{}/96.webp", folder(&bolt, &second)),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn a_job_that_fails_for_good_drops_its_upload(app: Application) -> laravel::Result<()> {
    let disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_pending_version.unwrap();

    // What the `failed` hook runs once the tries are used up.
    OptimizeProductImage {
        product_id: bolt.id,
        version: version.clone(),
    }
    .drop_upload()
    .await?;

    assert_eq!(reload(&bolt).await?.image_pending_version, None);
    disk.assert_missing(&format!("{}/original.jpg", folder(&bolt, &version)))
        .await;

    Ok(())
}

#[laravel::test]
async fn a_signed_out_image_request_gets_401_and_is_not_where_login_lands(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let s = two_companies().await?;
    put_in_groups(&s.alpha, &s.alpha_user, &["inventory_manager"]).await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &s.alpha_user, "alpha", &bolt, photo())
        .await
        .assert_redirect();

    let request = app
        .get(format!("{}/96", image_url("alpha", &bolt)))
        .header("sec-fetch-dest", "image")
        .await;
    request.assert_unauthorized();

    let login_page = app.get("/login").with_cookies_from(&request).await;
    app.post("/login")
        .with_cookies_from(&login_page)
        .form([("email", s.alpha_user.email.as_str()), ("password", "password")])
        .await
        .assert_redirect_to("/")
        .assert_authenticated_as(&s.alpha_user);
    app.get("/")
        .acting_as(&s.alpha_user)
        .await
        .assert_redirect_to("/alpha/dashboard");

    Ok(())
}

#[laravel::test]
async fn a_pending_upload_without_its_original_fails_the_job(app: Application) -> laravel::Result<()> {
    let _disk = storage::fake("local")?;
    let _queue = queue::fake();
    let s = two_companies().await?;
    let ana = manager_of(&s.alpha, "Ana Reyes", "ana@images.test").await?;
    let bolt = product(&s.alpha, "Hex bolt M8", "HB-M8").await?;
    upload(&app, &ana, "alpha", &bolt, photo()).await.assert_redirect();
    let version = reload(&bolt).await?.image_pending_version.unwrap();
    storage::delete_directory(&folder(&bolt, &version)).await?;

    // Failing (rather than succeeding with nothing done) lets the `failed` hook drop the upload.
    app.job(OptimizeProductImage {
        product_id: bolt.id,
        version,
    })
    .await
    .assert_failed();

    Ok(())
}
