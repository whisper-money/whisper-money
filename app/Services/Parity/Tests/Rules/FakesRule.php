<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * Facade fakes record what the app does in the PHP process. The test stays portable,
 * but needs the remote driver (T8) to fake the same thing on the server.
 */
final class FakesRule implements ClassificationRule
{
    private const array FACADES = ['Http', 'Queue', 'Mail', 'Notification', 'Event', 'Bus', 'Storage', 'Process', 'Exceptions', 'Sleep'];

    private const array FAKE_METHODS = ['fake', 'fakeFor', 'fakeExcept', 'fakeExceptFor'];

    public function reasons(TestScope $test): array
    {
        $facades = array_unique(array_map(
            fn (string $call): string => explode('::', $call)[0],
            $test->staticCalls(self::FACADES, self::FAKE_METHODS),
        ));

        return array_values(array_map(fn (string $facade): Reason => Reason::needsHook("{$facade}::fake"), $facades));
    }
}
