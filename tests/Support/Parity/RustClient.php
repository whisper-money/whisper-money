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

    public function __construct(private readonly string $baseUrl, ?HandlerStack $handler = null)
    {
        $this->http = new Client(array_filter([
            'handler' => $handler,
            RequestOptions::HTTP_ERRORS => false,
            RequestOptions::ALLOW_REDIRECTS => false,
            RequestOptions::TIMEOUT => 60,
        ], fn (mixed $option): bool => $option !== null));

        $this->cookies = new CookieJar;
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
     * Forgets the previous test's session and lets the server's clock run again.
     */
    public function startTest(): void
    {
        $this->cookies = new CookieJar;

        $this->hook('/_test/clock', ['now' => null]);
    }

    /**
     * Logs the user in on the Rust side, as `actingAs()` does in process. The session cookie it
     * sets stays in the jar for the test's next requests.
     */
    public function loginAs(string $userId): void
    {
        $this->hook('/_test/login-as', ['user_id' => $userId]);
    }

    /**
     * Sends the request a Laravel HTTP test built (method, URI, headers, cookies, body and
     * uploads) to the Rust server.
     */
    public function send(Request $request): ResponseInterface
    {
        $this->rememberCookies($request->cookies->all());

        return $this->http->request($request->getMethod(), $this->baseUrl.$request->getRequestUri(), [
            RequestOptions::COOKIES => $this->cookies,
            RequestOptions::HEADERS => $this->headers($request),
            ...$this->body($request),
        ]);
    }

    /**
     * @param  array<string, mixed>  $payload
     */
    private function hook(string $path, array $payload): void
    {
        $response = $this->http->post($this->baseUrl.$path, [
            RequestOptions::COOKIES => $this->cookies,
            RequestOptions::JSON => $payload,
            RequestOptions::HEADERS => ['Accept' => 'application/json'],
        ]);

        if ($response->getStatusCode() !== 200) {
            throw new RuntimeException(sprintf(
                'The Rust test hook %s answered %d: %s',
                $path,
                $response->getStatusCode(),
                $response->getBody(),
            ));
        }
    }

    /**
     * @return array<string, list<string|null>>
     */
    private function headers(Request $request): array
    {
        $headers = array_diff_key($request->headers->all(), array_flip(self::TRANSPORT_HEADERS));

        // The driver has no CSRF token: Laravel (PHP and Rust) accepts this header in its place.
        $headers['sec-fetch-site'] ??= ['same-origin'];

        if ($request->files->count() > 0) {
            // Guzzle writes the multipart content type with its boundary.
            unset($headers['content-type']);
        }

        return $headers;
    }

    /**
     * @return array<string, mixed>
     */
    private function body(Request $request): array
    {
        $content = $request->getContent();

        if ($content !== '') {
            return [RequestOptions::BODY => $content];
        }

        if ($request->files->count() > 0) {
            return [RequestOptions::MULTIPART => [
                ...$this->multipartFields($request->request->all()),
                ...$this->multipartFiles($request->files->all()),
            ]];
        }

        if (in_array($request->getMethod(), ['GET', 'HEAD'], true) || $request->request->count() === 0) {
            return [];
        }

        return [RequestOptions::BODY => http_build_query($request->request->all())];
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
                'contents' => fopen($file->getPathname(), 'r'),
                'filename' => $file->getClientOriginalName(),
            ];
        }

        return $parts;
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
