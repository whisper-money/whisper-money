# Autoresearch: make CI on Rust-trunk PRs (base v1.x) faster

## Objective
Cut the wall-clock time of `.github/workflows/ci.yml` on pull requests to `v1.x`
(recent green runs: 12–19 min, median ~17 min). Brief:
`~/Projects/whisper-money/.git/orchestrate/rust-memory-sync-briefs/t4.md`.

## Critical path (from runs 51878341688, 51802669157, 51792143443)
- `tests` (Pest, 4 paratest procs, pcov coverage + JUnit): 11–18 min, of which the
  Pest step is 668–1038 s. Then `crap` (24 s) and `parity` (35–45 s) wait for it.
  => `tests` is THE critical path.
- `rust` (fmt, 2x clippy 73 s each, `cargo test` 517 s): ~12–13 min. Runs whenever
  rust/ or ci.yml changes (so in every experiment of this session).
- `rust-build` 3–4 min -> `parity-rust (feature)` 7–12 min (Pest step 431–648 s).
- `linter` 6–9 min (Frontend Tests 250 s). Browser shards ~4–6 min. Setup steps ~30 s.

## Metrics
- **Primary**: `wall_s` (s, lower is better): run created -> last non-skipped job done.
- **Secondary**: `all_passed` (must be 1, a red run is never a win), `job_<name>_s`.

## How to Run
`./.auto/measure.sh` pushes HEAD to `autoresearch/ci-time` and measures the
pull_request run of that SHA (needs an open PR from the branch; see below);
`./.auto/measure.sh <run-id>` measures an existing run.

## Files in Scope
`.github/workflows/ci.yml`, `.github/workflows/parity-coverage.yml`,
`.github/actions/*` used by them, test-sharding config (tests/.pest/shards.json),
small CI-only helper scripts.

## Off Limits
Dockerfile.rust*, rust-image.yml, rust-cache.yml, rust/Cargo.toml, rust/src/**,
app code, the root-level legacy autoresearch.md/autoresearch.jsonl.

## Constraints
Same coverage: every check still runs and gates; no skipped tests or lowered
thresholds; required check names (tests, linter, static-analysis,
performance-tests, browser-tests, parity, ...) unchanged. No paid runners.
Push only to `autoresearch/ci-time`. CI is noisy: gains <10 % need a re-run.

## What's Been Tried
(see log.jsonl)
