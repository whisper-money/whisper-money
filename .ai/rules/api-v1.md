---
paths:
  - 'rust/src/http/api_v1.rs'
  - 'rust/src/routes/api_v1.rs'
  - 'rust/src/http/middleware/api_v1.rs'
  - 'rust/src/http/handlers/api_v1/**'
  - 'rust/src/services/documentation/api_reference.rs'
  - 'rust/src/console/api_docs.rs'
  - 'rust/resources/api/openapi.json'
  - 'rust/src/space_resolver.rs'
---

# Public API v1

## The OpenAPI spec is written by hand: change it with the endpoint
`rust/resources/api/openapi.json` is the spec. No generator derives it from the handlers, and no test compares the two, so an endpoint, field or validation rule you change without changing the spec ships a wrong contract with a green CI. The binary embeds the file, serves it at `GET /api/v1/openapi.json` with `{{APP_URL}}` replaced by the app's address, and `api:docs` (`rust/src/console/api_docs.rs`, `rust/src/services/documentation/api_reference.rs`) writes the reference pages under `resources/docs/documentation/60-integrations/20-api/80-reference*` from it.

After touching the spec, in `rust/`:

```bash
cargo run -- api:docs
cargo test --features test-hooks --test web api_reference::
```

Commit the pages: that test compares them with the spec byte for byte. Never edit them by hand.

Write the spec for an API user, not for us: no type names, no implementation notes.

- **Tags** are the reference pages, in the order the spec lists them, each with one or two sentences about the resource.
- **Operations** carry a `summary` (`List accounts`, `Create an account`) and a `description`.
- **Fields** carry a one-line description, an `example` and a `format` (`uuid`, `date`, `date-time`) where it applies. The examples become the example responses: keep them realistic and fixed.

What every operation repeats, which a new one must copy from a sibling:

- `x-token-ability` (`api:read` for GET, `api:write` otherwise, as `required_ability()` asks for), the `401`, `403` and `429` responses and the rate-limit headers;
- the `404` on any path with a parameter;
- on every POST, the optional `Idempotency-Key` header with its `400` and `409`, and the `422`;
- the `space` parameter and its `422` where the handler calls `space_of()`;
- `limit`, `starting_after` and `ending_before`, the `{data, has_more}` envelope and the `400` where it answers through `cursor::paginate()`.

Errors all come from `rust/src/http/api_v1.rs`, so a new error `code` thrown through `ApiV1Error` belongs in the spec's `components.responses` (if it is a new status) and in the Errors guide (`60-integrations/20-api/50-errors-{en,es}.md`).

## The spec route is outside the group on purpose
`GET /api/v1/openapi.json` is registered before the `api-v1` group in `rust/src/routes/api_v1.rs`, so it needs no token. It is throttled per IP instead (`throttle_by_ip`) and cacheable for an hour.

## Permissions mirror the web app: own rows only
The web app is the source of truth for who may read and change what, and it only ever shows a user their own rows (`user_id`), even inside a shared space. The API (and the MCP server) must enforce exactly that: every list, show and search returns the caller's own rows within the resolved space; every write and every id sent in a body or filter (`account_id`, `category_id`, `label_ids`, `parent_id`, …) must point at one of the caller's rows. Another member's row is a `404`, like one that does not exist. Look rows up through `owned()` (`rust/src/http/handlers/api_v1/mod.rs`) or `space_resolver::owned_in_space()`, never with a bare `for_space()`. Before widening anything here, change the web app first.
