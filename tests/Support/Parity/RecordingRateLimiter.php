<?php

namespace Tests\Support\Parity;

use Illuminate\Cache\RateLimiter;

/**
 * PHP's rate limiter, noting the keys a test counts or clears in it (`RateLimiter::hit()`,
 * `increment()`, `clear()`…), so their counters can be carried over to the Rust server, whatever
 * store the limiter runs on. `decrement()` and `clear()` go through `increment()` and
 * `resetAttempts()`.
 */
final class RecordingRateLimiter extends RateLimiter
{
    /**
     * @var array<string, true>
     */
    private array $touched = [];

    /**
     * Takes over `$limiter`'s store and the named limiters registered on it.
     */
    public static function replacing(RateLimiter $limiter): self
    {
        $recording = new self($limiter->cache);
        $recording->limiters = $limiter->limiters;

        return $recording;
    }

    public function increment($key, $decaySeconds = 60, $amount = 1)
    {
        $this->touched[$this->cleanRateLimiterKey($key)] = true;

        return parent::increment($key, $decaySeconds, $amount);
    }

    public function resetAttempts($key)
    {
        $this->touched[$this->cleanRateLimiterKey($key)] = true;

        return parent::resetAttempts($key);
    }

    /**
     * The counters of the keys counted or cleared since the last call: the hits, and when the
     * window ends (0 once it's cleared).
     *
     * @return list<array{key: string, hits: int, available_at: int}>
     */
    public function takeCounters(): array
    {
        $counters = [];

        foreach (array_keys($this->touched) as $key) {
            $counters[] = ['key' => $key, 'hits' => (int) $this->attempts($key), 'available_at' => (int) $this->cache->get($key.':timer', 0)];
        }

        $this->touched = [];

        return $counters;
    }
}
