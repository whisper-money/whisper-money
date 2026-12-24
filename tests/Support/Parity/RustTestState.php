<?php

namespace Tests\Support\Parity;

use Illuminate\Cache\RateLimiter;
use Illuminate\Contracts\Foundation\Application;
use Illuminate\Support\Carbon;
use Illuminate\Support\Facades\Bus;
use Illuminate\Support\Facades\Event;
use Illuminate\Support\Facades\Facade;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Mail;
use Illuminate\Support\Facades\Notification;
use Illuminate\Support\Facades\Queue;
use Illuminate\Support\Facades\RateLimiter as RateLimiterFacade;
use Illuminate\Support\Testing\Fakes\BusFake;
use Illuminate\Support\Testing\Fakes\EventFake;
use Illuminate\Support\Testing\Fakes\MailFake;
use Illuminate\Support\Testing\Fakes\NotificationFake;
use Illuminate\Support\Testing\Fakes\QueueFake;
use Tests\Support\Parity\Fakes\RemoteBusFake;
use Tests\Support\Parity\Fakes\RemoteEventFake;
use Tests\Support\Parity\Fakes\RemoteFake;
use Tests\Support\Parity\Fakes\RemoteMailFake;
use Tests\Support\Parity\Fakes\RemoteNotificationFake;
use Tests\Support\Parity\Fakes\RemoteQueueFake;
use Tests\Support\Parity\Http\RemoteHttpFactory;

/**
 * Carries what a test changed in PHP over to the Rust server, right before each of its requests:
 * the time it travelled to, the config it set, the fakes it turned on and the HTTP stubs it
 * registered. Catching up then, instead of hooking every way a test can make the change
 * (`travelTo()`, `Carbon::setTestNow()`, `config([...])`, `Config::set()`…), covers them all.
 */
final class RustTestState
{
    /**
     * The Laravel fakes the Rust server can stand in for, by facade: the PHP fake that facade's
     * `fake()` installs, and the remote fake that replaces it.
     *
     * @var array<class-string<Facade>, array{class-string, class-string<RemoteFake>}>
     */
    private const array FAKES = [
        Mail::class => [MailFake::class, RemoteMailFake::class],
        Notification::class => [NotificationFake::class, RemoteNotificationFake::class],
        Queue::class => [QueueFake::class, RemoteQueueFake::class],
        Bus::class => [BusFake::class, RemoteBusFake::class],
        Event::class => [EventFake::class, RemoteEventFake::class],
    ];

    /**
     * The time Rust's clock is stopped at, or `null` while it runs.
     */
    private ?string $clock = null;

    /**
     * The config as Rust last heard of it, to send only what changed.
     *
     * @var array<array-key, mixed>
     */
    private array $config;

    /**
     * The config, flat, as Rust last heard of it.
     *
     * @var array<string, mixed>
     */
    private array $flatConfig;

    /**
     * @var list<string>
     */
    private array $ignoredConfigKeys = [];

    private readonly RemoteHttpFactory $http;

    private readonly RecordingRateLimiter $rateLimiter;

    /**
     * Starts from the config the application booted with, which Rust's own config stands for.
     */
    public function __construct(private readonly RustClient $client, Application $app)
    {
        $this->config = $app['config']->all();
        $this->flatConfig = self::flatten($this->config);

        $this->http = new RemoteHttpFactory($app['events']);
        $this->http->sendTo($client);
        Http::swap($this->http);

        $app->extend(RateLimiter::class, fn (RateLimiter $limiter): RecordingRateLimiter => RecordingRateLimiter::replacing($limiter));
        RateLimiterFacade::clearResolvedInstance(RateLimiter::class);
        $this->rateLimiter = $app->make(RateLimiter::class);
    }

    public function beforeRequest(): void
    {
        $this->syncClock();
        $this->syncConfig();
        $this->syncRateLimits();
        $this->syncFakes();
        $this->http->syncStubs();
    }

    /**
     * The config keys the test set that the Rust server doesn't read, and so ignored.
     *
     * @return list<string>
     */
    public function ignoredConfigKeys(): array
    {
        return $this->ignoredConfigKeys;
    }

    private function syncClock(): void
    {
        $now = Carbon::hasTestNow() ? Carbon::now()->utc()->format('Y-m-d\TH:i:s.uP') : null;

        if ($now !== $this->clock) {
            $this->client->setClock($now);
            $this->clock = $now;
        }
    }

    /**
     * Sends the counters of the keys a test counted or cleared in PHP's rate limiter
     * (`RateLimiter::hit()`, `increment()`, `clear()`…) since the last request.
     */
    private function syncRateLimits(): void
    {
        $limits = $this->rateLimiter->takeCounters();

        if ($limits !== []) {
            $this->client->setRateLimits($limits);
        }
    }

    /**
     * Sends the keys whose value changed since the last request, a key set back included. Values
     * JSON can't carry (objects, closures) stay in PHP.
     */
    private function syncConfig(): void
    {
        $config = config()->all();

        if ($config === $this->config) {
            return;
        }

        $flat = self::flatten($config);
        $changed = array_filter(
            $flat,
            fn (mixed $value, string $key): bool => ! array_key_exists($key, $this->flatConfig) || $this->flatConfig[$key] !== $value,
            ARRAY_FILTER_USE_BOTH,
        );

        $this->config = $config;
        $this->flatConfig = $flat;

        if ($changed === []) {
            return;
        }

        $ignored = $this->client->setConfig($changed)['ignored'];
        $this->ignoredConfigKeys = array_values(array_unique([...$this->ignoredConfigKeys, ...$ignored]));
    }

    /**
     * Swaps the PHP fakes a test turned on since the last request for remote ones, and has Rust
     * record the same kinds.
     */
    private function syncFakes(): void
    {
        $kinds = [];

        foreach (self::FAKES as $facade => [$phpFake, $remoteFake]) {
            $root = $facade::getFacadeRoot();

            if ($root instanceof $phpFake) {
                (new $remoteFake($this->client, $root))->replace($facade);
                $kinds[] = $remoteFake::kind();
            }
        }

        if ($kinds !== []) {
            $this->client->fake(array_values(array_unique($kinds)));
        }
    }

    /**
     * Dot-notation keys to the values JSON can carry. A non-empty list is one value under its own
     * key, as the Rust code reads it: dotted into `.0`, `.1`, a list that only got shorter, such as
     * `[2, 3]` set to `[2]`, would change no key at all.
     *
     * @param  array<array-key, mixed>  $config
     * @return array<string, mixed>
     */
    private static function flatten(array $config, string $prefix = ''): array
    {
        $flat = [];

        foreach ($config as $key => $value) {
            if (is_array($value) && $value !== [] && ! array_is_list($value)) {
                $flat = [...$flat, ...self::flatten($value, $prefix.$key.'.')];
            } elseif (self::carriesJson($value)) {
                $flat[$prefix.$key] = $value;
            }
        }

        return $flat;
    }

    /**
     * Whether JSON carries the value as PHP holds it: no object, at any depth.
     */
    public static function carriesJson(mixed $value): bool
    {
        if (is_array($value)) {
            return array_all($value, fn (mixed $item): bool => self::carriesJson($item));
        }

        return ! is_object($value);
    }
}
