<?php

namespace Tests\Support\Parity\Fakes;

use Closure;
use Illuminate\Notifications\AnonymousNotifiable;
use InvalidArgumentException;
use PHPUnit\Framework\Assert as PHPUnit;

/**
 * `Notification::fake()` against the Rust server. Rust records a notifiable by where its channels
 * reached it, so a notifiable here is matched by its mail address: a notification that reached it
 * on another channel only doesn't count, and a notifiable without a mail address fails the
 * assertion rather than never matching.
 */
final class RemoteNotificationFake extends RemoteFake
{
    public static function kind(): string
    {
        return 'notifications';
    }

    public function assertSentTo(mixed $notifiable, Closure|string $notification, callable|int|null $callback = null): void
    {
        foreach (self::notifiables($notifiable) as $single) {
            [$class, $expected] = $this->expectation($notification, $callback);

            $this->assertRecorded($class, $expected, 'sent', self::reaches($single), self::arguments($single));
        }
    }

    public function assertSentToTimes(mixed $notifiable, string $notification, int $times = 1): void
    {
        $this->assertRecordedTimes($notification, $times, 'sent', self::reaches($notifiable));
    }

    public function assertSentToOnce(mixed $notifiable, string $notification): void
    {
        $this->assertSentToTimes($notifiable, $notification, 1);
    }

    public function assertNotSentTo(mixed $notifiable, Closure|string $notification, ?callable $callback = null): void
    {
        foreach (self::notifiables($notifiable) as $single) {
            [$class, $expected] = $this->expectation($notification, $callback);

            $this->assertNotRecorded($class, $expected, 'sent', self::reaches($single), self::arguments($single));
        }
    }

    public function assertNothingSent(): void
    {
        $this->assertRecordCount(0, 'Notifications were sent unexpectedly (%d).');
    }

    public function assertNothingSentTo(mixed $notifiable): void
    {
        $this->assertRecordCount(0, 'Notifications were sent unexpectedly (%d).', self::reaches($notifiable));
    }

    public function assertSentTimes(string $notification, int $expectedCount): void
    {
        $this->assertRecordedTimes($notification, $expectedCount, 'sent');
    }

    public function assertCount(int $expectedCount): void
    {
        $this->assertRecordCount($expectedCount, "Expected {$expectedCount} notifications to be sent, but %d were sent.");
    }

    /**
     * @return iterable<mixed>
     */
    private static function notifiables(mixed $notifiable): iterable
    {
        if (! is_iterable($notifiable)) {
            return [$notifiable];
        }

        return count(is_array($notifiable) ? $notifiable : iterator_to_array($notifiable)) > 0
            ? $notifiable
            : throw new InvalidArgumentException('No notifiable given.');
    }

    /**
     * @return Closure(CapturedRecord): bool
     */
    private static function reaches(mixed $notifiable): Closure
    {
        $addresses = CapturedRecord::addresses(match (true) {
            $notifiable instanceof AnonymousNotifiable => $notifiable->routes['mail'] ?? null,
            is_object($notifiable) && method_exists($notifiable, 'routeNotificationFor') => $notifiable->routeNotificationFor('mail'),
            default => null,
        });

        if ($addresses === []) {
            PHPUnit::fail('The Rust target recognises a notifiable by its mail address, and this one has none.');
        }

        return fn (CapturedRecord $record): bool => array_intersect($addresses, (array) $record->record('to')) !== [];
    }

    /**
     * Laravel calls the callback with the notification, its channels and the notifiable.
     *
     * @return Closure(CapturedRecord): list<mixed>
     */
    private static function arguments(mixed $notifiable): Closure
    {
        return fn (CapturedRecord $record): array => [$record, (array) $record->record('channels'), $notifiable];
    }
}
