# Sprint 5 — Shared product catalog: approved design

The checklist is Sprint 5 in `docs/laravel-rust-migration-plan.md` (commit `3cdc95f`). This file holds the design the user approved, the shared interfaces and who owns which files. Numbered pages, page size, Group by, product search and ⌘K record search are **Sprint 6**: not this sprint. Lists keep `simple_paginate(50)` and the existing `Pagination` component.

## User decisions
- Products are archived, never deleted.
  - **Archive** applies to all companies and needs `catalog:edit`.
  - **Hide in this company** needs `products:delete`.
  - Both kinds of product still open and keep their history.
- Categories can be nested to any depth and are shown as a path ("Hardware / Fasteners"). A category is optional. The category filter includes subcategories.
- Units:
  - The four unit categories (Count, Weight, Volume, Length) and their reference units (pcs, kg, L, m) are created by the migration and can't be edited.
  - Only units can be added (needs `catalog:edit`).
  - A unit's factor and category can change only while nothing uses it.
  - A reference unit can't be changed or deleted, and a unit in use can't be deleted.
- SKU: typed, required, trimmed, at most 64 characters, unique across the whole catalog ignoring case (archived products count).
- Barcode: optional, letters and digits only, at most 64 characters. Empty is stored as NULL. Unique when present.
- Creating a product needs `products:create`. Shared fields and units need `catalog:edit`. This company's settings need `products:edit`. Categories need `categories:view/create/edit/delete`. Viewing units needs `products:view`. **No new permissions**: they already exist in `src/access.rs` and are already in the right default groups (check this).
- Average cost can be typed now, as an opening cost, with `products:edit`. Sprint 8 locks it once moves exist.
- Shared history:
  - An edit to a product, category or unit is logged in the company it was made from, so only that company's Audit log shows it.
  - It shows on the record's page in **every** company, with the person's name and no company name.
  - Per-company settings (`product_settings`) are logged in their own company only, and show only on that company's product page and in its log.

## Tables
One migration: `database/migrations/2026_12_08_000000_create_catalog_tables.rs`.

**`unit_categories`**
- Columns: `id`, `name varchar(50)` unique, timestamps.
- The migration inserts Count, Weight, Volume and Length.

**`units`**
- Columns: `id`, `unit_category_id` (FK, restrict), `name varchar(50)`, `factor NUMERIC(14,6)` (check `> 0`), `is_reference boolean default false`, timestamps.
- Indexes: unique `lower(name)`; unique `(unit_category_id, id)`; partial unique `(unit_category_id) WHERE is_reference`.
- The migration inserts pcs, kg, L and m with factor 1, `is_reference`.

**`categories`**
- Columns: `id`, `parent_id` (nullable self FK, restrict), `name varchar(100)`, timestamps.
- Index: unique `(parent_id, lower(name)) NULLS NOT DISTINCT`.

**`products`**
- Columns:
  - `id`, `name varchar(255)`, `sku varchar(64)`, `barcode varchar(64) null`
  - `category_id` (nullable FK, restrict)
  - `product_type varchar(16)`, check `in ('stocked','service')`
  - `unit_category_id`, `stock_unit_id`, `purchase_unit_id`
  - `description text null`, `active boolean default true`, timestamps
- Indexes: unique `lower(sku)`; partial unique `barcode WHERE barcode IS NOT NULL` (raw SQL); unique `(id, unit_category_id)`; `category_id`, `stock_unit_id`, `purchase_unit_id`.
- Composite FKs `(unit_category_id, stock_unit_id)` and `(unit_category_id, purchase_unit_id)` → `units(unit_category_id, id)`.

**`company_products`**
- Columns:
  - `id`, `company_id` (FK, cascade), `product_id` (FK, restrict)
  - `active boolean default true`
  - `average_cost NUMERIC(14,4) default 0` (per stock unit)
  - `sale_price NUMERIC(14,4) null` (per stock unit)
  - `reorder_level NUMERIC(14,3) null`
  - `unit_category_id` (the product's, copied when the row is created)
  - `purchase_unit_id null` (the handler checks it's in the product's unit category, for a friendly error)
  - timestamps
- Constraints: unique `(company_id, product_id)`; numbers `>= 0`; indexes on `(product_id)` and `(purchase_unit_id)`.
- Composite FKs `(product_id, unit_category_id)` → `products(id, unit_category_id)` (unique there) and `(unit_category_id, purchase_unit_id)` → `units(unit_category_id, id)`, so the database holds a company's purchase unit to the product's unit category.

## Models (`src/models/`)
- **`unit.rs`**: `UnitCategory` (has many `units`) and `Unit` (belongs to `unit_category`, with a factory).
  - Audited fields: name, category, factor. Record type `unit`.
- **`category.rs`**: `Category` (belongs to `parent`, with a factory).
  - Audited fields: name, parent. Record type `category`.
  - `category_paths() -> BTreeMap<i64, String>` and `descendant_ids(id) -> Vec<i64>` (includes the category itself). Both load every category once and compute in Rust.
- **`product.rs`**:
  - `ProductType::{Stocked, Service}` (serde `stocked` / `service`).
  - `Product`: belongs to `category`, `stock_unit` and `purchase_unit`; has many `company_settings: HasMany<CompanyProduct>`. **No relationship to `Company`.**
  - `ProductFactory`.
  - `CompanyProduct` with a factory, and `CompanyProduct::for_company(company_id, product_id) -> Option<CompanyProduct>`.
- **No relationship from `Company` to products, categories or units.** With one, `scope_bindings` would 404 a product the company has no settings row for (`models.md`, "Nested models").

## Audit
**Product**
- Tracks name, SKU, barcode, category (shown as its path), type, stock unit, purchase unit, description and active.
- `audit_event` returns `product.archived` or `product.restored` when only `active` changed.
- Record type `product`.
- The record's `company_id` comes from the request context. `ensure_company_member` already calls `context::add_hidden("company_id")`; outside a request it's empty.

**CompanyProduct**
- Tracks active, average cost, sale price, reorder level and purchase unit.
- Record type `product_settings`, shown on the product with `.on("product", product_id)`.
- Its `company_id` is the row's own company.
- Events `product.hidden` and `product.shown`.
- The first save creates the row. Its entry reads as `updated` and lists only what was set (it leaves out active = Yes and cost 0). Add a default method on `Audited`, such as `fn logged_on_create(column, value) -> bool { true }`.

**Shared record types**
- `audit::SHARED_RECORD_TYPES = ["product", "category", "unit"]`.
- `audit::history(company_id, subject_type, subject_id)` keeps its signature. Its filter becomes: subject matches AND (`company_id = current` OR `record_type IN SHARED_RECORD_TYPES`).
- The Audit log page's query stays the same.

**Filters and labels**
- Add `product`, `product_settings`, `category` and `unit` to `audit::RECORD_TYPES`.
- Add `product.archived`, `product.restored`, `product.hidden` and `product.shown` to `audit::EVENTS`.
- Add both sets of labels in `resources/js/lib/history.ts`.

## Routes
All routes are in the `/{company}` group. Parameters are named after the models.

**Products (part B)**
- `GET /products` → `products::index`; `GET /products/create` → `products::create`; `POST /products` → `products::store`
- `GET /products/{product}` → `products::edit`; `PUT /products/{product}` → `products::update`
- `PUT /products/{product}/settings` → `product_settings::update`
- `POST /products/{product}/archive` → `product_archives::store`; `DELETE` the same path → `product_archives::destroy`
- `POST /products/{product}/company-archive` → `product_company_archives::store`; `DELETE` the same path → `product_company_archives::destroy`

**Categories and units (part C; B writes these route lines)**
- `GET /categories` → `categories::index`; `GET /categories/create` → `categories::create`; `POST /categories` → `categories::store`
- `GET /categories/{category}` → `categories::edit`; `PUT /categories/{category}` → `categories::update`; `DELETE /categories/{category}` → `categories::destroy`
- The same six routes for `/units` → `units::index`, `units::create`, `units::store`, `units::edit`, `units::update`, `units::destroy`.

## Rules
- Duplicate SKU and barcode: the handler checks both first and names the product that already has it ("Already used by Hex bolt M8 (archived)"). The unique indexes are the last guard.
- Units:
  - The stock and purchase units must be in the product's unit category, and so must a company's purchase unit.
  - Changing a product's type or stock unit is allowed in Sprint 5.
- A service product refuses a reorder level.
- A category can't move under itself or under one of its children. A category with products or subcategories can't be deleted.
- Money: price and cost have 4 decimals, so `0.1235` is stored exactly and `1.23456` is refused. The reorder level has 3 decimals.

## Pages
Use `ListPage`, `DataTable`, `ListToolbar` and `RecordPage`, plus the fields `MoneyInput` (scale 4), `QuantityInput` (with the stock unit) and `RecordPicker`. Format prices with `formatMoney(amount, currency, 4)`.

**Products list** (`pages/products/Index.tsx`)
- Search on name, SKU and barcode.
- Filters: category (includes subcategories), type, and status (Active is the default; also Hidden here, Archived, All).
- Sort by `name`, `sku` or `price` (this company's sale price, with empty last).
- Columns: name, SKU, category path, type, stock unit, sale price.

**Product page** (`pages/products/Form.tsx`)
- Two forms:
  - A "Product (all companies)" card, read-only without `catalog:edit`.
  - A "<Company> settings" card, read-only without `products:edit`.
- Header buttons: Archive / Restore (`catalog:edit`) and Hide here / Show here (`products:delete`). Both use `useConfirm`.
- A History panel loaded as a deferred prop with `.rescue()`.
- `useUnsavedChanges` on both forms.

**New-product page**: shared fields only. After saving it goes to the product page.

**Categories and Units**: a list page plus a record page with History, like Groups.

**Menu** (`navigation.ts`): a new Inventory app (`PackageIcon`) placed before Settings:
- Products, `/products`, `products:view`
- Categories, `/categories`, `categories:view`
- Units of measure, `/units`, `products:view`

## Props
Keys are camelCase. Decimals go to React as **strings**: check how `Decimal` serializes, and use `to_string()` while keeping the scale.

- `ProductRow`: `{ id, name, sku, barcode, categoryPath, type, stockUnit, salePrice: string|null, status: 'active'|'hidden'|'archived' }`
- `ProductDetail`: `{ id, name, sku, barcode, categoryId, type, stockUnitId, purchaseUnitId, description, active }`
- `CompanySettings`: `{ active, averageCost, salePrice, reorderLevel, purchaseUnitId }` (string decimals or null)
- `UnitOption`: `{ id, name, unitCategoryId, unitCategoryName, factor, isReference }`
- `CategoryOption`: `{ value, label }` (the label is the path)
- `can`: `{ create, editCatalog, editSettings, hide }`

These types live in `resources/js/types/catalog.ts` (part A writes them first).

## Dev seeder (`database/seeders/mod.rs`, part A)
Use fixed name lists, not random faker.
- About 6 top-level categories with 2–3 children each (Hardware / Fasteners, Electrical / Wire & cable, Paint, Building materials / Cement, Services, ...).
- Extra units: Box of 100 and Box of 12 (Count), Sack 50 kg and g (Weight), Gallon (3.785 L), Roll 150 m.
- About 150 products:
  - both Stocked and Service
  - unique SKUs
  - barcodes on about a third of them
  - about 8 archived
- Per-company settings:
  - prices and costs with 2 to 4 decimals
  - reorder levels and prices for some products in Alpha only
  - a few products hidden in Beta only
- Write rows with `create!` (the seeder runs `without_events`). It must stay fast (a few seconds).

## Tests (from the plan's Test items)
**`tests/products.rs` (B)**
- A product created in Alpha shows in Beta's list and opens there with no settings row.
- A duplicate SKU is refused, in other letter case or belonging to an archived product, and so is a duplicate barcode.
- A unit from another category is refused for the stock unit, the purchase unit and a company's purchase unit.
- A service product refuses a reorder level.
- Hiding a product in Alpha doesn't hide it in Beta; archiving hides it in both.
- A price set in Alpha doesn't change Beta's price.
- `0.1235` is stored exactly and `1.23456` is refused.
- Permission refusals: without `catalog:edit`, can't rename or archive; without `products:edit`, can't set a price; without `products:create`, can't create.
- An Alpha-only user gets 403 on Beta's product page and on `PUT /beta/products/{id}/settings`.

**`tests/categories.rs` and `tests/units.rs` (C)**
- A category can't move under its own child.
- Without `categories:edit`, can't rename a category.
- Changing the factor of a unit in use is refused.
- A reference unit can't be changed.
- A unit in use can't be deleted.

**`tests/catalog_history.rs` (A)**
- Renaming a product writes one entry in the editing company's log.
- Beta's product page shows Alpha's rename, but Beta's Audit log doesn't.
- Alpha's price change shows on Alpha's page and log, and never in Beta.
- The first settings save lists only the price that was set.
- Archiving writes `product.archived`.

**`tests/seeding.rs` (A)**
- `app.seed(seeders::database)` gives more than 100 products, and the product list's first page shows 50.

## File ownership
**Part A: schema, models, audit, seeder.** Land the models and the migration **first**: B and C compile against them.
- `database/migrations/2026_12_08_000000_create_catalog_tables.rs`
- `src/models/unit.rs`, `category.rs`, `product.rs`, `mod.rs`
- `src/audit.rs`, `src/listeners/audit.rs`
- `database/seeders/mod.rs`
- `resources/js/lib/history.ts` (and its test, if any)
- `resources/js/types/catalog.ts`
- `tests/support/mod.rs` (add a `product(..)` helper)
- `tests/catalog_history.rs`, `tests/seeding.rs`

**Part B: products.**
- `src/http/handlers/products.rs`, `product_settings.rs`, `product_archives.rs`, `product_company_archives.rs`
- `src/http/handlers/mod.rs` (adds C's `categories` and `units` modules too)
- `src/routes/web.rs` (writes C's twelve route lines too, exactly as listed)
- `resources/js/pages/products/Index.tsx`, `Form.tsx`
- `tests/products.rs`

**Part C: units, categories, menu.**
- `src/http/handlers/categories.rs`, `units.rs`
- `resources/js/pages/categories/*`, `resources/js/pages/units/*`
- `resources/js/lib/navigation.ts` and its test
- `tests/categories.rs`, `tests/units.rs`

**Nobody touches**: `components/list/pagination.tsx`, `lib/list-query.ts`, `types/list.ts`, the Users/Groups handlers and pages, `tests/lists.rs` (all Sprint 6).

**Checks for every part**: `cargo fmt --check`, `cargo clippy --all-targets`, `cargo test`, `npm run check`, `npm run types:check`, `npm run build`, `npm test`. Format only your own files: `rustfmt --edition 2024 <file>` and `npx vp fmt <file>`.

## Change after review: owner, shared price, used-by warning, audit in both logs
The user decided this after the first build. Start only once the running fix round has landed: it owns every Sprint 5 file now, and adds `company_products.unit_category_id` with composite foreign keys, hides average cost without `products:edit`, and fixes races. The checklist is Sprint 5 in `docs/laravel-rust-migration-plan.md` (items on owner, price used, used by, history, and the two new Test items).

**Decisions**
- Every product has an owning company (`owner_company_id`): the company it was created in. It is a label shown on the product ("Owned by Beta Supply"). Only a super admin can change it (an owner select on the shared card, shown only to them; the server ignores the field from anyone else).
- Editing stays as built: `catalog:edit` in the current company, from any company. The owner grants nothing.
- Shared sale price on `products` (`sale_price NUMERIC(14,4)` null, per stock unit) with `price_currency varchar(3)` (the editing company's currency, set by the server whenever the price is saved). `company_products.sale_price` stays as the override, labelled "Sale price here".
- Price used in a company: its sale price here, else the shared price when `price_currency` equals the company's currency, else none. The list shows and sorts by that price (empty last) and marks a shared one. Never converted.
- Used by: another company has a `company_products` row for the product. The product page gets `usedBy: { id, name }[]` (other companies only, never the current one). Save on the shared card and Archive first ask with `useConfirm`: "Beta Supply also uses this product. Change it for every company?" No confirm when `usedBy` is empty. It is a UI step only: the server doesn't check it.
- Audit in both logs, one entry: `audit_logs.owner_company_id` (new, nullable). A product's entry keeps `company_id` = the editing company (from the request context) and sets `owner_company_id` = the product's owner. The Audit log page lists entries where `company_id = this company OR owner_company_id = this company`; an entry made in another company shows "in Beta Supply". The record's History panel query (`audit::history`) doesn't change. Categories, units and `product_settings` set no owner, so they stay in their own company's log only.

**Schema**
- `products` (edit the uncommitted catalog migration in place): `owner_company_id` (FK companies, restrict, not null, indexed), `sale_price` numeric(14,4) null, `price_currency` varchar(3) null; check `(sale_price is null or sale_price >= 0) and ((sale_price is null) = (price_currency is null))`.
- `audit_logs` (committed table, so a new migration): nullable `owner_company_id` (FK companies), no default (no table rewrite; the audit trigger only refuses row UPDATE/DELETE), and a partial index `(owner_company_id, id) where owner_company_id is not null`.

**Props**
- `ProductDetail` adds `ownerCompany: { id, name }`, `salePrice: string | null`, `priceCurrency: string | null`, `usedBy: { id, name }[]`.
- `ProductRow.salePrice` is the price used here; add `priceSource: 'company' | 'shared' | null`.
- `can` adds `changeOwner` (super admin only). `CompanySettings.salePrice` is the override.
- Audit log rows add `madeIn: string | null` (the editing company's name when it isn't this company).

**Part A: schema, models, audit, seeder** (land first; B and C compile against it)
- `database/migrations/2026_12_08_000000_create_catalog_tables.rs`
- `database/migrations/2026_12_08_000001_add_owner_company_to_audit_logs.rs` (new)
- `src/models/product.rs`: new fields, `#[belongs_to] owner_company`; tracked Owner and "Sale price (all companies)" (shown with its currency, "PHP 12.50"); `audit_record` adds `.owned_by(self.owner_company_id)`; `CompanyProduct.sale_price` label "Sale price here"; `ProductFactory` gets an owner
- `src/models/audit_log.rs`: `owner_company_id: Option<i64>`
- `src/audit.rs`: `Record.owner_company_id` and `Record::owned_by(id)`, written with the entry; `history()` unchanged
- `database/seeders/mod.rs`: owners split between Alpha and Beta; shared prices on most products; a few Beta overrides
- `resources/js/types/catalog.ts`
- `tests/support/mod.rs`: `product(..)` takes the owning company
- `tests/catalog_history.rs`: the history half of "Test (used by and both logs)" for products and categories

**Part B: products**
- `src/http/handlers/products.rs`: `store` sets the owner to the current company; `update` saves the shared price and sets `price_currency` from the current company, and takes the owner only from a super admin; list price and sort use the price used here; `edit` sends `usedBy`, `ownerCompany` and `can.changeOwner`
- `src/http/handlers/product_archives.rs`: unchanged logic (only if a prop or message needs it)
- `resources/js/pages/products/Index.tsx`, `resources/js/pages/products/Form.tsx` (owner line, shared price field, "Sale price here" with the shared price as placeholder, the used-by confirm on Save and Archive)
- `tests/products.rs`, `tests/catalog_permissions.rs`, `tests/catalog_edges.rs`: "Test (owner and shared price)" and the used-by prop

**Part C: Audit log page**
- `src/http/handlers/settings/audit_logs.rs`: the `company_id OR owner_company_id` filter (the actors list too) and `madeIn`
- `resources/js/pages/settings/audit/Index.tsx`: "in Beta Supply" on such rows
- `tests/audit_shared.rs` (new): Beta's log shows Alpha's rename of a Beta-owned product, naming Alpha; a third company doesn't see it; a category rename stays in the editing company's log

**Checks**: as above for every part. The main session runs `laravel migrate:fresh --seed` afterwards; developers don't touch the dev database.
