# Adding a currency

Adding a currency is a list entry, not a feature: one item in `CURRENCIES`
(`rust/src/currencies.rs`) plus one translation. Validation, the dropdowns and
conversion all read that list.

Reference PRs, from when the backend was PHP but with the same decisions:
[#642 (NGN)](https://github.com/whisper-money/whisper-money/pull/642),
[#644 (GHS)](https://github.com/whisper-money/whisper-money/pull/644).

---

## Two things to verify before you add a code

1. **Use the current ISO 4217 code.** #644 was requested as `GHC`, the
   deprecated pre-2007 Ghanaian code. The provider still serves `ghc`, but at a
   rate scaled ×10 000 (Ghana redenominated: 1 GHS = 10 000 GHC), which would
   inflate every balance 10 000×. The correct modern code is `GHS`. A code
   existing in the provider does not mean it is correct.

2. **Confirm the provider covers it, at the right rate.** Open
   `https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@latest/v1/currencies/{code}.min.json`
   (lowercase) and check that the code is there and the rate is sane
   (e.g. `EUR→NGN ≈ 1567`). If it's missing, the currency is still selectable but
   its amounts are not converted.

---

## The entry

```rust
Currency {
    code: "NGN",            // ISO 4217 code, stored on users and accounts
    name: "Nigerian Naira", // English name, and the key of its translation
    allows_primary: true,   // can be a user's primary (display) currency
    allows_account: true,   // can be an account's currency
    decimals: 2,            // minor units per major unit, as a power of ten
},
```

- `allows_primary` and `allows_account` are independent. An asset you can hold
  but not keep your totals in (`BTC`) allows only the account.
- **`decimals` is the scale every amount in this currency is stored at**: 2 for
  most, 0 for JPY or COP, 3 for KWD, 8 for BTC. Take it from CLDR, as the
  browser's `Intl.NumberFormat` does, not from ISO 4217: they differ where
  nobody uses the cents (COP is 2 in ISO). Get it right the first time:
  changing it once someone has rows in the currency is a data migration, not an
  edit. If it isn't 2, add the currency to `EXPECTED_DECIMALS`, in the unit
  tests of the same file.

If the currency is a country's own, add the country to `BY_REGION` in the same
file: it decides the currency a new user starts with, from their browser's
region or their timezone.

What reads the list, with nothing to change in it:

- **Validation**: the profile, accounts, transactions, the import, the public API
  and the MCP tools check codes against `primary_codes()` and `account_codes()`.
- **The dropdowns**: `HandleInertiaRequests`
  (`rust/src/http/middleware/handle_inertia_requests.rs`) shares the options and
  every currency's decimals with the pages.
- **Conversion**: `rust/src/services/currency_api.rs` fetches the rates and
  `rust/src/services/exchange_rates.rs` stores them. Neither knows about
  particular currencies.
- **Symbols**: the browser's `Intl.NumberFormat` (`resources/js/utils/currency.ts`).

What keeps a copy of it, to change by hand:

- **The API's spec**: the `enum`s of currency codes in
  `rust/resources/api/openapi.json` (search it for another code, like `"GHS"`).
  Then `cargo run -- api:docs`, in `rust/`, rewrites the reference pages. No test
  notices a code that is missing.
- **The amounts in mails and cards**: `rust/src/support/number_formats.json`, how
  each locale writes the currency. Without its entry they fall back to a plain
  format.
- **The public pages' fixture**: `rust/tests/fixtures/public-pages-by-php.json`
  holds the `currencies` every public page gets. Add the new one to each, or
  `public_pages_parity` fails.
- **The onboarding's guesses**: `UNITS_PER_DOLLAR` in
  `resources/js/components/onboarding/guess-range.ts`, if a unit is worth much
  less than a dollar.

---

## The translation

Add the Spanish name to `lang/es.json`:

```json
"Nigerian Naira": "Naira Nigeriano",
```

`rust/tests/shared_files.rs` checks every currency's name, so a missing Spanish
one **fails CI**. Add the French one (`lang/fr.json`) if you can: nothing checks
it, and without it the name shows in English.

---

## Checklist

- [ ] current ISO code, covered by the provider at a sane rate
- [ ] entry in `CURRENCIES`, with the right `decimals`
- [ ] `BY_REGION` and `EXPECTED_DECIMALS`, if they apply
- [ ] Spanish name in `lang/es.json` (French in `lang/fr.json` if you can)
- [ ] `openapi.json` and `api:docs`, `number_formats.json`, the public pages' fixture and `UNITS_PER_DOLLAR`
- [ ] the same code, in lower case, in the `CURRENCIES` of `e2e/support/app.ts`, if it allows accounts

```bash
cd rust
cargo test --features test-hooks --lib currencies::
cargo test --features test-hooks --test web -- shared_files:: api_reference:: public_pages_parity:: # answers 409 with a built public/build: move it away
```
