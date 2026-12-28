---
paths:
  - 'resources/js/pages/transactions/index.tsx'
  - 'resources/js/components/transactions/*table*.tsx'
  - 'resources/js/components/transactions/transaction-{list,columns,base-columns,row-dialogs,delete-dialogs,list-row,day-header,list-skeleton}.tsx'
  - 'resources/js/hooks/use-{transaction-row-editing,transaction-bulk-actions,transaction-layout,in-memory-transaction-source,server-transaction-source}.ts'
  - 'resources/js/lib/compact-list-style.ts'
---

# One transactions table, two data sources

Every list of transactions is `TransactionTable` over a `TransactionTableSource`: the server's (`/transactions`) or in memory (account, budget, savings goal, widgets).

Where a change goes:

- A row action: `getTransactionRowActions()`, its handler in `useTransactionRowEditing`, its dialog in `TransactionRowDialogs`. Never inline in a menu.
- A bulk action: `useTransactionBulkActions`.
- What every table does: `TransactionTable`. What one page does: a prop, never a branch on the source.
- How rows are fetched, filtered or paged: the source.
- A reaction to a manual categorization: listen to `lib/manual-categorization.ts`; the table takes no prop for it.

Decided, so don't bring back without asking:

- Always newest first, under a header per day. No sorting, no Date column, no flat list.
- On a phone the list sits 16px from the edges and never scrolls in a box of its own. Inside a card, `framedOnPhone` lifts both.
- A day's total adds up each currency, then converts once. Row by row drifts a cent from the server's.
- `'use no memo'` where the TanStack table or virtualizer is read: they change underneath the compiler. Hand state down as React state, and never the table object to the page: a finished element, like `columnPicker`.
