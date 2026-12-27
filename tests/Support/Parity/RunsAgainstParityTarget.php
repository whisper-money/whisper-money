<?php

namespace Tests\Support\Parity;

use Illuminate\Contracts\Auth\Authenticatable;
use Illuminate\Contracts\Http\Kernel as HttpKernel;
use Illuminate\Foundation\Testing\TestCase;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Route;
use Illuminate\Testing\TestResponse;
use Inertia\Inertia;
use InvalidArgumentException;
use Pest\Plugins\Tia\Enums\ReplayType;
use RuntimeException;
use Symfony\Component\HttpFoundation\Request as SymfonyRequest;
use Symfony\Component\HttpFoundation\Response;

/**
 * Lets the suite run against the Rust server (`PARITY_TARGET=rust`): HTTP test requests go to it
 * over the network and come back as the same `TestResponse`, `actingAs()` logs in on the Rust
 * side, and tests that can't run remotely are skipped. With `PARITY_TARGET=php` (the default)
 * every method here falls through to Laravel's, untouched.
 *
 * @mixin TestCase
 */
trait RunsAgainstParityTarget
{
    private ?RustClient $rustClient = null;

    private ?RustTestState $rustTestState = null;

    /**
     * The PHP session as it was after the last copy of Rust's: what the test changed in it since is
     * what goes to Rust.
     *
     * @var array<string, mixed>
     */
    private array $sessionFromRust = [];

    private ?PassportBearer $passportBearer = null;

    /**
     * Skips a test `parity/tests.json` doesn't call portable. Runs before the application boots,
     * so a skipped test costs no database work.
     */
    protected function skipWhenNotPortableToRust(): void
    {
        if (! ParityTarget::isRust() || ! property_exists(static::class, '__filename')) {
            return;
        }

        $reason = PortableTests::default()->skipReason($this->parityTestId());

        if ($reason !== null) {
            $this->skipAfterEachHooks();
            $this->markTestSkipped($reason);
        }
    }

    /**
     * Pest still runs a file's `afterEach` when `setUp` skips a test, and those hooks expect the
     * application (and whatever `beforeEach` made), neither of which a test skipped this early has.
     * Pest skips them for a test its TIA replay skipped: take the same path.
     */
    private function skipAfterEachHooks(): void
    {
        if (property_exists($this, '__replay')) {
            (fn () => $this->__replay = ReplayType::Skipped)->call($this);
        }
    }

    /**
     * Called by Laravel's `setUpTraits()`, after the database traits have prepared the database the
     * Rust server will read.
     */
    protected function setUpRunsAgainstParityTarget(): void
    {
        if (! ParityTarget::isRust()) {
            return;
        }

        $server = RustServer::for($this->rustServerEnvironment(...));

        $client = $this->rustClient = new RustClient($server->url);
        $client->startTest();
        $this->rustTestState = new RustTestState($client, $this->app);
        $this->routeInProcessRequestsToRust();

        if (property_exists(static::class, '__filename')) {
            $this->beforeApplicationDestroyed(fn () => ExercisedTestsLog::default()->append($this->parityTestId(), $client->exercisedRoutes()->routes()));
        }
    }

    /**
     * Sends what reaches the HTTP kernel to Rust too: Inertia's `reload()`, `reloadOnly()` and
     * `loadDeferredProps()` make their request through their own `MakesHttpRequests`, not the
     * test's `call()`, so they would otherwise ask PHP.
     */
    private function routeInProcessRequestsToRust(): void
    {
        $this->app->extend(HttpKernel::class, fn (HttpKernel $kernel): HttpKernel => new RustHttpKernel($kernel, $this->sendInProcessRequestToRust(...)));
    }

    /**
     * Sends a request made in process, outside the test's own `call()`, to Rust through it.
     */
    private function sendInProcessRequestToRust(Request $request): Response
    {
        return $this->call(
            $request->getMethod(), $request->getUri(), $request->request->all(), $request->cookies->all(),
            $request->files->all(), $request->server->all(), $request->getContent(),
        )->baseResponse;
    }

    /**
     * The test's ID in `parity/tests.json`, the JUnit reports and the rust-mode sidecar.
     */
    private function parityTestId(): string
    {
        return PortableTests::idFor(static::$__filename, $this->descriptionWithoutDatasetRow());
    }

    /**
     * Pest names a dataset row `<description> with <row>` at run time (`with dataset "name"`,
     * `with (1, 2)`), which isn't the JUnit form `TestIdentifier` strips: drop it, so every row
     * maps to the test's one ID.
     */
    private function descriptionWithoutDatasetRow(): string
    {
        $description = $this->getPrintableTestCaseMethodName();
        $row = ' with '.htmlspecialchars(html_entity_decode((string) $this->dataName()), ENT_NOQUOTES);

        return (string) $this->dataName() !== '' && str_ends_with($description, $row)
            ? substr($description, 0, -strlen($row))
            : $description;
    }

    /**
     * What the test changed that Rust carries over (clock, config, fakes, HTTP stubs), or `null`
     * against PHP.
     */
    protected function rustTestState(): ?RustTestState
    {
        return $this->rustTestState;
    }

    /**
     * Brings Rust up to date with the test (clock, config, fakes…) as before any request, and
     * returns the client the test talks to it with, or null against PHP. The browser driver calls
     * it for each request the browser sends, so `visit()` shares the test's server and session;
     * without `$syncState` for a request whose answer doesn't depend on that state (a static file).
     */
    public function prepareRustForBrowserRequest(bool $syncState = true): ?RustClient
    {
        if ($syncState) {
            $this->rustTestState?->beforeRequest();
            $this->forgetRustLoginAfterLogout();
        }

        return $this->rustClient;
    }

    /**
     * Brings the PHP session and guard up to date with the session Rust just handed the browser, as
     * after the test's own requests. The browser driver calls it.
     */
    public function followBrowserSession(): void
    {
        $this->mirrorRustSession();
    }

    /**
     * Mounts a page only a test needs, the Inertia component `testing/{$name}` behind a login at
     * `/testing/{$name}`, on whichever backend the test runs against.
     *
     * @param  array<string, mixed>  $props
     */
    public function mountTestingPage(string $name, array $props): void
    {
        Route::middleware(['web', 'auth'])->get("/testing/{$name}", fn () => Inertia::render("testing/{$name}", $props));

        $this->rustClient?->mountPage($name, $props);
    }

    /**
     * {@inheritDoc}
     */
    public function call($method, $uri, $parameters = [], $cookies = [], $files = [], $server = [], $content = null)
    {
        if ($this->rustClient === null) {
            return parent::call($method, $uri, $parameters, $cookies, $files, $server, $content);
        }

        $request = SymfonyRequest::create(
            $this->prepareUrlForRequest($uri), $method, $parameters, $cookies,
            array_merge($files, $this->extractFilesFromDataArray($parameters)),
            array_replace($this->serverVariables, $server), $content,
        );

        $passportHeader = ($this->passportBearer ??= new PassportBearer)->header();

        if ($passportHeader !== null && ! $request->headers->has('Authorization')) {
            $request->headers->set('Authorization', $passportHeader);
        }

        $this->rustTestState?->beforeRequest();
        $this->forgetRustLoginAfterLogout();
        $this->sendTestSessionToRust();

        $response = RustResponse::toTestResponse(
            $this->rustClient->send($request),
            $request,
            $this->rustClient->baseUrl(),
            (string) config('app.url'),
        );

        $this->mirrorRustSession();

        return $this->followRedirects ? $this->followRedirects($response) : $response;
    }

    /**
     * {@inheritDoc}
     */
    public function be(Authenticatable $user, $guard = null)
    {
        if ($this->rustClient !== null) {
            if ($guard !== null && $guard !== 'web') {
                throw new InvalidArgumentException("The Rust target logs in on the session guard only, not [{$guard}].");
            }

            $this->rustClient->loginAs((string) $user->getAuthIdentifier());
        }

        // The test itself may still read auth()->user(), so log in in process too.
        return parent::be($user, $guard);
    }

    /**
     * A test that logs out in process (`auth()->logout()`) after `actingAs()` sends its next
     * requests as a guest: the session cookie Rust gave the login is dropped with it.
     */
    private function forgetRustLoginAfterLogout(): void
    {
        $name = (string) config('session.cookie');
        $cookie = $this->rustClient?->cookies()->getCookieByName($name);

        if ($cookie === null || $this->app['auth']->guard('web')->hasUser()) {
            return;
        }

        $attributes = RustSession::attributes((string) $cookie->getValue(), $name, $this->app['encrypter']);

        if (RustSession::userId($attributes) !== null) {
            $this->rustClient->forgetCookie($name);
            $this->sessionFromRust = [];
        }
    }

    /**
     * Sends Rust the keys the test put in, changed in or took out of the PHP session since Rust
     * last answered (`withSession()`, `session([...])`, `session()->forget()`), each whole: the
     * PHP session holds Rust's, so the value replaces Rust's as it would in process. Laravel's own
     * keys (`_token`, `_flash`…) and what JSON can't carry stay in PHP.
     */
    private function sendTestSessionToRust(): void
    {
        $session = self::testSessionKeys($this->app['session.store']->all());
        $fromRust = self::testSessionKeys($this->sessionFromRust);

        $changed = array_filter($session, fn (mixed $value, string $key): bool => ! array_key_exists($key, $fromRust) || $fromRust[$key] !== $value, ARRAY_FILTER_USE_BOTH);
        $removed = array_map(fn (): null => null, array_diff_key($fromRust, $session));

        if ($changed !== [] || $removed !== []) {
            $this->rustClient?->putSession([...$removed, ...$changed]);
        }
    }

    /**
     * @param  array<string, mixed>  $session
     * @return array<string, mixed>
     */
    private static function testSessionKeys(array $session): array
    {
        return array_filter($session, fn (mixed $value, string $key): bool => ! str_starts_with($key, '_') && RustTestState::carriesJson($value), ARRAY_FILTER_USE_BOTH);
    }

    /**
     * Copies the session Rust keeps in its cookie into the PHP session store, which the session
     * assertions read.
     */
    private function mirrorRustSession(): void
    {
        $store = $this->app['session.store'];
        $name = (string) config('session.cookie');
        $cookie = $this->rustClient?->cookies()->getCookieByName($name);

        $store->flush();
        $this->sessionFromRust = [];

        if ($cookie === null) {
            return;
        }

        $attributes = RustSession::attributes((string) $cookie->getValue(), $name, $this->app['encrypter']);
        $store->put($attributes);
        $this->sessionFromRust = $store->all();
        $this->mirrorRustAuthentication(RustSession::userId($attributes));
    }

    /**
     * Logs the PHP guard in as the user Rust's session holds, or out when it holds none, so
     * `assertAuthenticated()`, `assertGuest()` and `auth()->user()` see what Rust did (a login, a
     * sign-up, a logout).
     */
    private function mirrorRustAuthentication(?string $userId): void
    {
        $guard = $this->app['auth']->guard('web');

        if ($userId !== null && (string) $guard->id() === $userId) {
            return;
        }

        $user = $userId === null ? null : $guard->getProvider()->retrieveById($userId);

        if ($user === null) {
            $guard->forgetUser();

            return;
        }

        $guard->setUser($user);
    }

    /**
     * How a server this process starts is configured: the database this test process uses, and the
     * PHP app's key, URL and session cookie, so cookies and redirects mean the same on both sides.
     *
     * @return array<string, string>
     */
    private function rustServerEnvironment(): array
    {
        $database = config('database.connections.'.config('database.default'));

        if (($database['driver'] ?? null) !== 'mysql') {
            throw new RuntimeException('The Rust target needs the MySQL test database: it has no SQLite driver.');
        }

        return [
            'APP_NAME' => (string) config('app.name'),
            'APP_ENV' => 'testing',
            'APP_KEY' => (string) config('app.key'),
            'APP_DEBUG' => 'true',
            'APP_URL' => (string) config('app.url'),
            'APP_BASE_PATH' => '..',
            'LOG_CHANNEL' => 'stderr',
            'LOG_LEVEL' => 'warn',
            'DB_HOST' => $database['host'] === 'localhost' ? '127.0.0.1' : (string) $database['host'],
            'DB_PORT' => (string) $database['port'],
            'DB_DATABASE' => (string) $database['database'],
            'DB_USERNAME' => (string) $database['username'],
            'DB_PASSWORD' => (string) $database['password'],
            'SESSION_DRIVER' => 'cookie',
            'SESSION_COOKIE' => (string) config('session.cookie'),
            // Laravel for Rust makes the cookie secure when `APP_URL` is `https`, PHP only when
            // told to: a secure cookie never comes back over the driver's plain HTTP.
            'SESSION_SECURE_COOKIE' => config('session.secure') ? 'true' : 'false',
            'CACHE_STORE' => 'memory',
            'QUEUE_CONNECTION' => 'sync',
            'MAIL_MAILER' => 'log',
            'BCRYPT_ROUNDS' => '4',
            'PASSPORT_PUBLIC_KEY' => (string) config('passport.public_key'),
            'INERTIA_SSR' => 'false',
        ];
    }
}
