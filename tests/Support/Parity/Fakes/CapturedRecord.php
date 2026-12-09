<?php

namespace Tests\Support\Parity\Fakes;

use Illuminate\Support\Arr;

/**
 * What the Rust server recorded in place of a mailable, notification, job or event, as the remote
 * fakes hand it to a test's assertion callbacks: not the PHP object, but its fields (the Rust
 * type's `payload`) as properties, and the mail helpers tests use most.
 *
 * A callback that needs the real object (a typed parameter, a method of the class, a model
 * relation) fails: the Rust target can't honour it.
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
     * A field of the payload, or else of the record (`to`, `subject`, `queue`…).
     */
    public function __get(string $name): mixed
    {
        $payload = (array) ($this->record['payload'] ?? []);

        return array_key_exists($name, $payload) ? $payload[$name] : $this->record($name);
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
     * @param  object|array<array-key, mixed>|string  $address
     */
    private function hasRecipient(string $field, object|array|string $address): bool
    {
        $expected = self::addresses($address);

        return $expected !== [] && array_diff($expected, Arr::wrap($this->record($field))) === [];
    }
}
