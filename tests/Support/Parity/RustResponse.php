<?php

namespace Tests\Support\Parity;

use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Testing\TestResponse;
use Psr\Http\Message\ResponseInterface;
use Symfony\Component\HttpFoundation\Request as SymfonyRequest;

/**
 * Turns the Rust server's HTTP response into the `TestResponse` an in-process request returns, so
 * a test's assertions don't know which backend answered.
 */
final class RustResponse
{
    /**
     * The JSON page Inertia v3 writes into the root view.
     */
    private const string PAGE_SCRIPT = '#<script[^>]*\bdata-page="[^"]*"[^>]*>(.*?)</script>#s';

    /**
     * The page as Inertia v1/v2 wrote it: an HTML-escaped attribute.
     */
    private const string PAGE_ATTRIBUTE = '#\bdata-page="([^"]*)"#';

    /**
     * @param  string  $rustUrl  The server's base URL, rewritten to `$appUrl` in redirects.
     * @param  string  $appUrl  The PHP app's URL, which `assertRedirect()` builds its expected URL from.
     */
    public static function toTestResponse(
        ResponseInterface $response,
        SymfonyRequest $request,
        string $rustUrl,
        string $appUrl,
    ): TestResponse {
        $body = (string) $response->getBody();

        $converted = new Response($body, $response->getStatusCode(), self::headers($response, $rustUrl, $appUrl));

        $page = self::inertiaPage($response, $body);

        if ($page !== null) {
            $converted->original = new InertiaPageView($page);
        }

        return TestResponse::fromBaseResponse($converted, Request::createFromBase($request));
    }

    /**
     * @return array<string, list<string>>
     */
    private static function headers(ResponseInterface $response, string $rustUrl, string $appUrl): array
    {
        $headers = $response->getHeaders();

        foreach ($headers as $name => $values) {
            if (strtolower($name) === 'location') {
                $headers[$name] = array_map(
                    fn (string $location): string => str_starts_with($location, $rustUrl)
                        ? rtrim($appUrl, '/').substr($location, strlen(rtrim($rustUrl, '/')))
                        : $location,
                    $values,
                );
            }
        }

        return $headers;
    }

    /**
     * The Inertia page of a full HTML visit (from the root view) or of an Inertia visit (the JSON
     * body of a response with `X-Inertia: true`), or null when the response isn't one.
     *
     * @return array<string, mixed>|null
     */
    private static function inertiaPage(ResponseInterface $response, string $body): ?array
    {
        if ($response->getHeaderLine('X-Inertia') === 'true') {
            return self::decode($body);
        }

        if (! str_contains($response->getHeaderLine('Content-Type'), 'text/html')) {
            return null;
        }

        if (preg_match(self::PAGE_SCRIPT, $body, $matches) === 1) {
            return self::decode($matches[1]);
        }

        if (preg_match(self::PAGE_ATTRIBUTE, $body, $matches) === 1) {
            return self::decode(html_entity_decode($matches[1], ENT_QUOTES | ENT_HTML5));
        }

        return null;
    }

    /**
     * @return array<string, mixed>|null
     */
    private static function decode(string $json): ?array
    {
        $page = json_decode($json, true);

        return is_array($page) && isset($page['component']) ? $page : null;
    }
}
