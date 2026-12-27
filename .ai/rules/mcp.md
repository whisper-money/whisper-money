---
paths:
  - 'rust/src/mcp/**'
  - 'rust/resources/mcp/**'
  - 'rust/src/services/widgets/preview.rs'
  - 'vite.widget-preview.config.ts'
---

# MCP server

## Adding or removing a tool touches three other files
Listing a `Tool` in `tools::ALL` (`rust/src/mcp/tools/mod.rs`) is the easy half. Update with it:

1. `MCP_READ_TOOL_COUNT` and `MCP_WRITE_TOOL_COUNT` in `resources/js/pages/welcome.tsx`: the landing page states those two numbers in prose. A unit test in `rust/src/mcp/mod.rs` compares them with the served split. The tool-chip animation next to them is unrelated marketing and needs no edit.
2. `chatgpt-app-submission.json`: every served tool needs a `tools.<name>` entry with `annotations` plus all three justifications. `app_info.description` also enumerates what the app can do. **No test checks it.**
3. `rust/resources/mcp/instructions.md`: the server-level doc the agent actually reads. **No test checks it.**

A tool's annotations come from its `effect`: start from `READ`, `WRITE` or `DESTRUCTIVE` (`rust/src/mcp/tool.rs`). `DESTRUCTIVE` is for one that deletes or overwrites what the user already has.

A tool still behind the forecast flag sets `needs_forecast`: it gets its text in the instructions, but the test leaves it out of the public counts and `chatgpt-app-submission.json` has no entry for it until the flag reaches everyone. On GA, drop `needs_forecast`, bump the counts and add its submission entry.

Keep every tool `description` within 200 characters, the ChatGPT submission form's limit; nothing enforces it. Detail that does not fit belongs in an argument's description or the instructions.

## MCP strings stay English
The assistant reads them and answers in the user's language. Never translate a tool's name, description, instructions or refusals.

## Row shapes are shared, never copied
A row more than one tool returns is one function: `account_row()`, `label_row()` and `automation_rule_row()` in `rust/src/mcp/tools/listings.rs`. A write tool answers with the same function its list tool uses.

## Permissions mirror the web app: own rows only
Like the public API (see `api-v1.md`), every tool reads, changes and accepts ids of only the caller's own rows (`user_id`) in the resolved space; another member's row is refused like one that does not exist. The web app is the source of truth: never let a tool reach further than the matching web screen. Resolve ids through `ToolCall`'s own lookups (`rust/src/mcp/tool.rs`) and list through `space_resolver::owned_in_space()`, never a bare `for_space()`.

## Analytics tools read services, never handlers
`get_cashflow`, `get_net_worth` and `spending_by_category` share their maths with the web screens and `/api/v1/analytics/*` through `cashflow_analytics`, `net_worth` and `category_spending` in `rust/src/services/`. Put new figures in the service and call it from all three. `rust/tests/mcp_read_tools_parity.rs` and `rust/tests/analytics_routes_parity.rs` replay recorded answers of each side, so a figure changed by accident fails there.

## The widget preview MCP App ships inside its HTML
`rust/src/services/widgets/preview.rs` inlines `public/build/widget-preview/*`, built by the second step of `bun run build` (`vite.widget-preview.config.ts`); a server that only ran `vite build` serves a "not available" page. Chat clients load it in a sandboxed iframe with no session and the MCP Apps CSP (`script-src 'self' 'unsafe-inline'`, no `data:`/`blob:`), so it fetches nothing: the widget tools put its payload in the result's `_meta` (`preview::META_KEY`), and it links the compiled widget as an inline module (`resources/js/widgets/preview/link-inline.ts`) instead of the dashboard loader's `data:` imports. A tool that answers with a preview sets `respond_previewed` in place of `respond`.
