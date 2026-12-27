<?php

namespace Tests\Support\Parity\Fakes;

use Closure;

/**
 * The `assertDispatched` family `Bus::fake()` and `Event::fake()` share, against the Rust server.
 */
abstract class RemoteDispatchFake extends RemoteFake
{
    /**
     * What the fake records, for messages: `Jobs` or `Events`.
     */
    abstract protected static function noun(): string;

    public function assertDispatched(Closure|string $dispatched, callable|int|null $callback = null): void
    {
        $this->assertRecorded(...$this->expectation($dispatched, $callback), verb: 'dispatched');
    }

    public function assertDispatchedOnce(string $dispatched): void
    {
        $this->assertDispatchedTimes($dispatched, 1);
    }

    public function assertDispatchedTimes(string $dispatched, int $times = 1): void
    {
        $this->assertRecordedTimes($dispatched, $times, 'dispatched');
    }

    public function assertNotDispatched(Closure|string $dispatched, ?callable $callback = null): void
    {
        $this->assertNotRecorded(...$this->expectation($dispatched, $callback), verb: 'dispatched');
    }

    public function assertNothingDispatched(): void
    {
        $this->assertRecordCount(0, static::noun().' were dispatched unexpectedly (%d).');
    }
}
