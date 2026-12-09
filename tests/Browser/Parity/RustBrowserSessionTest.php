<?php

use App\Models\User;
use Tests\Support\Parity\ParityTarget;

use function Pest\Laravel\actingAs;

/*
 * The browser driver's own checks against the Rust server: `/_test/health` reports who the
 * session is logged in as, and exists only there.
 */

beforeEach(function () {
    if (! ParityTarget::isRust()) {
        $this->markTestSkipped('Checks the browser driver of the Rust target (PARITY_TARGET=rust).');
    }
});

it('logs the browser in as the user actingAs() names', function () {
    $user = User::factory()->create();

    actingAs($user);

    visit('/_test/health')->assertSee($user->id);
});

it('browses as a guest without actingAs()', function () {
    visit('/_test/health')->assertSee('"user_id":null');
});
