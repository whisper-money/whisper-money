---
paths:
  - 'resources/js/**/*.tsx'
  - 'resources/css/**'
---

# Design system

`docs/design-system.md` has the primitives and page patterns: read the section for what you are building. The guards catch raw palette classes, hand-rolled cards, stat tiles, empty states, headers and amounts. They can't judge meaning:

- Income is `text-success` with a `+`. An expense is the foreground color, never red.
- A trend that is good for the user is `success`; a bad one is `muted-foreground`, never red. Spending less is good.
- `destructive` is for errors and destructive actions; `warning` for warnings.
- Charts use the `--chart-*` tokens, never `--success`; income always takes the same slot.
