<?php

namespace Tests\Support\Parity\Fakes;

use Closure;
use Illuminate\Support\Facades\Facade;
use Illuminate\Support\Str;
use Illuminate\Support\Traits\ReflectsClosures;
use PHPUnit\Framework\Assert as PHPUnit;
use PHPUnit\Framework\AssertionFailedError;
use ReflectionClass;
use Tests\Support\Parity\RustClient;
use TypeError;

/**
 * Stands in for a Laravel fake (`Mail::fake()`…) once a test's requests go to the Rust server: its
 * assertions read what Rust recorded (`/_test/captured/{kind}`) instead of what PHP did. Anything
 * else (sending from PHP, `assertListening`…) goes to the PHP fake it replaced, except assertions
 * it doesn't implement, which fail rather than pass against an empty PHP fake.
 *
 * The facade's static calls reach it; a fake a test kept in a variable (`$fake = Bus::fake()`) is
 * still the PHP one.
 */
abstract class RemoteFake
{
    use ReflectsClosures;

    final public function __construct(protected readonly RustClient $client, protected readonly object $fake) {}

    /**
     * The kind of record `/_test/captured/{kind}` lists for this fake.
     */
    abstract public static function kind(): string;

    /**
     * Makes the facade's static calls (`Mail::assertSent()`) reach this fake. The container keeps
     * the PHP fake, so PHP code that sends still records into it; that's why this doesn't use
     * `Facade::swap()`, which replaces both.
     *
     * @param  class-string<Facade>  $facade
     */
    public function replace(string $facade): void
    {
        $root = $this;

        (function () use ($root): void {
            static::$resolvedInstance[static::getFacadeAccessor()] = $root;
        })->bindTo(null, $facade)();
    }

    /**
     * @param  array<int, mixed>  $parameters
     */
    public function __call(string $method, array $parameters): mixed
    {
        // Assertions and the methods reading what was recorded would answer from the empty PHP fake.
        if (preg_match('/^(assert|has|sent|queued|pushed|dispatched|batched|chained)/i', $method) === 1) {
            PHPUnit::fail(sprintf('%s::%s() is not supported against the Rust target.', class_basename($this->fake), $method));
        }

        return $this->fake->{$method}(...$parameters);
    }

    /**
     * Asserts that a record of the class (that `$where` accepts) passes the callback; with an
     * integer callback, that there are that many.
     *
     * @param  (Closure(CapturedRecord): bool)|null  $where
     * @param  (Closure(CapturedRecord): list<mixed>)|null  $arguments  what the callback receives
     */
    protected function assertRecorded(string $class, callable|int|null $callback, string $verb, ?Closure $where = null, ?Closure $arguments = null): void
    {
        if (is_int($callback)) {
            $this->assertRecordedTimes($class, $callback, $verb, $where);

            return;
        }

        PHPUnit::assertTrue(
            $this->matching($class, $callback, $where, $arguments) !== [],
            "The expected [{$class}] was not {$verb}.",
        );
    }

    /**
     * @param  (Closure(CapturedRecord): bool)|null  $where
     */
    protected function assertRecordedTimes(string $class, int $times, string $verb, ?Closure $where = null): void
    {
        $count = count($this->matching($class, null, $where));

        PHPUnit::assertSame($times, $count, sprintf(
            'The expected [%s] was %s %d %s instead of %d %s.',
            $class, $verb, $count, Str::plural('time', $count), $times, Str::plural('time', $times),
        ));
    }

    /**
     * @param  (Closure(CapturedRecord): bool)|null  $where
     * @param  (Closure(CapturedRecord): list<mixed>)|null  $arguments
     */
    protected function assertNotRecorded(string $class, ?callable $callback, string $verb, ?Closure $where = null, ?Closure $arguments = null): void
    {
        PHPUnit::assertSame([], $this->matching($class, $callback, $where, $arguments), "The unexpected [{$class}] was {$verb}.");
    }

    /**
     * Asserts how many records `$where` accepts, of any class.
     *
     * @param  (Closure(CapturedRecord): bool)|null  $where
     */
    protected function assertRecordCount(int $expected, string $message, ?Closure $where = null): void
    {
        $count = count(array_filter($this->records(), $where ?? fn (): bool => true));

        PHPUnit::assertSame($expected, $count, sprintf($message, $count));
    }

    /**
     * Laravel's assertions also take the callback alone, its first parameter typed with the class.
     *
     * @return array{0: string, 1: callable|int|null}
     */
    protected function expectation(Closure|string $class, callable|int|null $callback): array
    {
        return $class instanceof Closure ? [$this->firstClosureParameterType($class), $class] : [$class, $callback];
    }

    /**
     * @param  (Closure(CapturedRecord): bool)|null  $where
     * @param  (Closure(CapturedRecord): list<mixed>)|null  $arguments
     * @return list<CapturedRecord>
     */
    protected function matching(string $class, ?callable $callback, ?Closure $where = null, ?Closure $arguments = null): array
    {
        if (interface_exists($class) || (class_exists($class) && (new ReflectionClass($class))->isAbstract())) {
            PHPUnit::fail("Rust records the concrete class it ports, so [{$class}] can't match anything there.");
        }

        return array_values(array_filter($this->records(), fn (CapturedRecord $record): bool => $record->is($class)
            && ($where === null || $where($record))
            && ($callback === null || $this->passes($callback, $arguments === null ? [$record] : $arguments($record)))));
    }

    /**
     * @return list<CapturedRecord>
     */
    protected function records(): array
    {
        ['records' => $records, 'unrecognized' => $unrecognized] = $this->client->captured(static::kind());

        if ($unrecognized > 0) {
            PHPUnit::fail(sprintf(
                'Rust recorded %d %s of a type not mapped to a PHP class, which no assertion can see: give the type `impl PortOf` and list it in rust/src/test_hooks/captured.rs.',
                $unrecognized, static::kind(),
            ));
        }

        return array_map(fn (array $record): CapturedRecord => new CapturedRecord($record), $records);
    }

    /**
     * @param  list<mixed>  $arguments
     */
    private function passes(callable $callback, array $arguments): bool
    {
        try {
            return (bool) $callback(...$arguments);
        } catch (TypeError $error) {
            throw new AssertionFailedError(
                'The assertion callback needs the PHP object, but the Rust target only gives it the recorded payload: '.$error->getMessage(),
                previous: $error,
            );
        }
    }
}
