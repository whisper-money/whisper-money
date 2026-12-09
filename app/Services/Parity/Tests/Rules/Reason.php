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
     * A portable test that relies on a hook of the remote driver (`tests/Support/Parity`) to run
     * against Rust: the driver carries the change over to the Rust server.
     */
    public static function needsHook(string $hook): self
    {
        return new self("needs-hook:{$hook}", false);
    }

    /**
     * A portable test that relies on something the remote driver can't carry over to the Rust
     * server: it only passes there when the code under test never reaches it.
     */
    public static function noHook(string $hook): self
    {
        return new self("no-hook:{$hook}", false);
    }

    public static function note(string $name): self
    {
        return new self($name, false);
    }
}
