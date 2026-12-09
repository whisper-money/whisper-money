<?php

namespace Tests\Support\Parity\Fakes;

use Closure;

/**
 * `Mail::fake()` against the Rust server. A record with a `queue` was queued, one without was sent.
 */
final class RemoteMailFake extends RemoteFake
{
    public static function kind(): string
    {
        return 'mail';
    }

    public function assertSent(Closure|string $mailable, callable|array|string|int|null $callback = null): void
    {
        $this->assertDelivered($mailable, $callback, 'sent', self::sent(...));
    }

    public function assertSentTimes(string $mailable, int $times = 1): void
    {
        $this->assertRecordedTimes($mailable, $times, 'sent', self::sent(...));
    }

    public function assertSentOnce(string $mailable): void
    {
        $this->assertSentTimes($mailable, 1);
    }

    public function assertNotSent(Closure|string $mailable, ?callable $callback = null): void
    {
        $this->assertNotRecorded(...$this->expectation($mailable, $callback), verb: 'sent', where: self::sent(...));
    }

    public function assertNothingSent(): void
    {
        $this->assertRecordCount(0, 'The unexpected mailables were sent (%d).', self::sent(...));
    }

    public function assertSentCount(int $count): void
    {
        $this->assertRecordCount($count, "The total number of mailables sent was %d instead of {$count}.", self::sent(...));
    }

    public function assertQueued(Closure|string $mailable, callable|array|string|int|null $callback = null): void
    {
        $this->assertDelivered($mailable, $callback, 'queued', self::queued(...));
    }

    public function assertQueuedTimes(string $mailable, int $times = 1): void
    {
        $this->assertRecordedTimes($mailable, $times, 'queued', self::queued(...));
    }

    public function assertQueuedOnce(string $mailable): void
    {
        $this->assertQueuedTimes($mailable, 1);
    }

    public function assertNotQueued(Closure|string $mailable, ?callable $callback = null): void
    {
        $this->assertNotRecorded(...$this->expectation($mailable, $callback), verb: 'queued', where: self::queued(...));
    }

    public function assertNothingQueued(): void
    {
        $this->assertRecordCount(0, 'The unexpected mailables were queued (%d).', self::queued(...));
    }

    public function assertQueuedCount(int $count): void
    {
        $this->assertRecordCount($count, "The total number of mailables queued was %d instead of {$count}.", self::queued(...));
    }

    public function assertNotOutgoing(Closure|string $mailable, ?callable $callback = null): void
    {
        $this->assertNotRecorded(...$this->expectation($mailable, $callback), verb: 'sent or queued');
    }

    public function assertNothingOutgoing(): void
    {
        $this->assertRecordCount(0, 'The unexpected mailables were sent or queued (%d).');
    }

    public function assertOutgoingCount(int $count): void
    {
        $this->assertRecordCount($count, "The total number of outgoing mailables was %d instead of {$count}.");
    }

    /**
     * Laravel's mail assertions also take the recipients in place of the callback.
     *
     * @param  callable|array<array-key, mixed>|string|int|null  $callback
     * @param  Closure(CapturedRecord): bool  $where
     */
    private function assertDelivered(Closure|string $mailable, callable|array|string|int|null $callback, string $verb, Closure $where): void
    {
        $recipients = is_array($callback) || is_string($callback) ? $callback : null;
        [$mailable, $callback] = $this->expectation($mailable, $recipients === null ? $callback : null);

        if ($recipients !== null) {
            $callback = fn (CapturedRecord $mail): bool => $mail->hasTo($recipients);
        }

        $this->assertRecorded($mailable, $callback, $verb, $where);
    }

    private static function sent(CapturedRecord $mail): bool
    {
        return $mail->record('queue') === null;
    }

    private static function queued(CapturedRecord $mail): bool
    {
        return $mail->record('queue') !== null;
    }
}
