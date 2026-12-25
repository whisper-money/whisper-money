<?php

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\Transaction;

/*
|--------------------------------------------------------------------------
| Page Query Count Tests
|--------------------------------------------------------------------------
|
| These tests enforce query count ceilings for all dashboard and settings
| pages. If a page exceeds its threshold, it means new queries were added
| (likely N+1 regressions or unnecessary eager loads).
|
| Each ceiling equals the number of queries that page actually runs, so any
| query a change adds fails this suite. A ceiling only moves when someone
| decides it should — and says below why it moved.
|
| Several ceilings went up by exactly one when the notification bell landed:
| it is drawn in the app shell, so every screen pays one query for the rows
| behind it, with the unread count riding along as a column on them. One query
| for a control that is on every page is the cost of the feature, not a
| regression to hunt down.
|
| Every ceiling here then went up by three when the Achievements flag was
| removed and the medals became unconditional. All three are shell work that
| used to sit behind the gate: the check for whether the sweep has ever been
| through this reader (`TrackLastActiveAt`), and the two reads behind the header
| challenges — the reader's medal keys and the count of transactions still
| without a category. Same reasoning as the bell: the streak pill is drawn on
| every screen, so this is what it costs.
|
| And every ceiling went up by one more when adding a transaction moved into
| the app header: the button has to know whether the reader owns an account
| that can hold one before it offers to open the dialog, which is one
| `exists()` on the accounts table. It is shared as a closure, so the JSON
| endpoints in ApiQueryCountTest pay nothing for it — only a rendered page
| does. Reading it off the shared `accounts` list instead would cost three
| queries rather than one, because every page that renders its own list
| overrides that prop and the shared one is then never resolved.
|
| Every ceiling then came down by two when the legacy client-side encryption
| feature was removed: the shared props no longer ask whether the reader has
| encrypted accounts or encrypted transactions, and those were two `exists()`
| calls on every rendered page.
|
| And every ceiling came down by one when the add-transaction button moved
| back from the app header to the transactions page. That page already loads
| the reader's accounts, so the button reads the answer off them and the
| shared `exists()` is gone from every other screen.
|
| And every ceiling went up by two when the header got an add-transaction
| button again, this time only for readers who add a meaningful share of
| their transactions by hand. Deciding that is one aggregate over the
| (user_id, source, created_at) index, plus an `exists()` on the accounts
| table for the readers who pass it (the seeded user does: its transactions
| are manual), so the button never offers a dialog with no account to file
| into. It is an `Inertia::once` prop kept by the client for an hour, so a
| rendered page pays for it on a full load and client-side visits skip it;
| these tests make a fresh request each time and so always count it.
|
| And most ceilings went up by one when the shared lists — accounts,
| categories, banks, labels, automation rules — and the translations became
| once props. A rendered page now also reads one fingerprint of those lists
| (counts and latest `updated_at`, one query of subselects) to key them by, so
| a client-side visit that holds the current keys skips all five lists and
| their eager loads. These tests make a fresh request and so pay the extra
| query; the client-side visit test at the bottom counts what navigation
| actually costs. The transactions page had the slack to absorb it.
|
| And the transactions page went up by one when its day headers started
| counting and adding up every matching transaction of a day, not only the
| loaded ones: one grouped query over the days the page shows. A reader with
| transactions in another currency pays one more, the rates of those days.
|
| And the dashboard went up by one, the client-side visit included, when the
| system dashboard learned to tell a reader with no real movement yet (only
| the onboarding estimates, or only balances) from everybody else. Everybody
| else pays one `exists()` on their transactions; it is sent with the page
| rather than deferred because it decides the header line and which cards are
| drawn, which would otherwise swap under the reader on every visit.
|
| And every rendered page went up by one when the admin chart started
| counting who was active in each 30-day window: `TrackLastActiveAt` logs a
| row in `user_active_days` (one `insert ignore`) the first time it sees a
| reader on a new UTC day. The seeded reader has never been seen, so every
| test here pays it; a reader already seen today does not, which is why the
| client-side visit at the bottom, made after a first request, stays put.
|
| And most ceilings went up by one when opening the app started syncing the
| reader's EnableBanking connections: one read of the ones due a sync, made
| after the response is sent and at most once per reader every half hour, and
| never on a client-side visit. The transactions page had the slack for it.
|
| Run this suite in isolation:
|   php artisan test --testsuite=Performance
|
*/

beforeEach(function () {
    $this->user = performanceSeedUser();
    $this->actingAs($this->user);
});

// ──────────────────────────────────────────────────────────────────────────
// Main Sidebar Pages
// ──────────────────────────────────────────────────────────────────────────

test('dashboard page does not exceed query threshold', function () {
    assertMaxQueries(23, function () {
        $this->get(route('dashboard'))->assertOk();
    }, 'Dashboard');
});

test('accounts index page does not exceed query threshold', function () {
    assertMaxQueries(23, function () {
        $this->get(route('accounts.list'))->assertOk();
    }, 'Accounts Index');
});

test('account show page does not exceed query threshold', function () {
    $account = Account::factory()->create([
        'user_id' => $this->user->id,
        'currency_code' => $this->user->currency_code,
        'type' => AccountType::Checking,
    ]);

    assertMaxQueries(24, function () use ($account) {
        $this->get(route('accounts.show', $account))->assertOk();
    }, 'Account Show');
});

test('transactions index page does not exceed query threshold', function () {
    assertMaxQueries(27, function () {
        $this->get(route('transactions.index'))->assertOk();
    }, 'Transactions Index');
});

test('budgets index page does not exceed query threshold', function () {
    // Savings goals load unconditionally since the SavingsGoals flag was
    // removed: the goals themselves plus their stats aggregate.
    assertMaxQueries(29, function () {
        $this->get(route('budgets.index'))->assertOk();
    }, 'Budgets Index');
});

test('budget show page does not exceed query threshold', function () {
    $budget = $this->user->budgets()->first();

    assertMaxQueries(28, function () use ($budget) {
        $this->get(route('budgets.show', $budget))->assertOk();
    }, 'Budget Show');
});

test('cashflow page does not exceed query threshold', function () {
    assertMaxQueries(22, function () {
        $this->get(route('cashflow'))->assertOk();
    }, 'Cashflow');
});

// ──────────────────────────────────────────────────────────────────────────
// Settings Pages
// ──────────────────────────────────────────────────────────────────────────

test('settings categories page does not exceed query threshold', function () {
    assertMaxQueries(22, function () {
        $this->get(route('categories.index'))->assertOk();
    }, 'Settings Categories');
});

test('settings labels page does not exceed query threshold', function () {
    assertMaxQueries(22, function () {
        $this->get(route('labels.index'))->assertOk();
    }, 'Settings Labels');
});

test('settings automation rules page does not exceed query threshold', function () {
    assertMaxQueries(22, function () {
        $this->get(route('automation-rules.index'))->assertOk();
    }, 'Settings Automation Rules');
});

test('settings account/profile page does not exceed query threshold', function () {
    assertMaxQueries(22, function () {
        $this->get(route('account.edit'))->assertOk();
    }, 'Settings Account/Profile');
});

test('settings appearance page does not exceed query threshold', function () {
    assertMaxQueries(22, function () {
        $this->get(route('appearance.edit'))->assertOk();
    }, 'Settings Appearance');
});

// ──────────────────────────────────────────────────────────────────────────
// Query count must not scale with data volume
// ──────────────────────────────────────────────────────────────────────────

test('dashboard query count does not scale with number of accounts', function () {
    // Add 7 more accounts (10 total) with transactions and balances
    $categories = $this->user->categories;

    $extraAccounts = Account::factory(7)->create(['user_id' => $this->user->id]);
    foreach ($extraAccounts as $index => $account) {
        Transaction::factory(10)->create([
            'user_id' => $this->user->id,
            'account_id' => $account->id,
            'category_id' => $categories->random()->id,
        ]);

        for ($i = 0; $i < 5; $i++) {
            AccountBalance::factory()->create([
                'account_id' => $account->id,
                'balance_date' => now()->subDays(($index * 5) + $i + 20)->toDateString(),
            ]);
        }
    }

    // Same threshold as 3 accounts — query count must not grow with data
    assertMaxQueries(23, function () {
        $this->get(route('dashboard'))->assertOk();
    }, 'Dashboard with 10 accounts');
});

test('transactions page query count does not scale with number of transactions', function () {
    $account = $this->user->accounts()->first();
    $category = $this->user->categories()->first();

    // Add 90 more transactions (120 total)
    Transaction::factory(90)->create([
        'user_id' => $this->user->id,
        'account_id' => $account->id,
        'category_id' => $category->id,
        // In the reader's currency: a foreign row would fetch its day's rate
        // the first time, which scales with the days, not the rows.
        'currency_code' => $this->user->currency_code,
    ]);

    // Same threshold — paginated queries should not scale
    assertMaxQueries(27, function () {
        $this->get(route('transactions.index'))->assertOk();
    }, 'Transactions with 120 records');
});

// ──────────────────────────────────────────────────────────────────────────
// Client-side visits
// ──────────────────────────────────────────────────────────────────────────

test('a client-side visit holding the shared lists does not resolve them again', function () {
    $headers = ['X-Inertia' => 'true'];
    $heldKeys = array_keys($this->get(route('dashboard'), $headers)->json('onceProps'));

    assertMaxQueries(8, function () use ($headers, $heldKeys) {
        $this->get(route('dashboard'), $headers + [
            'X-Inertia-Except-Once-Props' => implode(',', $heldKeys),
        ])->assertOk()->assertJsonMissingPath('props.categories');
    }, 'Dashboard client-side visit');
});
