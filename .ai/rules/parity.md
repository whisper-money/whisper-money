---
paths:
  - 'rust/**'
  - 'app/Services/Parity/**'
  - 'parity/**'
  - 'tests/Support/Parity/**'
---

# Parity scorecard and ratchet

## Every Rust port declares what it implements, and locks it in
The `parity` job is a required check on PRs to `v1.x`: it scores the Rust backend against the
PHP app and fails when a test of `parity/baseline.json` stops passing against Rust. So a PR that
ports something to Rust:

- puts a `// @parity <id>` marker (` partial` when incomplete) directly above the code, with the
  id copied from `parity/inventory.json`, then runs `php artisan parity:inventory` and commits the
  JSON. Never edit `rust_status`/`rust_ref` by hand; a stale inventory fails the check.
- runs `php artisan parity:classify` after any change to tests, test helpers or
  `parity/classification-overrides.json` (rebased on `v1.x`: CI checks the merge result) and
  commits `parity/tests.json`; the `parity` job runs `parity:classify --check`.
- raises the baseline: `php artisan parity:score --update-baseline`, commit `parity/baseline.json`.
  It only adds tests; the scorecard comment lists the newly passing ones.
- keeps the README's "Rust migration progress" block current: `parity:inventory`, `parity:classify`
  and `parity:score --update-baseline` rewrite it (`php artisan parity:progress` alone does too);
  commit `README.md`. The `parity` job runs `parity:progress --check`. The block is derived: on
  a conflict in it (or a stale one after rebasing), never merge it by hand, rerun the command.

## Never drop a baseline test without a waiver
Removing an ID from `parity/baseline.json` needs a `parity/waivers.json` entry
`{"<test ID>": "<reason>"}` with a real reason, reviewed in the PR (CI's "Baseline Removals" step
enforces it). Delete waivers the scorecard lists as no longer needed. `--prune-vacuous` is for
fixes to the measurement only, never to hide a test that stopped passing.

## Vacuous passes don't count
A rust-mode pass counts only if the test reached a route Rust implements (the `x-parity-route`
header, recorded in `build/parity/rust-exercised-*.jsonl`). A test that "passes" because Rust's
fallback 404 matches what the test expects proves nothing: it is reported as vacuous and never
enters the baseline. Don't chase vacuous tests into the baseline: port the route.

## Reproduce the CI check locally
`rust/README.md`, "The parity check in CI", lists the commands: PHP JUnit, `composer test:rust`
with `--max-batch-size=1`, `cargo test --features test-hooks`, `parity:schema`, then
`php artisan parity:score --check`. Set `STRIPE_WEBHOOK_SECRET` to any value or the inventory
looks stale. Quicker: download a PR run's `parity-junit-*`, `parity-cargo-test` and
`parity-schema-diff` artifacts and pass them to `parity:score` (`--help` lists the inputs).
