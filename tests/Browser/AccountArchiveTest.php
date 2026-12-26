<?php

declare(strict_types=1);

use App\Enums\AccountType;
use Tests\Support\PlanningFixtures;

use function Pest\Laravel\actingAs;

/**
 * Taking an account off the board, in the two ways the app offers: archiving
 * it, which stops it counting anywhere, and hiding it, which only takes its
 * card off the dashboard.
 *
 * tests/Feature/AccountControllerTest.php covers both endpoints. What a browser
 * adds is that the account really does leave the surfaces the archive dialog
 * promises it will — the accounts list and the dashboard, which is what #880
 * was about — and that the archived section at the bottom of the accounts page
 * is still a way back.
 */
beforeEach(function () {
    config(['subscriptions.enabled' => false]);
});

/**
 * Waits until the history is back on the entry it held before a dialog opened.
 *
 * An open dialog owns a history entry (see useBackCloses), and closing it from
 * its own form pops that entry with a `history.go(-1)` fired after the page
 * already shows the result. A navigation started while that pop is on its way
 * gets aborted by it (net::ERR_ABORTED), so this has to come first.
 */
function waitForDialogEntryToBePopped(mixed $page, int $entryIndex): void
{
    $popped = $page->script(<<<JS
        new Promise((resolve) => {
            const deadline = performance.now() + 5000;
            const check = () => {
                if (navigation.currentEntry.index === {$entryIndex}) {
                    resolve(true);
                } else if (performance.now() > deadline) {
                    resolve(false);
                } else {
                    setTimeout(check, 10);
                }
            };
            check();
        })
        JS);

    expect($popped)->toBeTrue('The dialog never popped its history entry.');
}

it('archives an account off the accounts page and the dashboard, and brings it back', function () {
    $user = PlanningFixtures::user();
    $kept = PlanningFixtures::account($user, 'Everyday Checking');
    $archived = PlanningFixtures::account($user, 'Old Savings', AccountType::Savings);

    PlanningFixtures::balance($kept, 250000);
    PlanningFixtures::balance($archived, 500000);

    actingAs($user);

    $page = visit("/accounts/{$archived->id}")->assertSee('Old Savings');
    $entryBeforeDialog = (int) $page->script('navigation.currentEntry.index');

    $page->click('[aria-label="More options"]')
        ->click('[role="menuitem"]:has-text("Archive account")')
        ->assertSee('Archive account')
        ->assertSee('It disappears from the dashboard and from the accounts page.')
        ->click('[role="dialog"] button[type="submit"]')
        // Not assertSee('Archived'): it matches case-insensitively, and the
        // dialog's own "the archived accounts at the bottom" passes it before
        // the request is even sent. The badge only renders from the props the
        // PATCH sends back, so seeing it means the archive is saved.
        ->assertVisible('[data-slot="badge"]:text-is("Archived")')
        ->assertNoJavascriptErrors();

    expect($archived->fresh()->archived_at)->not->toBeNull();

    waitForDialogEntryToBePopped($page, $entryBeforeDialog);

    $page->navigate('/dashboard')
        ->assertSee('Everyday Checking')
        ->assertDontSee('Old Savings')
        ->assertNoJavascriptErrors();

    // On the accounts page it leaves the list for the archived section at the
    // bottom, collapsed until opened, which is where it is brought back from.
    $page->navigate('/accounts')
        ->assertSee('Everyday Checking')
        ->assertSee('Archived accounts (1)')
        ->assertDontSee('Old Savings')
        ->click('button:has-text("Archived accounts (1)")')
        ->assertSee('Old Savings')
        ->click('button:has-text("Unarchive")')
        ->assertDontSee('Archived accounts (1)')
        ->assertSee('Old Savings')
        ->assertNoJavascriptErrors();

    expect($archived->fresh()->archived_at)->toBeNull();
});

it('hides an account from the dashboard without taking it off the accounts page', function () {
    $user = PlanningFixtures::user();
    $kept = PlanningFixtures::account($user, 'Everyday Checking');
    $hidden = PlanningFixtures::account($user, 'Holiday Fund', AccountType::Savings);

    PlanningFixtures::balance($kept, 250000);
    PlanningFixtures::balance($hidden, 120000);

    actingAs($user);

    $page = visit('/dashboard');

    $page->assertSee('Holiday Fund')
        ->click('[aria-label="Edit accounts"]')
        ->assertSee('Toggle visibility and drag to reorder.');

    // The eye flips locally and nothing else on screen moves when the request
    // comes back, so the test listens for the PATCH's own Inertia finish event.
    // Waiting for the network to go quiet is not enough: it can settle before
    // the PATCH has even gone out. The listener goes in first, and the IIFE
    // keeps script() from awaiting the promise before the click.
    $page->script(<<<'JS'
        (() => {
            window.visibilitySaved = new Promise((resolve) => {
                document.addEventListener('inertia:finish', function onFinish({ detail: { visit } }) {
                    if (visit.method !== 'patch') {
                        return;
                    }
                    document.removeEventListener('inertia:finish', onFinish);
                    resolve(true);
                });
                setTimeout(() => resolve(false), 15000);
            });
        })()
        JS);

    // Accounts are listed by name, so "Holiday Fund" is the second row.
    $page->click('[aria-label="Hide from dashboard"] >> nth=1');

    expect($page->script('window.visibilitySaved'))->toBeTrue('The visibility PATCH never finished.')
        ->and($hidden->fresh()->hidden_on_dashboard)->toBeTrue();

    $page->assertNoJavascriptErrors();

    $page->navigate('/dashboard')
        ->assertSee('Everyday Checking')
        ->assertDontSee('Holiday Fund')
        ->assertNoJavascriptErrors();

    // Hiding is only about the dashboard: the account is still there.
    $page->navigate('/accounts')
        ->assertSee('Holiday Fund')
        ->assertNoJavascriptErrors();
});
