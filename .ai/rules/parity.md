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
  commits what it writes: `parity/tests.json`, and the overrides sorted by test ID, so that PRs
  adding some don't all conflict at its end. The `parity` job runs `parity:classify --check`.
- raises the baseline: `php artisan parity:score --update-baseline`, commit `parity/baseline.json`.
  It only adds tests; the scorecard (the `parity` job's summary) lists the newly passing ones.
- leaves the README's "Rust migration progress" block alone: refresh it only on demand, with
  `php artisan parity:progress` (when syncing `main`, for instance). Every PR rewriting it made each
  merge conflict with all the open ones. On a conflict there, take `v1.x`'s version.

## Never drop a baseline test without a waiver
Removing an ID from `parity/baseline.json` needs a `parity/waivers.json` entry
`{"<test ID>": "<reason>"}` with a real reason, reviewed in the PR (CI's "Baseline Removals" step
enforces it). Delete waivers the scorecard lists as no longer needed. `--prune-vacuous` is for
fixes to the measurement only, never to hide a test that stopped passing.

## What counts for an in-process test, and what counts nowhere
In `parity/classification-overrides.json`, `rust_port` names a test's 1:1 port and `covered_by` a test
that already proves the same behaviour (a cross-check, a Rust test, a portable test's ID); it counts
only while that test passes. `parity/out-of-scope.json` lists the PHP tooling and one-off commands
left out of the score, file by file with a reason: never a product test. Both are explained in
`rust/README.md`, "The parity check in CI".

## Vacuous passes don't count
A rust-mode pass counts only if the test reached a route Rust implements (the `x-parity-route`
header, recorded in `build/parity/rust-exercised-*.jsonl`). A test that "passes" because Rust's
fallback 404 matches what the test expects proves nothing: it is reported as vacuous and never
enters the baseline. Don't chase vacuous tests into the baseline: port the route.

## Reproduce the CI check locally
`rust/README.md`, "The parity check in CI", lists the commands: PHP JUnit, `composer test:rust`
with `--max-batch-size=1`, `cargo test --features test-hooks`, `parity:schema`, then
`php artisan parity:score --check`. Set `STRIPE_WEBHOOK_SECRET` to any value or the inventory
looks stale. Quicker: download a PR run's `parity-junit-*`, `parity-cargo-test-*` (all three shards) and
`parity-schema-diff` artifacts and pass them to `parity:score` (`--help` lists the inputs).

## Coverage and gaps are regenerated in CI, never locally
`parity/coverage.json` and `parity/gaps.json` (`php artisan parity:coverage`) need the whole PHP
suite run with per-test coverage: ~40 min and more memory than a shared dev machine has. The
`Parity Coverage` workflow (`.github/workflows/parity-coverage.yml`, not part of `ci.yml`) does it.
Run it after tests or inventory items were added, removed or renamed (a closed gap, a new route):

- start it: `git push --force origin origin/v1.x:refs/heads/parity/coverage-run` (any commit
  works, but one the branch already points at triggers nothing: delete the branch first, or use
  `gh workflow run parity-coverage.yml --ref <branch>` once the file is on `main`). It fails early
  when `parity/tests.json` is stale: run `parity:classify` first;
- it uploads the `parity-coverage` artifact and force-pushes `parity/coverage-refresh`, the
  measured commit plus the two files. Pushes made with `GITHUB_TOKEN` trigger no CI, so open the PR
  from that branch yourself (`gh pr create --base v1.x --head parity/coverage-refresh`), or copy the
  artifact into your own branch (`gh run download <run> -n parity-coverage -D parity`). The files
  hold for the measured commit: regenerate if tests changed on `v1.x` since;
- then refresh what is derived from them: `php artisan parity:score` with a PR run's artifacts
  (as in "Reproduce the CI check locally") rewrites `parity/SCORECARD.md` and `parity/scorecard.json`; commit them.
