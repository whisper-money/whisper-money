---
paths:
  - 'rust/src/services/demo/**'
  - 'rust/src/console/demo.rs'
---

# Seeded accounts (demo, press, app-store reviewers)

- Reports, counts and emails about users or subscriptions exclude them: `User::excluding_shared_accounts()`. Their subscriptions are fake, told apart by `SEEDED_PREFIXES`. The reset turns off every email preference: a new one goes in `apply_settings()`.
- A reseed keeps the user row and its tokens: a journalist's OAuth connection and every MCP token hang off the user id, and recreating it breaks them in silence.
- Bound generated dates by day, never by instant, and from a single `now`: otherwise the month in progress loses charges, its salary and rent among them.
- A deliberate change to a dataset also changes its fixture in `rust/tests/fixtures/`.
