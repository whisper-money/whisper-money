<?php

namespace Tests\Support\Parity\Http;

use GuzzleHttp\Psr7\Request as PsrRequest;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Collection;
use PHPUnit\Framework\Assert as PHPUnit;
use Tests\Support\Parity\RustClient;

/**
 * The `Http` facade's factory against the Rust server. `Http::fake()` keeps faking PHP's own
 * requests (factories and helpers may send some) and is also programmed into Rust's outbound
 * client before the test's next request; the assertions (`Http::assertSent()`…) read the
 * requests both sides sent, PHP's first. Rust's requests have no response to give a callback.
 *
 * Stubs that can't run in Rust (see {@see HttpStub}) are left out and listed in
 * {@see unsupportedStubs()}: Rust answers those URLs with an empty `200`, or refuses them when the
 * test prevents stray requests.
 */
final class RemoteHttpFactory extends Factory
{
    private ?RustClient $rust = null;

    /**
     * What the test stubbed, in order: Laravel tries the stubs in the order they were registered.
     *
     * @var list<array{url: string, stub: mixed}>
     */
    private array $stubs = [];

    /**
     * Whether a stub is being registered through `stubUrl()`, which calls `fake()` itself.
     */
    private bool $stubbing = false;

    /**
     * The stubs Rust has, to send them only when they change.
     */
    private ?string $sentStubs = null;

    /**
     * @var list<string>
     */
    private array $unsupportedStubs = [];

    /**
     * Sends the stubs to this server from now on, and reads its requests in the assertions.
     */
    public function sendTo(RustClient $rust): void
    {
        $this->rust = $rust;
    }

    /**
     * {@inheritDoc}
     */
    public function fake($callback = null)
    {
        if (! $this->stubbing && ! is_array($callback)) {
            $this->stubs[] = ['url' => '*', 'stub' => $callback ?? 200];
        }

        return parent::fake($callback);
    }

    /**
     * {@inheritDoc}
     */
    public function stubUrl($url, $callback)
    {
        $this->stubs[] = ['url' => $url, 'stub' => $callback];
        $this->stubbing = true;

        try {
            return parent::stubUrl($url, $callback);
        } finally {
            $this->stubbing = false;
        }
    }

    /**
     * Programs Rust's outbound client with the test's stubs, when they changed since the last call.
     * A test that neither fakes nor prevents stray requests leaves Rust's client alone.
     */
    public function syncStubs(): void
    {
        if ($this->rust === null || (! $this->recording && ! $this->preventStrayRequests)) {
            return;
        }

        $stubs = [];
        $this->unsupportedStubs = [];

        foreach ($this->stubs as ['url' => $url, 'stub' => $stub]) {
            $translated = HttpStub::translate($url, $stub);

            if ($translated === null) {
                $this->unsupportedStubs[] = $url;
            } else {
                $stubs[] = $translated;
            }
        }

        $encoded = json_encode([$stubs, $this->preventStrayRequests], JSON_THROW_ON_ERROR);

        if ($encoded !== $this->sentStubs) {
            $this->rust->stubHttp($stubs, $this->preventStrayRequests);
            $this->sentStubs = $encoded;
        }
    }

    /**
     * The URL patterns whose stubs Rust doesn't have, because they can't run there.
     *
     * @return list<string>
     */
    public function unsupportedStubs(): array
    {
        return $this->unsupportedStubs;
    }

    /**
     * {@inheritDoc}
     */
    public function recorded($callback = null)
    {
        $pairs = new Collection([...$this->recorded, ...$this->rustRequests()]);

        return $callback === null ? $pairs : $pairs->filter(fn (array $pair): bool => (bool) $callback($pair[0], $pair[1]));
    }

    /**
     * {@inheritDoc}
     */
    public function assertSentInOrder($callbacks)
    {
        $recorded = $this->recorded()->values();

        PHPUnit::assertCount(count($callbacks), $recorded);

        foreach (array_values($callbacks) as $index => $url) {
            $callback = is_callable($url) ? $url : fn (Request $request): bool => $request->url() === $url;

            PHPUnit::assertTrue(
                (bool) $callback($recorded[$index][0], $recorded[$index][1]),
                'An expected request (#'.($index + 1).') was not recorded.',
            );
        }
    }

    /**
     * {@inheritDoc}
     */
    public function assertNothingSent()
    {
        PHPUnit::assertEmpty($this->recorded()->all(), 'Requests were recorded.');
    }

    /**
     * {@inheritDoc}
     */
    public function assertSentCount($count)
    {
        PHPUnit::assertCount($count, $this->recorded()->all());
    }

    /**
     * @return list<array{0: Request, 1: null}>
     */
    private function rustRequests(): array
    {
        if ($this->rust === null || $this->sentStubs === null) {
            return [];
        }

        return array_map(
            fn (array $request): array => [new Request(new PsrRequest($request['method'], $request['url'], $request['headers'], $request['body'])), null],
            $this->rust->httpRequests(),
        );
    }
}
