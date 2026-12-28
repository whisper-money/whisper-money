# Localization guide

The app speaks English, Spanish and French (`LANGUAGES` in `rust/src/locale.rs`).
English is the source: a string's key is its English text. **Spanish is
required**: CI fails when a key lacks it. French is best effort, and a missing
line shows in English.

## Where the text lives

| File | What it holds |
| --- | --- |
| `lang/es.json`, `lang/fr.json` | the translation of every key, for the pages and the backend |
| `lang/{en,es,fr}/*.php` | the lines looked up by a dotted name (`validation.required`, `auth.failed`) |

The PHP files stayed when the PHP app left: the Rust backend parses them
(`php_lines` in `rust/src/locale.rs`). Keep them to plain nested arrays of
strings.

## In the frontend

Wrap the text with `__()`. It is a plain function, not a hook, so it works in
components, event handlers and helpers alike:

```tsx
import { __ } from '@/utils/i18n';

<h1>{__('Welcome to Whisper Money')}</h1>
<Input placeholder={__('Enter your name')} />
```

Pass what changes as a placeholder:

```tsx
__('Hello :name, you have :count unread messages', {
    name: user.name,
    count: unreadCount,
});
```

```json
"Hello :name, you have :count unread messages": "Hola :name, tienes :count mensajes sin leer"
```

- Always give `__()` a literal string. The check reads the source, so it can't
  see a key that arrives in a variable (`__(provider.label)`): add those
  translations yourself.
- Call it while rendering, not in a module's top level, which runs before the
  translations arrive.

The translations reach the browser as the shared Inertia prop `translations`
(`rust/src/http/middleware/handle_inertia_requests.rs`), and `app.tsx` hands them
to `resources/js/utils/i18n.ts`.

## In the backend

```rust
use crate::locale::{Translations, translate};

translate("Could not send the test: :reason").replace(":reason", &reason);
Translations::of("es").get("Save"); // in a given language, such as a mail's reader's
```

`Translations` also has `line_with()` for placeholders and `choice()` for plurals.
**No test looks for the backend's keys**: add the Spanish line to `lang/es.json` in the
same change.

## Checks

```bash
cd rust && cargo test --features test-hooks --test web shared_files::
```

`rust/tests/shared_files.rs` fails when:

- a literal `__('…')` in `resources/js`, or a currency's name, is missing from `lang/es.json`;
- a line of `lang/en/*.php` is missing from `lang/es/`;
- Spanish copy says "balance" instead of "saldo".

To see a page translated, change the language in the account settings.

## Writing Spanish

- Informal "tú", never "usted".
- Sentence case, not title case: "Guardar cambios", not "Guardar Cambios".
- An account's balance is "saldo"; an amount is "importe".
- Keep brand names as they are.
- Accurate financial terms, in the app's friendly tone.
