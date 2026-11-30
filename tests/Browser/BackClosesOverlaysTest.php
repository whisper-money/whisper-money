<?php

use App\Features\RecurringChargesInTransactions;
use App\Models\User;
use Laravel\Pennant\Feature;

use function Pest\Laravel\actingAs;

/**
 * The browser's back (a phone's back gesture) closes what the Transactions
 * page opened on top of itself, innermost first, instead of leaving for the
 * page before it.
 */
beforeEach(function () {
    config(['subscriptions.enabled' => false]);

    $user = User::factory()->onboarded()->paywallSeen()->create(['currency_code' => 'EUR']);
    recurringChargesHistory($user);
    Feature::for($user)->activate(RecurringChargesInTransactions::class);

    actingAs($user);
});

function goBack(mixed $page): mixed
{
    $page->script('window.history.back()');

    return $page->wait(1);
}

/**
 * Tags the page's header button, so a back that remounted the page (Inertia
 * restoring it from history) shows as the tag being gone.
 */
function tagPage(mixed $page): mixed
{
    $page->script("document.querySelector('[data-testid=\"recurring-charges-button\"]').dataset.tag = 'kept'");

    return $page;
}

function assertNotRemounted(mixed $page): mixed
{
    return $page->assertPresent('[data-testid="recurring-charges-button"][data-tag="kept"]');
}

it('closes a recurring charge, then the panel, before leaving the page', function () {
    $page = visit('/dashboard')->resize(390, 844);
    $page->navigate('/transactions')
        ->click('[data-testid="recurring-charges-button"]')
        ->assertVisible('[data-test="recurring-charges-panel"]')
        ->click('Netflix')
        ->assertVisible('[data-test="recurring-charge-detail"]');
    tagPage($page);

    assertNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertMissing('[data-test="recurring-charge-detail"]')
        ->assertVisible('[data-test="recurring-charges-list"]');

    assertNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertMissing('[data-test="recurring-charges-panel"]');

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('closes the transaction dialog before leaving the page', function () {
    $page = visit('/dashboard')->resize(390, 844);
    $page->navigate('/transactions')
        ->click('MAPFRE HOGAR')
        ->assertVisible('[role="dialog"]');
    tagPage($page);

    assertNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertMissing('[role="dialog"]')
        ->assertSee('MAPFRE HOGAR');

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('leaves the page as before once the dialog closed from its own button', function () {
    $page = visit('/dashboard')->resize(1440, 900);
    $page->navigate('/transactions')
        ->click('MAPFRE HOGAR')
        ->assertVisible('[role="dialog"]');
    tagPage($page)
        ->click('[role="dialog"] [data-slot="dialog-close"]')
        ->wait(1)
        ->assertMissing('[role="dialog"]');
    assertNotRemounted($page);

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});
