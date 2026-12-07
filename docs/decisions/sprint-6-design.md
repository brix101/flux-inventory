# Sprint 6 — List upgrades: approved design

The checklist is Sprint 6 in `docs/laravel-rust-migration-plan.md`. This file holds the design the user approved, the shared contract, and who owns which files.

## User decisions
- Products grouped by category go under their own category, labelled with its full path ("Hardware / Fasteners"), in path order, "No category" last.
- The product picker lists the first 20 products by name before anything is typed. ⌘K waits for 2 characters.
- Picker server mode has no screen until Sprint 8; it is unit-tested now, and ⌘K (same search hook) is the browser check.
- Fits one cycle; no split.

## Numbered pages
- Keep `Pagination` (Previous/Next) for the audit log's cursor. Add `PageNumbers({ page, onPerPage })` in `components/list/pagination.tsx`: "1–50 of 1,240", Previous, page numbers, Next, and a 25/50/100 select.
- Each button is a `Button` wrapping Inertia's `Link`, built from each link's `url`, `page` and `active`. A null url renders "…". Never render the framework's HTML labels (`&laquo; Previous`, `Next &raquo;`): drop the first and last entries of `links` and draw our own Previous/Next.
- Handlers: `.paginate(page_size(filters.per_page)).await?.on_each_side(1).appends(&filters).with_path("/{code}/..")`, giving "1 2 … 9 10 11 … 24 25".
- URL: `?search=..&category=3&sort=-price&group_by=category&per_page=100&page=2`.
- Lists: Products, Categories, Units, Users, Groups switch to numbered pages. The audit log keeps `cursor_paginate` and its buttons.

## Page size
- Each list's query struct: `#[validate(one_of("25", "50", "100"))] per_page: Option<u64>`. The lenient query turns `7`/`abc` into `None`, `appends` drops it, and `crate::list::page_size(Option<u64>) -> u64` gives 50. No `#[default]` (it would put `per_page=50` in every link).
- `lib/list-query.ts` already resets `page` when any non-position key changes (`per_page`, `group_by`); add tests only.

## Group by
- Lists and fields: Products (`category`, `type`), Units (`unit_category`), Groups (`app`). Users, Categories and the audit log have none.
- Query struct: `#[validate(one_of(..the list's fields..))] group_by: Option<String>`; anything else means ungrouped.
- Each grouped handler builds one `filtered(..)` query: search, filters, status, no ordering.
  - Page: `filtered.clone()` ordered by the group key first, then the chosen sort, then the existing tie-breakers; then `paginate`.
  - Category order: `array_position(array[{ids in path order}]::bigint[], category_id)` (as `categories.rs` does); nulls last gives "No category" last. Guard an empty id list (`db::raw!` refuses an empty `{...list}`).
  - Type order: Stocked, then Service. Units and Groups are already ordered by their group; they only add headers.
  - Counts, one statement on the same filters, built before any `order_by`: `filtered.select_column(Product::category_id).add_select([col("*").count().alias("count")]).group_by([Product::category_id]).get::<GroupCount>()`. If that doesn't compile with the raw `exists` filter, fall back to `db::table("products").filter(col("id").is_in(filtered.select_column(Product::id)))` grouped the same way. ORDER BY must not reach the grouped query.
- Props: each row carries `groupKey: string` (the id as text, or `"none"`); a `groups: GroupHeader[]` prop lists only the groups on this page, in order, with labels (category path / "No category", "Stocked"/"Service", unit category name, app label / "No app") and counts across all pages. Empty when ungrouped. React never counts.
- `DataTable` gets optional `groups?` and `groupOf?`. A pure `withGroupHeaders(rows, groupOf)` in `list-query.ts` inserts a header before each change of key. The header is a full-width row (colSpan over every column plus the checkbox column) with a chevron, label and count, no checkbox. Collapsing is local state (a set of keys), reset when the page or `group_by` changes (Inertia `preserveState` would carry it otherwise). "Select all" still covers every row on the page.
- `ListToolbar` gets an optional `groupBy?: FilterOption[]` rendering a "Group by" select that writes `group_by`.

## Product search
- New sub-resource `src/http/handlers/product_searches.rs`, `index`, at `GET /{company}/products/search` (static segment, in the company group next to `/products/create`), `products:view`, returns `Json<Vec<RecordOption>>` (`value` id, `label` name, `description` SKU).
- Query: `q: Option<String>`, `max_length(100)`.
- Filter: product active (not archived), no `company_products` row with `active = false` for this company, and name/SKU/barcode `contains(q)` (`ilike`). Order: exact match first (`lower(sku) = lower(q) or barcode = q`, raw, bound), then name, then id; `limit(20)`. Empty `q`: first 20 by name.
- Requests send `Accept: application/json`, so a signed-out user gets 401 and no intended URL is saved.

## Record picker server mode and ⌘K
- `RecordPicker` gets optional `searchUrl?: string` (instead of `options`) and `selectedOption?: RecordOption | null` (the saved record's label from the page). Client mode stays.
- `hooks/use-record-search.ts` — `useRecordSearch(url, term)`: 300 ms debounce, `fetch` with `Accept: application/json` and `credentials: 'same-origin'`, earlier request cancelled with `AbortController`. Pure URL building in `lib/record-search.ts` (+ test).
- Combobox: `filter={null}` (check the installed Base UI API) so the server's order stands; `onInputValueChange` sets the term; items are the results plus the chosen option so its label stays.
- ⌘K: from 2 characters and only with `can('products:view')`, the palette (input now controlled) uses the same hook and shows the first 5 under "Products" (name, SKU muted) with cmdk `forceMount` so cmdk doesn't re-filter; choosing one opens `/{code}/products/{id}`.

## Left out
Trigram or full-text search, remembering page size or collapsed groups between visits, group by on Users/Categories/audit log, multi-field grouping, selecting or collapsing a whole group across pages, jump-to-page, `useHttp`.

## Shared contract (fixed; A provides it, B, C and D use it)
- TypeScript (`types/list.ts`): `PageLink { url: string | null; label: string; page?: number; active: boolean }`, `NumberedPage<T> extends SimplePage<T> { total: number; last_page: number; links: PageLink[] }`, `GroupHeader { key: string; label: string; count: number }`.
- Components: `<PageNumbers page onPerPage />`; `ListToolbar` prop `groupBy?: FilterOption[]`; `DataTable` props `groups?`, `groupOf?`.
- Rust (`src/list.rs`): `page_size(Option<u64>) -> u64`, `GroupCount` (`FromRow`: key + count), `GroupHeader` (`Serialize`: key, label, count).
- Rows carry `groupKey`; grouped pages get a `groups` prop.

Code against the contract if A hasn't landed yet; never create another part's file.

## File ownership
- **A — shared list UI and Rust helper:** `src/list.rs` (new), `src/lib.rs` (one `pub mod list;` line), `resources/js/types/list.ts`, `components/list/pagination.tsx`, `components/list/data-table.tsx`, `components/list/list-toolbar.tsx`, `lib/list-query.ts`, `lib/list-query.test.ts`.
- **B — catalog lists:** `src/http/handlers/products.rs`, `categories.rs`, `units.rs`; `pages/products/Index.tsx`, `pages/categories/Index.tsx`, `pages/units/Index.tsx`; `types/catalog.ts`; `tests/catalog_lists.rs` (new). Keep the existing products/categories/units tests green (edit only where a prop shape changed).
- **C — settings lists:** `src/http/handlers/settings/users.rs`, `settings/groups.rs`; `pages/settings/users/Index.tsx`, `pages/settings/groups/Index.tsx`; `tests/lists.rs` (also re-checks the audit cursor).
- **D — search, picker, ⌘K:** `src/http/handlers/product_searches.rs` (new), `src/http/handlers/mod.rs`, `src/routes/web.rs`, `components/fields/record-picker.tsx`, `components/command-palette.tsx`, `hooks/use-record-search.ts` (new), `lib/record-search.ts` + `.test.ts` (new), `tests/product_searches.rs` (new).
- Nobody touches `settings/audit_logs.rs` or `pages/settings/audit/Index.tsx`.

## Checks
`cargo fmt --check`, `cargo clippy --all-targets`, `cargo test`, `npm run check`, `npm run types:check`, `npm run build`, `CI=true npm test`.
