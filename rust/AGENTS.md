# Laravel for Rust Application

The future backend of Whisper Money, built with Laravel for Rust. It is being ported from the PHP app at the repository root, which stays the reference until the cutover: read `README.md` before changing anything here.

## Project Layout

- `src/app.rs` — Application configuration (`Application::configure()`), schema, auth, routing, and middleware.
- `src/routes/` — Route definitions (`web.rs`, and `test_hooks.rs` behind the `test-hooks` feature).
- `src/http/handlers/` — Request handlers organized by resource.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`).
- `src/models/` — Database models over the PHP app's tables.
- `src/config/` — Application configuration structs.
- `resources/views/app.html` — The Inertia root view.
- `../resources/js/pages/` — The PHP app's Inertia React pages, shared by both backends.
- `database/schema/mysql-schema.sql` — Rust's baseline schema, a copy of the PHP app's dump that must stay identical to it until the cutover (`README.md`, "The database schema"). There are no Rust migrations yet.
- `tests/` — Feature and direct component tests (`#[laravel::test]`). Each file is a module of one of the suites in `tests/suites/`: add a new file there or it never runs.

## Commands

- Check that it compiles: `cargo check --features test-hooks --tests`
- Run one test file: `cargo test --features test-hooks --test <suite> <file>::` (e.g. `--test banking wise::`). Leave the full suite, with and without `test-hooks`, to CI (`README.md`, "Faster local builds").
- Run app commands: `cargo run -- <command>` (e.g. `cargo run -- route:list`)
- Lint Rust: `cargo clippy --all-targets` (add `--features test-hooks` to lint the hooks too)
- Format Rust: `cargo fmt`
- Frontend: from the repository root, with the PHP app's tooling (`bun run dev`, `bun run build`).

## Conventions

- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—use the `writing-laravel-rust-apps` skill to locate and read the exact Markdown docs for the installed `laravel-rust` version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative repositories or abstract wrappers). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.

## Parity markers

Every piece of code that implements an item of `../parity/inventory.json` (a route, an Inertia page, a job, a command, an MCP tool…) gets a `// @parity <id>` line comment directly above it, with the item's `id` copied from that file; add ` partial` at the end when it doesn't do everything the PHP app does yet, and say what is missing in a comment. Then run `php artisan parity:inventory` at the repository root and commit `parity/inventory.json`. The markers are the only source of `rust_status`: never edit it in the JSON. See "Parity markers" in `README.md`.

## Parity test hooks

The PHP suite also runs against this app (`composer test:rust`) and changes things through the `/_test/*` hooks. Read a config key a PHP test may set through `parity::config()` and list it in `parity::CONFIG_KEYS`; give each mailable, notification, job and event that ports a PHP class `impl parity::PortOf` and list it in `src/test_hooks/captured.rs`; send outbound HTTP through `laravel::http::client`. See "Running Pest against Rust" in `README.md`.

## Skills

Load the relevant skill under `.agents/skills/` when working on these areas:

- `writing-laravel-rust-apps` — Locating version-matched framework docs, application structure, resource handlers, action functions, and Rust style.
- `database-and-models` — Models, typed queries, relationships, forward-only migrations, schema builder, and factories.
- `validation-and-input` — Typed request bodies (`Valid<T>`), query structs (`Query<T>`), authorization hooks, and custom rules.
- `auth-and-authorization` — Session/request authentication, auth pages, `#[policy]` structs, and permission checks.
- `queues-and-workflows` — Queued jobs, durable workflows, events, listeners, and scheduled tasks.
- `testing-laravel-rust-apps` — Writing feature tests, database/factory/seeder setup, faking subsystems, and testing jobs and scheduled code directly.
- `inertia-frontend` — Building Inertia v3 + React + TypeScript pages, forms, and shared props. Here the frontend is the PHP app's: plain Vite and Bun at the repository root, not Vite Plus.
- `upgrading-laravel-rust` — Upgrading `laravel-rust` to the latest release and applying applicable changes from the bundled `docs/upgrade.md`.
