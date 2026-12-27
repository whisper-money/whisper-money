# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

Whisper Money is a privacy-first personal finance app. Your data is never shared with third parties—you are the owner. The backend is a [Laravel for Rust](https://laravel.com/rust/docs/0.x) app in `rust/` (read `rust/AGENTS.md` before changing it); the frontend is React 19 with Inertia.js v3 at the repository root (`resources/js`), built with Vite and Bun. The PHP app it replaced was removed in v1.0.1.

## Commands

### Development

```bash
cd rust && cargo run      # Backend: http://127.0.0.1:8000 (SERVER_PORT=8765 cargo run for another port)
bun run dev               # Vite dev server, at the repository root
```

First run in a checkout: `cp rust/.env.example rust/.env` (set the `DB_*` values), `cargo run -- key:generate` and `cargo run -- migrate` in `rust/`, and `bun install` at the root. `rust/README.md` has the rest.

### Running the server for QA

When a command or skill needs the user to open the app in Chrome to review a change:

1. **First run in a worktree?** Prepare it: `./worktree.sh /path/to/main/repo` (copies `.env`, `rust/.env` and `storage/keys`, installs the `bun` deps). Skip if already set up.
2. **Start the backend and Vite** if they aren't running: `cargo run` in `rust/` (pick a free `SERVER_PORT` per worktree) and `bun run dev`.
3. **Get the URL**: `http://127.0.0.1:<SERVER_PORT>` (8000 unless set). Ask the user to open it in Chrome to QA.

### Build & Quality

```bash
bun run build             # Production build (don't run automatically - ask user)
bun run format            # Format code with Prettier
bun run lint              # ESLint with auto-fix
bun run wayfinder         # Regenerate resources/js/{actions,routes,wayfinder} (Vite does it on its own)
cargo fmt                 # In rust/
cargo clippy --all-targets --features test-hooks -- -D warnings   # In rust/
```

### Testing

```bash
bun run test                                                  # Frontend (Vitest)
cargo check --features test-hooks --tests                     # In rust/: that it compiles
cargo test --features test-hooks --test <suite> <file>::      # In rust/: one test file (e.g. --test banking wise::)
bun run e2e                                                   # Browser tests (Playwright) against the Rust server; setup in rust/README.md, "Browser tests (Playwright)"
```

The Rust tests need MySQL (the `DB_*` values) and the `mysql` client, which loads the schema dump. Leave the full Rust suite to CI.

### CI Requirements (must pass before finalizing changes)

The required checks are `tests` (the Rust suite), `linter` (the frontend) and `static-analysis` (Rust formatting and Clippy):

```bash
bun install --frozen-lockfile
bun run build
bun run format
bun run lint
bun run test
bun run dry
cargo fmt --check                                              # In rust/
cargo clippy --all-targets -- -D warnings                      # In rust/, also with --features test-hooks
cargo test --features test-hooks                               # In rust/, and without the feature
```

### Duplication check

`bun run dry` runs jscpd over `resources/js` (clones of 8+ lines / 60+ tokens) and
fails when duplication climbs above the `threshold` in `.jscpd.json`. It is a step in
the `linter` job, a **required** check, so a clone left behind blocks the merge.

When it goes red, extract the clone — a shared function, a hook, a component.
**Never raise the threshold to make the build pass**; it only moves down as clones
get removed. If the duplication is genuinely warranted, argue it in the PR
description instead of editing the config.

Before writing a new module, service, or component, look for an existing one to
extend or reuse. Two near-identical blocks are cheaper to merge while you are
writing them than after review.

## Architecture

### Backend (Laravel for Rust, `rust/`)

- `rust/AGENTS.md` describes the layout (handlers, models, jobs, console commands) and the conventions; load the skills in `rust/.agents/skills/` for framework work.
- **Commands**: `cargo run -- <command>` in `rust/` (`cargo run -- list` lists them).
- **Database**: MySQL. The schema is `rust/database/schema/mysql-schema.sql`, which `migrate` loads into an empty database.

### Frontend (React 19 + Inertia v3)

- **Pages**: `resources/js/pages/` - Inertia page components
- **Components**: `resources/js/components/` - Reusable UI components
- **Services**: `resources/js/services/` - Sync services with IndexedDB (Dexie) for offline support
- **Wayfinder**: Type-safe routes generated in `resources/js/routes/` and `resources/js/actions/` by the Rust `wayfinder:generate`, from the list in `rust/resources/wayfinder/routes.txt`

### Wayfinder Usage

```typescript
// Import controller methods (tree-shakable)
import { show, store } from '@/actions/App/Http/Controllers/PostController'

show(1)           // { url: "/posts/1", method: "get" }
show.url(1)       // "/posts/1"

// With Inertia Form component
<Form {...store.form()}><input name="title" /></Form>
```

The pages import routes by the names and controllers the PHP app gave them. A new route a page links to needs a line in `rust/resources/wayfinder/routes.txt` (see `rust/src/services/wayfinder/routes.rs`).

### Navigation

- Use `router.visit()` from `@inertiajs/react` or `<Link>` component
- Never use traditional `<a>` tags for internal navigation

## Key Conventions

- **Rust**: follow `rust/AGENTS.md`.
- **TypeScript**: Strict mode enabled, use proper type annotations
- **Tailwind v4**: CSS-first configuration with `@theme` directive, use gap utilities instead of margins for spacing
- **Dark mode**: All new components must support dark mode using `dark:` variants
- **Tests**: Write tests for all changes: Rust tests (`#[laravel::test]`) for the backend, Vitest for the frontend

## Dependencies

Adding a library (Cargo or npm) is fine when it earns its place: a maintained
package that solves the problem better than code we would write and maintain
ourselves. If the codebase already solves the problem in-house, follow that
pattern instead. Don't rule a library out just to avoid asking, but **ask the user before
installing it**: name the package, what it would replace, its size and maintenance
status, and the in-house alternative. Install only after they say yes. If you
can't reach the user (a delegated agent, an unattended loop), build without it and
propose the library in the PR description instead.

## Database

- User model uses UUID primary keys
- Privacy-focused: no data shared with third parties
- To query the local or production database, use the `querying-the-database` skill (`agent:db`).

## Project Rules

`.ai/rules` holds committed, area-grouped rules (settled decisions, non-obvious traps, standing constraints). Before you plan or edit, open `.ai/rules/index.md` (it maps file globs to rule files), read every rule file whose globs cover the paths in scope, and `grep -rin 'keyword' .ai/rules` to catch what a path match alone misses. Record a new durable rule as a file there, with its `paths` front matter and a row in `index.md`.
