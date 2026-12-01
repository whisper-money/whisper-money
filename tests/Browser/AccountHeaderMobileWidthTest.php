<?php

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\RealEstateDetail;
use App\Models\User;

use function Pest\Laravel\actingAs;

/**
 * Creates the account whose page is checked, with a balance so the chart and
 * every header action render. A mortgaged property gets its loan too.
 */
function accountForHeaderWidthCheck(User $user, AccountType $type, bool $withMortgage): Account
{
    $account = Account::factory()->create([
        'user_id' => $user->id,
        'bank_id' => null,
        'name' => 'Header Width Check',
        'type' => $type,
        'currency_code' => 'EUR',
    ]);

    AccountBalance::factory()->create([
        'account_id' => $account->id,
        'balance_date' => '2024-01-01',
        'balance' => 31200000,
    ]);

    if ($withMortgage) {
        $loan = Account::factory()->create([
            'user_id' => $user->id,
            'bank_id' => null,
            'name' => 'Mortgage',
            'type' => AccountType::Loan,
            'currency_code' => 'EUR',
        ]);

        RealEstateDetail::factory()->withLinkedLoan($loan)->create(['account_id' => $account->id]);

        AccountBalance::factory()->create([
            'account_id' => $loan->id,
            'balance_date' => '2024-01-01',
            'balance' => 14825000,
        ]);
    }

    return $account;
}

/**
 * An account's header actions sit in a row that has to fit a phone's width
 * next to "More options". A mortgaged property used to show two update
 * buttons side by side and a loan "Update owed amount" next to "Import owed
 * amounts", which pushed "More options" off the screen. Spanish has the
 * longest labels, so every account type is checked in both languages.
 */
it('keeps the account header actions on a phone screen', function (string $locale, AccountType $type, bool $withMortgage) {
    $user = User::factory()->onboarded()->create(['locale' => $locale, 'currency_code' => 'EUR']);

    $account = accountForHeaderWidthCheck($user, $type, $withMortgage);

    actingAs($user);

    $page = visit("/accounts/{$account->id}")
        ->on()
        ->iPhoneSE()
        ->waitForText('Header Width Check');

    $offScreen = json_decode($page->script(<<<'JS'
        (() => {
            const main = document.querySelector('[data-slot="sidebar-inset"]');
            const menu = document.querySelector('[data-slot="page-header"] [data-test="more-options"]');
            const box = menu.getBoundingClientRect();

            return JSON.stringify({
                overflow: main.scrollWidth - main.clientWidth,
                menuRight: Math.ceil(box.right) - window.innerWidth,
            });
        })()
    JS), true);

    expect($offScreen['overflow'])->toBeLessThanOrEqual(0)
        ->and($offScreen['menuRight'])->toBeLessThanOrEqual(0);

    $page->assertNoJavascriptErrors();
})->with([
    'English' => ['en'],
    'Spanish' => ['es'],
])->with([
    'checking' => [AccountType::Checking, false],
    'savings' => [AccountType::Savings, false],
    'investment' => [AccountType::Investment, false],
    'retirement' => [AccountType::Retirement, false],
    'others' => [AccountType::Others, false],
    'credit card' => [AccountType::CreditCard, false],
    'loan' => [AccountType::Loan, false],
    'property' => [AccountType::RealEstate, false],
    'mortgaged property' => [AccountType::RealEstate, true],
]);
