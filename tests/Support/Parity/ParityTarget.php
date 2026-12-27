<?php

namespace Tests\Support\Parity;

use InvalidArgumentException;

/**
 * Which backend the suite's HTTP requests go to: the in-process PHP kernel (the default and the
 * oracle) or the Rust server, chosen with `PARITY_TARGET`.
 */
enum ParityTarget: string
{
    case Php = 'php';
    case Rust = 'rust';

    public static function current(): self
    {
        $value = self::environment('PARITY_TARGET') ?? self::Php->value;

        return self::tryFrom(strtolower($value))
            ?? throw new InvalidArgumentException("PARITY_TARGET must be php or rust, not [{$value}].");
    }

    public static function isRust(): bool
    {
        return self::current() === self::Rust;
    }

    /**
     * Reads a variable before Laravel boots, from wherever PHPUnit, paratest or the shell put it.
     */
    public static function environment(string $key): ?string
    {
        $value = $_SERVER[$key] ?? $_ENV[$key] ?? getenv($key);

        return is_string($value) && $value !== '' ? $value : null;
    }
}
