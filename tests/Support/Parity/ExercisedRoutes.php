<?php

namespace Tests\Support\Parity;

use Psr\Http\Message\ResponseInterface;

/**
 * The Rust routes one test's requests reached. A rust-mode pass only proves parity when Rust's own
 * code answered: a `404` from its fallback, for a route it doesn't have, passes a test expecting
 * `404` just the same. Rust (built with `test-hooks`) names the route that answered in the
 * `x-parity-route` header; the fallback, unmatched requests and `/_test/*` hooks get none.
 *
 * The framework's health check answers before any middleware, so it can't carry the header: a
 * `GET`/`HEAD` of the path `/_test/reset` names counts as reaching it.
 */
final class ExercisedRoutes
{
    public const string HEADER = 'x-parity-route';

    /**
     * @var array<string, true>
     */
    private array $routes = [];

    public function __construct(private readonly ?string $healthCheck = null) {}

    public function record(string $method, string $path, ResponseInterface $response): void
    {
        $route = $response->getHeaderLine(self::HEADER);
        $method = strtoupper($method);

        if ($route === '' && $this->isHealthCheck($method, $path)) {
            $route = "{$method} {$path} (health check)";
        }

        if ($route !== '') {
            $this->routes[$route] = true;
        }
    }

    /**
     * @return list<string> sorted
     */
    public function routes(): array
    {
        $routes = array_keys($this->routes);
        sort($routes, SORT_STRING);

        return $routes;
    }

    private function isHealthCheck(string $method, string $path): bool
    {
        return $this->healthCheck !== null && $path === $this->healthCheck && in_array($method, ['GET', 'HEAD'], true);
    }
}
