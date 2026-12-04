@AGENTS.md

# Flux project rules

The plan lives in `docs/laravel-rust-migration-plan.md` (tick items as they land). Framework decisions are in `docs/decisions/framework-spikes.md`.

## Company scoping
- Company data lives under `/{company}/...` routes in the group that has `ensure_company_member` and `scope_bindings()`. Never add a company-owned route outside that group.
- Company-owned models carry `company_id`. Lists must filter by the current company; there are no global scopes to do it for you.
- Every company-owned feature needs an isolation test using `tests/support` (`two_companies`, `assert_cannot_reach`).

## Permissions
- Permissions are the `Permission` enum in `src/access.rs`; groups and overrides store their names. Add new ones there and to the default groups that should get them.
- Check them in every handler that reads or changes company data: `user.authorize(CompanyPolicy::allows, (&company, &Permission::X))`. Hiding a button in React (`useCan()`) is not a check.
- Anywhere a company is created, call `access::create_default_groups`. In tests, `put_in_groups(&company, &user, &["sales_manager"])` gives access.

## Audit and writes
- Write company data inside `db::transaction`, through model instances (`create!`, `update!(model {..})`, `delete`).
- No bulk writes (`update!` on a query, `insert`, `upsert`, query `delete`) and no `.quietly()` on audited models: they skip events, so they skip the audit trail.

## Dev
- `docker compose up -d --wait`, then `laravel migrate:fresh --seed` for a clean database. Seeded logins (password `password`): `admin@flux.test` (super admin), `ana@flux.test` (Alpha and Beta), `ben@flux.test` (Beta).
- Add UI components with the shadcn CLI (`npx shadcn@latest add <name>`), not by hand. The style is Base UI (`base-nova`), so components take a `render` prop instead of `asChild`.
- No `Co-Authored-By` lines in commit messages.
