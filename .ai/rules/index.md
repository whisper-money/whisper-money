# Project Rules Index

Before planning or editing, check every row for a glob matching the file's path and read every matching rule file. A file may match multiple rows.

| Applies to | Rule file |
| --- | --- |
| rust/src/console/agent_db.rs | .ai/rules/agent-db.md |
| rust/src/http/api_v1.rs, rust/src/routes/api_v1.rs, rust/src/http/middleware/api_v1.rs, rust/src/http/handlers/api_v1/**, rust/src/services/documentation/api_reference.rs, rust/src/console/api_docs.rs, rust/resources/api/openapi.json, rust/src/space_resolver.rs | .ai/rules/api-v1.md |
| rust/src/services/banking/**, rust/src/jobs/banking.rs | .ai/rules/banking.md |
| resources/js/**/*.tsx, resources/css/** | .ai/rules/design-system.md |
| chatgpt-app-submission.json, rust/src/services/demo/mod.rs | .ai/rules/general.md |
| resources/js/** | .ai/rules/js.md |
| resources/js/lib/{sentry,failed-navigation-toast,unattended-requests,leave-page}.ts | .ai/rules/lib.md |
| rust/src/mcp/**, rust/resources/mcp/**, rust/src/services/widgets/preview.rs, vite.widget-preview.config.ts | .ai/rules/mcp.md |
| rust/src/services/demo/**, rust/src/console/demo.rs | .ai/rules/seeded-accounts.md |
| resources/js/pages/transactions/index.tsx, resources/js/components/transactions/transaction-list.tsx, resources/js/components/transactions/transaction-table.tsx, resources/js/components/transactions/transaction-columns.tsx, resources/js/components/transactions/transaction-table-row.tsx, resources/js/components/transactions/transaction-row-dialogs.tsx, resources/js/components/transactions/transaction-delete-dialogs.tsx, resources/js/hooks/use-transaction-row-editing.ts, resources/js/hooks/use-transaction-bulk-actions.ts, resources/js/hooks/use-in-memory-transaction-source.ts, resources/js/hooks/use-server-transaction-source.ts, resources/js/types/transaction-table-source.ts, resources/js/components/transactions/responsive-transaction-table.tsx, resources/js/lib/compact-list-style.ts, resources/js/components/transactions/transaction-list-row.tsx, resources/js/components/transactions/transaction-day-header.tsx, resources/js/components/transactions/transaction-list-skeleton.tsx, resources/js/components/transactions/transaction-base-columns.tsx, resources/js/hooks/use-transaction-layout.ts, resources/js/widgets/sdk/transaction-list.tsx, resources/js/widgets/sdk/transaction-table-host.tsx, resources/js/components/dashboard/custom-dashboards/widget-transaction-table.tsx | .ai/rules/transactions-table.md |
