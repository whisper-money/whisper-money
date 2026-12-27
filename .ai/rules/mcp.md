---
paths:
  - 'rust/src/mcp/**'
---

# MCP server

> Written for the PHP app, which v1.0.1 removed: the class, file and test names below are PHP's. The Rust port is under `rust/src/mcp/`; check it before following a step literally.

## Adding or removing a tool touches four other files, all enforced
Registering a class in `WhisperMoneyServer::$tools` is the easy half. Four surfaces go red in CI if they are not updated with it:

1. `tests/Unit/Mcp/ToolAnnotationsTest.php` — hardcodes the read-only tool list, the destructive list, and the total as `count($readOnly) + <write count>`.
2. `tests/Unit/Mcp/LandingToolCountTest.php` — asserts `MCP_READ_TOOL_COUNT` and `MCP_WRITE_TOOL_COUNT` in `resources/js/pages/welcome.tsx` match the served split. The landing page states those two numbers in prose; the tool-chip animation next to them is unrelated marketing and needs no edit.
3. `chatgpt-app-submission.json` — every served tool needs a `tools.<name>` entry with `annotations` plus all three justifications. `app_info.description` also enumerates what the app can do.
4. The `#[Instructions]` block on `WhisperMoneyServer` — the server-level doc the agent actually reads.

A tool still behind a feature flag (its `shouldRegister()` checks it) is listed in `WhisperMoneyServer::FLAGGED_TOOLS`: it gets its `ToolAnnotationsTest` entry and its `#[Instructions]` text, but `LandingToolCountTest` leaves it out of the public counts and `chatgpt-app-submission.json` has no entry for it until the flag reaches everyone. On GA, drop it from `FLAGGED_TOOLS`, bump the counts and add its submission entry.

`ToolAnnotationsTest` also caps every tool `#[Description]` at 200 characters (the ChatGPT submission form's limit). Detail that does not fit belongs in a schema field description or the instructions.

## MCP strings stay English, including in comments
Never add `__()` anywhere under `app/Mcp`. The localization extractor scans docblocks and comments too, so even an example `__('…')` inside a comment becomes a required `lang/es.json` key and reddens CI.

## Presenters are shared through a Concerns trait, never copied
A row shape returned by more than one tool lives in `app/Mcp/Tools/Concerns/Presents*.php` (see `PresentsBudgets`, `PresentsAutomationRules`). Read tools extend `McpTool` and write tools extend `WriteTool`, so a presenter parked on `WriteTool` is unreachable from a list tool — and copying it trips `bun run dry`, a required check.

## Permissions mirror the web app: own rows only
Like the public API (see `api-v1.md`), every tool reads, changes and accepts ids of only the caller's own rows (`user_id`) in the resolved space; another member's row is refused like one that does not exist. The web app is the source of truth: never let a tool reach further than the matching web screen. Resolve ids through `WriteTool::modelInSpace()` / `McpTool::labelsInSpace()` and list through `SpaceResolver::ownedInSpace()`, never a bare `forSpace()`.

## Analytics tools read services, never controllers
`get_cashflow`, `get_net_worth` and `spending_by_category` share their maths with the web screens and `/api/v1/analytics/*` through `CashflowAnalyticsService`, `NetWorthAnalyticsService` and `CategorySpendingService`. There is no way left to call a controller from a tool (`McpTool::callController()` is gone): put new figures in the service and call it from all three. `McpToolsTest` asserts the tools' JSON is exactly what the internal `/api/cashflow/*` and `/api/dashboard/*` endpoints return, so a figure added to one side only fails there.

## The widget preview MCP App ships inside its HTML
`App\Mcp\Resources\WidgetPreview` inlines `public/build/widget-preview/*`, built by the second step of `bun run build` (`vite.widget-preview.config.ts`); a server that only ran `vite build` serves a "not available" page. Chat clients load it in a sandboxed iframe with no session and the MCP Apps CSP (`script-src 'self' 'unsafe-inline'`, no `data:`/`blob:`), so it fetches nothing: the widget tools put its payload in the result's `_meta` (`WidgetPreviewPayload::MetaKey`), and it links the compiled widget as an inline module (`resources/js/widgets/preview/link-inline.ts`) instead of the dashboard loader's `data:` imports. A tool that returns `_meta` answers a `ResponseFactory`, which `McpTool::respond()` allows.
