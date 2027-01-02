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
- Check that no function gets more complicated: `node scripts/check-ways.mjs pages` and `node scripts/check-ways.mjs rust`
- Check that the documentation fits the repository: `node scripts/check-docs.mjs`
- Lint/format frontend: `npm run check` / `npm run check:fix`
- Build frontend assets: `npm run build` (or `npm run build:ssr` for SSR)

## Conventions

- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—use the `writing-laravel-rust-apps` skill to locate and read the exact Markdown docs for the installed `laravel-rust` version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative repositories or abstract wrappers). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Report results with one toast system, `components/Toast`: `notify`, `notifyPromise`, or `visitToast` for an Inertia visit. Flashed `success` and `error` messages become toasts on their own. Offer Undo only when a real reverse action exists; deleting always keeps its confirm.
- An error message says what happened, then one thing to do, and only what the code knows at that place. A message without a next step is not finished.
- A notification (`src/notifications`) follows one form. The title says what happened, and to what. Then full sentences: what it means, what to do, what Sokmo does by itself. No HTTP words such as GET, dates only as `29 Dec 2026, 19:40 UTC`, and nothing twice. An alert has the same name in the message, on the page and in the guide.
- Dialogs, menus, popovers and tooltips open and close through `hooks/useSurface`, which keeps what they show until the exit is over. Use `Dialog`, `Menu` and `Tip` before writing another one, and keep a dialog mounted with `open={false}` instead of removing it.
- Every page has the same look. New pages use the shared components: `Card`, `CardHeader`, `CardBody` and `AnswerHead` (`components/Card`), `IconTile` (`components/Tile`), `StepIcon` and `StatusMark` for states, `StatusPill`, `Icon`, `Button`, and `Dialog` with a `size`. Put a new page beside its neighbours, then run `node scripts/responsive/check.mjs <address> --look`: it fails when a page leaves the rule. See "Do all pages look the same?" in `docs/responsive.md`.
- Look at every new or changed screen with 1, 10 and 400 sites, on a phone and on a desktop. `cargo run -- db:seed fleet` adds a team with 20 servers and 400 sites to a local database; see `docs/responsive.md`. Then run `node scripts/responsive/check.mjs` for the page, also with `--fleet`: nothing may end outside its card, lie on something else or break into two lines for lack of room.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.

## Code practice

The same in every Sokmo repository. SOLID, DRY, KISS and clean code, as far as they make the next change easier and no further.

**How code is written**

- **One responsibility.** A file, a component, a module and a function each have one reason to change. No god files and no god components.
- **One place for a rule.** One function decides, and everything else asks it. Code that only looks alike may stay apart.
- **Dependencies go one way.** What decides knows nothing of what shows it or sends it.
- **Wrong states cannot be written.** Types and enums instead of texts, positions in a list or several flags.
- **Derive, do not copy.** What follows from other state is calculated, and what one answer needs twice is read once.
- **An error is never a good answer.** What cannot be read is unknown. One failure does not stop unrelated work.
- **No layer without a need.** No wrapper, option or abstraction for a later day.
- **Few ways through one part.** When a function has many branches, its decisions move into small functions with a name. A plain table of cases may be long.
- **Look first.** Use the part that is there, and name and place a new one like its neighbours.

**How code is changed**

- The steps and their order, from the issue to the merge, are in [How a change gets into main](https://github.com/sokmo-io/.github/blob/main/WORKFLOW.md).
- Every change belongs to an issue, and a pull request has one topic. A bug gets its issue before its repair.
- A repair comes with a test that fails without it.
- Before you add to a part that is already large, split it first, in a change of its own. Split by responsibility, never to get under a number.
- Moving code changes no behaviour. The old tests pass unchanged, and what people see or measure is compared before and after.
- Run every check of CI before a push and look at its exit code. A warning is a failure.
- An exception from a check says why, beside it, and is as narrow as it can be. A rule that is off for everything says why too.
- A second reader reviews the change before the merge. Each finding is checked in the code before it is repaired or refused.
- The documentation and the changelog change together with the code.

**What is tested**

- Tests check what the program does for the person or program that uses it, not how it is built inside.
- Input from outside is tested with wrong, very large and hostile values. It never causes a crash or a wait without end.
- A test does not depend on the clock, on the order of tests or on another service. One that fails now and then is a bug with its own issue.
- No test is removed, skipped or loosened to get a change through. When behaviour goes away, its test goes with it, and the pull request says so.

**What stays safe**

- No password, key, token, customer data, private project or real server address in code, tests, pictures, issues or logs. Examples use `example.com` and the addresses reserved for documentation.
- Every action checks on the server who may do it. Hiding a button is not a check.
- Input never becomes part of a command, a query, a path or a page without the safe way that the framework or the language offers.
- A change gives no program more rights than it needs. A weakness is reported privately, never in an issue.
- A step that can stop in the middle can run again without harm. What cannot be undone is asked first and says what will be lost.
- A new dependency needs a reason in the pull request, a licence that fits MIT, and care from its owners. A few lines of our own are often better.

**What people see**

- Every screen has the same look and uses the shared components. It works on a phone and a desktop, with the keyboard, in light and dark, and with long names and long lists.
- A message says what happened, then one thing to do.
- Text is plain, exact and true today. A number names its measure and can be checked.

**How CI stays fast**

- No test and no check is left out to save time. What is done twice is taken away.
- One build serves every job that needs the same program. A job whose setup takes longer than its work is joined with others.
- Measure the last runs before and after a change of CI: the wait, the machine minutes and the job that ends last. What is not faster is taken out again.
- A list of tests comes from the folder, so a new test runs by itself. A run counts only when every part says that it finished.
- Small changes that belong together share a pull request, because each one pays for a whole run.

### In this repository

`docs/architecture.md` says where each part of a page and of a request belongs. Examples of the rules above:

- **One responsibility.** CI refuses a component over 300 lines, a Rust function over 100 and a file over 1,000. What is larger today stands in `scripts/large-parts.json` and only gets smaller. Never raise a number there to get past the check.
- **Few ways through one part.** CI refuses a function with more than 20 ways through it on a page, and more than 25 in Rust. A table of cases is written as data, an object or an array, and then it has no branches to count. What is over the limit today is in the same list.
- **One place for a rule.** Whether a site can have its first deploy is decided in `check_set_up` (`src/actions/deployments.rs`), and everything else asks it.
- **Dependencies go one way.** Routes, handlers, actions, then models and services. `crates/sokmo-engine` knows nothing of the panel.
- **Wrong states cannot be written.** `RestoreStatus` in `src/models/backup_restore.rs`.
- **Derive, do not copy.** The temporary address in `components/new-site/useNewSite.ts` comes from the name and the server; only the choice to use it is saved.
- **An error is never a good answer.** `has_commit` in `crates/sokmo-github/src/client.rs` fails for an answer that nobody knows. `move_along` in `src/actions/backups.rs` logs a failure and goes on with the next backup.
- **Small parts that fit together.** A tab, a dialog or a step can be read and tested alone, such as `hooks/useSurface.ts` below every dialog.
- **Moving code.** Compare the pages before and after with the same data on a phone and a desktop, and the number of queries.
- **A change of the database.** A migration that is in a release never changes. A new one takes no long lock, and the version before works with it: an update that fails goes back without reversing the database.
- **A change on a server.** What the agent or a script in `ops/` does can run twice without harm. The pull request says what it may do as root.
- **A new dependency.** CI refuses one with a known weakness, one that its author withdrew or one from an unknown source (`deny.toml`), and a licence that is not in `about.toml`.
- **The checks.** `npx vp check` fails on warnings too.

## Skills

Load the relevant skill under `.agents/skills/` when working on these areas:

- `writing-laravel-rust-apps` — Locating version-matched framework docs, application structure, resource handlers, action functions, and Rust style.
- `database-and-models` — Models, typed queries, relationships, forward-only migrations, schema builder, and factories.
- `validation-and-input` — Typed request bodies (`Valid<T>`), query structs (`Query<T>`), authorization hooks, and custom rules.
- `auth-and-authorization` — Session/request authentication, two-factor authentication, personal access tokens, password confirmation, auth pages, `#[policy]` structs, and permission checks.
- `queues-and-workflows` — Queued jobs, durable workflows, events, listeners, and scheduled tasks.
- `testing-laravel-rust-apps` — Writing feature tests, database/factory/seeder setup, faking subsystems, and testing jobs and scheduled code directly.
- `inertia-frontend` — Building Inertia v3 + React + TypeScript pages, forms, shared props, and Vite Plus assets.
- `upgrading-laravel-rust` — Upgrading `laravel-rust` to the latest release and applying applicable changes from the bundled `docs/upgrade.md`.
