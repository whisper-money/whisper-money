<?php

namespace Tests\Support\Parity\Browser;

use Closure;
use GuzzleHttp\Client;
use GuzzleHttp\HandlerStack;
use GuzzleHttp\Psr7\Response;
use GuzzleHttp\RequestOptions;
use Psr\Http\Message\ResponseInterface;
use Tests\Support\Parity\RustClient;

/**
 * Passes a browser's request on to the Rust server and its answer back, as if the browser talked to
 * Rust itself, but on the origin the browser test navigates (this proxy's): URLs that point at the
 * Rust server or at the PHP app's `APP_URL` are rewritten to it, and the session `actingAs()`
 * started in the test's cookie jar is added to the browser's cookies.
 */
final class RustBrowserProxy
{
    /**
     * Headers that describe one hop, the body's framing or encoding: the transport on each side
     * writes its own.
     */
    private const array HOP_HEADERS = [
        'connection', 'keep-alive', 'proxy-connection', 'te', 'trailer', 'transfer-encoding', 'upgrade',
        'content-length', 'content-encoding', 'host', 'cookie', 'accept-encoding',
    ];

    /**
     * Content types whose text can name an origin: pages, scripts, styles and JSON.
     */
    private const string TEXT_TYPES = '#^(text/|application/(json|javascript|x-javascript|ld\+json))#i';

    private readonly Client $http;

    private readonly BrowserCookies $cookies;

    /**
     * @param  string  $origin  This proxy's origin, the one the browser navigates.
     * @param  string  $appUrl  The PHP app's `APP_URL`, which the Rust server writes absolute URLs with.
     * @param  string  $sessionCookie  The session cookie's name, which the test's jar follows.
     */
    public function __construct(
        private readonly string $origin,
        private readonly string $appUrl,
        private readonly string $sessionCookie,
        ?HandlerStack $handler = null,
    ) {
        $this->http = new Client(array_filter([
            'handler' => $handler,
            RequestOptions::HTTP_ERRORS => false,
            RequestOptions::ALLOW_REDIRECTS => false,
            // Under the browser assertions' 15 s, so a stuck Rust request fails the request, not the test run.
            RequestOptions::TIMEOUT => 14,
        ], fn (mixed $option): bool => $option !== null));

        $this->cookies = new BrowserCookies;
    }

    /**
     * Forgets the previous test's cookie jar.
     */
    public function reset(): void
    {
        $this->cookies->reset();
    }

    /**
     * @param  string  $target  The path and query the browser asked for.
     * @param  array<string, list<string>>  $headers  The browser's headers, names in any case.
     * @param  (Closure(): void)|null  $onSession  Called when the answer set the session, once the jar holds it.
     */
    public function forward(RustClient $rust, string $method, string $target, array $headers, string $body, ?Closure $onSession = null): ResponseInterface
    {
        $headers = array_change_key_case($headers);
        $rustUrl = rtrim($rust->baseUrl(), '/');

        $cookies = $this->cookies->merge(BrowserCookies::parse(implode('; ', $headers['cookie'] ?? [])), $rust->cookies());

        $forwarded = array_diff_key($headers, array_flip(self::HOP_HEADERS));

        foreach (['origin', 'referer'] as $name) {
            if (isset($forwarded[$name])) {
                $forwarded[$name] = array_map(fn (string $url): string => $this->replaceOrigins($url, [$this->origin], $rustUrl), $forwarded[$name]);
            }
        }

        // A signed URL's signature covers its host, this proxy's, so Rust has to see that one (as in
        // RustClient::headers()).
        parse_str((string) parse_url($target, PHP_URL_QUERY), $query);

        if (isset($query['signature'])) {
            $forwarded['host'] = [(string) preg_replace('#^https?://#', '', $this->origin)];
        }

        if ($cookies !== []) {
            $forwarded['cookie'] = [BrowserCookies::header($cookies)];
        }

        $response = $this->http->request($method, $rustUrl.$target, [
            RequestOptions::HEADERS => $forwarded,
            RequestOptions::BODY => $body,
        ]);

        $rust->exercisedRoutes()->record($method, (string) parse_url($target, PHP_URL_PATH), $response);

        if ($this->cookies->follow($response, $rust->cookies(), $this->sessionCookie, (string) parse_url($rustUrl, PHP_URL_HOST))) {
            $onSession?->__invoke();
        }

        return $this->toBrowser($response, $rustUrl);
    }

    /**
     * The Rust server's response with its URLs on this proxy's origin.
     */
    private function toBrowser(ResponseInterface $response, string $rustUrl): ResponseInterface
    {
        $from = [$rustUrl, rtrim($this->appUrl, '/')];
        $headers = array_diff_key(array_change_key_case($response->getHeaders()), array_flip(self::HOP_HEADERS));

        // Location, X-Inertia-Location, Link, Refresh…: any header may name an origin.
        $headers = array_map(
            fn (array $values): array => array_map(fn (string $value): string => $this->replaceOrigins($value, $from, $this->origin), $values),
            $headers,
        );

        $body = (string) $response->getBody();

        if (preg_match(self::TEXT_TYPES, $response->getHeaderLine('Content-Type')) === 1) {
            $body = $this->replaceOrigins($body, $from, $this->origin);
        }

        return new Response($response->getStatusCode(), $headers, $body);
    }

    /**
     * Rewrites every URL on one of the `$from` origins to `$to`. An origin is only rewritten where
     * it ends (a path, query, quote or the end follows), so `http://localhost` leaves
     * `http://localhost:8000` alone. JSON that escapes its slashes (`http:\/\/…`) is rewritten too.
     *
     * @param  list<string>  $from
     */
    private function replaceOrigins(string $text, array $from, string $to): string
    {
        foreach (array_unique(array_filter($from)) as $origin) {
            if ($origin === $to) {
                continue;
            }

            foreach ([[$origin, $to], [str_replace('/', '\/', $origin), str_replace('/', '\/', $to)]] as [$search, $replace]) {
                $text = (string) preg_replace_callback('#'.preg_quote($search, '#').'(?![\w.:-])#', fn (): string => $replace, $text);
            }
        }

        return $text;
    }
}
