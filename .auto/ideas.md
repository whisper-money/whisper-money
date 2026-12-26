- Top-level `concurrency` for PR runs (group per PR number, cancel-in-progress on
  pull_request only): superseded runs stop holding runners from the shared 20-job pool.
  Helps every agent's CI under contention; not measurable from a single run.
- Quiet-window A/B (baseline vs best) to measure the real gain without queue noise.
- tests floor is ResetDemoAccountCommandTest (~335s single worker): only splitting that
  file (test code, out of scope) or paratest per-test distribution would lower it.
- rust-build -> parity-rust (feature) ~650-700s and rust-build(-tests) -> rust-tests are now
  the queue-free critical path; 3 feature shards + server-only build would cut ~100s more
  but add jobs, which only pays off when the pool is not contended.
