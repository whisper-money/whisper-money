# A project

Intro.

<!-- parity-progress:start -->
<!-- Written by `php artisan parity:progress` from parity/tests.json, parity/inventory.json and parity/baseline.json: don't edit it by hand. -->

**`▓▓▓▓▓▓▓▓▓░░░░░░░░░░░` 44.5 % complete**: the weighted average of behaviour parity (50 %), inventory (40 %) and schema (10 %).

| Measure | Progress | What it counts |
| --- | --- | --- |
| Behaviour parity | `▓▓▓▓▓▓▓▓▓▓░░░░░░░░░░` 50.0 % | 2 of the 4 tests in `parity/tests.json` are in the baseline: they pass against Rust |
| Inventory | `▓▓▓▓▓▓▓▓▓░░░░░░░░░░░` 43.8 % | 3 done, 1 partial and 4 missing of the 8 items in `parity/inventory.json` (partial counts half) |
| Schema | `▓▓▓▓░░░░░░░░░░░░░░░░` 20.0 % | tables identical to PHP's, the floor in `parity/baseline.json` |

<details><summary>Inventory by kind</summary>

| Kind | Items | Done | Partial | Missing | % |
| --- | --- | --- | --- | --- | --- |
| command | 3 | 2 | 0 | 1 | 66.7 % |
| job | 2 | 0 | 0 | 2 | 0.0 % |
| route | 3 | 1 | 1 | 1 | 50.0 % |

</details>

<details><summary>What's left: the 10 domains with the most items left to port</summary>

| Domain | Items | Done | Partial | Missing | % |
| --- | --- | --- | --- | --- | --- |
| Jobs | 2 | 0 | 0 | 2 | 0.0 % |
| Http/Controllers | 2 | 0 | 1 | 1 | 25.0 % |
| routes | 3 | 2 | 0 | 1 | 66.7 % |

</details>
<!-- parity-progress:end -->

## Features
