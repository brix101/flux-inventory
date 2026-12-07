# Sprint 6 — where things stand (handoff, 2026-12-07)

Sprint 6 (List upgrades) is **done: built, tested, reviewed, fixed (2026-12-07: 322 Rust and 109 frontend tests pass, no clippy warnings) and ticked; checked by the user in the browser and committed**. Fix round choices: a search term over 100 characters is cut to 100 (not refused); the optional 404 for a non-JSON search was skipped (`Authenticate` saves the intended URL before the handler runs); `use-record-search` keys each answer by its URL instead of resetting state in the effect. The sections below are the history. Everything is uncommitted on `main`. The design is `docs/decisions/sprint-6-design.md`; the checklist is Sprint 6 in `docs/laravel-rust-migration-plan.md` (not ticked yet). Also uncommitted: the tick on Sprint 5's browser check in the plan, and this file.

## Done
- Four developers built it, each in its own files:
  - A: `src/list.rs`, `PageNumbers`, `DataTable` group headers, the "Group by" select, `list-query` helpers
  - B: Products, Categories, Units lists
  - C: Users and Groups lists
  - D: `/products/search`, RecordPicker server mode, ⌘K products
- Tester: 17 tests added. 317 Rust tests and 108 frontend tests pass, with no clippy warnings. One test is `#[ignore]`d as the bug below. The smoke run on a throwaway database was clean, including crafted params, isolation and search per user. Carl has `products:view` in Alpha.

## Not done yet (resume here)
1. **Review.**
   - **Security: done (2026-12-07). Nothing blocking or should-fix.** It checked the grouped counts, search permission and membership, hidden/archived exclusion, bound raw SQL, `per_page`/page denial of service, route placement and the React fetch; `npm audit` found 0. Three nits:
     - The search JSON has no `Cache-Control`. Add `cache-control: private, no-store` to `product_searches::index` in the fix round, and note it for Sprint 18 (CDN).
     - A guest who opens `/products/search` directly in the browser has it saved as the post-login landing page. Optional: 404 unless the request expects JSON.
     - The search uses `ILIKE '%term%'`. Fine at catalog size; revisit with `pg_trgm` if the catalog reaches tens of thousands.
   - **Reviewer: done (2026-12-07). Nothing blocking.** The grouped ordering and counts are correct with every sort, including price, and the tests cover every Test item. Its findings join the fix round below.
2. **Fix round.** One developer in fix mode, covering:
   - **Bug (tester):** a search `q` over 100 characters returns the first 20 products, because the lenient query drops `q` and the "empty q" path runs (`src/http/handlers/product_searches.rs:13`, `when_some` at line 42). Fix: return `[]` when `q` was sent but refused, or cut it to 100 characters. Un-ignore `tests/product_searches.rs::a_term_over_100_characters_does_not_list_unrelated_products`.
   - **Cosmetic (tester):** ⌘K shows the previous term's products for about 300 ms after reopening (`command-palette.tsx:40-45`). Clear the results when the hook is turned off.
   - **Shared helper:** move `headers(..)` from `products.rs` into `src/list.rs`:
     `pub fn headers(page_keys: impl IntoIterator<Item = String>, counts: &HashMap<String, i64>, label: impl Fn(&str) -> String) -> Vec<GroupHeader>`.
     Keep "drop only consecutive repeats", add a unit test, and switch `units.rs` and (optionally) C's `app_headers` in `settings/groups.rs` to it.
   - **Optional:** widen `DataTable`'s `groupOf` to return `string | undefined` (undefined meaning "none"), so the catalog pages can drop `?? ''`.
   - **Reviewer, should fix:**
     - `products::index` is about 180 lines. Move the two group-count blocks into functions (`category_headers`, `type_headers`, or one `group_headers(grouping, ..)`).
     - `settings/groups.rs` `app_headers` uses the `db::table` fallback and a linear `find`. Switch it to the model form `select_column(Group::app).select((Group::app.expr().alias("key"), count)).group_by([Group::app])`, a `HashMap`, and the shared `headers(..)`.
     - `categories::ordered_ids` is imported by `products.rs` (one handler depending on another). Move it onto `Category`, e.g. `Category::tree_order(&paths, search)`.
     - **UI:** `use-record-search.ts:20-27` keeps old results and starts `loading` only after the debounce, so the picker shows "Nothing found." for 300 ms and a reopen shows stale results. At the start of the effect, when enabled, call `setSearch({ results: [], loading: true, failed: false })`. This also fixes the ⌘K flicker above.
   - **Reviewer, nits:**
     - The "hidden here" `not exists` SQL is copied in `product_searches.rs` and `products.rs`. Make one `Product::hidden_in(company_id)` helper.
     - `GroupRow.group_key` is always sent. Make it optional, only when grouped, like the catalog rows.
     - `units.rs:111-117` compares ids as strings. Parse the key once.
     - `type_key` repeats `ProductType`'s values by hand. Add `ProductType::key()` and match on it exactly in the label.
     - `use-record-search.ts:53` depends on the raw term. Use `term.trim()`.
   - **Security nits:** see item 1 (`Cache-Control`, and optionally a 404 for a non-JSON search request).
3. **Wrap-up:**
   - Run every check: `cargo fmt --check`, `cargo clippy --all-targets`, `cargo test`, `npm run check`, `npm run types:check`, `npm run build`, `CI=true npm test`.
   - Tick Sprint 6 in the plan, except the browser check.
   - Add the gotchas below to `CLAUDE.md`, and move the resume point to Sprint 7.
   - Reseed with `laravel migrate:fresh --seed`.
   - Give the user the browser checks, then commit with their OK, split into code, plan/docs, and `CLAUDE.md`. No Co-Authored-By.

## Intended decisions (not bugs)
- `groupKey` is optional on catalog rows; it is only sent when the list is grouped.
- The Groups page's header prop is `groupHeaders`, because `groups` is the paginator there.
- `page_size` maps anything other than 25, 50 or 100 to 50.
- The picker fetches only while it is open.
- ⌘K has a custom cmdk `filter` so products keep the server's order.
- Collapsed rows still count in "select all".
- `per_page=50` shows in the URL when it is chosen.
- The search route sits in the scoped company group, right after `/products/create`.

## Gotchas found (add to CLAUDE.md at wrap-up)
- **Grouped counts on a model query.** A model `Column` has no `.alias()`. Use `select_column(col)` and then `.select((Model::col.expr().alias("key"), col("*").count().alias("count")))`. Model queries have no `add_select`. The fallback is `db::table(..).filter(col("id").is_in(q.select_column(Model::id)))`.
- **NULLs in boolean ordering.** In Postgres, `ORDER BY <boolean> DESC` puts NULLs first. Write "exact match first" as `case when .. then 0 else 1 end`.
- **cmdk sorting.** cmdk 1.1.1 re-sorts shown items by score even with `forceMount`. Give server results equal scores with a custom `filter`; cmdk exports `defaultFilter`.
- **Base UI Combobox.** `filter={null}` keeps the server's order.
- **Name order in tests.** The test database sorts names in C order (uppercase first).
- **Route matching.** A static `/products/search` in the scoped group wins over `/products/{product}` in the `without_scoped_bindings()` group.
- **Factories in tests.** A `#[laravel::test]` that uses factories needs the `app: Application` argument.
- **Borrow error on Inertia asserts.** `app.get(..).await.assert_ok().assert_inertia()` chained from a temporary gives E0716; bind the response first.
- **Lenient query structs.** A `#[laravel::query]` value that fails a rule (like `max_length`) becomes `None`, so the field acts as absent. Check this wherever "absent" means "show everything".

## Browser checks for the user (after the fix round and the reseed)
Log in as `ana@flux.test`, password `password`.
- **Products:** pick a page size (25/50/100); the page numbers read like "1 2 … 5 6".
- **Group by Category:**
  - headers show the full path and a count, with "No category" last
  - a group that runs onto page 2 shows the same count there
  - clicking a header collapses it
  - search shrinks the counts
- **Group by Type:** Stocked comes before Service.
- **Units by unit category; Groups by app.** Users and Groups show page numbers. The Audit log keeps Previous/Next.
- **⌘K:**
  - typing 2 or more letters lists products
  - a full SKU in another case comes first
  - a barcode finds its product
  - choosing a product opens it
  - 1 letter shows no products
