# Whisper Money

Privacy-first personal finance app. The backend is a [Laravel for Rust](https://laravel.com/rust/docs/0.x) app in `rust/` (read `rust/AGENTS.md` before changing it); the frontend is React 19 with Inertia v3 in `resources/js`, built with Vite and Bun. The PHP app it replaced was removed in v1.0.1: names, routes and comments still follow it.

## Commands

```bash
cd rust && cargo run        # Backend on http://127.0.0.1:8000 (SERVER_PORT=8765 for another port)
bun run dev                 # Vite, at the root
bun run test <file>         # Vitest
bun run lint && bun run format && bun run dry
cargo test --features test-hooks --test <suite> <file>::   # In rust/; needs MySQL. Leave the full suite to CI
bun run e2e <file>          # Playwright; setup in rust/README.md
```

- New worktree: `./worktree.sh /path/to/main/repo`. New clone: `rust/README.md`.
- Vitest and Vite compile the Rust server to generate the routes. With one already built, skip that: `WAYFINDER_COMMAND="env APP_ENV=testing APP_BASE_PATH=. LOG_CHANNEL=stderr rust/target/debug/whisper-money wayfinder:generate"`.
- For the user to QA in Chrome: start both servers (a free `SERVER_PORT` per worktree) and give them the URL.
- Ask before `bun run build`.

## Conventions

Lints and tests hold most of them, and their messages say what to use instead: `eslint.config.js`, `resources/js/lib/*-guard.test.ts`, `rust/clippy.toml`, `rust/tests/shared_files.rs`. Fix the code, not the check: an allowlist entry needs a reason, and the `.jscpd.json` threshold only goes down.

What no check can tell you:

- Look for a component, hook or service to extend before writing one.
- Test every change: `#[laravel::test]` for the backend, Vitest for the frontend.
- A new route a page links to needs a line in `rust/resources/wayfinder/routes.txt`.
- Ask the user before adding a dependency (Cargo or npm): name it, what it replaces, its size and maintenance, and the in-house alternative. If you can't ask, build without it and propose it in the PR.
- `.ai/rules/*.md` holds decisions and traps the code can't show; the `paths` at the top of each say which files it is about. Claude Code loads them on its own; other agents read the ones that match. Add one only for what a lint, a type or a test can't hold.
