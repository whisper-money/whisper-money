<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * Moving the clock changes PHP's "now"; a remote server needs the clock hook (T8).
 */
final class ClockRule implements ClassificationRule
{
    private const array TEST_CASE_METHODS = ['travel', 'travelTo', 'travelBack', 'freezeTime', 'freezeSecond'];

    public function reasons(TestScope $test): array
    {
        $movesClock = $test->callsTestCase(self::TEST_CASE_METHODS)
            || $test->staticCalls(['Carbon', 'CarbonImmutable', 'Date'], ['setTestNow']) !== [];

        return $movesClock ? [Reason::needsHook('clock')] : [];
    }
}
