@AGENTS.md

# Flux project rules

Flux is an Odoo-style back office (no landing page): many companies share one product catalog, with per-company stock, purchasing and quotations, per-user access groups, and an audit trail of who changed what. It is a rewrite of the old TypeScript app (only in git history now) as one Laravel for Rust app with Inertia + React.

## Where things stand
- The plan is `docs/laravel-rust-migration-plan.md`: one checklist, one sprint at a time, each testable on its own. Tick items as they land; the first unticked sprint is the next one. Framework decisions and the notes for later sprints (audit listener details, locking) are in `docs/decisions/framework-spikes.md`.
- Sprints 0–2 are done (spikes; login, companies and invitations; access groups). Still open from them: checking the pages by hand in a browser, and the Sales "own documents" scope (lands in Sprint 7).
- Work one sprint at a time and let the user test it in the browser before committing. Start the next sprint only when they say so.

## Stack
- `laravel-rust = "=0.2.0"` (beta), Rust pinned in `rust-toolchain.toml`, Postgres 18 in Docker Compose, Inertia v3 + React 19 + TypeScript + Tailwind, shadcn `base-nova`.
- The framework is new: never guess its APIs. Read the bundled docs; `.agents/skills/writing-laravel-rust-apps/scripts/docs-path.sh` prints their folder.

## Code map
- `src/access.rs`: the `Permission` and `App` enums, the default groups, loading a user's permissions (`grants`, once per request), and the write helpers for groups and overrides.
- `src/models/`: `Company` (+ `CompanyPolicy`), `User`, `Invitation`, `Group` (+ `GroupUser`, `GroupPermission`, `PermissionOverride`).
- `src/http/middleware/`: `ensure_company_member` (company routes) and `handle_inertia_requests.rs` (shared props: `auth.user`, `auth.permissions`, `companies`, `currentCompanyId`).
- `src/http/handlers/settings/`: Admin → Users and Groups, one module per resource or sub-resource.
- `tests/support/mod.rs`: `two_companies`, `assert_cannot_reach`, `join`, `group`, `put_in_groups`.

## Company scoping
- Company data lives under `/{company}/...` routes in the group that has `ensure_company_member` and `scope_bindings()`. Never add a company-owned route outside that group.
- Company-owned models carry `company_id`. Lists must filter by the current company; there are no global scopes to do it for you.
- Every company-owned feature needs an isolation test using `tests/support` (`two_companies`, `assert_cannot_reach`).
- Links between company rows use composite foreign keys `(company_id, x_id)` so they can't cross companies (see the access tables migration).

## Permissions
- Permissions are the `Permission` enum in `src/access.rs`; groups and overrides store their names. Add new ones there and to the default groups that should get them.
- Check them in every handler that reads or changes company data: `user.authorize(CompanyPolicy::allows, (&company, &Permission::X))`. Hiding a button in React (`useCan()`) is not a check.
- Anywhere a company is created, call `access::create_default_groups`. In tests, `put_in_groups(&company, &user, &["sales_manager"])` gives access.

## Audit and writes
- Write company data inside `db::transaction`, through model instances (`create!`, `update!(model {..})`, `delete`).
- No bulk writes (`update!` on a query, `insert`, `upsert`, query `delete`) and no `.quietly()` on audited models: they skip events, so they skip the audit trail.
- A check that must undo a change (like `access::ensure_an_administrator`) runs inside the same transaction, after the change, and returns `invalid!`.

## Framework gotchas (0.2.0)
- Inertia shared props run before route middleware, so the context value from `ensure_company_member` isn't there yet; the current company comes from the first URL segment.
- There is no SMTP transport: dev uses `MAIL_MAILER=log`, so invitation links appear in the server log.
- In tests, `.json(..)` requests that fail validation get a 422, so use `assert_invalid(&[..])`; form posts with `.from(..)` use `assert_redirect_back_with_errors`.
- Bind fakes to a name (`let _mail = mail::fake();`): dropping them right away restores the real thing.
- `scope_bindings` finds the child through the parent's relation named after the parameter (`{user}` → `Company::users`), so name route parameters after relations.
- There is no `order_by_desc` (use `.order_by(Col.desc())`), and lock SQL is lowercase (`for update`).

## Dev
- `docker compose up -d --wait`, then `laravel migrate:fresh --seed` for a clean database, then `laravel dev` (http://localhost:8000). Only this project's container should be running.
- Seeded logins (password `password`): `admin@flux.test` (super admin), `ana@flux.test` (Alpha: Administrator, Sales Manager, Inventory User; Beta: Sales own documents, Inventory User), `ben@flux.test` (Beta: Administrator, Inventory Manager, Purchase Manager).
- Add UI components with the shadcn CLI (`npx shadcn@latest add <name>`), not by hand. The style is Base UI (`base-nova`), so components take a `render` prop instead of `asChild`. If it asks to overwrite an existing component, answer no (`yes n | npx shadcn@latest add ..`).
- Shared app components live in `resources/js/components` (e.g. `password-input.tsx`, `app-sidebar.tsx`); pages in `resources/js/pages/<area>/`.

## Git
- Work directly on `main`; no feature branches until there is a production deploy.
- Commit and push only when the user asks. Stage files by name, and split unrelated changes into separate commits.
- No `Co-Authored-By` lines in commit messages.
- Before committing, run what CI runs: `cargo fmt`, `cargo clippy --all-targets` (no warnings), `cargo test`, `npm run check`, `npm run types:check`, `npm run build`.
- The Netlify deploy preview on GitHub fails because it was set up for the old static app; ignore it until the user disables it.
