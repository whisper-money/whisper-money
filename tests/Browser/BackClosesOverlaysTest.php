<?php

use App\Models\MonthlySummary;
use App\Models\User;
use App\Notifications\MonthlySummaryReady;
use App\Services\MonthlySummary\CardRenderer;

use function Pest\Laravel\actingAs;

/**
 * The browser's back (a phone's back gesture) closes what the Transactions
 * page opened on top of itself, innermost first, instead of leaving for the
 * page before it.
 */
beforeEach(function () {
    config(['subscriptions.enabled' => false]);

    // A frozen clock: the history below is built for this day, and a charge more
    // than a week overdue counts as stopped, so on a later date Netflix would
    // drop out of the recurring charges panel.
    $this->travelTo('2026-11-26 12:00:00');

    $user = User::factory()->onboarded()->paywallSeen()->create(['currency_code' => 'EUR']);
    recurringChargesHistory($user);

    actingAs($user);
});

/**
 * Opens Transactions coming from the Dashboard, so there is a page to go back
 * to, once its list has loaded: a click before that can miss on a slow run.
 */
function transactionsFromDashboard(int $width, int $height): mixed
{
    $page = visit('/dashboard')->resize($width, $height);

    return $page->navigate('/transactions')->assertSee('39 transactions loaded');
}

function ringBellOnce(User $user): void
{
    test()->mock(CardRenderer::class, function ($mock): void {
        $mock->shouldReceive('warm')->andReturnNull();
        $mock->shouldReceive('url')->andReturn('https://whisper.money/storage/card.png');
    });

    $user->notify(new MonthlySummaryReady(MonthlySummary::factory()->sent()->create([
        'user_id' => $user->id,
        'space_id' => $user->activeSpace()->id,
    ])));
}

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
    $page = transactionsFromDashboard(390, 844)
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
    $page = transactionsFromDashboard(390, 844)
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
    $page = transactionsFromDashboard(1440, 900)
        ->click('MAPFRE HOGAR')
        ->assertVisible('[role="dialog"]');
    tagPage($page)
        ->click('[role="dialog"] [data-slot="dialog-close"]')
        ->wait(1)
        ->assertMissing('[role="dialog"]');
    assertNotRemounted($page);

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

/**
 * Opens the user menu sheet from the bottom bar's More tab, with the tab
 * tagged so a back that remounted the page shows as the tag being gone.
 */
function openUserMenuSheet(mixed $page): mixed
{
    $page->script("document.querySelector('[data-test=\"mobile-nav-more\"]').dataset.tag = 'kept'");

    return $page->click('[data-test="mobile-nav-more"]')
        ->assertVisible('[data-testid="user-menu-sheet"]');
}

function assertMenuNotRemounted(mixed $page): mixed
{
    return $page->assertPresent('[data-test="mobile-nav-more"][data-tag="kept"]');
}

it('closes the user menu sheet before leaving the page', function () {
    $page = openUserMenuSheet(transactionsFromDashboard(390, 844));

    assertMenuNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertMissing('[data-testid="user-menu-sheet"]');

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('leaves a level of the user menu sheet, then the sheet, before leaving the page', function () {
    $page = openUserMenuSheet(transactionsFromDashboard(390, 844))
        ->click('[data-testid="user-menu-sheet"] [data-level="settings"]')
        ->assertVisible('[data-testid="user-menu-sheet"] h2[tabindex="-1"]');

    assertMenuNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertVisible('[data-testid="user-menu-sheet"] [data-level="settings"]')
        ->assertMissing('[data-testid="user-menu-sheet"] h2[tabindex="-1"]');

    assertMenuNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertMissing('[data-testid="user-menu-sheet"]');

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('keeps the visit when an entry of the user menu sheet navigates', function () {
    $page = openUserMenuSheet(transactionsFromDashboard(390, 844))
        ->click('[data-testid="user-menu-sheet"] a[href$="/budgets"]')
        ->wait(1)
        ->assertPathIs('/budgets')
        ->assertMissing('[data-testid="user-menu-sheet"]');

    goBack($page)->assertPathIs('/transactions');
    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('keeps the visit when an entry inside a level of the user menu sheet navigates', function () {
    $page = openUserMenuSheet(transactionsFromDashboard(390, 844))
        ->click('[data-testid="user-menu-sheet"] [data-level="settings"]')
        ->click('[data-testid="user-menu-sheet"] a[href$="/settings/notifications"]')
        ->wait(1)
        ->assertPathIs('/settings/notifications')
        ->assertMissing('[data-testid="user-menu-sheet"]');

    goBack($page)->assertPathIs('/transactions');
    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('keeps the visit when the entry tapped was already prefetched', function () {
    // A prefetched visit can resolve before the sheet's entry is popped.
    $page = openUserMenuSheet(transactionsFromDashboard(390, 844))
        ->hover('[data-testid="user-menu-sheet"] a[href$="/budgets"]')
        ->wait(2)
        ->click('[data-testid="user-menu-sheet"] a[href$="/budgets"]')
        ->wait(1)
        ->assertPathIs('/budgets')
        ->assertMissing('[data-testid="user-menu-sheet"]');

    goBack($page)->assertPathIs('/transactions');
    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

/**
 * The bell's panel, a drawer on a phone, with one notification in it so it
 * has its "View all" link.
 */
function openNotificationsDrawer(mixed $page): mixed
{
    tagPage($page);

    return $page->click('header button[aria-label*="otification"]')
        ->assertVisible('[data-vaul-drawer]');
}

it('closes the notifications drawer before leaving the page', function () {
    ringBellOnce(auth()->user());
    $page = openNotificationsDrawer(transactionsFromDashboard(390, 844));

    assertNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertMissing('[data-vaul-drawer]');

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('keeps the visit when the notifications drawer closes and navigates', function () {
    // The drawer closes on the tap, and its entry's pop is still on its way
    // when the visit pushes the next page.
    ringBellOnce(auth()->user());
    $page = openNotificationsDrawer(transactionsFromDashboard(390, 844))
        ->click('View all notifications')
        ->wait(1)
        ->assertPathIs('/notifications')
        ->assertMissing('[data-vaul-drawer]');

    goBack($page)->assertPathIs('/transactions');
    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('closes the delete confirmation the transaction dialog hands over to', function () {
    // Delete, in the dialog's More actions menu, closes the dialog and opens
    // the confirmation in one go: the confirmation's entry waits for the
    // dialog's to be popped.
    $page = transactionsFromDashboard(390, 844)
        ->click('MAPFRE HOGAR')
        ->assertVisible('[role="dialog"]');
    tagPage($page)
        ->click('[role="dialog"] [data-testid="transaction-more-actions"]')
        ->click('[role="menuitem"]:has-text("Delete")')
        ->assertVisible('[role="alertdialog"]');

    assertNotRemounted(goBack($page))
        ->assertPathIs('/transactions')
        ->assertMissing('[role="alertdialog"]')
        ->assertMissing('[role="dialog"]');

    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});

it('keeps the visit when a link in a closing dialog has been prefetched', function () {
    // A prefetched visit pushes the next page at once, before the drawer's
    // own entry is popped: the visit takes that entry out from under it.
    ringBellOnce(auth()->user());
    $page = openNotificationsDrawer(transactionsFromDashboard(390, 844))
        ->hover('View all notifications')
        ->wait(2)
        ->click('View all notifications')
        ->wait(1)
        ->assertPathIs('/notifications');

    goBack($page)->assertPathIs('/transactions');
    goBack($page)->assertPathIs('/dashboard')->assertNoJavascriptErrors();
});
