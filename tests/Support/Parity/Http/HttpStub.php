<?php

namespace Tests\Support\Parity\Http;

use Closure;
use GuzzleHttp\Exception\ConnectException;
use GuzzleHttp\Promise\PromiseInterface;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Client\Response;
use Illuminate\Http\Client\ResponseSequence;
use Psr\Http\Message\ResponseInterface;
use ReflectionFunction;

/**
 * Turns what a test gave `Http::fake(['url' => …])` into a stub of `/_test/http-stubs`: a status,
 * body or array, `Http::response()`, `Http::sequence()` and `Http::failedConnection()` translate.
 * A closure that builds the response from the request doesn't: it can't run in the Rust server.
 */
final class HttpStub
{
    /**
     * @return array<string, mixed>|null `null` when the stub can't be sent to Rust
     */
    public static function translate(string $url, mixed $stub): ?array
    {
        if ($stub instanceof ResponseSequence) {
            return self::sequence($url, $stub);
        }

        $response = self::response($stub);

        return $response === null ? null : ['url' => $url, 'responses' => [$response]];
    }

    /**
     * @return array<string, mixed>|null
     */
    private static function sequence(string $url, ResponseSequence $sequence): ?array
    {
        [$responses, $failWhenEmpty, $emptyResponse] = (fn (): array => [$this->responses, $this->failWhenEmpty, $this->emptyResponse])->call($sequence);

        $translated = array_map(self::response(...), $responses);
        $whenEmpty = $failWhenEmpty ? null : self::response($emptyResponse ?? 200);

        if (in_array(null, $translated, true) || (! $failWhenEmpty && $whenEmpty === null)) {
            return null;
        }

        return ['url' => $url, 'responses' => $translated, 'sequence' => true, 'when_empty' => $whenEmpty];
    }

    /**
     * @return array<string, mixed>|null
     */
    private static function response(mixed $response): ?array
    {
        return match (true) {
            is_int($response) => ['status' => $response],
            is_string($response) => ['body' => $response],
            is_array($response) => ['body' => json_encode($response, JSON_THROW_ON_ERROR), 'headers' => ['Content-Type' => 'application/json']],
            $response instanceof PromiseInterface => self::promise($response),
            $response instanceof Response => self::psr($response->toPsrResponse()),
            $response instanceof ResponseInterface => self::psr($response),
            $response instanceof Closure && self::isFailedConnection($response) => ['connection_failed' => true],
            default => null,
        };
    }

    /**
     * @return array<string, mixed>|null
     */
    private static function promise(PromiseInterface $promise): ?array
    {
        try {
            $response = $promise->wait();
        } catch (ConnectException) {
            return ['connection_failed' => true];
        }

        return $response instanceof ResponseInterface ? self::psr($response) : null;
    }

    /**
     * @return array<string, mixed>
     */
    private static function psr(ResponseInterface $response): array
    {
        $headers = array_map(fn (array $values): string => implode(', ', $values), $response->getHeaders());

        // An empty PHP array would reach Rust as a JSON list, not the object it reads.
        return ['status' => $response->getStatusCode(), 'body' => (string) $response->getBody(), ...($headers === [] ? [] : ['headers' => $headers])];
    }

    /**
     * Whether the closure is the one `Http::failedConnection()` returns.
     */
    private static function isFailedConnection(Closure $closure): bool
    {
        $function = new ReflectionFunction($closure);

        return $function->getClosureScopeClass()?->getName() === Factory::class
            && array_keys($function->getStaticVariables()) === ['message'];
    }
}
