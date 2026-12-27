<?php

use GuzzleHttp\Handler\MockHandler;
use GuzzleHttp\HandlerStack;
use GuzzleHttp\Middleware;
use GuzzleHttp\Psr7\Response as PsrResponse;
use Illuminate\Cookie\CookieValuePrefix;
use Illuminate\Encryption\Encrypter;
use Illuminate\Http\UploadedFile;
use Illuminate\Support\Facades\File;
use Illuminate\Support\ViewErrorBag;
use Illuminate\Testing\TestResponse;
use Inertia\Testing\AssertableInertia as Assert;
use Pest\Plugins\Tia\Enums\ReplayType;
use PHPUnit\Framework\AssertionFailedError;
use Psr\Http\Message\RequestInterface;
use Symfony\Component\HttpFoundation\Request as SymfonyRequest;
use Tests\Support\Parity\ExercisedRoutes;
use Tests\Support\Parity\ExercisedTestsLog;
use Tests\Support\Parity\ParityTarget;
use Tests\Support\Parity\PortableTests;
use Tests\Support\Parity\RustClient;
use Tests\Support\Parity\RustResponse;
use Tests\Support\Parity\RustSession;
use Tests\TestCase;

const RUST_DRIVER_URL = 'http://127.0.0.1:8765';

/**
 * A client whose server answers with `$responses` in order, and the requests it was sent.
 *
 * @param  list<PsrResponse>  $responses
 * @return array{RustClient, ArrayObject<int, RequestInterface>}
 */
function rustDriverClient(array $responses): array
{
    $sent = new ArrayObject;
    $handler = HandlerStack::create(new MockHandler($responses));
    $handler->push(Middleware::mapRequest(function (RequestInterface $request) use ($sent): RequestInterface {
        $sent[] = $request;

        return $request;
    }));

    return [new RustClient(RUST_DRIVER_URL, $handler), $sent];
}

function rustDriverResponse(PsrResponse $response, string $uri = '/'): TestResponse
{
    return RustResponse::toTestResponse($response, SymfonyRequest::create($uri), RUST_DRIVER_URL, (string) config('app.url'));
}

/**
 * The session cookie as the Rust server writes it: JSON encrypted with the app key behind the
 * cookie name's HMAC prefix.
 *
 * @param  array<string, mixed>  $data
 */
function rustSessionCookie(Encrypter $encrypter, string $name, array $data): string
{
    $payload = json_encode(['id' => 'abc', 'data' => $data, 'expires' => 4102444800]);

    return rawurlencode($encrypter->encryptString(CookieValuePrefix::create($name, $encrypter->getKey()).$payload));
}

describe('target', function () {
    afterEach(function () {
        putenv('PARITY_TARGET');
        unset($_SERVER['PARITY_TARGET'], $_ENV['PARITY_TARGET']);
    });

    it('runs against PHP unless told otherwise', function () {
        expect(ParityTarget::current())->toBe(ParityTarget::Php)
            ->and(ParityTarget::isRust())->toBeFalse();
    });

    it('runs against Rust with PARITY_TARGET=rust', function () {
        $_SERVER['PARITY_TARGET'] = 'Rust';

        expect(ParityTarget::current())->toBe(ParityTarget::Rust);
    });

    it('refuses a target it does not know', function () {
        $_SERVER['PARITY_TARGET'] = 'go';

        ParityTarget::current();
    })->throws(InvalidArgumentException::class, 'PARITY_TARGET must be php or rust, not [go].');
});

describe('skipping', function () {
    beforeEach(function () {
        $this->tests = new PortableTests([
            'tests/Feature/AccountsTest.php::it lists accounts' => ['class' => 'portable', 'reasons' => ['needs-hook:clock']],
            'tests/Unit/MoneyTest.php::it formats' => ['class' => 'in-process', 'reasons' => ['unit suite', 'mocks a class']],
        ]);
    });

    it('runs portable tests, needs-hook reasons included', function () {
        expect($this->tests->skipReason('tests/Feature/AccountsTest.php::it lists accounts'))->toBeNull();
    });

    it('skips in-process tests and says why', function () {
        expect($this->tests->skipReason('tests/Unit/MoneyTest.php::it formats'))
            ->toBe("In-process test, it can't run against the Rust target (unit suite, mocks a class).");
    });

    it('skips tests the classification does not know yet', function () {
        expect($this->tests->skipReason('tests/Feature/NewTest.php::it is new'))
            ->toContain('run `php artisan parity:classify`');
    });

    it('names a running test the way parity/tests.json does', function () {
        expect(PortableTests::idFor(base_path('tests/Feature/AccountsTest.php'), '`accounts` → `index` → it lists accounts with data set "(1)"'))
            ->toBe('tests/Feature/AccountsTest.php::accounts > index > it lists accounts');
    });

    it('names every dataset row of a running test by the test alone', function (int $row) {
        expect(Closure::bind(fn (): string => $this->parityTestId(), $this, TestCase::class)())
            ->toBe('tests/Feature/Parity/RemoteDriverTest.php::skipping > it names every dataset row of a running test by the test alone');
    })->with([
        'a named row' => [1],
        'a row with "quotes" & an ampersand' => [2],
    ]);

    it('can still keep Pest from running afterEach hooks for a test skipped before boot', function () {
        // Canary for a Pest upgrade: RunsAgainstParityTarget sets this private property.
        expect(property_exists($this, '__replay'))->toBeTrue()
            ->and(enum_exists(ReplayType::class))->toBeTrue();
    });

    it('reads the committed classification', function () {
        expect(PortableTests::default()->skipReason('tests/Feature/PublicPagesTest.php::it shows the privacy policy to a guest'))
            ->toBeNull();
    });
});

describe('client', function () {
    it('keeps the session cookie the server sets for the next requests', function () {
        [$client, $sent] = rustDriverClient([
            new PsrResponse(200, ['Set-Cookie' => 'whisper_money_session=first; Path=/']),
            new PsrResponse(200),
        ]);

        $client->send(SymfonyRequest::create('http://localhost/privacy'));
        $client->send(SymfonyRequest::create('http://localhost/terms'));

        expect($sent[0]->getHeaderLine('Cookie'))->toBe('')
            ->and($sent[1]->getHeaderLine('Cookie'))->toBe('whisper_money_session=first');
    });

    it('starts every test with an empty jar and a reset server', function () {
        [$client, $sent] = rustDriverClient([
            new PsrResponse(200, ['Set-Cookie' => 'whisper_money_session=old; Path=/']),
            new PsrResponse(200, [], '{"now":"2030-01-01T00:00:00.000000+00:00"}'),
            new PsrResponse(200),
        ]);

        $client->send(SymfonyRequest::create('http://localhost/privacy'));
        $client->startTest();
        $client->send(SymfonyRequest::create('http://localhost/privacy'));

        expect((string) $sent[1]->getUri())->toBe(RUST_DRIVER_URL.'/_test/reset')
            ->and($sent[1]->getMethod())->toBe('POST')
            ->and($sent[2]->getHeaderLine('Cookie'))->toBe('');
    });

    it('logs in through the login-as hook and keeps its session', function () {
        [$client, $sent] = rustDriverClient([
            new PsrResponse(200, ['Set-Cookie' => 'whisper_money_session=logged-in; Path=/'], '{"user_id":"u-1"}'),
            new PsrResponse(200),
        ]);

        $client->loginAs('u-1');
        $client->send(SymfonyRequest::create('http://localhost/dashboard'));

        expect($sent[0]->getMethod())->toBe('POST')
            ->and((string) $sent[0]->getUri())->toBe(RUST_DRIVER_URL.'/_test/login-as')
            ->and(json_decode((string) $sent[0]->getBody(), true))->toBe(['user_id' => 'u-1'])
            ->and($sent[1]->getHeaderLine('Cookie'))->toBe('whisper_money_session=logged-in');
    });

    it('forgets a cookie so the next request goes without it', function () {
        [$client, $sent] = rustDriverClient([
            new PsrResponse(200, ['Set-Cookie' => 'whisper_money_session=logged-in; Path=/'], '{"user_id":"u-1"}'),
            new PsrResponse(200),
        ]);

        $client->loginAs('u-1');
        $client->forgetCookie('whisper_money_session');
        $client->send(SymfonyRequest::create('http://localhost/accounts'));

        expect($sent[1]->getHeaderLine('Cookie'))->toBe('');
    });

    it('fails loudly when a hook does', function () {
        [$client] = rustDriverClient([new PsrResponse(404, [], '{"message":"No user with ID u-1."}')]);

        $client->loginAs('u-1');
    })->throws(RuntimeException::class, 'The Rust test hook /_test/login-as answered 404: {"message":"No user with ID u-1."}');

    it('forwards the method, path, query and headers, and skips the CSRF check', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('http://localhost/accounts?page=2', 'GET', server: [
            'HTTP_X_INERTIA' => 'true',
            'HTTP_ACCEPT' => 'text/html',
        ]));

        expect($sent[0]->getMethod())->toBe('GET')
            ->and((string) $sent[0]->getUri())->toBe(RUST_DRIVER_URL.'/accounts?page=2')
            ->and($sent[0]->getHeaderLine('X-Inertia'))->toBe('true')
            ->and($sent[0]->getHeaderLine('Sec-Fetch-Site'))->toBe('same-origin')
            ->and($sent[0]->getHeaderLine('Host'))->toBe('127.0.0.1:8765');
    });

    it('names the client a test says it is, and only then', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200), new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('http://localhost/accounts', server: ['REMOTE_ADDR' => '203.0.113.9']));
        $client->send(SymfonyRequest::create('http://localhost/accounts'));

        expect($sent[0]->getHeaderLine('X-Forwarded-For'))->toBe('203.0.113.9')
            ->and($sent[1]->hasHeader('X-Forwarded-For'))->toBeFalse();
    });

    it('keeps the scheme and host a signed URL was signed for', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('https://localhost/verify-email/u-1/abc?expires=1&signature=xyz'));

        expect((string) $sent[0]->getUri())->toBe(RUST_DRIVER_URL.'/verify-email/u-1/abc?expires=1&signature=xyz')
            ->and($sent[0]->getHeaderLine('Host'))->toBe('localhost')
            ->and($sent[0]->getHeaderLine('X-Forwarded-Proto'))->toBe('https');
    });

    it('moves a Referer on the app to the server, so Rust goes back to it', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200), new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('http://localhost/forgot-password', 'POST', server: [
            'HTTP_REFERER' => 'http://localhost/forgot-password?step=1',
        ]));
        $client->send(SymfonyRequest::create('http://localhost/forgot-password', 'POST', server: [
            'HTTP_REFERER' => 'https://example.com/page',
        ]));

        expect($sent[0]->getHeaderLine('Referer'))->toBe(RUST_DRIVER_URL.'/forgot-password?step=1')
            ->and($sent[1]->getHeaderLine('Referer'))->toBe('https://example.com/page');
    });

    it('sends a JSON body as it is', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(201)]);

        $client->send(SymfonyRequest::create('http://localhost/api/accounts', 'POST', server: [
            'CONTENT_TYPE' => 'application/json',
        ], content: '{"name":"Savings"}'));

        expect((string) $sent[0]->getBody())->toBe('{"name":"Savings"}')
            ->and($sent[0]->getHeaderLine('Content-Type'))->toBe('application/json');
    });

    it('sends form fields url-encoded', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(302)]);

        $client->send(SymfonyRequest::create('http://localhost/login', 'POST', ['email' => 'a@b.c', 'tags' => ['x', 'y']]));

        expect(urldecode((string) $sent[0]->getBody()))->toBe('email=a@b.c&tags[0]=x&tags[1]=y')
            ->and($sent[0]->getHeaderLine('Content-Type'))->toBe('application/x-www-form-urlencoded');
    });

    it('uploads files as multipart', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('http://localhost/imports', 'POST', ['account' => 'a-1'], files: [
            'file' => UploadedFile::fake()->createWithContent('bank.csv', "date,amount\n"),
        ]));

        $body = (string) $sent[0]->getBody();

        expect($sent[0]->getHeaderLine('Content-Type'))->toStartWith('multipart/form-data; boundary=')
            ->and($body)->toContain('name="account"')
            ->and($body)->toContain('filename="bank.csv"')
            ->and($body)->toContain("date,amount\n");
    });

    it('uploads as many bytes as a faked size claims', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('http://localhost/settings/banks', 'POST', files: [
            'logo' => UploadedFile::fake()->createWithContent('logo.png', 'png')->size(600),
        ]));

        expect($sent[0]->getBody()->getSize())->toBeGreaterThan(600 * 1024);
    });

    it('sends a PATCH form url-encoded, with a null field sent empty', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(302)]);

        $client->send(SymfonyRequest::create('http://localhost/settings/accounts/a-1', 'PATCH', ['name' => 'Cash', 'bank_id' => null]));

        expect(urldecode((string) $sent[0]->getBody()))->toBe('name=Cash&bank_id=')
            ->and($sent[0]->getHeaderLine('Content-Type'))->toBe('application/x-www-form-urlencoded');
    });

    it('sends the JSON fields of an upload along with it as multipart', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('http://localhost/settings/banks', 'POST', files: [
            'logo' => UploadedFile::fake()->createWithContent('logo.png', 'png'),
        ], server: ['CONTENT_TYPE' => 'application/json'], content: '{"name":"My Bank"}'));

        $body = (string) $sent[0]->getBody();

        expect($sent[0]->getHeaderLine('Content-Type'))->toStartWith('multipart/form-data; boundary=')
            ->and($body)->toContain('name="name"')
            ->and($body)->toContain('My Bank')
            ->and($body)->toContain('filename="logo.png"');
    });

    it('sends a JSON body as it is when its arrays hold no upload', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(201)]);

        $client->send(SymfonyRequest::create('http://localhost/api/balances', 'POST', files: ['balances' => [[], []]], server: [
            'CONTENT_TYPE' => 'application/json',
        ], content: '{"balances":[{},{}]}'));

        expect((string) $sent[0]->getBody())->toBe('{"balances":[{},{}]}')
            ->and($sent[0]->getHeaderLine('Content-Type'))->toBe('application/json');
    });

    it('sends the cookies a test sets along with the session', function () {
        [$client, $sent] = rustDriverClient([new PsrResponse(200)]);

        $client->send(SymfonyRequest::create('http://localhost/privacy', cookies: ['appearance' => 'dark']));

        expect($sent[0]->getHeaderLine('Cookie'))->toBe('appearance=dark');
    });
});

describe('exercised routes', function () {
    it('records the Rust routes that answered, not the fallback or a hook', function () {
        [$client] = rustDriverClient([
            new PsrResponse(200, [], '{"now":"2030-01-01T00:00:00.000000+00:00","health_check":"/up"}'),
            new PsrResponse(200, [ExercisedRoutes::HEADER => 'GET /privacy']),
            new PsrResponse(404),
            new PsrResponse(200, [ExercisedRoutes::HEADER => 'GET /privacy']),
            new PsrResponse(200, [], '{"user_id":"u-1"}'),
        ]);

        $client->startTest();
        $client->send(SymfonyRequest::create('http://localhost/privacy'));
        $client->send(SymfonyRequest::create('http://localhost/accounts/1'));
        $client->send(SymfonyRequest::create('http://localhost/privacy?lang=es'));
        $client->loginAs('u-1');

        expect($client->exercisedRoutes()->routes())->toBe(['GET /privacy']);
    });

    it('counts the health check the reset names, which answers before any middleware can mark it', function () {
        [$client] = rustDriverClient([
            new PsrResponse(200, [], '{"now":"2030-01-01T00:00:00.000000+00:00","health_check":"/up"}'),
            new PsrResponse(200),
            new PsrResponse(404),
        ]);

        $client->startTest();
        $client->send(SymfonyRequest::create('http://localhost/up'));
        $client->send(SymfonyRequest::create('http://localhost/up', 'POST'));

        expect($client->exercisedRoutes()->routes())->toBe(['GET /up (health check)']);
    });

    it('starts every test with no route reached', function () {
        [$client] = rustDriverClient([
            new PsrResponse(200, [ExercisedRoutes::HEADER => 'GET /terms']),
            new PsrResponse(200, [], '{"now":"2030-01-01T00:00:00.000000+00:00"}'),
            new PsrResponse(200),
        ]);

        $client->send(SymfonyRequest::create('http://localhost/terms'));
        $client->startTest();
        $client->send(SymfonyRequest::create('http://localhost/up'));

        expect($client->exercisedRoutes()->routes())->toBe([]);
    });

    it('appends one line per test to the sidecar', function () {
        $path = storage_path('framework/testing/parity-exercised/rust-exercised-test.jsonl');
        File::delete($path);
        $log = new ExercisedTestsLog($path);

        $log->append('tests/Feature/PublicPagesTest.php::it shows the privacy policy to a guest', ['GET /privacy']);
        $log->append('tests/Feature/AdminTest.php::it is a 404', []);

        expect(array_map(json_decode(...), file($path, FILE_IGNORE_NEW_LINES), array_fill(0, 2, true)))->toBe([
            ['id' => 'tests/Feature/PublicPagesTest.php::it shows the privacy policy to a guest', 'routes' => ['GET /privacy']],
            ['id' => 'tests/Feature/AdminTest.php::it is a 404', 'routes' => []],
        ]);

        File::deleteDirectory(dirname($path));
    });

    it('gives each test process its own sidecar, in PARITY_RUST_EXERCISED_DIR or build/parity', function () {
        expect(ExercisedTestsLog::forProcess('3_6735a1f2.c8e4d')->path())->toBe(base_path('build/parity/rust-exercised-3_6735a1f2-c8e4d.jsonl'));

        $_SERVER['PARITY_RUST_EXERCISED_DIR'] = '/tmp/parity-sidecars/';

        try {
            expect(ExercisedTestsLog::forProcess('main')->path())->toBe('/tmp/parity-sidecars/rust-exercised-main.jsonl');
        } finally {
            unset($_SERVER['PARITY_RUST_EXERCISED_DIR']);
        }
    });
});

describe('response', function () {
    it('keeps the status, headers and body', function () {
        rustDriverResponse(new PsrResponse(422, ['Content-Type' => 'application/json'], '{"errors":{"name":["Required."]}}'))
            ->assertUnprocessable()
            ->assertJsonValidationErrors('name')
            ->assertHeader('Content-Type', 'application/json');
    });

    it('points the URLs of a body at the PHP app URL, escaped slashes or not', function () {
        $escaped = str_replace('/', '\\/', RUST_DRIVER_URL.'/dashboard');

        rustDriverResponse(new PsrResponse(200, ['Content-Type' => 'application/json'], '{"plain":"'.RUST_DRIVER_URL.'/dashboard","escaped":"'.$escaped.'"}'))
            ->assertExactJson(['plain' => config('app.url').'/dashboard', 'escaped' => config('app.url').'/dashboard']);
    });

    it('points redirects at the PHP app URL', function () {
        rustDriverResponse(new PsrResponse(302, ['Location' => RUST_DRIVER_URL.'/dashboard']))
            ->assertRedirect('/dashboard');

        rustDriverResponse(new PsrResponse(302, ['Location' => '/login']))
            ->assertRedirect('/login');
    });

    it('reads the cookies the server sets', function () {
        rustDriverResponse(new PsrResponse(200, ['Set-Cookie' => ['a=1; Path=/', 'b=2; Path=/']]))
            ->assertPlainCookie('a', '1')
            ->assertPlainCookie('b', '2');
    });

    it('reads the Inertia page of a full visit', function () {
        $html = '<body><script data-page="app" type="application/json">{"component":"privacy","props":{"appUrl":"http:\/\/localhost"},"url":"\/privacy","version":""}</script><div id="app"></div></body>';

        rustDriverResponse(new PsrResponse(200, ['Content-Type' => 'text/html; charset=utf-8'], $html), '/privacy')
            ->assertInertia(fn (Assert $page) => $page->component('privacy')->where('appUrl', 'http://localhost'));
    });

    it('reads an Inertia page written in a data-page attribute', function () {
        $page = htmlspecialchars('{"component":"terms","props":{},"url":"/terms","version":""}', ENT_QUOTES);

        rustDriverResponse(new PsrResponse(200, ['Content-Type' => 'text/html'], "<div id=\"app\" data-page=\"{$page}\"></div>"))
            ->assertInertia(fn (Assert $page) => $page->component('terms'));
    });

    it('reads the Inertia page of an Inertia visit', function () {
        rustDriverResponse(new PsrResponse(200, ['X-Inertia' => 'true', 'Content-Type' => 'application/json'], '{"component":"terms","props":{"name":"Whisper Money"},"url":"/terms","version":""}'))
            ->assertInertia(fn (Assert $page) => $page->component('terms')->where('name', 'Whisper Money'))
            ->assertJsonPath('component', 'terms');
    });

    it('is no Inertia response when the server sent no page', function () {
        rustDriverResponse(new PsrResponse(200, ['Content-Type' => 'text/html'], '<p>OK</p>'))
            ->assertInertia();
    })->throws(AssertionFailedError::class, 'Not a valid Inertia response.');
});

describe('session', function () {
    beforeEach(function () {
        $this->encrypter = new Encrypter(random_bytes(32), 'AES-256-CBC');
    });

    it('opens the session cookie with the shared key', function () {
        $cookie = rustSessionCookie($this->encrypter, 'whisper_money_session', ['status' => 'saved', '_token' => 't']);

        expect(RustSession::attributes($cookie, 'whisper_money_session', $this->encrypter))
            ->toBe(['status' => 'saved', '_token' => 't']);
    });

    it('turns flashed validation errors into the bag the assertions read', function () {
        $cookie = rustSessionCookie($this->encrypter, 'whisper_money_session', [
            'errors' => ['default' => ['email' => ['The email field is required.']]],
        ]);

        $errors = RustSession::attributes($cookie, 'whisper_money_session', $this->encrypter)['errors'];

        expect($errors)->toBeInstanceOf(ViewErrorBag::class)
            ->and($errors->getBag('default')->first('email'))->toBe('The email field is required.');
    });

    it('reads who the session guard logged in', function (array $attributes, ?string $userId) {
        expect(RustSession::userId($attributes))->toBe($userId);
    })->with([
        'a signed-in user' => [['_auth' => ['web' => ['id' => 'a1b2', 'fingerprint' => 'f']]], 'a1b2'],
        'a guest' => [['_token' => 't'], null],
    ]);

    it('reads nothing from a cookie it cannot open', function (string $cookie, string $name) {
        expect(RustSession::attributes($cookie, $name, $this->encrypter))->toBe([]);
    })->with([
        'not encrypted' => ['plain-text', 'whisper_money_session'],
        'another cookie moved in' => fn () => [rustSessionCookie($this->encrypter, 'other', ['a' => 1]), 'whisper_money_session'],
    ]);
});
