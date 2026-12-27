<?php

use App\Models\User;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Queue;
use Inertia\Testing\AssertableInertia as Assert;
use Tests\Support\Parity\ParityTarget;

/*
|--------------------------------------------------------------------------
| The remote driver's hooks, end to end
|--------------------------------------------------------------------------
|
| Run against the Rust server (`composer test:rust -- tests/Feature/Parity/RustHooksTest.php`):
| they check that what a test changes in PHP (the clock, config, fakes, HTTP stubs) reaches Rust,
| through `/_test/probe`, which sends one of everything the hooks record. Against PHP they are
| skipped: PHP has no `/_test/*` routes.
|
*/

const PROBE = 'Tests\Support\Parity\Probe\\';

beforeEach(function () {
    if (! ParityTarget::isRust()) {
        $this->markTestSkipped('Checks the Rust test hooks: run it with PARITY_TARGET=rust.');
    }
});

it('stops the Rust clock where the test travelled to', function () {
    $this->travelTo(now()->setDate(2030, 1, 2)->setTime(3, 4, 5));

    $this->getJson('/_test/health')->assertJsonPath('now', '2030-01-02T03:04:05.000000+00:00');
});

it('starts the next test with the clock running', function () {
    expect($this->getJson('/_test/health')->json('now'))->toStartWith(now()->format('Y-m-d'));
});

it('overrides the config Rust reads and records the keys it ignores', function () {
    config(['app.name' => 'Parity', 'services.stripe.key' => 'sk_test']);

    $this->get('/privacy')->assertInertia(fn (Assert $page) => $page->where('name', 'Parity'));

    expect($this->rustTestState()->ignoredConfigKeys())->toContain('services.stripe.key');
});

it('asserts the fakes on what Rust sent', function () {
    Mail::fake();
    Notification::fake();
    Queue::fake();
    Event::fake();
    $user = User::factory()->create();

    $this->actingAs($user)->postJson('/_test/probe')->assertOk();

    Mail::assertSent(PROBE.'ProbeMail', fn ($mail) => $mail->hasTo('probe@example.com') && $mail->number === 42);
    Notification::assertSentTo($user, PROBE.'ProbeNotification');
    Queue::assertPushed(PROBE.'ProbeJob', fn ($job) => $job->number === 42);
    Event::assertDispatched(PROBE.'ProbeEvent');
    Mail::assertNotSent(PROBE.'OtherMail');
});

it('starts the next test with the fakes off', function () {
    $this->getJson('/_test/captured/mail')->assertConflict();
});

it('answers Rust outbound HTTP with the test stubs', function () {
    Http::fake(['api.example.com/*' => Http::response('stubbed', 201)]);

    $this->postJson('/_test/probe', ['url' => 'https://api.example.com/users'])
        ->assertJsonPath('outbound', ['status' => 201, 'body' => 'stubbed']);

    Http::assertSent(fn (Request $request) => $request->url() === 'https://api.example.com/users');
});

it('refuses stray outbound HTTP as the suite does in PHP', function () {
    $this->postJson('/_test/probe', ['url' => 'https://unstubbed.example.com'])->assertServerError();
});
