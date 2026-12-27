<?php

namespace Tests\Support\Parity\Fakes;

/**
 * `Bus::fake()` against the Rust server: the jobs Rust dispatched. Rust doesn't tell a job it ran
 * synchronously or after the response from a queued one, nor chains and batches, so only the plain
 * dispatch assertions work.
 */
final class RemoteBusFake extends RemoteDispatchFake
{
    public static function kind(): string
    {
        return 'jobs';
    }

    protected static function noun(): string
    {
        return 'Jobs';
    }
}
