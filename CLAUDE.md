@AGENTS.md

# Flux project rules

Flux is an Odoo-style back office (no landing page): many companies share one product catalog, with per-company stock, purchasing and quotations, per-user access groups, and an audit trail of who changed what. It is a rewrite of the old TypeScript app (only in git history now) as one Laravel for Rust app with Inertia + React.

## Where things stand
- The plan is `docs/laravel-rust-migration-plan.md`: one checklist, one sprint at a time, each testable on its own. Tick items as they land; the first unticked sprint is the next one. Framework decisions and the notes for later sprints (audit listener details, locking) are in `docs/decisions/framework-spikes.md`.
- Sprints 0–6 are done (spikes; login, companies and invitations; access groups; audit trail and document numbers; UI shell and shared pages; shared product catalog; list upgrades). Still open from them: checking the pages by hand in a browser, and the Sales "own documents" scope (lands in Sprint 15).
- **Resume point (2026-12-07):** Sprints 5 and 6 are done, checked in the browser and committed (Sprint 6: numbered pages, page size, Group by, product search and ⌘K; design in `docs/decisions/sprint-6-design.md`); the next sprint is 7 (product images and Excel export), started only when the user says so. Carried from Sprint 6: product search uses `ILIKE '%term%'` (revisit with `pg_trgm` past tens of thousands of products); the search JSON sends `cache-control: private, no-store` (keep it behind the Sprint 18 CDN). The plan now runs to Sprint 26: 5 shared product catalog (with a dev seeder of about 150 products), 6 list upgrades (numbered pages, page size, Group by, product search and ⌘K), 7 product images and Excel export, 8 stock (moves keep their cost), 9 contacts, 10 notes and attachments, 11 POs, 12 receiving, 13 pricelists and taxes, 14 supplier payments, 15 quotations, 16 confirm and deliver, 17 transfers between companies, 18 deploy to Railway (Dockerfile, Cloudflare R2 for files, Resend for mail), 19 move the data, 20 reports and large exports (combined companies), 21 dashboard with charts, 22 customer payments and credit limits, then manufacturing (make to order with sub-assemblies, decided 2026-12-07): 23 bills of materials, 24 manufacturing orders, 25 make to order and sub-assembly chains, 26 manufacturing reports and dashboard. Shared vs per company: products, contacts (customers and suppliers), supplier prices, pricelists and bills of materials are shared, each with an owning company (a label; only a super admin changes it); any company with the edit permission edits them, and Save first warns when other companies use the record; their edits show in both the editing and the owning company's Audit log. Shared prices keep their currency and apply only where it matches (never converted). Stock, average cost, taxes, documents, payments, numbers stay per company. Sprint 5's design and its later changes are in `docs/decisions/sprint-5-design.md`. Carried, for when company editing lands: refuse company codes that clash with top-level routes; validate company currency codes. Carried to Sprint 8: negatives are refused in the decimal fields, so adjustments use a direction plus a positive quantity; decide what happens to reorder levels when a product becomes a Service (kept for now); `units::is_in_use` and "used by" must also count stock moves (and PO/quotation lines in Sprints 11 and 15); lock several products in `product_id` order (see `framework-spikes.md`). Carried to Sprint 7: product child routes (images) go in their own `scope_bindings()` group, because the product routes opt out of it. Carried to Sprint 18 (deployment): a non-owner database role (audit trigger), trusting `X-Request-Id`/client IP only from the proxy, `APP_URL` and debug off, a 503 maintenance page (`APP_MAINTENANCE` middleware). Small cleanup any time: `GroupForm.app` still lists the app keys by hand.
- Work one sprint at a time and let the user test it in the browser before committing. Start the next sprint only when they say so.

## How sprint work is split (the user asked for this)
The main session only coordinates: it talks to the user, asks their questions, launches agents, reviews what comes back and commits with the user's OK. It never blocks on planning or building. Use the named project agents in `.claude/agents/` (not unnamed forks), in the background, without waiting to be asked: `planner` plans, `developer` builds, `tester` tests, `reviewer` and `security` review; `migrator` (Sprint 19) and `upgrader` (new framework releases) only when that work comes up. They start without this conversation, so every brief must carry the decisions, file ownership and anything the user said that isn't in the plan yet.

1. **Plan:** `planner` reads the plan, the code and the framework docs for the next sprint (or a new question from the user, like how receiving should work) and returns a proposal: recommended design, checklist changes, whether the sprint fits one cycle (about 2 weeks) or should be split into another sprint, how to split the build into parts that touch different files, and the questions only the user can answer, each with a recommended answer. It doesn't edit any file.
2. **Decide:** the main session puts the proposal and questions to the user, then hands the answers to `planner`, which writes the change into `docs/laravel-rust-migration-plan.md` (and nothing else).
3. **Build:** one `developer` per part, launched together, each given its exact files and told which files belong to the others. Each reads the framework docs first, writes the code and tests, runs every check listed under Git, and reports files changed, decisions that differ from the plan, framework surprises, and check results. Developers never commit, push, edit the plan or `CLAUDE.md`, or reset the dev database.
4. **Test:** when the developers are done, `tester` checks the result independently: maps every checklist and Test item to a test, adds the missing ones (isolation, permissions, history, money, edge cases), tries to break it, and smoke-runs the new pages. It only adds tests; bugs come back as a report, and the main session sends them to a `developer` (fix mode) to fix, then the tester checks again.
5. **Review:** `reviewer` and `security` run in parallel on the same diff (read-only). The main session merges their findings into one table, marking security ones **[security]**; blocking findings go back to a `developer` (fix mode) (at most 2 rounds, then ask the user), and a finding that needs a design change goes to `planner` and the user.
6. **Wrap up:** the main session checks the key claims, runs the full checks once more, ticks the plan, adds new rules or gotchas to `CLAUDE.md`, reseeds the dev database, and tells the user what to try in the browser (the user checks the pages by hand). Commit only with the user's OK.

Agents can't ask the user anything mid-task: when one comes back blocked, the main session asks the user and resumes that agent with the answer.

## Skills
The Laravel for Rust skills (backend, models, validation, auth, queues, testing, Inertia + React frontend, upgrading) live in `.agents/skills/`, linked as `.claude/skills` so Claude Code loads them. Use them before writing code in their area.

## Stack
- `laravel-rust = "=0.2.0"` (beta), Rust pinned in `rust-toolchain.toml`, Postgres 18 in Docker Compose, Inertia v3 + React 19 + TypeScript + Tailwind, shadcn `base-nova`.
- The framework is new: never guess its APIs. Read the bundled docs; `.agents/skills/writing-laravel-rust-apps/scripts/docs-path.sh` prints their folder.

## Code map
- `src/access.rs`: the `Permission` and `App` enums, the default groups, loading a user's permissions (`grants`, once per request), and the write helpers for groups and overrides.
- `src/models/`: `Company` (+ `CompanyPolicy`), `User`, `Invitation`, `Group` (+ `GroupUser`, `GroupPermission`, `PermissionOverride`), `UnitCategory` and `Unit` (fixed ids 1–4: `UnitCategory::COUNT..`, `Unit::PCS..`), `Category` (`category_paths`, `descendant_ids`, pure `paths`/`descendants`), `Product` (+ `ProductType`, `price_used`, `PriceSource`), `CompanyProduct` (`for_company`, `locked_for`).
- `src/list.rs`: shared list helpers (`page_size` 25/50/100 else 50, `GroupHeader`, `headers(page_keys, counts, label)` for Group by). `Product::hidden_in(company_id)`, `ProductType::key()`/`from_key`, `Category::tree_order(&paths, search)`. Product search: `handlers/product_searches.rs` (JSON) with `hooks/use-record-search.ts` (RecordPicker server mode, ⌘K).
- `src/unique.rs` (`explain_unique_violation`: a unique clash from a race becomes the normal validation error), `src/money.rs` (`round_half_up`; the framework's `Decimal::round` is half-even).
- `src/http/middleware/`: `ensure_company_member` (company routes) and `handle_inertia_requests.rs` (shared props: `auth.user`, `auth.permissions`, `companies`, `currentCompanyId`).
- `src/http/handlers/settings/`: Admin → Users and Groups, one module per resource or sub-resource.
- Frontend: `resources/js/lib/navigation.ts` (menus by app, gated by permission; add a screen's entry here), `components/list/*` + `lib/list-query.ts` (shared list page, filters in the URL), `components/record/*` (record page with History aside), `components/fields/*` (money, quantity, date, record picker), `lib/money.ts` (`formatMoney`), `lib/dates.ts`, `lib/flash.ts`, hooks `useCompany`/`useCurrentCompany`, `useConfirm`, `useUnsavedChanges`. New screens use `ListPage`/`RecordPage`; amounts go through `MoneyInput` and `formatMoney`.
- `tests/support/mod.rs`: `two_companies`, `assert_cannot_reach`, `join`, `group`, `put_in_groups`, `product(owner, name, sku)`, `gamma`, `manager_of`, `use_currency`, `entries`, `page_history`, `edit_form`, `save_product`, `set_price_here`.

## Company scoping
- Shared records (products, categories, units; later contacts, supplier prices, pricelists) have no `company_id` and no relationship from `Company`; per-company settings live in `company_*` tables (`company_products`). A shared model that `belongs_to` its owner company needs its routes in `without_scoped_bindings()` (scoping also follows a lone `belongs_to` on the child, and non-owners would 404); its child routes then go in their own `scope_bindings()` group.
- Company data lives under `/{company}/...` routes in the group that has `ensure_company_member` and `scope_bindings()`. Never add a company-owned route outside that group.
- Company-owned models carry `company_id`. Lists must filter by the current company; there are no global scopes to do it for you.
- Every company-owned feature needs an isolation test using `tests/support` (`two_companies`, `assert_cannot_reach`).
- Links between company rows use composite foreign keys `(company_id, x_id)` so they can't cross companies (see the access tables migration).

## Permissions
- Permissions are the `Permission` enum in `src/access.rs`; groups and overrides store their names. Add new ones there and to the default groups that should get them.
- Check them in every handler that reads or changes company data: `user.authorize(CompanyPolicy::allows, (&company, &Permission::X))`. Hiding a button in React (`useCan()`) is not a check.
- Anywhere a company is created, call `access::create_default_groups`. In tests, `put_in_groups(&company, &user, &["sales_manager"])` gives access.

## Audit and writes
- Shared record types are listed in `audit::SHARED_RECORD_TYPES`: their entries show on the record's page in every company. An owned record sets `Record::owned_by(owner)`, so its entries also list in the owner's Audit log (`audit_logs.owner_company_id`, no FK on purpose). A first save that should read as a change sets `CREATED_AS_CHANGE`; `Audited::SHOWN_WITH` logs a tracked column together with another (price with currency); `audit::without_field` hides a field from people who may not see it.
- A check-then-insert can race: wrap the save in `unique::explain_unique_violation`, and lock the parent row (`lock_for_update`) before creating a per-company settings row.
- Write company data inside `audit::transaction(async || ..)` (not plain `db::transaction`), through model instances (`create!`, `update!(model {..})`, `delete`). It collects the history for the save and writes one entry per record before commit.
- Helpers that touch audited models (like those in `access.rs`) use `audit::transaction` too, never `db::transaction`: a nested one joins the outer save's entries, or drops them if it fails.
- A new audited model needs `impl Audited` (tracked fields with labels, record label, company, subject; `display` gets the raw value; `audit_event` names special events like `invitation.sent`) plus one `audit::listen::<Model>(events)` line in `src/listeners/audit.rs`. Changes that aren't model columns (group membership, permissions) use `audit::change(record, event, field, old, new)`.
- Code that runs before login (accepting an invitation) sets the actor with `audit::act_as(&user)`, or the entry says "System".
- Document numbers: `numbering::next(&company, "QT")` gives `QT-2026-00001` in one atomic statement (company's local year; codes are 1-8 uppercase letters; called inside the saving transaction, a failed save gives the number back).
- Nobody but a super admin can hand out access they don't hold (`access::grantable`): new overrides, groups and group permissions are checked against the editor's own. Tests that hand out access need an admin who holds it.
- Inviting an existing account always sends an invitation; they accept while logged in as that account.
- No bulk writes (`update!` on a query, `insert`, `upsert`, query `delete`) and no `.quietly()` on audited models: they skip events, so they skip the audit trail.
- A check that must undo a change (like `access::ensure_an_administrator`) runs inside the same transaction, after the change, and returns `invalid!`.

## Money and quantities
- Exact decimals only: `NUMERIC` columns and Rust `Decimal`, never `f32`/`f64`. Amounts and totals `NUMERIC(14,2)` (centavos), unit prices and costs `NUMERIC(14,4)`, quantities `NUMERIC(14,3)`.
- Round half up to centavos once per line (line total and line tax), then sum the rounded lines for the document total. The server calculates every total; ignore totals the client sends.
- Send amounts to React as strings; format them with the shared money formatter in the company's currency. React never does money arithmetic.

## Framework gotchas (0.2.0)
- Inertia shared props run before route middleware, so the context value from `ensure_company_member` isn't there yet; the current company comes from the first URL segment.
- There is no SMTP transport: dev uses `MAIL_MAILER=log`, so invitation links appear in the server log.
- In tests, `.json(..)` requests that fail validation get a 422, so use `assert_invalid(&[..])`; form posts with `.from(..)` use `assert_redirect_back_with_errors`.
- Bind fakes to a name (`let _mail = mail::fake();`): dropping them right away restores the real thing.
- `scope_bindings` finds the child through the parent's relation named after the parameter (`{user}` → `Company::users`), so name route parameters after relations.
- Middleware can take `RequestId`; several middleware go in a tuple: `.middleware((Authenticate, record_audit_actor))`.
- Optional filters: `query.when_some(option, |q, v| ..)`. In tests, deferred props load with `page.load_deferred_props()`.
- The shadcn `pagination` component renders plain `<a>` links (full page reload); use buttons wrapping Inertia's `Link` instead.
- Tests run on one database connection, so a test can't prove that a second transaction waits on a lock; check that against a real database (planned for Sprint 8).
- A task-local set around `db::transaction` is still visible in after-commit callbacks; set it up inside the closure.
- `Value::from(decimal)` in an untyped closure hits an `E0275` recursion overflow; build `Value::Decimal(Some(Cow::Owned(d)))`.
- Inertia `<Deferred rescue>` only fires when the server prop has `.rescue()`. The test page reads props with `prop(path)`.
- To bring a guest back after login, send them to a GET route taking `Authenticated<User>`; `Redirect::intended` returns them there. A handler needing the IP and a validated body takes `ValidRequest<T>` last (`form.request().ip()`).
- `assert_authenticated_as` sees no user on a 403 response; don't use it to check a refused request.
- The frontend formatter is `npx vp fmt <file>` (Prettier gives different output).
- `Authenticate` saves a guest's Inertia GETs as the intended URL too, so the old page reloading after logout became the next login's landing page; `redirect_inertia_guests` runs before it on the signed-in group. In tests an Inertia request needs `x-inertia-version` set, or it gets 409.
- Routes match before files in `public/`, and route parameters can't be restricted by pattern (a type check runs only after middleware). Never add a bare `/{param}` route: it hides `/favicon.ico` and other public files, and `Authenticate` saves them as the intended URL. The company home is `/{company}/dashboard`. Postgres regex checks go in a migration as raw SQL (`tx.query("alter table ..").statement()`).
- Flash toasts listen to `router.on('flash')`, registered once in `app.tsx` before `createInertiaApp` (deferred loads rebuild the flash object, so never key an effect on it). `inertia::flash` fails outside `HandleInertiaRequests`; error responders that run before it (the 419 one in `app.rs`) use `Redirect::with("status", ..)`, read as `props.status`.
- Paginator URLs are absolute, built from the request host: chain `.with_path("/{code}/..")`. `simple_paginate` has no total; `.appends(&filters)` keeps only the query struct's valid fields.
- Inertia's `before` event is synchronous, so the unsaved-changes prompt is `window.confirm`; browser Back isn't covered. `router.put/post` keep state by default, so call `form.setDefaults()` on success.
- The test client doesn't follow redirects unless `.follow_redirects()`; an Inertia request needs `x-inertia-version`. Tests that assert on names must use fixed names, not the factory's random ones.
- Frontend unit tests: `*.test.ts` next to the file, importing from `vite-plus/test`, run by `npm test` (no DOM: test pure helpers). shadcn CLI output must be formatted with `npx vp fmt <file>`. Declare page filter props as `type`, not `interface`.
- `laravel-vite-plugin` refuses to start a dev server when `CI=true`, which broke `vp test` in GitHub CI; `vite.config.ts` leaves it out under Vitest (`process.env.VITEST`). Run `CI=true npm test` to reproduce CI locally.
- There is no general `nulls last` (only for cosine distance): sort with two keys, `expr.is_null()` first. `Expr::from(db::raw!(..))` is `Clone`.
- `request.validate::<T>()` (from `ValidRequest::request()`) reads a second input struct from the same body, so a field can be read only for some users (the super-admin owner field).
- A `{...list}` in `db::raw!` fails at runtime when the list is empty: guard it. `Decimal` serializes as a string with its stored scale (`"12.5000"`); pin it with `.with_scale(n)` or trim with `.normalized()`. A model event carries the in-memory value, not the column's scale.
- A named form (`#[validate(form = "x")]`) scopes errors only for browser requests: `.json()` tests use `assert_invalid`, `.from(..)` tests `assert_invalid_in("x", ..)`, React passes `errorBag: 'x'`.
- Laravel builds test binaries in a shared `~/.cargo/build/laravel-rust/...` folder: never build a copy of the repo elsewhere (it breaks the real tree's binaries; `cargo clean -p flux` recovers). For manual checks use a throwaway database with `DATABASE_URL` from the real tree.
- `access::create_default_groups` writes System `group.changed` entries even inside `without_events` (18 for the two seeded companies).
- There is no `order_by_desc` (use `.order_by(Col.desc())`), and lock SQL is lowercase (`for update`).
- Grouped counts on a model query: a model `Column` has no `.alias()` and model queries have no `add_select`; use `select_column(col)` then `.select((Model::col.expr().alias("key"), col("*").count().alias("count")))` with `.group_by([..])`. `db::raw!(..)` converts into a `db::Condition` (`.into()`), so a model helper can return a condition to combine with `&` and `!`.
- In Postgres `ORDER BY <boolean> DESC` puts NULLs first: write "exact match first" as `case when .. then 0 else 1 end`.
- A lenient `#[laravel::query]` value that fails a rule (like `max_length`) becomes `None`, i.e. absent. Never use a rule on a field where absent means "show everything"; cut or check it in code.
- A handler can't keep a guest's direct visit from becoming the intended URL: `Authenticate` saves it before the handler runs. JSON endpoints are safe (the fetch gets 401). Return JSON with headers as `Json(..).with_header(..)` (handler returns `Result<Response>`).
- A static route like `/products/search` in the scoped group wins over `/products/{product}` in the `without_scoped_bindings()` group.
- Tests: a `#[laravel::test]` that uses factories needs the `app: Application` argument; the test database sorts names in C order (uppercase first); `app.get(..).await.assert_ok().assert_inertia()` on a temporary gives E0716, so bind the response first.
- cmdk 1.1.1 re-sorts shown items by score even with `forceMount`: give server results equal scores with a custom `filter` (cmdk exports `defaultFilter`). Base UI Combobox keeps the server's order with `filter={null}`.

## Dev
- `docker compose up -d --wait`, then `laravel migrate:fresh --seed` for a clean database, then `laravel dev` (http://localhost:8000). Only this project's container should be running.
- Seeded logins (password `password`): `admin@flux.test` (super admin), `ana@flux.test` (Alpha: Administrator, Sales Manager, Inventory User; Beta: Sales own documents, Inventory User), `ben@flux.test` (Beta: Administrator, Inventory Manager, Purchase Manager), `carl@flux.test` (no admin; Alpha only: Sales all documents, Inventory User), `dana@flux.test` (no admin; Alpha: Inventory Manager, Purchase User; Beta: Sales Manager, Inventory User).
- Add UI components with the shadcn CLI (`npx shadcn@latest add <name>`), not by hand. The style is Base UI (`base-nova`), so components take a `render` prop instead of `asChild`. If it asks to overwrite an existing component, answer no (`yes n | npx shadcn@latest add ..`).
- Shared app components live in `resources/js/components` (e.g. `password-input.tsx`, `app-sidebar.tsx`); pages in `resources/js/pages/<area>/`.

## Git
- Work directly on `main`; no feature branches until there is a production deploy. Production will run on Railway, built from a Dockerfile (set up in Sprint 18, before the data move in Sprint 19).
- Commit and push only when the user asks. Stage files by name, and split unrelated changes into separate commits.
- No `Co-Authored-By` lines in commit messages.
- Before committing, run what CI runs: `cargo fmt`, `cargo clippy --all-targets` (no warnings), `cargo test`, `npm run check`, `npm run types:check`, `npm run build`, `npm test`.
