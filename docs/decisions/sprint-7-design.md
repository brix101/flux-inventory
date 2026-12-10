# Sprint 7 design: product images and Excel export

Approved by the user on 2026-12-07, together with the Sprint 7 checklist in `docs/laravel-rust-migration-plan.md`, which is the source of truth for what must be built and tested. The answers: delete the original after optimizing; lossy WebP at quality 80 (`webp` crate); a Remove image button; the Products export adds the owner, this company's reorder level and (with `products:edit`) average cost; no export on Categories and Units; the thumbnail fits inside a square box (no crop); one sprint, not split.

## Images

### Data
One migration, `database/migrations/2026_12_09_000000_add_image_to_products.rs`, adds two nullable `varchar(36)` columns to `products`:
- `image_version`: the version (folder) shown now
- `image_pending_version`: an upload the job is still optimizing

There is no `product_images` table: the image is product columns, so its routes go in the existing `without_scoped_bindings()` product group (update the comment in `routes/web.rs` that says images get their own group). `data:export` needs no data migration (no production data yet); the dev database is reseeded at wrap-up.

### Storage
- Private default disk (`local` = `storage/app/private`): `products/{product_id}/{version}/original.{ext}`, `96.webp`, `512.webp`. `{version}` is a new UUID per upload; no company in the path (shared images).
- The job deletes the original once both versions are written.
- Replacing or removing deletes the old version folder with `db::after_commit` inside the save, so a failed save keeps the files.

### Optimizer (`src/images.rs`)
A plain function, e.g. `optimize(source: &str, dest_dir: &str, sizes: &[u32]) -> laravel::Result<()>`:
- reads from the disk; decodes with `image` 0.25 (features jpeg, png, webp; `image::Limits` set)
- applies EXIF orientation (`ImageDecoder::orientation` + `apply_orientation`)
- fits each size inside an N×N box, never enlarging (Lanczos3)
- encodes lossy WebP at quality 80 with the `webp` crate (the `image` crate's WebP encoder is lossless only); re-encoding from pixels drops metadata such as GPS
- writes `{size}.webp`; runs inside `task::spawn_blocking`

Sprint 12 adds its own job calling the same function: shared function, one small job per owner.

### Job (`src/jobs.rs`)
`OptimizeProductImage { product_id, version }`, `#[job(tries = 3, backoff = …)]`. `handle`:
1. optimize the version's original into 96 and 512
2. in `audit::transaction`, `lock_for_update` the product
3. if `image_pending_version == version`: set `image_version = version`, `image_pending_version = None`, delete the old version folder after commit, delete the original
4. otherwise (a newer upload won): delete its own folder

The job touches untracked columns only, so it writes no history. Its `failed` hook clears `image_pending_version` if it still matches and deletes the folder. Dispatched inside the save's transaction (pushed after commit). Tests use the `sync` queue, so the job runs within the request unless the test uses `queue::fake()` then `app.job(..)`.

### Handlers (`src/http/handlers/product_images.rs`)
- `store`: `POST /{company}/products/{product}/image`, needs `catalog:edit`.
  - Input: `#[validate(required, mimes("image/jpeg","image/png","image/webp"), max_kilobytes(5120))] image: UploadedFile`. Use `mimes`, not `image` (that also accepts GIF and BMP).
  - Read only the header (`ImageReader::open(..).with_guessed_format()?.into_dimensions()`); refuse more than 10,000 px a side.
  - `store_as("products/{id}/{uuid}", "original.{ext}")` with the content-based `extension()`.
  - `audit::transaction`: lock the product, set `image_pending_version`, `audit::change(product.audit_record(), "product.image_changed", "Image", None, Some("changed"))`, dispatch the job. History is written here (actor and request id are certain).
- `destroy`: `DELETE` the same URL, needs `catalog:edit`: clears both columns, writes `product.image_removed`, deletes the folders after commit.
- `show`: `GET /{company}/products/{product}/image/{size}`, needs `products:view`.
  - `{size}` is a `Params` enum `"96"` | `"512"`; anything else 404.
  - Optional `?v=`.
  - `storage::response("products/{id}/{image_version}/{size}.webp")?.content_type("image/webp")`, 404 when there's no image.
  - `Cache-Control` with `.with_header(..)`: `private, max-age=31536000, immutable` when `v` equals the current version, otherwise `private, no-cache`. Use `private` (the web group sets cookies).

### Guests
A signed-out `<img>` GET would otherwise go through `Authenticate`, which saves it as the intended URL. Extend `redirect_inertia_guests` (`src/http/middleware/mod.rs`) so a guest GET with `Sec-Fetch-Dest: image` gets 401.

### URLs and props
- `Product::image_url(&self, code: &str, size: ImageSize) -> Option<String>` → `/{code}/products/{id}/image/96?v={image_version}`; `ImageSize::{Small, Large}` = `"96"` / `"512"`.
- List rows get `imageUrl` (96 only); the product detail gets `imageUrl` (512) and `imagePending`.
- No server placeholder: React shows the package icon when `imageUrl` is null.

### Product page
An Image card for everyone; Upload/Replace and Remove only with `can.editCatalog`. Upload with `router.post(url, { image }, { forceFormData: true })`. While `imagePending`, show "Processing image…" and `usePoll(2000, { only: ['product'] })`, stopping when done.

### Seeder
- About 20 products get a generated picture (`RgbImage::from_fn` gradient or shape, ~800 px), written as an original, run through `images::optimize` directly (no queue), `image_version` set (the seeder is `without_events`: no history).
- First `storage::delete_directory("products")`, so reseeding leaves no orphans. `tests/seeding.rs` must call `storage::fake("local")`.
- Cargo: `[profile.dev.package.<crate>] opt-level = 3` for `image`, `zune-jpeg`, `png`, `fdeflate`, `image-webp`, `libwebp-sys`.

## Export

### One query per list
Each list handler exposes `pub(crate)` functions used by both the page and the export: the filtered, ordered builder (search, filters, status, Group by order, sort, tie-breakers), plus Products' row mapping. The page calls `.paginate(..)`; the export calls `.limit(MAX_ROWS + 1).get()`. Grouped exports keep the group order without header rows. The audit log uses its same filter builder ordered by `id desc`.

### Routes (sub-resource handlers, `index` on a static segment)
- `GET /{company}/products/export` → `product_exports::index`
- `GET /{company}/settings/users/export` → `settings::user_exports::index`
- `GET /{company}/settings/groups/export` → `settings::group_exports::index`
- `GET /{company}/settings/audit/export` → `settings::audit_exports::index`

Each takes the list's own query struct and authorizes the list's view permission (`products:view`, `users:view`, `roles:manage`, `audit:view`) and `data:export`.

### `src/export.rs` (`rust_xlsxwriter` 0.105)
- `enum Cell { Text(String), Amount(Decimal), Price(Decimal), Quantity(Decimal), Count(i64), DateTime(Timestamp), Empty }`, `Column { header, kind }`, `Sheet { name, columns, rows }`, `pub const MAX_ROWS: usize = 10_000`.
- `fn workbook(&Sheet, &TimeZone) -> laravel::Result<Vec<u8>>`, run in `spawn_blocking`:
  - bold frozen header row
  - `write_string` for all text, so nothing becomes a formula
  - numbers via `decimal.to_string().parse::<f64>()` (nearest double, no arithmetic)
  - formats `#,##0.00`, `#,##0.0000`, `#,##0.000`, `#,##0`
  - dates in the company's timezone as `ExcelDateTime` (`yyyy-mm-dd hh:mm`), header naming the zone ("Changed at (Asia/Manila)")
  - money headers carry the currency ("Sale price (PHP)")
- `fn too_many(rows) -> Result`: `invalid!(export => "More than 10,000 rows. Narrow the filters.")`.
- `async fn log(company, list_label, filters_text, rows)`: `data.exported` in `audit::transaction` on the company record (`Record::new("company", ..)`), three changes (List, Filters, Rows) merged into one entry; called only after the workbook built, so refused or failed exports log nothing.
- `fn download(list, company, bytes) -> Download`: `Download::new("products-alpha-2026-12-07.xlsx", bytes).with_header("cache-control", "no-store")`.
- Each list provides `describe(&filters) -> String`, e.g. `Search "bolt"; Category Hardware / Fasteners; Status Archived; sorted by SKU (Z–A)`, or "No filters".

### Columns
- Products: Name, SKU, Barcode, Category, Type, Stock unit, Sale price (cur), Price from (This company / Shared), Reorder level (quantity), Average cost (cur, only with `products:edit`), Status, Owner. Load the company settings rows with one `is_in(ids)` query.
- Users: Name, Email, Groups.
- Groups: App, Name, Members, Permissions.
- Audit log: When (tz), User, Event, Record type, Record, Changes (`Field: old → new; …`), Made in.

### Permission and events
- `DataExport => "data:export", General, "Export lists to Excel"`, added to `inventory_manager`, `purchase_manager`, `sales_manager` and `settings_admin`.
- `EVENTS` gets `data.exported`, `product.image_changed`, `product.image_removed`, with labels in `lib/history.ts`.

### UI
- `components/list/export-button.tsx`: outline "Export" button with a download icon in the `ListPage` action slot, only with `useCan('data:export')`. It uses `fetch` with `Accept: application/json` and same-origin credentials: on 200 it saves the blob under the `Content-Disposition` name; 422/403 show an error toast; "Exporting…" while running. A signed-out fetch gets 401, so it never becomes a landing page.
- `lib/export.ts` builds the export URL from the page's filters (drops `page`) and parses the file name, with unit tests.
- `components/product-image.tsx`: the image or the package-icon placeholder, fitted inside a square box (no crop).

## Crates (none in `Cargo.lock` today)
- `image = { version = "0.25.10", default-features = false, features = ["jpeg", "png", "webp"] }`
- `webp = { version = "0.3.1", default-features = false }` (libwebp from bundled C; the Sprint 21 Docker Rust stage needs a C compiler, which the official image has)
- `rust_xlsxwriter = "0.105.0"`
- dev: `calamine = "0.40"` (read files back); `zip` to check number formats in `xl/styles.xml`

## Framework notes (checked in docs or source)
- `TestResponse` has only `text()` and `json()`: tests can't read `.xlsx`/`.webp` bytes from a response. Check status, `assert_download(name)`, headers and `content-length` over HTTP; read contents by calling the same `sheet(..)`/`workbook(..)` functions or through the `storage::fake` disk.
- `image` rule accepts GIF/BMP; `mimes` with MIME types restricts it; both check content (SVG always fails). `Attachment::fake(..)` is zero bytes and fails content rules first: generate a real oversize image in the test.
- Multipart bodies default to 16 MB and 20 files, so an 8 MB file reaches validation. Don't add `LimitUploads` below 8 MB.
- `storage::response` sets nosniff, `CSP: sandbox`, `Content-Length` and range support, no ETag. `with_header` wins; `CacheHeaders` won't override an existing `Cache-Control`. Set `.content_type("image/webp")` explicitly.
- `Download::new(name, Vec<u8>)` works; content type from `mime_guess`, disposition attachment.
- Queues: tests use `sync`; jobs dispatched in a transaction wait for commit, and after-commit work runs in tests. `queue::fake()` records after commit; `app.job(job)` runs one attempt without `failed`. Dev `.env` has `QUEUE_CONNECTION=database`; `laravel dev` runs a worker.
- Request timeout is 30 s: 10,000 rows fits; build the workbook in `spawn_blocking`. `storage::get` buffers at most 8 MiB.

## Parts (one developer each)
Shared files have exactly one owner, who adds every part's lines to them per the contract; the others code against the contract until it lands.

- **A, images backend and seeder:** `Cargo.toml` (all new crates and dev-dependencies, including B's, plus the dev `opt-level` lines); the new migration; `src/images.rs`, `src/jobs.rs` (new); `src/models/product.rs` (columns, `image_url`, `ImageSize`); `src/http/handlers/product_images.rs` (new); `src/http/middleware/mod.rs` (guest image 401); `src/audit.rs` (`EVENTS`: all three events); `resources/js/lib/history.ts` (+ its test labels); `database/seeders/mod.rs`; `tests/product_images.rs` (new), `tests/seeding.rs`, `tests/fixtures/`.
- **B, export core and Products:** `src/export.rs` (new); `src/lib.rs` (`pub mod export; pub mod images; pub mod jobs;`); `src/access.rs` (`DataExport`, default groups); `src/http/handlers/products.rs` (query and row extraction, `imageUrl` on rows and detail, `imagePending`); `src/http/handlers/product_exports.rs` (new); `src/http/handlers/mod.rs` (`product_exports`, `product_images`); `src/routes/web.rs` (all seven routes); `tests/support/mod.rs` (`read_sheet(bytes)` with calamine); `tests/exports.rs` (new).
- **C, settings exports:** `settings/users.rs`, `settings/groups.rs`, `settings/audit_logs.rs` (extract query functions); `settings/user_exports.rs`, `settings/group_exports.rs`, `settings/audit_exports.rs` (new); `settings/mod.rs`; `tests/settings_exports.rs` (new; also re-check that the audit cursor still works).
- **D, frontend:** `components/list/export-button.tsx`, `lib/export.ts`, `lib/export.test.ts`, `components/product-image.tsx` (new); `pages/products/Index.tsx` (thumbnail column, Export); `pages/products/Form.tsx` (Image card, `usePoll`); `pages/settings/users/Index.tsx`, `pages/settings/groups/Index.tsx`, `pages/settings/audit/Index.tsx` (Export); `types/catalog.ts` (`imageUrl`, `imagePending`).

Nobody else touches `access.rs`, `audit.rs`, `web.rs`, `handlers/mod.rs`, `lib.rs` or `Cargo.toml`.

### Contract
- Routes: `POST|DELETE /{company}/products/{product}/image` → `product_images::store|destroy`; `GET /{company}/products/{product}/image/{size}` → `product_images::show`; the four export routes above, all `index`.
- Rust: `Product::image_url(&self, code: &str, size: ImageSize) -> Option<String>`, `ImageSize::{Small, Large}`; `export::{Sheet, Column, Cell, MAX_ROWS, workbook, too_many, log, download}`; each list's `pub(crate)` query function; `Permission::DataExport`.
- Props: `ProductRow.imageUrl: string | null`, `ProductDetail.imageUrl: string | null`, `ProductDetail.imagePending: boolean`.

## Changes after testing and review (2026-12-08)

Two testers (images, export), a reviewer and a security review; one fix round per area. Final: 428 Rust tests and 123 frontend tests pass, no clippy warnings.

- **Image job is idempotent (blocking, reviewer):** a job whose version is already shown does nothing; a replaced one deletes only its own folder; the shown version's folder is never deleted. After-commit file cleanup is best-effort (logged). A failed dispatch after commit is retried once, else the upload is dropped with a message.
- **Guests:** every guest GET that isn't a page navigation (`Sec-Fetch-Dest` not `document`, or no header and no `text/html` in `Accept`) gets 401; Inertia visits and real pages still go to login and back.
- **Memory [security]:** uploads capped at 40 megapixels (`images::MAX_PIXELS`); decoding reserves at most 256 MiB (checked by hand: the `image` crate skips it on this path); photos turned upright after resizing.
- **Upload permission first [security]:** `catalog:edit` is checked in `ImageUpload`'s `authorize` hook, so a non-editor gets 403 before the file is read.
- **Seeder [security]:** seeds images (and clears `products/`) only in `local` and `testing`.
- **Empty folders:** `products/{id}` is removed when its last version goes, under the product lock.
- **Failed processing (user):** writes `product.image_failed` ("Image not processed"), by the uploader, in both companies' Audit logs.
- **Archived and hidden products (user):** still accept image changes.
- **Average cost [security]:** the Audit log page and export hide average-cost changes without `products:edit` (cost-only entries are left out in SQL; mixed entries lose the cost change), like the product History.
- **Exports [security]:** refused unless the request comes from the Export button (JSON, or `Sec-Fetch-Site: same-origin`); a refused one writes nothing. Rate limit: 10 exports per minute per user across the four lists.
- **Excel:** text cut at 32,767 characters with "…"; the formula test reads the sheet XML; categories are loaded once; average cost 0 with no settings row (as on the product page), reorder level empty.
- **Readable labels (user):** the Audit export shows Event and Record type labels from `audit::event_label`/`record_type_label`; a test fails if they drift from `lib/history.ts`.

## Browser checks for the user
Run `laravel dev` (it runs the queue worker), then:
- **Images (log in as `dana@flux.test`, Alpha):**
  - Products shows about 20 thumbnails and package icons for the rest, fitted, not cropped.
  - Open a product: the image sits top-right in the Product card next to Name, SKU and Barcode (Odoo-style; the user asked for this on 2026-12-08). Hover it: pencil (replace) and trash (remove) appear; Tab reaches them too. With no image, click the placeholder to upload (a JPEG or PNG): "Uploading…", "Processing image…" on the box, then the picture.
  - Layout (user, 2026-12-08): larger Name with SKU and Barcode under it, image top-right; then two sections side by side, General (Type, Category, Sale price, Owned by for super admins) and Units (Measured in, Stock unit, Purchase unit); Description full width. Narrow window: one column, image first.
  - Click the image: a zoom dialog with the 512 px picture titled with the product name; editors get Replace image and Remove image in it (Remove asks first; both close the dialog). The hover pencil and trash don't open the zoom. Tab to the image and press Enter to zoom. No zoom while uploading or processing.
  - New product shows the placeholder with "Save to add an image."; below about 640 px wide the image moves above Name; `carl@flux.test` sees the image with no buttons.
  - Replace it, then Remove it (it asks first); both show in History.
  - A GIF, an SVG or a file over 5 MB is refused with a message.
- **Shared image:** log in as `ben@flux.test`, open the same product in Beta: same image, Dana's history entries.
- **Export (as `ben@flux.test` in Beta):**
  - Search, filter, sort and Group by on Products, then Export: an `.xlsx` with those rows across all pages, prices with 4 decimals, SKUs as text.
  - Also Users, Groups and Audit log (Audit times in the company's timezone, readable labels).
  - Pasting an export URL into the address bar gives 403.
- **No Export button for `carl@flux.test`.**
