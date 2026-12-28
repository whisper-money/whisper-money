---
paths:
  - 'rust/src/mcp/**'
  - 'rust/resources/mcp/**'
---

# MCP server

- A new tool also changes the counts in `welcome.tsx` and its entry in `chatgpt-app-submission.json` (tests say so). Nothing checks the other two: `rust/resources/mcp/instructions.md`, the text the agent reads, and the submission's `app_info.description`, which lists what the app can do.
- A tool behind a feature flag stays out of the counts and the submission until everyone has it, but not out of the instructions.
- Own rows only, as in the web app: never reach further than the matching screen. Resolve ids with `ToolCall`'s lookups and list with `space_resolver::owned_in_space()`, never a bare `for_space()`.
- Figures come from the services the web screens use, never computed in the tool.
- A write tool answers with the row function its list tool uses (`account_row()`, `label_row()`…).
- Strings stay in English: no `translate`.
