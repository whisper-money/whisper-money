---
paths:
  - 'rust/src/services/demo/**'
  - 'rust/src/console/demo.rs'
---

# Seeded accounts (demo, press, app-store reviewers)

`demo:reset` seeds every shared or named account from one shape, `Dataset`
(`rust/src/services/demo/mod.rs`): name, locale, currency, subscription prefix,
accounts, labels, rules, budgets, extra categories and transaction templates.
The demo's own data is in that file and `demo_templates.rs`, the reviewer's is
`Dataset::review()` on top of it, and the press account's is in `press.rs`. Add
an account by adding a dataset, never by copying `seeder.rs`.

`rust/src/services/demo/tests.rs` compares the datasets and what they generate
with recorded fixtures, so a deliberate change to one means changing its fixture
in `rust/tests/fixtures/` too.

## Never delete the user row on a reseed
`find_or_create_user()` finds or creates the row and re-applies the profile. A
journalist's OAuth connection and every MCP token hang off the user id, so
recreating the row breaks every live connection in silence, with nothing in the
logs. `delete_existing_data()` deliberately leaves tokens and settings alone.

## Category references stay canonical English
The default categories are seeded with Spanish names when the user's locale is
`es`, so a dataset that hardcoded Spanish names would break the demo and vice
versa. Datasets name categories in English and the seeder resolves them through
`localized_category_name()`. A name that does not resolve makes
`create_mixed_transactions()` skip the row silently, with no error.

## Dates are derived from one `now`
`transactions()` (`transactions.rs`) takes the moment the reset runs and derives
the start from it. Reading the clock twice puts start + 12 months past the end,
and every monthly template loses its occurrence in the month in progress: the
current month ends up with no salary and no rent.

Bound the generated dates by day, never by instant: every generator adds a time
of day (08:00–20:00) and the row stores only the date, so an instant bound drops
today's charges whenever the reset runs early. On the 1st, that empties the
month in progress.

## Seeded accounts must stay out of metrics and mail
The subscription is fake, so its `stripe_id` prefix (`SEEDED_PREFIXES` in
`rust/src/models/subscription.rs`) is what `has_seeded_subscription()` and
`cannot_use_stripe()` read. Any new report over users or subscriptions needs
`User::excluding_shared_accounts()`, and the reset switches every e-mail
notification preference off.
