# Sprint 0 spikes: Laravel Rust 0.2.0

Checked 2026-12-05 against the docs bundled with `laravel-rust` 0.2.0 and 6 tests in `tests/spike.rs` (all passing). The spike code (`spike_*` tables, `src/models/spike.rs`, the `/spike/...` route) is temporary: remove it when Sprint 1 adds the real company tables.

| # | Question | Result | Decision |
|---|---|---|---|
| S1 | Global scope to add `company_id` to every query? | **No.** Only local scopes (`fn x() -> Condition`, `.scope(...)`). Nested routes with `scope_bindings()` do return 404 for a child that isn't the parent's (tested) | Company id in the URL with `scope_bindings`, plus an explicit company filter on every list, plus the isolation test helper. See "Company scoping" below |
| S2 | Row locking? | **Yes.** `lock_for_update()`, `shared_lock()`, `skip_locked()`, `no_wait()` on `db::table` and model queries; SQL ends `for update` (tested) | Use it in the stock engine, inside `db::transaction`. Real concurrent blocking couldn't be tested here (each test runs inside one transaction); check it in Sprint 8 against a real database |
| S3 | Audit writes in the same transaction, with old and new values? | **Yes.** A `#[listener(at_dispatch)]` on `Updated<T>` runs inside the transaction; `event.changes.iter()` gives column, old, new; the listener can read request context. A failed transaction leaves no audit row (tested) | Audit with `at_dispatch` listeners on `Created/Updated/Deleted<T>` for each audited model. Domain actions always wrap writes in `db::transaction` |
| S4 | Authorization with the active company? | **Yes.** `#[policy]` with async methods, `before()` for super admins, `user.authorize(...)`, input structs with `#[validate(authorize(...))]`, and Inertia ability sharing. A policy can read the active company from `context::get_hidden` (tested) | Policies per model. A `#[laravel::once]` function loads the user's permissions for the active company once per request |
| S5 | Postgres row-level security with pooled connections? | Not tested. It would need `SET LOCAL app.company_id` at the start of every transaction, and queries outside an explicit transaction run on any pooled connection | **Skip RLS.** Rely on composite foreign keys, scoped route bindings, policies and isolation tests. Revisit only if needed |
| S6 | Do bulk writes skip hooks and events? | **Yes.** `update!` on a query, `insert`, `upsert`, query `delete` and `.quietly()` skip them, so they skip the audit (tested) | Rule in `CLAUDE.md`: no bulk writes or `.quietly()` on audited models. Update models one by one, or write the audit row by hand next to the bulk write |

## Details for the next sprints

**Audit listener** (Sprint 3)
- `Change.old` and `Change.new` are `laravel::db::Value`, which has no public JSON conversion. Write a small `fn value_to_json(&Value) -> serde_json::Value` (match on the variants, with a catch-all because the enum is `#[non_exhaustive]`).
- Leave `updated_at` out of the diff: it changes on every update.
- `queued` listeners only get column names, not values. Audit listeners must stay `at_dispatch`.
- An update with no real change skips the query and the events, so "no change, no audit row" comes for free.

**Company scoping** (Sprint 1): decided 2026-12-05, company in the URL
- Routes for company data live under `/{company}/...` in a group with `scope_bindings()`. A record from another company then 404s at binding, before any handler code runs.
- A middleware on that group checks the user is a member of `{company}` (403 otherwise) and puts the company id in the context with `context::add_hidden`.
- Lists use a local scope, e.g. `Product::in_company(id)`. Global scopes don't exist, so the isolation test helper is what catches a missing filter.
- Bonus: two browser tabs can work in two companies at once.
- Rejected: keeping the active company in the session, as Odoo does, and checking `record.company_id` in every policy. A handler that forgets `authorize` would leak another company's record.

**IDs**
- The skeleton's `users.id` is a big integer (`id()`), not a UUID. Keep big integers for all tables (the framework's default; simpler bindings and factories) unless there's a reason to expose unguessable ids. Scoped bindings and policies already block guessing other companies' ids.

**Locking** (Sprint 8, done): `tests/it/stock_locks.rs` runs real concurrent transactions on a throwaway database (`scripts/check-stock-locks.sh`) and confirms a second move waits for the first and that a location archive and a receipt can't both commit. The stock engine's lock order is in `CLAUDE.md` (code map, `src/stock.rs`).

**Locking the shared product row** (Sprints 8 and 15): `CompanyProduct::locked_for` takes `FOR UPDATE` on the shared `products` row, so every company's settings save for that product waits on it. When one transaction locks several products (receiving a PO with many lines), lock them in `product_id` order so two receipts can't deadlock each other. Consider `for no key update` instead: it still serializes the settings saves but doesn't block inserts of rows that reference the product (stock moves, PO lines) through their foreign keys.
