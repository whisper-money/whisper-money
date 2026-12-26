<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * Facade fakes record what the app does in the PHP process. The test stays portable: the remote
 * driver has the Rust server record the same for the facades it supports, and the others are
 * flagged as having no hook.
 */
final class FakesRule implements ClassificationRule
{
    /**
     * Facades whose fake the remote driver carries over to the Rust server.
     */
    private const array SUPPORTED = ['Http', 'Queue', 'Mail', 'Notification', 'Event', 'Bus'];

    /**
     * Facades whose fake stays in PHP: Rust stores files, runs processes, reports exceptions
     * and sleeps for real.
     */
    private const array UNSUPPORTED = ['Storage', 'Process', 'Exceptions', 'Sleep'];

    private const array FAKE_METHODS = ['fake', 'fakeFor', 'fakeExcept', 'fakeExceptFor'];

    public function reasons(TestScope $test): array
    {
        $facades = array_unique(array_map(
            fn (string $call): string => explode('::', $call)[0],
            $test->staticCalls([...self::SUPPORTED, ...self::UNSUPPORTED], self::FAKE_METHODS),
        ));

        return array_values(array_map(
            fn (string $facade): Reason => in_array($facade, self::SUPPORTED, true)
                ? Reason::needsHook("{$facade}::fake")
                : Reason::noHook("{$facade}::fake"),
            $facades,
        ));
    }
}
