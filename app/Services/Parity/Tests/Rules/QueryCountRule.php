<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * Counting queries listens to PHP's own database connection, which a remote server
 * does not use.
 */
final class QueryCountRule implements ClassificationRule
{
    public function reasons(TestScope $test): array
    {
        $countsQueries = $test->staticCalls(['DB'], ['listen', 'enableQueryLog', 'getQueryLog']) !== []
            || $test->callsTestCase(['expectsDatabaseQueryCount']);

        return $countsQueries ? [Reason::inProcessOnly('query-count')] : [];
    }
}
