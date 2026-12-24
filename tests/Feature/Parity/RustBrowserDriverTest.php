<?php

use GuzzleHttp\Cookie\CookieJar;
use GuzzleHttp\Cookie\SetCookie;
use GuzzleHttp\Handler\MockHandler;
use GuzzleHttp\HandlerStack;
use GuzzleHttp\Middleware;
use GuzzleHttp\Psr7\Response as PsrResponse;
use Psr\Http\Message\RequestInterface;
use Tests\Support\Parity\Browser\BrowserCookies;
use Tests\Support\Parity\Browser\RustBrowserProxy;
use Tests\Support\Parity\ExercisedRoutes;
use Tests\Support\Parity\RustClient;

const BROWSER_PROXY_ORIGIN = 'http://127.0.0.1:9100';
const BROWSER_RUST_URL = 'http://127.0.0.1:9200';
const BROWSER_APP_URL = 'http://localhost:8000';

/**
 * A jar holding the cookies, as `/_test/login-as` leaves the test's jar.
 *
 * @param  array<string, string>  $cookies
 */
function browserJar(array $cookies): CookieJar
{
    $jar = new CookieJar;

    foreach ($cookies as $name => $value) {
        $jar->setCookie(new SetCookie(['Name' => $name, 'Value' => $value, 'Domain' => '127.0.0.1', 'Path' => '/']));
    }

    return $jar;
}

/**
 * A proxy whose Rust server answers with `$responses` in order, the test client it proxies for,
 * and the requests Rust was sent.
 *
 * @param  list<PsrResponse>  $responses
 * @return array{RustBrowserProxy, RustClient, ArrayObject<int, RequestInterface>}
 */
function browserProxy(array $responses): array
{
    $sent = new ArrayObject;
    $handler = HandlerStack::create(new MockHandler($responses));
    $handler->push(Middleware::mapRequest(function (RequestInterface $request) use ($sent): RequestInterface {
        $sent[] = $request;

        return $request;
    }));

    return [new RustBrowserProxy(BROWSER_PROXY_ORIGIN, BROWSER_APP_URL, 'session', $handler), new RustClient(BROWSER_RUST_URL), $sent];
}

describe('cookies', function () {
    it('adds the session actingAs() started to a browser that has none', function () {
        $cookies = (new BrowserCookies)->merge(['theme' => 'dark'], browserJar(['session' => 'logged-in']));

        expect($cookies)->toBe(['theme' => 'dark', 'session' => 'logged-in']);
    });

    it('keeps the session the browser was handed once it has one', function () {
        $merger = new BrowserCookies;
        $jar = browserJar(['session' => 'logged-in']);

        $merger->merge([], $jar);

        expect($merger->merge(['session' => 'rotated'], $jar))->toBe(['session' => 'rotated']);
    });

    it('replaces the browser session when actingAs() changed the jar since', function () {
        $merger = new BrowserCookies;

        $merger->merge([], browserJar(['session' => 'first']));

        expect($merger->merge(['session' => 'rotated'], browserJar(['session' => 'second'])))->toBe(['session' => 'second']);
    });

    it('keeps a session the browser dropped after it was sent, as after a logout', function () {
        $merger = new BrowserCookies;
        $jar = browserJar(['session' => 'logged-in']);

        $merger->merge([], $jar);

        expect($merger->merge(['XSRF-TOKEN' => 'token'], $jar))->toBe(['XSRF-TOKEN' => 'token']);
    });

    it('starts a fresh browser context from the test session again', function () {
        $merger = new BrowserCookies;
        $jar = browserJar(['session' => 'logged-in']);

        $merger->merge([], $jar);

        expect($merger->merge([], $jar))->toBe(['session' => 'logged-in']);
    });

    it('takes from the browser the session the test dropped from the jar', function () {
        $merger = new BrowserCookies;
        $merger->merge([], browserJar(['session' => 'logged-in']));

        expect($merger->merge(['session' => 'rotated', 'theme' => 'dark'], new CookieJar))->toBe(['theme' => 'dark'])
            ->and($merger->merge(['session' => 'guest'], new CookieJar))->toBe(['session' => 'guest'])
            // Another open page, still on the login after a guest session took its place in the jar.
            ->and($merger->merge([], browserJar(['session' => 'guest'])))->toBe(['session' => 'guest'])
            ->and($merger->merge(['session' => 'rotated'], browserJar(['session' => 'guest'])))->toBe([])
            ->and($merger->merge(['session' => 'logged-in'], browserJar(['session' => 'guest'])))->toBe([]);
    });

    it('starts over for the next test', function () {
        $merger = new BrowserCookies;
        $jar = browserJar(['session' => 'logged-in']);

        $merger->merge([], $jar);
        $merger->reset();

        expect($merger->merge(['session' => 'guest'], $jar))->toBe(['session' => 'logged-in']);
    });

    it('leaves out expired jar cookies', function () {
        $jar = new CookieJar;
        $jar->setCookie(new SetCookie(['Name' => 'session', 'Value' => 'old', 'Domain' => '127.0.0.1', 'Expires' => time() - 60]));

        expect((new BrowserCookies)->merge([], $jar))->toBe([]);
    });

    it('reads and writes a Cookie header', function () {
        $cookies = BrowserCookies::parse('a=1; b=x%3Dy; c=');

        expect($cookies)->toBe(['a' => '1', 'b' => 'x%3Dy', 'c' => ''])
            ->and(BrowserCookies::header($cookies))->toBe('a=1; b=x%3Dy; c=');
    });
});

describe('proxy', function () {
    it('forwards the request to the Rust server with the test session', function () {
        [$proxy, $client, $sent] = browserProxy([new PsrResponse(200)]);
        $client->cookies()->setCookie(new SetCookie(['Name' => 'session', 'Value' => 'logged-in', 'Domain' => '127.0.0.1', 'Path' => '/']));

        $proxy->forward($client, 'POST', '/transactions?page=2', [
            'Host' => ['127.0.0.1:9100'],
            'Cookie' => ['theme=dark'],
            'Origin' => [BROWSER_PROXY_ORIGIN],
            'Referer' => [BROWSER_PROXY_ORIGIN.'/transactions'],
            'Accept-Encoding' => ['gzip, br'],
            'X-Inertia' => ['true'],
        ], '{"a":1}');

        $request = $sent[0];

        expect($request->getMethod())->toBe('POST')
            ->and((string) $request->getUri())->toBe(BROWSER_RUST_URL.'/transactions?page=2')
            ->and($request->getHeaderLine('Cookie'))->toBe('theme=dark; session=logged-in')
            ->and($request->getHeaderLine('Origin'))->toBe(BROWSER_RUST_URL)
            ->and($request->getHeaderLine('Referer'))->toBe(BROWSER_RUST_URL.'/transactions')
            ->and($request->getHeaderLine('X-Inertia'))->toBe('true')
            ->and($request->getHeaderLine('Accept-Encoding'))->toBe('')
            ->and((string) $request->getBody())->toBe('{"a":1}');
    });

    it('starts the next browser context from the session a page logged in to', function () {
        [$proxy, $client, $sent] = browserProxy([
            new PsrResponse(302, ['Set-Cookie' => ['session=logged-in; path=/', 'returning=1; path=/']]),
            new PsrResponse(200),
            new PsrResponse(200),
        ]);
        $followed = 0;
        $onSession = function () use (&$followed): void {
            $followed++;
        };

        $proxy->forward($client, 'POST', '/login', ['Cookie' => ['session=guest']], '', $onSession);
        $proxy->forward($client, 'GET', '/dashboard', ['Cookie' => ['session=rotated; returning=1']], '', $onSession);
        $proxy->forward($client, 'GET', '/settings', [], '', $onSession);

        expect($sent[1]->getHeaderLine('Cookie'))->toBe('session=rotated; returning=1')
            ->and($sent[2]->getHeaderLine('Cookie'))->toBe('session=logged-in')
            ->and($followed)->toBe(1);
    });

    it('keeps its own host on a signed URL, whose signature covers it', function () {
        [$proxy, $client, $sent] = browserProxy([new PsrResponse(200), new PsrResponse(200)]);

        $proxy->forward($client, 'GET', '/email/verify/1/a?expires=1&signature=b', [], '');
        $proxy->forward($client, 'GET', '/email/verify', [], '');

        expect($sent[0]->getHeaderLine('Host'))->toBe('127.0.0.1:9100')
            ->and($sent[1]->getHeaderLine('Host'))->toBe('127.0.0.1:9200');
    });

    it('records the Rust route that answered the browser in the test client', function () {
        [$proxy, $client] = browserProxy([
            new PsrResponse(200, [ExercisedRoutes::HEADER => 'GET /privacy']),
            new PsrResponse(200, ['Content-Type' => 'text/css']),
        ]);

        $proxy->forward($client, 'GET', '/privacy?lang=es', [], '');
        $proxy->forward($client, 'GET', '/build/assets/app.css', [], '');

        expect($client->exercisedRoutes()->routes())->toBe(['GET /privacy']);
    });

    it('rewrites redirects to the Rust server or the app URL onto its own origin', function (string $location, string $expected) {
        [$proxy, $client] = browserProxy([new PsrResponse(302, ['Location' => $location])]);

        $response = $proxy->forward($client, 'GET', '/', [], '');

        expect($response->getHeaderLine('Location'))->toBe($expected);
    })->with([
        'rust server' => [BROWSER_RUST_URL.'/login', BROWSER_PROXY_ORIGIN.'/login'],
        'app url' => [BROWSER_APP_URL.'/dashboard?x=1', BROWSER_PROXY_ORIGIN.'/dashboard?x=1'],
        'relative' => ['/login', '/login'],
        'another site' => ['https://example.com/', 'https://example.com/'],
    ]);

    it('rewrites the origins in every header, such as an Inertia external redirect', function () {
        [$proxy, $client] = browserProxy([new PsrResponse(409, [
            'X-Inertia-Location' => BROWSER_RUST_URL.'/billing',
            'Link' => '<'.BROWSER_APP_URL.'/build/app.js>; rel=preload',
        ])]);

        $response = $proxy->forward($client, 'GET', '/', [], '');

        expect($response->getHeaderLine('X-Inertia-Location'))->toBe(BROWSER_PROXY_ORIGIN.'/billing')
            ->and($response->getHeaderLine('Link'))->toBe('<'.BROWSER_PROXY_ORIGIN.'/build/app.js>; rel=preload');
    });

    it('rewrites the URLs in text bodies, escaped JSON included, and leaves other bodies alone', function () {
        $html = '<a href="'.BROWSER_APP_URL.'/privacy">x</a><script>{"url":"http:\/\/localhost:8000\/terms"}</script>';
        $binary = BROWSER_APP_URL.'/raw';

        [$proxy, $client] = browserProxy([
            new PsrResponse(200, ['Content-Type' => 'text/html; charset=utf-8'], $html),
            new PsrResponse(200, ['Content-Type' => 'image/png'], $binary),
        ]);

        expect((string) $proxy->forward($client, 'GET', '/', [], '')->getBody())
            ->toBe('<a href="'.BROWSER_PROXY_ORIGIN.'/privacy">x</a><script>{"url":"http:\/\/127.0.0.1:9100\/terms"}</script>')
            ->and((string) $proxy->forward($client, 'GET', '/', [], '')->getBody())->toBe($binary);
    });

    it('rewrites only whole origins', function () {
        [$proxy, $client] = browserProxy([new PsrResponse(200, ['Content-Type' => 'text/plain'], 'http://localhost:80001/ http://localhost:8000.evil')]);

        expect((string) $proxy->forward($client, 'GET', '/', [], '')->getBody())->toBe('http://localhost:80001/ http://localhost:8000.evil');
    });

    it('passes on the cookies Rust sets and drops the headers of its own hop', function () {
        [$proxy, $client] = browserProxy([new PsrResponse(200, [
            'Set-Cookie' => ['session=a; path=/', 'XSRF-TOKEN=b; path=/'],
            'Content-Encoding' => 'gzip',
            'Transfer-Encoding' => 'chunked',
            'X-Inertia' => 'true',
        ], 'body')]);

        $response = $proxy->forward($client, 'GET', '/', [], '');

        expect($response->getHeader('Set-Cookie'))->toBe(['session=a; path=/', 'XSRF-TOKEN=b; path=/'])
            ->and($response->getHeaderLine('X-Inertia'))->toBe('true')
            ->and($response->hasHeader('Content-Encoding'))->toBeFalse()
            ->and($response->hasHeader('Transfer-Encoding'))->toBeFalse();
    });
});
