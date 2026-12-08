<?php

namespace App\Services\Parity\Tests\Rules;

/**
 * Why a rule flagged a test. An in-process reason keeps the test out of remote
 * (Rust) runs; any other reason is a note for the scorecard.
 */
final readonly class Reason
{
    public function __construct(
        public string $name,
        public bool $keepsInProcess,
    ) {}

    public static function inProcessOnly(string $name): self
    {
        return new self($name, true);
    }

    /**
     * A portable test that needs a remote-driver hook (T8) to run against Rust.
     */
    public static function needsHook(string $hook): self
    {
        return new self("needs-hook:{$hook}", false);
    }

    public static function note(string $name): self
    {
        return new self($name, false);
    }
}
