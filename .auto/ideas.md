- Shard `tests` across a matrix (tests-shard 1..N, aggregator job keeps the name `tests`),
  each writing coverage-php; merge with SebastianBergmann\CodeCoverage into crap4j.xml
  for `crap`; JUnit as php-junit-N.xml (parity:score globs php-junit*.xml; update the
  missing-report list in `parity`).
- Shard `parity-rust (feature)` into 2 (rust-junit-feature-N.xml; globs already match).
- Split `rust` job: clippy x2 and `cargo test` in parallel jobs, or shard cargo test.
- linter: Frontend Tests 250 s (vitest) — check threads / split.
- crap job: reuse vendor; it is only 24 s.
