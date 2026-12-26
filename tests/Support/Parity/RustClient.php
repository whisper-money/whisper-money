<?php

namespace Tests\Support\Parity;

use GuzzleHttp\Client;
use GuzzleHttp\Cookie\CookieJar;
use GuzzleHttp\Cookie\SetCookie;
use GuzzleHttp\HandlerStack;
use GuzzleHttp\RequestOptions;
use Illuminate\Http\UploadedFile;
use Psr\Http\Message\ResponseInterface;
use RuntimeException;
use Symfony\Component\HttpFoundation\File\UploadedFile as SymfonyUploadedFile;
use Symfony\Component\HttpFoundation\Request;

/**
 * Sends a test's requests to the Rust server over real HTTP, with one cookie jar per test, so the
 * session Rust starts (on `/_test/login-as` or any page) carries over from one request to the next
 * as a browser's would.
 *
 * It owns its Guzzle client instead of using the `Http` facade, so a test's `Http::fake()` (meant
 * for the app's outbound calls) never swallows the requests the test sends to Rust.
 */
final class RustClient
{
    /**
     * Headers the transport sets itself: copying the in-process request's would describe the
     * wrong host or body.
     */
    private const array TRANSPORT_HEADERS = ['host', 'content-length', 'cookie'];

    private readonly Client $http;

    private CookieJar $cookies;

    private ExercisedRoutes $exercised;

    public function __construct(private readonly string $baseUrl, ?HandlerStack $handler = null)
    {
        $this->http = new Client(array_filter([
            'handler' => $handler,
            RequestOptions::HTTP_ERRORS => false,
            RequestOptions::ALLOW_REDIRECTS => false,
            RequestOptions::TIMEOUT => 60,
        ], fn (mixed $option): bool => $option !== null));

        $this->cookies = new CookieJar;
        $this->exercised = new ExercisedRoutes;
    }

    public function baseUrl(): string
    {
        return $this->baseUrl;
    }

    public function cookies(): CookieJar
    {
        return $this->cookies;
    }

    /**
     * The Rust routes the test's requests reached so far.
     */
    public function exercisedRoutes(): ExercisedRoutes
    {
        return $this->exercised;
    }

    /**
     * Forgets the previous test's session, and everything it changed on the server: the clock runs
     * again, the cache and rate limiter are empty, no fake or HTTP stub is on and no config is
     * overridden.
     */
    public function startTest(): void
    {
        $this->cookies = new CookieJar;

        $state = $this->hook('/_test/reset');

        $this->exercised = new ExercisedRoutes(is_string($state['health_check'] ?? null) ? $state['health_check'] : null);
    }

    /**
     * Stops the server's clock at `$now` (an ISO 8601 time), or lets it run again with `null`. A
     * session the test already has goes along, to be renewed at that time instead of expiring.
     */
    public function setClock(?string $now): void
    {
        $this->hook('/_test/clock', ['now' => $now], cookies: $this->cookies->count() > 0 ? $this->cookies : null);
    }

    /**
     * Overrides PHP config keys on the server, for the rest of the test.
     *
     * @param  array<string, mixed>  $values  flat, dot-notation keys
     * @return array{applied: list<string>, ignored: list<string>} which keys the server applied, and which it doesn't read
     */
    public function setConfig(array $values): array
    {
        return $this->hook('/_test/config', $values);
    }

    /**
     * Puts these keys in the session the test has with the server, as `withSession()` does in
     * process. The cookie it renews stays in the jar.
     *
     * @param  array<string, mixed>  $values  each key whole, `null` to take it out
     */
    public function putSession(array $values): void
    {
        $this->hook('/_test/session', $values, cookies: $this->cookies);
    }

    /**
     * Sets the server's rate limiter counters to what the test left in PHP's.
     *
     * @param  list<array{key: string, hits: int, available_at: int}>  $limits
     */
    public function setRateLimits(array $limits): void
    {
        $this->hook('/_test/rate-limits', ['limits' => $limits]);
    }

    /**
     * Has the server answer `/testing/{$name}` with the Inertia component `testing/{$name}`.
     *
     * @param  array<string, mixed>  $props
     */
    public function mountPage(string $name, array $props): void
    {
        $this->hook('/_test/pages', ['name' => $name, 'props' => $props]);
    }

    /**
     * Makes the server record what it sends, of these kinds, instead of sending it.
     *
     * @param  list<string>  $kinds  `mail`, `notifications`, `jobs` or `events`
     */
    public function fake(array $kinds): void
    {
        $this->hook('/_test/fake', ['kinds' => $kinds]);
    }

    /**
     * What the server's fake of this kind recorded, oldest first, and how many records it couldn't
     * name because their Rust type isn't mapped to a PHP class.
     *
     * @return array{records: list<array<string, mixed>>, unrecognized: int}
     */
    public function captured(string $kind): array
    {
        return $this->hook("/_test/captured/{$kind}", method: 'GET');
    }

    /**
     * Answers the server's outbound HTTP with these stubs from now on, in place of earlier ones.
     *
     * @param  list<array<string, mixed>>  $stubs
     * @param  bool  $preventStrayRequests  fail a request no stub matches, instead of answering it with an empty `200`
     */
    public function stubHttp(array $stubs, bool $preventStrayRequests = false): void
    {
        $this->hook('/_test/http-stubs', ['stubs' => $stubs, 'prevent_stray_requests' => $preventStrayRequests]);
    }

    /**
     * The outbound requests the server's stubs answered, oldest first.
     *
     * @return list<array{method: string, url: string, headers: array<string, string>, body: string}>
     */
    public function httpRequests(): array
    {
        return $this->hook('/_test/http-requests', method: 'GET');
    }

    /**
     * Logs the user in on the Rust side, as `actingAs()` does in process. The session cookie it
     * sets stays in the jar for the test's next requests.
     */
    public function loginAs(string $userId): void
    {
        $this->hook('/_test/login-as', ['user_id' => $userId], cookies: $this->cookies);
    }

    /**
     * Drops a cookie from the jar, so the next request goes without it.
     */
    public function forgetCookie(string $name): void
    {
        foreach ($this->cookies->toArray() as $cookie) {
            if ($cookie['Name'] === $name) {
                $this->cookies->clear($cookie['Domain'], $cookie['Path'], $name);
            }
        }
    }

    /**
     * Sends the request a Laravel HTTP test built (method, URI, headers, cookies, body and
     * uploads) to the Rust server.
     */
    public function send(Request $request): ResponseInterface
    {
        $this->rememberCookies($request->cookies->all());

        $response = $this->http->request($request->getMethod(), $this->baseUrl.$request->getRequestUri(), [
            RequestOptions::COOKIES => $this->cookies,
            RequestOptions::HEADERS => $this->headers($request),
            ...$this->body($request),
        ]);

        $this->exercised->record($request->getMethod(), $request->getPathInfo(), $response);

        return $response;
    }

    /**
     * Most hooks go without the test's cookies: any answer sets a session that remembers a language,
     * which the test's first visit would then be read in, whatever browser it says it is.
     *
     * @param  array<string, mixed>  $payload
     * @return array<array-key, mixed> the decoded JSON response
     */
    private function hook(string $path, array $payload = [], string $method = 'POST', ?CookieJar $cookies = null): array
    {
        $response = $this->http->request($method, $this->baseUrl.$path, [
            RequestOptions::COOKIES => $cookies ?? new CookieJar,
            RequestOptions::HEADERS => ['Accept' => 'application/json'],
            ...($method === 'GET' ? [] : [RequestOptions::JSON => (object) $payload]),
        ]);

        if ($response->getStatusCode() !== 200) {
            throw new RuntimeException(sprintf(
                'The Rust test hook %s answered %d: %s',
                $path,
                $response->getStatusCode(),
                $response->getBody(),
            ));
        }

        return (array) json_decode((string) $response->getBody(), true, flags: JSON_THROW_ON_ERROR);
    }

    /**
     * @return array<string, list<string|null>>
     */
    private function headers(Request $request): array
    {
        $headers = array_diff_key($request->headers->all(), array_flip(self::TRANSPORT_HEADERS));

        // The client a test says it is travels as the production proxy names it. The test client's own
        // address stays out: the server sees the same one.
        if (! in_array($request->server->get('REMOTE_ADDR'), [null, '127.0.0.1'], true)) {
            $headers['x-forwarded-for'] ??= [$request->server->get('REMOTE_ADDR')];
        }

        // The driver has no CSRF token: Laravel (PHP and Rust) accepts this header in its place.
        $headers['sec-fetch-site'] ??= ['same-origin'];

        if ($this->hasFiles($request->files->all())) {
            // Guzzle writes the multipart content type with its boundary.
            unset($headers['content-type']);
        }

        // A signed URL's signature covers its scheme and host, which are the PHP app's: Rust checks
        // it against those the request names, so a link the test signed keeps them. The driver only
        // speaks HTTP, so the scheme travels as the production proxy sends it.
        $keepsHost = $request->query->has('signature');

        if ($keepsHost) {
            $headers['host'] = [$request->getHttpHost()];
            $headers['x-forwarded-proto'] = [$request->getScheme()];
        }

        // Otherwise Rust answers on its own origin, where its `Redirect::back()` follows a Referer:
        // one on the app (`from()`) moves to the server, as redirects come back the other way.
        if (! $keepsHost && isset($headers['referer'])) {
            $appOrigin = $request->getSchemeAndHttpHost();
            $headers['referer'] = array_map(fn (?string $referer): ?string => $this->refererOnServer($referer, $appOrigin), $headers['referer']);
        }

        return $headers;
    }

    private function refererOnServer(?string $referer, string $appOrigin): ?string
    {
        if ($referer === null || ($referer !== $appOrigin && ! str_starts_with($referer, $appOrigin.'/'))) {
            return $referer;
        }

        return $this->baseUrl.substr($referer, strlen($appOrigin));
    }

    /**
     * @return array<string, mixed>
     */
    private function body(Request $request): array
    {
        $content = $request->getContent();

        if ($this->hasFiles($request->files->all())) {
            // `postJson()` with an upload puts the other fields in a JSON body, which PHP merges
            // with the files; over the wire they travel together as multipart.
            $fields = $content !== '' ? (array) json_decode($content, true) : $request->request->all();

            return [RequestOptions::MULTIPART => [
                ...$this->multipartFields($fields),
                ...$this->multipartFiles($request->files->all()),
            ]];
        }

        if ($content !== '') {
            return [RequestOptions::BODY => $content];
        }

        if (in_array($request->getMethod(), ['GET', 'HEAD'], true) || $request->request->count() === 0) {
            return [];
        }

        // Guzzle adds the form content type Symfony leaves off a `PATCH`.
        return [RequestOptions::FORM_PARAMS => $this->formFields($request->request->all())];
    }

    /**
     * Whether an upload is among the files: Laravel's `extractFilesFromDataArray()` leaves an empty
     * array for every array in the data, uploads or not.
     *
     * @param  array<array-key, mixed>  $files
     */
    private function hasFiles(array $files): bool
    {
        foreach ($files as $file) {
            if (is_array($file) ? $this->hasFiles($file) : $file !== null) {
                return true;
            }
        }

        return false;
    }

    /**
     * The fields with each `null` sent empty, which the server's `ConvertEmptyStringsToNull` turns
     * back into the `null` PHP's in-process request keeps: a form body has no `null`, and
     * `http_build_query()` drops the field instead.
     *
     * @param  array<array-key, mixed>  $fields
     * @return array<array-key, mixed>
     */
    private function formFields(array $fields): array
    {
        return array_map(
            fn (mixed $value): mixed => is_array($value) ? $this->formFields($value) : ($value ?? ''),
            $fields,
        );
    }

    /**
     * @param  array<array-key, mixed>  $fields
     * @return list<array{name: string, contents: string}>
     */
    private function multipartFields(array $fields, string $prefix = ''): array
    {
        $parts = [];

        foreach ($fields as $key => $value) {
            $name = self::fieldName($prefix, $key);

            $parts = [...$parts, ...(is_array($value)
                ? $this->multipartFields($value, $name)
                : [['name' => $name, 'contents' => (string) $value]])];
        }

        return $parts;
    }

    /**
     * @param  array<array-key, mixed>  $files
     * @return list<array{name: string, contents: resource, filename: string}>
     */
    private function multipartFiles(array $files, string $prefix = ''): array
    {
        $parts = [];

        foreach ($files as $key => $file) {
            $name = self::fieldName($prefix, $key);

            if (is_array($file)) {
                $parts = [...$parts, ...$this->multipartFiles($file, $name)];

                continue;
            }

            /** @var UploadedFile|SymfonyUploadedFile $file */
            $parts[] = [
                'name' => $name,
                'contents' => $this->fileContents($file),
                'filename' => $file->getClientOriginalName(),
            ];
        }

        return $parts;
    }

    /**
     * What an upload holds, padded to the size it claims: `UploadedFile::fake()->size()` only
     * reports one, which the PHP app reads off the object and Rust off the bytes it gets.
     */
    private function fileContents(UploadedFile|SymfonyUploadedFile $file): string
    {
        return str_pad((string) file_get_contents($file->getPathname()), (int) $file->getSize(), "\0");
    }

    /**
     * `key`, or `prefix[key]` inside an array field, as PHP's form parsing reads them back.
     */
    private static function fieldName(string $prefix, int|string $key): string
    {
        return $prefix === '' ? (string) $key : "{$prefix}[{$key}]";
    }

    /**
     * Cookies a test set with `withCookie()`/`withCookies()` go in the jar, so they travel with
     * the session cookie Rust set instead of replacing it.
     *
     * @param  array<string, mixed>  $cookies
     */
    private function rememberCookies(array $cookies): void
    {
        $domain = (string) parse_url($this->baseUrl, PHP_URL_HOST);

        foreach ($cookies as $name => $value) {
            if (is_string($value)) {
                $this->cookies->setCookie(new SetCookie([
                    'Name' => $name,
                    'Value' => $value,
                    'Domain' => $domain,
                    'Path' => '/',
                ]));
            }
        }
    }
}
