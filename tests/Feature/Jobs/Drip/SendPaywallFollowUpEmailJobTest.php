<?php

use App\Jobs\Drip\SendPaywallFollowUpEmailJob;
use App\Mail\Drip\PaywallFollowUpEmail;
use App\Models\User;
use Illuminate\Support\Facades\Mail;

beforeEach(function () {
    Mail::fake();

    config(['subscriptions.enabled' => true]);
});

test('paywall follow-up email is not sent to users who never saw the paywall', function () {
    $user = User::factory()->onboarded()->create(['paywall_seen_at' => null]);

    SendPaywallFollowUpEmailJob::dispatchSync($user);

    Mail::assertNotQueued(PaywallFollowUpEmail::class);
});
