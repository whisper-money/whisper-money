---
paths:
  - 'chatgpt-app-submission.json'
  - 'rust/src/services/demo/**'
---

# ChatGPT submission

OpenAI runs the test cases it has stored against openai-review@whisper.money, and they can't be edited any more (the old form is gone, and a migrated plugin can't replace them). So the `test_cases` in `chatgpt-app-submission.json` mirror what OpenAI has, and `Dataset::review()` is shaped to them: euros, a Cash account, a few Uber rides misfiled under "Shopping" (few enough to move in one turn), every ledger account bank-imported. `REVIEW_PASSWORD` must stay the stored one. Changing either side means running the cases in ChatGPT against the other: tell the user.
