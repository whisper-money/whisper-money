<?php

namespace Tests\Support\Parity\Fakes;

use Closure;

/**
 * `Queue::fake()` against the Rust server: every job Rust dispatched, whatever its connection.
 */
final class RemoteQueueFake extends RemoteFake
{
    public static function kind(): string
    {
        return 'jobs';
    }

    public function assertPushed(Closure|string $job, callable|int|null $callback = null): void
    {
        $this->assertRecorded(...$this->expectation($job, $callback), verb: 'pushed', arguments: self::arguments(...));
    }

    public function assertPushedTimes(string $job, int $times = 1): void
    {
        $this->assertRecordedTimes($job, $times, 'pushed');
    }

    public function assertPushedOnce(string $job): void
    {
        $this->assertPushedTimes($job, 1);
    }

    public function assertPushedOn(string $queue, Closure|string $job, ?callable $callback = null): void
    {
        $this->assertRecorded(
            ...$this->expectation($job, $callback),
            verb: "pushed on queue [{$queue}]",
            where: fn (CapturedRecord $record): bool => $record->record('queue') === $queue,
            arguments: self::arguments(...),
        );
    }

    public function assertNotPushed(Closure|string $job, ?callable $callback = null): void
    {
        $this->assertNotRecorded(...$this->expectation($job, $callback), verb: 'pushed', arguments: self::arguments(...));
    }

    public function assertCount(int $expectedCount): void
    {
        $this->assertRecordCount($expectedCount, "Expected {$expectedCount} jobs to be pushed, but found %d instead.");
    }

    public function assertNothingPushed(): void
    {
        $this->assertRecordCount(0, 'Jobs were pushed unexpectedly (%d).');
    }

    /**
     * Laravel calls the callback with the job and its queue.
     *
     * @return list<mixed>
     */
    private static function arguments(CapturedRecord $record): array
    {
        return [$record, $record->record('queue')];
    }
}
