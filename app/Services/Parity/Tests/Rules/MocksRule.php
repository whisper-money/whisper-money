<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * Mocks, spies and container swaps replace PHP objects inside the process under
 * test; a remote server never sees them.
 */
final class MocksRule implements ClassificationRule
{
    private const array TEST_CASE_METHODS = ['mock', 'partialMock', 'spy', 'instance', 'swap'];

    private const array FACADE_MOCK_METHODS = ['shouldReceive', 'shouldNotReceive', 'expects', 'spy', 'partialMock', 'swap'];

    private const array CONTAINER_METHODS = ['instance', 'bind', 'singleton', 'scoped', 'extend'];

    public function reasons(TestScope $test): array
    {
        $mocks = $test->callsTestCase(self::TEST_CASE_METHODS)
            || $test->callsFunction(['mock', 'spy'])
            || $test->staticCalls(['Mockery'], ['*']) !== []
            || $test->staticCalls(['*'], self::FACADE_MOCK_METHODS) !== []
            || $test->staticCalls(['App'], self::CONTAINER_METHODS) !== []
            || $test->callsMethodOn(['app', '$this->app'], self::CONTAINER_METHODS);

        return $mocks ? [Reason::inProcessOnly('mocks')] : [];
    }
}
