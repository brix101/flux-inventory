@AGENTS.md

# Flux project rules

Flux is an Odoo-style back office (no landing page): many companies share one product catalog, with per-company stock, purchasing and quotations, per-user access groups, and an audit trail of who changed what. It is a rewrite of the old TypeScript app (only in git history now) as one Laravel for Rust app with Inertia + React.

## Where things stand
- The plan is `docs/laravel-rust-migration-plan.md`: one checklist, one sprint at a time, each testable on its own. Tick items as they land; the first unticked sprint is the next one. Framework decisions and the notes for later sprints (audit listener details, locking) are in `docs/decisions/framework-spikes.md`.
- Sprints 0–2 are done (spikes; login, companies and invitations; access groups). Still open from them: checking the pages by hand in a browser, and the Sales "own documents" scope (lands in Sprint 12).
- **Resume point (2026-12-06):** Sprint 3 (audit trail and document numbers) is built by two developers and passes every check (46 tests, clippy clean, frontend clean, dev database reseeded), and is committed and pushed (`06c61d5`), but it is **not yet tested by `tester`, not reviewed and not ticked in the plan**. Next: run `tester` on Sprint 3, then `reviewer` + `security`, fix what they find, then ask the user to check the pages (Users and Groups history panels, Admin → Audit log), tick the plan and commit the fixes.
- Work one sprint at a time and let the user test it in the browser before committing. Start the next sprint only when they say so.

## How sprint work is split (the user asked for this)
The main session only coordinates: it talks to the user, asks their questions, launches agents, reviews what comes back and commits with the user's OK. It never blocks on planning or building. Use the named project agents in `.claude/agents/` (not unnamed forks), in the background, without waiting to be asked: `planner` plans, `developer` builds, `tester` tests, `reviewer` and `security` review; `migrator` (Sprint 15) and `upgrader` (new framework releases) only when that work comes up. They start without this conversation, so every brief must carry the decisions, file ownership and anything the user said that isn't in the plan yet.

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
- Write company data inside `audit::transaction(async || ..)` (not plain `db::transaction`), through model instances (`create!`, `update!(model {..})`, `delete`). It collects the history for the save and writes one entry per record before commit.
- A new audited model needs `impl Audited` (tracked fields with labels, record label, company, subject) plus its three listeners in `src/listeners/audit.rs`. Changes that aren't model columns (group membership, permissions) use `audit::change(record, event, field, old, new)`.
- Code that runs before login (accepting an invitation) sets the actor with `audit::act_as(&user)`, or the entry says "System".
- Document numbers: `numbering::next(&company, "QT")` inside the saving transaction gives `QT-2026-00001` (company's local year; a failed save gives the number back).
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
- Tests run on one database connection, so a test can't prove that a second transaction waits on a lock; check that against a real database (planned for Sprint 5).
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
