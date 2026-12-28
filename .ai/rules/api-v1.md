---
paths:
  - 'rust/src/http/api_v1.rs'
  - 'rust/src/routes/api_v1.rs'
  - 'rust/src/http/middleware/api_v1.rs'
  - 'rust/src/http/handlers/api_v1/**'
  - 'rust/resources/api/openapi.json'
---

# Public API v1

- The spec, `rust/resources/api/openapi.json`, is written by hand and nothing compares it with the handlers: change it with the endpoint, field or validation rule. Then run `cargo run -- api:docs` in `rust/` and commit the reference pages (a test compares those with the spec).
- Copy from a sibling operation what they all repeat: `x-token-ability`, the `401`, `403`, `404`, `422` and `429`, the rate-limit headers, `Idempotency-Key` on a POST (with its `400` and `409`), `space`, and the paging parameters with their `400`.
- It is written for the API's user: no type names or implementation notes. Its `example`s become the example responses, so keep them realistic and fixed.
- A new error `code` also goes in the Errors guide, `resources/docs/documentation/60-integrations/20-api/50-errors-en.md` and its Spanish copy.
- Own rows only, as in the web app, even in a shared space: look up every id, those in a body or filter too, with `owned()` or `space_resolver::owned_in_space()`, never a bare `for_space()`. Another member's row is a `404`. To widen that, change the web app first.
