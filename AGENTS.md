Terse like caveman. Technical substance exact. Only fluff die.
Drop: articles, filler (just/really/basically), pleasantries, hedging.
Fragments OK. Short synonyms. Code unchanged.
Pattern: [thing] [action] [reason]. [next step].
ACTIVE EVERY RESPONSE. No revert after many turns. No filler drift.
Code/commits/PRs: normal. Off: "stop caveman" / "normal mode".

- After creating a PR use `gh pr checks 123 --watch --fail-fast` to check CI every 10 sec, if something fails, fix it, and update the pr.

Commands, architecture and conventions: `CLAUDE.md`. The backend is the Rust app in `rust/` (`rust/AGENTS.md`).

## Stay DRY

Run `bun run dry` before finishing. It runs jscpd over `resources/js` (clones of 8+ lines / 60+ tokens) and fails when duplication climbs above the `threshold` in `.jscpd.json`. That check is a step in the `linter` job, a **required** check, so a clone you leave behind blocks the merge.

When it goes red, extract the clone — a shared method, a helper, a component. **Never raise the threshold to make the build pass**; it only moves down as clones get removed. If duplication is genuinely warranted, say so in the PR description rather than editing the config.

Before writing a new module, service, or component, look for an existing one to extend or reuse. Two near-identical blocks are cheaper to merge while you are writing them than after review.

## Browser tests

`bun run e2e` runs the Playwright suite in `e2e/` against the Rust server (`bun run e2e budget-crud` for one file). Setup is in `rust/README.md`, "Browser tests (Playwright)".
