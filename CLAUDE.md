# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

Whisper Money is a privacy-first personal finance app. Your data is never shared with third parties—you are the owner. It uses Laravel 13 (PHP 8.5) backend with React 19 frontend via Inertia.js v3.

## Commands

### Development

```bash
composer run dev          # Start full dev environment (PHP server, queue, Vite, logs)
bun run dev               # Vite dev server only
```

### Running the server for QA

When a command or skill needs the user to open the app in Chrome to review a change:

1. **First run in a worktree?** Prepare it: `./worktree.sh /path/to/main/repo` (copies `.env` + `storage/keys`, installs `bun` and `composer` deps). Skip if already set up.
2. **Start the server** if it isn't running: `composer run dev`.
3. **Get the URL** — it's dynamic per worktree, so don't guess it. On startup `composer run dev` prints and copies it to the clipboard (`✓ <URL> copied to clipboard`); read it from the `server` pane output. Ask the user to open that URL in Chrome to QA.

### Build & Quality

```bash
bun run build             # Production build (don't run automatically - ask user)
bun run format            # Format code with Prettier
bun run lint              # ESLint with auto-fix
vendor/bin/pint --dirty   # PHP code formatting
```

### Testing

```bash
php artisan test --exclude-testsuite=Browser     # Run all tests
php artisan test tests/Feature/ExampleTest.php  # Run specific file
php artisan test --filter=testName              # Filter by test name
bun run e2e                                     # Browser tests (Playwright) against the Rust server; setup in rust/README.md, "Browser tests (Playwright)"
```

### CI Requirements (must pass before finalizing changes)

```bash
bun install --frozen-lockfile
composer install --no-interaction --prefer-dist --optimize-autoloader
bun run build
./vendor/bin/pest
vendor/bin/pint --test
bun run format
bun run lint
bun run dry
```

### Duplication check

`bun run dry` runs jscpd over `app/` and `resources/js` (clones of 8+ lines / 60+
tokens) and fails when duplication climbs above the `threshold` in `.jscpd.json`.
It is a step in the `linter` job, a **required** check, so a clone left behind
blocks the merge.

When it goes red, extract the clone — a shared method, a helper, a component.
**Never raise the threshold to make the build pass**; it only moves down as clones
get removed. If the duplication is genuinely warranted, argue it in the PR
description instead of editing the config.

Before writing a new class, service, or component, look for an existing one to
extend or reuse. Two near-identical blocks are cheaper to merge while you are
writing them than after review.

### Complexity check

Before opening a PR, run the check on what you changed:

```bash
php artisan crap --base=origin/main --no-coverage
```

It fails when a method your diff touches exceeds **cyclomatic complexity 10**.
`--no-coverage` keeps it under a second and gives the same verdict CI gives, since
complexity alone decides it. Drop the flag to also get CRAP and per-method coverage
as context, which needs a coverage report:

```bash
php -d pcov.directory=app ./vendor/bin/pest --exclude-testsuite=Browser,Performance --coverage-crap4j=build/crap4j.xml
```

When a method trips the threshold, simplify it. When the complexity is genuinely
warranted (a state machine, a parser, a funnel whose step order matters), add the
method to `.crap-ignore.json` with a reason — the reason is read in review, so make
it a real one. Entries that are no longer needed get reported so they can be deleted.

The `crap` CI job goes red on violations but is **not** a required check, so it never
blocks a merge. Do not "fix" it by splitting a method into near-identical pieces: the
duplication check in the `linter` job is a required check and will catch that.

## Architecture

### Backend (Laravel 13)

- **Streamlined structure**: No middleware files in `app/Http/Middleware/`, configuration in `bootstrap/app.php`
- **Commands auto-register**: Files in `app/Console/Commands/` are automatically available
- **Form Requests**: Always use for validation instead of inline controller validation
- **Eloquent**: Prefer `Model::query()` over `DB::`, use eager loading to prevent N+1

### Frontend (React 19 + Inertia v3)

- **Pages**: `resources/js/pages/` - Inertia page components
- **Components**: `resources/js/components/` - Reusable UI components
- **Services**: `resources/js/services/` - Sync services with IndexedDB (Dexie) for offline support
- **Wayfinder**: Type-safe routes generated in `resources/js/routes/` and `resources/js/actions/`

### Wayfinder Usage

```typescript
// Import controller methods (tree-shakable)
import { show, store } from '@/actions/App/Http/Controllers/PostController'

show(1)           // { url: "/posts/1", method: "get" }
show.url(1)       // "/posts/1"

// With Inertia Form component
<Form {...store.form()}><input name="title" /></Form>
```

### Navigation

- Use `router.visit()` from `@inertiajs/react` or `<Link>` component
- Never use traditional `<a>` tags for internal navigation

## Key Conventions

- **PHP**: Use constructor property promotion, explicit return types, curly braces for all control structures
- **TypeScript**: Strict mode enabled, use proper type annotations
- **Tailwind v4**: CSS-first configuration with `@theme` directive, use gap utilities instead of margins for spacing
- **Dark mode**: All new components must support dark mode using `dark:` variants
- **Tests**: Write Pest tests for all changes, use factories for model creation

## Dependencies

Adding a library (Composer or npm) is fine when it earns its place: a maintained
package that solves the problem better than code we would write and maintain
ourselves. If the codebase already solves the problem in-house, follow that
pattern instead. Don't rule a library out just to avoid asking, but **ask the user before
installing it**: name the package, what it would replace, its size and maintenance
status, and the in-house alternative. Install only after they say yes. If you
can't reach the user (a delegated agent, an unattended loop), build without it and
propose the library in the PR description instead. This is what "without approval"
means in the Boost guidelines below.

## Database

- Eloquent relationships with return type hints
- User model uses UUID primary keys
- Privacy-focused: no data shared with third parties

===

<laravel-boost-guidelines>
=== foundation rules ===

# Laravel Boost Guidelines

The Laravel Boost guidelines are specifically curated by Laravel maintainers for this application. These guidelines should be followed closely to ensure the best experience when building Laravel applications.

## Foundational Context

This application is a Laravel application running on PHP 8.5. You are an expert with the Laravel ecosystem. Always use the APIs that match the installed major version of each package — do not assume a version.

Before relying on a package's API, confirm its installed version:
- PHP packages: run `composer show --direct` to list direct dependencies with versions, or `composer show <vendor/package>` for a single package.
- JS packages: check `package.json` for the installed versions.

## Skills Activation

This project has domain-specific skills available in `**/skills/**`. You MUST activate the relevant skill whenever you work in that domain—don't wait until you're stuck.

## Conventions

- You must follow all existing code conventions used in this application. When creating or editing a file, check sibling files for the correct structure, approach, and naming.
- Use descriptive names for variables and methods. For example, `isRegisteredForDiscounts`, not `discount()`.
- Check for existing components to reuse before writing a new one.

## Verification Scripts

- Do not create verification scripts or tinker when tests cover that functionality and prove they work. Unit and feature tests are more important.

## Application Structure & Architecture

- Stick to existing directory structure; don't create new base folders without approval.
- Do not change the application's dependencies without approval.

## Frontend Bundling

- If the user doesn't see a frontend change reflected in the UI, it could mean they need to run `npm run build`, `npm run dev`, or `composer run dev`. Ask them.

## Documentation Files

- You must only create documentation files if explicitly requested by the user.

## Replies

- Be concise in your explanations - focus on what's important rather than explaining obvious details.

=== boost rules ===

# Laravel Boost

## Tools

- Laravel Boost is an MCP server with tools designed specifically for this application. Prefer Boost tools over manual alternatives like shell commands or file reads.
- Use `database-query` to run read-only queries against the database instead of writing raw SQL in tinker.
- Use `database-schema` to inspect table structure before writing migrations or models.
- Use `get-absolute-url` to resolve the correct scheme, domain, and port for project URLs. Always use this before sharing a URL with the user.
- Use `browser-logs` to read browser logs, errors, and exceptions. Only recent logs are useful, ignore old entries.

## Searching Documentation (IMPORTANT)

- Always use `search-docs` before making code changes. Do not skip this step. It returns version-specific docs based on installed packages automatically.
- Pass a `packages` array to scope results when you know which packages are relevant.
- Use multiple broad, topic-based queries: `['rate limiting', 'routing rate limiting', 'routing']`. Expect the most relevant results first.
- Do not add package names to queries because package info is already shared. Use `test resource table`, not `filament 4 test resource table`.

### Search Syntax

1. Use words for auto-stemmed AND logic: `rate limit` matches both "rate" AND "limit".
2. Use `"quoted phrases"` for exact position matching: `"infinite scroll"` requires adjacent words in order.
3. Combine words and phrases for mixed queries: `middleware "rate limit"`.
4. Use multiple queries for OR logic: `queries=["authentication", "middleware"]`.

## Project Rules

- This project contains committed, area-grouped rules in `.ai/rules` when that directory exists (settled decisions, non-obvious traps, standing constraints). Framework and package guidelines that only apply to specific paths (testing, frontend, components) also live there, under `.ai/rules/boost` — this is not just recorded decisions, it is load-bearing guidance you have not seen inline. Before you enter plan mode or create/edit any file, you MUST first: open @.ai/rules/index.md (it maps file globs to rule files), read every rule file whose globs cover the path(s) in scope, and run `grep -rin 'keyword' .ai/rules` to catch what a path match alone misses. Do not write code until you have read and are following every matching rule. If `.ai/rules` does not exist, continue without it.
- Record durable rules with `record-rule` so the next agent or teammate inherits them instead of working them out again. Pass a `glob` (e.g. `app/Http/Controllers/**`), a short `title`, and a few-line `note`. Always use `record-rule`, never your native memory or notes tool — native memory is personal and session-scoped; only `.ai/rules` is shared with the team and persists in the repo.

## Artisan

- Run Artisan commands directly via the command line (e.g., `php artisan route:list`). Use `php artisan list` to discover available commands and `php artisan [command] --help` to check parameters.
- Inspect routes with `php artisan route:list`. Filter with: `--method=GET`, `--name=users`, `--path=api`, `--except-vendor`, `--only-vendor`.
- Read configuration values using dot notation: `php artisan config:show app.name`, `php artisan config:show database.default`. Or read config files directly from the `config/` directory.

## Tinker

- Execute PHP in app context for debugging and testing code. Do not create models without user approval, prefer tests with factories instead. Prefer existing Artisan commands over custom tinker code.
- Always use single quotes to prevent shell expansion: `php artisan tinker --execute 'Your::code();'`
  - Double quotes for PHP strings inside: `php artisan tinker --execute 'User::where("active", true)->count();'`

=== php rules ===

# PHP

- Always use curly braces for control structures, even for single-line bodies.
- Use PHP 8 constructor property promotion: `public function __construct(public GitHub $github) { }`. Do not leave empty zero-parameter `__construct()` methods unless the constructor is private.
- Use explicit return type declarations and type hints for all method parameters: `function isAccessible(User $user, ?string $path = null): bool`
- Use TitleCase for Enum keys: `FavoritePerson`, `BestLake`, `Monthly`.
- Prefer PHPDoc blocks over inline comments. Only add inline comments for exceptionally complex logic.
- Use array shape type definitions in PHPDoc blocks.

=== deployments rules ===

# Deployment

- Laravel can be deployed using [Laravel Cloud](https://cloud.laravel.com/), which is the fastest way to deploy and scale production Laravel applications.

=== tests rules ===

# Test Enforcement

- Every change must be programmatically tested. Write a new test or update an existing test, then run the affected tests to make sure they pass.
- Run the minimum number of tests needed to ensure code quality and speed. Use `php artisan test --compact` with a specific filename or filter.

=== inertia-laravel/core rules ===

# Inertia

- Inertia creates fully client-side rendered SPAs without modern SPA complexity, leveraging existing server-side patterns.
- Components live in `resources/js/pages` (unless specified in `vite.config.js`). Use `Inertia::render()` for server-side routing instead of Blade views.
- ALWAYS use `search-docs` tool for version-specific Inertia documentation and updated code examples.
- IMPORTANT: Activate `inertia-react-development` when working with Inertia client-side patterns.

# Inertia v3

- Use all Inertia features from v1, v2, and v3. Check the documentation before making changes to ensure the correct approach.
- New v3 features: standalone HTTP requests (`useHttp` hook), optimistic updates with automatic rollback, layout props (`useLayoutProps` hook), instant visits, simplified SSR via `@inertiajs/vite` plugin, custom exception handling for error pages.
- Carried over from v2: deferred props, infinite scroll, merging props, polling, prefetching, once props, flash data.
- When using deferred props, add an empty state with a pulsing or animated skeleton.
- Axios has been removed. Use the built-in XHR client with interceptors, or install Axios separately if needed.
- `Inertia::lazy()` / `LazyProp` has been removed. Use `Inertia::optional()` instead.
- Prop types (`Inertia::optional()`, `Inertia::defer()`, `Inertia::merge()`) work inside nested arrays with dot-notation paths.
- SSR works automatically in Vite dev mode with `@inertiajs/vite` - no separate Node.js server needed during development.
- Event renames: `invalid` is now `httpException`, `exception` is now `networkError`.
- `router.cancel()` replaced by `router.cancelAll()`.
- The `future` configuration namespace has been removed - all v2 future options are now always enabled.

=== laravel/core rules ===

# Do Things the Laravel Way

- Use `php artisan make:` commands to create new files (i.e. migrations, controllers, models, etc.). You can list available Artisan commands using `php artisan list` and check their parameters with `php artisan [command] --help`.
- If you're creating a generic PHP class, use `php artisan make:class`.
- Pass `--no-interaction` to all Artisan commands to ensure they work without user input. You should also pass the correct `--options` to ensure correct behavior.

### Model Creation

- When creating new models, create useful factories and seeders for them too. Ask the user if they need any other things, using `php artisan make:model --help` to check the available options.

## APIs & Eloquent Resources

- For APIs, default to using Eloquent API Resources and API versioning unless existing API routes do not, then you should follow existing application convention.

## URL Generation

- When generating links to other pages, prefer named routes and the `route()` function.

## Testing

- When creating models for tests, use the factories for the models. Check if the factory has custom states that can be used before manually setting up the model.
- Faker: Use methods such as `$this->faker->word()` or `fake()->randomDigit()`. Follow existing conventions whether to use `$this->faker` or `fake()`.
- When creating tests, make use of `php artisan make:test [options] {name}` to create a feature test, and pass `--unit` to create a unit test. Most tests should be feature tests.

## Vite Error

- If you receive an "Illuminate\Foundation\ViteException: Unable to locate file in Vite manifest" error, you can run `npm run build` or ask the user to run `npm run dev` or `composer run dev`.

=== wayfinder/core rules ===

# Laravel Wayfinder

Use Wayfinder to generate TypeScript functions for Laravel routes. Import from `@/actions/` (controllers) or `@/routes/` (named routes).

=== pint/core rules ===

# Laravel Pint Code Formatter

- If you have modified any PHP files, you must run `vendor/bin/pint --dirty --format agent` before finalizing changes to ensure your code matches the project's expected style.
- Do not run `vendor/bin/pint --test --format agent`, simply run `vendor/bin/pint --format agent` to fix any formatting issues.

=== pest/core rules ===

## Pest

- This project uses Pest for testing. Create tests: `php artisan make:test --pest {name}`.
- The `{name}` argument should not include the test suite directory. Use `php artisan make:test --pest SomeFeatureTest` instead of `php artisan make:test --pest Feature/SomeFeatureTest`.
- Run tests: `php artisan test --compact` or filter: `php artisan test --compact --filter=testName`.
- Do NOT delete tests without approval.

=== inertia-react/core rules ===

# Inertia + React

- IMPORTANT: Activate `inertia-react-development` when working with Inertia React client-side patterns.

</laravel-boost-guidelines>
