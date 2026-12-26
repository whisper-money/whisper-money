<?php

use App\Jobs\GenerateHistoricalRealEstateBalancesJob;
use App\Models\Account;
use App\Models\User;
use GuzzleHttp\HandlerStack;
use GuzzleHttp\Promise\Create;
use GuzzleHttp\Psr7\Response as PsrResponse;
use Illuminate\Http\Client\Request;
use Illuminate\Mail\Mailable;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Bus;
use Illuminate\Support\Facades\Config;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Testing\Fakes\MailFake;
use PHPUnit\Framework\AssertionFailedError;
use Psr\Http\Message\RequestInterface;
use Tests\Support\Parity\Fakes\CapturedRecord;
use Tests\Support\Parity\Fakes\RemoteBusFake;
use Tests\Support\Parity\Fakes\RemoteEventFake;
use Tests\Support\Parity\Fakes\RemoteMailFake;
use Tests\Support\Parity\Fakes\RemoteNotificationFake;
use Tests\Support\Parity\Fakes\RemoteQueueFake;
use Tests\Support\Parity\Http\HttpStub;
use Tests\Support\Parity\Http\RemoteHttpFactory;
use Tests\Support\Parity\RustClient;
use Tests\Support\Parity\RustTestState;

const PARITY_HOOKS_URL = 'http://127.0.0.1:8766';

/**
 * A Rust server that answers each hook from `$routes` (`'GET /_test/captured/mail' => [...]`),
 * `{}` when a hook isn't listed, and the requests it was sent. A list of captured records comes
 * back as `/_test/captured/*` answers it, with nothing unrecognized.
 *
 * @param  array<string, mixed>  $routes  JSON-encodable bodies
 * @return array{RustClient, ArrayObject<int, RequestInterface>}
 */
function parityHookServer(array $routes = []): array
{
    $sent = new ArrayObject;
    $handler = HandlerStack::create(function (RequestInterface $request) use ($routes, $sent) {
        $sent[] = $request;
        $path = $request->getUri()->getPath();
        $body = $routes[$request->getMethod().' '.$path] ?? new stdClass;

        if (str_starts_with($path, '/_test/captured/') && is_array($body) && array_is_list($body)) {
            $body = ['records' => $body, 'unrecognized' => 0];
        }

        return Create::promiseFor(new PsrResponse(200, ['Content-Type' => 'application/json'], json_encode($body)));
    });

    return [new RustClient(PARITY_HOOKS_URL, $handler), $sent];
}

/**
 * The hooks the server was sent, as `METHOD /path` => decoded JSON body.
 *
 * @param  ArrayObject<int, RequestInterface>  $sent
 * @return list<array{string, mixed}>
 */
function parityHooksSent(ArrayObject $sent): array
{
    return array_map(fn (RequestInterface $request): array => [
        $request->getMethod().' '.$request->getUri()->getPath(),
        json_decode((string) $request->getBody(), true),
    ], $sent->getArrayCopy());
}

/**
 * @param  list<array<string, mixed>>  $mail
 */
function remoteMailFake(array $mail): void
{
    [$client] = parityHookServer(['GET /_test/captured/mail' => $mail]);

    (new RemoteMailFake($client, Mail::fake()))->replace(Mail::class);
}

function probeMail(array $overrides = []): array
{
    return [
        'class' => 'App\Mail\WelcomeMail',
        'to' => ['ada@example.com'],
        'cc' => [],
        'bcc' => [],
        'subject' => 'Welcome',
        'queue' => null,
        'payload' => ['name' => 'Ada'],
        ...$overrides,
    ];
}

describe('client', function () {
    it('calls each hook with its payload and reads its answer', function () {
        [$client, $sent] = parityHookServer([
            'POST /_test/config' => ['applied' => ['app.name'], 'ignored' => ['mail.from']],
            'GET /_test/captured/jobs' => [['class' => 'App\Jobs\SyncJob']],
            'GET /_test/http-requests' => [['method' => 'GET', 'url' => 'https://example.com', 'headers' => [], 'body' => '']],
        ]);

        $client->setClock('2030-01-02T03:04:05.000000+00:00');
        expect($client->setConfig(['app.name' => 'Parity', 'mail.from' => 'a@b.c']))->toBe(['applied' => ['app.name'], 'ignored' => ['mail.from']]);
        $client->fake(['mail', 'jobs']);
        expect($client->captured('jobs'))->toBe(['records' => [['class' => 'App\Jobs\SyncJob']], 'unrecognized' => 0]);
        $client->stubHttp([], preventStrayRequests: true);
        expect($client->httpRequests())->toHaveCount(1);

        expect(parityHooksSent($sent))->toBe([
            ['POST /_test/clock', ['now' => '2030-01-02T03:04:05.000000+00:00']],
            ['POST /_test/config', ['app.name' => 'Parity', 'mail.from' => 'a@b.c']],
            ['POST /_test/fake', ['kinds' => ['mail', 'jobs']]],
            ['GET /_test/captured/jobs', null],
            ['POST /_test/http-stubs', ['stubs' => [], 'prevent_stray_requests' => true]],
            ['GET /_test/http-requests', null],
        ]);
    });
});

describe('state', function () {
    beforeEach(function () {
        [$this->client, $this->sent] = parityHookServer(['POST /_test/config' => ['applied' => [], 'ignored' => ['services.stripe.key']]]);
        $this->state = new RustTestState($this->client, $this->app);
    });

    it('sends nothing when the test changed nothing', function () {
        $this->state->beforeRequest();

        expect(parityHooksSent($this->sent))->toBe([]);
    });

    it('stops the clock where the test travelled to, once, and lets it run when it travels back', function () {
        $this->travelTo(Carbon::parse('2030-01-02 03:04:05.123456', 'Europe/Madrid'));
        $this->state->beforeRequest();
        $this->state->beforeRequest();
        $this->travelBack();
        $this->state->beforeRequest();

        expect(parityHooksSent($this->sent))->toBe([
            ['POST /_test/clock', ['now' => '2030-01-02T02:04:05.123456+00:00']],
            ['POST /_test/clock', ['now' => null]],
        ]);
    });

    it('follows Carbon::setTestNow too', function () {
        Carbon::setTestNow('2031-05-06 07:08:09');
        $this->state->beforeRequest();

        expect(parityHooksSent($this->sent))->toBe([['POST /_test/clock', ['now' => '2031-05-06T07:08:09.000000+00:00']]]);
    });

    it('sends the config keys the test changed since the last request, and records the ones Rust ignores', function () {
        config(['app.name' => 'Parity', 'services.stripe.key' => 'sk_test']);
        $this->state->beforeRequest();
        Config::set('app.name', 'Parity again');
        $this->state->beforeRequest();
        $this->state->beforeRequest();

        expect(parityHooksSent($this->sent))->toBe([
            ['POST /_test/config', ['app.name' => 'Parity', 'services.stripe.key' => 'sk_test']],
            ['POST /_test/config', ['app.name' => 'Parity again']],
        ])->and($this->state->ignoredConfigKeys())->toBe(['services.stripe.key']);
    });

    it('keeps values JSON cannot carry in PHP', function () {
        config(['app.callback' => fn () => true, 'app.name' => 'Parity']);
        $this->state->beforeRequest();

        expect(parityHooksSent($this->sent))->toBe([['POST /_test/config', ['app.name' => 'Parity']]]);
    });

    it('has Rust record what the faked facades would send, and swaps in remote fakes', function () {
        Mail::fake();
        Notification::fake();
        Queue::fake();
        Bus::fake();
        Event::fake();

        $this->state->beforeRequest();
        $this->state->beforeRequest();

        expect(parityHooksSent($this->sent))->toBe([['POST /_test/fake', ['kinds' => ['mail', 'notifications', 'jobs', 'events']]]])
            ->and(Mail::getFacadeRoot())->toBeInstanceOf(RemoteMailFake::class)
            ->and(app('mail.manager'))->toBeInstanceOf(MailFake::class);
    });

    it('programs the HTTP stubs the test registered, again only when they change', function () {
        Http::fake(['api.example.com/*' => Http::response(['ok' => true], 201)]);
        $this->state->beforeRequest();
        $this->state->beforeRequest();
        Http::fake(['*' => 500]);
        $this->state->beforeRequest();

        $stubs = array_values(array_filter(parityHooksSent($this->sent), fn (array $hook): bool => $hook[0] === 'POST /_test/http-stubs'));

        expect(Http::getFacadeRoot())->toBeInstanceOf(RemoteHttpFactory::class)
            ->and($stubs)->toHaveCount(2)
            ->and($stubs[1][1]['prevent_stray_requests'])->toBeFalse()
            ->and($stubs[1][1]['stubs'])->toBe([
                ['url' => 'api.example.com/*', 'responses' => [['status' => 201, 'body' => '{"ok":true}', 'headers' => ['Content-Type' => 'application/json']]]],
                ['url' => '*', 'responses' => [['status' => 500]]],
            ]);
    });

    it('lets Rust refuse stray requests when the test does', function () {
        Http::preventStrayRequests();
        $this->state->beforeRequest();

        expect(parityHooksSent($this->sent))->toBe([['POST /_test/http-stubs', ['stubs' => [], 'prevent_stray_requests' => true]]]);
    });
});

describe('http stubs', function () {
    it('translates the responses a test can stub', function (mixed $stub, array $expected) {
        // Pest hands a closure over as is: the lazy ones build the stub.
        $stub = $stub instanceof Closure ? $stub() : $stub;

        expect(HttpStub::translate('example.com/*', $stub))->toBe(['url' => 'example.com/*', ...$expected]);
    })->with([
        'a status' => [404, ['responses' => [['status' => 404]]]],
        'a body' => ['pong', ['responses' => [['body' => 'pong']]]],
        'an array' => [['a' => 1], ['responses' => [['body' => '{"a":1}', 'headers' => ['Content-Type' => 'application/json']]]]],
        'a response' => [fn () => Http::response('x', 202, ['X-Id' => '7']), ['responses' => [['status' => 202, 'body' => 'x', 'headers' => ['X-Id' => '7']]]]],
        'a failed connection' => [fn () => Http::failedConnection(), ['responses' => [['connection_failed' => true]]]],
        'a sequence' => [fn () => Http::sequence()->push('a')->pushStatus(503)->whenEmpty(Http::response('done')), ['responses' => [
            ['status' => 200, 'body' => 'a'],
            ['status' => 503, 'body' => ''],
        ], 'sequence' => true, 'when_empty' => ['status' => 200, 'body' => 'done']]],
    ]);

    it('leaves out a stub that builds its response from the request', function () {
        expect(HttpStub::translate('*', fn (Request $request) => Http::response($request->url())))->toBeNull()
            ->and(HttpStub::translate('*', Http::sequence()->pushResponse(fn () => 'x')))->toBeNull();
    });

    it('lists the stubs Rust could not have', function () {
        [$client] = parityHookServer();
        $state = new RustTestState($client, $this->app);

        Http::fake(['dynamic.example.com/*' => fn (Request $request) => Http::response($request->url()), 'static.example.com/*' => 'ok']);
        $state->beforeRequest();

        expect(Http::getFacadeRoot()->unsupportedStubs())->toBe(['dynamic.example.com/*']);
    });

    it('asserts on the requests both PHP and Rust sent', function () {
        [$client] = parityHookServer(['GET /_test/http-requests' => [
            ['method' => 'POST', 'url' => 'https://api.example.com/users', 'headers' => ['Content-Type' => 'application/json'], 'body' => '{"name":"Ada"}'],
        ]]);
        new RustTestState($client, $this->app);

        Http::fake();
        Http::get('https://php.example.com');
        Http::getFacadeRoot()->syncStubs();

        Http::assertSentCount(2);
        Http::assertSent(fn (Request $request) => $request->url() === 'https://api.example.com/users' && $request['name'] === 'Ada');
        Http::assertSentInOrder(['https://php.example.com', 'https://api.example.com/users']);
        Http::assertNotSent(fn (Request $request) => $request->method() === 'DELETE');
    });
});

describe('remote fakes', function () {
    it('asserts on what Rust sent, by PHP class', function () {
        remoteMailFake([probeMail(), probeMail(['class' => 'App\Mail\ReceiptMail', 'queue' => 'default'])]);

        Mail::assertSent('App\Mail\WelcomeMail');
        Mail::assertSent('App\Mail\WelcomeMail', 1);
        Mail::assertSent('App\Mail\WelcomeMail', 'ada@example.com');
        Mail::assertSent('App\Mail\WelcomeMail', fn ($mail) => $mail->hasTo('ada@example.com') && $mail->name === 'Ada' && $mail->subject === 'Welcome');
        Mail::assertNotSent('App\Mail\ReceiptMail');
        Mail::assertQueued('App\Mail\ReceiptMail');
        Mail::assertSentCount(1);
        Mail::assertOutgoingCount(2);
    });

    it('tells a queued mail from a sent one', function () {
        remoteMailFake([probeMail(['queue' => 'default'])]);

        Mail::assertNothingQueued();
    })->throws(AssertionFailedError::class, 'The unexpected mailables were queued (1).');

    it('fails when Rust did not send it', function () {
        remoteMailFake([probeMail()]);

        Mail::assertSent('App\Mail\WelcomeMail', fn ($mail) => $mail->hasTo('grace@example.com'));
    })->throws(AssertionFailedError::class, 'The expected [App\Mail\WelcomeMail] was not sent.');

    it('counts what Rust sent', function () {
        remoteMailFake([probeMail(), probeMail()]);

        Mail::assertSentTimes('App\Mail\WelcomeMail', 1);
    })->throws(AssertionFailedError::class, 'The expected [App\Mail\WelcomeMail] was sent 2 times instead of 1 time.');

    it('fails a callback that needs the PHP object', function () {
        remoteMailFake([probeMail()]);

        Mail::assertSent('App\Mail\WelcomeMail', fn (Mailable $mail) => true);
    })->throws(AssertionFailedError::class, 'The assertion callback needs the PHP object');

    it('fails the assertions it does not implement instead of passing them', function () {
        [$client] = parityHookServer();
        (new RemoteBusFake($client, Bus::fake()))->replace(Bus::class);

        Bus::assertNothingChained();
    })->throws(AssertionFailedError::class, 'BusFake::assertNothingChained() is not supported against the Rust target.');

    it('fails every assertion while Rust recorded something it cannot name', function () {
        [$client] = parityHookServer(['GET /_test/captured/mail' => ['records' => [], 'unrecognized' => 2]]);
        (new RemoteMailFake($client, Mail::fake()))->replace(Mail::class);

        Mail::assertNothingSent();
    })->throws(AssertionFailedError::class, 'Rust recorded 2 mail of a type not mapped to a PHP class');

    it('fails the methods reading the PHP fake, which never saw what Rust sent', function () {
        remoteMailFake([probeMail()]);

        Mail::sent('App\Mail\WelcomeMail');
    })->throws(AssertionFailedError::class, 'MailFake::sent() is not supported against the Rust target.');

    it('fails an assertion on an interface, which Rust never records', function () {
        remoteMailFake([probeMail()]);

        Mail::assertNotSent(Illuminate\Contracts\Mail\Mailable::class);
    })->throws(AssertionFailedError::class, 'Rust records the concrete class it ports');

    it('fails for a notifiable it cannot recognise', function () {
        [$client] = parityHookServer(['GET /_test/captured/notifications' => []]);
        (new RemoteNotificationFake($client, Notification::fake()))->replace(Notification::class);

        Notification::assertNotSentTo(new stdClass, 'App\Notifications\Welcome');
    })->throws(AssertionFailedError::class, 'recognises a notifiable by its mail address');

    it('matches a notifiable by its mail address', function () {
        [$client] = parityHookServer(['GET /_test/captured/notifications' => [
            ['class' => 'App\Notifications\Welcome', 'to' => ['ada@example.com'], 'channels' => ['mail'], 'queued' => false, 'payload' => []],
        ]]);
        (new RemoteNotificationFake($client, Notification::fake()))->replace(Notification::class);
        $ada = User::factory()->make(['email' => 'ada@example.com']);
        $grace = User::factory()->make(['email' => 'grace@example.com']);

        Notification::assertSentTo($ada, 'App\Notifications\Welcome', fn ($notification, array $channels, $notifiable) => $channels === ['mail'] && $notifiable === $ada);
        Notification::assertSentToTimes($ada, 'App\Notifications\Welcome', 1);
        Notification::assertNotSentTo($grace, 'App\Notifications\Welcome');
        Notification::assertNothingSentTo($grace);
        Notification::assertCount(1);
    });

    it('asserts on the jobs and events Rust dispatched', function () {
        [$client] = parityHookServer([
            'GET /_test/captured/jobs' => [['class' => 'App\Jobs\SyncJob', 'connection' => 'sync', 'queue' => 'banking', 'payload' => ['id' => 7]]],
            'GET /_test/captured/events' => [['class' => 'App\Events\Synced', 'payload' => ['id' => 7]]],
        ]);
        (new RemoteQueueFake($client, Queue::fake()))->replace(Queue::class);
        (new RemoteBusFake($client, Bus::fake()))->replace(Bus::class);
        (new RemoteEventFake($client, Event::fake()))->replace(Event::class);

        Queue::assertPushed('App\Jobs\SyncJob', fn ($job, $queue) => $job->id === 7 && $queue === 'banking');
        Queue::assertPushedOn('banking', 'App\Jobs\SyncJob');
        Queue::assertNotPushed('App\Jobs\OtherJob');
        Queue::assertCount(1);
        Bus::assertDispatched('App\Jobs\SyncJob');
        Bus::assertDispatchedTimes('App\Jobs\SyncJob', 1);
        Event::assertDispatched('App\Events\Synced', fn ($event) => $event->id === 7);
        Event::assertNotDispatched('App\Events\Failed');
    });

    it('fails when Rust pushed nothing on that queue', function () {
        [$client] = parityHookServer(['GET /_test/captured/jobs' => [['class' => 'App\Jobs\SyncJob', 'connection' => 'sync', 'queue' => 'default', 'payload' => []]]]);
        (new RemoteQueueFake($client, Queue::fake()))->replace(Queue::class);

        Queue::assertPushedOn('banking', 'App\Jobs\SyncJob');
    })->throws(AssertionFailedError::class, 'The expected [App\Jobs\SyncJob] was not pushed on queue [banking].');
});

describe('captured record', function () {
    it('reads the payload, then the record', function () {
        $record = new CapturedRecord(probeMail(['payload' => ['subject' => 'From payload']]));

        expect($record->subject)->toBe('From payload')
            ->and($record->class)->toBe('App\Mail\WelcomeMail')
            ->and($record->missing)->toBeNull()
            ->and(isset($record->to))->toBeTrue();
    });

    it('reads a property as the PHP class declares it, whichever way Rust names it', function () {
        $account = Account::factory()->create();
        $record = new CapturedRecord(['class' => GenerateHistoricalRealEstateBalancesJob::class, 'payload' => [
            'account' => $account->getAttributes(),
            'purchase_price' => 10000000,
            'purchase_date' => '2020-06-15',
        ]]);

        expect($record->account->is($account))->toBeTrue()
            ->and($record->account->is(Account::factory()->create()))->toBeFalse()
            ->and($record->purchasePrice)->toBe(10000000)
            ->and($record->purchaseDate->toDateString())->toBe('2020-06-15');
    });

    it('reads recipients as Laravel mail assertions do', function () {
        $record = new CapturedRecord(probeMail(['to' => ['ada@example.com', 'grace@example.com']]));

        expect($record->hasTo('ada@example.com'))->toBeTrue()
            ->and($record->hasTo(['ada@example.com' => 'Ada']))->toBeTrue()
            ->and($record->hasTo((object) ['email' => 'grace@example.com']))->toBeTrue()
            ->and($record->hasTo(['ada@example.com', 'linus@example.com']))->toBeFalse()
            ->and($record->hasCc('ada@example.com'))->toBeFalse();
    });
});
