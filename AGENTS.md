# Laravel for Rust Application

This is a full-stack Laravel for Rust application with an Inertia + React + TypeScript + Tailwind frontend.

## Project Layout

- `src/app.rs` — Application configuration (`Application::configure()`), migrations, auth, routing, and middleware.
- `src/routes/` — Route definitions (`web.rs`, `api.rs`, `channels.rs`).
- `src/http/handlers/` — Request handlers organized by resource.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`).
- `src/models/` — Database models and factories.
- `src/config/` — Application configuration structs.
- `src/console/` — Console commands.
- `src/events/` & `src/listeners/` — Application events and listeners.
- `database/migrations/` — Database migrations.
- `resources/js/pages/` — Inertia React page components.
- `tests/` — Feature and direct component tests (`#[laravel::test]`), one folder for each subject. Each folder is one program with a `main.rs` that names its files: add a new file there. A file directly in `tests/` would be a program of its own, about 300 MB.

## Commands

- Run tests: `cargo test` (filter by name, e.g. `cargo test posts`). One folder: `cargo test --test sites`. One file: `cargo test --test sites php_sites::`
- Run app commands: `laravel <command>` (e.g. `laravel route:list`, `laravel list`, `laravel migrate`), or `cargo run -- <command>` if the `laravel` CLI is not installed
- Lint Rust: `cargo clippy --all-targets`
- Format Rust: `cargo fmt`
- Typecheck frontend: `npm run types:check`
- Test frontend: `npx vp test run`
- Check that nothing large grows: `node scripts/check-size.mjs`
- Lint/format frontend: `npm run check` / `npm run check:fix`
- Build frontend assets: `npm run build` (or `npm run build:ssr` for SSR)

## Conventions

- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—use the `writing-laravel-rust-apps` skill to locate and read the exact Markdown docs for the installed `laravel-rust` version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative repositories or abstract wrappers). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Report results with one toast system, `components/Toast`: `notify`, `notifyPromise`, or `visitToast` for an Inertia visit. Flashed `success` and `error` messages become toasts on their own. Offer Undo only when a real reverse action exists; deleting always keeps its confirm.
- An error message says what happened, then one thing to do, and only what the code knows at that place. A message without a next step is not finished.
- Dialogs, menus, popovers and tooltips open and close through `hooks/useSurface`, which keeps what they show until the exit is over. Use `Dialog`, `Menu` and `Tip` before writing another one, and keep a dialog mounted with `open={false}` instead of removing it.
- Every page has the same look. New pages use the shared components: `Card`, `CardHeader`, `CardBody` and `AnswerHead` (`components/Card`), `IconTile` (`components/Tile`), `StepIcon` and `StatusMark` for states, `StatusPill`, `Icon`, `Button`, and `Dialog` with a `size`. Put a new page beside its neighbours, then run `node scripts/responsive/check.mjs <address> --look`: it fails when a page leaves the rule. See "Do all pages look the same?" in `docs/responsive.md`.
- Look at every new or changed screen with 1, 10 and 400 sites, on a phone and on a desktop. `cargo run -- db:seed fleet` adds a team with 20 servers and 400 sites to a local database; see `docs/responsive.md`. Then run `node scripts/responsive/check.mjs` for the page, also with `--fleet`: nothing may end outside its card, lie on something else or break into two lines for lack of room.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.

## Principles

SOLID, DRY, KISS and clean code, as far as they make the next change easier and no further. `docs/architecture.md` says where each part of a page and of a request belongs.

- **One responsibility.** A component, a hook, a handler and a function each have one reason to change. No god files and no god components: CI refuses a component over 300 lines, a Rust function over 100 and a file over 1,000. What is larger today stands in `scripts/large-parts.json` and only gets smaller. Split by what a part is responsible for, never to get under a number.
- **One place for a rule.** Whether a site can have its first deploy is decided in `check_set_up` (`src/actions/deployments.rs`), and everything else asks it. Code that only looks alike may stay apart.
- **Dependencies go one way.** Routes, handlers, actions, then models and services. `crates/sokmo-engine` knows nothing of the panel.
- **Wrong states cannot be written.** Enums and types, such as `RestoreStatus` in `src/models/backup_restore.rs`, instead of texts, positions in a list or several flags.
- **Derive, do not copy.** What follows from other state is calculated. The temporary address in `pages/Sites/Create.tsx` comes from the name and the server; only the choice to use it is saved.
- **An error is never a good answer.** What cannot be read is unknown: `has_commit` in `crates/sokmo-github/src/client.rs` fails for an answer that nobody knows. One failure does not stop unrelated work: `move_along` in `src/actions/backups.rs` logs it and goes on with the next backup.
- **Small parts that fit together.** A tab, a dialog or a step can be read and tested alone, such as `hooks/useSurface.ts` below every dialog.
- **No layer without a need.** No repositories, wrappers or options for a later day.

Before you add to a part that is already large, split it first, in a change of its own. Moving code changes no behaviour: the old tests pass unchanged, and the pages before and after are compared with the same data on a phone and a desktop. Never raise a number in `scripts/large-parts.json` to get past the check.

Before a push run each check of CI and look at its exit code. `npx vp check` fails on warnings too.

## Skills

Load the relevant skill under `.agents/skills/` when working on these areas:

- `writing-laravel-rust-apps` — Locating version-matched framework docs, application structure, resource handlers, action functions, and Rust style.
- `database-and-models` — Models, typed queries, relationships, forward-only migrations, schema builder, and factories.
- `validation-and-input` — Typed request bodies (`Valid<T>`), query structs (`Query<T>`), authorization hooks, and custom rules.
- `auth-and-authorization` — Session/request authentication, auth pages, `#[policy]` structs, and permission checks.
- `queues-and-workflows` — Queued jobs, durable workflows, events, listeners, and scheduled tasks.
- `testing-laravel-rust-apps` — Writing feature tests, database/factory/seeder setup, faking subsystems, and testing jobs and scheduled code directly.
- `inertia-frontend` — Building Inertia v3 + React + TypeScript pages, forms, shared props, and Vite Plus assets.
- `upgrading-laravel-rust` — Upgrading `laravel-rust` to the latest release and applying applicable changes from the bundled `docs/upgrade.md`.
