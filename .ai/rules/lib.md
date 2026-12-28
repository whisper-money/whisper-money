---
paths:
  - 'resources/js/lib/{sentry,failed-navigation-toast,unattended-requests,leave-page}.ts'
---

# Network errors in Sentry

`HttpNetworkError: Network error (<url>)` (PHP-LARAVEL-5E, 5C, 84) is reported on purpose when a request the user was waiting for fails. What they were not waiting for (a page they left, a prefetch, a poll) is dropped in `beforeSend`, and the failed-navigation toast stays quiet for the same cases: a case one of them ignores and the other does not is a gap to close. Never drop the message as a whole. If only awaited failures are left, reducing them is a Sentry setting, the user's call.
