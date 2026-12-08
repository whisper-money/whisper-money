<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\Suite;
use App\Services\Parity\Tests\TestScope;

/**
 * A Feature or Performance test that never sends a request is calling services,
 * models or jobs directly: there is nothing for a remote server to answer.
 */
final class NoHttpCallRule implements ClassificationRule
{
    /**
     * Laravel's HTTP testing methods (MakesHttpRequests).
     */
    private const array HTTP_METHODS = [
        'get', 'post', 'put', 'patch', 'delete', 'options', 'call',
        'json', 'getJson', 'postJson', 'putJson', 'patchJson', 'deleteJson', 'optionsJson',
    ];

    public function reasons(TestScope $test): array
    {
        if (! in_array($test->suite, [Suite::Feature, Suite::Performance], true)) {
            return [];
        }

        return $test->callsTestCase(self::HTTP_METHODS) ? [] : [Reason::inProcessOnly('no-http-call')];
    }
}
