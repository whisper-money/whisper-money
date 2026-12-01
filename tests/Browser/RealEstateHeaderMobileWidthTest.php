<?php

use App\Enums\AccountType;
use App\Models\Account;
use App\Models\AccountBalance;
use App\Models\RealEstateDetail;
use App\Models\User;

use function Pest\Laravel\actingAs;

/**
 * A property with a mortgage used to show "Update market value" and "Update
 * owed amount" side by side in a group that does not wrap, which pushed
 * "More options" off a phone's screen. Spanish has the longest labels.
 */
it('keeps a mortgaged property\'s header actions on a phone screen', function (string $locale, string $updateLabel) {
    $user = User::factory()->onboarded()->create(['locale' => $locale, 'currency_code' => 'EUR']);

    $loan = Account::factory()->create([
        'user_id' => $user->id,
        'bank_id' => null,
        'name' => 'Mortgage',
        'type' => AccountType::Loan,
        'currency_code' => 'EUR',
    ]);

    $property = Account::factory()->create([
        'user_id' => $user->id,
        'bank_id' => null,
        'name' => 'Beach Condo',
        'type' => AccountType::RealEstate,
        'currency_code' => 'EUR',
    ]);

    RealEstateDetail::factory()->withLinkedLoan($loan)->create(['account_id' => $property->id]);

    AccountBalance::factory()->create([
        'account_id' => $property->id,
        'balance_date' => '2024-01-01',
        'balance' => 31200000,
    ]);

    AccountBalance::factory()->create([
        'account_id' => $loan->id,
        'balance_date' => '2024-01-01',
        'balance' => 14825000,
    ]);

    actingAs($user);

    $page = visit("/accounts/{$property->id}")
        ->on()
        ->iPhoneSE()
        ->waitForText($updateLabel);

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
    'English' => ['en', 'Update'],
    'Spanish' => ['es', 'Actualizar'],
]);
