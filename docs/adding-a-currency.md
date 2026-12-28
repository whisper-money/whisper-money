# Adding a currency

1. Add it to `CURRENCIES` in `rust/src/currencies.rs`. Validation, the pickers and conversion follow from it. `allows_primary: false` is for what you can hold but not see your totals in (BTC). If it is a country's own, add the country to `BY_REGION`, which picks a new user's currency.
2. Add its name in Spanish to `lang/es.json` (a test asks for it), and in French to `lang/fr.json` if you can.
3. Add it to every page's `currencies` in `rust/tests/fixtures/public-pages-by-php.json`, or `public_pages_parity` fails. That test answers 409 while `public/build` exists: move it away.

Nothing checks these three, and each corrupts amounts:

- **Use the current ISO 4217 code.** The rates provider still serves retired ones at their old scale: 1 `GHS` is 10,000 `GHC`.
- **Look at the rate.** Open `https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@latest/v1/currencies/{code}.min.json`, in lowercase. Without one, amounts stay unconverted and only a warning is logged.
- **Take `decimals` from CLDR**, as the browser's `Intl.NumberFormat` does, not from ISO 4217 (COP is 2 in ISO, 0 here). Amounts are stored at that scale: changing it later is a data migration. If it isn't 2, a test asks for it in `EXPECTED_DECIMALS`.

Nor these copies of the list:

- The `enum`s of codes in `rust/resources/api/openapi.json`; then `cargo run -- api:docs` in `rust/`.
- `rust/src/support/number_formats.json`, how mails and cards write it. Without an entry they use a plain format.
- `UNITS_PER_DOLLAR` in `resources/js/components/onboarding/guess-range.ts`, if a unit is worth much less than a dollar.
- `CURRENCIES` in `e2e/support/app.ts`, in lowercase.
