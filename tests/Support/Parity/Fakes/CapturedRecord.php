<?php

namespace Tests\Support\Parity\Fakes;

use Carbon\CarbonInterface;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Support\Arr;
use Illuminate\Support\Facades\Date;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Str;
use ReflectionNamedType;
use ReflectionProperty;

/**
 * What the Rust server recorded in place of a mailable, notification, job or event, as the remote
 * fakes hand it to a test's assertion callbacks: not the PHP object, but its fields (the Rust
 * type's `payload`) as properties, and the mail helpers tests use most. A property the PHP class
 * declares as a model or a date is read as one, so `$job->account->is($account)` works.
 *
 * A callback that needs the real object (a typed parameter, a method of the class) fails: the Rust
 * target can't honour it.
 *
 * @property-read string $class
 */
final class CapturedRecord
{
    /**
     * @param  array<string, mixed>  $record  as `/_test/captured/{kind}` lists it
     */
    public function __construct(private readonly array $record) {}

    /**
     * A field of the payload, by its name or by Rust's (`purchase_date` for `purchaseDate`), or
     * else of the record (`to`, `subject`, `queue`…).
     */
    public function __get(string $name): mixed
    {
        $payload = (array) ($this->record['payload'] ?? []);

        foreach ([$name, Str::snake($name)] as $field) {
            if (array_key_exists($field, $payload)) {
                return $this->typed($name, $payload[$field]);
            }
        }

        return $this->record($name);
    }

    public function __isset(string $name): bool
    {
        return $this->__get($name) !== null;
    }

    public function record(string $key): mixed
    {
        return $this->record[$key] ?? null;
    }

    public function is(string $class): bool
    {
        return $this->record('class') === ltrim($class, '\\');
    }

    /**
     * @param  object|array<array-key, mixed>|string  $address
     */
    public function hasTo(object|array|string $address): bool
    {
        return $this->hasRecipient('to', $address);
    }

    /**
     * @param  object|array<array-key, mixed>|string  $address
     */
    public function hasCc(object|array|string $address): bool
    {
        return $this->hasRecipient('cc', $address);
    }

    /**
     * @param  object|array<array-key, mixed>|string  $address
     */
    public function hasBcc(object|array|string $address): bool
    {
        return $this->hasRecipient('bcc', $address);
    }

    public function hasSubject(string $subject): bool
    {
        return $this->record('subject') === $subject;
    }

    /**
     * The mail addresses a recipient stands for, as Laravel's mail assertions read them: a string,
     * an object with an `email` property, or a list of either.
     *
     * @param  object|array<array-key, mixed>|string|null  $recipient
     * @return list<string>
     */
    public static function addresses(object|array|string|null $recipient): array
    {
        return match (true) {
            $recipient === null => [],
            is_string($recipient) => [$recipient],
            is_array($recipient) => array_merge(...array_map(
                fn (mixed $value, int|string $key): array => is_string($key) && str_contains($key, '@') ? [$key] : self::addresses($value),
                $recipient,
                array_keys($recipient),
            )),
            default => isset($recipient->email) ? [(string) $recipient->email] : [],
        };
    }

    /**
     * The value as the PHP class declares the property: a model from its attributes, a date from
     * its text, and anything else as it came.
     */
    private function typed(string $property, mixed $value): mixed
    {
        $class = (string) $this->record('class');
        $type = property_exists($class, $property) ? (new ReflectionProperty($class, $property))->getType() : null;
        $declared = $type instanceof ReflectionNamedType ? $type->getName() : '';

        return match (true) {
            is_array($value) && is_subclass_of($declared, Model::class) => (new $declared)->newFromBuilder($value, DB::getDefaultConnection()),
            is_string($value) && is_a($declared, CarbonInterface::class, true) => Date::parse($value),
            default => $value,
        };
    }

    /**
     * @param  object|array<array-key, mixed>|string  $address
     */
    private function hasRecipient(string $field, object|array|string $address): bool
    {
        $expected = self::addresses($address);

        return $expected !== [] && array_diff($expected, Arr::wrap($this->record($field))) === [];
    }
}
