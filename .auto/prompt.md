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
Metrics: wall_s (primary), ideal_s (queue-free critical path from the needs graph,
.auto/ideal.py), overlap_runs (other repo runs overlapping; they share the 20-job pool).

| run | change | wall | ideal | overlap | verdict |
|---|---|---|---|---|---|
| 51942429698 | baseline | 919 | 910 | 1 | - |
| 51944265319 | tests 4 shards + feature 2 shards (Pest --shard) | 721 | - | - | crash: Pest 5.3.7 --shard + --max-batch-size |
| 51945891631 | same, feature shards by file filter | 804 | 768 | 4 | keep |
| 51947645635 | rust split (lints / shipped tests, concurrent) | 874 | - | - | discard (rust-tests hid it) |
| 51949509014 | rust-tests 3 shards + rust split | 796 | 722 | 3 | keep (best) |
| 51951217328 | feature shards LPT by timings | 888 | 730 | 5 | discard (gap follows runner) |
| 51953752068 | strip uploaded binaries | 854 | 733 | 5 | discard (net 0; flaky EXPLAIN test) |
| 51955600132 + rerun | rust-build split server/tests | 846/920 | 696/726 | 6/12 | discard (ideal ~-10s, +1 job) |
| 51959356250 | fewer shards (tests 3, browser 4) | 991 | 698 | 7 | discard (unjudgeable) |
| 51966752250 | best + sequential shipped cargo test | 965 | 793 | 8 | discard (no quiet window; browser flake) |

Key insights: tests was bounded by one file (ResetDemoAccountCommandTest, ~335s in one
worker); rust-tests ran 6 binaries concurrently on 4 vCPU and was slower than sequential;
per-test times vary ~1.45x by runner; after ~13% wall / ~21% ideal, queueing behind other
agents' runs dominates (wall - ideal grew from 9s to 75-300s).
