# Sprint 8 design: Stock

Approved by the user on 2026-12-08 (all 13 recommendations accepted; the answers are in the plan's Open questions). The checklist is the Sprint 8 section of `docs/laravel-rust-migration-plan.md`; this file is the design and the build contract the developers share. Test files are modules of the single test binary `tests/it/main.rs` (merged after Sprint 7).

## 1. Recommended design

### Schema
One migration: `database/migrations/2026_12_10_000000_create_stock_tables.rs`. Every table has `company_id`.

- **`warehouses`**
  - Columns: `name`, `code` (1–8 capital letters or digits, unique in the company), `active`.
  - `unique(company_id, id)` so other tables can point at it with a composite key.
- **`locations`**
  - Columns: `warehouse_id` (composite FK `(company_id, warehouse_id)`), `name` (unique in its warehouse, ignoring case), `active`, `is_main` (partial unique index: one per company).
  - The name is shown as "WH/Shelf A". Locations are flat: no sub-locations.
  - `unique(company_id, id)`.
- **No virtual locations.** A move with no from-location came into the company's stock (receipt, found stock). A move with no to-location left it (adjustment out; later delivery, production consumption, inter-company send). The kind and the source document explain the move. This matches the old "a move needs a direction" check. Sprint 20's in-transit stock stays on the transfer document.
- **`stock_levels`**: `product_id`, `location_id` (composite FK), `quantity` and `reserved` (`NUMERIC(14,3)`, stock unit), timestamps.
  - `unique(location_id, product_id)`.
  - Checks: `quantity >= 0`, `reserved >= 0`, `reserved <= quantity`.
- **`stock_moves`** (rows are never updated):
  - `product_id`, `kind` (text, Rust enum, no check constraint, so later kinds need no migration).
  - `from_location_id` / `to_location_id` (both nullable, each with a composite FK).
  - `quantity` > 0 (stock unit).
  - `unit_cost` and `average_cost_after` (`NUMERIC(14,4)`, ≥ 0).
  - `quantity_after` (`NUMERIC(14,3)`: the company's on hand of the product across all locations after the move). With this, Sprint 23/21 valuation on a date is "last move ≤ date × its cost", one row per product.
  - `reason` (nullable) and `note`.
  - `source_type` / `source_id`: both set or both empty, and empty for this sprint's manual moves.
  - `user_id` (FK, set null) and `created_at`.
- **Old constraints carried exactly:**
  - `quantity_positive` (`quantity > 0`)
  - `movement_has_direction` (`from is not null or to is not null`)
  - `movement_not_same_location` (`from is null or to is null or from <> to`)
  - `stock_quantity_non_negative`
  - `reserved_lte_quantity`
  - I add `reserved >= 0`, the cost checks and the source pair check.
- **Indexes:** `(company_id, product_id, id)`, `(company_id, created_at)` (Sprint 24 asks for it), one on each location column, and `(source_type, source_id)`.
- **Average cost stays on `company_products.average_cost`.** The engine always makes sure this row exists. As a result, the used-by warning already counts companies with stock or moves, and `ProductDetail::load` needs no change.

### Stock engine (`src/stock.rs`, one function)
```rust
pub struct NewMove { pub product_id: i64, pub kind: MoveKind, pub from: Option<i64>, pub to: Option<i64>,
    pub quantity: Decimal /* stock unit, > 0, ≤ 3 dp */, pub unit_cost: Option<Decimal> /* receipts; None = current average */,
    pub reason: Option<AdjustmentReason>, pub note: Option<String>, pub source: Option<(&'static str, i64)> }
pub async fn apply(company: &Company, moves: Vec<NewMove>) -> laravel::Result<Vec<StockMove>>
pub async fn create_main_warehouse(company: &Company) -> laravel::Result<Location>
pub async fn totals(company_id: i64, product_id: i64) -> laravel::Result<(Decimal /*on hand*/, Decimal /*reserved*/)>
```
`apply` opens its own `audit::transaction`, so a call nested inside a caller's transaction joins it. It runs these steps:

1. **Check every move.** The product must be Stocked. Locations must be this company's and active. At least one end, ends not equal, quantity above 0 with at most 3 decimals, and a receipt needs a to-location.
2. **Lock in this order, products by `product_id` (no lock is ever upgraded, so there are no deadlock cycles):**
   1. If the company has no `company_products` row yet: `CompanyProduct::locked_for` (product row `FOR UPDATE`), then create the row.
   2. Otherwise: the product row `shared_lock()` (`FOR SHARE`), so its type and stock unit can't change mid-move without blocking other companies, then the `company_products` row `FOR UPDATE`.
   3. Then the `stock_levels` rows in `location_id` order, creating missing ones.

   This matches the order the settings save already uses (product, then settings row). It means the per-(company, product) settings row is the real point where moves queue up; that is natural, because the average cost needs the company-wide on-hand quantity anyway.
3. **Write each move** in input order. Available stock is on hand − reserved. A move that would take more than is available fails with `invalid!(quantity => "Only 3 pcs available at WH/Stock.")` and nothing is written.
4. **Update levels and cost.** Each level is updated with `update!`, and the average cost with `update!` on the settings row (its listener writes the "Average cost: a → b" entry).
5. **History.** `StockMove` implements `Audited`: record type `stock_move`, `.on("product", id)`, this company only. Events are `stock.received`, `stock.adjusted` and `stock.transferred`. The tracked fields are Quantity ("10 pcs"), From, To, Reason and Note. There is deliberately no cost field, so no extra hiding is needed: the cost change already goes through the `product_settings` entry, which the History panel and Audit log hide without `products:edit`.

### Average cost (moving average, per company)
- **Receipt:** new average = (on hand × average + received × unit cost) ÷ (on hand + received), rounded half up to 4 decimals. With nothing on hand, it becomes the received cost. Guard against dividing by zero.
- **Everything else** (adjustment in, adjustment out, transfer, and later deliveries) moves at the current average and leaves it unchanged. A negative adjustment never raises it.
- When stock reaches 0, the cost stays; the next receipt replaces it.
- No revaluation: a wrong receipt cost is fixed by adjusting out and receiving again.

### Units
- Moves, levels and every quantity on screen are in the product's stock unit.
- Receive accepts any unit in the product's unit category (default: the company's purchase unit, otherwise the product's). The conversion is `Unit::to_stock(qty, unit, stock_unit)`: quantity × factor ÷ stock factor, rounded half up to 3 decimals. A result of 0 is refused. The price per entered unit becomes a cost per stock unit, rounded half up to 4 decimals. Sprint 15 reuses this.
- Adjust and Transfer are in the stock unit only.
- `units::is_in_use` needs no change. A move is in the product's stock unit, which is locked once moves exist, and that unit is already counted through `products.stock_unit_id`. A test proves this, which closes the carried note.

### Locks on the product
- **`products::update`:** inside the transaction, lock the product `FOR UPDATE` first, then refuse a change of type or stock unit if `StockMove` rows exist for the product in any company. Today `check()` runs before the transaction, which leaves a race with the engine.
- **`product_settings::update`:** refuse a changed `average_cost` (compared after normalizing) when the company has moves of the product. The form shows the cost read-only with "Set by stock moves" (`settings.averageCostLocked`).
- **Reorder level on a Service:** kept in the database, hidden on the form and ignored by Sprint 23's reorder report. This is the "kept for now" decision, made final.

### Permissions and default groups
No new permissions. The existing ones are used as follows:

| Action | Permission |
|---|---|
| Stock list | `stock-levels:view` |
| Moves list | `stock-movements:view` |
| Receive | `stock-movements:create` |
| Transfer | `stock-movements:transfer` |
| Adjust | `stock-movements:adjust` |
| Warehouses and locations | `locations:view/create/edit/delete` |
| Unit cost, value, typing a receipt price | `products:edit` (same rule as average cost) |

The default groups already fit: Inventory User has view, create and transfer; Manager adds adjust and the location permissions; Viewer has the view permissions. `stock-levels:edit` ("Edit reorder levels") stays unused, because the reorder level stays under `products:edit`.

### Screens
New menu items under Inventory: Stock `/stock`, Moves `/stock/moves`, Locations `/locations`.

- **Stock** (`stock-levels:view`)
  - One row per product and location: product, SKU, location, on hand, reserved, available, unit. With `products:edit`, also a Value column (on hand × average cost, rounded half up per row, no total).
  - Search by product name or SKU. Filters: `?product=`, warehouse, location, category, "Include empty" (off by default).
  - Group by location or product, numbered pages, Export.
  - Toolbar buttons Receive, Adjust and Transfer, each shown by permission. Each opens a dialog: product (`RecordPicker` server mode, first real use, `/products/search?stocked=1`), location select(s), `QuantityInput`, and for Receive a unit select and `MoneyInput` price.
  - A row action pre-fills its product and location.
  - The dialogs POST to `/stock/receipts`, `/stock/adjustments` and `/stock/transfers` (sub-resource `store` handlers), which redirect back with a toast.
  - One product per operation.
- **Moves** (`stock-movements:view`)
  - Columns: date (company timezone), product, from, to, quantity with unit, kind, reason, by, document. With `products:edit`, also unit cost.
  - Search, filters product, location (either end), kind, reason and date range, numbered pages, Export.
- **Locations** (`locations:view`)
  - One list grouped by warehouse, with record pages for warehouses and locations, each with History.
  - Create needs `locations:create`. Rename and Archive/Restore need `locations:edit`.
  - A location can't be archived while it has stock or reservations, and the main location can't be archived at all. A warehouse can be archived only once all its locations are.
  - Delete needs `locations:delete` and works only on a location never used.
  - No Export, as for Categories and Units.
- **Product page summary buttons** (as already planned):
  - On hand: sum of this company's levels; needs `stock-levels:view`; opens `/stock?product=ID`.
  - Forecast: on hand − reserved + 0 incoming; needs `stock-movements:view`; opens `/stock/moves?product=ID`.
  - Neither is shown on a Service.
  - Props: `stock: { onHand?, forecast?, unit }`.
- **Margin** (as planned): price used − average cost, at 4 decimals, and percent = margin ÷ price × 100, rounded half up to 1 decimal. It shows "—" when there is no price, the price is 0, or the cost is 0. Props: `margin: { amount, percent } | null`, sent only with `products:edit`.

### Main warehouse
`stock::create_main_warehouse(&company)` creates "Main warehouse" (`WH`) with its main location "Stock", inside `audit::transaction` (System entries, like the default groups). It is called next to `access::create_default_groups` in the seeder and in `tests/it/support` (`two_companies`, `gamma`), and later by company creation. Sprint 18's "company's main location" is the location with `is_main`.

### Seeder
- **Alpha:** main WH plus Shelf A, Shelf B and Returns.
- **Beta:** main WH plus a second warehouse "North" (`NW`) with its Stock.
- **Through `stock::apply`:** receipts at 2–3 different costs, a few adjustments (Damaged, Stock count) and transfers for about 80% of the Stocked products. Some are left at 0, and one sits below its reorder level.
- The seeder runs `without_events`, so seeded moves and cost changes have no history entries; the ledger, levels and costs still agree. All seeded moves are dated today, which matters for the Sprint 24 trend later.

### Proving the lock against a real database
Every test connection is pinned inside the test's own transaction (`refresh.rs`: every registered connection runs in `Mode::Test`, pinned). So the proof is a separate test:

- An `#[ignore]` test in `tests/it/stock_locks.rs`, using `#[laravel::test(app = app::testing::real_database)]`. The macro supports `app = path` (checked in `laravel-rust-macros-0.2.0/src/testing.rs`).
- The new factory in `src/testing.rs` builds the app without `refresh_database()`, with `DATABASE_URL` taken from `STOCK_LOCKS_DATABASE_URL`, and refuses to run if that is unset or names the dev database.
- The test commits its own setup, then:
  1. runs 10 concurrent `stock::apply` transfers of 5 out of a location holding exactly 5, each in its own `task::spawn` (outside any transaction, so separate pooled connections). It checks that exactly one succeeds, the source ends at 0, the destination at 5, and there is one move;
  2. runs two concurrent two-product moves given in opposite order and checks both succeed (no deadlock);
  3. repeats 20 rounds.
- `scripts/check-stock-locks.sh` creates a throwaway database (`flux_stock_locks`), migrates it with `DATABASE_URL=... laravel migrate:fresh`, runs `cargo test --test it stock_locks:: -- --ignored`, then drops the database.
- It runs at wrap-up, not in CI until Sprint 21.

### What it deliberately leaves out
- Virtual locations, sub-locations, routes, lots and serial numbers.
- Multi-line operations and stock-count sessions ("set to counted quantity").
- Document numbers for manual moves, and back-dated moves.
- Cost revaluation, a stock value total, and the reorder report (Sprint 23).
- Negative stock.
- Moving reorder levels under `stock-levels:edit`.

## 2. Parallel build

**Phase 1, Part A "Stock core" (one developer; must land first).** Files:
- the new migration
- `src/models/stock.rs` (new): `Warehouse`, `Location`, `StockLevel`, `StockMove`, `MoveKind`, `AdjustmentReason`, factories and `Audited` impls
- `src/models/mod.rs`
- `src/models/company.rs` (`#[has_many] warehouses, locations` for `scope_bindings`)
- `src/models/unit.rs` (`Unit::to_stock`, price conversion)
- `src/stock.rs` (new) and `src/lib.rs`
- `src/audit.rs` (EVENTS, RECORD_TYPES, labels), `resources/js/lib/history.ts` and its test, `src/listeners/audit.rs`
- `src/routes/web.rs` (all Sprint 8 routes), `src/http/handlers/mod.rs`, plus every new handler file as a stub with its final signature
- `resources/js/lib/navigation.ts` and its test
- `tests/it/support/mod.rs` (main warehouse in `two_companies` and `gamma`; helpers `main_location`, `location(&company, warehouse, name)`, `receive(..)`)
- `tests/it/stock_engine.rs`

It runs the full suite, because the new System entries from the main warehouse may change audit counts in older tests.

**Phase 2, in parallel:**
- **B, Locations admin:** `handlers/warehouses.rs`, `warehouse_archives.rs`, `locations.rs`, `location_archives.rs`; `pages/locations/Index.tsx`, `pages/locations/Form.tsx`, `pages/warehouses/Form.tsx`; `types/locations.ts`; `tests/it/locations.rs`.
- **C, Stock operations and lists:**
  - handlers `stock_levels.rs`, `stock_level_exports.rs`, `stock_moves.rs`, `stock_move_exports.rs`, `stock_receipts.rs`, `stock_adjustments.rs`, `stock_transfers.rs`, and `product_searches.rs` (`stocked`)
  - pages `pages/stock/Index.tsx`, `pages/stock/Moves.tsx`, `components/stock/{receive,adjust,transfer}-dialog.tsx`; `types/stock.ts`
  - tests `tests/it/stock_operations.rs`, `tests/it/stock_lists.rs`
- **D, Product page and locks:** `handlers/products.rs` (summary props, margin, type and stock-unit lock under the product lock), `handlers/product_settings.rs` (cost lock), `pages/products/Form.tsx` (summary buttons, margin, read-only cost, reorder level hidden on a Service), `types/catalog.ts`, `tests/it/stock_product_page.rs`.
- **E, Seeder and lock check:** `database/seeders/mod.rs`, `tests/it/seeding.rs`, `src/testing.rs` (the `real_database` factory), `tests/it/stock_locks.rs`, `scripts/check-stock-locks.sh`.

Nobody but A touches `web.rs`, `handlers/mod.rs`, `lib.rs`, `audit.rs`, `history.ts`, `navigation.ts`, `models/*` or `tests/it/support`. Test files are modules of `tests/it/main.rs`: Part A creates every Phase 2 test file as an empty module (`locations.rs`, `stock_operations.rs`, `stock_lists.rs`, `stock_product_page.rs`, `stock_locks.rs`) with its `mod` line, so Phase 2 parts never edit `main.rs`. Part A also adds every Sprint 8 route with its handler as a stub (final signature, returns 404), but no menu entries: each of B, C and D adds its own Inventory menu entry in `navigation.ts` (its own line only) once its pages work.

**Slices (each tested, reviewed and committed on its own, in this order as they become ready):**
1. **A, Stock core:** tables, models, engine, main warehouse, history, route stubs. Checked by tests only (no screens yet). Commit `feat: Sprint 8 stock core`.
2. **E, Seeder and lock check:** seeded stock and the real-database lock script. Checked by reseeding and running `scripts/check-stock-locks.sh`. Commit on its own.
3. **B, Locations admin**, 4. **C, Stock operations and lists**, 5. **D, Product page and locks:** built in parallel after A; each gets its own tester, review, browser check by the user and commit as soon as it is ready. The last of them ticks the plan and bumps the version to 0.8.0.

**Contract:**
- **Routes** (all in the scoped `/{company}` group):
  - `GET /stock` → `stock_levels::index`; `GET /stock/export` → `stock_level_exports::index`
  - `GET /stock/moves` → `stock_moves::index`; `GET /stock/moves/export` → `stock_move_exports::index`
  - `POST /stock/receipts` → `stock_receipts::store`; `POST /stock/adjustments` → `stock_adjustments::store`; `POST /stock/transfers` → `stock_transfers::store`
  - `GET /locations` → `locations::index`; `/locations/create`, `POST /locations`, `GET|PUT|DELETE /locations/{location}`, `POST|DELETE /locations/{location}/archive`
  - `/warehouses/create`, `POST /warehouses`, `GET|PUT /warehouses/{warehouse}`, `POST|DELETE /warehouses/{warehouse}/archive`
  - Both exports use `exports_limit()`.
- **Rust:** the `stock::apply`, `NewMove`, `create_main_warehouse` and `totals` signatures above. Engine error keys are `quantity`, `product_id`, `from_location_id`, `to_location_id`, `unit_cost`, `reason` and `note`; `Unit::to_stock`/`price_to_stock` use `unit_id`. Part C names its form fields to match (`reason`, `note`, `unit_id`) and validates its own price field (a price per entered unit) before converting. Handlers check their own form's location fields first. `Location::full_names(company_id) -> HashMap<i64, String>`.
- **Props:**
  - Product page: `stock?: { onHand?: string; forecast?: string; unit: string }`, `margin?: { amount: string; percent: string } | null`, `settings.averageCostLocked: boolean`.
  - Quantities are sent as `with_scale(3)` strings and costs as `with_scale(4)` strings.

## 3. Framework risks and surprises
- **`#[ignore]` with `#[laravel::test(app = ..)]`:** I checked that `app = path` exists; I did not check that `#[ignore]` passes through the macro. If it doesn't, gate the test on the environment variable being set.
- **Unregistered connections:** `DatabaseManager::connect` may still get test-mode pinned pools inside a refreshed test. That is why the lock check uses its own app without `refresh_database`.
- **Dividing by zero:** `Decimal` division is `bigdecimal` underneath and may panic on zero. Guard the average-cost and margin divisions.
- **`shared_lock()`:** check that it emits `for share` on a model query (the spike says it exists).
- **A settings row created with only defaults** (first adjustment in): `logged_on_create` drops every field. Check that the audit code writes no empty entry.
- **`stock_moves` has no `updated_at`:** check that `#[model]` is fine without it.
- **Seeder events:** the seeder runs `without_events`, so seeded moves have no history. The audit-count assertions in `tests/it/seeding.rs` stay as they are, but the main warehouse's System entries (if not muted) change them.
- **Route parameters:** they must match the relations (`{warehouse}` → `Company::warehouses`, `{location}` → `Company::locations`).
- **Menu matching:** `/stock/moves` and `/stock` are both menu items; `findCurrent` takes the longest match, which works.
- **Locking `products` `FOR UPDATE`** blocks foreign-key checks of other companies' inserts; this design takes it only on a company's first move of a product.

## Changes after testing and review

Part A review (2026-12-08, reviewer + security, no blocking findings):
- **Lock order now starts with locations:** `stock::apply` locks the move's locations `FOR SHARE` in id order and re-checks `active`, before the product locks. Archiving or deleting a location (Part B) locks the location `FOR UPDATE` first, then checks its levels, inside the same `audit::transaction`; archiving a warehouse locks its locations the same way. Otherwise a receipt and an archive could both commit and leave stock in an archived location.
- **Only the stock engine writes `stock_levels`** (Sprint 19's reservations too, or they take the same settings-row lock); the negative-stock guarantee depends on every level write holding the company's `company_products` row `FOR UPDATE`.
- **Callers of `stock::apply`:** pass every product of one operation in one call (the `product_id` lock order holds only within a call; Sprint 15 receipts). Sprint 20 (transfers between companies): calling `apply` for two companies on the same product in one transaction upgrades the product lock (FOR SHARE, then FOR UPDATE on the second company's first move) and can deadlock; lock products in id order up front or create the settings rows first.
- **Size limits:** the engine refuses a quantity ≥ 10^11 and a unit cost ≥ 10^10 with a field error (not a 500); Part C's forms also cap them and limit the note to 1,000 characters.
- **Product page history (Part D):** without `stock-movements:view`, `stock_move` entries are left out of the product page's History (otherwise sales users could rebuild stock per location from them); test with a `sales_own` user.
- **Direct database writes:** Postgres rounds a value to the column's scale before any check or trigger sees it, so 1.2345 written straight to `quantity` is stored as 1.235, and a Service's move written straight to the table isn't refused either. The engine refuses both; the database refuses 0, negatives, no ends and the same location on both ends. No trigger (the engine is the only writer).
- **Archived or hidden products:** the engine accepts them (a PO line for a product archived later must still be receivable in Sprint 15); the stock pickers (`/products/search?stocked=1`, Part C) leave out archived products and those hidden in the company.
- **Kept from the developer:** stricter engine checks (a receipt has no source, a transfer both ends, an adjustment one end and a reason, Other needs a note, only a receipt has a cost); `warehouse.archived/restored` and `location.archived/restored` events; quantities shown as "10 pcs" in history; a database check that the main location stays active (Part B refuses it first with a field error); "Active: Yes" in created entries.
- Known and accepted: the "Only 3 pcs available at WH/Stock" refusal tells a user who may transfer but not view stock levels how much is available (no default group has that mix).

User decisions during the build (2026-12-08):
- **A new warehouse creates its own main location "Stock"** (like Odoo), in the same save as the warehouse (Part B fix round). It is an ordinary location (`is_main` stays the company's one main location).
- **The Audit log hides `stock_move` entries without `stock-movements:view`**, like the product page: the Audit log page, its event and record-type filters, and the Audit export (Part D fix round, `settings/audit_logs.rs`, `settings/audit_exports.rs`).
- For the plan at wrap-up: the average-cost history reads "10.00 → 11.00" (`CompanyProduct::display` uses `money_text`, since Sprint 7), not the plan's "10.0000 → 11.0000"; and the Test (engine) item's "the same rows written straight to the database" covers only 0, negatives, no ends and the same location (Postgres rounds 1.2345, and a Service isn't a database check).
- **Manual receipts (user, 2026-12-08):** a manual Receive needs a note now (Part C fix round: `note` required on `POST /stock/receipts`, the dialog says why); from Sprint 15, a receipt without a source document (no PO) needs `stock-movements:adjust`, so ordinary receiving goes through POs. Background: Receive at the current average is otherwise the same as Adjust → Add without a reason.
- **Receipt price (user, 2026-12-08):** required for users with `products:edit` (a blank price on a first receipt would value stock at 0 with no way to revalue); users without it still receive at the current average cost, with no price field.
