<?php

namespace Tests\Support\Parity\Fakes;

/**
 * `Event::fake()` against the Rust server. Rust records every event its fake sees: faking only
 * some events (`Event::fake([...])`) still lets PHP run the others' listeners, but not Rust.
 */
final class RemoteEventFake extends RemoteDispatchFake
{
    public static function kind(): string
    {
        return 'events';
    }

    protected static function noun(): string
    {
        return 'Events';
    }
}
